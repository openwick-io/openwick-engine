//! Equity curve and statistics for Openwick strategies.
//!
//! The model is deliberately simple and deterministic: **long/flat**, full position, trades filled at the signal
//! price. `Buy` opens a long when flat; `Sell` or `Close` exits when long; everything else is ignored. An open
//! position is marked to market at each bar's close (counted in returns and drawdown, not in `trades`).
//!
//! [`Config`] already carries the knobs future versions will use (fees, slippage); the default configuration
//! reproduces the original zero-cost model exactly, and `fee_pct` / `slippage_pct` are honoured today.
use serde::{Deserialize, Serialize};

pub mod hash;
pub mod metrics;
pub mod report;
pub mod robustness;
pub mod sim;

/// Direction of a strategy signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Buy,
    Sell,
    Close,
}

impl Side {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "buy" => Some(Side::Buy),
            "sell" => Some(Side::Sell),
            "close" => Some(Side::Close),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Side::Buy => "buy",
            Side::Sell => "sell",
            Side::Close => "close",
        }
    }
}

/// A signal as the backtester sees it: bar index, side and fill price.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fill {
    pub index: usize,
    pub side: Side,
    pub price: f64,
}

/// Cost model. All values are percentages (`0.1` = 0.1 %). Defaults are zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Config {
    /// Fee charged on each fill (entry and exit).
    pub fee_pct: f64,
    /// Adverse price slippage on each fill (entry pays more, exit receives less).
    pub slippage_pct: f64,
}

/// Summary statistics (`RunResult.stats`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub trades: u32,
    pub win_rate: Option<f64>,
    pub net_return_pct: f64,
    pub max_drawdown_pct: f64,
}

struct Sim<'a> {
    cfg: &'a Config,
    equity: f64,
    entry: Option<f64>,
    trades: u32,
    wins: u32,
}

impl<'a> Sim<'a> {
    fn new(cfg: &'a Config) -> Self {
        Self {
            cfg,
            equity: 1.0,
            entry: None,
            trades: 0,
            wins: 0,
        }
    }

    fn fill(&mut self, f: &Fill) {
        if !(f.price.is_finite() && f.price > 0.0) {
            return;
        }
        let slip = self.cfg.slippage_pct / 100.0;
        let fee = 1.0 - self.cfg.fee_pct / 100.0;
        match (f.side, self.entry) {
            (Side::Buy, None) => {
                self.entry = Some(f.price * (1.0 + slip));
                self.equity *= fee;
            }
            (Side::Sell | Side::Close, Some(e)) => {
                let r = f.price * (1.0 - slip) / e;
                self.equity *= r * fee;
                self.trades += 1;
                if r * fee * fee > 1.0 {
                    self.wins += 1;
                }
                self.entry = None;
            }
            _ => {}
        }
    }

    fn mark(&self, close: f64) -> f64 {
        match self.entry {
            Some(e) if close.is_finite() => self.equity * close / e,
            _ => self.equity,
        }
    }
}

fn sorted(fills: &[Fill]) -> Vec<Fill> {
    let mut v = fills.to_vec();
    v.sort_by_key(|s| s.index); // stable: same-bar signals keep emission order
    v
}

/// Marked-to-market equity per bar (starts at 1.0).
pub fn equity_curve(close: &[f64], fills: &[Fill], cfg: &Config) -> Vec<f64> {
    let sigs = sorted(fills);
    let mut sim = Sim::new(cfg);
    let mut k = 0;
    let mut out = Vec::with_capacity(close.len());
    for (i, &c) in close.iter().enumerate() {
        while k < sigs.len() && sigs[k].index == i {
            sim.fill(&sigs[k]);
            k += 1;
        }
        out.push(sim.mark(c));
    }
    out
}

/// Long/flat backtest over a window; see the module docs.
pub fn backtest(close: &[f64], fills: &[Fill], cfg: &Config) -> Stats {
    let sigs = sorted(fills);
    let mut sim = Sim::new(cfg);
    let (mut peak, mut max_dd, mut mark) = (1.0_f64, 0.0_f64, 1.0_f64);
    let mut k = 0;
    for (i, &c) in close.iter().enumerate() {
        while k < sigs.len() && sigs[k].index == i {
            sim.fill(&sigs[k]);
            k += 1;
        }
        mark = sim.mark(c);
        peak = peak.max(mark);
        if peak > 0.0 {
            max_dd = max_dd.max((peak - mark) / peak);
        }
    }
    let round2 = |x: f64| (x * 100.0).round() / 100.0;
    Stats {
        trades: sim.trades,
        win_rate: (sim.trades > 0).then(|| round2(sim.wins as f64 / sim.trades as f64 * 100.0)),
        net_return_pct: round2((mark - 1.0) * 100.0),
        max_drawdown_pct: round2(max_dd * 100.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sig(index: usize, side: Side, price: f64) -> Fill {
        Fill { index, side, price }
    }
    const Z: Config = Config {
        fee_pct: 0.0,
        slippage_pct: 0.0,
    };

    #[test]
    fn round_trips() {
        let close = [100., 110., 99., 90., 120., 130.];
        // trade 1: buy 100 -> sell 110 (+10%); trade 2: buy 99 -> close 90 (-9.09%); then buy 120, open at 130.
        let s = vec![
            sig(0, Side::Buy, 100.),
            sig(1, Side::Sell, 110.),
            sig(2, Side::Buy, 99.),
            sig(3, Side::Close, 90.),
            sig(4, Side::Buy, 120.),
            sig(4, Side::Buy, 120.), // ignored: already long
        ];
        let st = backtest(&close, &s, &Z);
        assert_eq!(st.trades, 2);
        assert_eq!(st.win_rate, Some(50.0));
        // 1.1 * 90/99 * 130/120 = 1.0833...
        assert_eq!(st.net_return_pct, 8.33);
        // peak 1.1 at bar 1; trough 1.1*90/99 = 1.0 at bar 3 -> 9.09%
        assert_eq!(st.max_drawdown_pct, 9.09);
    }

    #[test]
    fn no_trades() {
        let st = backtest(&[1., 2.], &[sig(1, Side::Sell, 2.)], &Z);
        assert_eq!(st.trades, 0);
        assert_eq!(st.win_rate, None);
        assert_eq!(st.net_return_pct, 0.0);
        assert_eq!(st.max_drawdown_pct, 0.0);
    }

    #[test]
    fn equity_curve_tracks_position() {
        let close = [10.0, 11.0, 12.0, 6.0];
        let sigs = [sig(0, Side::Buy, 10.0), sig(2, Side::Sell, 12.0)];
        let e = equity_curve(&close, &sigs, &Z);
        assert_eq!(e.len(), 4);
        assert!((e[1] - 1.1).abs() < 1e-9);
        assert!((e[2] - 1.2).abs() < 1e-9);
        assert!((e[3] - 1.2).abs() < 1e-9); // flat after the exit
    }

    #[test]
    fn fees_and_slippage_reduce_returns() {
        let close = [100., 110.];
        let s = [sig(0, Side::Buy, 100.), sig(1, Side::Sell, 110.)];
        let free = backtest(&close, &s, &Z);
        let costly = backtest(
            &close,
            &s,
            &Config {
                fee_pct: 0.1,
                slippage_pct: 0.1,
            },
        );
        assert!(costly.net_return_pct < free.net_return_pct);
        assert_eq!(free.net_return_pct, 10.0);
    }

    #[test]
    fn invalid_prices_are_ignored() {
        let s = [sig(0, Side::Buy, f64::NAN), sig(0, Side::Buy, -1.0)];
        assert_eq!(backtest(&[1.0], &s, &Z).net_return_pct, 0.0);
    }
}
