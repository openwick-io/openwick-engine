//! The body of the `openwick-runner` binary: parse arguments, lock down, read one job, run it, print the result.
use std::io::{Read, Write};

use openwick_script::{run_project_in_current_thread, Limits, Project, RunResult, ScriptError};

use crate::config::{LockdownConfig, LockdownReport};
use crate::protocol::{read_frame, Job, EXIT_SETUP, MAX_JOB_BYTES};

#[derive(Debug, Clone)]
pub struct RunnerArgs {
    pub lockdown: LockdownConfig,
    pub insecure_dev: bool,
    pub limits: Limits,
}

pub const USAGE: &str =
    "usage: openwick-runner [--memory-mb N] [--cpu-secs N] [--nofile N] [--stack-mb N] \
[--wall-ms N] [--require-landlock] [--insecure-dev]\n\
Reads one length-prefixed JSON job on stdin and writes one RunResult JSON on stdout.";

pub fn parse_args(args: &[String]) -> Result<RunnerArgs, String> {
    let mut a = RunnerArgs {
        lockdown: LockdownConfig::default(),
        insecure_dev: false,
        limits: Limits::default(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut num = |name: &str| -> Result<u64, String> {
            it.next()
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| format!("{name} needs a number"))
        };
        match arg.as_str() {
            "--memory-mb" => a.lockdown.memory_bytes = num("--memory-mb")?.saturating_mul(1 << 20),
            "--cpu-secs" => a.lockdown.cpu_secs = num("--cpu-secs")?.max(1),
            "--nofile" => a.lockdown.nofile = num("--nofile")?,
            "--stack-mb" => a.lockdown.stack_bytes = num("--stack-mb")?.saturating_mul(1 << 20),
            "--wall-ms" => {
                a.limits.wall_clock = std::time::Duration::from_millis(num("--wall-ms")?)
            }
            "--require-landlock" => a.lockdown.require_landlock = true,
            "--insecure-dev" => a.insecure_dev = true,
            #[cfg(feature = "sandbox-selftest")]
            "--layers" => {
                let v = it.next().ok_or("--layers needs a list")?;
                a.lockdown.layers = crate::config::Layers {
                    rlimits: v.split(',').any(|x| x == "rlimits"),
                    landlock: v.split(',').any(|x| x == "landlock"),
                    seccomp: v.split(',').any(|x| x == "seccomp"),
                };
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(a)
}

#[cfg(target_os = "linux")]
fn lock_down(args: &RunnerArgs) -> Result<LockdownReport, String> {
    crate::lockdown::apply(&args.lockdown).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
fn lock_down(args: &RunnerArgs) -> Result<LockdownReport, String> {
    if args.insecure_dev {
        Ok(LockdownReport {
            landlock: "Off".into(),
            ..Default::default()
        })
    } else {
        Err(
            "this platform has no sandbox implementation; refusing to run untrusted code \
             (pass --insecure-dev for local development only)"
                .into(),
        )
    }
}

fn fail(msg: &str) -> i32 {
    let _ = writeln!(std::io::stderr(), "openwick-runner: {msg}");
    EXIT_SETUP
}

/// Runs the whole runner protocol and returns the process exit code.
pub fn run_main(args: &[String]) -> i32 {
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    // 1-3: lock down BEFORE the job is read or parsed.
    let report = match lock_down(&args) {
        Ok(r) => r,
        Err(e) => return fail(&format!("lock-down failed: {e}")),
    };
    let _ = writeln!(std::io::stderr(), "{}", report.to_line());

    let frame = match read_frame(&mut std::io::stdin().lock(), MAX_JOB_BYTES) {
        Ok(f) => f,
        Err(e) => return fail(&format!("cannot read job: {e}")),
    };
    let mut job: Job = match serde_json::from_slice(&frame) {
        Ok(j) => j,
        Err(e) => return fail(&format!("malformed job: {e}")),
    };
    drop(frame);

    #[cfg(feature = "sandbox-selftest")]
    if let Some(name) = &job.selftest {
        return crate::selftest::run(name);
    }

    let project = match job.files {
        Some(files) => files,
        None => Project::single(std::mem::take(&mut job.source)),
    };
    let result: RunResult = run_project_in_current_thread(&project, &job.input, &args.limits);
    let json = match serde_json::to_vec(&result) {
        Ok(j) => j,
        Err(_) => serde_json::to_vec(&RunResult::failed(
            job.input.bars.len(),
            ScriptError::new("Internal engine error", None),
        ))
        .unwrap_or_default(),
    };
    let mut out = std::io::stdout().lock();
    if out.write_all(&json).and_then(|_| out.flush()).is_err() {
        return EXIT_SETUP;
    }
    0
}

/// Reads all of `r` (helper for tests).
pub fn read_all(r: &mut impl Read) -> Vec<u8> {
    let mut v = vec![];
    let _ = r.read_to_end(&mut v);
    v
}
