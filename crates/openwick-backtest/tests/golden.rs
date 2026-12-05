//! Golden tests: every expectation below was computed by hand (see the comments).
use openwick_backtest::metrics::{self, MetricsConfig, ProfitFactor};
use openwick_backtest::report::{build_report, result_hash, ManifestInput, ReportParts};
use openwick_backtest::robustness::*;
use openwick_backtest::sim::*;
use openwick_backtest::Side;

const H: i64 = 3_600_000;
const D: i64 = 86_400_000;

fn bar(i: i64, step: i64, o: f64, h: f64, l: f64, c: f64) -> Bar {
    Bar {
        t: i * step,
        o,
        h,
        l,
        c,
        v: 1.0,
    }
}
fn hb(i: i64, o: f64, h: f64, l: f64, c: f64) -> Bar {
    bar(i, H, o, h, l, c)
}
fn flat(i: i64, p: f64) -> Bar {
    hb(i, p, p, p, p)
}
fn sig(index: usize, side: Side) -> Signal {
    Signal {
        index,
        side,
        stop: None,
        target: None,
        note: String::new(),
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}
fn run(bars: &[Bar], sigs: &[Signal], s: &Settings) -> SimResult {
    simulate(bars, sigs, s, None).unwrap()
}

#[test]
fn long_round_trip_executes_at_next_open() {
    let bars = [
        hb(0, 100., 101., 99., 100.),
        hb(1, 100., 112., 99., 110.),
        hb(2, 110., 111., 109., 110.),
    ];
    // signal on bar 0 -> entry at open of bar 1 (100); close signal on bar 1 -> exit at open of bar 2 (110)
    let r = run(
        &bars,
        &[sig(0, Side::Buy), sig(1, Side::Close)],
        &Settings::default(),
    );
    assert_eq!(r.trades.len(), 1);
    let t = &r.trades[0];
    assert_eq!(
        (t.entry_price, t.exit_price, t.exit_reason),
        (100.0, 110.0, ExitReason::Signal)
    );
    near(t.size, 100.0); // all in: 10000 / 100
    near(t.pnl, 1000.0);
    near(t.pnl_pct, 10.0);
    near(t.mae_pct, 1.0); // low 99 on the entry bar
    near(t.mfe_pct, 12.0); // high 112 on bar 1; bar 2 is after the exit at its open
    assert_eq!(t.bars_held, 1);
    assert_eq!(t.r_multiple, None);
    assert_eq!(r.equity.equity, vec![10_000.0, 11_000.0, 11_000.0]);
    assert_eq!(r.equity.drawdown_pct, vec![0.0, 0.0, 0.0]);
    near(r.final_equity, 10_000.0 + t.pnl);
}

#[test]
fn signal_on_last_bar_never_executes() {
    let bars = [flat(0, 100.), flat(1, 100.)];
    let r = run(&bars, &[sig(1, Side::Buy)], &Settings::default());
    assert!(r.trades.is_empty());
}

#[test]
fn fee_math_taker_entry_exit() {
    // taker 0.1 %: N = 10000/1.001 = 9990.00999, qty = 99.9000999, entry fee 9.99001
    // gross = qty*(110-100) = 999.000999; exit fee = 0.001*qty*110 = 10.989011
    // pnl = 999.000999 - 9.990010 - 10.989011 = 978.021978
    let bars = [flat(0, 100.), flat(1, 100.), flat(2, 110.)];
    let s = Settings {
        fees: Fees {
            maker_pct: 0.0,
            taker_pct: 0.1,
        },
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy), sig(1, Side::Close)], &s);
    let t = &r.trades[0];
    near(t.size, 99.9000999000999);
    near(t.fees, 9.990009990009991 + 10.989010989010989);
    near(t.pnl, 978.021978021978);
    near(t.gross_pnl, 999.000999000999);
    near(r.final_equity, 10_978.021978021978);
}

#[test]
fn slippage_moves_fills_against_the_trader() {
    // slippage 1 %: long entry 101, exit 110*0.99 = 108.9; all-in qty = 10000/101
    let bars = [flat(0, 100.), flat(1, 100.), flat(2, 110.)];
    let s = Settings {
        slippage_pct: 1.0,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy), sig(1, Side::Close)], &s);
    let t = &r.trades[0];
    // flat bars: the fill is clamped into [low, high] = [100, 100] -> no slippage possible on a flat bar
    assert_eq!(t.entry_price, 100.0);
    // with room inside the bar the slippage applies
    let bars = [
        hb(0, 100., 100., 100., 100.),
        hb(1, 100., 103., 99., 100.),
        hb(2, 110., 112., 108., 110.),
    ];
    let r = run(&bars, &[sig(0, Side::Buy), sig(1, Side::Close)], &s);
    let t = &r.trades[0];
    near(t.entry_price, 101.0);
    near(t.exit_price, 108.9);
    near(t.size, 10_000.0 / 101.0);
    near(t.pnl, 10_000.0 / 101.0 * (108.9 - 101.0));
    near(t.slippage, 10_000.0 / 101.0 * 1.0 + 10_000.0 / 101.0 * 1.1);
}

#[test]
fn short_profits_when_price_falls() {
    let bars = [
        hb(0, 100., 100., 100., 100.),
        hb(1, 100., 104., 94., 95.),
        hb(2, 90., 91., 89., 90.),
    ];
    let s = Settings {
        allow_short: true,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Sell), sig(1, Side::Close)], &s);
    let t = &r.trades[0];
    assert_eq!(t.side, TradeSide::Short);
    near(t.size, 100.0);
    near(t.pnl, 1000.0); // 100 * (100 - 90)
    near(t.mae_pct, 4.0); // high 104 against a short at 100
    near(t.mfe_pct, 10.0); // lowest price while held: the exit at 90 (bar 2's range is after the exit at its open)
                           // bar 1 equity: 10000 + 100*(100-95) = 10500
    near(r.equity.equity[1], 10_500.0);
}

#[test]
fn shorts_disabled_ignores_sell_when_flat_and_sell_exits_long() {
    let bars = [flat(0, 100.), flat(1, 100.), flat(2, 100.), flat(3, 100.)];
    let r = run(&bars, &[sig(0, Side::Sell)], &Settings::default());
    assert!(r.trades.is_empty());
    let r = run(
        &bars,
        &[sig(0, Side::Buy), sig(1, Side::Sell)],
        &Settings::default(),
    );
    assert_eq!(r.trades.len(), 1);
    assert_eq!(r.trades[0].side, TradeSide::Long);
}

#[test]
fn flip_long_to_short_and_back() {
    let bars = [
        flat(0, 100.),
        flat(1, 100.),
        flat(2, 110.),
        flat(3, 100.),
        flat(4, 100.),
    ];
    let s = Settings {
        allow_short: true,
        ..Settings::default()
    };
    // buy@100 (bar1 open), sell at bar 2 open 110: close long (+10 %) and open short; buy at bar 3 open 100: close short
    let r = run(
        &bars,
        &[sig(0, Side::Buy), sig(1, Side::Sell), sig(2, Side::Buy)],
        &s,
    );
    assert_eq!(r.trades.len(), 3);
    near(r.trades[0].pnl, 1000.0);
    // short qty = 11000/110 = 100, covers at 100: +1000
    assert_eq!(r.trades[1].side, TradeSide::Short);
    near(r.trades[1].pnl, 1000.0);
    // the buy at bar 3 flips into a long that is closed at the end of data (flat price: 0 pnl)
    assert_eq!(
        (r.trades[2].side, r.trades[2].exit_reason),
        (TradeSide::Long, ExitReason::End)
    );
    near(r.trades[2].pnl, 0.0);
}

#[test]
fn stop_gap_fills_at_the_worse_of_stop_and_open() {
    // long 100 with stop 95; next bar opens at 90 (gap through the stop): fill at 90, not 95
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 90., 92., 88., 91.)];
    let s = Signal {
        stop: Some(95.0),
        ..sig(0, Side::Buy)
    };
    let r = run(&bars, &[s], &Settings::default());
    let t = &r.trades[0];
    assert_eq!((t.exit_price, t.exit_reason), (90.0, ExitReason::Stop));
    near(t.pnl, -1000.0); // 100 * (90 - 100)
    near(t.r_multiple.unwrap(), -2.0); // risk was 100 * 5 = 500
}

#[test]
fn stop_inside_bar_fills_at_stop() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 99., 99., 94., 96.)];
    let s = Signal {
        stop: Some(95.0),
        ..sig(0, Side::Buy)
    };
    let r = run(&bars, &[s], &Settings::default());
    assert_eq!(r.trades[0].exit_price, 95.0);
    near(r.trades[0].r_multiple.unwrap(), -1.0);
}

#[test]
fn stop_and_target_in_same_bar_stop_wins() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 100., 112., 94., 105.)];
    let s = Signal {
        stop: Some(95.0),
        target: Some(110.0),
        ..sig(0, Side::Buy)
    };
    let r = run(&bars, &[s], &Settings::default());
    let t = &r.trades[0];
    assert_eq!((t.exit_price, t.exit_reason), (95.0, ExitReason::Stop));
    near(t.pnl, -500.0);
}

#[test]
fn target_fills_at_target_with_maker_fee_and_gap_at_open() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 101., 112., 100., 105.)];
    let s = Settings {
        fees: Fees {
            maker_pct: 0.02,
            taker_pct: 0.0,
        },
        ..Settings::default()
    };
    let sg = Signal {
        target: Some(110.0),
        ..sig(0, Side::Buy)
    };
    let r = run(&bars, std::slice::from_ref(&sg), &s);
    let t = &r.trades[0];
    assert_eq!((t.exit_price, t.exit_reason), (110.0, ExitReason::Target));
    near(t.fees, 0.0002 * 100.0 * 110.0); // 2.2
    near(t.pnl, 1000.0 - 2.2);
    // gap above the target: the resting limit fills at the (better) open
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 115., 118., 114., 116.)];
    let r = run(&bars, &[sg], &Settings::default());
    assert_eq!(r.trades[0].exit_price, 115.0);
}

#[test]
fn short_stop_and_target_mirror() {
    let s = Settings {
        allow_short: true,
        ..Settings::default()
    };
    // short 100, stop 105, target 90; bar touches 106 -> stop at 105
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 100., 106., 99., 100.)];
    let sg = Signal {
        stop: Some(105.0),
        target: Some(90.0),
        ..sig(0, Side::Sell)
    };
    let r = run(&bars, std::slice::from_ref(&sg), &s);
    assert_eq!(
        (r.trades[0].exit_price, r.trades[0].exit_reason),
        (105.0, ExitReason::Stop)
    );
    near(r.trades[0].pnl, -500.0);
    // gap above the stop: fill at the open
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 108., 110., 107., 109.)];
    let r = run(&bars, std::slice::from_ref(&sg), &s);
    assert_eq!(r.trades[0].exit_price, 108.0);
    // target only
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 98., 99., 89., 92.)];
    let r = run(&bars, &[sg], &s);
    assert_eq!(
        (r.trades[0].exit_price, r.trades[0].exit_reason),
        (90.0, ExitReason::Target)
    );
}

#[test]
fn liquidation_isolated_10x() {
    // 10x long at 100: qty 1000, margin 10000, liq = 100*(1 - 0.1 + 0.005) = 90.5
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 99., 99., 85., 88.)];
    let s = Settings {
        leverage: 10.0,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy)], &s);
    let t = &r.trades[0];
    assert_eq!(
        (t.exit_price, t.exit_reason),
        (90.5, ExitReason::Liquidation)
    );
    near(t.size, 1000.0);
    // gross -9500, liquidation fee min(0.5 % * 1000 * 90.5 = 452.5, margin left 500) = 452.5
    near(t.fees, 452.5);
    near(t.pnl, -9952.5);
    near(r.final_equity, 47.5);
}

#[test]
fn liquidation_gap_cannot_make_equity_negative() {
    let bars = [
        flat(0, 100.),
        flat(1, 100.),
        hb(2, 80., 82., 79., 81.),
        flat(3, 81.),
    ];
    let s = Settings {
        leverage: 10.0,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy), sig(2, Side::Buy)], &s);
    let t = &r.trades[0];
    assert_eq!(
        (t.exit_price, t.exit_reason),
        (80.0, ExitReason::Liquidation)
    ); // gap: worse of liq and open
       // gross -20000 capped at the margin (-10000); no margin left for a fee
    near(t.pnl, -10_000.0);
    assert_eq!(r.final_equity, 0.0);
    assert!(r.equity.equity.iter().all(|e| *e >= 0.0));
    assert_eq!(r.trades.len(), 1); // ruined: no further entries
}

#[test]
fn liquidation_short() {
    // 5x short at 100: liq = 100*(1 + 0.2 - 0.005) = 119.5
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 110., 125., 109., 120.)];
    let s = Settings {
        leverage: 5.0,
        allow_short: true,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Sell)], &s);
    let t = &r.trades[0];
    assert_eq!(
        (t.exit_price, t.exit_reason),
        (119.5, ExitReason::Liquidation)
    );
    near(t.size, 500.0);
    near(t.pnl, -10_000.0); // margin 10000: loss 9750 + fee min(0.5 % * 500 * 119.5 = 298.75, 250) = 250
}

#[test]
fn stop_above_liquidation_price_wins() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 99., 99., 85., 88.)];
    let s = Settings {
        leverage: 10.0,
        ..Settings::default()
    };
    let sg = Signal {
        stop: Some(93.0),
        ..sig(0, Side::Buy)
    };
    let r = run(&bars, &[sg], &s);
    assert_eq!(
        (r.trades[0].exit_price, r.trades[0].exit_reason),
        (93.0, ExitReason::Stop)
    );
}

#[test]
fn funding_long_pays_short_receives() {
    // 0.01 %/8h on notional 10000: 1.0 per event. Entry at t=1h, exit at open of bar 17 (t=17h):
    // events at 8h and 16h are inside (1h, 17h] -> 2.0
    let bars: Vec<Bar> = (0..20).map(|i| flat(i, 100.)).collect();
    let s = Settings {
        funding_pct_per_8h: Some(0.01),
        allow_short: true,
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy), sig(16, Side::Close)], &s);
    near(r.trades[0].funding, 2.0);
    near(r.trades[0].pnl, -2.0);
    near(r.trades[0].gross_pnl, 0.0);
    let r = run(&bars, &[sig(0, Side::Sell), sig(16, Side::Close)], &s);
    near(r.trades[0].funding, -2.0);
    near(r.trades[0].pnl, 2.0);
    // entering exactly at a funding timestamp (bar 8, t = 8h) does not pay for it; exiting exactly at one does
    let r = run(&bars, &[sig(7, Side::Buy), sig(15, Side::Close)], &s);
    near(r.trades[0].funding, 1.0); // only 16h, which equals the exit time
                                    // mark price for the event is the open of the bar starting at the event
    let mut b2 = bars.clone();
    b2[16] = flat(16, 110.);
    let r = run(&b2, &[sig(7, Side::Buy), sig(15, Side::Close)], &s);
    near(r.trades[0].funding, 100.0 * 110.0 * 0.0001);
}

#[test]
fn funding_series_replaces_constant() {
    let bars: Vec<Bar> = (0..20).map(|i| flat(i, 100.)).collect();
    let s = Settings {
        funding_pct_per_8h: Some(5.0),
        ..Settings::default()
    };
    let series = [
        FundingPoint {
            t: 8 * H,
            rate_pct: 0.02,
        },
        FundingPoint {
            t: 16 * H,
            rate_pct: -0.01,
        },
    ];
    let r = simulate(
        &bars,
        &[sig(0, Side::Buy), sig(16, Side::Close)],
        &s,
        Some(&series),
    )
    .unwrap();
    near(r.trades[0].funding, 10_000.0 * 0.0002 - 10_000.0 * 0.0001); // 2 - 1
}

#[test]
fn time_stop_exits_after_n_bars() {
    let bars: Vec<Bar> = (0..8).map(|i| flat(i, 100. + i as f64)).collect();
    let s = Settings {
        time_stop_bars: Some(3),
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy)], &s);
    let t = &r.trades[0];
    // entry open of bar 1 (101); held bars 1,2,3; exit at open of bar 4 (104)
    assert_eq!(
        (t.entry_price, t.exit_price, t.exit_reason, t.bars_held),
        (101.0, 104.0, ExitReason::Time, 3)
    );
}

#[test]
fn trailing_stop_uses_previous_bars_peak() {
    let bars = [
        flat(0, 100.),
        hb(1, 100., 105., 100., 104.), // entry 100; peak after bar = 105 -> trail 99.75
        hb(2, 104., 108., 100., 107.), // low 100 > 99.75: no exit even though the bar's own high is 108
        hb(3, 105., 106., 101., 102.), // peak 108 -> level 102.6; low 101 -> exit at 102.6
    ];
    let s = Settings {
        trailing_stop_pct: Some(5.0),
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy)], &s);
    let t = &r.trades[0];
    assert_eq!(t.exit_reason, ExitReason::Trailing);
    near(t.exit_price, 102.6);
    near(t.pnl, 260.0);
    near(t.r_multiple.unwrap(), 260.0 / 500.0); // initial risk 100 * 5
}

#[test]
fn settings_stops_apply_when_signal_has_none() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 100., 100., 89., 90.)];
    let s = Settings {
        stop_loss_pct: Some(10.0),
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy)], &s);
    near(r.trades[0].exit_price, 90.0);
    near(r.trades[0].pnl, -1000.0);
    near(r.trades[0].r_multiple.unwrap(), -1.0);
}

#[test]
fn sizing_modes() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 100., 100., 94., 96.)];
    let sg = Signal {
        stop: Some(95.0),
        ..sig(0, Side::Buy)
    };
    let size_of = |mode, value, lev| {
        let s = Settings {
            sizing: Sizing { mode, value },
            leverage: lev,
            ..Settings::default()
        };
        run(&bars, std::slice::from_ref(&sg), &s).trades[0].clone()
    };
    near(size_of(SizingMode::FixedNotional, 5000.0, 1.0).size, 50.0);
    // percent_equity: 50 % of equity as margin x 2 leverage = 10000 notional
    near(size_of(SizingMode::PercentEquity, 50.0, 2.0).size, 100.0);
    // fixed_risk 1 % = 100 / stop distance 5 = 20 units; loses exactly 100 at the stop
    let t = size_of(SizingMode::FixedRisk, 1.0, 1.0);
    near(t.size, 20.0);
    near(t.pnl, -100.0);
    near(t.r_multiple.unwrap(), -1.0);
    // all-in with 3x leverage
    near(size_of(SizingMode::AllIn, 0.0, 3.0).size, 300.0);
    // requests above the available margin are clamped
    near(
        size_of(SizingMode::FixedNotional, 1_000_000.0, 1.0).size,
        100.0,
    );
}

#[test]
fn fixed_risk_without_stop_skips_with_warning() {
    let bars = [flat(0, 100.), flat(1, 100.), flat(2, 100.)];
    let s = Settings {
        sizing: Sizing {
            mode: SizingMode::FixedRisk,
            value: 1.0,
        },
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy)], &s);
    assert!(r.trades.is_empty());
    assert!(r.warnings.iter().any(|w| w.code == "entry_skipped"));
}

#[test]
fn compounding_off_sizes_from_initial_capital() {
    let bars = [
        flat(0, 100.),
        flat(1, 100.),
        flat(2, 200.),
        flat(3, 200.),
        flat(4, 200.),
    ];
    let sigs = [sig(0, Side::Buy), sig(1, Side::Close), sig(2, Side::Buy)];
    let s = Settings {
        compounding: false,
        ..Settings::default()
    };
    let r = run(&bars, &sigs, &s);
    // trade 1 makes +10000 (equity 20000); second trade would be 20000/200 = 100 units, but is sized on 10000 -> 50
    near(r.trades[0].size, 100.0);
    near(r.trades[1].size, 50.0);
}

#[test]
fn end_of_data_closes_open_position_at_the_close() {
    let bars = [flat(0, 100.), flat(1, 100.), hb(2, 100., 111., 99., 110.)];
    let r = run(&bars, &[sig(0, Side::Buy)], &Settings::default());
    let t = &r.trades[0];
    assert_eq!(
        (t.exit_price, t.exit_reason, t.exit_time),
        (110.0, ExitReason::End, 2 * H)
    );
    near(r.final_equity, 11_000.0);
}

#[test]
fn warmup_excludes_early_bars_and_signals() {
    let bars: Vec<Bar> = (0..6).map(|i| flat(i, 100.)).collect();
    let s = Settings {
        warmup_bars: 3,
        ..Settings::default()
    };
    let r = run(
        &bars,
        &[sig(0, Side::Buy), sig(2, Side::Buy), sig(3, Side::Buy)],
        &s,
    );
    assert_eq!(r.equity.t, vec![3 * H, 4 * H, 5 * H]);
    assert_eq!(r.trades.len(), 1);
    assert_eq!(r.trades[0].entry_time, 4 * H); // signal on bar 3 (first simulated) -> bar 4; earlier ones dropped
}

#[test]
fn bad_data_is_refused_not_repaired() {
    let dup = [flat(0, 100.), flat(0, 100.)];
    assert!(simulate(&dup, &[], &Settings::default(), None).is_err());
    let back = [flat(1, 100.), flat(0, 100.)];
    assert!(simulate(&back, &[], &Settings::default(), None).is_err());
    let nan = [flat(0, f64::NAN)];
    assert!(simulate(&nan, &[], &Settings::default(), None).is_err());
    let incons = [hb(0, 100., 99., 98., 99.)];
    assert!(simulate(&incons, &[], &Settings::default(), None).is_err());
    // gaps are reported, never filled
    let gap = [
        flat(0, 100.),
        flat(1, 100.),
        flat(2, 100.),
        flat(5, 100.),
        flat(6, 100.),
    ];
    let r = run(&gap, &[], &Settings::default());
    assert_eq!(
        r.data.gaps,
        vec![Gap {
            from: 2 * H,
            to: 5 * H,
            missing_bars: 2
        }]
    );
    assert!(r.warnings.iter().any(|w| w.code == "gaps_in_data"));
    assert_eq!(r.equity.t.len(), 5);
}

#[test]
fn invalid_settings_are_rejected() {
    let bad = [
        Settings {
            initial_capital: 0.0,
            ..Settings::default()
        },
        Settings {
            leverage: 0.5,
            ..Settings::default()
        },
        Settings {
            leverage: 500.0,
            ..Settings::default()
        },
        Settings {
            leverage: 125.0,
            maintenance_margin_pct: 1.0,
            ..Settings::default()
        },
        Settings {
            slippage_pct: -1.0,
            ..Settings::default()
        },
        Settings {
            time_stop_bars: Some(0),
            ..Settings::default()
        },
        Settings {
            sizing: Sizing {
                mode: SizingMode::FixedNotional,
                value: 0.0,
            },
            ..Settings::default()
        },
    ];
    for s in bad {
        assert!(s.validate().is_err(), "{s:?}");
    }
    assert!(Settings::default().validate().is_ok());
}

#[test]
fn zero_costs_produce_a_warning() {
    let r = run(&[flat(0, 1.), flat(1, 1.)], &[], &Settings::default());
    assert!(r.warnings.iter().any(|w| w.code == "zero_costs"));
}

// ---------------------------------------------------------------- no look-ahead / invariants

fn random_market(seed: u64, n: usize) -> (Vec<Bar>, Vec<Signal>) {
    let mut rng = Rng::new(seed);
    let mut p = 100.0;
    let mut bars = vec![];
    for i in 0..n {
        let o = p;
        let mv = |rng: &mut Rng| (rng.below(2001) as f64 - 1000.0) / 10_000.0; // +-10 %
        let c = (o * (1.0 + mv(&mut rng))).max(1.0);
        let h = o.max(c) * (1.0 + rng.below(500) as f64 / 10_000.0);
        let l = o.min(c) * (1.0 - rng.below(500) as f64 / 10_000.0);
        bars.push(Bar {
            t: i as i64 * H,
            o,
            h,
            l,
            c,
            v: 1.0,
        });
        p = c;
    }
    let mut sigs = vec![];
    for (i, b) in bars.iter().enumerate() {
        match rng.below(12) {
            0 => sigs.push(Signal {
                stop: Some(b.c * 0.97),
                target: Some(b.c * 1.05),
                ..sig(i, Side::Buy)
            }),
            1 => sigs.push(Signal {
                stop: Some(b.c * 1.03),
                target: Some(b.c * 0.95),
                ..sig(i, Side::Sell)
            }),
            2 => sigs.push(sig(i, Side::Close)),
            _ => {}
        }
    }
    (bars, sigs)
}

fn busy_settings() -> Settings {
    Settings {
        allow_short: true,
        leverage: 3.0,
        fees: Fees {
            maker_pct: 0.02,
            taker_pct: 0.05,
        },
        slippage_pct: 0.05,
        funding_pct_per_8h: Some(0.01),
        trailing_stop_pct: Some(4.0),
        time_stop_bars: Some(30),
        sizing: Sizing {
            mode: SizingMode::PercentEquity,
            value: 60.0,
        },
        ..Settings::default()
    }
}

#[test]
fn truncating_future_bars_never_changes_the_past() {
    // The simulation of bars[..m] (with the signals known up to bar m) must agree with the full run on every
    // equity point before the last bar of the truncated window and on every trade that closed before it.
    for seed in 1..6u64 {
        let (bars, sigs) = random_market(seed, 400);
        let s = busy_settings();
        let full = run(&bars, &sigs, &s);
        for m in [50usize, 123, 250, 399] {
            let cut_sigs: Vec<Signal> = sigs.iter().filter(|g| g.index < m).cloned().collect();
            let part = run(&bars[..m], &cut_sigs, &s);
            assert_eq!(
                part.equity.equity[..m - 1],
                full.equity.equity[..m - 1],
                "seed {seed} m {m}"
            );
            let limit = bars[m - 1].t;
            let a: Vec<&Trade> = part.trades.iter().filter(|t| t.exit_time < limit).collect();
            let b: Vec<&Trade> = full.trades.iter().filter(|t| t.exit_time < limit).collect();
            assert_eq!(a, b, "seed {seed} m {m}");
        }
    }
}

#[test]
fn invariants_hold_on_random_markets() {
    for seed in 10..30u64 {
        let (bars, sigs) = random_market(seed, 600);
        for lev in [1.0, 5.0, 20.0] {
            let s = Settings {
                leverage: lev,
                ..busy_settings()
            };
            let r = run(&bars, &sigs, &s);
            // reconcile to the cent
            let sum: f64 = r.trades.iter().map(|t| t.pnl).sum();
            assert!(
                (r.final_equity - (s.initial_capital + sum)).abs() < 1e-6,
                "seed {seed} lev {lev}"
            );
            assert!(r.equity.equity.iter().all(|e| *e >= 0.0 && e.is_finite()));
            let by_time = |t: i64| bars.iter().find(|b| b.t == t).unwrap();
            for t in &r.trades {
                let (e, x) = (by_time(t.entry_time), by_time(t.exit_time));
                assert!(t.entry_price >= e.l - 1e-9 && t.entry_price <= e.h + 1e-9);
                assert!(
                    t.exit_price >= x.l - 1e-9 && t.exit_price <= x.h + 1e-9,
                    "{t:?} {x:?}"
                );
                assert!(t.entry_time <= t.exit_time);
                assert!(t.mae_pct >= 0.0 && t.mfe_pct >= 0.0);
                assert!((t.gross_pnl - (t.pnl + t.fees + t.funding)).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn simulation_is_deterministic() {
    let (bars, sigs) = random_market(7, 500);
    let a = run(&bars, &sigs, &busy_settings());
    let b = run(&bars, &sigs, &busy_settings());
    assert_eq!(a, b);
}

// ---------------------------------------------------------------- metrics

#[test]
fn year_month_known_dates() {
    assert_eq!(metrics::year_month(0), (1970, 1));
    assert_eq!(metrics::year_month(1_709_164_800_000), (2024, 2)); // 2024-02-29
    assert_eq!(metrics::year_month(1_709_251_200_000), (2024, 3)); // 2024-03-01
    assert_eq!(metrics::year_month(1_709_251_199_999), (2024, 2));
    assert_eq!(metrics::year_month(-1), (1969, 12));
}

#[test]
fn metrics_hand_computed() {
    // daily bars, flat inside each bar; long from bar 1 open (100) to the end
    let px = [100., 100., 110., 99., 108.9];
    let bars: Vec<Bar> = px
        .iter()
        .enumerate()
        .map(|(i, p)| bar(i as i64, D, *p, *p, *p, *p))
        .collect();
    let r = run(&bars, &[sig(0, Side::Buy)], &Settings::default());
    assert_eq!(
        r.equity
            .equity
            .iter()
            .map(|e| (e * 1e6).round() / 1e6)
            .collect::<Vec<_>>(),
        vec![10_000., 10_000., 11_000., 9_900., 10_890.]
    );
    let m = metrics::compute(&r, &MetricsConfig::default());
    // daily returns: 0, 0, +10 %, -10 %, +10 %  -> mean 0.02, sd(ddof=1) = sqrt(0.007)
    assert_eq!(m.sample_days, 5);
    near(m.sharpe.unwrap(), 4.5669621);
    // downside deviation over ALL periods: sqrt(0.01 / 5)
    near(m.sortino.unwrap(), 8.5440037);
    near(m.net_return_pct, 8.9);
    near(m.max_drawdown_pct, 10.0);
    near(m.max_drawdown_abs, 1100.0);
    near(m.max_drawdown_days, 2.0); // peak on day 2, never recovered, last bar on day 4
    near(m.time_in_drawdown_pct, 40.0);
    near(m.exposure_pct, 80.0);
    near(m.days, 5.0);
    near(m.cagr_pct.unwrap(), 50_585.836248); // 1.089^(365.25/5) - 1
    near(m.calmar.unwrap(), 5_058.583625);
    assert_eq!(m.trades, 1);
    assert!(m.low_sample);
    assert_eq!(m.profit_factor, Some(ProfitFactor::Inf));
    assert_eq!(serde_json::to_value(&m).unwrap()["profit_factor"], "inf");
    near(m.win_rate_pct.unwrap(), 100.0);
    near(m.buy_hold_return_pct, 8.9);
    let mo = metrics::monthly_returns(&r);
    assert_eq!((mo.len(), mo[0].month.as_str()), (1, "1970-01"));
    near(mo[0].return_pct, 8.9);
}

#[test]
fn profit_factor_expectancy_and_trade_stats() {
    // two trades: +10 % then -5 %, entry 100 stop 95 (risk 5 %) each time, all-in compounding, no costs
    let bars = [
        flat(0, 100.),
        flat(1, 100.),
        flat(2, 110.),
        flat(3, 110.),
        flat(4, 104.5),
    ];
    let sigs = [
        Signal {
            stop: Some(90.0),
            ..sig(0, Side::Buy)
        },
        sig(1, Side::Close),
        Signal {
            stop: Some(100.0),
            ..sig(2, Side::Buy)
        },
    ];
    let r = run(&bars, &sigs, &Settings::default());
    // trade 1: entry 100 exit 110 (+1000); trade 2: entry 110 (bar 3 open) ... ends at 104.5 close: -5 %
    assert_eq!(r.trades.len(), 2);
    near(r.trades[0].r_multiple.unwrap(), 1.0); // pnl 1000 / risk 100*10
    let m = metrics::compute(&r, &MetricsConfig::default());
    // trade 2: qty = 11000/110 = 100, exit 104.5 -> -550
    near(r.trades[1].pnl, -550.0);
    assert_eq!(m.profit_factor, Some(ProfitFactor::Finite(1.818182))); // 1000 / 550
    near(m.win_rate_pct.unwrap(), 50.0);
    near(m.expectancy.unwrap(), 225.0);
    near(m.payoff_ratio.unwrap(), 1000.0 / 550.0);
    near(m.largest_win, 1000.0);
    near(m.largest_loss, -550.0);
    assert_eq!((m.max_consecutive_wins, m.max_consecutive_losses), (1, 1));
    assert_eq!((m.long_trades, m.short_trades), (2, 0));
}

#[test]
fn cost_breakdown_sums_trades() {
    let bars: Vec<Bar> = (0..20).map(|i| hb(i, 100., 101., 99., 100.)).collect();
    let s = Settings {
        fees: Fees {
            maker_pct: 0.0,
            taker_pct: 0.1,
        },
        slippage_pct: 0.1,
        funding_pct_per_8h: Some(0.01),
        ..Settings::default()
    };
    let r = run(&bars, &[sig(0, Side::Buy), sig(16, Side::Close)], &s);
    let m = metrics::compute(&r, &MetricsConfig::default());
    near(m.fees_paid, r.trades[0].fees);
    near(m.slippage_paid, r.trades[0].slippage);
    near(m.funding_paid, r.trades[0].funding);
    assert!(m.funding_paid > 0.0 && m.slippage_paid > 0.0 && m.fees_paid > 0.0);
    // gross return is before fees and funding
    near(
        m.gross_return_pct,
        (r.trades[0].pnl + m.fees_paid + m.funding_paid) / 100.0,
    );
}

// ---------------------------------------------------------------- robustness

#[test]
fn rng_reference_vectors() {
    assert_eq!(SplitMix64(0).next_u64(), 0xE220_A839_7B1D_CDAF);
    // xoshiro256++ from state [1,2,3,4]: rotl(1 + 4, 23) + 1
    assert_eq!(Rng::from_state([1, 2, 3, 4]).next_u64(), 41_943_041);
    let mut a = Rng::new(42);
    let mut b = Rng::new(42);
    assert!((0..100).all(|_| a.next_u64() == b.next_u64()));
    let mut v: Vec<u32> = (0..50).collect();
    Rng::new(1).shuffle(&mut v);
    let mut sorted = v.clone();
    sorted.sort();
    assert_eq!(sorted, (0..50).collect::<Vec<_>>());
    assert_ne!(v, sorted);
    let mut r = Rng::new(3);
    assert!((0..1000).all(|_| r.below(7) < 7));
}

fn fake_trade(id: u32, pnl: f64) -> Trade {
    Trade {
        id,
        side: TradeSide::Long,
        entry_time: 0,
        entry_price: 1.0,
        exit_time: 0,
        exit_price: 1.0,
        exit_reason: ExitReason::Signal,
        size: 1.0,
        pnl,
        pnl_pct: 0.0,
        r_multiple: None,
        mae_pct: 0.0,
        mfe_pct: 0.0,
        fees: 0.0,
        bars_held: 1,
        note: None,
        gross_pnl: pnl,
        funding: 0.0,
        slippage: 0.0,
    }
}

#[test]
fn monte_carlo_shuffle_hand_computed() {
    // trade 1: +1000 on 10000 (+10 %); trade 2: -550 on 11000 (-5 %). Any order compounds to
    // 10000 * 1.1 * 0.95 = 10450 (+4.5 %); max drawdown is 5 % in both orders.
    let trades = [fake_trade(1, 1000.0), fake_trade(2, -550.0)];
    let spec = McSpec {
        runs: 200,
        seed: 9,
        method: McMethod::Shuffle,
    };
    let mc = monte_carlo(&trades, 10_000.0, &spec, false).unwrap();
    near(mc.p5_return_pct, 4.5);
    near(mc.p50_return_pct, 4.5);
    near(mc.p95_return_pct, 4.5);
    near(mc.p95_max_drawdown_pct, 5.0);
    near(mc.prob_loss_pct, 0.0);
    assert_eq!(mc.fan.t, vec![0.0, 1.0, 2.0]);
    assert_eq!(mc.fan.p50[0], 10_000.0);
    near(mc.fan.p50[2], 10_450.0);
    // after one trade the equity is 11000 (+10 %) or 9500 (-5 %), about half each
    assert!(mc.fan.p5[1] == 9_500.0 && mc.fan.p95[1] == 11_000.0);
}

#[test]
fn monte_carlo_is_seeded_and_deterministic() {
    let trades: Vec<Trade> = (0..40)
        .map(|i| fake_trade(i, if i % 3 == 0 { -120.0 } else { 100.0 }))
        .collect();
    let spec = McSpec {
        runs: 500,
        seed: 1234,
        method: McMethod::Bootstrap,
    };
    let a = monte_carlo(&trades, 10_000.0, &spec, false).unwrap();
    let b = monte_carlo(&trades, 10_000.0, &spec, false).unwrap();
    assert_eq!(a, b);
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
    let c = monte_carlo(&trades, 10_000.0, &McSpec { seed: 1235, ..spec }, false).unwrap();
    assert_ne!(a.fan.p50, c.fan.p50);
    // bootstrap spreads the final return; percentiles are ordered
    assert!(a.p5_return_pct < a.p50_return_pct && a.p50_return_pct < a.p95_return_pct);
    let sh = monte_carlo(
        &trades,
        10_000.0,
        &McSpec {
            method: McMethod::Shuffle,
            ..spec
        },
        true,
    )
    .unwrap();
    near(sh.p5_return_pct, sh.p95_return_pct); // additive shuffle: same sum every run
    assert!(monte_carlo(&[], 1.0, &spec, false).is_err());
    assert!(monte_carlo(&trades, 1.0, &McSpec { runs: 0, ..spec }, false).is_err());
}

#[test]
fn monte_carlo_fan_is_downsampled_for_many_trades() {
    let trades: Vec<Trade> = (0..2000)
        .map(|i| fake_trade(i, if i % 2 == 0 { 10.0 } else { -9.0 }))
        .collect();
    let spec = McSpec {
        runs: 20,
        seed: 1,
        method: McMethod::Shuffle,
    };
    let mc = monte_carlo(&trades, 10_000.0, &spec, true).unwrap();
    assert_eq!(mc.fan.t.len(), 500);
    assert_eq!((mc.fan.t[0], *mc.fan.t.last().unwrap()), (0.0, 2000.0));
}

fn metrics_with_return(net: f64) -> metrics::Metrics {
    let r = run(&[flat(0, 1.), flat(1, 1.)], &[], &Settings::default());
    let mut m = metrics::compute(&r, &MetricsConfig::default());
    m.net_return_pct = net;
    m
}

#[test]
fn grid_sweep_order_best_and_plateau() {
    let ranges = vec![
        ParamRange {
            name: "a".into(),
            from: 1.0,
            to: 3.0,
            step: 1.0,
        },
        ParamRange {
            name: "b".into(),
            from: 10.0,
            to: 20.0,
            step: 5.0,
        },
    ];
    assert_eq!(grid_size(&ranges).unwrap(), 9);
    let mut seen = vec![];
    let sweep = grid_sweep::<()>(&ranges, Objective::NetReturn, 100, |v| {
        seen.push(v.to_vec());
        // peak at (2, 15)
        Ok(metrics_with_return(
            10.0 - (v[0] - 2.0).abs() - (v[1] - 15.0).abs() / 5.0,
        ))
    })
    .unwrap();
    assert_eq!(seen[0], vec![1.0, 10.0]);
    assert_eq!(seen[1], vec![1.0, 15.0]); // last parameter fastest
    assert_eq!(seen[3], vec![2.0, 10.0]);
    assert_eq!(sweep.best, vec![2.0, 15.0]);
    assert_eq!(sweep.params, vec!["a", "b"]);
    assert_eq!(sweep.cells.len(), 9);
    assert_eq!(sweep.cells[4].objective, Some(10.0));
    // plateau of the centre: itself (10) and its 4 neighbours (9 each)
    near(sweep.plateau[4].unwrap(), (10.0 + 9.0 * 4.0) / 5.0);
    // corner (1,10) = 10-1-1 = 8; neighbours (1,15)=9 and (2,10)=9 -> (8+9+9)/3
    near(sweep.plateau[0].unwrap(), 26.0 / 3.0);
    assert!(matches!(
        grid_sweep::<()>(&ranges, Objective::NetReturn, 5, |_| Ok(
            metrics_with_return(0.0)
        )),
        Err(SweepError::Invalid(_))
    ));
}

#[test]
fn param_range_values_have_no_float_drift() {
    let r = ParamRange {
        name: "x".into(),
        from: 0.1,
        to: 0.5,
        step: 0.1,
    };
    assert_eq!(r.values().unwrap(), vec![0.1, 0.2, 0.3, 0.4, 0.5]);
    assert!(ParamRange {
        name: "x".into(),
        from: 1.0,
        to: 0.0,
        step: 1.0
    }
    .values()
    .is_err());
    assert!(ParamRange {
        name: "x".into(),
        from: 0.0,
        to: 1.0,
        step: 0.0
    }
    .values()
    .is_err());
}

#[test]
fn oos_split_separates_windows() {
    let (bars, sigs) = random_market(3, 300);
    let s = busy_settings();
    let o = oos_split(
        &bars,
        &sigs,
        &s,
        None,
        &OosSpec { split_pct: 30.0 },
        &MetricsConfig::default(),
        Objective::NetReturn,
    )
    .unwrap();
    assert_eq!(o.summary.split_index, 210);
    assert_eq!(o.is.bars, 210);
    assert_eq!(o.oos.bars, 90);
    assert_eq!(o.summary.split_time, bars[210].t);
    assert!(o.is.trades.iter().all(|t| t.exit_time < bars[210].t));
    assert!(o.oos.trades.iter().all(|t| t.entry_time >= bars[210].t));
    assert!(
        split_index(10, 0.0).is_err()
            && split_index(10, 100.0).is_err()
            && split_index(1, 50.0).is_err()
    );
}

// ---------------------------------------------------------------- report

#[test]
fn report_shape_and_hash() {
    let (bars, sigs) = random_market(5, 300);
    let s = busy_settings();
    let sim = run(&bars, &sigs, &s);
    let cfg = MetricsConfig::default();
    let mk = || {
        build_report(ReportParts {
            manifest: ManifestInput {
                script_hash: "sh".into(),
                dataset_hash: "dh".into(),
                dataset_declared_source: "user csv".into(),
                engine_build: "test".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
            },
            settings: &s,
            metrics_cfg: &cfg,
            sim: &sim,
            oos: None,
            sweep: None,
            monte_carlo: monte_carlo(
                &sim.trades,
                s.initial_capital,
                &McSpec {
                    runs: 50,
                    seed: 5,
                    method: McMethod::Shuffle,
                },
                false,
            )
            .ok(),
            extra_warnings: vec![],
        })
    };
    let (a, b) = (mk(), mk());
    assert_eq!(a, b);
    assert_eq!(
        a.manifest.result_hash,
        result_hash(&a.metrics, &a.trades, &a.equity)
    );
    assert_eq!(a.manifest.result_hash.len(), 64);
    assert_eq!(a.manifest.verified_scope, "computation");
    assert_eq!(a.manifest.seed, Some(5));
    assert_eq!(a.manifest.trials, 1);
    let v = serde_json::to_value(&a).unwrap();
    for k in [
        "manifest",
        "metrics",
        "equity",
        "monthly_returns",
        "trades",
        "warnings",
        "monte_carlo",
    ] {
        assert!(v.get(k).is_some(), "{k}");
    }
    assert!(v.get("sweep").is_none() && v.get("oos_metrics").is_none());
    assert_eq!(v["equity"]["t"].as_array().unwrap().len(), 300);
    // round trip
    let back: openwick_backtest::report::Report = serde_json::from_value(v).unwrap();
    assert_eq!(back, a);
    // a changed trade changes the hash
    let mut t2 = a.trades.clone();
    t2[0].pnl += 1.0;
    assert_ne!(
        result_hash(&a.metrics, &t2, &a.equity),
        a.manifest.result_hash
    );
    assert!(a.warnings.iter().any(|w| w.code == "low_sample") == (a.metrics.trades < 30));
}

#[test]
fn settings_parse_from_contract_json() {
    let j = r#"{"initial_capital":10000,"sizing":{"mode":"fixed_risk","value":1},"allow_short":true,"leverage":2,
      "fees":{"maker_pct":0.02,"taker_pct":0.05},"slippage_pct":0.02,"funding_pct_per_8h":0.01,
      "execution":"next_open","intrabar":"pessimistic","stop_loss_pct":2,"take_profit_pct":4,"trailing_stop_pct":3,"time_stop_bars":10}"#;
    let s: Settings = serde_json::from_str(j).unwrap();
    assert_eq!(s.sizing.mode, SizingMode::FixedRisk);
    assert_eq!(s.maintenance_margin_pct, 0.5);
    assert!(s.compounding);
    s.validate().unwrap();
    let minimal = r#"{"initial_capital":1,"sizing":{"mode":"all_in"},"allow_short":false,"leverage":1,"fees":{"maker_pct":0,"taker_pct":0},"slippage_pct":0}"#;
    assert!(serde_json::from_str::<Settings>(minimal).is_ok());
}
