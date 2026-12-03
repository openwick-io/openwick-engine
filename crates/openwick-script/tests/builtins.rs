//! Builtin behaviour through the language: series helpers (hand-computed values ported from the Rhai engine),
//! argument validation, outputs and caps, and the JSON shape of `RunResult`.
mod common;
use common::*;
use openwick_script::*;

/// Runs `src` on a tiny hand-made window and returns the plotted series named "o".
fn plot_values(bars: &[(f64, f64, f64, f64, f64)], src: &str) -> Vec<Option<f64>> {
    let bars: Vec<Bar> = bars
        .iter()
        .enumerate()
        .map(|(i, &(o, h, l, c, v))| Bar {
            t: i as i64 * 3_600_000,
            o,
            h,
            l,
            c,
            v,
        })
        .collect();
    let input = RunInput {
        bars: bars.into(),
        symbol: "T".into(),
        interval: "1h".into(),
        params: serde_json::json!({}),
        kind: Kind::Indicator,
    };
    let r = run(src, &input);
    assert!(r.error.is_none(), "{:?}\n{src}", r.error);
    r.plots[0].points.iter().map(|p| p.1).collect()
}

fn closes(c: &[f64]) -> Vec<(f64, f64, f64, f64, f64)> {
    c.iter().map(|&x| (x, x, x, x, 1.0)).collect()
}

fn near(got: &[Option<f64>], want: &[Option<f64>]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        match (g, w) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!((a - b).abs() < 1e-9, "index {i}: {a} vs {b} ({got:?})"),
            _ => panic!("index {i}: {g:?} vs {w:?} ({got:?})"),
        }
    }
}

const N: Option<f64> = None;
fn s(x: f64) -> Option<f64> {
    Some(x)
}

#[test]
fn sma_ema_wma_rma_values() {
    let c = closes(&[1., 2., 3., 4., 5.]);
    near(
        &plot_values(&c, "plot('o', sma(close, 3))"),
        &[N, N, s(2.), s(3.), s(4.)],
    );
    near(
        &plot_values(&c, "plot('o', ema(close, 3))"),
        &[N, N, s(2.), s(3.), s(4.)],
    );
    near(
        &plot_values(&c, "plot('o', wma(close, 3))"),
        &[N, N, s(14. / 6.), s(20. / 6.), s(26. / 6.)],
    );
    near(
        &plot_values(&closes(&[3., 6., 9., 12.]), "plot('o', rma(close, 3))"),
        &[N, N, s(6.), s(8.)],
    );
}

#[test]
fn nan_windows_and_none_input() {
    // a None entry is NaN: the window containing it is NaN
    near(
        &plot_values(
            &closes(&[1., 2., 3., 4.]),
            "x = [1.0, None, 3.0, 4.0, 5.0, 6.0]\nplot('o', sma(x[:4], 2))",
        ),
        &[N, N, N, s(3.5)],
    );
}

#[test]
fn rsi_wilder_values() {
    near(
        &plot_values(&closes(&[1., 2., 3., 2., 4.]), "plot('o', rsi(close, 2))"),
        &[N, N, s(100.), s(50.), s(100. - 100. / 6.)],
    );
    near(
        &plot_values(&closes(&[3., 2., 1.]), "plot('o', rsi(close, 2))"),
        &[N, N, s(0.)],
    );
}

#[test]
fn stdev_is_population() {
    let c = closes(&[2., 4., 4., 4., 5., 5., 7., 9.]);
    let v = plot_values(&c, "plot('o', stdev(close, 8))");
    assert!((v[7].unwrap() - 2.0).abs() < 1e-9);
    near(
        &plot_values(&closes(&[1., 3., 5.]), "plot('o', stdev(close, 2))"),
        &[N, s(1.), s(1.)],
    );
}

#[test]
fn highest_lowest_change_roc() {
    let c = closes(&[3., 1., 4., 1., 5., 9., 2., 6.]);
    near(
        &plot_values(&c, "plot('o', highest(close, 3))"),
        &[N, N, s(4.), s(4.), s(5.), s(9.), s(9.), s(9.)],
    );
    near(
        &plot_values(&c, "plot('o', lowest(close, 3))"),
        &[N, N, s(1.), s(1.), s(1.), s(1.), s(2.), s(2.)],
    );
    near(
        &plot_values(&closes(&[1., 2., 4., 8.]), "plot('o', change(close, 2))"),
        &[N, N, s(3.), s(6.)],
    );
    near(
        &plot_values(&closes(&[100., 110., 99.]), "plot('o', roc(close, 1))"),
        &[N, s(10.), s(-10.)],
    );
}

#[test]
fn tr_atr_obv_vwap() {
    let bars = [
        (9., 10., 8., 9., 1.),
        (9., 12., 9., 11., 1.),
        (11., 11., 7., 8., 1.),
    ];
    near(
        &plot_values(&bars, "plot('o', tr())"),
        &[s(2.), s(3.), s(4.)],
    );
    near(
        &plot_values(&bars, "plot('o', atr(2))"),
        &[N, s(2.5), s(3.25)],
    );
    let bars = [
        (1., 1., 1., 10., 5.),
        (1., 1., 1., 11., 3.),
        (1., 1., 1., 10., 2.),
        (1., 1., 1., 10., 7.),
        (1., 1., 1., 12., 1.),
    ];
    near(
        &plot_values(&bars, "plot('o', obv())"),
        &[s(0.), s(3.), s(1.), s(1.), s(2.)],
    );
    // vwap resets at each UTC day (24 hourly bars per day)
    let mut day: Vec<(f64, f64, f64, f64, f64)> = (0..25).map(|_| (2., 3., 1., 2., 1.)).collect();
    day[24] = (6., 9., 3., 6., 2.);
    let v = plot_values(&day, "plot('o', vwap())");
    assert!((v[0].unwrap() - 2.0).abs() < 1e-9 && (v[23].unwrap() - 2.0).abs() < 1e-9);
    assert!((v[24].unwrap() - 6.0).abs() < 1e-9);
}

#[test]
fn macd_and_bbands_are_dicts() {
    let c = closes(&[1., 2., 3., 4., 5., 6.]);
    let m = |key: &str| {
        plot_values(
            &c,
            &format!("m = macd(close, 2, 3, 2)\nplot('o', m['{key}'])"),
        )
    };
    near(&m("macd"), &[N, N, s(0.5), s(0.5), s(0.5), s(0.5)]);
    near(&m("signal"), &[N, N, N, s(0.5), s(0.5), s(0.5)]);
    near(&m("hist"), &[N, N, N, s(0.), s(0.), s(0.)]);
    let c = closes(&[1., 3., 5.]);
    let b = |key: &str| {
        plot_values(
            &c,
            &format!("b = bbands(close, 2, 2.0)\nplot('o', b['{key}'])"),
        )
    };
    near(&b("middle"), &[N, s(2.), s(4.)]);
    near(&b("upper"), &[N, s(4.), s(6.)]);
    near(&b("lower"), &[N, s(0.), s(2.)]);
    let r = ok("print(sorted(macd(close, 12, 26, 9).keys()), sorted(bbands(close, 20, 2).keys()))");
    assert_eq!(
        r.logs,
        vec!["[\"hist\", \"macd\", \"signal\"] [\"lower\", \"middle\", \"upper\"]"]
    );
}

#[test]
fn crossover_list_and_indexed_forms() {
    let r = ok(r#"
a = [1.0, 2.0, 3.0, 2.0, 1.0]
b = [2.0, 2.0, 2.0, 2.0, 2.0]
print(crossover(a, b), crossunder(a, b))
print(crossover(a, b, 2), crossover(a, b, 1), crossunder(a, b, 4), crossunder(a, 2.0, 4), crossover(2.0, a, 4))
print(crossover([None, 3.0], [2.0, 2.0]), crossover(a, 1.5, 2), crossover(a, b, 0))
"#);
    assert_eq!(
        r.logs,
        vec![
            "[False, False, True, False, False] [False, False, False, False, True]",
            "True False True True True",
            "[False, False] False False",
        ]
    );
}

#[test]
fn crossover_validates() {
    assert!(fails("crossover(1.0, 2.0)")
        .message
        .contains("at least one"));
    assert!(fails("crossover([1.0, 2.0], [1.0])")
        .message
        .contains("different lengths"));
    assert!(fails("crossover([1.0, 2.0], 1.0, 5)")
        .message
        .contains("between 0 and 1"));
    assert!(fails("crossover([1.0, 2.0], 1.0, 'x')")
        .message
        .contains("number"));
}

#[test]
fn elementwise_ops() {
    let r = ok(r#"
a = [1.0, 2.0, 4.0]
print(add(a, 1), sub(a, [1.0, 1.0, 1.0]), mul(2, a), div(a, 0), div(a, [2.0, 4.0, 8.0]), add(1, 2), div(1, 0))
"#);
    assert_eq!(
        r.logs,
        vec!["[2.0, 3.0, 5.0] [0.0, 1.0, 3.0] [2.0, 4.0, 8.0] [nan, nan, nan] [0.5, 0.5, 0.5] 3.0 nan"]
    );
    assert!(fails("add([1.0], [1.0, 2.0])")
        .message
        .contains("different lengths"));
    assert!(fails("add([1.0], 'x')").message.contains("number"));
    assert!(fails("add(close, [1.0, 'a'])").message.contains("number"));
}

#[test]
fn scalar_helpers() {
    let r = ok(r#"
print(nz(nan()), nz(nan(), 5.0), nz(3), nz(2.5), nz([1.0, nan(), 3.0], -1.0), nz(None, 7))
print(is_nan(nan()), is_nan(1.0), is_nan(1), is_nan(None))
print(sqrt(9), floor(2.7), ceil(2.1), round(2.5), round(-2.5), pow(2, 10), abs(-3), min(1, 2), max(1.5, 2))
"#);
    assert_eq!(
        r.logs,
        vec![
            "0.0 5.0 3 2.5 [1.0, -1.0, 3.0] 7.0",
            "True False False True",
            "3.0 2.0 3.0 3.0 -3.0 1024.0 3 1 2",
        ]
    );
}

#[test]
fn series_helpers_validate_arguments() {
    for (src, needle) in [
        ("sma(close, 0)", "between 1 and 5000"),
        ("sma(close, 5001)", "between 1 and 5000"),
        ("sma(close, 2.5)", "whole number"),
        ("sma(close, 'a')", "must be a number"),
        ("sma(5, 3)", "list of numbers"),
        ("sma(['a'], 3)", "only numbers"),
        ("atr(0)", "between 1 and 5000"),
        ("macd(close, 12, 0, 9)", "between 1 and 5000"),
        ("bbands(close, 20, 'x')", "number"),
        ("rsi(close)", "Missing parameter"),
    ] {
        let e = fails(src);
        assert!(e.message.contains(needle), "{src}: {}", e.message);
        assert_eq!(e.line, Some(1));
    }
}

#[test]
fn param_respects_types() {
    let mut inp = input(Kind::Strategy, 5);
    inp.params = serde_json::json!({
        "i": 7, "f": 2, "f2": 2.5, "b": false, "s": "hello", "bad_int": 2.5, "bad_s": 5, "big": 99999999999i64,
        "long_s": "x".repeat(2000)
    });
    let r = run(
        "print(param('i', 1), param('f', 1.0), param('f2', 1.0), param('b', True), param('s', 'd'))\n\
         print(param('bad_int', 3), param('bad_s', 'd'), param('big', 4), param('long_s', 'd'), param('missing', 9))",
        &inp,
    );
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.logs, vec!["7 2.0 2.5 False hello", "3 d 4 d 9"]);
    // non-object params are treated as empty
    inp.params = serde_json::json!([1, 2]);
    let r = run("print(param('x', 5))", &inp);
    assert_eq!(r.logs, vec!["5"]);
}

#[test]
fn plot_and_hline_options_and_validation() {
    let r = ok("plot('a', close)\nplot('b', close, color='#abc', pane='new')\nhline('h', 50)\nhline('g', 1.5, color='#11223344', pane='new')");
    assert_eq!(r.plots[0].color, "#4f8cff");
    assert_eq!(r.plots[0].pane, "price");
    assert_eq!(
        (r.plots[1].color.as_str(), r.plots[1].pane.as_str()),
        ("#abc", "new")
    );
    assert_eq!(r.hlines[0].value, 50.0);
    assert_eq!(r.hlines[1].pane, "new");
    for (src, needle) in [
        ("plot('a', close, color='red')", "hex color"),
        ("plot('a', close, color='#12')", "hex color"),
        ("plot('a', close, pane='side')", "pane must be"),
        ("plot('a', [1.0, 2.0])", "2 values but there are 500 bars"),
        ("plot('a', 5)", "list of numbers"),
        ("plot(5, close)", "str"),
        ("hline('h', nan())", "finite"),
        ("hline('h', 'x')", "number"),
        ("hline('h', 1.0, color='nope')", "hex color"),
    ] {
        let e = fails(src);
        assert!(e.message.contains(needle), "{src}: {}", e.message);
    }
}

#[test]
fn plot_points_use_ms_timestamps_and_null_for_nan() {
    let r = ok("plot('a', sma(close, 3))");
    let p = &r.plots[0];
    assert_eq!(p.points[0], (1_704_067_200_000, None));
    assert_eq!(p.points[1].0 - p.points[0].0, 3_600_000);
    assert!(p.points[2].1.is_some());
    let json = serde_json::to_value(&r).unwrap();
    assert!(json["plots"][0]["points"][0][1].is_null());
}

#[test]
fn plot_names_are_truncated() {
    let r = ok(&format!("plot('{}', close)", "n".repeat(200)));
    assert_eq!(r.plots[0].name.chars().count(), 64);
}

#[test]
fn signal_options_and_validation() {
    let r = ok("signal(3, 'buy', stop=90.5, target=120, note='hello')\nsignal(1, 'sell')\nsignal(2, 'close', stop=-1, target=nan())");
    assert_eq!(r.signals.len(), 3);
    assert_eq!(r.signals[0].index, 1, "signals are sorted by bar");
    assert_eq!(r.signals[0].side, "sell");
    let s = &r.signals[2];
    assert_eq!(
        (s.side.as_str(), s.stop_loss, s.take_profit, s.note.as_str()),
        ("buy", Some(90.5), Some(120.0), "hello")
    );
    let c = test_utils::synthetic_bars(500);
    assert_eq!(s.price, c[3].c);
    assert_eq!(s.bar_time, c[3].t);
    assert_eq!(r.signals[1].stop_loss, None, "non-positive stop means none");
    for (src, needle) in [
        ("signal(500, 'buy')", "between 0 and 499"),
        ("signal(-1, 'buy')", "between 0 and 499"),
        ("signal(1.5, 'buy')", "whole number"),
        ("signal(1, 'long')", "side must be"),
        ("signal(1, 'buy', stop='x')", "number"),
        ("signal(1, 'buy', note=5)", "str"),
        ("signal(1, 'buy', bogus=1)", "bogus"),
    ] {
        let e = fails(src);
        assert!(e.message.contains(needle), "{src}: {}", e.message);
    }
    let r = ok(&format!("signal(0, 'buy', note='{}')", "x".repeat(500)));
    assert_eq!(r.signals[0].note.chars().count(), 200);
}

#[test]
fn output_caps() {
    let e = fails("for i in range(21):\n    plot('p', close)");
    assert!(
        e.message.contains("Too many plots (max 20)"),
        "{}",
        e.message
    );
    let e = fails("for i in range(11):\n    hline('h', 1.0)");
    assert!(e.message.contains("Too many hlines (max 10)"));
    let e = fails("for i in range(5001):\n    signal(0, 'buy')");
    assert!(e.message.contains("Too many signals (max 5000)"));
    assert_eq!(
        ok("for i in range(5000):\n    signal(0, 'buy')")
            .signals
            .len(),
        5000
    );
}

#[test]
fn log_caps() {
    let r = ok("for i in range(500):\n    print('line', i)");
    assert_eq!(r.logs.len(), 100);
    assert_eq!(r.logs[0], "line 0");
    let r = ok(&format!(
        "print('{}')\nprint('a\\nb')\nprint()",
        "z".repeat(900)
    ));
    assert_eq!(r.logs[0].chars().count(), 501);
    assert!(r.logs[0].ends_with('…'));
    assert_eq!(&r.logs[1..], &["a", "b", ""]);
}

#[test]
fn strategies_get_stats_indicators_do_not() {
    let src = "signal(0, 'buy')\nsignal(10, 'close')\nplot('c', close)";
    let strat = run(src, &input(Kind::Strategy, 100));
    let st = strat.stats.expect("strategy stats");
    assert_eq!(st.trades, 1);
    let c = test_utils::synthetic_bars(100);
    let ret = ((c[10].c / c[0].c - 1.0) * 10000.0).round() / 100.0;
    // last bar marked flat after the exit: equals the trade return
    assert_eq!(st.net_return_pct, ret);
    let ind = run(src, &input(Kind::Indicator, 100));
    assert!(ind.stats.is_none());
    assert_eq!(
        ind.signals.len(),
        2,
        "indicators may emit signals in preview"
    );
}

#[test]
fn run_result_json_shape_is_stable() {
    let r = run(
        "plot('a', close, color='#abcdef', pane='new')\nhline('h', 1.0)\nsignal(2, 'buy', stop=1.0, note='n')\nprint('hi')",
        &input(Kind::Strategy, 5),
    );
    let v = serde_json::to_value(&r).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "bars",
            "duration_ms",
            "hlines",
            "logs",
            "plots",
            "signals",
            "stats"
        ]
    );
    let sig = &v["signals"][0];
    let mut sk: Vec<&str> = sig
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    sk.sort();
    assert_eq!(
        sk,
        [
            "bar_time",
            "note",
            "price",
            "side",
            "stop_loss",
            "take_profit"
        ]
    );
    assert!(sig["take_profit"].is_null());
    let mut pk: Vec<&str> = v["plots"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    pk.sort();
    assert_eq!(pk, ["color", "name", "pane", "points"]);
    let mut hk: Vec<&str> = v["hlines"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    hk.sort();
    assert_eq!(hk, ["color", "name", "pane", "value"]);
    let mut stk: Vec<&str> = v["stats"]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    stk.sort();
    assert_eq!(
        stk,
        ["max_drawdown_pct", "net_return_pct", "trades", "win_rate"]
    );
    assert!(v["plots"][0]["points"][0].is_array());

    let failed = run("fail('x')", &input(Kind::Strategy, 5));
    let v = serde_json::to_value(&failed).unwrap();
    assert!(v.get("stats").is_none());
    assert_eq!(v["error"]["message"], "fail: x");
    assert_eq!(v["error"]["line"], 1);
    // round trip
    let back: RunResult = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
    assert_eq!(back.signals.len(), 1);
}

#[test]
fn run_input_json_round_trip() {
    let json = r#"{"bars":[{"t":0,"o":1,"h":2,"l":0.5,"c":1.5,"v":10}],"symbol":"X","interval":"1m","params":{"a":1},"kind":"strategy"}"#;
    let inp: RunInput = serde_json::from_str(json).unwrap();
    assert_eq!(inp.kind, Kind::Strategy);
    assert_eq!(inp.bars.len(), 1);
    let minimal: RunInput = serde_json::from_str(r#"{"bars":[]}"#).unwrap();
    assert_eq!(minimal.kind, Kind::Indicator);
    assert_eq!(run("plot('a', close)", &minimal).bars, 0);
}

#[test]
fn empty_window_is_fine() {
    let inp = RunInput {
        bars: Vec::new().into(),
        symbol: String::new(),
        interval: String::new(),
        params: serde_json::Value::Null,
        kind: Kind::Strategy,
    };
    let r = run("x = sma(close, 3)\nplot('x', x)\nprint(len(close))", &inp);
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.logs, vec!["0"]);
    assert_eq!(r.stats.unwrap().trades, 0);
}
