//! Process-sandbox integration tests (Linux). They run the real `openwick-runner` binary, built with the
//! test-only `sandbox-selftest` feature, through the real `Supervisor`.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use openwick_sandbox::protocol::encode_frame;
use openwick_sandbox::{Job, RawRun, Supervisor, SupervisorConfig, EXIT_OOM, EXIT_SETUP};
use openwick_script::{test_utils, Kind, RunInput};

const SIGSYS: i32 = 31;

fn runner() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_openwick-runner"))
}

fn input(kind: Kind, bars: usize) -> RunInput {
    RunInput {
        bars: test_utils::synthetic_bars(bars).into(),
        symbol: "BTCUSDT".into(),
        interval: "1h".into(),
        params: serde_json::json!({}),
        kind,
    }
}

fn job(src: &str) -> Job {
    Job::new(src, input(Kind::Strategy, 300))
}

fn selftest(op: &str) -> Job {
    let mut j = Job::new("", input(Kind::Indicator, 1));
    j.selftest = Some(op.into());
    j
}

fn supervisor(f: impl FnOnce(&mut SupervisorConfig)) -> Supervisor {
    let mut cfg = SupervisorConfig::new(runner());
    f(&mut cfg);
    Supervisor::new(cfg).unwrap()
}

async fn raw(layers: Option<&str>, j: &Job) -> RawRun {
    let s = supervisor(|c| c.selftest_layers = layers.map(String::from));
    s.run_raw(j).await.unwrap()
}

fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[tokio::test]
async fn lockdown_is_fully_active() {
    let s = supervisor(|c| c.require_landlock = true);
    let report = s.probe().await.expect("probe");
    eprintln!("lockdown report: {report:?}");
    assert!(report.no_new_privs, "{report:?}");
    assert!(report.rlimits, "{report:?}");
    assert!(report.seccomp, "{report:?}");
    assert_eq!(report.landlock, "FullyEnforced", "{report:?}");
    assert!(report.landlock_abi >= 1);
    assert!(report.is_full());
}

#[tokio::test]
async fn normal_jobs_succeed_after_lockdown_and_match_in_process_results() {
    // Proves the seccomp allowlist is sufficient: every example, full lock-down, identical results.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let s = supervisor(|_| {});
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "star") {
            continue; // subdirectories such as examples/projects
        }
        let src = std::fs::read_to_string(&p).unwrap();
        let kind = if src.starts_with("# kind: strategy") {
            Kind::Strategy
        } else {
            Kind::Indicator
        };
        let inp = input(kind, 2000);
        let remote = s.run(&Job::new(&src, inp.clone())).await;
        assert!(
            remote.error.is_none(),
            "{}: {:?}",
            p.display(),
            remote.error
        );
        let mut local = openwick_script::run(&src, &inp);
        let mut remote = remote;
        local.duration_ms = 0;
        remote.duration_ms = 0;
        if local != remote {
            let (a, b) = (
                serde_json::to_value(&local).unwrap(),
                serde_json::to_value(&remote).unwrap(),
            );
            for k in a.as_object().unwrap().keys() {
                if a[k] != b[k] {
                    let (x, y) = (a[k].to_string(), b[k].to_string());
                    let i = x
                        .chars()
                        .zip(y.chars())
                        .position(|(p, q)| p != q)
                        .unwrap_or(0);
                    panic!(
                        "{}: key {k} differs at {i}: {} vs {}",
                        p.display(),
                        &x[i.saturating_sub(40)..(i + 60).min(x.len())],
                        &y[i.saturating_sub(40)..(i + 60).min(y.len())]
                    );
                }
            }
        }
        n += 1;
    }
    assert_eq!(n, 24);
}

#[tokio::test]
async fn script_errors_pass_through_unchanged() {
    let s = supervisor(|_| {});
    let r = s.run(&job("x = 1\nfail('nope')")).await;
    let e = r.error.unwrap();
    assert_eq!(e.message, "fail: nope");
    assert_eq!(e.line, Some(2));
}

#[tokio::test]
async fn forbidden_operations_kill_the_process() {
    let marker = "/tmp/openwick-selftest-should-not-exist";
    let _ = std::fs::remove_file(marker);
    for op in [
        "open_passwd",
        "create_file",
        "socket",
        "connect",
        "fork",
        "execve",
        "ptrace",
        "mmap_exec",
        "kill_parent",
        "write_fd3",
    ] {
        let r = raw(None, &selftest(op)).await;
        assert_eq!(
            r.exit.signal,
            Some(SIGSYS),
            "{op} must be killed by seccomp (SIGSYS); got {:?} stdout={:?}",
            r.exit,
            String::from_utf8_lossy(&r.stdout)
        );
        assert!(r.stdout.is_empty(), "{op} must not get to report anything");
    }
    assert!(!std::path::Path::new(marker).exists());
}

#[tokio::test]
async fn the_selftest_baseline_survives() {
    // sanity: the harness itself works (a harmless op is allowed and reports)
    let r = raw(None, &selftest("noop")).await;
    assert_eq!(r.exit.code, Some(0), "{r:?}");
    assert!(String::from_utf8_lossy(&r.stdout).starts_with("allowed"));
}

#[tokio::test]
async fn landlock_alone_denies_filesystem_access() {
    // Layer in isolation: no seccomp, so the syscall happens and the kernel (Landlock) refuses it.
    for op in ["open_passwd", "create_file"] {
        let r = raw(Some("rlimits,landlock"), &selftest(op)).await;
        assert_eq!(r.exit.code, Some(0), "{op}: {r:?}");
        let out = String::from_utf8_lossy(&r.stdout).to_string();
        assert!(
            out.starts_with(&format!("denied errno={}", libc::EACCES)),
            "{op}: {out}"
        );
    }
    // and without Landlock the same open succeeds (so the denial above is Landlock's doing)
    if std::path::Path::new("/etc/passwd").exists() {
        let r = raw(Some("rlimits"), &selftest("open_passwd")).await;
        assert!(
            String::from_utf8_lossy(&r.stdout).starts_with("allowed"),
            "{r:?}"
        );
    }
}

#[tokio::test]
async fn landlock_alone_denies_network_connect_when_the_kernel_supports_it() {
    let abi = openwick_sandbox::lockdown::landlock_abi();
    if abi < 4 {
        eprintln!("skipping: Landlock ABI {abi} has no network rules");
        return;
    }
    let r = raw(Some("rlimits,landlock"), &selftest("connect")).await;
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    assert!(
        out.starts_with(&format!("denied errno={}", libc::EACCES)),
        "{out} {r:?}"
    );
}

#[tokio::test]
async fn seccomp_alone_kills_forbidden_syscalls() {
    for op in ["socket", "fork", "execve", "open_passwd"] {
        let r = raw(Some("seccomp"), &selftest(op)).await;
        assert_eq!(r.exit.signal, Some(SIGSYS), "{op}: {r:?}");
    }
}

#[tokio::test]
async fn rlimits_alone_block_process_creation() {
    if is_root() {
        eprintln!("skipping: RLIMIT_NPROC does not apply to root");
        return;
    }
    let r = raw(Some("rlimits"), &selftest("fork")).await;
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    assert!(
        out.starts_with(&format!("denied errno={}", libc::EAGAIN)),
        "{out} {r:?}"
    );
}

#[tokio::test]
async fn environment_is_cleared_and_cwd_is_empty() {
    let r = raw(Some(""), &selftest("env")).await;
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).trim(),
        "env errno=0",
        "{r:?}"
    );
    let r = raw(Some(""), &selftest("cwd_entries")).await;
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).trim(),
        "cwd errno=0",
        "{r:?}"
    );
}

#[tokio::test]
async fn crashes_are_contained_and_reported_generically() {
    let s = supervisor(|_| {});
    for op in ["segv", "abort"] {
        let r = s.run(&selftest(op)).await;
        assert_eq!(
            r.error.as_ref().unwrap().message,
            "Script was terminated",
            "{op}"
        );
    }
    // the supervisor is still healthy afterwards
    assert!(s.run(&job("plot('a', close)")).await.error.is_none());
}

#[tokio::test]
async fn wall_clock_timeout_kills_the_runner() {
    let s = supervisor(|c| c.timeout = Duration::from_millis(400));
    let t = Instant::now();
    // the interpreter's own budget (2 s) is longer than the supervisor's timeout: the process layer must win
    let r = s
        .run(&job(
            "for i in range(1000000):\n    for j in range(1000000):\n        pass",
        ))
        .await;
    assert_eq!(r.error.unwrap().message, "Script exceeded its time limit");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    let raw = s
        .run_raw(&job(
            "for i in range(1000000):\n    for j in range(1000000):\n        pass",
        ))
        .await
        .unwrap();
    assert!(raw.timed_out);
}

#[tokio::test]
async fn cpu_limit_stops_a_cpu_hog_even_if_the_interpreter_budget_were_ignored() {
    let s = supervisor(|c| {
        c.cpu_limit_secs = 1;
        c.script_time_limit = Duration::from_secs(30);
        c.timeout = Duration::from_secs(60);
    });
    let r = s
        .run_raw(&job(
            "for i in range(1000000):\n    for j in range(1000000):\n        pass",
        ))
        .await
        .unwrap();
    // RLIMIT_CPU fires (SIGXCPU) at 1 s of CPU time; the interpreter's own budget is set far higher here
    assert_eq!(r.exit.signal, Some(libc::SIGXCPU), "{r:?}");
    let res = s
        .run(&job(
            "for i in range(1000000):\n    for j in range(1000000):\n        pass",
        ))
        .await;
    assert_eq!(res.error.unwrap().message, "Script exceeded its time limit");
}

#[tokio::test]
async fn memory_bombs_hit_rlimit_as_and_are_reported_as_limit_errors() {
    let s = supervisor(|c| c.memory_limit = 256 * 1024 * 1024);
    for src in [
        "x = 'a' * 1000000000\nprint(len(x))",
        "x = [0] * 200000000\nprint(len(x))",
    ] {
        let raw = s.run_raw(&job(src)).await.unwrap();
        assert_eq!(raw.exit.code, Some(EXIT_OOM), "{src}: {raw:?}");
        let r = s.run(&job(src)).await;
        assert_eq!(
            r.error.unwrap().message,
            "Script exceeded its memory limit",
            "{src}"
        );
    }
    // a script that stays inside the limits is unaffected
    assert!(s
        .run(&job("x = [0.0] * 1000\nprint(len(x))"))
        .await
        .error
        .is_none());
}

#[tokio::test]
async fn concurrency_limit_is_respected() {
    let s = Arc::new(supervisor(|c| c.max_concurrency = 2));
    let mut handles = vec![];
    for _ in 0..8 {
        let s = s.clone();
        handles.push(tokio::spawn(async move {
            // ~50-100 ms of work each, so jobs overlap
            s.run(&job(
                "t = 0\nfor i in range(20000):\n    t += i\nplot('a', close)",
            ))
            .await
        }));
    }
    for h in handles {
        assert!(h.await.unwrap().error.is_none());
    }
    assert!(s.peak_in_flight() <= 2, "peak {}", s.peak_in_flight());
    assert!(s.peak_in_flight() >= 1);
}

#[tokio::test]
async fn output_size_is_capped() {
    let s = supervisor(|c| c.max_output_bytes = 1000);
    let r = s.run(&job("plot('a', close)")).await;
    assert_eq!(r.error.unwrap().message, "Script output was too large");
}

#[tokio::test]
async fn oversized_jobs_are_refused_by_supervisor_and_runner() {
    let s = supervisor(|_| {});
    let big = Job::new("x = 1", input(Kind::Indicator, 1));
    let mut big = big;
    big.source = format!("# {}", "a".repeat(9 * 1024 * 1024));
    let r = s.run(&big).await;
    assert_eq!(r.error.unwrap().message, "Script could not be run");

    // a hostile supervisor stand-in announcing a 100 MB frame: the runner refuses without reading it
    let mut child = Command::new(runner())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&(100_000_000u32).to_be_bytes())
        .ok();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(EXIT_SETUP));
    assert!(out.stdout.is_empty());
}

#[tokio::test]
async fn malformed_jobs_exit_cleanly() {
    for payload in [
        &b"not json"[..],
        &b"{}"[..],
        &b"\xff\xfe"[..],
        &b"[1,2,3]"[..],
    ] {
        let mut child = Command::new(runner())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&encode_frame(payload))
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(EXIT_SETUP), "{payload:?}");
        assert!(out.stdout.is_empty());
    }
    // truncated frame
    let mut child = Command::new(runner())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut f = encode_frame(b"{\"source\":\"x\"}");
    f.truncate(8);
    child.stdin.take().unwrap().write_all(&f).unwrap();
    assert_eq!(
        child.wait_with_output().unwrap().status.code(),
        Some(EXIT_SETUP)
    );
}

#[tokio::test]
async fn missing_runner_is_reported_generically() {
    let s = Supervisor::new(SupervisorConfig::new("/nonexistent/openwick-runner")).unwrap();
    let r = s.run(&job("x = 1")).await;
    let msg = r.error.unwrap().message;
    assert_eq!(msg, "Script could not be run");
    assert!(!msg.contains("nonexistent"));
}

#[tokio::test]
async fn host_file_descriptors_are_not_inherited() {
    // keep a file open without CLOEXEC in the host, then check the runner cannot write to it (fd 3 is killed by
    // the seccomp rule on write; with the layers off we can see the descriptor is simply not there)
    let f = std::fs::File::open("/etc/hostname")
        .or_else(|_| std::fs::File::open("/etc/passwd"))
        .unwrap();
    use std::os::fd::AsRawFd;
    let fd = f.as_raw_fd();
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
    }
    let r = raw(Some("rlimits"), &selftest("write_fd3")).await;
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    // fd numbers differ between hosts: whatever it is, the runner closed everything above 2, so a write to 3 fails
    assert!(
        out.starts_with("denied errno=9"),
        "{out} {r:?} (host fd {fd})"
    );
}

fn three_file_project() -> openwick_script::Project {
    openwick_script::Project::from_files([
        (
            "main.star",
            "load('lib/signals.star', 'cross')\nload('lib/filters.star', fast='ema_fast')\n\
             f = fast(close, 8)\ns = ema(close, 21)\nplot('f', f)\nplot('s', s)\ncross(f, s)\nprint('main done')\n",
        ),
        (
            "lib/signals.star",
            "load('lib/filters.star', 'ema_fast')\nprint('signals loaded')\n\
             def cross(a, b):\n    up = crossover(a, b)\n    for i in range(len(a)):\n        if up[i]:\n            signal(i, 'buy', note='x')\n",
        ),
        (
            "lib/filters.star",
            "print('filters loaded')\ndef ema_fast(s, n):\n    return ema(s, n)\n",
        ),
    ])
}

#[tokio::test]
async fn multi_file_projects_run_under_full_lockdown_and_match_in_process_results() {
    let s = supervisor(|c| c.require_landlock = true);
    let p = three_file_project();
    let inp = input(Kind::Strategy, 1500);
    let mut remote = s.run_project(p.clone(), inp.clone()).await;
    let mut local = openwick_script::run_project(&p, &inp);
    assert!(remote.error.is_none(), "{:?}", remote.error);
    assert_eq!(
        remote.logs,
        ["filters loaded", "signals loaded", "main done"]
    );
    assert_eq!(remote.plots.len(), 2);
    assert!(!remote.signals.is_empty());
    remote.duration_ms = 0;
    local.duration_ms = 0;
    // (`index` is not serialised, so compare the wire form)
    assert_eq!(
        serde_json::to_value(&local).unwrap(),
        serde_json::to_value(&remote).unwrap()
    );
    // also through the lower-level Job API
    let again = s.run(&Job::project(p, inp)).await;
    assert_eq!(again.logs, remote.logs);
}

#[tokio::test]
async fn project_errors_name_the_file_and_nothing_else_leaks() {
    use openwick_script::Project;
    let s = supervisor(|_| {});
    let run = |files: Vec<(&'static str, &'static str)>| {
        s.run_project(Project::from_files(files), input(Kind::Strategy, 50))
    };
    let e = run(vec![
        ("main.star", "load('lib/a.star', 'f')\n"),
        ("lib/a.star", "x = 1\n\nfail('inside lib')\nf = 1\n"),
    ])
    .await
    .error
    .unwrap();
    assert_eq!(e.file.as_deref(), Some("lib/a.star"));
    assert_eq!(e.line, Some(3));
    assert!(e.message.contains("inside lib"));

    // the runner has no file system to load from: every escape attempt is an unknown module
    for path in [
        "../etc/passwd",
        "/etc/passwd",
        "lib/A.star",
        "lib\\\\a.star",
        "main.star ",
    ] {
        let main: &'static str = Box::leak(format!("load('{path}', 'x')\n").into_boxed_str());
        let e = run(vec![("main.star", main), ("lib/a.star", "x = 1")])
            .await
            .error
            .unwrap();
        assert!(
            e.message.contains("unknown module"),
            "{path}: {}",
            e.message
        );
        assert!(
            !e.message.contains("passwd") || e.message.contains("etc/passwd\""),
            "{}",
            e.message
        );
    }

    let e = run(vec![
        ("main.star", "load('a.star', 'x')\n"),
        ("a.star", "load('main.star', 'x')\nx = 1\n"),
    ])
    .await
    .error
    .unwrap();
    assert_eq!(e.message, "Cyclic load: main.star -> a.star -> main.star");
}

#[tokio::test]
async fn job_files_win_over_source_and_source_may_be_omitted() {
    let s = supervisor(|_| {});
    let inp = input(Kind::Indicator, 20);
    // raw JSON, `source` absent
    let j: Job = serde_json::from_value(serde_json::json!({
        "files": {"main.star": "print('from files')"},
        "input": inp,
    }))
    .unwrap();
    assert_eq!(s.run(&j).await.logs, ["from files"]);
    // `source` present as well: ignored
    let j: Job = serde_json::from_value(serde_json::json!({
        "source": "print('from source')",
        "files": {"main.star": "print('from files')"},
        "input": inp,
    }))
    .unwrap();
    assert_eq!(s.run(&j).await.logs, ["from files"]);
    // no `files`: single source as before
    let j: Job =
        serde_json::from_value(serde_json::json!({"source": "print('src')", "input": inp}))
            .unwrap();
    assert_eq!(s.run(&j).await.logs, ["src"]);
    // invalid projects are rejected inside the runner
    let many: std::collections::BTreeMap<String, String> = (0..51)
        .map(|i| {
            (
                if i == 0 {
                    "main.star".to_string()
                } else {
                    format!("f{i}.star")
                },
                "x = 1".to_string(),
            )
        })
        .collect();
    let r = s
        .run_project(openwick_script::Project { files: many }, inp.clone())
        .await;
    assert!(r.error.unwrap().message.contains("Too many files"));
    let r = s
        .run_project(
            openwick_script::Project::from_files([
                ("main.star", "x = 1"),
                ("../evil.star", "x = 1"),
            ]),
            inp,
        )
        .await;
    assert!(r.error.unwrap().message.contains("Invalid file path"));
}
