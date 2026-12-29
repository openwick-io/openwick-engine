# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- README: how AI agents use the engine through Openwick (MCP).
- `CHANGELOG.md`, a tag-triggered release workflow and `docs/RELEASING.md`.

### Changed

- Documentation: new README, `docs/ARCHITECTURE.md` and `docs/EMBEDDING.md`; the example project moved from
  `example-projects/trend-filter` to `examples/projects/trend-filter`.

## [0.1.0] - 2026-12-08

The first release of the Openwick script engine: a sandboxed Starlark dialect for indicators and strategies, with a
backtester, a hardened worker process for native use, and a wasm build with an npm package for the browser. It is the
engine that runs scripts inside the Openwick app and on openwick.io. Scripts get no imports, files, network or system
access, and every run has time, memory and output limits.

### Added

- `openwick-script`: a sandboxed Starlark dialect for strategies and indicators, with builtins for technical
  analysis, `plot`, `hline`, `signal` and `param`, configurable resource limits (steps, heap, call depth, wall clock,
  output caps), and 24 example scripts in `examples/`.
- Multi-file projects: `load()` is confined to the in-memory project, and errors name the failing file.
- `openwick-backtest`: long/flat equity curve and statistics with a cost-model configuration.
- `openwick-backtest`: an event-driven simulator (shorts, sizing, leverage, liquidation, funding, intrabar rules),
  a metrics module (daily Sharpe and Sortino, Calmar, drawdowns, costs, monthly returns), out-of-sample split, grid
  sweep and seeded Monte Carlo, and a contract `Report` with a run manifest. Dependency-free SHA-256 and canonical
  JSON are used for the manifest hashes. Golden tests use hand-computed expectations.
- `openwick-script`: a `run_report` pipeline (parameter sweep through overrides, out-of-sample, Monte Carlo), with
  a current-thread variant and a wasm entry point.
- `openwick-sandbox`: the hardened `openwick-runner` worker process and an async `Supervisor`.
- `openwick-engine-wasm` and the npm package `@openwick/engine`: wasm-bindgen bindings with TypeScript types and a
  small loader, and a size-optimised wasm build.
- Documentation (`docs/LANGUAGE.md`, `docs/SANDBOX.md`), CI, `CONTRIBUTING.md` and `SECURITY.md`.

### Fixed

- `param()` accepts whole-number floats for integer defaults.
- Step-limit errors report the failing line.
- Concurrent supervisors use a unique private runner working directory.

[Unreleased]: https://github.com/openwick-io/openwick-engine/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/openwick-io/openwick-engine/releases/tag/v0.1.0
