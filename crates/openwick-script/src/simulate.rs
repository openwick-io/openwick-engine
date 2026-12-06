//! Glue between the script runtime and the `openwick-backtest` simulator: signals in, a contract `Report` out.
//!
//! Parameter overrides use the existing `RunInput::params` (`param(name, default)` reads them), so a sweep is
//! just the same script run many times with different `params`.
use openwick_backtest::metrics::{self, MetricsConfig};
use openwick_backtest::report::{build_report, hash_bars, ManifestInput, Report, ReportParts};
use openwick_backtest::robustness::{
    grid_sweep, monte_carlo, oos_split, split_index, McSpec, OosSpec, SweepError, SweepSpec,
};
use openwick_backtest::sim::{self, FundingPoint, Settings, Signal, SimResult, Warning};
use openwick_backtest::Side;
use serde::{Deserialize, Serialize};

use crate::{
    run_project_in_current_thread, run_project_with_limits, Bar, Kind, Limits, Project, RunInput,
    RunResult, ScriptError,
};

type Runner<'a> = &'a dyn Fn(&RunInput) -> RunResult;

fn default_max_cells() -> usize {
    2000
}

/// Options of [`run_report`] (the engine-side part of the API's `RunRequest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportRequest {
    pub settings: Settings,
    #[serde(default)]
    pub sweep: Option<SweepSpec>,
    #[serde(default)]
    pub monte_carlo: Option<McSpec>,
    #[serde(default)]
    pub oos: Option<OosSpec>,
    /// Funding series (replaces `settings.funding_pct_per_8h`).
    #[serde(default)]
    pub funding: Option<Vec<FundingPoint>>,
    #[serde(default)]
    pub metrics: Option<MetricsConfig>,
    /// Upper bound on sweep cells (checked before anything runs).
    #[serde(default = "default_max_cells")]
    pub max_sweep_cells: usize,
    /// Hash of the dataset as the host stores it; computed from the bars when absent.
    #[serde(default)]
    pub dataset_hash: Option<String>,
    #[serde(default)]
    pub dataset_declared_source: String,
    #[serde(default)]
    pub engine_build: Option<String>,
    /// Supplied by the host: the engine reads no clock.
    #[serde(default)]
    pub created_at: String,
}

/// Simulator bars from script bars.
pub fn sim_bars(bars: &[Bar]) -> Vec<sim::Bar> {
    bars.iter()
        .map(|b| sim::Bar {
            t: b.t,
            o: b.o,
            h: b.h,
            l: b.l,
            c: b.c,
            v: b.v,
        })
        .collect()
}

/// Simulator signals from a script run (emission order is kept within a bar).
pub fn signals_from(result: &RunResult) -> Vec<Signal> {
    result
        .signals
        .iter()
        .filter_map(|s| {
            Some(Signal {
                index: s.index,
                side: Side::parse(&s.side)?,
                stop: s.stop_loss,
                target: s.take_profit,
                note: s.note.clone(),
            })
        })
        .collect()
}

/// SHA-256 of the project: sorted `path`, NUL, content, NUL for every file.
pub fn project_hash(project: &Project) -> String {
    let mut buf = Vec::new();
    for (path, src) in &project.files {
        buf.extend_from_slice(path.as_bytes());
        buf.push(0);
        buf.extend_from_slice(src.as_bytes());
        buf.push(0);
    }
    openwick_backtest::hash::sha256_hex(&buf)
}

fn sim_err(e: sim::SimError) -> ScriptError {
    ScriptError::new(e.0, None)
}

/// Runs the script once and simulates it over all bars.
pub fn simulate_project(
    project: &Project,
    input: &RunInput,
    limits: &Limits,
    settings: &Settings,
    funding: Option<&[FundingPoint]>,
) -> Result<(RunResult, SimResult), ScriptError> {
    simulate_with(
        &|i| run_project_with_limits(project, i, limits),
        input,
        settings,
        funding,
    )
}

fn simulate_with(
    runner: Runner,
    input: &RunInput,
    settings: &Settings,
    funding: Option<&[FundingPoint]>,
) -> Result<(RunResult, SimResult), ScriptError> {
    let result = runner(input);
    if let Some(e) = &result.error {
        return Err(e.clone());
    }
    let sim = sim::simulate(
        &sim_bars(&input.bars),
        &signals_from(&result),
        settings,
        funding,
    )
    .map_err(sim_err)?;
    Ok((result, sim))
}

/// A number as JSON: integral values become integers so `param(name, <int default>)` accepts them.
fn json_number(x: f64) -> serde_json::Value {
    if x.fract() == 0.0 && x.abs() < 2_147_483_647.0 {
        serde_json::Value::from(x as i64)
    } else {
        serde_json::Number::from_f64(x)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null)
    }
}

/// Full pipeline: main run, optional sweep (on the in-sample window when `oos` is set), optional out-of-sample
/// split and Monte Carlo, assembled into the contract `Report`.
pub fn run_report(
    project: &Project,
    input: &RunInput,
    req: &ReportRequest,
    limits: &Limits,
) -> Result<Report, ScriptError> {
    report_with(
        &|i| run_project_with_limits(project, i, limits),
        project,
        input,
        req,
    )
}

/// [`run_report`] without spawning threads (wasm, or a host that already sized the stack; see
/// [`crate::INTERPRETER_STACK_BYTES`]).
pub fn run_report_in_current_thread(
    project: &Project,
    input: &RunInput,
    req: &ReportRequest,
    limits: &Limits,
) -> Result<Report, ScriptError> {
    report_with(
        &|i| run_project_in_current_thread(project, i, limits),
        project,
        input,
        req,
    )
}

fn report_with(
    runner: Runner,
    project: &Project,
    input: &RunInput,
    req: &ReportRequest,
) -> Result<Report, ScriptError> {
    let cfg = req.metrics.unwrap_or_default();
    let funding = req.funding.as_deref();
    let bars = sim_bars(&input.bars);
    let mut base = input.clone();
    base.kind = Kind::Strategy;
    let (result, full) = simulate_with(runner, &base, &req.settings, funding)?;
    let signals = signals_from(&result);
    let objective_window = match &req.oos {
        Some(o) => split_index(bars.len(), o.split_pct).map_err(sim_err)?,
        None => bars.len(),
    };

    let sweep = match &req.sweep {
        None => None,
        Some(spec) => {
            let mut run_cell = |values: &[f64]| -> Result<metrics::Metrics, ScriptError> {
                let mut params = match &base.params {
                    serde_json::Value::Object(m) => m.clone(),
                    _ => Default::default(),
                };
                for (r, v) in spec.params.iter().zip(values) {
                    params.insert(r.name.clone(), json_number(*v));
                }
                let cell_input = RunInput {
                    params: serde_json::Value::Object(params),
                    ..base.clone()
                };
                let r = runner(&cell_input);
                if let Some(e) = r.error {
                    return Err(e);
                }
                let sigs: Vec<Signal> = signals_from(&r)
                    .into_iter()
                    .filter(|s| s.index < objective_window)
                    .collect();
                let s = sim::simulate(&bars[..objective_window], &sigs, &req.settings, funding)
                    .map_err(sim_err)?;
                Ok(metrics::compute(&s, &cfg))
            };
            match grid_sweep(
                &spec.params,
                spec.objective,
                req.max_sweep_cells,
                &mut run_cell,
            ) {
                Ok(s) => Some(s),
                Err(SweepError::Invalid(m)) => return Err(ScriptError::new(m, None)),
                Err(SweepError::Run(e)) => return Err(e),
            }
        }
    };

    let objective = req
        .sweep
        .as_ref()
        .map(|s| s.objective)
        .unwrap_or(openwick_backtest::robustness::Objective::NetReturn);
    let oos = match &req.oos {
        None => None,
        Some(spec) => Some(
            oos_split(
                &bars,
                &signals,
                &req.settings,
                funding,
                spec,
                &cfg,
                objective,
            )
            .map_err(sim_err)?,
        ),
    };

    let mut extra_warnings = vec![];
    let mc = match &req.monte_carlo {
        None => None,
        Some(spec) => {
            let additive = req.settings.sizing.mode == sim::SizingMode::FixedNotional;
            match monte_carlo(&full.trades, req.settings.initial_capital, spec, additive) {
                Ok(m) => Some(m),
                Err(e) => {
                    extra_warnings.push(Warning::new("monte_carlo_skipped", e));
                    None
                }
            }
        }
    };

    Ok(build_report(ReportParts {
        manifest: ManifestInput {
            script_hash: project_hash(project),
            dataset_hash: req.dataset_hash.clone().unwrap_or_else(|| hash_bars(&bars)),
            dataset_declared_source: req.dataset_declared_source.clone(),
            engine_build: req
                .engine_build
                .clone()
                .unwrap_or_else(|| format!("openwick-script {}", env!("CARGO_PKG_VERSION"))),
            created_at: req.created_at.clone(),
        },
        settings: &req.settings,
        metrics_cfg: &cfg,
        sim: &full,
        oos: oos.as_ref(),
        sweep,
        monte_carlo: mc,
        extra_warnings,
    }))
}
