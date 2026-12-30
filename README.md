<div align="center">

# Openwick Engine

**A sandboxed Starlark scripting language and backtester for trading strategies and indicators.**<br>
One Rust codebase that runs on servers inside a hardened worker process and in the browser through WebAssembly.

[![CI](https://github.com/openwick-io/openwick-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/openwick-io/openwick-engine/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/openwick-io/openwick-engine?display_name=tag&sort=semver)](https://github.com/openwick-io/openwick-engine/releases/latest)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)

</div>

The engine behind [Openwick](https://openwick.io). Creators write **strategies** and **indicators** in
[Starlark](https://github.com/bazelbuild/starlark) (Python syntax). The engine runs them over a window of bars,
collects plots, signals and statistics, and can backtest the resulting signals. Because scripts are untrusted code,
security is the first requirement: the language has no I/O, and a Linux worker process adds a second, OS-level layer.

## Features

- **A small, deterministic language.** Starlark with technical-analysis builtins (`sma`, `ema`, `rsi`, `atr`, `macd`,
  `bbands`, `crossover` and more), `param()` for tunable inputs, and `plot`, `hline` and `signal` for output. There is
  no `while`, file, network, clock or randomness.
- **Multi-file projects.** Up to 50 files with `load()`, confined to the in-memory project; errors name the failing
  file.
- **Resource limits.** Step budget, heap budget, call depth, wall clock, nesting and output caps, shared by the whole
  run.
- **Two-layer sandbox.** Interpreter limits plus a worker process with `no_new_privs`, rlimits, a deny-all Landlock
  ruleset and a seccomp allowlist, driven by an async `Supervisor`.
- **Backtester.** Long/flat statistics with configurable fees and slippage, and an event-driven simulator with
  shorts, sizing, leverage, liquidation and funding, metrics, out-of-sample split, parameter sweep and seeded Monte
  Carlo, with a hashed run manifest.
- **Made for AI agents, through Openwick.** Agents write, fix and backtest scripts for this engine over MCP. See
  [Use it from an AI agent](#use-it-from-an-ai-agent).
- **Runs in the browser.** wasm-bindgen bindings and the npm package `@openwick/engine` with TypeScript types.
- **24 example scripts** and a three-file example project.

## Use it from an AI agent

The [Openwick](https://github.com/openwick-io/openwick) desktop app has an MCP server built on this engine. Claude Code,
Codex, Cursor and other MCP clients can use the engine without any code of yours:

| Tool                | What the engine does                                                                       |
| ------------------- | ------------------------------------------------------------------------------------------ |
| `script_reference`  | Gives the agent the [language reference](docs/LANGUAGE.md) and working examples            |
| `check_script`      | Compiles and runs a script or project; errors name the file and the line                   |
| `backtest`          | Tests on real prices with fees, slippage, shorts and leverage                              |
| `optimize_strategy` | Tries up to 2,000 settings, then tests the best one on data the search has not seen        |
| `luck_check`        | Repeats the search on shuffled markets, to show whether a result is probably luck          |

The language suits agents well: it is small, scripts cannot reach files or the network, and the same input always gives
the same result. The sandbox limits hold no matter who wrote the script. Setup:
[Openwick for AI agents](https://github.com/openwick-io/openwick/blob/main/docs/MCP.md).

## Install

The crates are not published to crates.io; use the repository directly. You need a Rust toolchain
(1.82 or newer).

```sh
git clone https://github.com/openwick-io/openwick-engine
cd openwick-engine
cargo build --release -p openwick-sandbox     # produces target/release/openwick-runner
```

As a Rust dependency:

```toml
[dependencies]
openwick-script = { git = "https://github.com/openwick-io/openwick-engine" }
```

The JavaScript package is built from source (needs Node 22, `wasm-pack` and the `wasm32-unknown-unknown` target):

```sh
cd packages/engine-js && npm run build && npm test
```

## Quick start

A strategy script (`examples/ema_cross.star`-style):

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

Run it from Rust:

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
```

Or from JavaScript:

```js
import { loadEngine } from "@openwick/engine";
const engine = await loadEngine();
const result = engine.run(source, { bars, symbol: "BTCUSDT", interval: "1h", kind: "strategy" });
```

`run` never panics and never returns host details; every failure is in `result.error`. It is layer 1 only: **do not
run untrusted scripts in your server process with it**, use `openwick-sandbox`. Multi-file projects, the sandboxed
`Supervisor` and more JavaScript are covered in [docs/EMBEDDING.md](docs/EMBEDDING.md).

## Documentation

| Document | Contents |
|---|---|
| [docs/LANGUAGE.md](docs/LANGUAGE.md) | Language reference: inputs, builtins, outputs, projects, results, errors, limits |
| [docs/EMBEDDING.md](docs/EMBEDDING.md) | Using the engine from Rust, the sandbox supervisor and JavaScript |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Crates, packages and the security model in short |
| [docs/SANDBOX.md](docs/SANDBOX.md) | Full threat model and every sandbox layer |
| [docs/RELEASING.md](docs/RELEASING.md) | How releases are made |

## Repository layout

| Path | Contents |
|---|---|
| `crates/openwick-script` | The language, builtins, limits, `run` and `run_project` |
| `crates/openwick-backtest` | Equity curve, statistics, simulator, metrics, robustness, report |
| `crates/openwick-sandbox` | `openwick-runner` worker process and the async `Supervisor` |
| `crates/openwick-engine-wasm` | wasm-bindgen bindings (JSON in, JSON out) |
| `packages/engine-js` | npm package `@openwick/engine` |
| `examples/` | 24 `.star` strategies and indicators; `examples/projects/trend-filter` is a multi-file project |
| `docs/` | Language reference, architecture, sandbox, embedding, releasing |
| `scripts/` | Release helper scripts |
| `.github/workflows/` | CI and release workflows |

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace        # language, backtester, sandbox (needs seccomp; Landlock recommended), 24 examples
cargo audit
```

WebAssembly package (needs `rustup target add wasm32-unknown-unknown` and `wasm-pack`):

```sh
cd packages/engine-js && npm run build && npm test
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines. Release history is in [CHANGELOG.md](CHANGELOG.md).

## Security

Report vulnerabilities privately to security@openwick.io; see [SECURITY.md](SECURITY.md). The threat model is in
[docs/SANDBOX.md](docs/SANDBOX.md).

## License

Copyright (C) 2026 Elias Gottsbacher. Licensed under the [GNU Affero General Public License, version 3](LICENSE) only.

Scripts you write are yours: running them with this engine does not put them under its license. Everything published before the change to this license stays under Apache-2.0.
