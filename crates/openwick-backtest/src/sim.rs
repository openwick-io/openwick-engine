//! Event-driven simulator over OHLCV bars and strategy signals. See `docs/SIMULATOR.md` for every rule.
//!
//! Timeline per bar `j` (never looks at bar `j+1`):
//! 1. funding events in `(t[j-1], t[j]]` are charged to an open position;
//! 2. a carried position is checked against its levels at the *open* (gap rule);
//! 3. time stop; 4. signals emitted on bar `j-1` execute at `open[j]`;
//! 5. stop / liquidation / target are checked against `[low, high]` of bar `j` (pessimistic: adverse first);
//! 6. trailing peak, MAE/MFE and the equity mark (at the close) are updated; the last bar closes what is open.
use serde::{Deserialize, Serialize};

use crate::Side;

/// An OHLCV bar. `t` = open time, Unix ms.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

/// A strategy signal emitted on the close of bar `index`; it executes at the open of `index + 1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub index: usize,
    pub side: Side,
    /// Absolute stop-loss price.
    pub stop: Option<f64>,
    /// Absolute take-profit price.
    pub target: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizingMode {
    AllIn,
    FixedNotional,
    PercentEquity,
    FixedRisk,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sizing {
    pub mode: SizingMode,
    /// `fixed_notional`: quote amount; `percent_equity`: % of equity used as margin; `fixed_risk`: % of equity
    /// lost if the stop is hit. Ignored by `all_in`.
    #[serde(default)]
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fees {
    pub maker_pct: f64,
    pub taker_pct: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    #[default]
    NextOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Intrabar {
    #[default]
    Pessimistic,
}

fn yes() -> bool {
    true
}
fn half() -> f64 {
    0.5
}
fn is_zero(x: &usize) -> bool {
    *x == 0
}

/// Simulator settings. The first block is the API contract; the second holds additive optional extras.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub initial_capital: f64,
    pub sizing: Sizing,
    pub allow_short: bool,
    pub leverage: f64,
    pub fees: Fees,
    pub slippage_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_pct_per_8h: Option<f64>,
    #[serde(default)]
    pub execution: Execution,
    #[serde(default)]
    pub intrabar: Intrabar,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_stop_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_stop_bars: Option<u32>,
    // ---- additive extras (all optional on input) ----
    /// Bars at the start excluded from trading, equity and stats (indicator warm-up).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub warmup_bars: usize,
    /// `false`: size from `min(equity, initial_capital)` instead of current equity.
    #[serde(default = "yes")]
    pub compounding: bool,
    /// Maintenance margin as % of notional (liquidation formula).
    #[serde(default = "half")]
    pub maintenance_margin_pct: f64,
    /// Liquidation fee as % of notional, capped by the margin left.
    #[serde(default = "half")]
    pub liquidation_fee_pct: f64,
}

impl Default for Settings {
    /// Zero-cost, long-only, all-in, 1x: the closest equivalent of the legacy model (used mostly by tests).
    fn default() -> Self {
        Self {
            initial_capital: 10_000.0,
            sizing: Sizing {
                mode: SizingMode::AllIn,
                value: 0.0,
            },
            allow_short: false,
            leverage: 1.0,
            fees: Fees {
                maker_pct: 0.0,
                taker_pct: 0.0,
            },
            slippage_pct: 0.0,
            funding_pct_per_8h: None,
            execution: Execution::NextOpen,
            intrabar: Intrabar::Pessimistic,
            stop_loss_pct: None,
            take_profit_pct: None,
            trailing_stop_pct: None,
            time_stop_bars: None,
            warmup_bars: 0,
            compounding: true,
            maintenance_margin_pct: 0.5,
            liquidation_fee_pct: 0.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimError(pub String);

impl std::fmt::Display for SimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SimError {}

fn bad<T>(m: impl Into<String>) -> Result<T, SimError> {
    Err(SimError(m.into()))
}

impl Settings {
    pub fn validate(&self) -> Result<(), SimError> {
        let pos = |x: f64| x.is_finite() && x > 0.0;
        let pct = |x: f64| x.is_finite() && (0.0..100.0).contains(&x);
        if !pos(self.initial_capital) {
            return bad("initial_capital must be a positive number");
        }
        if !(self.leverage.is_finite() && (1.0..=125.0).contains(&self.leverage)) {
            return bad("leverage must be between 1 and 125");
        }
        if !pct(self.fees.maker_pct) || !pct(self.fees.taker_pct) {
            return bad("fees must be percentages in [0, 100)");
        }
        if !pct(self.slippage_pct) {
            return bad("slippage_pct must be a percentage in [0, 100)");
        }
        if !pct(self.maintenance_margin_pct) || !pct(self.liquidation_fee_pct) {
            return bad(
                "maintenance_margin_pct and liquidation_fee_pct must be percentages in [0, 100)",
            );
        }
        if 1.0 / self.leverage <= self.maintenance_margin_pct / 100.0 {
            return bad("leverage too high: initial margin must exceed the maintenance margin");
        }
        if let Some(f) = self.funding_pct_per_8h {
            if !f.is_finite() {
                return bad("funding_pct_per_8h must be finite");
            }
        }
        for (name, v) in [
            ("stop_loss_pct", self.stop_loss_pct),
            ("take_profit_pct", self.take_profit_pct),
            ("trailing_stop_pct", self.trailing_stop_pct),
        ] {
            if let Some(x) = v {
                let ok = pos(x) && (x < 100.0 || name == "take_profit_pct");
                if !ok {
                    return bad(format!("{name} must be a percentage in (0, 100)"));
                }
            }
        }
        if self.time_stop_bars == Some(0) {
            return bad("time_stop_bars must be at least 1");
        }
        match self.sizing.mode {
            SizingMode::AllIn => {}
            _ if !pos(self.sizing.value) => {
                return bad("sizing.value must be positive for this sizing mode")
            }
            SizingMode::PercentEquity | SizingMode::FixedRisk if self.sizing.value > 100.0 => {
                return bad("sizing.value is a percentage and must be at most 100")
            }
            _ => {}
        }
        Ok(())
    }
}

/// One funding observation: `rate_pct` is the percentage of notional exchanged at time `t` (longs pay when > 0).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FundingPoint {
    pub t: i64,
    pub rate_pct: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExitReason {
    Signal,
    Stop,
    Target,
    Trailing,
    Time,
    Liquidation,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TradeSide {
    Long,
    Short,
}

/// A closed trade. The first block is the API contract; `gross_pnl`, `funding` and `slippage` are additive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trade {
    pub id: u32,
    pub side: TradeSide,
    pub entry_time: i64,
    pub entry_price: f64,
    pub exit_time: i64,
    pub exit_price: f64,
    pub exit_reason: ExitReason,
    /// Quantity in base units.
    pub size: f64,
    /// Net PnL in quote: `gross_pnl - fees - funding` (slippage is already inside the fill prices).
    pub pnl: f64,
    /// `pnl` as % of the entry notional.
    pub pnl_pct: f64,
    /// `pnl / initial risk`; null when the trade had no stop.
    pub r_multiple: Option<f64>,
    /// Maximum adverse excursion, % of entry price, >= 0.
    pub mae_pct: f64,
    /// Maximum favourable excursion, % of entry price, >= 0.
    pub mfe_pct: f64,
    /// Entry plus exit (or liquidation) fees.
    pub fees: f64,
    pub bars_held: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub gross_pnl: f64,
    /// Funding paid (positive) or received (negative).
    pub funding: f64,
    /// Slippage cost in quote (informational, already inside prices).
    pub slippage: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
}

impl Warning {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Per-bar equity (marked at the bar close). `drawdown_pct` is >= 0 (peak includes the initial capital).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EquityCurve {
    pub t: Vec<i64>,
    pub equity: Vec<f64>,
    pub drawdown_pct: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub from: i64,
    pub to: i64,
    pub missing_bars: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DataReport {
    /// Median distance between bars (0 for fewer than two bars).
    pub interval_ms: i64,
    pub gaps: Vec<Gap>,
    pub zero_volume_bars: usize,
}

/// Checks bars; errors on anything the simulator cannot trust (never repairs data).
pub fn validate_bars(bars: &[Bar]) -> Result<DataReport, SimError> {
    for (i, b) in bars.iter().enumerate() {
        if ![b.o, b.h, b.l, b.c]
            .iter()
            .all(|x| x.is_finite() && *x > 0.0)
            || !b.v.is_finite()
            || b.v < 0.0
        {
            return bad(format!(
                "bar {i}: prices must be finite and positive, volume finite and >= 0"
            ));
        }
        if b.h < b.l || b.o > b.h || b.o < b.l || b.c > b.h || b.c < b.l {
            return bad(format!(
                "bar {i}: inconsistent OHLC (open/close outside high/low)"
            ));
        }
        if i > 0 && b.t <= bars[i - 1].t {
            return bad(format!(
                "bar {i}: time {} is not after the previous bar ({}): duplicate or non-monotonic timestamps",
                b.t,
                bars[i - 1].t
            ));
        }
    }
    let mut diffs: Vec<i64> = bars.windows(2).map(|w| w[1].t - w[0].t).collect();
    diffs.sort_unstable();
    let interval_ms = diffs.get(diffs.len() / 2).copied().unwrap_or(0);
    let mut gaps = vec![];
    if interval_ms > 0 {
        for w in bars.windows(2) {
            let d = w[1].t - w[0].t;
            if d * 2 > interval_ms * 3 {
                gaps.push(Gap {
                    from: w[0].t,
                    to: w[1].t,
                    missing_bars: (d / interval_ms - 1) as u64,
                });
            }
        }
    }
    Ok(DataReport {
        interval_ms,
        gaps,
        zero_volume_bars: bars.iter().filter(|b| b.v == 0.0).count(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimResult {
    pub trades: Vec<Trade>,
    pub equity: EquityCurve,
    pub initial_capital: f64,
    pub final_equity: f64,
    /// Index of the first simulated bar (warm-up length).
    pub start_index: usize,
    pub bars: usize,
    pub first_time: i64,
    pub last_time: i64,
    pub interval_ms: i64,
    /// Bars during which a position was held.
    pub exposed_bars: usize,
    /// Sum over bars of `notional / equity` at the close (0 when flat).
    pub gross_exposure_sum: f64,
    /// Buy-and-hold over the simulated bars: `close_last / open_first - 1`, in %, no costs.
    pub buy_hold_return_pct: f64,
    pub warnings: Vec<Warning>,
    pub data: DataReport,
}

struct Pos {
    dir: f64,
    qty: f64,
    entry: f64,
    entry_time: i64,
    notional: f64,
    margin: f64,
    stop: Option<f64>,
    target: Option<f64>,
    trail_pct: Option<f64>,
    peak: f64,
    liq: f64,
    init_risk: Option<f64>,
    fees: f64,
    funding: f64,
    slippage: f64,
    cash_before: f64,
    bars_held: u32,
    min_low: f64,
    max_high: f64,
    note: Option<String>,
}

impl Pos {
    fn trail_level(&self) -> Option<f64> {
        self.trail_pct
            .map(|p| self.peak * (1.0 - self.dir * p / 100.0))
    }

    /// Adverse levels, each with its reason, most binding first is decided by the caller.
    fn stop_level(&self) -> Option<(f64, ExitReason)> {
        match (self.stop, self.trail_level()) {
            (Some(s), Some(t)) => Some(if self.dir * t > self.dir * s {
                (t, ExitReason::Trailing)
            } else {
                (s, ExitReason::Stop)
            }),
            (Some(s), None) => Some((s, ExitReason::Stop)),
            (None, Some(t)) => Some((t, ExitReason::Trailing)),
            (None, None) => None,
        }
    }
}

const MS_8H: i64 = 8 * 3_600_000;

struct Engine<'a> {
    s: &'a Settings,
    cash: f64,
    pos: Option<Pos>,
    trades: Vec<Trade>,
    skipped: [u32; 2],
}

impl Engine<'_> {
    fn base_equity(&self) -> f64 {
        if self.s.compounding {
            self.cash
        } else {
            self.cash.min(self.s.initial_capital)
        }
    }

    fn mark(&self, price: f64) -> f64 {
        match &self.pos {
            Some(p) => self.cash + p.dir * p.qty * (price - p.entry),
            None => self.cash,
        }
    }

    fn open(&mut self, bar: &Bar, dir: f64, sig: &Signal) {
        let s = self.s;
        let slip = s.slippage_pct / 100.0;
        let fill = (bar.o * (1.0 + dir * slip)).clamp(bar.l, bar.h);
        let stop = sig
            .stop
            .or_else(|| s.stop_loss_pct.map(|p| fill * (1.0 - dir * p / 100.0)));
        let target = sig
            .target
            .or_else(|| s.take_profit_pct.map(|p| fill * (1.0 + dir * p / 100.0)));
        let trail_pct = s.trailing_stop_pct;
        // The stop that would be hit first at entry defines the initial risk.
        let risk_stop = match (stop, trail_pct.map(|p| fill * (1.0 - dir * p / 100.0))) {
            (Some(a), Some(b)) => Some(if dir * a > dir * b { a } else { b }),
            (a, b) => a.or(b),
        };
        let eq = self.cash;
        if eq <= 0.0 || !eq.is_finite() {
            return;
        }
        let base = self.base_equity();
        let (l, f) = (s.leverage, s.fees.taker_pct / 100.0);
        let max_n = eq / (1.0 / l + f);
        let n = match s.sizing.mode {
            SizingMode::AllIn => base * l / (1.0 + l * f),
            SizingMode::FixedNotional => s.sizing.value,
            SizingMode::PercentEquity => base * s.sizing.value / 100.0 * l,
            SizingMode::FixedRisk => match risk_stop {
                Some(st) if dir * (fill - st) > 0.0 => {
                    base * s.sizing.value / 100.0 / (fill - st).abs() * fill
                }
                Some(_) => {
                    self.skipped[1] += 1;
                    return;
                }
                None => {
                    self.skipped[0] += 1;
                    return;
                }
            },
        }
        .min(max_n);
        if !(n.is_finite() && n > 0.0) {
            return;
        }
        let qty = n / fill;
        let notional = qty * fill;
        let fee = notional * f;
        let margin = notional / l;
        let mmr = s.maintenance_margin_pct / 100.0;
        self.pos = Some(Pos {
            dir,
            qty,
            entry: fill,
            entry_time: bar.t,
            notional,
            margin,
            stop,
            target,
            trail_pct,
            peak: fill,
            liq: fill * (1.0 - dir * (1.0 / l - mmr)),
            init_risk: risk_stop.map(|st| qty * (fill - st).abs()),
            fees: fee,
            funding: 0.0,
            slippage: qty * (fill - bar.o).abs(),
            cash_before: self.cash,
            bars_held: 0,
            min_low: fill,
            max_high: fill,
            note: (!sig.note.is_empty()).then(|| sig.note.clone()),
        });
        self.cash -= fee;
    }

    /// Closes the position: `fill` is the final price, `reference` the price before slippage.
    #[allow(clippy::too_many_arguments)]
    fn close(
        &mut self,
        bar: &Bar,
        fill: f64,
        reference: f64,
        fee_pct: f64,
        reason: ExitReason,
        at_open: bool,
    ) {
        let Some(mut p) = self.pos.take() else { return };
        // MAE/MFE: bars after the entry bar were folded in at their close; fold in this bar's range unless the
        // exit happened at its open (the range after the open is then not part of the trade).
        if at_open {
            p.min_low = p.min_low.min(fill);
            p.max_high = p.max_high.max(fill);
        } else {
            p.min_low = p.min_low.min(bar.l).min(fill);
            p.max_high = p.max_high.max(bar.h).max(fill);
        }
        let gross = p.dir * p.qty * (fill - p.entry);
        let fee;
        let applied_gross;
        if reason == ExitReason::Liquidation {
            applied_gross = gross.max(-p.margin);
            let fee_cap = (p.margin + applied_gross).max(0.0);
            fee = (self.s.liquidation_fee_pct / 100.0 * p.qty * fill).min(fee_cap);
        } else {
            applied_gross = gross;
            fee = fee_pct / 100.0 * p.qty * fill;
        }
        self.cash += applied_gross - fee;
        if self.cash < 0.0 {
            self.cash = 0.0;
        }
        p.fees += fee;
        p.slippage += p.qty * (fill - reference).abs();
        let pnl = self.cash - p.cash_before;
        let (mae, mfe) = if p.dir > 0.0 {
            (p.entry - p.min_low, p.max_high - p.entry)
        } else {
            (p.max_high - p.entry, p.entry - p.min_low)
        };
        self.trades.push(Trade {
            id: self.trades.len() as u32 + 1,
            side: if p.dir > 0.0 {
                TradeSide::Long
            } else {
                TradeSide::Short
            },
            entry_time: p.entry_time,
            entry_price: p.entry,
            exit_time: bar.t,
            exit_price: fill,
            exit_reason: reason,
            size: p.qty,
            pnl,
            pnl_pct: pnl / p.notional * 100.0,
            r_multiple: p.init_risk.filter(|r| *r > 0.0).map(|r| pnl / r),
            mae_pct: (mae / p.entry * 100.0).max(0.0),
            mfe_pct: (mfe / p.entry * 100.0).max(0.0),
            fees: p.fees,
            bars_held: p.bars_held,
            note: p.note,
            gross_pnl: pnl + p.fees + p.funding,
            funding: p.funding,
            slippage: p.slippage,
        });
    }

    fn market_exit(&mut self, bar: &Bar, price: f64, reason: ExitReason, at_open: bool) {
        let Some(dir) = self.pos.as_ref().map(|p| p.dir) else {
            return;
        };
        let fill = (price * (1.0 - dir * self.s.slippage_pct / 100.0)).clamp(bar.l, bar.h);
        self.close(bar, fill, price, self.s.fees.taker_pct, reason, at_open);
    }

    /// Checks stop / liquidation / target against the price range `[lo, hi]` reached since the open.
    /// Returns true if the position was closed.
    fn check_levels(&mut self, bar: &Bar, lo: f64, hi: f64, at_open: bool) -> bool {
        let Some(p) = &self.pos else { return false };
        let (dir, liq, target, stop) = (p.dir, p.liq, p.target, p.stop_level());
        let touched = |level: f64| if dir > 0.0 { lo <= level } else { hi >= level };
        // Adverse levels: the one closest to the entry is reached first. Ties go to liquidation (listed first).
        let mut hit: Option<(f64, ExitReason)> = None;
        let mut consider = |level: f64, reason: ExitReason| {
            if touched(level) && hit.is_none_or(|(h, _)| dir * level > dir * h) {
                hit = Some((level, reason));
            }
        };
        consider(liq, ExitReason::Liquidation);
        if let Some((lv, r)) = stop {
            consider(lv, r);
        }
        if let Some((level, reason)) = hit {
            // gap rule: the fill is the worse of the level and the open
            let worse = if dir > 0.0 {
                level.min(bar.o)
            } else {
                level.max(bar.o)
            };
            if reason == ExitReason::Liquidation {
                let fill = worse.clamp(bar.l, bar.h);
                self.close(bar, fill, worse, 0.0, reason, at_open);
            } else {
                self.market_exit(bar, worse, reason, at_open);
            }
            return true;
        }
        if let Some(t) = target {
            let reached = if dir > 0.0 { hi >= t } else { lo <= t };
            if reached {
                // resting limit: filled at the target, or at the open if the bar gapped through it
                let fill = if dir > 0.0 {
                    t.max(bar.o)
                } else {
                    t.min(bar.o)
                }
                .clamp(bar.l, bar.h);
                self.close(
                    bar,
                    fill,
                    fill,
                    self.s.fees.maker_pct,
                    ExitReason::Target,
                    at_open,
                );
                return true;
            }
        }
        false
    }

    fn apply_signal(&mut self, bar: &Bar, sig: &Signal) {
        let held = self.pos.as_ref().map(|p| p.dir);
        match (sig.side, held) {
            (Side::Close, Some(_)) => self.market_exit(bar, bar.o, ExitReason::Signal, true),
            (Side::Buy, None) => self.open(bar, 1.0, sig),
            (Side::Buy, Some(d)) if d < 0.0 => {
                self.market_exit(bar, bar.o, ExitReason::Signal, true);
                self.open(bar, 1.0, sig);
            }
            (Side::Sell, None) if self.s.allow_short => self.open(bar, -1.0, sig),
            (Side::Sell, Some(d)) if d > 0.0 => {
                self.market_exit(bar, bar.o, ExitReason::Signal, true);
                if self.s.allow_short {
                    self.open(bar, -1.0, sig);
                }
            }
            _ => {}
        }
    }

    fn funding(&mut self, rate_pct: f64, mark: f64) {
        if let Some(p) = &mut self.pos {
            let amt = p.dir * p.qty * mark * rate_pct / 100.0;
            self.cash -= amt;
            p.funding += amt;
        }
    }
}

/// Runs the simulation. `signals` may be in any order (same-bar signals keep their relative order). Signals on
/// the last bar cannot execute (no next open) and are ignored. `funding`, when given, replaces the constant
/// `funding_pct_per_8h`.
pub fn simulate(
    bars: &[Bar],
    signals: &[Signal],
    settings: &Settings,
    funding: Option<&[FundingPoint]>,
) -> Result<SimResult, SimError> {
    settings.validate()?;
    let data = validate_bars(bars)?;
    if let Some(f) = funding {
        if f.windows(2).any(|w| w[1].t <= w[0].t) || f.iter().any(|x| !x.rate_pct.is_finite()) {
            return bad("funding series must be finite with strictly increasing times");
        }
    }
    let n = bars.len();
    let start = settings.warmup_bars;
    if n == 0 {
        return Ok(SimResult {
            trades: vec![],
            equity: EquityCurve::default(),
            initial_capital: settings.initial_capital,
            final_equity: settings.initial_capital,
            start_index: 0,
            bars: 0,
            first_time: 0,
            last_time: 0,
            interval_ms: 0,
            exposed_bars: 0,
            gross_exposure_sum: 0.0,
            buy_hold_return_pct: 0.0,
            warnings: vec![],
            data,
        });
    }
    if start >= n {
        return bad("warmup_bars leaves no bars to simulate");
    }
    let mut sigs: Vec<&Signal> = signals.iter().collect();
    sigs.sort_by_key(|s| s.index); // stable
    let mut sk = 0usize;
    let mut fk = 0usize;
    let mut eng = Engine {
        s: settings,
        cash: settings.initial_capital,
        pos: None,
        trades: vec![],
        skipped: [0, 0],
    };
    let mut eq = EquityCurve::default();
    let mut peak = settings.initial_capital;
    let (mut exposed, mut gross_sum) = (0usize, 0.0);
    for j in start..n {
        let bar = &bars[j];
        // 1. funding in (t[j-1], t[j]]
        if j > start {
            let prev = &bars[j - 1];
            let mark_at = |f: i64| if f == bar.t { bar.o } else { prev.o };
            if let Some(series) = funding {
                while fk < series.len() && series[fk].t <= prev.t {
                    fk += 1;
                }
                while fk < series.len() && series[fk].t <= bar.t {
                    eng.funding(series[fk].rate_pct, mark_at(series[fk].t));
                    fk += 1;
                }
            } else if let (Some(rate), true) = (settings.funding_pct_per_8h, eng.pos.is_some()) {
                let mut f = (prev.t.div_euclid(MS_8H) + 1) * MS_8H;
                while f <= bar.t {
                    eng.funding(rate, mark_at(f));
                    f += MS_8H;
                }
            }
        }
        // 2. gap checks at the open for a carried position
        if eng.pos.is_some() {
            eng.check_levels(bar, bar.o, bar.o, true);
        }
        // 3. time stop
        if let (Some(p), Some(n_bars)) = (&eng.pos, settings.time_stop_bars) {
            if p.bars_held >= n_bars {
                eng.market_exit(bar, bar.o, ExitReason::Time, true);
            }
        }
        // 4. signals from the previous bar
        if j > start {
            while sk < sigs.len() && sigs[sk].index + 1 < j {
                sk += 1;
            }
            while sk < sigs.len() && sigs[sk].index + 1 == j {
                eng.apply_signal(bar, sigs[sk]);
                sk += 1;
            }
        }
        // 5. intrabar
        if eng.pos.is_some() {
            exposed += 1;
            if let Some(p) = &mut eng.pos {
                p.bars_held += 1;
            }
            eng.check_levels(bar, bar.l, bar.h, false);
        }
        // 6. end of bar
        if let Some(p) = &mut eng.pos {
            p.min_low = p.min_low.min(bar.l);
            p.max_high = p.max_high.max(bar.h);
            p.peak = if p.dir > 0.0 {
                p.peak.max(bar.h)
            } else {
                p.peak.min(bar.l)
            };
        }
        let held_notional = eng.pos.as_ref().map(|p| p.qty * bar.c);
        if j == n - 1 && eng.pos.is_some() {
            eng.market_exit(bar, bar.c, ExitReason::End, false);
        }
        let e = eng.mark(bar.c);
        if let (Some(nt), true) = (held_notional, e > 0.0) {
            gross_sum += nt / e;
        }
        peak = peak.max(e);
        eq.t.push(bar.t);
        eq.equity.push(e);
        eq.drawdown_pct.push(((peak - e) / peak * 100.0).max(0.0));
    }
    let mut warnings = vec![];
    if settings.fees.maker_pct == 0.0
        && settings.fees.taker_pct == 0.0
        && settings.slippage_pct == 0.0
    {
        warnings.push(Warning::new(
            "zero_costs",
            "Fees and slippage are both zero: results are unrealistic",
        ));
    }
    if eng.skipped[0] > 0 {
        warnings.push(Warning::new(
            "entry_skipped",
            format!(
                "{} entries skipped: fixed_risk sizing needs a stop (signal stop or stop_loss_pct)",
                eng.skipped[0]
            ),
        ));
    }
    if eng.skipped[1] > 0 {
        warnings.push(Warning::new(
            "entry_skipped",
            format!(
                "{} entries skipped: the stop was on the wrong side of the entry price",
                eng.skipped[1]
            ),
        ));
    }
    if !data.gaps.is_empty() {
        let missing: u64 = data.gaps.iter().map(|g| g.missing_bars).sum();
        warnings.push(Warning::new(
            "gaps_in_data",
            format!(
                "{} gaps in the data ({missing} missing bars); gaps are never filled",
                data.gaps.len()
            ),
        ));
    }
    if data.zero_volume_bars > 0 {
        warnings.push(Warning::new(
            "zero_volume",
            format!("{} bars have zero volume", data.zero_volume_bars),
        ));
    }
    let final_equity = *eq.equity.last().unwrap_or(&settings.initial_capital);
    Ok(SimResult {
        trades: eng.trades,
        equity: eq,
        initial_capital: settings.initial_capital,
        final_equity,
        start_index: start,
        bars: n - start,
        first_time: bars[start].t,
        last_time: bars[n - 1].t,
        interval_ms: data.interval_ms,
        exposed_bars: exposed,
        gross_exposure_sum: gross_sum,
        buy_hold_return_pct: (bars[n - 1].c / bars[start].o - 1.0) * 100.0,
        warnings,
        data,
    })
}
