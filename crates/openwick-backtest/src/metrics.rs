//! Performance metrics. Every definition is in `docs/SIMULATOR.md`; all values are rounded to 6 decimals so
//! that last-bit differences in `powf` between platforms cannot change a result hash.
use serde::{Deserialize, Serialize};

use crate::sim::{SimResult, Trade, TradeSide, Warning};

const DAY_MS: i64 = 86_400_000;

/// Profit factor: a finite ratio or `"inf"` (no losing trade, some profit). Never 999.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProfitFactor {
    Finite(f64),
    Inf,
}

impl Serialize for ProfitFactor {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ProfitFactor::Finite(x) => s.serialize_f64(*x),
            ProfitFactor::Inf => s.serialize_str("inf"),
        }
    }
}

impl<'de> Deserialize<'de> for ProfitFactor {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            N(f64),
            S(String),
        }
        match Raw::deserialize(d)? {
            Raw::N(x) => Ok(ProfitFactor::Finite(x)),
            Raw::S(s) if s == "inf" => Ok(ProfitFactor::Inf),
            Raw::S(s) => Err(serde::de::Error::custom(format!("bad profit factor {s:?}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MetricsConfig {
    /// Annual risk-free rate in %, converted to a daily rate as `rf / periods_per_year` (default 0).
    pub risk_free_pct: f64,
    /// Minimum acceptable return per day in % for Sortino (default 0).
    pub mar_daily_pct: f64,
    /// Annualisation periods for daily returns (crypto trades every day: 365).
    pub periods_per_year: f64,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            risk_free_pct: 0.0,
            mar_daily_pct: 0.0,
            periods_per_year: 365.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawdownEpisode {
    pub start_time: i64,
    /// First time equity regained the previous peak; `None` if never.
    pub end_time: Option<i64>,
    pub depth_pct: f64,
    pub days: f64,
}

/// Contract fields first; everything after `slippage_paid`'s block is additive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub net_return_pct: f64,
    pub cagr_pct: Option<f64>,
    pub max_drawdown_pct: f64,
    pub max_drawdown_days: f64,
    pub sharpe: Option<f64>,
    pub sortino: Option<f64>,
    pub calmar: Option<f64>,
    pub profit_factor: Option<ProfitFactor>,
    pub expectancy_r: Option<f64>,
    pub win_rate_pct: Option<f64>,
    pub trades: u32,
    pub avg_win_pct: f64,
    /// Negative (average of the losing trades' `pnl_pct`).
    pub avg_loss_pct: f64,
    pub exposure_pct: f64,
    pub time_in_drawdown_pct: f64,
    pub fees_paid: f64,
    pub slippage_paid: f64,
    /// Positive = paid, negative = received.
    pub funding_paid: f64,
    // ---- additive ----
    /// Sum of trades' gross PnL (before fees, funding; slippage included in prices) over initial capital.
    pub gross_return_pct: f64,
    pub buy_hold_return_pct: f64,
    pub alpha_pct: f64,
    pub max_drawdown_abs: f64,
    pub avg_drawdown_pct: f64,
    pub ulcer_index: f64,
    pub recovery_factor: Option<f64>,
    pub top_drawdowns: Vec<DrawdownEpisode>,
    pub payoff_ratio: Option<f64>,
    /// Mean net PnL per trade in quote.
    pub expectancy: Option<f64>,
    pub largest_win: f64,
    pub largest_loss: f64,
    pub max_consecutive_wins: u32,
    pub max_consecutive_losses: u32,
    pub avg_bars_held: Option<f64>,
    pub long_trades: u32,
    pub short_trades: u32,
    pub long_pnl: f64,
    pub short_pnl: f64,
    /// Mean of `notional / equity` at the close over all bars.
    pub avg_gross_exposure_pct: f64,
    pub fees_pct_of_gross_profit: Option<f64>,
    pub slippage_pct_of_gross_profit: Option<f64>,
    pub funding_pct_of_gross_profit: Option<f64>,
    /// Daily returns used for Sharpe / Sortino, and the factor used to annualise them.
    pub sample_days: u32,
    pub annualisation_factor: f64,
    pub days: f64,
    /// Fewer than 30 trades.
    pub low_sample: bool,
}

pub fn r6(x: f64) -> f64 {
    if x.is_finite() {
        (x * 1e6).round() / 1e6
    } else {
        x
    }
}

fn o6(x: Option<f64>) -> Option<f64> {
    x.filter(|v| v.is_finite()).map(r6)
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

/// Daily returns from the bar equity series: equity at the last bar of each UTC day, relative to the previous
/// day's (the first day relative to the initial capital).
pub fn daily_returns(t: &[i64], equity: &[f64], initial: f64) -> Vec<f64> {
    let mut last: Vec<(i64, f64)> = vec![];
    for (&ti, &e) in t.iter().zip(equity) {
        let d = ti.div_euclid(DAY_MS);
        match last.last_mut() {
            Some(x) if x.0 == d => x.1 = e,
            _ => last.push((d, e)),
        }
    }
    let mut prev = initial;
    let mut out = vec![];
    for (_, e) in last {
        out.push(if prev > 0.0 { e / prev - 1.0 } else { 0.0 });
        prev = e;
    }
    out
}

/// Drawdown episodes (peak to recovery) of the equity series, with the initial capital as the first peak.
pub fn drawdown_episodes(t: &[i64], equity: &[f64], initial: f64) -> Vec<DrawdownEpisode> {
    let mut out = vec![];
    if t.is_empty() {
        return out;
    }
    let (mut peak, mut peak_t) = (initial, t[0]);
    let mut open: Option<(i64, f64, f64)> = None; // (peak time, peak value, depth)
    for (&ti, &e) in t.iter().zip(equity) {
        if e >= peak {
            if let Some((pt, _, depth)) = open.take() {
                out.push(DrawdownEpisode {
                    start_time: pt,
                    end_time: Some(ti),
                    depth_pct: depth,
                    days: (ti - pt) as f64 / DAY_MS as f64,
                });
            }
            peak = e;
            peak_t = ti;
        } else {
            let depth = (peak - e) / peak * 100.0;
            match &mut open {
                Some(o) => o.2 = o.2.max(depth),
                None => open = Some((peak_t, peak, depth)),
            }
        }
    }
    if let Some((pt, _, depth)) = open {
        let end = *t.last().unwrap_or(&pt);
        out.push(DrawdownEpisode {
            start_time: pt,
            end_time: None,
            depth_pct: depth,
            days: (end - pt) as f64 / DAY_MS as f64,
        });
    }
    out
}

/// Computes the full metric set for one simulation.
pub fn compute(sim: &SimResult, cfg: &MetricsConfig) -> Metrics {
    let init = sim.initial_capital;
    let tr = &sim.trades;
    let n = tr.len() as u32;
    let net_return = (sim.final_equity / init - 1.0) * 100.0;
    let span_days = if sim.bars == 0 {
        0.0
    } else {
        (sim.last_time + sim.interval_ms - sim.first_time) as f64 / DAY_MS as f64
    };
    let cagr = (span_days >= 1.0 && sim.final_equity > 0.0)
        .then(|| ((sim.final_equity / init).powf(365.25 / span_days) - 1.0) * 100.0)
        .or((span_days >= 1.0 && sim.final_equity <= 0.0).then_some(-100.0));

    // drawdown
    let dd = &sim.equity.drawdown_pct;
    let max_dd = dd.iter().cloned().fold(0.0, f64::max);
    let mut peak = init;
    let mut max_dd_abs = 0.0_f64;
    for &e in &sim.equity.equity {
        peak = peak.max(e);
        max_dd_abs = max_dd_abs.max(peak - e);
    }
    let episodes = drawdown_episodes(&sim.equity.t, &sim.equity.equity, init);
    let max_dd_days = episodes.iter().map(|e| e.days).fold(0.0, f64::max);
    let avg_dd = if episodes.is_empty() {
        0.0
    } else {
        episodes.iter().map(|e| e.depth_pct).sum::<f64>() / episodes.len() as f64
    };
    let mut top = episodes.clone();
    top.sort_by(|a, b| b.depth_pct.total_cmp(&a.depth_pct));
    top.truncate(5);
    let in_dd = dd.iter().filter(|x| **x > 0.0).count();
    let nb = sim.equity.equity.len().max(1) as f64;
    let ulcer = (dd.iter().map(|x| x * x).sum::<f64>() / nb).sqrt();

    // daily-return ratios
    let rets = daily_returns(&sim.equity.t, &sim.equity.equity, init);
    let ann = cfg.periods_per_year.sqrt();
    let (mut sharpe, mut sortino) = (None, None);
    if rets.len() >= 2 {
        let m = mean(&rets);
        let var = rets.iter().map(|r| (r - m).powi(2)).sum::<f64>() / (rets.len() - 1) as f64;
        let sd = var.sqrt();
        let rf = cfg.risk_free_pct / 100.0 / cfg.periods_per_year;
        if sd > 0.0 {
            sharpe = Some((m - rf) / sd * ann);
        }
        let mar = cfg.mar_daily_pct / 100.0;
        let down = (rets.iter().map(|r| (r - mar).min(0.0).powi(2)).sum::<f64>()
            / rets.len() as f64)
            .sqrt();
        if down > 0.0 {
            sortino = Some((m - mar) / down * ann);
        }
    }
    let calmar = match (cagr, max_dd > 0.0) {
        (Some(c), true) => Some(c / max_dd),
        _ => None,
    };

    // trades
    let wins: Vec<&Trade> = tr.iter().filter(|t| t.pnl > 0.0).collect();
    let losses: Vec<&Trade> = tr.iter().filter(|t| t.pnl < 0.0).collect();
    let gp: f64 = wins.iter().map(|t| t.pnl).sum();
    let gl: f64 = losses.iter().map(|t| t.pnl).sum();
    let pf = if gl < 0.0 {
        Some(ProfitFactor::Finite(gp / -gl))
    } else if gp > 0.0 {
        Some(ProfitFactor::Inf)
    } else {
        None
    };
    let rs: Vec<f64> = tr.iter().filter_map(|t| t.r_multiple).collect();
    let avg = |v: &[&Trade], f: fn(&Trade) -> f64| {
        if v.is_empty() {
            0.0
        } else {
            v.iter().map(|t| f(t)).sum::<f64>() / v.len() as f64
        }
    };
    let avg_win_amt = avg(&wins, |t| t.pnl);
    let avg_loss_amt = avg(&losses, |t| t.pnl);
    let (mut cw, mut cl, mut mw, mut ml) = (0u32, 0u32, 0u32, 0u32);
    for t in tr {
        if t.pnl > 0.0 {
            cw += 1;
            cl = 0;
        } else if t.pnl < 0.0 {
            cl += 1;
            cw = 0;
        } else {
            cw = 0;
            cl = 0;
        }
        mw = mw.max(cw);
        ml = ml.max(cl);
    }
    let fees: f64 = tr.iter().map(|t| t.fees).sum();
    let slip: f64 = tr.iter().map(|t| t.slippage).sum();
    let fund: f64 = tr.iter().map(|t| t.funding).sum();
    let gross_total: f64 = tr.iter().map(|t| t.gross_pnl).sum();
    let gross_profit: f64 = tr.iter().map(|t| t.gross_pnl.max(0.0)).sum();
    let share = |x: f64| (gross_profit > 0.0).then_some(x / gross_profit * 100.0);
    let pnl_of = |side: TradeSide| {
        tr.iter()
            .filter(|t| t.side == side)
            .map(|t| t.pnl)
            .sum::<f64>()
    };
    let count_of = |side: TradeSide| tr.iter().filter(|t| t.side == side).count() as u32;
    let nonempty = !tr.is_empty();

    Metrics {
        net_return_pct: r6(net_return),
        cagr_pct: o6(cagr),
        max_drawdown_pct: r6(max_dd),
        max_drawdown_days: r6(max_dd_days),
        sharpe: o6(sharpe),
        sortino: o6(sortino),
        calmar: o6(calmar),
        profit_factor: pf.map(|p| match p {
            ProfitFactor::Finite(x) => ProfitFactor::Finite(r6(x)),
            i => i,
        }),
        expectancy_r: o6((!rs.is_empty()).then(|| mean(&rs))),
        win_rate_pct: o6(nonempty.then_some(wins.len() as f64 / tr.len() as f64 * 100.0)),
        trades: n,
        avg_win_pct: r6(avg(&wins, |t| t.pnl_pct)),
        avg_loss_pct: r6(avg(&losses, |t| t.pnl_pct)),
        exposure_pct: r6(sim.exposed_bars as f64 / sim.bars.max(1) as f64 * 100.0),
        time_in_drawdown_pct: r6(in_dd as f64 / nb * 100.0),
        fees_paid: r6(fees),
        slippage_paid: r6(slip),
        funding_paid: r6(fund),
        gross_return_pct: r6(gross_total / init * 100.0),
        buy_hold_return_pct: r6(sim.buy_hold_return_pct),
        alpha_pct: r6(net_return - sim.buy_hold_return_pct),
        max_drawdown_abs: r6(max_dd_abs),
        avg_drawdown_pct: r6(avg_dd),
        ulcer_index: r6(ulcer),
        recovery_factor: o6((max_dd_abs > 0.0).then_some((sim.final_equity - init) / max_dd_abs)),
        top_drawdowns: top
            .into_iter()
            .map(|e| DrawdownEpisode {
                depth_pct: r6(e.depth_pct),
                days: r6(e.days),
                ..e
            })
            .collect(),
        payoff_ratio: o6(
            (!wins.is_empty() && !losses.is_empty()).then_some(avg_win_amt / -avg_loss_amt)
        ),
        expectancy: o6(nonempty.then(|| tr.iter().map(|t| t.pnl).sum::<f64>() / tr.len() as f64)),
        largest_win: r6(tr.iter().map(|t| t.pnl).fold(0.0, f64::max)),
        largest_loss: r6(tr.iter().map(|t| t.pnl).fold(0.0, f64::min)),
        max_consecutive_wins: mw,
        max_consecutive_losses: ml,
        avg_bars_held: o6(
            nonempty.then(|| tr.iter().map(|t| t.bars_held as f64).sum::<f64>() / tr.len() as f64)
        ),
        long_trades: count_of(TradeSide::Long),
        short_trades: count_of(TradeSide::Short),
        long_pnl: r6(pnl_of(TradeSide::Long)),
        short_pnl: r6(pnl_of(TradeSide::Short)),
        avg_gross_exposure_pct: r6(sim.gross_exposure_sum / nb * 100.0),
        fees_pct_of_gross_profit: o6(share(fees)),
        slippage_pct_of_gross_profit: o6(share(slip)),
        funding_pct_of_gross_profit: o6(share(fund)),
        sample_days: rets.len() as u32,
        annualisation_factor: r6(ann),
        days: r6(span_days),
        low_sample: n < 30,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonthlyReturn {
    /// `YYYY-MM` (UTC).
    pub month: String,
    pub return_pct: f64,
}

/// Civil date (year, month) of a Unix-ms timestamp (UTC), proleptic Gregorian.
pub fn year_month(t_ms: i64) -> (i64, u32) {
    let z = t_ms.div_euclid(DAY_MS) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m as u32)
}

/// Month-by-month return from month-end equity (first month relative to the initial capital).
pub fn monthly_returns(sim: &SimResult) -> Vec<MonthlyReturn> {
    let mut ends: Vec<((i64, u32), f64)> = vec![];
    for (&t, &e) in sim.equity.t.iter().zip(&sim.equity.equity) {
        let ym = year_month(t);
        match ends.last_mut() {
            Some(x) if x.0 == ym => x.1 = e,
            _ => ends.push((ym, e)),
        }
    }
    let mut prev = sim.initial_capital;
    ends.into_iter()
        .map(|((y, m), e)| {
            let r = if prev > 0.0 {
                (e / prev - 1.0) * 100.0
            } else {
                0.0
            };
            prev = e;
            MonthlyReturn {
                month: format!("{y:04}-{m:02}"),
                return_pct: r6(r),
            }
        })
        .collect()
}

/// Warnings derived from metrics and run context.
pub fn warnings(m: &Metrics, trials: usize) -> Vec<Warning> {
    let mut w = vec![];
    if m.low_sample {
        w.push(Warning::new(
            "low_sample",
            format!(
                "Only {} trades: statistics from fewer than 30 trades are unreliable",
                m.trades
            ),
        ));
    }
    if trials >= OVERFIT_TRIALS {
        w.push(Warning::new(
            "overfit_risk",
            format!("{trials} parameter combinations were tried: the best result is biased upward (best of {trials})"),
        ));
    }
    w
}

/// Trials at or above this count raise `overfit_risk`.
pub const OVERFIT_TRIALS: usize = 20;
