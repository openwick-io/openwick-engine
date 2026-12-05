//! Robustness tooling: out-of-sample split, grid sweep, seeded Monte Carlo. Pure and deterministic (no clock,
//! no OS randomness, no transcendental functions in the resampling path), so wasm and native agree.
use serde::{Deserialize, Serialize};

use crate::metrics::{self, Metrics, MetricsConfig, ProfitFactor};
use crate::sim::{simulate, Bar, FundingPoint, Settings, Signal, SimError, SimResult, Trade};

// ---------------------------------------------------------------- objective

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    NetReturn,
    Sharpe,
    Calmar,
    ProfitFactor,
}

impl Objective {
    /// Ranking score: `None` when undefined (e.g. no trades); profit factor `inf` is `+inf`.
    pub fn score(self, m: &Metrics) -> Option<f64> {
        match self {
            Objective::NetReturn => Some(m.net_return_pct),
            Objective::Sharpe => m.sharpe,
            Objective::Calmar => m.calmar,
            Objective::ProfitFactor => m.profit_factor.map(|p| match p {
                ProfitFactor::Finite(x) => x,
                ProfitFactor::Inf => f64::INFINITY,
            }),
        }
    }
}

// ---------------------------------------------------------------- OOS split

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OosSpec {
    /// The last `split_pct` % of bars are held out.
    pub split_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OosSummary {
    pub split_pct: f64,
    /// First out-of-sample bar index (in the full data).
    pub split_index: usize,
    pub split_time: i64,
    pub is_metrics: Metrics,
    /// `oos objective / is objective`; null unless both are defined and the in-sample one is positive.
    pub degradation_ratio: Option<f64>,
    pub objective: Objective,
}

pub struct OosOutcome {
    pub is: SimResult,
    pub oos: SimResult,
    pub is_metrics: Metrics,
    pub oos_metrics: Metrics,
    pub summary: OosSummary,
}

/// Index where the held-out window starts.
pub fn split_index(n: usize, split_pct: f64) -> Result<usize, SimError> {
    if !(split_pct.is_finite() && split_pct > 0.0 && split_pct < 100.0) {
        return Err(SimError(
            "oos.split_pct must be between 0 and 100 (exclusive)".into(),
        ));
    }
    let k = ((n as f64) * (1.0 - split_pct / 100.0)).floor() as usize;
    if k < 1 || k >= n {
        return Err(SimError("oos split leaves an empty window".into()));
    }
    Ok(k)
}

/// Simulates `bars[..k]` and `bars[k..]` independently, each flat with the full initial capital. Signals must
/// have been produced from the full series (indicators keep their warm-up); signals before `k` belong to the
/// in-sample window, signals from `k` on to the out-of-sample one (re-indexed). A position open at the split is
/// closed at the end of the in-sample window.
pub fn oos_split(
    bars: &[Bar],
    signals: &[Signal],
    settings: &Settings,
    funding: Option<&[FundingPoint]>,
    spec: &OosSpec,
    cfg: &MetricsConfig,
    objective: Objective,
) -> Result<OosOutcome, SimError> {
    let k = split_index(bars.len(), spec.split_pct)?;
    let is_sigs: Vec<Signal> = signals.iter().filter(|s| s.index < k).cloned().collect();
    let oos_sigs: Vec<Signal> = signals
        .iter()
        .filter(|s| s.index >= k)
        .map(|s| Signal {
            index: s.index - k,
            ..s.clone()
        })
        .collect();
    let is = simulate(&bars[..k], &is_sigs, settings, funding)?;
    let oos_settings = Settings {
        warmup_bars: 0,
        ..settings.clone()
    };
    let oos = simulate(&bars[k..], &oos_sigs, &oos_settings, funding)?;
    let is_metrics = metrics::compute(&is, cfg);
    let oos_metrics = metrics::compute(&oos, cfg);
    let degradation = match (objective.score(&is_metrics), objective.score(&oos_metrics)) {
        (Some(a), Some(b)) if a.is_finite() && b.is_finite() && a > 0.0 => Some(metrics::r6(b / a)),
        _ => None,
    };
    let summary = OosSummary {
        split_pct: spec.split_pct,
        split_index: k,
        split_time: bars[k].t,
        is_metrics: is_metrics.clone(),
        degradation_ratio: degradation,
        objective,
    };
    Ok(OosOutcome {
        is,
        oos,
        is_metrics,
        oos_metrics,
        summary,
    })
}

// ---------------------------------------------------------------- sweep

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamRange {
    pub name: String,
    pub from: f64,
    pub to: f64,
    pub step: f64,
}

impl ParamRange {
    /// Grid values `from, from+step, ...` up to and including `to` (tolerating float noise). Computed as
    /// `from + i * step` rounded to 12 decimals, never by repeated addition.
    pub fn values(&self) -> Result<Vec<f64>, String> {
        if !(self.from.is_finite() && self.to.is_finite() && self.step.is_finite())
            || self.step <= 0.0
            || self.to < self.from
        {
            return Err(format!(
                "param {:?}: need finite from <= to and step > 0",
                self.name
            ));
        }
        let n = ((self.to - self.from) / self.step + 1e-9).floor() as u64 + 1;
        if n > 1_000_000 {
            return Err(format!("param {:?}: too many values", self.name));
        }
        Ok((0..n)
            .map(|i| ((self.from + i as f64 * self.step) * 1e12).round() / 1e12)
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SweepSpec {
    pub params: Vec<ParamRange>,
    pub objective: Objective,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SweepCell {
    pub values: Vec<f64>,
    /// Objective value; null when undefined (no trades) or infinite (profit factor `inf`).
    pub objective: Option<f64>,
    pub trades: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sweep {
    pub params: Vec<String>,
    /// Row-major: the last parameter varies fastest.
    pub cells: Vec<SweepCell>,
    /// Values of the best cell (first on ties; empty if no cell has a defined objective).
    pub best: Vec<f64>,
    /// Additive: mean of the objective over each cell and its axis neighbours ("plateau, not peak").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plateau: Vec<Option<f64>>,
}

#[derive(Debug)]
pub enum SweepError<E> {
    Invalid(String),
    Run(E),
}

/// Number of grid cells (the trial count), without running anything.
pub fn grid_size(ranges: &[ParamRange]) -> Result<usize, String> {
    if ranges.is_empty() {
        return Err("a sweep needs at least one parameter".into());
    }
    let mut total = 1usize;
    for r in ranges {
        total = total
            .checked_mul(r.values()?.len())
            .ok_or("sweep is too large")?;
    }
    Ok(total)
}

/// Runs `run(values)` for every grid point (values aligned with `ranges`) and collects the objective.
/// `max_cells` bounds the grid (checked before anything runs).
pub fn grid_sweep<E>(
    ranges: &[ParamRange],
    objective: Objective,
    max_cells: usize,
    mut run: impl FnMut(&[f64]) -> Result<Metrics, E>,
) -> Result<Sweep, SweepError<E>> {
    let total = grid_size(ranges).map_err(SweepError::Invalid)?;
    if total > max_cells {
        return Err(SweepError::Invalid(format!(
            "sweep has {total} cells, the limit is {max_cells}"
        )));
    }
    let axes: Vec<Vec<f64>> = ranges
        .iter()
        .map(|r| r.values().map_err(SweepError::Invalid))
        .collect::<Result<_, _>>()?;
    let mut cells = Vec::with_capacity(total);
    let mut scores: Vec<Option<f64>> = Vec::with_capacity(total);
    for flat in 0..total {
        let mut rem = flat;
        let mut idx = vec![0usize; axes.len()];
        for a in (0..axes.len()).rev() {
            idx[a] = rem % axes[a].len();
            rem /= axes[a].len();
        }
        let values: Vec<f64> = idx.iter().zip(&axes).map(|(&i, ax)| ax[i]).collect();
        let m = run(&values).map_err(SweepError::Run)?;
        let score = objective.score(&m);
        scores.push(score);
        cells.push(SweepCell {
            values,
            objective: score.filter(|s| s.is_finite()).map(metrics::r6),
            trades: m.trades,
        });
    }
    let mut best: Option<usize> = None;
    for (i, s) in scores.iter().enumerate() {
        if let Some(s) = s {
            if best.is_none_or(|b| *s > scores[b].unwrap_or(f64::NEG_INFINITY)) {
                best = Some(i);
            }
        }
    }
    // plateau
    let lens: Vec<usize> = axes.iter().map(|a| a.len()).collect();
    let finite: Vec<Option<f64>> = scores.iter().map(|s| s.filter(|v| v.is_finite())).collect();
    let mut plateau = Vec::with_capacity(total);
    for flat in 0..total {
        let mut stride = 1usize;
        let mut acc: Vec<f64> = finite[flat].into_iter().collect();
        for a in (0..lens.len()).rev() {
            let i = (flat / stride) % lens[a];
            if i > 0 {
                acc.extend(finite[flat - stride]);
            }
            if i + 1 < lens[a] {
                acc.extend(finite[flat + stride]);
            }
            stride *= lens[a];
        }
        plateau.push(
            (!acc.is_empty()).then(|| metrics::r6(acc.iter().sum::<f64>() / acc.len() as f64)),
        );
    }
    Ok(Sweep {
        params: ranges.iter().map(|r| r.name.clone()).collect(),
        best: best.map(|b| cells[b].values.clone()).unwrap_or_default(),
        cells,
        plateau,
    })
}

// ---------------------------------------------------------------- RNG

/// SplitMix64 (used to seed and as a reference generator).
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// xoshiro256++ seeded through SplitMix64. Deterministic across platforms.
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut sm = SplitMix64(seed);
        Self {
            s: [sm.next_u64(), sm.next_u64(), sm.next_u64(), sm.next_u64()],
        }
    }

    pub fn from_state(s: [u64; 4]) -> Self {
        Self { s }
    }

    pub fn next_u64(&mut self) -> u64 {
        let r = self.s[0]
            .wrapping_add(self.s[3])
            .rotate_left(23)
            .wrapping_add(self.s[0]);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        r
    }

    /// Uniform integer in `[0, n)` (Lemire's method with rejection: no modulo bias). `n` must be > 0.
    pub fn below(&mut self, n: u64) -> u64 {
        let mut m = (self.next_u64() as u128) * (n as u128);
        let mut l = m as u64;
        if l < n {
            let t = n.wrapping_neg() % n;
            while l < t {
                m = (self.next_u64() as u128) * (n as u128);
                l = m as u64;
            }
        }
        (m >> 64) as u64
    }

    /// Fisher-Yates.
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            v.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------- Monte Carlo

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McMethod {
    Shuffle,
    Bootstrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct McSpec {
    pub runs: u32,
    pub seed: u64,
    pub method: McMethod,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fan {
    /// Number of trades taken (0 = initial capital).
    pub t: Vec<f64>,
    /// Equity (quote) percentiles after `t` trades.
    pub p5: Vec<f64>,
    pub p50: Vec<f64>,
    pub p95: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonteCarlo {
    pub runs: u32,
    pub seed: u64,
    pub p5_return_pct: f64,
    pub p50_return_pct: f64,
    pub p95_return_pct: f64,
    pub p95_max_drawdown_pct: f64,
    pub prob_loss_pct: f64,
    pub fan: Fan,
    // additive
    pub method: McMethod,
    pub p5_max_drawdown_pct: f64,
    pub p50_max_drawdown_pct: f64,
    /// `true` when trade PnL was added in quote (fixed notional), `false` when compounded as account returns.
    pub additive: bool,
}

pub const MAX_MC_RUNS: u32 = 100_000;
const FAN_POINTS: usize = 500;

/// Linear-interpolation percentile (type 7) of an ascending-sorted slice, `q` in [0, 1].
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// Monte Carlo over the trade list. Each trade contributes its account return `pnl / equity before entry`
/// (compounded), or its quote `pnl` when `additive`. Shuffle keeps the multiset of trades and randomises order
/// (so the final return is identical in every run and only the drawdown varies); bootstrap draws `n` trades
/// with replacement. Drawdown is measured on the equity after each closed trade (intra-trade excursions are
/// not resampled).
pub fn monte_carlo(
    trades: &[Trade],
    initial_capital: f64,
    spec: &McSpec,
    additive: bool,
) -> Result<MonteCarlo, String> {
    if trades.is_empty() {
        return Err("no trades to resample".into());
    }
    if spec.runs == 0 || spec.runs > MAX_MC_RUNS {
        return Err(format!(
            "monte_carlo.runs must be between 1 and {MAX_MC_RUNS}"
        ));
    }
    if !(initial_capital.is_finite() && initial_capital > 0.0) {
        return Err("initial capital must be positive".into());
    }
    // per-trade contribution
    let mut eq = initial_capital;
    let contrib: Vec<f64> = trades
        .iter()
        .map(|t| {
            let c = if additive {
                t.pnl
            } else if eq > 0.0 {
                t.pnl / eq
            } else {
                0.0
            };
            eq += t.pnl;
            c
        })
        .collect();
    let n = contrib.len();
    let steps: Vec<usize> = if n < FAN_POINTS {
        (0..=n).collect()
    } else {
        (0..FAN_POINTS).map(|i| i * n / (FAN_POINTS - 1)).collect()
    };
    let runs = spec.runs as usize;
    let mut rng = Rng::new(spec.seed);
    let mut order: Vec<usize> = (0..n).collect();
    let mut finals = Vec::with_capacity(runs);
    let mut dds = Vec::with_capacity(runs);
    let mut cols: Vec<Vec<f64>> = vec![Vec::with_capacity(runs); steps.len()];
    for _ in 0..runs {
        if spec.method == McMethod::Shuffle {
            rng.shuffle(&mut order);
        }
        let mut e = initial_capital;
        let mut peak = e;
        let mut max_dd = 0.0_f64;
        let mut next_step = 0usize;
        // step 0 = initial capital
        while next_step < steps.len() && steps[next_step] == 0 {
            cols[next_step].push(e);
            next_step += 1;
        }
        for k in 0..n {
            let c = match spec.method {
                McMethod::Shuffle => contrib[order[k]],
                McMethod::Bootstrap => contrib[rng.below(n as u64) as usize],
            };
            e = if additive { e + c } else { e * (1.0 + c) };
            if e < 0.0 {
                e = 0.0;
            }
            peak = peak.max(e);
            if peak > 0.0 {
                max_dd = max_dd.max((peak - e) / peak * 100.0);
            }
            while next_step < steps.len() && steps[next_step] == k + 1 {
                cols[next_step].push(e);
                next_step += 1;
            }
        }
        finals.push((e / initial_capital - 1.0) * 100.0);
        dds.push(max_dd);
    }
    let loss = finals.iter().filter(|r| **r < 0.0).count() as f64 / runs as f64 * 100.0;
    finals.sort_by(f64::total_cmp);
    dds.sort_by(f64::total_cmp);
    let mut fan = Fan {
        t: steps.iter().map(|s| *s as f64).collect(),
        p5: vec![],
        p50: vec![],
        p95: vec![],
    };
    for col in &mut cols {
        col.sort_by(f64::total_cmp);
        fan.p5.push(metrics::r6(percentile(col, 0.05)));
        fan.p50.push(metrics::r6(percentile(col, 0.50)));
        fan.p95.push(metrics::r6(percentile(col, 0.95)));
    }
    Ok(MonteCarlo {
        runs: spec.runs,
        seed: spec.seed,
        p5_return_pct: metrics::r6(percentile(&finals, 0.05)),
        p50_return_pct: metrics::r6(percentile(&finals, 0.50)),
        p95_return_pct: metrics::r6(percentile(&finals, 0.95)),
        p95_max_drawdown_pct: metrics::r6(percentile(&dds, 0.95)),
        prob_loss_pct: metrics::r6(loss),
        fan,
        method: spec.method,
        p5_max_drawdown_pct: metrics::r6(percentile(&dds, 0.05)),
        p50_max_drawdown_pct: metrics::r6(percentile(&dds, 0.50)),
        additive,
    })
}
