//! Async supervisor: spawns `openwick-runner` per job and turns every possible outcome into a `RunResult`.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use openwick_script::{RunResult, ScriptError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::config::LockdownReport;
use crate::protocol::{encode_frame, Job, EXIT_OOM, MAX_JOB_BYTES};

/// Supervisor settings. Build with [`SupervisorConfig::new`] and adjust fields.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// Path of the `openwick-runner` binary.
    pub runner_path: PathBuf,
    /// Maximum runners alive at once; further jobs wait.
    pub max_concurrency: usize,
    /// Wall-clock limit per job, runner start-up included. The runner is killed when it elapses.
    pub timeout: Duration,
    /// The interpreter's own wall-clock budget inside the runner (first layer; `timeout` is the second).
    pub script_time_limit: Duration,
    /// `RLIMIT_AS` of the runner, bytes.
    pub memory_limit: u64,
    /// `RLIMIT_CPU` of the runner, seconds.
    pub cpu_limit_secs: u64,
    /// Largest accepted runner stdout (the serialised result); exceeding it kills the runner.
    pub max_output_bytes: usize,
    /// Bytes of runner stderr kept for diagnostics.
    pub max_stderr_bytes: usize,
    /// Refuse to run jobs unless Landlock is fully enforced in the runner.
    pub require_landlock: bool,
    /// Pass `--insecure-dev` to the runner (needed on non-Linux, where there is no sandbox. Never in production).
    pub insecure_dev: bool,
    /// TEST ONLY: comma list of lock-down layers to apply (`rlimits,landlock,seccomp`); empty = none.
    #[cfg(feature = "sandbox-selftest")]
    pub selftest_layers: Option<String>,
}

impl SupervisorConfig {
    pub fn new(runner_path: impl Into<PathBuf>) -> Self {
        Self {
            runner_path: runner_path.into(),
            max_concurrency: 4,
            timeout: Duration::from_secs(10),
            script_time_limit: Duration::from_secs(2),
            memory_limit: 512 * 1024 * 1024,
            cpu_limit_secs: 5,
            max_output_bytes: 16 * 1024 * 1024,
            max_stderr_bytes: 8 * 1024,
            require_landlock: false,
            insecure_dev: false,
            #[cfg(feature = "sandbox-selftest")]
            selftest_layers: None,
        }
    }
}

/// How the runner ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExitInfo {
    pub code: Option<i32>,
    /// Terminating signal (Unix), e.g. 31 = `SIGSYS` (seccomp), 24 = `SIGXCPU`, 9 = `SIGKILL`.
    pub signal: Option<i32>,
}

/// Everything observed about one runner invocation (for diagnostics, tests and monitoring; never show to users).
#[derive(Debug, Clone, Default)]
pub struct RawRun {
    pub exit: ExitInfo,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// The supervisor killed the runner because the wall-clock timeout elapsed.
    pub timed_out: bool,
    /// The supervisor killed the runner because its output exceeded `max_output_bytes`.
    pub output_too_large: bool,
    /// Lock-down the runner reported on stderr.
    pub lockdown: Option<LockdownReport>,
    pub elapsed: Duration,
}

struct EmptyDir(PathBuf);

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[derive(Default)]
struct Counters {
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

/// Runs jobs in sandboxed worker processes. Cheap to clone-share behind an `Arc`.
pub struct Supervisor {
    cfg: SupervisorConfig,
    permits: Semaphore,
    cwd: EmptyDir,
    counters: Counters,
}

/// Creates a fresh, private (0700 from the start) empty directory used as the runners' cwd. The name combines the
/// pid, a process-wide counter and the clock, and creation retries on collision, so concurrent `Supervisor::new`
/// calls can never share or fail on a directory.
fn create_private_dir() -> std::io::Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openwick-sandbox-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create a unique sandbox directory",
    ))
}

impl Supervisor {
    pub fn new(cfg: SupervisorConfig) -> std::io::Result<Self> {
        let dir = create_private_dir()?;
        Ok(Self {
            permits: Semaphore::new(cfg.max_concurrency.max(1)),
            cfg,
            cwd: EmptyDir(dir),
            counters: Counters::default(),
        })
    }

    pub fn config(&self) -> &SupervisorConfig {
        &self.cfg
    }

    /// Highest number of runners that were alive at the same time so far.
    pub fn peak_in_flight(&self) -> usize {
        self.counters.peak.load(Ordering::SeqCst)
    }

    /// Runs a trivial job and reports which lock-down layers the runner achieved. Call once at start-up and
    /// refuse to serve if `!report.is_full()`.
    pub async fn probe(&self) -> std::io::Result<LockdownReport> {
        let input = openwick_script::RunInput {
            bars: Vec::new().into(),
            symbol: String::new(),
            interval: String::new(),
            params: serde_json::Value::Null,
            kind: openwick_script::Kind::Indicator,
        };
        let raw = self.run_raw(&Job::new("", input)).await?;
        raw.lockdown
            .ok_or_else(|| std::io::Error::other("runner did not report a lock-down"))
    }

    /// Runs a multi-file project (entry `main.star`); shorthand for `run(&Job::project(..))`.
    pub async fn run_project(
        &self,
        files: openwick_script::Project,
        input: openwick_script::RunInput,
    ) -> RunResult {
        self.run(&Job::project(files, input)).await
    }

    /// Runs `job`. Always returns a `RunResult`: runner crashes, kills and limit hits become a generic error
    /// (`"Script exceeded its time limit"`, `"Script exceeded its memory limit"`, `"Script was terminated"`).
    pub async fn run(&self, job: &Job) -> RunResult {
        let bars = job.input.bars.len();
        let fail = |m: &str| RunResult::failed(bars, ScriptError::new(m, None));
        let raw = match self.run_raw(job).await {
            Ok(r) => r,
            Err(_) => return fail("Script could not be run"),
        };
        if raw.timed_out || raw.exit.signal == Some(libc::SIGXCPU) {
            return fail("Script exceeded its time limit");
        }
        if raw.output_too_large {
            return fail("Script output was too large");
        }
        if raw.exit.code == Some(EXIT_OOM) {
            return fail("Script exceeded its memory limit");
        }
        if raw.exit.code == Some(0) {
            if let Ok(r) = serde_json::from_slice::<RunResult>(&raw.stdout) {
                return r;
            }
        }
        fail("Script was terminated")
    }

    /// Low level: runs the runner and returns everything observed. Does not interpret the outcome.
    pub async fn run_raw(&self, job: &Job) -> std::io::Result<RawRun> {
        let payload = serde_json::to_vec(job).map_err(std::io::Error::other)?;
        if payload.len() > MAX_JOB_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "job too large",
            ));
        }
        let frame = encode_frame(&payload);
        drop(payload);

        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| std::io::Error::other("supervisor closed"))?;
        let now = self.counters.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.counters.peak.fetch_max(now, Ordering::SeqCst);
        let _guard = InFlight(&self.counters);

        let started = Instant::now();
        let mut cmd = self.command();
        let mut child = cmd.spawn()?;
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");

        let max_out = self.cfg.max_output_bytes;
        let max_err = self.cfg.max_stderr_bytes;
        let io = async {
            let write = async move {
                // The runner may die before reading everything; that is not our error.
                let _ = stdin.write_all(&frame).await;
                let _ = stdin.shutdown().await;
            };
            let (_, out, err) = tokio::join!(
                write,
                read_capped(stdout, max_out),
                read_capped(stderr, max_err)
            );
            (out, err)
        };
        tokio::pin!(io);
        let deadline = tokio::time::Instant::now() + self.cfg.timeout;
        let mut raw = RawRun::default();
        let (out, err) = match tokio::time::timeout_at(deadline, &mut io).await {
            Ok(v) => v,
            Err(_) => {
                raw.timed_out = true;
                let _ = child.kill().await; // also reaps
                raw.elapsed = started.elapsed();
                return Ok(raw);
            }
        };
        raw.output_too_large = out.1;
        if out.1 {
            let _ = child.kill().await;
        }
        let status = match tokio::time::timeout_at(deadline, child.wait()).await {
            Ok(s) => s?,
            Err(_) => {
                raw.timed_out = true;
                let _ = child.kill().await;
                raw.elapsed = started.elapsed();
                return Ok(raw);
            }
        };
        raw.exit = exit_info(&status);
        raw.stdout = out.0;
        raw.stderr = String::from_utf8_lossy(&err.0).into_owned();
        raw.lockdown = raw.stderr.lines().find_map(LockdownReport::from_line);
        raw.elapsed = started.elapsed();
        Ok(raw)
    }

    fn command(&self) -> Command {
        let c = &self.cfg;
        let mut cmd = Command::new(&c.runner_path);
        cmd.arg("--memory-mb")
            .arg((c.memory_limit / (1 << 20)).max(1).to_string())
            .arg("--cpu-secs")
            .arg(c.cpu_limit_secs.to_string())
            .arg("--wall-ms")
            .arg(c.script_time_limit.as_millis().to_string());
        if c.require_landlock {
            cmd.arg("--require-landlock");
        }
        if c.insecure_dev {
            cmd.arg("--insecure-dev");
        }
        self.extra_args(&mut cmd);
        cmd.env_clear()
            .current_dir(Path::new(&self.cwd.0))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cmd
    }

    #[cfg(feature = "sandbox-selftest")]
    fn extra_args(&self, cmd: &mut Command) {
        if let Some(layers) = &self.cfg.selftest_layers {
            cmd.arg("--layers").arg(layers);
        }
    }

    #[cfg(not(feature = "sandbox-selftest"))]
    fn extra_args(&self, _cmd: &mut Command) {}
}

struct InFlight<'a>(&'a Counters);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Reads up to `cap` bytes; the flag says whether the stream had more.
async fn read_capped(mut r: impl tokio::io::AsyncRead + Unpin, cap: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match r.read(&mut chunk).await {
            Ok(0) | Err(_) => return (buf, false),
            Ok(n) => {
                if buf.len() + n > cap {
                    buf.extend_from_slice(&chunk[..cap.saturating_sub(buf.len())]);
                    return (buf, true);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        }
    }
}

#[cfg(unix)]
fn exit_info(s: &std::process::ExitStatus) -> ExitInfo {
    use std::os::unix::process::ExitStatusExt;
    ExitInfo {
        code: s.code(),
        signal: s.signal(),
    }
}

#[cfg(not(unix))]
fn exit_info(s: &std::process::ExitStatus) -> ExitInfo {
    ExitInfo {
        code: s.code(),
        signal: None,
    }
}

#[cfg(test)]
mod dir_tests {
    #[test]
    fn concurrent_private_dirs_are_unique() {
        let dirs: Vec<_> = (0..32)
            .map(|_| std::thread::spawn(super::create_private_dir))
            .map(|h| h.join().unwrap().unwrap())
            .collect();
        let mut uniq = dirs.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), dirs.len());
        for d in &dirs {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(d).unwrap().permissions().mode() & 0o777,
                    0o700
                );
            }
            std::fs::remove_dir(d).unwrap();
        }
    }
}
