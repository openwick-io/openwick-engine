//! The script-facing builtins: series helpers, scalar math and the output functions.
//!
//! Every function validates its arguments and reports problems as plain messages (no server paths, no Rust
//! internals). Series helpers are native O(n) loops from [`crate::ta`].
use std::cell::RefCell;

use allocative::Allocative;
use openwick_backtest::Side;
use starlark::any::ProvidesStaticType;
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::values::dict::AllocDict;
use starlark::values::float::StarlarkFloat;
use starlark::values::list::{AllocList, ListRef};
use starlark::values::none::NoneType;
use starlark::values::{Heap, Value, ValueLike};

use crate::limits::*;
use crate::ta;
use crate::{HLine, Plot, SignalOut};

pub(crate) fn err(msg: impl Into<String>) -> starlark::Error {
    starlark::Error::new_other(anyhow::Error::msg(msg.into()))
}

#[derive(Default)]
pub(crate) struct Outputs {
    pub logs: Vec<String>,
    pub signals: Vec<SignalOut>,
    pub plots: Vec<Plot>,
    pub hlines: Vec<HLine>,
}

/// Per-run context handed to builtins through `Evaluator::extra`.
#[derive(ProvidesStaticType, Allocative)]
#[allocative(skip)]
pub(crate) struct Ctx {
    pub time: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
    pub params: serde_json::Map<String, serde_json::Value>,
    pub out: RefCell<Outputs>,
}

impl Ctx {
    fn n(&self) -> usize {
        self.close.len()
    }
}

fn ctx<'b>(eval: &'b Evaluator<'_, '_, '_>) -> starlark::Result<&'b Ctx> {
    eval.extra
        .and_then(|e| e.downcast_ref::<Ctx>())
        .ok_or_else(|| err("internal error: missing run context"))
}

const NAN: f64 = f64::NAN;

// ───────────── conversions ─────────────

/// A script value as a number. `None` is NaN when `allow_none`.
fn num(v: Value, allow_none: bool) -> Option<f64> {
    if let Some(i) = v.unpack_i32() {
        return Some(i as f64);
    }
    if let Some(f) = v.downcast_ref::<StarlarkFloat>() {
        return Some(f.0);
    }
    if allow_none && v.is_none() {
        return Some(NAN);
    }
    None
}

fn number(v: Value, what: &str, arg: &str) -> starlark::Result<f64> {
    num(v, false).ok_or_else(|| {
        err(format!(
            "{what}: {arg} must be a number, got {}",
            v.get_type()
        ))
    })
}

fn series_of(v: Value, what: &str, arg: &str) -> starlark::Result<Vec<f64>> {
    let Some(list) = ListRef::from_value(v) else {
        return Err(err(format!(
            "{what}: {arg} must be a list of numbers, got {}",
            v.get_type()
        )));
    };
    list.iter()
        .map(|x| {
            num(x, true).ok_or_else(|| {
                err(format!(
                    "{what}: {arg} must contain only numbers (or None), found {}",
                    x.get_type()
                ))
            })
        })
        .collect()
}

fn alloc_floats<'v>(heap: Heap<'v>, v: &[f64]) -> Value<'v> {
    heap.alloc(AllocList(v.iter().copied()))
}

/// Window length: a whole number in 1..=MAX_LEN.
fn length(v: Value, what: &str, arg: &str) -> starlark::Result<usize> {
    let x = number(v, what, arg)?;
    if !(x.is_finite() && x.fract() == 0.0 && x >= 1.0 && x <= MAX_LEN as f64) {
        return Err(err(format!(
            "{what}: {arg} must be a whole number between 1 and {MAX_LEN}"
        )));
    }
    Ok(x as usize)
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn list_len(v: Value) -> Option<usize> {
    ListRef::from_value(v).map(|l| l.len())
}

/// Series or scalar broadcast to `n`.
fn series_or_scalar(v: Value, n: usize, what: &str, arg: &str) -> starlark::Result<Vec<f64>> {
    if list_len(v).is_some() {
        series_of(v, what, arg)
    } else {
        Ok(vec![number(v, what, arg)?; n])
    }
}

fn zip_op<'v>(
    a: Value<'v>,
    b: Value<'v>,
    what: &str,
    heap: Heap<'v>,
    f: impl Fn(f64, f64) -> f64,
) -> starlark::Result<Value<'v>> {
    match (list_len(a), list_len(b)) {
        (None, None) => Ok(heap.alloc(f(number(a, what, "a")?, number(b, what, "b")?))),
        (la, lb) => {
            let n = la.or(lb).unwrap_or(0);
            let x = series_or_scalar(a, n, what, "a")?;
            let y = series_or_scalar(b, n, what, "b")?;
            if x.len() != y.len() {
                return Err(err(format!(
                    "{what}: lists have different lengths ({} vs {})",
                    x.len(),
                    y.len()
                )));
            }
            let out: Vec<f64> = x.iter().zip(&y).map(|(&p, &q)| f(p, q)).collect();
            Ok(alloc_floats(heap, &out))
        }
    }
}

fn valid_color(c: &str) -> bool {
    let Some(hex) = c.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn check_color(what: &str, c: &str) -> starlark::Result<()> {
    if valid_color(c) {
        Ok(())
    } else {
        Err(err(format!(
            "{what}: color must be a hex color like \"#4f8cff\" (#rgb, #rrggbb or #rrggbbaa)"
        )))
    }
}

fn check_pane(what: &str, p: &str) -> starlark::Result<()> {
    if p == "price" || p == "new" {
        Ok(())
    } else {
        Err(err(format!(
            "{what}: pane must be \"price\" or \"new\", got \"{}\"",
            truncate(p, 20)
        )))
    }
}

fn opt_number(v: Value, what: &str, arg: &str) -> starlark::Result<Option<f64>> {
    if v.is_none() {
        return Ok(None);
    }
    Ok(Some(number(v, what, arg)?))
}

/// Value of `series[idx]` (O(1)); `None` entries are NaN.
fn elem(list: &ListRef, idx: usize, what: &str, arg: &str) -> starlark::Result<f64> {
    let x = list.content()[idx];
    num(x, true).ok_or_else(|| {
        err(format!(
            "{what}: {arg} must contain only numbers (or None), found {}",
            x.get_type()
        ))
    })
}

fn cross<'v>(
    a: Value<'v>,
    b: Value<'v>,
    i: Value<'v>,
    what: &str,
    heap: Heap<'v>,
    up: bool,
) -> starlark::Result<Value<'v>> {
    let (la, lb) = (ListRef::from_value(a), ListRef::from_value(b));
    let n = match (&la, &lb) {
        (None, None) => {
            return Err(err(format!("{what}: at least one of a, b must be a list")));
        }
        (Some(x), Some(y)) => {
            if x.len() != y.len() {
                return Err(err(format!(
                    "{what}: lists have different lengths ({} vs {})",
                    x.len(),
                    y.len()
                )));
            }
            x.len()
        }
        (Some(x), None) | (None, Some(x)) => x.len(),
    };
    let test = |pa: f64, pb: f64, ca: f64, cb: f64| {
        if up {
            ca > cb && pa <= pb
        } else {
            ca < cb && pa >= pb
        }
    };
    if !i.is_none() {
        let idx = number(i, what, "i")?;
        if !(idx.is_finite() && idx.fract() == 0.0 && idx >= 0.0 && (idx as usize) < n) {
            return Err(err(format!(
                "{what}: i must be a whole number between 0 and {}",
                n.saturating_sub(1)
            )));
        }
        let idx = idx as usize;
        if idx == 0 {
            return Ok(Value::new_bool(false));
        }
        let get = |l: &Option<&ListRef>, v: Value, at: usize, arg: &str| -> starlark::Result<f64> {
            match l {
                Some(l) => elem(l, at, what, arg),
                None => number(v, what, arg),
            }
        };
        let r = test(
            get(&la, a, idx - 1, "a")?,
            get(&lb, b, idx - 1, "b")?,
            get(&la, a, idx, "a")?,
            get(&lb, b, idx, "b")?,
        );
        return Ok(Value::new_bool(r));
    }
    let x = series_or_scalar(a, n, what, "a")?;
    let y = series_or_scalar(b, n, what, "b")?;
    let out: Vec<bool> = (0..n)
        .map(|k| k > 0 && test(x[k - 1], y[k - 1], x[k], y[k]))
        .collect();
    Ok(heap.alloc(AllocList(out)))
}

fn series_fn<'v>(
    what: &str,
    src: Value<'v>,
    n: Value<'v>,
    heap: Heap<'v>,
    f: fn(&[f64], usize) -> Vec<f64>,
) -> starlark::Result<Value<'v>> {
    let s = series_of(src, what, "src")?;
    let l = length(n, what, "n")?;
    Ok(alloc_floats(heap, &f(&s, l)))
}

// ───────────── module ─────────────

#[starlark_module]
pub(crate) fn register(b: &mut GlobalsBuilder) {
    // ---- series helpers ----
    fn sma<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("sma", src, n, heap, ta::sma)
    }
    fn ema<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("ema", src, n, heap, ta::ema)
    }
    fn wma<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("wma", src, n, heap, ta::wma)
    }
    fn rma<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("rma", src, n, heap, ta::rma)
    }
    fn rsi<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("rsi", src, n, heap, ta::rsi)
    }
    fn stdev<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("stdev", src, n, heap, ta::stdev)
    }
    fn highest<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("highest", src, n, heap, ta::highest)
    }
    fn lowest<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("lowest", src, n, heap, ta::lowest)
    }
    fn change<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("change", src, n, heap, ta::change)
    }
    fn roc<'v>(src: Value<'v>, n: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        series_fn("roc", src, n, heap, ta::roc)
    }

    fn atr<'v>(n: Value<'v>, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Value<'v>> {
        let c = ctx(eval)?;
        let l = length(n, "atr", "n")?;
        Ok(alloc_floats(
            eval.heap(),
            &ta::atr(&c.high, &c.low, &c.close, l),
        ))
    }
    fn tr<'v>(eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Value<'v>> {
        let c = ctx(eval)?;
        Ok(alloc_floats(
            eval.heap(),
            &ta::tr(&c.high, &c.low, &c.close),
        ))
    }
    fn vwap<'v>(eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Value<'v>> {
        let c = ctx(eval)?;
        let v = ta::vwap(&c.time, &c.high, &c.low, &c.close, &c.volume);
        Ok(alloc_floats(eval.heap(), &v))
    }
    fn obv<'v>(eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Value<'v>> {
        let c = ctx(eval)?;
        Ok(alloc_floats(eval.heap(), &ta::obv(&c.close, &c.volume)))
    }

    fn macd<'v>(
        src: Value<'v>,
        fast: Value<'v>,
        slow: Value<'v>,
        signal: Value<'v>,
        heap: Heap<'v>,
    ) -> starlark::Result<Value<'v>> {
        let s = series_of(src, "macd", "src")?;
        let m = ta::macd(
            &s,
            length(fast, "macd", "fast")?,
            length(slow, "macd", "slow")?,
            length(signal, "macd", "signal")?,
        );
        Ok(heap.alloc(AllocDict([
            ("macd", alloc_floats(heap, &m.macd)),
            ("signal", alloc_floats(heap, &m.signal)),
            ("hist", alloc_floats(heap, &m.hist)),
        ])))
    }

    fn bbands<'v>(
        src: Value<'v>,
        n: Value<'v>,
        mult: Value<'v>,
        heap: Heap<'v>,
    ) -> starlark::Result<Value<'v>> {
        let s = series_of(src, "bbands", "src")?;
        let m = number(mult, "bbands", "mult")?;
        let b = ta::bbands(&s, length(n, "bbands", "n")?, m);
        Ok(heap.alloc(AllocDict([
            ("upper", alloc_floats(heap, &b.upper)),
            ("middle", alloc_floats(heap, &b.middle)),
            ("lower", alloc_floats(heap, &b.lower)),
        ])))
    }

    fn crossover<'v>(
        a: Value<'v>,
        b: Value<'v>,
        #[starlark(default = NoneType)] i: Value<'v>,
        heap: Heap<'v>,
    ) -> starlark::Result<Value<'v>> {
        cross(a, b, i, "crossover", heap, true)
    }
    fn crossunder<'v>(
        a: Value<'v>,
        b: Value<'v>,
        #[starlark(default = NoneType)] i: Value<'v>,
        heap: Heap<'v>,
    ) -> starlark::Result<Value<'v>> {
        cross(a, b, i, "crossunder", heap, false)
    }

    fn add<'v>(a: Value<'v>, b: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        zip_op(a, b, "add", heap, |x, y| x + y)
    }
    fn sub<'v>(a: Value<'v>, b: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        zip_op(a, b, "sub", heap, |x, y| x - y)
    }
    fn mul<'v>(a: Value<'v>, b: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        zip_op(a, b, "mul", heap, |x, y| x * y)
    }
    fn div<'v>(a: Value<'v>, b: Value<'v>, heap: Heap<'v>) -> starlark::Result<Value<'v>> {
        zip_op(a, b, "div", heap, |x, y| if y == 0.0 { NAN } else { x / y })
    }

    // ---- scalar helpers ----
    fn nan() -> starlark::Result<f64> {
        Ok(NAN)
    }
    fn is_nan<'v>(x: Value<'v>) -> starlark::Result<bool> {
        Ok(number_or_none(x, "is_nan")?.is_nan())
    }
    fn nz<'v>(
        x: Value<'v>,
        #[starlark(default = NoneType)] default: Value<'v>,
        heap: Heap<'v>,
    ) -> starlark::Result<Value<'v>> {
        let default = if default.is_none() {
            0.0
        } else {
            number(default, "nz", "default")?
        };
        if list_len(x).is_some() {
            let v = series_of(x, "nz", "x")?;
            let out: Vec<f64> = v
                .iter()
                .map(|&y| if y.is_nan() { default } else { y })
                .collect();
            return Ok(alloc_floats(heap, &out));
        }
        if x.unpack_i32().is_some() {
            return Ok(x);
        }
        let y = number_or_none(x, "nz")?;
        Ok(heap.alloc(if y.is_nan() { default } else { y }))
    }
    fn sqrt(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "sqrt", "x")?.sqrt())
    }
    fn floor(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "floor", "x")?.floor())
    }
    fn ceil(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "ceil", "x")?.ceil())
    }
    fn round(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "round", "x")?.round())
    }
    fn log(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "log", "x")?.ln())
    }
    fn exp(x: Value) -> starlark::Result<f64> {
        Ok(number(x, "exp", "x")?.exp())
    }
    fn pow(x: Value, y: Value) -> starlark::Result<f64> {
        Ok(number(x, "pow", "x")?.powf(number(y, "pow", "y")?))
    }

    // ---- input parameters ----
    fn param<'v>(
        name: &str,
        default: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        use serde_json::Value as J;
        let c = ctx(eval)?;
        let Some(v) = c.params.get(name) else {
            return Ok(default);
        };
        if default.unpack_bool().is_some() {
            return Ok(v.as_bool().map(Value::new_bool).unwrap_or(default));
        }
        if default.unpack_i32().is_some() {
            // JSON `3.0` (what a JS or Rust client may send for a whole number) counts as the integer 3.
            return Ok(v
                .as_i64()
                .or_else(|| {
                    v.as_f64()
                        .filter(|f| f.fract() == 0.0 && f.abs() <= i32::MAX as f64)
                        .map(|f| f as i64)
                })
                .and_then(|i| i32::try_from(i).ok())
                .map(|i| eval.heap().alloc(i))
                .unwrap_or(default));
        }
        if default.downcast_ref::<StarlarkFloat>().is_some() {
            return Ok(v.as_f64().map(|f| eval.heap().alloc(f)).unwrap_or(default));
        }
        if default.unpack_str().is_some() {
            return Ok(match v {
                J::String(s) if s.len() <= MAX_PARAM_STRING => eval.heap().alloc(s.as_str()),
                _ => default,
            });
        }
        Ok(default)
    }

    // ---- outputs ----
    fn plot<'v>(
        name: &str,
        series: Value<'v>,
        #[starlark(default = "#4f8cff")] color: &str,
        #[starlark(default = "price")] pane: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        let c = ctx(eval)?;
        check_color("plot", color)?;
        check_pane("plot", pane)?;
        let v = series_of(series, "plot", "series")?;
        if v.len() != c.n() {
            return Err(err(format!(
                "plot(\"{}\"): series has {} values but there are {} bars",
                truncate(name, 40),
                v.len(),
                c.n()
            )));
        }
        let mut out = c.out.borrow_mut();
        if out.plots.len() >= MAX_PLOTS {
            return Err(err(format!("Too many plots (max {MAX_PLOTS})")));
        }
        out.plots.push(Plot {
            name: truncate(name, 64),
            pane: pane.to_string(),
            color: color.to_string(),
            points: c
                .time
                .iter()
                .zip(&v)
                .map(|(&t, &y)| (t as i64, y.is_finite().then_some(y)))
                .collect(),
        });
        Ok(NoneType)
    }

    fn hline<'v>(
        name: &str,
        value: Value<'v>,
        #[starlark(default = "#94a3b8")] color: &str,
        #[starlark(default = "price")] pane: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        let c = ctx(eval)?;
        check_color("hline", color)?;
        check_pane("hline", pane)?;
        let v = number(value, "hline", "value")?;
        if !v.is_finite() {
            return Err(err("hline: value must be a finite number"));
        }
        let mut out = c.out.borrow_mut();
        if out.hlines.len() >= MAX_HLINES {
            return Err(err(format!("Too many hlines (max {MAX_HLINES})")));
        }
        out.hlines.push(HLine {
            name: truncate(name, 64),
            value: v,
            pane: pane.to_string(),
            color: color.to_string(),
        });
        Ok(NoneType)
    }

    fn signal<'v>(
        i: Value<'v>,
        side: &str,
        #[starlark(default = NoneType)] stop: Value<'v>,
        #[starlark(default = NoneType)] target: Value<'v>,
        #[starlark(default = "")] note: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        let c = ctx(eval)?;
        let idx = number(i, "signal", "i")?;
        if !(idx.is_finite() && idx.fract() == 0.0 && idx >= 0.0 && (idx as usize) < c.n()) {
            return Err(err(format!(
                "signal: bar index must be a whole number between 0 and {}",
                c.n().saturating_sub(1)
            )));
        }
        let Some(side) = Side::parse(side) else {
            return Err(err("signal: side must be \"buy\", \"sell\" or \"close\""));
        };
        let positive = |x: Option<f64>| x.filter(|v| v.is_finite() && *v > 0.0);
        let stop = positive(opt_number(stop, "signal", "stop")?);
        let target = positive(opt_number(target, "signal", "target")?);
        let idx = idx as usize;
        let mut out = c.out.borrow_mut();
        if out.signals.len() >= MAX_SIGNALS {
            return Err(err(format!("Too many signals (max {MAX_SIGNALS})")));
        }
        out.signals.push(SignalOut {
            bar_time: c.time[idx] as i64,
            side: side.as_str().to_string(),
            price: c.close[idx],
            stop_loss: stop,
            take_profit: target,
            note: truncate(note, 200),
            index: idx,
        });
        Ok(NoneType)
    }

    /// `range` with a size cap (the standard one can build lists of 2^31 items).
    fn range<'v>(
        #[starlark(require = pos)] a: i32,
        #[starlark(require = pos)] b: Option<i32>,
        #[starlark(require = pos)] c: Option<i32>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let (start, stop, step) = match (b, c) {
            (None, _) => (0i64, a as i64, 1i64),
            (Some(b), None) => (a as i64, b as i64, 1),
            (Some(b), Some(c)) => (a as i64, b as i64, c as i64),
        };
        if step == 0 {
            return Err(err("range: step cannot be 0"));
        }
        let count = if step > 0 {
            (stop - start + step - 1).max(0) / step
        } else {
            (start - stop - step - 1).max(0) / -step
        };
        if count > MAX_RANGE {
            return Err(err(format!(
                "range: too many items ({count}); the limit is {MAX_RANGE}"
            )));
        }
        let std_range = std_range()?;
        let args = [
            eval.heap().alloc(a),
            eval.heap().alloc(b.unwrap_or(0)),
            eval.heap().alloc(c.unwrap_or(1)),
        ];
        let take = match (b, c) {
            (None, _) => 1,
            (Some(_), None) => 2,
            _ => 3,
        };
        eval.eval_function(std_range, &args[..take], &[])
    }
}

fn number_or_none(v: Value, what: &str) -> starlark::Result<f64> {
    num(v, true).ok_or_else(|| err(format!("{what}: x must be a number, got {}", v.get_type())))
}

/// Appends `s` (possibly multi-line) to the log, honouring the line/char caps.
pub(crate) fn push_log(out: &mut Outputs, s: &str) {
    if s.is_empty() && out.logs.len() < MAX_LOG_LINES {
        out.logs.push(String::new());
        return;
    }
    for line in s.lines() {
        if out.logs.len() >= MAX_LOG_LINES {
            return;
        }
        let mut l = truncate(line, MAX_LOG_CHARS);
        if line.chars().count() > MAX_LOG_CHARS {
            l.push('…');
        }
        out.logs.push(l);
    }
}

/// The standard library's `range`, looked up once (our `range` wraps it with a size cap).
fn std_range<'v>() -> starlark::Result<Value<'v>> {
    use std::sync::OnceLock;
    static STD: OnceLock<starlark::environment::Globals> = OnceLock::new();
    let g = STD.get_or_init(starlark::environment::Globals::standard);
    g.iter()
        .find(|(n, _)| *n == "range")
        .map(|(_, v)| v.to_value())
        .ok_or_else(|| err("internal error: range"))
}
