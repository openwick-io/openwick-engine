use openwick_backtest::robustness::{McMethod, McSpec, Objective, OosSpec, ParamRange, SweepSpec};
use openwick_backtest::sim::{Fees, Settings, Sizing, SizingMode};
use openwick_script::simulate::{run_report, ReportRequest};
use openwick_script::{test_utils, Kind, Limits, Project, RunInput};

const SRC: &str = r#"
# kind: strategy
fast = ema(close, param("fast", 5))
slow = ema(close, param("slow", 20))
up = crossover(fast, slow)
dn = crossunder(fast, slow)
for i in range(len(close)):
    if up[i]:
        signal(i, "buy", stop=close[i] * 0.95)
    if dn[i]:
        signal(i, "sell")
"#;

fn input() -> RunInput {
    RunInput {
        bars: test_utils::synthetic_bars(600).into(),
        symbol: "TEST".into(),
        interval: "1h".into(),
        params: serde_json::json!({}),
        kind: Kind::Strategy,
    }
}

fn request() -> ReportRequest {
    ReportRequest {
        settings: Settings {
            allow_short: true,
            fees: Fees {
                maker_pct: 0.02,
                taker_pct: 0.05,
            },
            slippage_pct: 0.02,
            sizing: Sizing {
                mode: SizingMode::PercentEquity,
                value: 50.0,
            },
            ..Settings::default()
        },
        sweep: None,
        monte_carlo: None,
        oos: None,
        funding: None,
        metrics: None,
        max_sweep_cells: 100,
        dataset_hash: Some("abc".into()),
        dataset_declared_source: "unit test".into(),
        engine_build: Some("test-build".into()),
        created_at: "2026-01-01T00:00:00Z".into(),
    }
}

#[test]
fn report_is_deterministic_and_matches_contract() {
    let p = Project::single(SRC);
    let a = run_report(&p, &input(), &request(), &Limits::default()).unwrap();
    let b = run_report(&p, &input(), &request(), &Limits::default()).unwrap();
    assert_eq!(a, b);
    assert!(!a.trades.is_empty());
    assert_eq!(a.manifest.dataset_hash, "abc");
    assert_eq!(a.manifest.engine_build, "test-build");
    assert_eq!(a.equity.t.len(), 600);
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["manifest"]["verified_scope"], "computation");
    assert!(v["trades"][0]["exit_reason"].is_string());
}

#[test]
fn sweep_overrides_params_and_counts_trials() {
    let p = Project::single(SRC);
    let mut req = request();
    req.sweep = Some(SweepSpec {
        params: vec![
            ParamRange {
                name: "fast".into(),
                from: 3.0,
                to: 9.0,
                step: 2.0,
            },
            ParamRange {
                name: "slow".into(),
                from: 20.0,
                to: 30.0,
                step: 10.0,
            },
        ],
        objective: Objective::NetReturn,
    });
    req.monte_carlo = Some(McSpec {
        runs: 100,
        seed: 7,
        method: McMethod::Bootstrap,
    });
    req.oos = Some(OosSpec { split_pct: 30.0 });
    let r = run_report(&p, &input(), &req, &Limits::default()).unwrap();
    let s = r.sweep.as_ref().unwrap();
    assert_eq!(s.cells.len(), 8); // 4 x 2
    assert_eq!(r.manifest.trials, 8);
    assert_eq!(s.params, vec!["fast", "slow"]);
    // different params really give different results
    let distinct: std::collections::HashSet<String> = s
        .cells
        .iter()
        .map(|c| format!("{:?}{}", c.objective, c.trades))
        .collect();
    assert!(distinct.len() > 1, "param overrides had no effect");
    assert!(r.oos_metrics.is_some() && r.oos.is_some());
    assert_eq!(r.manifest.seed, Some(7));
    // a sweep cell equals a standalone run with those params (in-sample window)
    let best = s.best.clone();
    let mut single = request();
    single.oos = Some(OosSpec { split_pct: 30.0 });
    let mut inp = input();
    inp.params = serde_json::json!({"fast": best[0], "slow": best[1]});
    let one = run_report(&p, &inp, &single, &Limits::default()).unwrap();
    let best_cell = s.cells.iter().find(|c| c.values == best).unwrap();
    assert_eq!(
        Some(one.oos.unwrap().is_metrics.net_return_pct),
        best_cell.objective
    );
}

#[test]
fn script_errors_and_bad_requests_are_reported() {
    let p = Project::single("# kind: strategy\nx = nope(1)");
    assert!(run_report(&p, &input(), &request(), &Limits::default()).is_err());
    let mut req = request();
    req.settings.leverage = 0.0;
    assert!(run_report(&Project::single(SRC), &input(), &req, &Limits::default()).is_err());
    let mut req = request();
    req.sweep = Some(SweepSpec {
        params: vec![ParamRange {
            name: "fast".into(),
            from: 1.0,
            to: 1000.0,
            step: 1.0,
        }],
        objective: Objective::Sharpe,
    });
    req.max_sweep_cells = 10;
    let e = run_report(&Project::single(SRC), &input(), &req, &Limits::default()).unwrap_err();
    assert!(e.message.contains("limit"));
}

#[test]
fn legacy_stats_are_unchanged() {
    let r = openwick_script::run(SRC, &input());
    assert!(r.stats.is_some());
}
