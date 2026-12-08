# Architecture

The engine is the script language, sandbox and backtester behind [Openwick](https://openwick.io). The same code runs
on servers, inside a hardened worker process, and in the browser via WebAssembly.

## Crates and packages

| Crate / package | What it is |
|---|---|
| `crates/openwick-script` | The language: Starlark dialect, builtins, resource limits, `run(source, input) -> RunResult` and `run_project(&Project, input)` for multi-file projects. No I/O. |
| `crates/openwick-backtest` | Backtesting: equity curve and statistics (long/flat model with configurable fees and slippage), an event-driven simulator, metrics, out-of-sample split, parameter sweep, seeded Monte Carlo, and report assembly with a hashed run manifest. |
| `crates/openwick-sandbox` | `openwick-runner` (locked-down worker process) and the async `Supervisor` hosts use to drive it. |
| `crates/openwick-engine-wasm` | wasm-bindgen bindings: `run`, `compile`, `runProject(filesJson, inputJson)`, `compileProject(filesJson)`, `runReport` (JSON in, JSON out). |
| `packages/engine-js` | npm package `@openwick/engine`: the wasm build, TypeScript types and a small loader. |
| `examples/*.star` | 24 ready-made strategies and indicators. |
| `examples/projects/trend-filter` | A three-file project (`main.star` + `lib/*.star`). |

## Security model, in short

Security is the first requirement: no creator may run malicious code on the servers. Two independent layers (details
and threat model in [SANDBOX.md](SANDBOX.md), reporting in [../SECURITY.md](../SECURITY.md)):

1. **A language with no dangerous capabilities.** Starlark has no I/O; `load()` is confined to the in-memory project,
   `while` is removed, `range()` is capped, syntactic nesting is bounded, and a step budget, heap budget, call depth,
   wall clock and output caps are enforced inside the interpreter.
2. **An OS-level sandboxed worker process.** `openwick-runner` sets `no_new_privs` and rlimits (address space, CPU,
   files, processes, file size), applies a deny-all **Landlock** ruleset and a **seccomp-bpf** allowlist of about ten
   syscalls (everything else kills the process) before it reads the job. The `Supervisor` adds a cleared environment,
   empty working directory, timeout kill, concurrency limit and output caps, and maps every crash to a generic error.

The interpreter layer cannot bound a single huge native allocation or native recursion over runtime data; the process
layer exists for exactly that. The Linux sandbox is mandatory for servers: off Linux the runner refuses to run without
`--insecure-dev`.
