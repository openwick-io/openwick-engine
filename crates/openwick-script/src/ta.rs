//! Native technical-analysis helpers behind the script built-ins. Pure functions over `&[f64]`, O(n) each (so a
//! single built-in call can never run for long), NaN for warm-up bars. Conventions follow TradingView:
//! EMA/RMA are seeded with the SMA of their first `len` valid values, RSI uses Wilder smoothing, stdev is the
//! population standard deviation, ATR = RMA(TR) with TR[0] = high - low.
use std::collections::VecDeque;

const NAN: f64 = f64::NAN;

/// Simple moving average. NaN while the window is incomplete or contains NaN.
pub fn sma(src: &[f64], len: usize) -> Vec<f64> {
    let mut out = vec![NAN; src.len()];
    if len == 0 {
        return out;
    }
    let mut sum = 0.0;
    let mut nans = 0usize;
    for i in 0..src.len() {
        let x = src[i];
        if x.is_nan() {
            nans += 1;
        } else {
            sum += x;
        }
        if i >= len {
            let y = src[i - len];
            if y.is_nan() {
                nans -= 1;
            } else {
                sum -= y;
            }
        }
        if i + 1 >= len && nans == 0 {
            out[i] = sum / len as f64;
        }
    }
    out
}

/// Exponential smoothing with factor `alpha`, seeded with the SMA of the first `len` valid values. NaN inputs
/// produce NaN outputs and leave the state untouched.
fn smoothed(src: &[f64], len: usize, alpha: f64) -> Vec<f64> {
    let mut out = vec![NAN; src.len()];
    if len == 0 {
        return out;
    }
    let mut seed_sum = 0.0;
    let mut seen = 0usize;
    let mut prev: Option<f64> = None;
    for (i, &x) in src.iter().enumerate() {
        if x.is_nan() {
            continue;
        }
        match prev {
            Some(p) => {
                let v = alpha * x + (1.0 - alpha) * p;
                prev = Some(v);
                out[i] = v;
            }
            None => {
                seed_sum += x;
                seen += 1;
                if seen == len {
                    let v = seed_sum / len as f64;
                    prev = Some(v);
                    out[i] = v;
                }
            }
        }
    }
    out
}

pub fn ema(src: &[f64], len: usize) -> Vec<f64> {
    smoothed(src, len, 2.0 / (len as f64 + 1.0))
}

/// Wilder's moving average (alpha = 1/len).
pub fn rma(src: &[f64], len: usize) -> Vec<f64> {
    smoothed(src, len, 1.0 / len.max(1) as f64)
}

/// Linearly weighted moving average (newest weight = len).
pub fn wma(src: &[f64], len: usize) -> Vec<f64> {
    let n = src.len();
    let mut out = vec![NAN; n];
    if len == 0 {
        return out;
    }
    let denom = (len * (len + 1)) as f64 / 2.0;
    let mut last_nan: Option<usize> = None;
    let mut sum = 0.0; // plain sum of the window
    let mut wsum = 0.0; // weighted sum
    for i in 0..n {
        let x = src[i];
        if x.is_nan() {
            last_nan = Some(i);
            sum = 0.0;
            wsum = 0.0;
            continue;
        }
        let start = last_nan.map_or(0, |k| k + 1);
        let count = i - start; // values already in the window before adding x
        if count < len {
            wsum += (count + 1) as f64 * x;
            sum += x;
        } else {
            // slide: every weight drops by one, the oldest value leaves, x enters with weight len
            wsum = wsum - sum + len as f64 * x;
            sum = sum - src[i - len] + x;
        }
        if count + 1 >= len {
            out[i] = wsum / denom;
        }
    }
    out
}

/// Population standard deviation over `len` values.
pub fn stdev(src: &[f64], len: usize) -> Vec<f64> {
    let n = src.len();
    let mut out = vec![NAN; n];
    if len == 0 {
        return out;
    }
    // Shift by a reference value to keep the sum-of-squares numerically stable for prices.
    let reference = src.iter().copied().find(|x| !x.is_nan()).unwrap_or(0.0);
    let (mut s, mut s2) = (0.0, 0.0);
    let mut nans = 0usize;
    for i in 0..n {
        let x = src[i];
        if x.is_nan() {
            nans += 1;
        } else {
            let d = x - reference;
            s += d;
            s2 += d * d;
        }
        if i >= len {
            let y = src[i - len];
            if y.is_nan() {
                nans -= 1;
            } else {
                let d = y - reference;
                s -= d;
                s2 -= d * d;
            }
        }
        if i + 1 >= len && nans == 0 {
            let m = s / len as f64;
            out[i] = (s2 / len as f64 - m * m).max(0.0).sqrt();
        }
    }
    out
}

fn extreme(src: &[f64], len: usize, better: impl Fn(f64, f64) -> bool) -> Vec<f64> {
    let n = src.len();
    let mut out = vec![NAN; n];
    if len == 0 {
        return out;
    }
    let mut dq: VecDeque<usize> = VecDeque::new();
    let mut last_nan: Option<usize> = None;
    for i in 0..n {
        let x = src[i];
        if x.is_nan() {
            last_nan = Some(i);
            dq.clear();
            continue;
        }
        while dq.back().is_some_and(|&j| !better(src[j], x)) {
            dq.pop_back();
        }
        dq.push_back(i);
        while dq.front().is_some_and(|&j| j + len <= i) {
            dq.pop_front();
        }
        let window_ok = i + 1 >= len && last_nan.is_none_or(|k| k + len <= i);
        if window_ok {
            out[i] = src[dq[0]];
        }
    }
    out
}

/// Highest value of the last `len` bars (including the current one).
pub fn highest(src: &[f64], len: usize) -> Vec<f64> {
    extreme(src, len, |a, b| a > b)
}

/// Lowest value of the last `len` bars (including the current one).
pub fn lowest(src: &[f64], len: usize) -> Vec<f64> {
    extreme(src, len, |a, b| a < b)
}

/// `src[i] - src[i - len]`.
pub fn change(src: &[f64], len: usize) -> Vec<f64> {
    (0..src.len())
        .map(|i| if i >= len { src[i] - src[i - len] } else { NAN })
        .collect()
}

/// Rate of change in percent: `100 * (src[i] - src[i-len]) / src[i-len]`.
pub fn roc(src: &[f64], len: usize) -> Vec<f64> {
    (0..src.len())
        .map(|i| {
            if i >= len && src[i - len] != 0.0 {
                100.0 * (src[i] - src[i - len]) / src[i - len]
            } else {
                NAN
            }
        })
        .collect()
}

/// Relative strength index with Wilder smoothing. First value at index `len`.
pub fn rsi(src: &[f64], len: usize) -> Vec<f64> {
    let n = src.len();
    let mut gains = vec![NAN; n];
    let mut losses = vec![NAN; n];
    for i in 1..n {
        let d = src[i] - src[i - 1];
        if !d.is_nan() {
            gains[i] = d.max(0.0);
            losses[i] = (-d).max(0.0);
        }
    }
    let up = rma(&gains, len);
    let down = rma(&losses, len);
    up.iter()
        .zip(&down)
        .map(|(&u, &d)| {
            if u.is_nan() || d.is_nan() {
                NAN
            } else if d == 0.0 {
                100.0
            } else if u == 0.0 {
                0.0
            } else {
                100.0 - 100.0 / (1.0 + u / d)
            }
        })
        .collect()
}

/// True range; the first bar uses `high - low`.
pub fn tr(high: &[f64], low: &[f64], close: &[f64]) -> Vec<f64> {
    (0..close.len())
        .map(|i| {
            let hl = high[i] - low[i];
            if i == 0 {
                hl
            } else {
                let pc = close[i - 1];
                hl.max((high[i] - pc).abs()).max((low[i] - pc).abs())
            }
        })
        .collect()
}

pub fn atr(high: &[f64], low: &[f64], close: &[f64], len: usize) -> Vec<f64> {
    rma(&tr(high, low, close), len)
}

pub struct Macd {
    pub macd: Vec<f64>,
    pub signal: Vec<f64>,
    pub hist: Vec<f64>,
}

pub fn macd(src: &[f64], fast: usize, slow: usize, signal: usize) -> Macd {
    let f = ema(src, fast);
    let s = ema(src, slow);
    let line: Vec<f64> = f.iter().zip(&s).map(|(a, b)| a - b).collect();
    let sig = ema(&line, signal);
    let hist = line.iter().zip(&sig).map(|(a, b)| a - b).collect();
    Macd {
        macd: line,
        signal: sig,
        hist,
    }
}

pub struct Bands {
    pub upper: Vec<f64>,
    pub middle: Vec<f64>,
    pub lower: Vec<f64>,
}

pub fn bbands(src: &[f64], len: usize, mult: f64) -> Bands {
    let middle = sma(src, len);
    let sd = stdev(src, len);
    let upper = middle.iter().zip(&sd).map(|(m, s)| m + mult * s).collect();
    let lower = middle.iter().zip(&sd).map(|(m, s)| m - mult * s).collect();
    Bands {
        upper,
        middle,
        lower,
    }
}

const DAY_MS: i64 = 86_400_000;

/// Volume-weighted average price of the typical price (h+l+c)/3, anchored at each UTC day.
pub fn vwap(time: &[f64], high: &[f64], low: &[f64], close: &[f64], volume: &[f64]) -> Vec<f64> {
    let mut out = vec![NAN; close.len()];
    let mut day = i64::MIN;
    let (mut pv, mut vol) = (0.0, 0.0);
    for i in 0..close.len() {
        let d = (time[i] as i64).div_euclid(DAY_MS);
        if d != day {
            day = d;
            pv = 0.0;
            vol = 0.0;
        }
        let tp = (high[i] + low[i] + close[i]) / 3.0;
        pv += tp * volume[i];
        vol += volume[i];
        if vol > 0.0 {
            out[i] = pv / vol;
        }
    }
    out
}

/// On-balance volume, starting at 0.
pub fn obv(close: &[f64], volume: &[f64]) -> Vec<f64> {
    let mut out = Vec::with_capacity(close.len());
    let mut acc = 0.0;
    for i in 0..close.len() {
        if i > 0 {
            if close[i] > close[i - 1] {
                acc += volume[i];
            } else if close[i] < close[i - 1] {
                acc -= volume[i];
            }
        }
        out.push(acc);
    }
    out
}

/// `a` crosses above `b` on bar i: `a[i] > b[i] && a[i-1] <= b[i-1]`. NaN never crosses.
pub fn crossover(a: &[f64], b: &[f64]) -> Vec<bool> {
    (0..a.len())
        .map(|i| i > 0 && a[i] > b[i] && a[i - 1] <= b[i - 1])
        .collect()
}

/// `a` crosses below `b` on bar i: `a[i] < b[i] && a[i-1] >= b[i-1]`.
pub fn crossunder(a: &[f64], b: &[f64]) -> Vec<bool> {
    (0..a.len())
        .map(|i| i > 0 && a[i] < b[i] && a[i - 1] >= b[i - 1])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f64], b: &[f64]) {
        assert_eq!(a.len(), b.len(), "length {a:?} vs {b:?}");
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            if y.is_nan() {
                assert!(x.is_nan(), "index {i}: expected NaN, got {x} ({a:?})");
            } else {
                assert!(
                    (x - y).abs() < 1e-9,
                    "index {i}: expected {y}, got {x} ({a:?})"
                );
            }
        }
    }

    const N: f64 = f64::NAN;

    #[test]
    fn sma_basic_and_nan_windows() {
        close(&sma(&[1., 2., 3., 4., 5.], 3), &[N, N, 2., 3., 4.]);
        close(&sma(&[1., N, 3., 4., 5., 6.], 2), &[N, N, N, 3.5, 4.5, 5.5]);
        close(&sma(&[1., 2.], 3), &[N, N]);
        close(&sma(&[7.], 1), &[7.]);
    }

    #[test]
    fn ema_seeded_with_sma() {
        // alpha = 2/(3+1) = 0.5; seed = (1+2+3)/3 = 2; then 0.5*4+0.5*2 = 3; 0.5*5+0.5*3 = 4
        close(&ema(&[1., 2., 3., 4., 5.], 3), &[N, N, 2., 3., 4.]);
        // leading NaNs are skipped
        close(&ema(&[N, 2., 4., 6.], 2), &[N, N, 3., 5.]);
        // alpha = 2/3: seed = 1.5, then 2/3*3 + 1/3*1.5 = 2.5
        close(&ema(&[1., 2., 3.], 2), &[N, 1.5, 2.5]);
    }

    #[test]
    fn rma_wilder() {
        // alpha = 1/3; seed (3+6+9)/3 = 6; next 1/3*12 + 2/3*6 = 8
        close(&rma(&[3., 6., 9., 12.], 3), &[N, N, 6., 8.]);
    }

    #[test]
    fn wma_weights() {
        // len 3: (1*1+2*2+3*3)/6 = 14/6 ; (2+6+12)/6 = 20/6 ; (3+8+15)/6 = 26/6
        close(
            &wma(&[1., 2., 3., 4., 5.], 3),
            &[N, N, 14. / 6., 20. / 6., 26. / 6.],
        );
        close(&wma(&[1., N, 2., 4.], 2), &[N, N, N, 10. / 3.]);
    }

    #[test]
    fn stdev_population() {
        // window [2,4,4,4,5,5,7,9] → mean 5, population sd 2
        let s = stdev(&[2., 4., 4., 4., 5., 5., 7., 9.], 8);
        close(&s, &[N, N, N, N, N, N, N, 2.]);
        // large prices stay stable
        let p: Vec<f64> = [2., 4., 4., 4., 5., 5., 7., 9.]
            .iter()
            .map(|x| x + 60_000.0)
            .collect();
        assert!((stdev(&p, 8)[7] - 2.0).abs() < 1e-6);
        close(&stdev(&[1., 3., 5.], 2), &[N, 1., 1.]);
    }

    #[test]
    fn highest_lowest() {
        let x = [3., 1., 4., 1., 5., 9., 2., 6.];
        close(&highest(&x, 3), &[N, N, 4., 4., 5., 9., 9., 9.]);
        close(&lowest(&x, 3), &[N, N, 1., 1., 1., 1., 2., 2.]);
        close(&highest(&[1., N, 3., 2., 1.], 2), &[N, N, N, 3., 2.]);
        close(&lowest(&[5., 4.], 1), &[5., 4.]);
    }

    #[test]
    fn change_and_roc() {
        close(&change(&[1., 2., 4., 8.], 1), &[N, 1., 2., 4.]);
        close(&change(&[1., 2., 4., 8.], 2), &[N, N, 3., 6.]);
        close(&roc(&[100., 110., 99.], 1), &[N, 10., -10.]);
    }

    #[test]
    fn rsi_wilder() {
        // changes: +1, +1, -1, +2  (len 2)
        // seed at i=2: up=(1+1)/2=1, down=0 → 100
        // i=3: up = 0.5*0+0.5*1 = 0.5, down = 0.5*1 + 0.5*0 = 0.5 → 50
        // i=4: up = 0.5*2+0.5*0.5 = 1.25, down = 0.25 → 100 - 100/(1+5) = 83.333…
        close(
            &rsi(&[1., 2., 3., 2., 4.], 2),
            &[N, N, 100., 50., 100. - 100. / 6.],
        );
        // all down → 0
        close(&rsi(&[3., 2., 1.], 2), &[N, N, 0.]);
    }

    #[test]
    fn tr_and_atr() {
        let h = [10., 12., 11.];
        let l = [8., 9., 7.];
        let c = [9., 11., 8.];
        // tr0 = 2; tr1 = max(3, |12-9|=3, |9-9|=0) = 3; tr2 = max(4, |11-11|=0, |7-11|=4) = 4
        close(&tr(&h, &l, &c), &[2., 3., 4.]);
        // atr len 2: seed (2+3)/2 = 2.5; then 0.5*4 + 0.5*2.5 = 3.25
        close(&atr(&h, &l, &c, 2), &[N, 2.5, 3.25]);
    }

    #[test]
    fn macd_parts() {
        let src = [1., 2., 3., 4., 5., 6.];
        let m = macd(&src, 2, 3, 2);
        // ema2: [N,1.5,2.5,3.5,4.5,5.5]; ema3: [N,N,2,3,4,5] → line [N,N,.5,.5,.5,.5]
        close(&m.macd, &[N, N, 0.5, 0.5, 0.5, 0.5]);
        close(&m.signal, &[N, N, N, 0.5, 0.5, 0.5]);
        close(&m.hist, &[N, N, N, 0., 0., 0.]);
    }

    #[test]
    fn bollinger() {
        let b = bbands(&[1., 3., 5.], 2, 2.0);
        close(&b.middle, &[N, 2., 4.]);
        close(&b.upper, &[N, 4., 6.]);
        close(&b.lower, &[N, 0., 2.]);
    }

    #[test]
    fn vwap_resets_daily() {
        let t = [0., 3_600_000., 86_400_000.];
        let h = [3., 6., 9.];
        let l = [1., 2., 3.];
        let c = [2., 4., 6.]; // typical prices 2, 4, 6
        let v = [1., 3., 2.];
        // day 0: (2*1)/1 = 2 ; (2 + 12)/4 = 3.5 ; day 1 resets: 6
        close(&vwap(&t, &h, &l, &c, &v), &[2., 3.5, 6.]);
        close(&vwap(&[0.], &[1.], &[1.], &[1.], &[0.]), &[N]);
    }

    #[test]
    fn obv_accumulates() {
        close(
            &obv(&[10., 11., 10., 10., 12.], &[5., 3., 2., 7., 1.]),
            &[0., 3., 1., 1., 2.],
        );
    }

    #[test]
    fn crosses() {
        let a = [1., 2., 3., 2., 1.];
        let b = [2., 2., 2., 2., 2.];
        assert_eq!(crossover(&a, &b), vec![false, false, true, false, false]);
        assert_eq!(crossunder(&a, &b), vec![false, false, false, false, true]);
        assert_eq!(crossover(&[N, 3.], &[2., 2.]), vec![false, false]);
    }
}
