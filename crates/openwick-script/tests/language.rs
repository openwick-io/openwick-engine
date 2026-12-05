//! The dialect: what scripts can and cannot do. Security-relevant escapes are rejected here (layer 1); the
//! process sandbox tests prove the layers below.
mod common;
use common::*;
use openwick_script::*;

#[test]
fn load_is_rejected() {
    let e = fails("load('other.star', 'x')");
    assert!(e.message.contains("load"), "{}", e.message);
    assert_eq!(e.line, Some(1));
    assert!(compile("load('a', 'b')").is_err());
}

#[test]
fn while_loops_do_not_exist() {
    let e = fails("while True:\n    pass");
    assert!(e.message.contains("while"), "{}", e.message);
}

#[test]
fn recursion_is_bounded_by_call_depth() {
    let e = fails("def f(n):\n    return f(n + 1)\nf(0)");
    assert!(e.message.contains("nested function calls"), "{}", e.message);
    // a mutual recursion loop is caught too
    let e = fails("def a(n):\n    return b(n)\ndef b(n):\n    return a(n)\na(0)");
    assert!(e.message.contains("nested function calls"), "{}", e.message);
}

#[test]
fn huge_range_is_rejected() {
    for src in [
        "x = list(range(2147483647))",
        "for i in range(10000000):\n    pass",
        "x = range(0, 2000000000, 1)",
    ] {
        let e = fails(src);
        assert!(e.message.contains("range"), "{src}: {}", e.message);
    }
    // sane ranges, including empty and negative-step, work
    ok("print(len(range(1000000)), len(range(5, 0, -2)), len(range(3, 3)))");
}

#[test]
fn no_eval_no_io_no_imports() {
    for name in [
        "eval",
        "exec",
        "import_module",
        "__import__",
        "compile",
        "globals",
        "locals",
        "input",
        "os",
        "sys",
        "subprocess",
        "socket",
        "json",
        "struct",
        "sleep",
        "exit",
        "quit",
        "getenv",
        "http",
        "read_file",
        "Path",
        "read",
        "write",
    ] {
        let e = fails(&format!("print({name})"));
        assert!(e.message.contains("not found"), "{name}: {}", e.message);
    }
    assert!(fails("import os").message.to_lowercase().contains("error"));
}

#[test]
fn no_dunder_escape_hatches() {
    // Starlark values have no reflection into the host
    for src in [
        "x = ().__class__",
        "x = close.__class__",
        "x = (lambda: 0).__globals__",
        "x = getattr(close, '__dict__')",
    ] {
        fails(src);
    }
}

#[test]
fn infinite_ish_nested_loops_hit_the_budget() {
    let e = fails_tight("for i in range(1000000):\n    for j in range(1000000):\n        pass");
    assert!(
        e.message.contains("step limit") || e.message.contains("time limit"),
        "{}",
        e.message
    );
    // comprehensions are budgeted too
    let e = fails_tight("x = [0 for i in range(1000000) for j in range(1000000)]");
    assert!(
        e.message.contains("step limit") || e.message.contains("time limit"),
        "{}",
        e.message
    );
    // and so are calls
    let e = fails_tight(
        "def f():\n    return 1\nfor i in range(1000000):\n    for j in range(100):\n        f()",
    );
    assert!(
        e.message.contains("step limit") || e.message.contains("time limit"),
        "{}",
        e.message
    );
}

#[test]
fn step_budget_is_deterministic_and_reported() {
    let lim = Limits {
        max_ticks: 5_000,
        ..Limits::default()
    };
    let r = run_with_limits(
        "for i in range(100000):\n    pass",
        &input(Kind::Strategy, 10),
        &lim,
    );
    let e = r.error.unwrap();
    assert_eq!(
        e.message,
        "Script exceeded the step limit (too many loop iterations or function calls)"
    );
}

#[test]
fn step_budget_error_names_the_line() {
    let lim = Limits {
        max_ticks: 5_000,
        ..Limits::default()
    };
    let src = "x = 0\nfor i in range(1000000):\n    for j in range(1000000):\n        x = x + 1\nplot(\"x\", close)";
    let r = run_with_limits(src, &input(Kind::Indicator, 10), &lim);
    let e = r.error.unwrap();
    assert!(e.message.contains("step limit"), "{}", e.message);
    assert!(matches!(e.line, Some(2..=4)), "line: {:?}", e.line);
}

#[test]
fn wall_clock_budget_stops_a_slow_script() {
    let lim = Limits {
        max_ticks: u64::MAX / 2,
        wall_clock: std::time::Duration::from_millis(100),
        ..Limits::default()
    };
    let t = std::time::Instant::now();
    let r = run_with_limits(
        "for i in range(1000000):\n    for j in range(1000000):\n        pass",
        &input(Kind::Strategy, 10),
        &lim,
    );
    assert_eq!(r.error.unwrap().message, "Script exceeded the time limit");
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn growing_lists_hit_the_heap_budget() {
    let lim = Limits {
        max_heap_bytes: 8 * 1024 * 1024,
        max_ticks: u64::MAX / 2,
        ..Limits::default()
    };
    let r = run_with_limits(
        "x = []\nfor i in range(1000000):\n    x.append([i, i, i, i])\n",
        &input(Kind::Strategy, 10),
        &lim,
    );
    assert_eq!(r.error.unwrap().message, "Script exceeded the memory limit");
}

#[test]
fn deep_nesting_is_rejected_before_parsing() {
    let shapes = [
        format!("x = {}1{}", "(".repeat(5000), ")".repeat(5000)),
        format!("x = {}{}", "[".repeat(5000), "]".repeat(5000)),
        format!("x = 1{}", "+1".repeat(20000)),
        format!("x = {}1", "-".repeat(30000)),
        format!("x = {}True", "not ".repeat(10000)),
        format!("x = {}1", "lambda: ".repeat(5000)),
        format!("x = [1]{}", "[0]".repeat(10000)),
    ];
    for src in shapes {
        assert!(src.len() <= MAX_SOURCE, "test source too large");
        let e = fails(&src);
        assert!(e.message.contains("too deeply nested"), "{}", e.message);
    }
    let mut blocks = String::new();
    for d in 0..200 {
        blocks.push_str(&" ".repeat(d));
        blocks.push_str("if True:\n");
    }
    blocks.push_str(&" ".repeat(200));
    blocks.push_str("pass\n");
    assert!(fails(&blocks).message.contains("too deeply nested"));
}
const MAX_SOURCE: usize = 64 * 1024;

#[test]
fn moderately_deep_runtime_data_is_fine() {
    // Native recursion over *runtime* data depth is not bounded by the interpreter (see docs/SANDBOX.md: the
    // process layer contains it); moderate depth works.
    let r = ok("x = []\nfor i in range(5000):\n    x = [x]\nprint(len(str(x)) > 0, x == x)");
    assert_eq!(r.logs, vec!["True True"]);
}

#[test]
fn oversized_source_is_rejected() {
    let big = format!("x = 1\n# {}\n", "a".repeat(65 * 1024));
    let e = fails(&big);
    assert!(e.message.contains("too large"), "{}", e.message);
    assert!(compile(&big).is_err());
}

#[test]
fn too_many_bars_are_rejected() {
    let r = run("x = 1", &input(Kind::Strategy, 20_001));
    assert!(r.error.unwrap().message.contains("Too many bars"));
    assert!(run("x = 1", &input(Kind::Strategy, 20_000)).error.is_none());
}

#[test]
fn errors_carry_line_numbers_and_no_paths() {
    let e = fails("x = 1\ny = 2\nz = undefined_name + 1\n");
    assert_eq!(e.line, Some(3));
    assert!(e.message.contains("undefined_name"));
    let e = fails("x = 1\nfail('custom failure')");
    assert_eq!(e.line, Some(2));
    assert!(e.message.contains("custom failure"));
    let e = fails("x = [1, 2\n");
    assert!(e.line.is_some());
    for e in [fails("1 +"), fails("x = 1/0"), fails("x = close[999999]")] {
        let all = format!("{} {:?}", e.message, e.line);
        assert!(!all.contains("/home"), "{all}");
        assert!(!all.contains(".rs"), "{all}");
        assert!(!all.contains("starlark"), "{all}");
    }
}

#[test]
fn failed_runs_discard_outputs_but_keep_logs() {
    let r = go("plot('a', close)\nsignal(1, 'buy')\nhline('h', 1.0)\nprint('before')\nfail('x')");
    assert!(r.error.is_some());
    assert!(r.plots.is_empty() && r.signals.is_empty() && r.hlines.is_empty());
    assert_eq!(r.logs, vec!["before"]);
    assert!(r.stats.is_none());
}

#[test]
fn language_basics_work() {
    let r = ok(r#"
def clamp(x, lo, hi):
    return max(lo, min(hi, x))
sq = lambda v: v * v
total = 0
for i in range(10):
    total += i
evens = [i for i in range(10) if i % 2 == 0]
d = {"a": 1, "b": 2}
name = "BTC"
print(f"{name} {total}", clamp(5, 0, 3), sq(4), evens, d["b"], symbol, interval, len(time))
"#);
    assert_eq!(r.logs, vec!["BTC 45 3 16 [0, 2, 4, 6, 8] 2 BTCUSDT 1h 500"]);
}

#[test]
fn top_level_if_and_for_are_allowed() {
    ok("if len(close) > 10:\n    x = 1\nelse:\n    x = 2\nprint(x)");
}

#[test]
fn inputs_are_lists_of_floats_and_time_is_ms() {
    let r = ok("print(type(close), type(close[0]), time[1] - time[0], len(open) == len(close))");
    assert_eq!(r.logs, vec!["list float 3.6e+06 True"]);
}

#[test]
fn compile_validates_without_running() {
    assert!(compile("x = sma(close, 5)\nplot('x', x)").is_ok());
    assert!(compile("x = (").is_err());
    let e = compile("y = nope + 1").unwrap_err();
    assert!(e.message.contains("nope"), "{}", e.message);
    assert_eq!(e.line, Some(1));
    // compile-only does not run: this fails at runtime but compiles
    assert!(compile("x = close[1 // 0]").is_ok());
}

#[test]
fn panics_never_escape() {
    // pathological numeric inputs must produce errors/values, not panics
    for src in [
        "x = sma(close, 5000)",
        "x = [1.0] * 0",
        "x = int(float('nan'))",
        "x = int(float('inf'))",
        "x = 1 // 0",
        "x = 1 % 0",
        "x = -2147483648 // -1",
        "x = abs(-2147483648)",
        "x = 1 << 40",
        "x = 'abc'[10]",
        "x = chr(99999999)",
        "x = float('1e999')",
    ] {
        let r = go(src);
        let _ = r; // reaching here means no panic and no abort
    }
}
