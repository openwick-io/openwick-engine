#![allow(dead_code)]
use openwick_script::*;

pub fn input(kind: Kind, n: usize) -> RunInput {
    RunInput {
        bars: test_utils::synthetic_bars(n).into(),
        symbol: "BTCUSDT".into(),
        interval: "1h".into(),
        params: serde_json::json!({}),
        kind,
    }
}

pub fn go(src: &str) -> RunResult {
    run(src, &input(Kind::Strategy, 500))
}

/// A run that must succeed; returns the result.
pub fn ok(src: &str) -> RunResult {
    let r = go(src);
    assert!(r.error.is_none(), "unexpected error: {:?}\n{src}", r.error);
    r
}

/// A run that must fail; returns the error message.
pub fn fails(src: &str) -> ScriptError {
    go(src)
        .error
        .unwrap_or_else(|| panic!("expected an error for:\n{src}"))
}

/// Limits small enough for tests to hit them quickly.
pub fn tight() -> Limits {
    Limits {
        max_ticks: 200_000,
        wall_clock: std::time::Duration::from_secs(5),
        ..Limits::default()
    }
}

pub fn fails_tight(src: &str) -> ScriptError {
    run_with_limits(src, &input(Kind::Strategy, 500), &tight())
        .error
        .unwrap_or_else(|| panic!("expected an error for:\n{src}"))
}
