//! Compiling and executing a script under [`Limits`].
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::OnceLock;

use openwick_backtest::{Config, Fill, Side};
use starlark::analysis::AstModuleLint;
use starlark::codemap::FileSpanRef;
use starlark::environment::{FrozenModule, Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::{BeforeStmtFunc, BeforeStmtFuncDyn, Evaluator, FileLoader};
use starlark::syntax::{AstModule, Dialect, DialectTypes};
use starlark::values::{Heap, Value};
use starlark::PrintHandler;
use web_time::Instant;

use crate::builtins::{push_log, register, Ctx, Outputs};
use crate::limits::*;
use crate::project::show;
use crate::{Bar, Kind, Project, RunInput, RunResult, ScriptError};

/// Standard Starlark with top-level statements and f-strings enabled. `load()` parses, but can only ever name
/// another file of the project (checked before evaluation; see [`load_graph`]).
fn dialect() -> Dialect {
    Dialect {
        enable_def: true,
        enable_lambda: true,
        enable_load: true,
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

/// Remembers the line of the statement being executed. Starlark's step-limit error carries no span of its own
/// (it is raised between statements), so this is what lets us say where the budget ran out.
struct LineTracker(Rc<Cell<usize>>);

impl<'e> BeforeStmtFuncDyn<'e> for LineTracker {
    fn call<'v>(
        &mut self,
        span: FileSpanRef,
        _continued: bool,
        _eval: &mut Evaluator<'v, '_, 'e>,
    ) -> starlark::Result<()> {
        self.0.set(span.resolve_span().begin.line + 1);
        Ok(())
    }
}

fn clamp_message(s: &str) -> String {
    let first: String = s.chars().take(400).collect();
    first
}

/// Converts an interpreter error into the user-facing form: friendly text for budget errors, line number and
/// file from the diagnostic span, never a host path or a source excerpt. `file` is the project path the
/// diagnostic belongs to (`fallback` when the span names none of ours).
fn script_error(e: &starlark::Error, project: &Project, fallback: &str) -> ScriptError {
    let line = e.span().map(|s| s.resolve_span().begin.line + 1);
    let file = e
        .span()
        .map(|s| s.filename())
        .filter(|f| project.files.contains_key(*f))
        .unwrap_or(fallback);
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
    project.tag(ScriptError::new(message, line), file)
}

fn parse(project: &Project, path: &str) -> Result<AstModule, ScriptError> {
    let source = &project.files[path];
    let tag = |e: ScriptError| project.tag(e, path);
    if source.len() > MAX_SOURCE_BYTES {
        return Err(tag(ScriptError::new(
            format!("Script is too large (max {} KiB)", MAX_SOURCE_BYTES / 1024),
            None,
        )));
    }
    crate::guard::check(source).map_err(tag)?;
    AstModule::parse(path, source.to_owned(), &dialect())
        .map_err(|e| script_error(&e, project, path))
}

/// Parses `roots` and everything they `load()`, and returns the parsed modules plus an evaluation order in which
/// every module comes after the modules it loads (post-order, in `load` statement order).
///
/// This is where the project boundary is enforced: a `load()` path must be a key of the project, otherwise
/// "unknown module". Cycles are reported with the path that closes them. Nothing is evaluated here, so module
/// evaluation is never nested (one interpreter at a time: the call-stack limit and native stack use are those of
/// a single-file run) and each module is evaluated at most once.
fn load_graph(
    project: &Project,
    roots: &[&str],
) -> Result<(Vec<String>, HashMap<String, AstModule>), ScriptError> {
    struct G<'a> {
        project: &'a Project,
        asts: HashMap<String, AstModule>,
        order: Vec<String>,
        done: HashSet<String>,
        stack: Vec<String>,
    }
    fn visit(g: &mut G, path: &str) -> Result<(), ScriptError> {
        if g.done.contains(path) {
            return Ok(());
        }
        let ast = parse(g.project, path)?;
        g.stack.push(path.to_string());
        let mut targets = Vec::new();
        for l in ast.loads() {
            let line = l.span.resolve_span().begin.line + 1;
            let target = l.module_id.to_string();
            let err = |m: String| g.project.tag(ScriptError::new(m, Some(line)), path);
            if !g.project.files.contains_key(&target) {
                return Err(err(format!(
                    "load({}): unknown module (only files of this project can be loaded)",
                    show(&target)
                )));
            }
            if let Some(at) = g.stack.iter().position(|p| *p == target) {
                let mut cycle: Vec<&str> = g.stack[at..].iter().map(|s| s.as_str()).collect();
                cycle.push(&target);
                return Err(err(format!("Cyclic load: {}", cycle.join(" -> "))));
            }
            targets.push(target);
        }
        g.asts.insert(path.to_string(), ast);
        for t in targets {
            visit(g, &t)?;
        }
        g.stack.pop();
        g.done.insert(path.to_string());
        g.order.push(path.to_string());
        Ok(())
    }
    let mut g = G {
        project,
        asts: HashMap::new(),
        order: Vec::new(),
        done: HashSet::new(),
        stack: Vec::new(),
    };
    for r in roots {
        visit(&mut g, r)?;
    }
    Ok((g.order, g.asts))
}

fn run_on_big_stack<T: Send>(f: impl FnOnce() -> T + Send, named: Option<&str>) -> Result<T, ()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::scope(|s| {
            let mut b = std::thread::Builder::new().stack_size(INTERPRETER_STACK_BYTES);
            if let Some(n) = named {
                b = b.name(n.into());
            }
            b.spawn_scoped(s, f)
                .map_err(|_| ())
                .and_then(|h| h.join().map_err(|_| ()))
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = named;
        Ok(f())
    }
}

/// Syntax check without running (also rejects unknown `load()` targets, oversized sources and unknown names).
pub fn compile(source: &str) -> Result<(), ScriptError> {
    compile_project(&Project::single(source))
}

/// [`compile`] without spawning a thread (same stack requirements as [`run_in_current_thread`]).
pub fn compile_in_current_thread(source: &str) -> Result<(), ScriptError> {
    compile_project_in_current_thread(&Project::single(source))
}

/// Validates every file of the project (paths, sizes, syntax, unknown names, `load()` targets and cycles),
/// including files nothing loads.
pub fn compile_project(project: &Project) -> Result<(), ScriptError> {
    run_on_big_stack(|| compile_project_in_current_thread(project), None)
        .unwrap_or_else(|_| Err(ScriptError::new("Internal engine error", None)))
}

/// [`compile_project`] without spawning a thread.
pub fn compile_project_in_current_thread(project: &Project) -> Result<(), ScriptError> {
    project.validate()?;
    let roots: Vec<&str> = project.files.keys().map(|s| s.as_str()).collect();
    let (_, asts) = load_graph(project, &roots)?;
    let known: HashSet<String> = globals()
        .names()
        .map(|n| n.as_str().to_string())
        .chain(INPUT_NAMES.iter().map(|s| s.to_string()))
        .collect();
    for path in &roots {
        let lints = asts[*path].lint(Some(&known));
        // Only unresolved names are fatal at compile time; stylistic lints are ignored.
        if let Some(l) = lints.iter().find(|l| l.short_name == "using-undefined") {
            return Err(project.tag(
                ScriptError::new(
                    l.problem.clone(),
                    Some(l.location.resolve_span().begin.line + 1),
                ),
                path,
            ));
        }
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

/// Runs a multi-file project (entry `main.star`) with the default [`Limits`].
pub fn run_project(project: &Project, input: &RunInput) -> RunResult {
    run_project_with_limits(project, input, &Limits::default())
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
    run_project_with_limits(&Project::single(source), input, limits)
}

/// [`run_with_limits`] for a project. Every limit applies to the run as a whole, not per file.
pub fn run_project_with_limits(project: &Project, input: &RunInput, limits: &Limits) -> RunResult {
    let n = input.bars.len();
    run_on_big_stack(
        || run_project_in_current_thread(project, input, limits),
        Some("openwick-script"),
    )
    .unwrap_or_else(|_| RunResult::failed(n, ScriptError::new("Internal engine error", None)))
}

/// Like [`run_with_limits`] but never spawns a thread. The caller must make sure the current thread has at
/// least [`INTERPRETER_STACK_BYTES`] of stack available (the runner sets `RLIMIT_STACK`).
pub fn run_in_current_thread(source: &str, input: &RunInput, limits: &Limits) -> RunResult {
    run_project_in_current_thread(&Project::single(source), input, limits)
}

/// [`run_project_with_limits`] without spawning a thread.
pub fn run_project_in_current_thread(
    project: &Project,
    input: &RunInput,
    limits: &Limits,
) -> RunResult {
    let start = Instant::now();
    let n = input.bars.len();
    let r = catch_unwind(AssertUnwindSafe(|| execute(project, input, limits, start)));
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

/// Resolves `load()` for one module from the modules evaluated before it.
struct Loader<'a>(&'a HashMap<String, FrozenModule>);

impl FileLoader for Loader<'_> {
    fn load(&self, path: &str) -> starlark::Result<FrozenModule> {
        // `load_graph` evaluated every module this one loads; anything else cannot get here.
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| starlark::Error::new_other(anyhow::anyhow!("unknown module")))
    }
}

const MODULE_CAP_MESSAGE: &str =
    "A loaded file allocated too much at its top level (max 512 KiB); \
move heavy computation into functions that main.star calls";

/// What a run has used up so far; the budgets of later modules are what is left.
#[derive(Default)]
struct Spent {
    ticks: u64,
    heap: usize,
}

struct RunEnv<'a> {
    project: &'a Project,
    limits: &'a Limits,
    start: Instant,
    ctx: &'a Ctx,
    open: &'a [f64],
    input: &'a RunInput,
    handler: &'a LogHandler<'a>,
    /// Set on the diagnostic replay of a run that hit the step limit: records the executing line.
    track: Option<Rc<Cell<usize>>>,
}

/// Evaluates one module into `module`, charging the shared budgets.
fn eval_file(
    env: &RunEnv,
    path: &str,
    ast: AstModule,
    module: &Module,
    loaded: &HashMap<String, FrozenModule>,
    spent: &mut Spent,
    capped: bool,
) -> Result<(), ScriptError> {
    let fail = |m: &str| env.project.tag(ScriptError::new(m, None), path);
    let ticks = env.limits.max_ticks.saturating_sub(spent.ticks);
    let mut heap_budget = env.limits.max_heap_bytes.saturating_sub(spent.heap);
    if ticks == 0 {
        return Err(fail(
            "Script exceeded the step limit (too many loop iterations or function calls)",
        ));
    }
    if heap_budget == 0 {
        return Err(fail("Script exceeded the memory limit"));
    }
    {
        let heap = module.heap();
        let set = |name: &str, v: &[f64]| module.set(name, alloc_list(heap, v));
        set("open", env.open);
        set("high", &env.ctx.high);
        set("low", &env.ctx.low);
        set("close", &env.ctx.close);
        set("volume", &env.ctx.volume);
        set("time", &env.ctx.time);
        module.set("symbol", heap.alloc(env.input.symbol.as_str()));
        module.set("interval", heap.alloc(env.input.interval.as_str()));
    }
    // A loaded module's top level gets a small extra allowance on top of its inputs (see the constant's docs).
    let baseline = module.heap().allocated_bytes() + module.frozen_heap().allocated_bytes();
    let module_cap = baseline.saturating_add(MAX_MODULE_TOPLEVEL_BYTES);
    let capped = capped && module_cap < heap_budget;
    if capped {
        heap_budget = module_cap;
    }
    let loader = Loader(loaded);
    let mut eval = Evaluator::new(module);
    // Starlark's copying GC recurses over value depth: a script that builds `x = [x]` 100k deep would
    // overflow the native stack. Runs are short and the heap budget bounds garbage, so GC stays off.
    eval.disable_gc();
    eval.extra = Some(env.ctx);
    eval.set_print_handler(env.handler);
    eval.set_loader(&loader);
    let (start, deadline) = (env.start, env.limits.wall_clock);
    eval.set_check_cancelled(Box::new(move || start.elapsed() > deadline));
    eval.set_max_callstack_size(env.limits.max_callstack)
        .and_then(|_| eval.set_max_tick_count(ticks))
        .and_then(|_| eval.set_max_heap_size(heap_budget))
        .map_err(|_| ScriptError::new("Internal engine error", None))?;
    if let Some(t) = &env.track {
        eval.before_stmt_for_dap(BeforeStmtFunc::from_dyn(Box::new(LineTracker(t.clone()))));
    }
    let r = eval
        .eval_module(ast, globals())
        .map(|_| ())
        .map_err(|e| script_error(&e, env.project, path));
    let used = eval.heap().peak_allocated_bytes() + eval.frozen_heap().allocated_bytes();
    let r = match r {
        Ok(()) if capped && used > module_cap => Err(fail(MODULE_CAP_MESSAGE)),
        Err(e) if capped && e.message == "Script exceeded the memory limit" => Err(ScriptError {
            message: MODULE_CAP_MESSAGE.into(),
            ..e
        }),
        other => other,
    };
    spent.ticks = spent.ticks.saturating_add(eval.get_total_tick_count());
    spent.heap = spent.heap.saturating_add(used);
    r
}

/// Ticks used by the diagnostic replay that locates a step-limit error.
const REPLAY_TICKS: u64 = 1_000_000;

/// Evaluates the project in dependency order and returns the collected outputs with the outcome.
fn evaluate(
    project: &Project,
    input: &RunInput,
    limits: &Limits,
    start: Instant,
    order: &[String],
    mut asts: HashMap<String, AstModule>,
    track: Option<Rc<Cell<usize>>>,
) -> (Outputs, Result<(), ScriptError>) {
    let bars = &input.bars[..];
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
    let handler = LogHandler(&ctx.out);
    let env = RunEnv {
        project,
        limits,
        start,
        ctx: &ctx,
        open: &open,
        input,
        handler: &handler,
        track,
    };

    // Modules first (dependencies before dependents), each frozen so later modules can `load()` from it; the
    // entry file last, on a temporary heap. One interpreter at a time, one shared output collector.
    let mut spent = Spent::default();
    let mut loaded: HashMap<String, FrozenModule> = HashMap::new();
    let mut outcome: Result<(), ScriptError> = Ok(());
    for path in order {
        let ast = asts.remove(path).expect("parsed by load_graph");
        if path == ENTRY_FILE {
            outcome = Module::with_temp_heap(|module| {
                eval_file(&env, path, ast, &module, &loaded, &mut spent, false)
            });
            break;
        }
        let r = Module::with_temp_heap(|module| {
            eval_file(&env, path, ast, &module, &loaded, &mut spent, true).and_then(|_| {
                module
                    .freeze()
                    .map_err(|_| project.tag(ScriptError::new("Internal engine error", None), path))
            })
        });
        match r {
            Ok(f) => {
                loaded.insert(path.clone(), f);
            }
            Err(e) => {
                outcome = Err(e);
                break;
            }
        }
    }

    (ctx.out.take(), outcome)
}

fn execute(project: &Project, input: &RunInput, limits: &Limits, start: Instant) -> RunResult {
    let bars = &input.bars[..];
    let n = bars.len();
    if n > MAX_BARS {
        return RunResult::failed(
            n,
            ScriptError::new(format!("Too many bars (max {MAX_BARS})"), None),
        );
    }
    if let Err(e) = project.validate() {
        return RunResult::failed(n, e);
    }
    let (order, asts) = match load_graph(project, &[ENTRY_FILE]) {
        Ok(g) => g,
        Err(e) => return RunResult::failed(n, e),
    };
    let (out, mut outcome) = evaluate(project, input, limits, start, &order, asts, None);
    if matches!(&outcome, Err(e) if e.line.is_none() && e.message.contains("step limit")) {
        // The interpreter's step-limit error has no position. Replay with a statement hook (too slow to leave
        // on for normal runs) and a smaller budget, and take the line that was executing when it ran out.
        let probe = Limits {
            max_ticks: limits.max_ticks.min(REPLAY_TICKS),
            ..*limits
        };
        if let Ok((order, asts)) = load_graph(project, &[ENTRY_FILE]) {
            let track = Rc::new(Cell::new(0));
            let _ = evaluate(
                project,
                input,
                &probe,
                Instant::now(),
                &order,
                asts,
                Some(track.clone()),
            );
            if let (Err(e), line @ 1..) = (&mut outcome, track.get()) {
                e.line = Some(line);
            }
        }
    }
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
