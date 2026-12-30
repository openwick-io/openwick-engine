# Contributing

Thanks for helping. Security-sensitive project: please read [SECURITY.md](SECURITY.md) before touching anything in
`openwick-script`'s limits or `openwick-sandbox`.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace        # includes the Linux sandbox tests (needs a kernel with seccomp; Landlock recommended)
cargo audit
```

WebAssembly package (needs `rustup target add wasm32-unknown-unknown` and `wasm-pack`):

```sh
cd packages/engine-js && npm run build && npm test
```

Sandbox tests spawn the real `openwick-runner`. The runner used by the tests is built with the **test-only**
feature `sandbox-selftest`; never enable it in a release build.

## Guidelines

- Every builtin: validate arguments with clear messages, O(n) native code, a test with hand-computed values, an entry
  in `docs/LANGUAGE.md` (signature and example).
- A new capability for scripts is a security decision: describe the threat in the PR and add a test in
  `crates/openwick-script/tests/language.rs`.
- Never widen the seccomp allowlist without an `strace` showing the syscall is needed and a note in
  `docs/SANDBOX.md`.
- The `RunResult` JSON shape is a public contract; changes must be additive.
- Examples live in `examples/*.star`; the first line is `# kind: strategy` or `# kind: indicator`. Strategies must
  emit signals and indicators must plot on the synthetic bars (`openwick_script::test_utils`).
- Commit messages: imperative, with a short body explaining why.

By opening a pull request you agree that:

- you wrote the contribution yourself, or have the right to submit it,
- it is licensed under the [GNU AGPL, version 3 only](LICENSE),
- Elias Gottsbacher, the owner of Openwick, may also use it and license it to others under different terms, including
  commercial ones. This right is worldwide, free of charge, permanent and covers copyright and your patents that the
  contribution uses.

You keep the copyright to your work.
