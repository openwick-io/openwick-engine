//! # openwick-sandbox
//!
//! The second layer of defence for running untrusted creator scripts: a hardened worker process
//! (`openwick-runner`) and an async [`Supervisor`] hosts use to drive it. See `docs/SANDBOX.md`.
//!
//! * [`Supervisor::run`] takes a [`Job`] and always returns a [`RunResult`](openwick_script::RunResult): crashes,
//!   kills and limit hits become a generic `error` (never host details).
//! * The runner locks itself down (`no_new_privs`, rlimits, Landlock, seccomp-bpf) before it parses the job.
//!   This only exists on Linux: elsewhere the runner refuses to run unless `--insecure-dev` is passed.
pub mod config;
pub mod protocol;
pub mod runner;
mod supervisor;

#[cfg(target_os = "linux")]
pub mod lockdown;
#[cfg(feature = "sandbox-selftest")]
pub mod selftest;

pub use config::{Layers, LockdownConfig, LockdownReport};
pub use protocol::{Job, EXIT_OOM, EXIT_SETUP, MAX_JOB_BYTES};
pub use supervisor::{ExitInfo, RawRun, Supervisor, SupervisorConfig};
