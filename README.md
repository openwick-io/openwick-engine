# openwick-engine

The script language, secure sandbox and backtester behind [Openwick](https://openwick.io), a trading platform.
Apache-2.0.

Creators write **strategies** and **indicators** in [Starlark](https://github.com/bazelbuild/starlark) (Python
syntax). The same engine runs

- on Openwick's servers, inside a hardened worker process, executing untrusted creator code for paying subscribers;
- in the browser via WebAssembly, so anyone can backtest locally in the open-source Openwick app.

| Crate / package | What it is |
|---|---|
| `crates/openwick-script` | the language: Starlark dialect, builtins, resource limits, `run(source, input) -> RunResult` and `run_project(&Project, input)` for multi-file projects. No I/O. |
| `crates/openwick-backtest` | equity curve and statistics (long/flat model; fees and slippage configurable) |
| `crates/openwick-sandbox` | `openwick-runner` (locked-down worker process) and the async `Supervisor` hosts use to drive it |
| `crates/openwick-engine-wasm` | wasm-bindgen bindings: `run`, `compile`, `runProject(filesJson, inputJson)`, `compileProject(filesJson)` (JSON in, JSON out) |
| `packages/engine-js` | npm package `@openwick/engine`: the wasm build, TypeScript types and a tiny loader |
| `examples/*.star` | 24 ready-made strategies and indicators |
| `example-projects/trend-filter` | a three-file project (`main.star` + `lib/*.star`) |

## Language tour

```python
# kind: strategy
fast = ema(close, param("fast", 12))      # lists of floats in, lists of floats out
slow = ema(close, param("slow", 26))
up = crossover(fast, slow)                 # list[bool]; crossover(a, b, i) gives one bool
dn = crossunder(fast, slow)
for i in range(len(close)):
    if up[i]:
        signal(i, "buy", stop=close[i] * 0.97, note="EMA cross up")
    if dn[i]:
        signal(i, "sell", note="EMA cross down")
plot("Fast", fast, color="#4f8cff")
plot("Slow", slow, color="#f5a524")
```

Inputs are the globals `open high low close volume time` (lists of float, `time` = Unix ms), `symbol` and
`interval`. Builtins: `sma ema wma rma rsi stdev highest lowest change roc tr atr vwap obv macd bbands crossover
crossunder add sub mul div nz nan is_nan param`, plus `plot`, `hline`, `signal` and `print`. There is no `while`
and no file, network, clock or randomness. Full reference with examples: [docs/LANGUAGE.md](docs/LANGUAGE.md).

### Projects (several files)

A strategy can be split over up to 50 files (`main.star` is the entry). `load()` takes project-root-relative paths
and can only reach files of the same in-memory project; cycles are errors; every module runs once; all limits are
shared by the whole run; errors name the failing `file`. See
[Projects and multiple files](docs/LANGUAGE.md#projects-and-multiple-files).

```python
# main.star
load("lib/signals.star", "cross_signals", fast="ema_fast")
```

## Quick start

```sh
cargo test --workspace                      # everything: language, sandbox, 24 examples
cargo build --release -p openwick-sandbox   # target/release/openwick-runner
```

### Embedding the language (Rust)

```rust
use openwick_script::{run, test_utils, Kind, RunInput};

let input = RunInput {
    bars: test_utils::synthetic_bars(500).into(),   // or your own Vec<Bar>
    symbol: "BTCUSDT".into(),
    interval: "1h".into(),
    params: serde_json::json!({ "fast": 8 }),
    kind: Kind::Strategy,
};
let result = run(&std::fs::read_to_string("examples/ema_cross.star")?, &input);
println!("{} signals, stats: {:?}", result.signals.len(), result.stats);

// several files: a map of relative path -> source, entry `main.star`
use openwick_script::{run_project, Project};
let project = Project::from_files([
    ("main.star", "load('lib/x.star', 'f')\nplot('f', f(close))"),
    ("lib/x.star", "def f(s):\n    return sma(s, 5)"),
]);
let result = run_project(&project, &input);   // result.error.file names the failing file
```

`run` never panics and never returns host details; every failure is in `result.error`. This is layer 1 only
(see below): **do not run untrusted scripts in your server process with it**.

### Running untrusted code (Rust, Linux)

```rust
use openwick_sandbox::{Job, Supervisor, SupervisorConfig};

let mut cfg = SupervisorConfig::new("/usr/local/bin/openwick-runner");
cfg.max_concurrency = 8;
cfg.timeout = std::time::Duration::from_secs(10);
cfg.memory_limit = 512 * 1024 * 1024;
let supervisor = Supervisor::new(cfg)?;
assert!(supervisor.probe().await?.is_full());       // refuse to serve without full lock-down
let result = supervisor.run(&Job::new(source, input)).await;   // always a RunResult
let result = supervisor.run_project(project, input).await;      // multi-file: job JSON {"files": {...}, "input": ...}
```

### In the browser or Node

```sh
cd packages/engine-js && npm run build   # needs wasm-pack and the wasm32-unknown-unknown target
npm test
```

```js
import { loadEngine } from "@openwick/engine";
const engine = await loadEngine();
const result = engine.run(source, { bars, symbol: "BTCUSDT", interval: "1h", kind: "strategy" });
// several files: { path: source }, entry "main.star"
const r2 = engine.runProject({ "main.star": main, "lib/signals.star": lib }, { bars, kind: "strategy" });
if (r2.error) console.log(r2.error.file, r2.error.line, r2.error.message);
```

## Security model, in short

Security is the first requirement: no creator may run malicious code on our servers. Two independent layers
(details and threat model in [docs/SANDBOX.md](docs/SANDBOX.md), reporting in [SECURITY.md](SECURITY.md)):

1. **A language with no dangerous capabilities.** Starlark has no I/O; `load()` is confined to the in-memory
   project, `while` is removed, we cap
   `range()`, bound syntactic nesting, and enforce a step budget, heap budget, call depth, wall clock and output caps
   inside the interpreter.
2. **An OS-level sandboxed worker process.** `openwick-runner` sets `no_new_privs` and rlimits (address space,
   CPU, files, processes, file size), applies a deny-all **Landlock** ruleset and a **seccomp-bpf** allowlist of about
   ten syscalls (everything else kills the process) before it even reads the job. The `Supervisor` adds a cleared
   environment, empty working directory, timeout kill, concurrency limit and output caps, and maps every crash to a
   generic error.

The interpreter layer cannot bound a single huge native allocation or native recursion over runtime data;
the process layer exists for exactly that. The Linux sandbox is mandatory for servers: off Linux the runner refuses
to run without `--insecure-dev`.

## Layout, contributing, license

See [CONTRIBUTING.md](CONTRIBUTING.md). Licensed under the [Apache License 2.0](LICENSE).
