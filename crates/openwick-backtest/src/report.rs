//! Assembles the API contract's `Report` and its run manifest.
use serde::{Deserialize, Serialize};

use crate::hash::{canonical_json, hash_json, sha256_hex};
use crate::metrics::{self, Metrics, MetricsConfig, MonthlyReturn};
use crate::robustness::{MonteCarlo, OosOutcome, OosSummary, Sweep};
use crate::sim::{EquityCurve, Settings, SimResult, Trade, Warning};

/// Bumped whenever a simulator rule changes results.
pub const SIMULATOR_VERSION: &str = "1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub script_hash: String,
    pub dataset_hash: String,
    pub dataset_declared_source: String,
    pub engine_build: String,
    pub simulator_version: String,
    pub settings_hash: String,
    pub trials: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub result_hash: String,
    pub created_at: String,
    /// Always `"computation"`: this script ran on data with this hash; nothing about the data's truth.
    pub verified_scope: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub manifest: Manifest,
    pub metrics: Metrics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oos_metrics: Option<Metrics>,
    pub equity: EquityCurve,
    pub monthly_returns: Vec<MonthlyReturn>,
    pub trades: Vec<Trade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep: Option<Sweep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monte_carlo: Option<MonteCarlo>,
    pub warnings: Vec<Warning>,
    /// Additive: in-sample metrics, split point and degradation ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oos: Option<OosSummary>,
}

/// Everything the manifest needs from the caller (the engine never reads a clock or hashes datasets itself).
#[derive(Debug, Clone)]
pub struct ManifestInput {
    pub script_hash: String,
    pub dataset_hash: String,
    pub dataset_declared_source: String,
    pub engine_build: String,
    pub created_at: String,
}

pub struct ReportParts<'a> {
    pub manifest: ManifestInput,
    pub settings: &'a Settings,
    pub metrics_cfg: &'a MetricsConfig,
    pub sim: &'a SimResult,
    pub oos: Option<&'a OosOutcome>,
    pub sweep: Option<Sweep>,
    pub monte_carlo: Option<MonteCarlo>,
    /// Extra warnings, e.g. a skipped Monte Carlo.
    pub extra_warnings: Vec<Warning>,
}

/// `sha256` of the canonical JSON of `{metrics, trades, equity}`.
pub fn result_hash(metrics: &Metrics, trades: &[Trade], equity: &EquityCurve) -> String {
    let v = serde_json::json!({
        "metrics": metrics,
        "trades": trades,
        "equity": equity,
    });
    sha256_hex(canonical_json(&v).as_bytes())
}

pub fn settings_hash(settings: &Settings) -> String {
    hash_json(settings)
}

/// Content hash of bars (fallback when the caller has no dataset hash): canonical JSON of the bar list.
pub fn hash_bars(bars: &[crate::sim::Bar]) -> String {
    hash_json(&bars)
}

pub fn build_report(p: ReportParts) -> Report {
    let m = metrics::compute(p.sim, p.metrics_cfg);
    let trials = p.sweep.as_ref().map_or(1, |s| s.cells.len().max(1));
    let mut warnings = p.sim.warnings.clone();
    warnings.extend(metrics::warnings(&m, trials));
    warnings.extend(p.extra_warnings);
    let manifest = Manifest {
        script_hash: p.manifest.script_hash,
        dataset_hash: p.manifest.dataset_hash,
        dataset_declared_source: p.manifest.dataset_declared_source,
        engine_build: p.manifest.engine_build,
        simulator_version: SIMULATOR_VERSION.into(),
        settings_hash: settings_hash(p.settings),
        trials: trials as u32,
        seed: p.monte_carlo.as_ref().map(|m| m.seed),
        result_hash: result_hash(&m, &p.sim.trades, &p.sim.equity),
        created_at: p.manifest.created_at,
        verified_scope: "computation".into(),
    };
    Report {
        manifest,
        metrics: m,
        oos_metrics: p.oos.map(|o| o.oos_metrics.clone()),
        equity: p.sim.equity.clone(),
        monthly_returns: metrics::monthly_returns(p.sim),
        trades: p.sim.trades.clone(),
        sweep: p.sweep,
        monte_carlo: p.monte_carlo,
        warnings,
        oos: p.oos.map(|o| o.summary.clone()),
    }
}
