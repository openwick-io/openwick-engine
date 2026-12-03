//! Every file in `examples/` must run on 500 synthetic bars: strategies trade, indicators plot and stay quiet.
mod common;
use common::*;
use openwick_script::*;
use std::path::PathBuf;

fn examples() -> Vec<(String, Kind, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut v = vec![];
    for e in std::fs::read_dir(&dir).expect("examples dir") {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "star") {
            let src = std::fs::read_to_string(&p).unwrap();
            let first = src.lines().next().unwrap_or_default();
            let kind = match first.strip_prefix("# kind: ") {
                Some("strategy") => Kind::Strategy,
                Some("indicator") => Kind::Indicator,
                _ => panic!(
                    "{}: first line must be `# kind: strategy|indicator`",
                    p.display()
                ),
            };
            v.push((
                p.file_stem().unwrap().to_string_lossy().into_owned(),
                kind,
                src,
            ));
        }
    }
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

#[test]
fn there_are_24_examples() {
    let ex = examples();
    assert_eq!(ex.len(), 24);
    assert_eq!(ex.iter().filter(|e| e.1 == Kind::Strategy).count(), 14);
    assert_eq!(ex.iter().filter(|e| e.1 == Kind::Indicator).count(), 10);
}

#[test]
fn every_example_compiles() {
    for (name, _, src) in examples() {
        compile(&src).unwrap_or_else(|e| panic!("{name}: {}", e.display()));
    }
}

#[test]
fn every_example_runs_on_500_bars() {
    for (name, kind, src) in examples() {
        let r = run(&src, &input(kind, 500));
        assert!(r.error.is_none(), "{name}: {:?}", r.error);
        assert_eq!(r.bars, 500);
        assert!(!r.plots.is_empty(), "{name} plotted nothing");
        for p in &r.plots {
            assert_eq!(p.points.len(), 500, "{name}/{}", p.name);
        }
        match kind {
            Kind::Strategy => {
                assert!(!r.signals.is_empty(), "strategy {name} emitted no signals");
                let st = r
                    .stats
                    .as_ref()
                    .unwrap_or_else(|| panic!("{name}: no stats"));
                assert!(st.max_drawdown_pct >= 0.0);
            }
            Kind::Indicator => {
                assert!(r.signals.is_empty(), "indicator {name} emitted signals");
                assert!(r.stats.is_none());
            }
        }
    }
}

#[test]
fn examples_are_deterministic() {
    for (name, kind, src) in examples() {
        let mut a = run(&src, &input(kind, 500));
        let mut b = run(&src, &input(kind, 500));
        a.duration_ms = 0;
        b.duration_ms = 0;
        assert_eq!(a, b, "{name}");
    }
}

#[test]
fn examples_run_with_params_overrides() {
    let (_, _, src) = examples().into_iter().find(|e| e.0 == "ema_cross").unwrap();
    let mut inp = input(Kind::Strategy, 500);
    inp.params = serde_json::json!({"fast": 5, "slow": 40, "stop_pct": 1.5});
    let custom = run(&src, &inp);
    let default = run(&src, &input(Kind::Strategy, 500));
    assert!(custom.error.is_none());
    assert_ne!(custom.signals, default.signals);
}
