//! Resource limits for one script run. These are the *first* layer of defence (inside the interpreter);
//! the process sandbox (`openwick-sandbox`) is the second and does not trust these.
use std::time::Duration;

/// Max size of one script file (bytes).
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// The entry file of a project.
pub const ENTRY_FILE: &str = "main.star";
/// Max number of files in a project.
pub const MAX_PROJECT_FILES: usize = 50;
/// Max total size of all files of a project (bytes).
pub const MAX_PROJECT_BYTES: usize = 256 * 1024;
/// Max number of `/`-separated segments in a file path.
pub const MAX_PATH_DEPTH: usize = 4;
/// Max length of a file path (bytes).
pub const MAX_PATH_BYTES: usize = 200;
/// Max heap growth (bytes, garbage included, beyond the input series) while a *loaded* module's top level runs.
/// Loaded modules are frozen so other files can use their values, and freezing recurses over value depth: this cap
/// bounds how deep a frozen value can be, hence the native stack freezing needs (see docs/SANDBOX.md). Work done
/// inside functions that `main.star` calls is not affected: it runs on main's heap.
pub const MAX_MODULE_TOPLEVEL_BYTES: usize = 512 * 1024;
/// Max input bars.
pub const MAX_BARS: usize = 20_000;
pub const MAX_PLOTS: usize = 20;
pub const MAX_HLINES: usize = 10;
pub const MAX_SIGNALS: usize = 5000;
pub const MAX_LOG_LINES: usize = 100;
pub const MAX_LOG_CHARS: usize = 500;
/// Largest `n` accepted by the series helpers.
pub const MAX_LEN: usize = 5000;
/// Largest number of items `range()` may produce.
pub const MAX_RANGE: i64 = 1_000_000;
/// Longest `param()` string accepted from the host.
pub const MAX_PARAM_STRING: usize = 1000;

/// Per-run limits. [`Limits::default`] is what the Openwick server uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Step budget. One tick is one function call (script or native) or one loop back-edge, counted by the
    /// interpreter itself and checked every 1000 ticks.
    pub max_ticks: u64,
    /// Interpreter heap budget in bytes (best effort: checked periodically, native containers are not fully
    /// accounted; the process layer's RLIMIT_AS is the hard cap).
    pub max_heap_bytes: usize,
    /// Maximum depth of the script call stack.
    pub max_callstack: usize,
    /// Wall-clock budget (checked together with the step budget).
    pub wall_clock: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_ticks: 10_000_000,
            max_heap_bytes: 128 * 1024 * 1024,
            max_callstack: 50,
            wall_clock: Duration::from_secs(2),
        }
    }
}
