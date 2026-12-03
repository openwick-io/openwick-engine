//! Lock-down configuration and report types (platform independent).

/// Which layers to apply. Everything is on by default; only the self-test build lets tests pick subsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layers {
    pub rlimits: bool,
    pub landlock: bool,
    pub seccomp: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Self {
            rlimits: true,
            landlock: true,
            seccomp: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockdownConfig {
    /// `RLIMIT_AS` in bytes (address space).
    pub memory_bytes: u64,
    /// `RLIMIT_CPU` in seconds (soft; the hard limit is one second later).
    pub cpu_secs: u64,
    /// `RLIMIT_NOFILE`.
    pub nofile: u64,
    /// Stack the interpreter may grow to (`RLIMIT_STACK`).
    pub stack_bytes: u64,
    /// Fail (instead of continuing) when Landlock is not fully enforced.
    pub require_landlock: bool,
    pub layers: Layers,
}

impl Default for LockdownConfig {
    fn default() -> Self {
        Self {
            memory_bytes: 512 * 1024 * 1024,
            cpu_secs: 5,
            nofile: 8,
            stack_bytes: 64 * 1024 * 1024,
            require_landlock: false,
            layers: Layers::default(),
        }
    }
}

/// What was actually enforced. Printed by the runner on stderr and parsed by the supervisor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LockdownReport {
    pub no_new_privs: bool,
    pub rlimits: bool,
    /// `FullyEnforced`, `PartiallyEnforced`, `NotEnforced` or `Off`.
    pub landlock: String,
    /// Landlock ABI the kernel offers (`0` = unsupported), e.g. `6`.
    pub landlock_abi: u32,
    pub seccomp: bool,
}

impl LockdownReport {
    /// All three layers fully active.
    pub fn is_full(&self) -> bool {
        self.no_new_privs && self.rlimits && self.landlock == "FullyEnforced" && self.seccomp
    }

    pub fn to_line(&self) -> String {
        format!(
            "openwick-runner: lockdown no_new_privs={} rlimits={} landlock={} landlock_abi={} seccomp={}",
            self.no_new_privs as u8, self.rlimits as u8, self.landlock, self.landlock_abi, self.seccomp as u8
        )
    }

    pub fn from_line(line: &str) -> Option<Self> {
        let rest = line.strip_prefix("openwick-runner: lockdown ")?;
        let mut r = Self::default();
        for kv in rest.split_whitespace() {
            let (k, v) = kv.split_once('=')?;
            match k {
                "no_new_privs" => r.no_new_privs = v == "1",
                "rlimits" => r.rlimits = v == "1",
                "landlock" => r.landlock = v.to_string(),
                "landlock_abi" => r.landlock_abi = v.parse().ok()?,
                "seccomp" => r.seccomp = v == "1",
                _ => {}
            }
        }
        Some(r)
    }
}
