//! Deterministic synthetic market data for tests, docs and demos. No randomness, no clock: the same `n` always
//! gives the same bars.
use crate::Bar;

/// 1-hour bars starting at 2024-01-01T00:00:00Z: a trending sum of sines with a volume spike every 17th bar.
/// Moves are large enough for the example strategies to trade.
pub fn synthetic_bars(n: usize) -> Vec<Bar> {
    const START_MS: i64 = 1_704_067_200_000;
    const HOUR_MS: i64 = 3_600_000;
    let close: Vec<f64> = (0..n)
        .map(|i| {
            let x = i as f64;
            100.0 + 12.0 * (x / 25.0).sin() + 4.0 * (x / 6.0).sin() + 0.03 * x
        })
        .collect();
    (0..n)
        .map(|i| {
            let o = if i == 0 { close[0] } else { close[i - 1] };
            let c = close[i];
            Bar {
                t: START_MS + i as i64 * HOUR_MS,
                o,
                h: o.max(c) + 0.2,
                l: o.min(c) - 0.2,
                c,
                v: 1000.0
                    + 800.0 * ((i as f64) / 7.0).sin().powi(2)
                    + if i % 17 == 0 { 3000.0 } else { 0.0 },
            }
        })
        .collect()
}
