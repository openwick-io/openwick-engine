//! Wire format between the supervisor and the runner.
//!
//! * stdin: one frame = 4-byte big-endian length, then that many bytes of JSON ([`Job`]). At most
//!   [`MAX_JOB_BYTES`].
//! * stdout: the [`RunResult`](openwick_script::RunResult) as plain JSON, then EOF.
//! * stderr: free-form diagnostics (one `openwick-runner: lockdown ...` line), captured and capped by the
//!   supervisor; never forwarded to users.
use std::io::{self, Read, Write};

use openwick_script::{Project, RunInput};
use serde::{Deserialize, Serialize};

/// Largest accepted job frame.
pub const MAX_JOB_BYTES: usize = 8 * 1024 * 1024;

/// Exit code of a runner that ran out of memory (allocation failed under `RLIMIT_AS`).
pub const EXIT_OOM: i32 = 75;
/// Exit code of a runner that could not start (bad arguments, lock-down failed, malformed job).
pub const EXIT_SETUP: i32 = 70;

/// What the runner executes.
///
/// Either a single `source`, or a multi-file project in `files` (a JSON object of path -> source, entry
/// `main.star`). When `files` is present it wins and `source` is ignored (it may be omitted); the runner does not
/// try to reconcile the two. A job without `files` runs as the one-file project `{"main.star": source}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Project>,
    pub input: RunInput,
    /// Test-only: an operation to attempt instead of running the script (feature `sandbox-selftest`).
    #[cfg(feature = "sandbox-selftest")]
    #[serde(default)]
    pub selftest: Option<String>,
}

impl Job {
    pub fn new(source: impl Into<String>, input: RunInput) -> Self {
        Self {
            source: source.into(),
            files: None,
            input,
            #[cfg(feature = "sandbox-selftest")]
            selftest: None,
        }
    }

    /// A job that runs a multi-file project.
    pub fn project(files: Project, input: RunInput) -> Self {
        Self {
            source: String::new(),
            files: Some(files),
            input,
            #[cfg(feature = "sandbox-selftest")]
            selftest: None,
        }
    }
}

pub fn encode_frame(payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(payload.len() + 4);
    v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

pub fn write_frame(w: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    w.write_all(&encode_frame(payload))
}

/// Reads one frame, refusing anything larger than `max` before allocating it.
pub fn read_frame(r: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "job frame too large",
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_cap() {
        let f = encode_frame(b"hello");
        assert_eq!(read_frame(&mut &f[..], 100).unwrap(), b"hello");
        assert!(read_frame(&mut &f[..], 3).is_err());
        assert!(read_frame(&mut &[0u8, 0, 0][..], 100).is_err()); // truncated header
        let huge = (u32::MAX).to_be_bytes();
        assert!(read_frame(&mut &huge[..], MAX_JOB_BYTES).is_err());
    }
}
