//! Compiling and executing a script under [`Limits`].
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use openwick_backtest::{Config, Fill, Side};
use starlark::analysis::AstModuleLint;
use starlark::environment::{Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect, DialectTypes};
use starlark::values::{Heap, Value};
use starlark::PrintHandler;
use web_time::Instant;

use crate::builtins::{push_log, register, Ctx, Outputs};
use crate::limits::*;
use crate::{Bar, Kind, RunInput, RunResult, ScriptError};

/// The only file name a script ever has. Keeps host paths out of every diagnostic.
const FILE_NAME: &str = "script.star";

/// Standard Starlark with `load()` disabled and top-level statements and f-strings enabled.
fn dialect() -> Dialect {
    Dialect {
        enable_def: true,
        enable_lambda: true,
        enable_load: false,
        enable_keyword_only_arguments: false,
        enable_positional_only_arguments: false,
        enable_types: DialectTypes::Disable,
        enable_load_reexport: false,
        enable_top_level_stmt: true,
        enable_f_strings: true,
        ..Dialect::Standard
    }
}

fn globals() -> &'static Globals {
    static G: OnceLock<Globals> = OnceLock::new();
    G.get_or_init(|| {
        let mut b = GlobalsBuilder::standard();
        // `print` is captured into `RunResult.logs` through our print handler. No other extensions: no json,
        // no struct/record/enum constructors, no debugging helpers.
        LibraryExtension::Print.add(&mut b);
        register(&mut b);
        b.build()
    })
}

fn clamp_message(s: &str) -> String {
    let first: String = s.chars().take(400).collect();
    first
}

/// Converts an interpreter error into the user-facing form: friendly text for budget errors, line number from
/// the diagnostic span, never a path or a source excerpt.
fn script_error(e: &starlark::Error) -> ScriptError {
    let line = e.span().map(|s| s.resolve_span().begin.line + 1);
    let raw = e.without_diagnostic().to_string();
    let message = if raw.contains("ticks has been exceeded") {
        "Script exceeded the step limit (too many loop iterations or function calls)".to_string()
    } else if raw.contains("Heap memory limit") {
        "Script exceeded the memory limit".to_string()
    } else if raw.contains("Evaluation cancelled") {
        "Script exceeded the time limit".to_string()
    } else if raw.contains("call stack overflow") {
        "Too many nested function calls (recursion is not allowed)".to_string()
    } else {
        // Strip a trailing "Traceback ..." block if present; keep the first meaningful line.
        let first = raw
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with("Traceback"))
            .unwrap_or("Runtime error");
        clamp_message(first.trim_start_matches("error: "))
    };
    ScriptError::new(message, line)
}

fn parse(source: &str) -> Result<AstModule, ScriptError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(ScriptError::new(
            format!("Script is too large (max {} KiB)", MAX_SOURCE_BYTES / 1024),
            None,
        ));
    }
    crate::guard::check(source)?;
    AstModule::parse(FILE_NAME, source.to_owned(), &dialect()).map_err(|e| script_error(&e))
}

/// Syntax check without running (also rejects `load()`, oversized sources and unknown top-level names).
pub fn compile(source: &str) -> Result<(), ScriptError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let spawned = std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(INTERPRETER_STACK_BYTES)
                .spawn_scoped(s, || compile_in_current_thread(source))
                .map(|h| h.join())
        });
        match spawned {
            Ok(Ok(r)) => r,
            _ => Err(ScriptError::new("Internal engine error", None)),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        compile_in_current_thread(source)
    }
}

/// [`compile`] without spawning a thread (same stack requirements as [`run_in_current_thread`]).
pub fn compile_in_current_thread(source: &str) -> Result<(), ScriptError> {
    let ast = parse(source)?;
    let names: Vec<String> = INPUT_NAMES.iter().map(|s| s.to_string()).collect();
    let lints = ast.lint(Some(&std::collections::HashSet::from_iter(
        globals()
            .names()
            .map(|n| n.as_str().to_string())
            .chain(names),
    )));
    // Only unresolved names are fatal at compile time; stylistic lints are ignored.
    if let Some(l) = lints.iter().find(|l| l.short_name == "using-undefined") {
        return Err(ScriptError::new(
            l.problem.clone(),
            Some(l.location.resolve_span().begin.line + 1),
        ));
    }
    Ok(())
}

pub(crate) const INPUT_NAMES: [&str; 8] = [
    "open", "high", "low", "close", "volume", "time", "symbol", "interval",
];

struct LogHandler<'a>(&'a RefCell<Outputs>);

impl PrintHandler for LogHandler<'_> {
    fn println(&self, text: &str) -> starlark::Result<()> {
        push_log(&mut self.0.borrow_mut(), text);
        Ok(())
    }
}

/// Runs `source` over `input.bars` with the default [`Limits`].
pub fn run(source: &str, input: &RunInput) -> RunResult {
    run_with_limits(source, input, &Limits::default())
}

/// Stack size of the interpreter thread. The structural guard bounds syntax depth (see [`crate::guard`]); this
/// gives the recursive compiler passes ample room even in unoptimised builds.
pub const INTERPRETER_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Runs with explicit limits. Never panics: an internal panic becomes `"Internal engine error"`.
///
/// On native targets the script runs on a dedicated thread with a [`INTERPRETER_STACK_BYTES`] stack. Hosts that
/// cannot spawn threads (the sandboxed runner after lock-down, wasm) use [`run_in_current_thread`] instead and
/// provide the stack themselves.
pub fn run_with_limits(source: &str, input: &RunInput, limits: &Limits) -> RunResult {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let n = input.bars.len();
        let spawned = std::thread::scope(|s| {
            std::thread::Builder::new()
                .name("openwick-script".into())
                .stack_size(INTERPRETER_STACK_BYTES)
                .spawn_scoped(s, || run_in_current_thread(source, input, limits))
                .map(|h| h.join())
        });
        match spawned {
            Ok(Ok(r)) => r,
            _ => RunResult::failed(n, ScriptError::new("Internal engine error", None)),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        run_in_current_thread(source, input, limits)
    }
}

/// Like [`run_with_limits`] but never spawns a thread. The caller must make sure the current thread has at
/// least [`INTERPRETER_STACK_BYTES`] of stack available (the runner sets `RLIMIT_STACK`).
pub fn run_in_current_thread(source: &str, input: &RunInput, limits: &Limits) -> RunResult {
    let start = Instant::now();
    let n = input.bars.len();
    let r = catch_unwind(AssertUnwindSafe(|| execute(source, input, limits, start)));
    let mut result =
        r.unwrap_or_else(|_| RunResult::failed(n, ScriptError::new("Internal engine error", None)));
    if result.error.is_none() && input.kind == Kind::Strategy {
        result.stats = Some(backtest(input, &result));
    }
    result.duration_ms = start.elapsed().as_millis() as u64;
    result
}

fn backtest(input: &RunInput, result: &RunResult) -> openwick_backtest::Stats {
    let close: Vec<f64> = input.bars.iter().map(|b| b.c).collect();
    let fills: Vec<Fill> = result
        .signals
        .iter()
        .filter_map(|s| {
            Some(Fill {
                index: s.index,
                side: Side::parse(&s.side)?,
                price: s.price,
            })
        })
        .collect();
    openwick_backtest::backtest(&close, &fills, &Config::default())
}

fn floats(bars: &[Bar], f: impl Fn(&Bar) -> f64) -> Vec<f64> {
    bars.iter().map(f).collect()
}

fn execute(source: &str, input: &RunInput, limits: &Limits, start: Instant) -> RunResult {
    let bars = &input.bars[..];
    let n = bars.len();
    if n > MAX_BARS {
        return RunResult::failed(
            n,
            ScriptError::new(format!("Too many bars (max {MAX_BARS})"), None),
        );
    }
    let ast = match parse(source) {
        Ok(a) => a,
        Err(e) => return RunResult::failed(n, e),
    };
    let params = match &input.params {
        serde_json::Value::Object(m) => m.clone(),
        _ => Default::default(),
    };
    let ctx = Ctx {
        time: floats(bars, |b| b.t as f64),
        high: floats(bars, |b| b.h),
        low: floats(bars, |b| b.l),
        close: floats(bars, |b| b.c),
        volume: floats(bars, |b| b.v),
        params,
        out: RefCell::new(Outputs::default()),
    };
    let open = floats(bars, |b| b.o);

    let outcome: Result<(), ScriptError> = Module::with_temp_heap(|module| {
        {
            let heap = module.heap();
            let set = |name: &str, v: &[f64]| module.set(name, alloc_list(heap, v));
            set("open", &open);
            set("high", &ctx.high);
            set("low", &ctx.low);
            set("close", &ctx.close);
            set("volume", &ctx.volume);
            set("time", &ctx.time);
            module.set("symbol", heap.alloc(input.symbol.as_str()));
            module.set("interval", heap.alloc(input.interval.as_str()));
        }
        let handler = LogHandler(&ctx.out);
        let mut eval = Evaluator::new(&module);
        // Starlark's copying GC recurses over value depth: a script that builds `x = [x]` 100k deep would
        // overflow the native stack. Runs are short and the heap budget bounds garbage, so GC stays off.
        eval.disable_gc();
        eval.extra = Some(&ctx);
        eval.set_print_handler(&handler);
        let deadline = limits.wall_clock;
        eval.set_check_cancelled(Box::new(move || start.elapsed() > deadline));
        let setup = eval
            .set_max_callstack_size(limits.max_callstack)
            .and_then(|_| eval.set_max_tick_count(limits.max_ticks))
            .and_then(|_| eval.set_max_heap_size(limits.max_heap_bytes));
        match setup {
            Err(_) => Err(ScriptError::new("Internal engine error", None)),
            Ok(()) => eval
                .eval_module(ast, globals())
                .map(|_| ())
                .map_err(|e| script_error(&e)),
        }
    });

    let out = ctx.out.take();
    let mut result = RunResult {
        bars: n,
        duration_ms: 0,
        logs: out.logs,
        signals: out.signals,
        plots: out.plots,
        hlines: out.hlines,
        stats: None,
        error: None,
    };
    match outcome {
        Err(e) => {
            // A failed run discards its outputs (logs are kept to help debugging).
            result.error = Some(e);
            result.signals.clear();
            result.plots.clear();
            result.hlines.clear();
        }
        Ok(()) => result.signals.sort_by_key(|s| s.index),
    }
    result
}

fn alloc_list<'v>(heap: Heap<'v>, v: &[f64]) -> Value<'v> {
    heap.alloc(starlark::values::list::AllocList(v.iter().copied()))
}
