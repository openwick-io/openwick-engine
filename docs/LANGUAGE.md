# Openwick script language reference

Strategies and indicators are written in **Starlark**, a small deterministic dialect of Python. If you can read
Python you can read it. This page lists everything a script can use.

- [How a script runs](#how-a-script-runs)
- [The dialect](#the-dialect)
- [Inputs](#inputs)
- [`param`](#paramname-default)
- [Series helpers](#series-helpers)
- [Scalar helpers](#scalar-helpers)
- [Outputs: `plot`, `hline`, `signal`, `print`](#outputs)
- [Projects and multiple files](#projects-and-multiple-files)
- [Results and backtest statistics](#results-and-backtest-statistics)
- [Errors](#errors)
- [Limits](#limits)

## How a script runs

A script runs **once over a window of bars**, oldest to newest, like a Pine Script series calculation. Inputs are
lists of equal length `N`; helpers return new lists of length `N`. There is no per-bar callback: loop over
indices yourself when you need bar-by-bar logic.

```python
# indicator
plot("RSI 14", rsi(close, 14), color="#a66cff", pane="new")
hline("Overbought", 70, color="#f0616d", pane="new")
hline("Oversold", 30, color="#17c964", pane="new")
```

```python
# strategy
fast = ema(close, param("fast", 12))
slow = ema(close, param("slow", 26))
up = crossover(fast, slow)
dn = crossunder(fast, slow)
for i in range(len(close)):
    if up[i]:
        signal(i, "buy", stop=close[i] * 0.97, note="EMA cross up")
    if dn[i]:
        signal(i, "sell", note="EMA cross down")
plot("Fast", fast, color="#4f8cff")
plot("Slow", slow, color="#f5a524")
```

The host decides whether a script is a **strategy** (`kind: "strategy"`: its run result includes backtest
`stats`) or an **indicator** (`kind: "indicator"`: no stats).

## The dialect

Standard Starlark with these settings:

| Feature | Status |
|---|---|
| `def`, `lambda`, `if`/`elif`/`else`, `for`, `break`, `continue`, comprehensions | available |
| top-level `for` / `if` statements | available (a script is a plain list of statements) |
| f-strings `f"{x}"` (a plain identifier inside the braces) | available |
| `while` loops | **do not exist**. Use `for i in range(...)`. |
| `load(...)` | only to other files of the same project, see [Projects and multiple files](#projects-and-multiple-files). A single script has no other files, so `load` fails. |
| `eval`, `exec`, file, network, clock, random, environment access | **do not exist** |
| recursion | allowed by Starlark itself but bounded by a call depth of 50 |
| `**` operator, `set`, `struct`, `sum`, `map`, `filter`, `isinstance` | not available |

Types: `int` (32 bit range), `float`, `bool` (`True`/`False`), `str`, `list`, `tuple`, `dict`, `None`.
Starlark `bool` is not an `int`. `/` on numbers always gives a float; `//` is floor division.

Standard builtins available: `abs all any bool bytes chr dict dir enumerate fail float getattr hasattr hash int len
list max min ord range repr reversed sorted str tuple type zip`, the usual string, list and dict methods
(`"x".upper()`, `xs.append(1)`, `d.get("k")`, ...), and `float("nan")`, `float("inf")`.

`range()` is capped: it refuses more than 1,000,000 items.

Variables defined at the top level and modified inside `for` loops work as in Python:

```python
in_pos = False
for i in range(1, len(close)):
    if not in_pos and crossover(fast, slow, i):
        in_pos = True
        signal(i, "buy")
```

## Inputs

| Name | Type | Description |
|---|---|---|
| `open`, `high`, `low`, `close`, `volume` | `list[float]`, length N | OHLCV, oldest to newest |
| `time` | `list[float]`, length N | bar **open** time, Unix milliseconds |
| `symbol` | `str` | e.g. `"BTCUSDT"` |
| `interval` | `str` | e.g. `"1h"` |

NaN ("not a number") marks warm-up bars. Comparisons with NaN are always `False`, so `if r[i] < 30:` is simply
skipped during warm-up. A `None` inside a numeric list is treated as NaN.

## `param(name, default)`

Reads a creator-defined input from the host (`RunInput.params`). The value is used only if its **type matches the
default's type**; otherwise the default is returned.

| Default | Accepts from the host |
|---|---|
| `int` | a JSON integer that fits in 32 bits |
| `float` | any JSON number |
| `bool` | a JSON boolean |
| `str` | a JSON string up to 1000 characters |

```python
length = param("length", 14)        # int
mult = param("mult", 2.0)           # float
show_bands = param("show", True)    # bool
label = param("label", "RSI")       # str
```

## Series helpers

All helpers are implemented natively and run in O(N). They return a new list of length N. Leading values are
NaN until enough bars are available, and a window that contains a NaN yields NaN. `n` (and `fast`, `slow`,
`signal`) must be a whole number between 1 and 5000. `src` is any list of numbers: an input such as `close`, or the
output of another helper.

### `sma(src, n)`, `ema(src, n)`, `wma(src, n)`, `rma(src, n)`

Moving averages. `sma`: simple. `ema`: exponential, alpha = 2/(n+1), seeded with the SMA of the first `n` values.
`wma`: linearly weighted, newest bar has weight `n`. `rma`: Wilder's, alpha = 1/n, SMA seeded.

```python
plot("SMA 20", sma(close, 20))
plot("EMA 12", ema(close, 12), color="#f5a524")
```

### `rsi(src, n)`

Relative strength index with Wilder smoothing. First value at index `n`; `100` if there were no losses, `0` if no
gains.

```python
plot("RSI", rsi(close, 14), pane="new")
```

### `stdev(src, n)`

**Population** standard deviation over `n` values.

```python
plot("Volatility", stdev(close, 20), pane="new")
```

### `highest(src, n)`, `lowest(src, n)`

Highest / lowest value of the last `n` bars, including the current one.

```python
hh = highest(high, 20)
```

### `change(src, n)`, `roc(src, n)`

`change`: `src[i] - src[i-n]`. `roc`: rate of change in percent, `100 * (src[i] - src[i-n]) / src[i-n]`.

```python
momentum = roc(close, 10)
```

### `tr()`, `atr(n)`

True range (bar 0 uses `high - low`) and average true range (`rma(tr(), n)`). They read the `high`, `low` and
`close` inputs.

```python
a = atr(14)
stop = close[i] - 2 * a[i]
```

### `vwap()`

Volume-weighted average price of the typical price `(high+low+close)/3`, reset at each UTC day.

```python
plot("VWAP", vwap(), color="#f5a524")
```

### `obv()`

On-balance volume, starting at 0.

```python
plot("OBV", obv(), pane="new")
```

### `macd(src, fast, slow, signal)`

Returns a dict with the keys `"macd"` (`ema(fast) - ema(slow)`), `"signal"` (EMA of the macd line) and `"hist"`
(their difference).

```python
m = macd(close, 12, 26, 9)
plot("MACD", m["macd"], pane="new")
plot("Signal", m["signal"], pane="new")
```

### `bbands(src, n, mult)`

Returns a dict with `"upper"`, `"middle"` (SMA) and `"lower"`: SMA +/- `mult` population standard deviations.

```python
b = bbands(close, 20, 2.0)
plot("Upper", b["upper"])
plot("Lower", b["lower"])
```

### `crossover(a, b)` / `crossover(a, b, i)`, `crossunder(a, b)` / `crossunder(a, b, i)`

`crossover`: `a[i] > b[i] and a[i-1] <= b[i-1]`. `crossunder`: `a[i] < b[i] and a[i-1] >= b[i-1]`. Either argument may
be a number instead of a list (but not both). NaN never crosses.

- Two arguments: returns a `list[bool]` of length N.
- Three arguments: returns a single `bool` for bar `i` in O(1), handy inside loops. `i = 0` is always `False`.

```python
up = crossover(fast, slow)            # list of bool
if crossover(rsi(close, 14), 30, i):  # single bool (computing rsi inside a loop is slow; hoist it)
    ...
```

### `add(a, b)`, `sub(a, b)`, `mul(a, b)`, `div(a, b)`

Element-wise arithmetic on lists. Either side may be a number; two lists must have equal length; two numbers
return a float. Division by zero gives NaN.

```python
width = div(sub(bb["upper"], bb["lower"]), bb["middle"])
pct = mul(div(atr(14), close), 100.0)
```

## Scalar helpers

### `nan()`, `is_nan(x)`, `nz(x, default=0.0)`

`nan()` returns NaN. `is_nan(x)` is true for NaN and `None` (integers are never NaN). `nz` replaces NaN (or `None`)
with `default`; it also works element-wise on lists, and leaves integers alone.

```python
x = nz(r[i], 50.0)
clean = nz(rsi(close, 14))
```

### `sqrt(x)`, `floor(x)`, `ceil(x)`, `round(x)`, `pow(x, y)`, `log(x)`, `exp(x)`

Return floats. `round` rounds half away from zero. `log` is the natural logarithm. Together with the standard
`abs`, `min`, `max` these are the math functions.

```python
dist = sqrt(pow(close[i] - open[i], 2))
```

## Outputs

### `plot(name, series, color="#4f8cff", pane="price")`

Draws a line. `series` must have exactly N values; NaN and infinities become gaps (`null`). `color` must be a hex
color (`#rgb`, `#rrggbb` or `#rrggbbaa`). `pane` is `"price"` (over the candles) or `"new"` (a separate pane below).
Names are cut at 64 characters. At most **20** plots per run.

```python
plot("Basis", b["middle"], color="#94a3b8")
plot("RSI", rsi(close, 14), pane="new")
```

### `hline(name, value, color="#94a3b8", pane="price")`

A horizontal reference line; same options as `plot`. `value` must be finite. At most **10** per run.

```python
hline("Overbought", 70, color="#f0616d", pane="new")
```

### `signal(i, side, stop=None, target=None, note="")`

Emits a trading signal on bar `i` (a whole number from 0 to N-1). `side` is `"buy"`, `"sell"` or `"close"`.
The signal's price is `close[i]` and its time is `time[i]`. `stop` (stop-loss price) and `target` (take-profit
price) are optional numbers; values that are not positive and finite mean "none". `note` is shown to subscribers
(cut at 200 characters). At most **5000** signals per run.

Write signals so that a bar's signal depends only on that bar and earlier bars (never `close[i + 1]`), otherwise
history and live results will differ.

```python
signal(i, "buy", stop=close[i] - 2 * a[i], target=close[i] + 3 * a[i], note="breakout")
signal(i, "close")
```

### `print(...)`

Appends a line to `RunResult.logs` (at most 100 lines of 500 characters; extra output is dropped).

```python
print("last close", close[len(close) - 1])
```

## Projects and multiple files

A strategy or indicator can be split over several files. A **project** is a set of files, each a relative path
plus its source; the entry file is always `main.star`. A script that is a single piece of source is simply the
project `{ "main.star": source }`, so everything above works unchanged.

### Files and paths

- Paths match `[a-z0-9_-]+(/[a-z0-9_-]+)*\.star`: lowercase letters, digits, `_` and `-`, folders separated by `/`,
  always ending in `.star`. No `..`, no leading `/`, no `\`, no uppercase. At most 4 path segments
  (`a/b/c/d.star`) and 200 bytes per path.
- At most **50 files**, **64 KiB per file**, **256 KiB in total**. `main.star` must exist.
- A project lives entirely in memory. There is no file system behind `load()`.

### `load`

Standard Starlark syntax, including aliases:

```python
load("lib/indicators.star", "my_ema", fast_ema="ema_fast")   # my_ema, and ema_fast under the name fast_ema
```

- The path is **relative to the project root**, in every file. `lib/a.star` that wants `lib/b.star` writes
  `load("lib/b.star", ...)`, not `load("b.star", ...)`.
- Only files of the project can be loaded. Anything else (`../x.star`, `/etc/passwd`, `LIB/a.star`, a typo, a
  file that is not in the project) fails with `load("..."): unknown module (only files of this project can be
  loaded)`.
- Cycles are an error that names the cycle: `Cyclic load: a.star -> b.star -> a.star`. `main.star` loading
  itself (or being loaded by another file) is a cycle.
- Each module is evaluated **at most once** per run, no matter how many files load it. Its top-level statements
  (including `print`) run once, before the first file that loads it continues. Modules are evaluated dependencies
  first, in the order the `load` statements appear; files that nothing loads are not run.
- Loaded modules see the same builtins and inputs as `main.star` (`open high low close volume time symbol interval
  param` ...). They may call `plot`, `hline`, `signal` and `print`; there is one shared output collector, so
  everything lands in the same result in evaluation order.
- Only public names (not starting with `_`) can be loaded. A loaded name is not re-exported: `load` it from the file
  that defines it.
- After a module has been loaded its values are frozen: the importing file cannot mutate a list that a module
  exported.

### Limits apply to the whole run

Step budget, wall clock, heap budget, `range()` cap, syntactic nesting (per file), output caps and log caps are
shared by all files: ten files do not get ten times the budget. The call depth limit of 50 applies to one chain of
calls, wherever the functions are defined.

One extra rule for loaded files: because a module's values are frozen after its top level has run, the **top level
of a loaded file may allocate at most 512 KiB** (beyond the input series, garbage included). That is plenty for
function definitions and constant tables. Put real computation inside functions that `main.star` calls: those run
on `main.star`'s heap and are not subject to this cap. Exceeding it fails with `A loaded file allocated too much at
its top level (max 512 KiB); move heavy computation into functions that main.star calls`. `main.star` itself has no
such cap.

### Errors

When a project has more than one file, an error carries the file it belongs to:

```json
{ "message": "Floor division by zero: 1 // 0", "line": 4, "file": "lib/filters.star" }
```

`file` is set for every error that can be attributed to a file (syntax errors, runtime errors, `unknown module`,
cycles, limits hit while a file ran) and is **omitted** when the project is a single file, so the output of
single-source runs is byte-for-byte what it always was. Errors about the project as a whole (`Too many files`,
`Project is too large`, `Invalid file path`, missing `main.star`) have no file. `line` is a line of `file`. For
`unknown module` and cycles, `file`/`line` point at the offending `load` statement.

One quirk: a call to a tiny one-expression function defined in another file (`def f(x): return x // 0`) may be
reported at the call site rather than inside the function.

Compiling a project (`compileProject` / `compile_project`) checks **every** file, including ones nothing loads:
paths, sizes, syntax, undefined names, unknown `load` targets and cycles.

### Example project

`main.star`:

```python
# kind: strategy
# A multi-file strategy: main.star wires two small libraries together.
load("lib/filters.star", "trend_up", fast="ema_fast")
load("lib/signals.star", "cross_signals")

fast_line = fast(close, param("fast", 12))
slow_line = ema(close, param("slow", 26))

plot("Fast EMA", fast_line, color="#4f8cff")
plot("Slow EMA", slow_line, color="#f5a524")

cross_signals(fast_line, slow_line, trend_up(close, 100))
print("bars:", len(close))
```

`lib/filters.star`:

```python
# Filters shared by strategies. Importing this file does no heavy work at the top level.

def ema_fast(series, n):
    return ema(series, n)

def trend_up(series, n):
    # One bool per bar: is the price above its n-bar average? (False during warm-up.)
    avg = sma(series, n)
    return [(not is_nan(avg[i])) and series[i] > avg[i] for i in range(len(series))]
```

`lib/signals.star`:

```python
# Turns two lines and a filter into buy/close signals.
load("lib/filters.star", "trend_up")

def cross_signals(fast_line, slow_line, allowed):
    up = crossover(fast_line, slow_line)
    down = crossunder(fast_line, slow_line)
    for i in range(len(fast_line)):
        if up[i] and allowed[i]:
            signal(i, "buy", note="fast crossed above slow")
        elif down[i]:
            signal(i, "close", note="fast crossed below slow")

def default_filter(series):
    return trend_up(series, 100)
```

The files are in [`examples/projects/trend-filter`](../examples/projects/trend-filter) and are run by the test
suite.

### Running a project

| Where | Call |
|---|---|
| Rust | `openwick_script::run_project(&Project, &RunInput) -> RunResult`, `compile_project(&Project)`; `Project { files: BTreeMap<String, String> }` (JSON: a plain object of path to source), `Project::single(source)`; `run_project_with_limits`, `run_project_in_current_thread` |
| Sandboxed runner | job JSON `{"files": {"main.star": "...", ...}, "input": {...}}`; `Supervisor::run_project(files, input)` or `Supervisor::run(&Job::project(files, input))`. When `files` is present, `source` is ignored (and may be omitted). |
| wasm / JS | `engine.runProject(files, input)`, `engine.compileProject(files)`, `engine.runProjectJson(filesJson, inputJson)` |

## Results and backtest statistics

A run returns a `RunResult`:

```json
{
  "bars": 500,
  "duration_ms": 12,
  "logs": ["..."],
  "signals": [{ "bar_time": 1704067200000, "side": "buy", "price": 101.5, "stop_loss": null, "take_profit": null, "note": "" }],
  "plots": [{ "name": "Fast", "pane": "price", "color": "#4f8cff", "points": [[1704067200000, null], [1704070800000, 101.2]] }],
  "hlines": [{ "name": "Zero", "value": 0.0, "pane": "new", "color": "#4b5563" }],
  "stats": { "trades": 4, "win_rate": 50.0, "net_return_pct": 8.33, "max_drawdown_pct": 9.09 },
  "error": { "message": "...", "line": 3 }
}
```

`stats` is present for successful strategy runs, `error` only on failure. The shape is a stable contract.

For strategies, `stats` comes from a deliberately simple **long/flat** backtest over the window: `buy` opens a
full position at the signal price when flat; `sell` or `close` exits when long; no fees, no slippage, no shorting,
stops and targets are ignored. `trades` counts closed round trips, `win_rate` is the percentage of them that made
money (`null` without trades), `net_return_pct` includes an open position marked at the last close, and
`max_drawdown_pct` is the largest peak-to-trough drop of that marked-to-market equity curve. (The Rust API,
`openwick-backtest`, already takes a fee and slippage configuration for future use.)

## Errors

Compile errors, runtime errors and limit violations come back as `error: {message, line}` (plus `file` in
multi-file projects, see [Projects and multiple files](#projects-and-multiple-files)); the run's plots, hlines
and signals are discarded, its `logs` are kept. Messages contain the script line and never any host path.

| Situation | Message (example) |
|---|---|
| syntax | `Parse error: ...` |
| `load` of a file that is not in the project | `load("x.star"): unknown module (only files of this project can be loaded)` |
| `load` cycle | `Cyclic load: a.star -> b.star -> a.star` |
| undefined name | `` Variable `fsat` not found, did you mean `fast`? `` |
| bad argument | `sma: n must be a whole number between 1 and 5000` |
| step budget | `Script exceeded the step limit (too many loop iterations or function calls)` |
| time budget | `Script exceeded the time limit` |
| heap budget | `Script exceeded the memory limit` |
| recursion | `Too many nested function calls (recursion is not allowed)` |
| nesting | `Script is too deeply nested (expression; max 120)` |

When run through the sandbox supervisor the process-level failures read `Script exceeded its time limit`,
`Script exceeded its memory limit` and `Script was terminated`.

## Limits

| Limit | Value |
|---|---|
| Script size (per file) | 64 KiB |
| Project | 50 files, 256 KiB in total, paths of at most 4 segments |
| Top level of a loaded file | 512 KiB of allocation |
| Input bars | 20,000 |
| Steps ("ticks": one function call or loop iteration) | 10,000,000 |
| Wall-clock time | 2 s (checked every 1000 steps) |
| Interpreter heap (best effort) | 128 MiB |
| Call depth | 50 |
| Syntactic nesting (brackets + chained operators) | 120; blocks 24 |
| `range()` size | 1,000,000 |
| Series window `n` | 1 to 5000 |
| Plots / hlines / signals | 20 / 10 / 5000 |
| Logs | 100 lines x 500 characters |

The numeric limits are the defaults of `openwick_script::Limits`; hosts can tighten them.
