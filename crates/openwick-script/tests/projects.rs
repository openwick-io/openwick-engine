//! Multi-file projects: `load()` confined to the project, cycles, caching, shared outputs, limits.
mod common;
use common::*;
use openwick_script::*;

fn proj(files: &[(&str, &str)]) -> Project {
    Project::from_files(files.iter().copied())
}

fn go_p(files: &[(&str, &str)]) -> RunResult {
    run_project(&proj(files), &input(Kind::Strategy, 200))
}

fn ok_p(files: &[(&str, &str)]) -> RunResult {
    let r = go_p(files);
    assert!(r.error.is_none(), "unexpected error: {:?}", r.error);
    r
}

fn err_p(files: &[(&str, &str)]) -> ScriptError {
    go_p(files)
        .error
        .unwrap_or_else(|| panic!("expected an error for {files:?}"))
}

#[test]
fn load_with_names_and_aliases() {
    let r = ok_p(&[
        (
            "main.star",
            "load('lib/indicators.star', 'my_ema', fast='ema_fast')\n\
             plot('a', my_ema(close, 5))\nplot('b', fast(close))\nprint(PERIOD if False else 'done')\n"
                .replace("PERIOD if False else ", "")
                .as_str(),
        ),
        (
            "lib/indicators.star",
            "def my_ema(s, n):\n    return ema(s, n)\n\ndef ema_fast(s):\n    return ema(s, 3)\n",
        ),
    ]);
    assert_eq!(r.plots.len(), 2);
    assert_eq!(r.plots[0].points.len(), 200);
    assert_eq!(r.logs, vec!["done"]);
}

#[test]
fn loaded_values_and_inputs_are_visible() {
    let r = ok_p(&[
        (
            "main.star",
            "load('c.star', 'K', 'info')\nprint(K, info())\n",
        ),
        (
            "c.star",
            "K = 7\ndef info():\n    return symbol + ' ' + interval + ' ' + str(len(close)) + ' ' + str(param('p', 3))\n",
        ),
    ]);
    assert_eq!(r.logs, vec!["7 BTCUSDT 1h 200 3"]);
}

#[test]
fn nested_loads_and_diamonds() {
    let r = ok_p(&[
        (
            "main.star",
            "load('a.star', 'fa')\nload('b.star', 'fb')\nprint(fa() + fb())\n",
        ),
        (
            "a.star",
            "load('lib/base.star', 'one')\ndef fa():\n    return one() + 10\n",
        ),
        (
            "b.star",
            "load('lib/base.star', 'one')\ndef fb():\n    return one() + 20\n",
        ),
        ("lib/base.star", "def one():\n    return 1\n"),
    ]);
    assert_eq!(r.logs, vec!["32"]);
}

#[test]
fn modules_are_evaluated_once() {
    let r = ok_p(&[
        (
            "main.star",
            "load('a.star', 'fa')\nload('b.star', 'fb')\nload('lib/p.star', 'x')\nload('lib/p.star', y='x')\nprint('main', x, y)\n",
        ),
        ("a.star", "load('lib/p.star', 'x')\nfa = 1\n"),
        ("b.star", "load('lib/p.star', 'x')\nfb = 2\n"),
        ("lib/p.star", "print('p loaded')\nx = 5\n"),
    ]);
    assert_eq!(r.logs, vec!["p loaded", "main 5 5"]);
}

#[test]
fn dependency_order_is_post_order() {
    let r = ok_p(&[
        (
            "main.star",
            "load('a.star', 'a')\nload('b.star', 'b')\nprint('main')\n",
        ),
        ("a.star", "load('c.star', 'c')\nprint('a')\na = 1\n"),
        ("b.star", "print('b')\nb = 1\n"),
        ("c.star", "print('c')\nc = 1\n"),
    ]);
    assert_eq!(r.logs, vec!["c", "a", "b", "main"]);
}

#[test]
fn unreachable_files_are_not_run() {
    let r = ok_p(&[
        ("main.star", "print('m')"),
        ("unused.star", "print('never')\nfail('boom')"),
    ]);
    assert_eq!(r.logs, vec!["m"]);
}

#[test]
fn outputs_are_shared_across_files() {
    let r = ok_p(&[
        (
            "main.star",
            "load('lib/out.star', 'emit')\nplot('main', close)\nemit()\nhline('mid', 100)\n",
        ),
        (
            "lib/out.star",
            "plot('top-level', sma(close, 3))\nprint('lib hello')\n\
             def emit():\n    plot('inner', ema(close, 3))\n    signal(len(close) - 1, 'buy', note='from lib')\n    print('emitted')\n",
        ),
    ]);
    let names: Vec<_> = r.plots.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["top-level", "main", "inner"]);
    assert_eq!(r.hlines.len(), 1);
    assert_eq!(r.signals.len(), 1);
    assert_eq!(r.logs, vec!["lib hello", "emitted"]);
    assert!(r.stats.is_some());
}

#[test]
fn shared_output_caps_apply_across_files() {
    // MAX_PLOTS is 20 for the whole run, not per file.
    let mut a = String::new();
    for i in 0..11 {
        a.push_str(&format!("plot('a{i}', close)\n"));
    }
    let mut m = String::from("load('a.star', 'x')\n");
    for i in 0..11 {
        m.push_str(&format!("plot('m{i}', close)\n"));
    }
    a.push_str("x = 1\n");
    let e = err_p(&[("main.star", &m), ("a.star", &a)]);
    assert!(e.message.to_lowercase().contains("plot"), "{}", e.message);
}

#[test]
fn single_source_is_a_one_file_project() {
    let src = "plot('c', sma(close, 5))\nprint('x')";
    let a = run(src, &input(Kind::Strategy, 100));
    let b = run_project(&Project::single(src), &input(Kind::Strategy, 100));
    let (mut a, mut b) = (a, b);
    a.duration_ms = 0;
    b.duration_ms = 0;
    assert_eq!(a, b);
}

#[test]
fn load_in_single_source_is_still_an_error() {
    let e = fails("load('other.star', 'x')");
    assert!(e.message.contains("load"), "{}", e.message);
    assert!(e.message.contains("unknown module"), "{}", e.message);
    assert_eq!(e.line, Some(1));
    assert_eq!(e.file, None);
    assert!(compile("load('a', 'b')").is_err());
}

#[test]
fn unknown_module() {
    let e = err_p(&[
        ("main.star", "x = 1\nload('lib/nope.star', 'f')\n"),
        ("lib/other.star", "f = 1"),
    ]);
    assert!(e.message.contains("unknown module"), "{}", e.message);
    assert!(e.message.contains("lib/nope.star"), "{}", e.message);
    assert_eq!(e.file.as_deref(), Some("main.star"));
    assert_eq!(e.line, Some(2));
}

#[test]
fn path_traversal_and_odd_paths_are_unknown_modules() {
    for bad in [
        "../secret.star",
        "lib/../lib/x.star",
        "./lib/x.star",
        "/etc/passwd",
        "/lib/x.star",
        "LIB/x.star",
        "lib/X.star",
        "lib\\\\x.star",
        "lib//x.star",
        "lib/x.star ",
        "lib/x",
        "lib/x.STAR",
        "lib/x.star\\u0000",
        "file:///etc/passwd",
        "http://evil/x.star",
        "x.star", // not part of the project
        "",
    ] {
        let main = format!("load('{bad}', 'f')\n");
        let e = err_p(&[("main.star", &main), ("lib/x.star", "f = 1")]);
        assert!(e.message.contains("unknown module"), "{bad}: {}", e.message);
        assert_eq!(e.file.as_deref(), Some("main.star"));
        // and it is also rejected by compile
        let c = compile_project(&proj(&[("main.star", &main), ("lib/x.star", "f = 1")]));
        assert!(c.is_err(), "{bad}");
    }
}

#[test]
fn load_paths_are_project_root_relative() {
    // `lib/a.star` loading `b.star` means <root>/b.star, not <root>/lib/b.star.
    let e = err_p(&[
        ("main.star", "load('lib/a.star', 'x')\n"),
        ("lib/a.star", "load('b.star', 'y')\nx = y\n"),
        ("lib/b.star", "y = 1\n"),
    ]);
    assert!(e.message.contains("unknown module"));
    assert_eq!(e.file.as_deref(), Some("lib/a.star"));
    ok_p(&[
        ("main.star", "load('lib/a.star', 'x')\nprint(x)\n"),
        ("lib/a.star", "load('lib/b.star', 'y')\nx = y\n"),
        ("lib/b.star", "y = 1\n"),
    ]);
}

#[test]
fn cycles_are_reported_with_their_path() {
    let e = err_p(&[
        ("main.star", "load('a.star', 'x')\n"),
        ("a.star", "load('b.star', 'y')\nx = 1\n"),
        ("b.star", "load('a.star', 'x')\ny = 1\n"),
    ]);
    assert_eq!(e.message, "Cyclic load: a.star -> b.star -> a.star");
    assert_eq!(e.file.as_deref(), Some("b.star"));
    assert_eq!(e.line, Some(1));

    let e = err_p(&[
        ("main.star", "load('lib/a.star', 'x')\n"),
        ("lib/a.star", "load('lib/a.star', 'x')\n"),
    ]);
    assert_eq!(e.message, "Cyclic load: lib/a.star -> lib/a.star");

    // main.star loading itself
    let e = err_p(&[
        ("main.star", "load('main.star', 'x')\n"),
        ("a.star", "x = 1"),
    ]);
    assert_eq!(e.message, "Cyclic load: main.star -> main.star");
    // ... and a module loading main.star
    let e = err_p(&[
        ("main.star", "load('a.star', 'x')\n"),
        ("a.star", "load('main.star', 'z')\nx = 1\n"),
    ]);
    assert_eq!(e.message, "Cyclic load: main.star -> a.star -> main.star");
}

#[test]
fn compile_checks_every_file_including_unreachable_ones() {
    let ok = proj(&[
        ("main.star", "load('a.star', 'f')\nprint(f)"),
        ("a.star", "f = 1"),
    ]);
    assert!(compile_project(&ok).is_ok());

    let e = compile_project(&proj(&[
        ("main.star", "print(1)"),
        ("lib/orphan.star", "x = 1\ny = (\n"),
    ]))
    .unwrap_err();
    assert_eq!(e.file.as_deref(), Some("lib/orphan.star"));

    let e = compile_project(&proj(&[
        ("main.star", "print(1)"),
        ("orphan.star", "\n\nprint(undefined_name)\n"),
    ]))
    .unwrap_err();
    assert_eq!(e.file.as_deref(), Some("orphan.star"));
    assert_eq!(e.line, Some(3));

    // a cycle among files nothing loads
    let e = compile_project(&proj(&[
        ("main.star", "print(1)"),
        ("a.star", "load('b.star', 'y')\nx = 1\n"),
        ("b.star", "load('a.star', 'x')\ny = 1\n"),
    ]))
    .unwrap_err();
    assert!(e.message.starts_with("Cyclic load"), "{}", e.message);

    // loaded names are known to the name check
    assert!(compile_project(&proj(&[
        ("main.star", "load('a.star', g='f')\nprint(g)"),
        ("a.star", "f = 1")
    ]))
    .is_ok());
    assert!(compile("print(close)").is_ok());
}

#[test]
fn error_in_a_nested_module_names_file_and_line() {
    let e = err_p(&[
        ("main.star", "load('lib/a.star', 'f')\nf()\n"),
        (
            "lib/a.star",
            "load('lib/b.star', 'g')\ndef f():\n    return g()\n",
        ),
        (
            "lib/b.star",
            "# comment\ndef g():\n    z = 1\n    return z // 0\n",
        ),
    ]);
    assert_eq!(e.file.as_deref(), Some("lib/b.star"));
    assert_eq!(e.line, Some(4));
    assert!(e.display().contains("lib/b.star"), "{}", e.display());

    // error at module top level
    let e = err_p(&[
        ("main.star", "load('lib/a.star', 'f')\n"),
        ("lib/a.star", "x = 1\nfail('nope')\nf = 1\n"),
    ]);
    assert_eq!(e.file.as_deref(), Some("lib/a.star"));
    assert_eq!(e.line, Some(2));
    assert!(e.message.contains("nope"));

    // syntax error in a module
    let e = err_p(&[
        ("main.star", "load('lib/a.star', 'f')\n"),
        ("lib/a.star", "f = (\n"),
    ]);
    assert_eq!(e.file.as_deref(), Some("lib/a.star"));

    // error in main with several files: file is main.star
    let e = err_p(&[("main.star", "\nfail('x')"), ("lib/a.star", "f = 1")]);
    assert_eq!(e.file.as_deref(), Some("main.star"));
    assert_eq!(e.line, Some(2));

    // missing symbol
    let e = err_p(&[
        ("main.star", "load('a.star', 'missing')\n"),
        ("a.star", "f = 1"),
    ]);
    assert_eq!(e.file.as_deref(), Some("main.star"));
    assert_eq!(e.line, Some(1));

    // private symbol cannot be loaded
    let e = err_p(&[
        ("main.star", "load('a.star', '_f')\n"),
        ("a.star", "_f = 1"),
    ]);
    assert_eq!(e.file.as_deref(), Some("main.star"));
}

#[test]
fn file_is_omitted_for_single_source_errors() {
    let e = fails("x = 1\nfail('x')");
    assert_eq!(e.file, None);
    let json = serde_json::to_string(&e).unwrap();
    assert!(!json.contains("file"), "{json}");
    let r = run_project(&Project::single("fail('x')"), &input(Kind::Strategy, 10));
    assert_eq!(r.error.unwrap().file, None);
}

#[test]
fn loaded_symbols_are_not_reexported() {
    let e = err_p(&[
        ("main.star", "load('b.star', 'f')\n"),
        ("b.star", "load('a.star', 'f')\n"),
        ("a.star", "f = 1"),
    ]);
    assert_eq!(e.file.as_deref(), Some("main.star"));
}

#[test]
fn project_limits() {
    // 50 files fine, 51 not
    let mut files: Vec<(String, String)> = vec![("main.star".into(), "print(1)".into())];
    for i in 0..49 {
        files.push((format!("f{i}.star"), "x = 1".into()));
    }
    let p = Project::from_files(files.clone());
    assert_eq!(p.files.len(), 50);
    assert!(compile_project(&p).is_ok());
    assert!(run_project(&p, &input(Kind::Indicator, 10)).error.is_none());
    files.push(("f49.star".into(), "x = 1".into()));
    let p = Project::from_files(files);
    let e = compile_project(&p).unwrap_err();
    assert!(e.message.contains("Too many files"), "{}", e.message);
    let r = run_project(&p, &input(Kind::Indicator, 10));
    assert!(r.error.unwrap().message.contains("Too many files"));

    // one file over 64 KiB
    let big = format!("x = 1\n#{}\n", "a".repeat(64 * 1024));
    let e = err_p(&[("main.star", "print(1)"), ("a.star", &big)]);
    assert!(e.message.contains("too large"));
    assert_eq!(e.file.as_deref(), Some("a.star"));

    // each file fine, total over 256 KiB
    let chunk = format!("x = 1\n#{}\n", "a".repeat(60 * 1024));
    let mut v: Vec<(String, String)> = vec![("main.star".into(), "print(1)".into())];
    for i in 0..5 {
        v.push((format!("c{i}.star"), chunk.clone()));
    }
    let p = Project::from_files(v);
    let e = compile_project(&p).unwrap_err();
    assert!(e.message.contains("Project is too large"), "{}", e.message);
    assert!(run_project(&p, &input(Kind::Indicator, 10)).error.is_some());

    // exactly at the total limit passes (4 x 64 KiB = 256 KiB incl. main)
    let exact = format!("x = 1\n#{}\n", "a".repeat(64 * 1024 - 8));
    assert_eq!(exact.len(), 64 * 1024);
    let p = Project::from_files((0..4).map(|i| {
        (
            if i == 0 {
                "main.star".to_string()
            } else {
                format!("c{i}.star")
            },
            exact.clone(),
        )
    }));
    assert!(compile_project(&p).is_ok());
}

#[test]
fn invalid_project_shapes() {
    let e = err_p(&[("a.star", "x = 1")]);
    assert!(e.message.contains("main.star"), "{}", e.message);
    let e = compile_project(&Project::default()).unwrap_err();
    assert!(e.message.contains("main.star"));
    for bad in [
        "Main.star",
        "../x.star",
        "/x.star",
        "lib\\x.star",
        "a/b/c/d/e.star",
        "x.txt",
        "x",
        "lib/.star",
        "a b.star",
    ] {
        let e = err_p(&[("main.star", "print(1)"), (bad, "x = 1")]);
        assert!(
            e.message.contains("Invalid file path"),
            "{bad}: {}",
            e.message
        );
        assert!(compile_project(&proj(&[("main.star", "print(1)"), (bad, "x = 1")])).is_err());
    }
    // depth 4 is the maximum
    ok_p(&[("main.star", "print(1)"), ("a/b/c/d.star", "x = 1")]);
}

#[test]
fn limits_apply_to_the_whole_run() {
    // ticks: each file alone stays well under the budget, together they exceed it
    let body = "def spin():\n    for i in range(100000):\n        pass\n";
    let m =
        format!("load('a.star', 'a')\nload('b.star', 'b')\nload('c.star', 'c')\n{body}spin()\n");
    let lib = |n: &str| format!("{body}spin()\n{n} = 1\n");
    let files = [
        ("main.star", m.as_str()),
        ("a.star", &lib("a")),
        ("b.star", &lib("b")),
        ("c.star", &lib("c")),
    ];
    let one = run_project_with_limits(
        &proj(&[("main.star", &format!("{body}spin()\n"))]),
        &input(Kind::Indicator, 10),
        &Limits {
            max_ticks: 150_000,
            ..tight()
        },
    );
    assert!(one.error.is_none(), "{:?}", one.error);
    let all = run_project_with_limits(
        &proj(&files),
        &input(Kind::Indicator, 10),
        &Limits {
            max_ticks: 150_000,
            ..tight()
        },
    );
    let e = all.error.expect("shared tick budget");
    assert!(e.message.contains("step limit"), "{}", e.message);
    assert!(e.file.is_some());
}

#[test]
fn infinite_loop_in_a_module_is_stopped() {
    let e = {
        let r = run_project_with_limits(
            &proj(&[
                ("main.star", "load('a.star', 'x')\n"),
                ("a.star", "x = 1\nfor i in range(1000000):\n    for j in range(1000000):\n        x += 1\n"),
            ]),
            &input(Kind::Indicator, 10),
            &tight(),
        );
        r.error.expect("loop must be stopped")
    };
    assert!(
        e.message.contains("step limit") || e.message.contains("time limit"),
        "{}",
        e.message
    );
    assert_eq!(e.file.as_deref(), Some("a.star"));
}

#[test]
fn deeply_nested_values_cannot_overflow_the_stack_when_a_module_is_frozen() {
    // Freezing a module recurses over value depth; the module top-level allocation cap stops this first.
    for body in [
        "x = (x,)",
        "x = [x]",
        "x = {0: x}",
        "x = (lambda g: lambda: g)(x)",
    ] {
        let src = format!("x = []\nfor i in range(1000000):\n    {body}\n");
        let r = run_project_with_limits(
            &proj(&[("main.star", "load('a.star', 'x')\n"), ("a.star", &src)]),
            &input(Kind::Indicator, 10),
            &Limits::default(),
        );
        let e = r.error.expect(body);
        assert!(e.message.contains("top level"), "{body}: {}", e.message);
        assert_eq!(e.file.as_deref(), Some("a.star"));
    }
}

#[test]
fn modules_can_still_do_reasonable_top_level_work() {
    ok_p(&[
        (
            "main.star",
            "load('lib/t.star', 'TABLE', 'f')\nprint(len(TABLE), f(3))\n",
        ),
        (
            "lib/t.star",
            "TABLE = [i * i for i in range(2000)]\ndef f(i):\n    return TABLE[i]\n",
        ),
    ]);
}

#[test]
fn recursion_across_files_is_still_bounded() {
    let e = err_p(&[
        ("main.star", "load('a.star', 'f')\nf(1)\n"),
        ("a.star", "def f(n):\n    return f(n + 1)\n"),
    ]);
    assert!(e.message.contains("nested"), "{}", e.message);
    assert_eq!(e.file.as_deref(), Some("a.star"));
}

#[test]
fn failed_runs_discard_outputs_but_keep_logs() {
    let r = go_p(&[
        (
            "main.star",
            "load('a.star', 'x')\nplot('p', close)\nfail('late')\n",
        ),
        ("a.star", "print('before')\nplot('q', close)\nx = 1\n"),
    ]);
    assert!(r.error.is_some());
    assert!(r.plots.is_empty());
    assert_eq!(r.logs, vec!["before"]);
}

#[test]
fn project_json_is_a_plain_map() {
    let p = proj(&[("main.star", "x"), ("a/b.star", "y")]);
    let j = serde_json::to_string(&p).unwrap();
    assert_eq!(j, r#"{"a/b.star":"y","main.star":"x"}"#);
    let back: Project = serde_json::from_str(&j).unwrap();
    assert_eq!(back, p);
}

/// The project shipped in `examples/projects/trend-filter` (the one documented in docs/LANGUAGE.md).
pub fn example_project() -> Project {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/projects/trend-filter");
    let mut files = std::collections::BTreeMap::new();
    for rel in ["main.star", "lib/signals.star", "lib/filters.star"] {
        files.insert(
            rel.to_string(),
            std::fs::read_to_string(dir.join(rel)).unwrap(),
        );
    }
    Project { files }
}

#[test]
fn the_documented_example_project_runs() {
    let p = example_project();
    assert!(compile_project(&p).is_ok());
    let r = run_project(&p, &input(Kind::Strategy, 1000));
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.plots.len(), 2);
    assert!(!r.signals.is_empty());
    assert_eq!(r.logs, vec!["bars: 1000"]);
    assert!(r.stats.is_some());
}
