//! `openwick-runner`: executes ONE untrusted script job in a locked-down process. See the `openwick-sandbox`
//! crate docs and docs/SANDBOX.md. Not meant to be run by hand except for development.
use std::alloc::{GlobalAlloc, Layout, System};

use openwick_sandbox::{runner, EXIT_OOM};

/// Allocator that turns "out of memory" (allocation failure under `RLIMIT_AS`) into a clean, recognisable exit
/// code instead of an abort: the supervisor reports it as a memory-limit error.
struct ExitOnOom;

#[cold]
fn oom() -> ! {
    // SAFETY: `_exit` is async-signal-safe and allocates nothing.
    unsafe { libc::_exit(EXIT_OOM) }
}

unsafe impl GlobalAlloc for ExitOnOom {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if p.is_null() {
            oom()
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if p.is_null() {
            oom()
        }
        p
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = System.realloc(p, l, new);
        if q.is_null() {
            oom()
        }
        q
    }
}

#[global_allocator]
static ALLOC: ExitOnOom = ExitOnOom;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(runner::run_main(&args));
}
