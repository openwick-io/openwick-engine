# Embedding the engine

How to run Openwick scripts from Rust, from a hardened worker process, and from JavaScript. The language itself is
documented in [LANGUAGE.md](LANGUAGE.md); the security layers in [SANDBOX.md](SANDBOX.md).

## Rust: `openwick-script`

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

`run` never panics and never returns host details; every failure is in `result.error`. This is layer 1 only (see
[SANDBOX.md](SANDBOX.md)): **do not run untrusted scripts in your server process with it**.

## Rust: running untrusted code (`openwick-sandbox`, Linux)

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

Build the runner with `cargo build --release -p openwick-sandbox`; the binary is `target/release/openwick-runner`.
Off Linux the runner refuses to run without `--insecure-dev`.

## JavaScript: `@openwick/engine`

The package wraps the WebAssembly build (`crates/openwick-engine-wasm`). Build and test it with:

```sh
cd packages/engine-js
npm run build   # needs wasm-pack and the wasm32-unknown-unknown target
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

The wasm bindings exchange JSON strings: `run`, `compile`, `runProject`, `compileProject`, `runReport` and `version`.
