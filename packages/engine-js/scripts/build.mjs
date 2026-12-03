// Builds the wasm package with a size-optimised profile (measured: opt-level "z" beats "s"; see docs).
// panic=abort is what wasm32-unknown-unknown does anyway (unwinding is unsupported there), so error reporting
// is unaffected: script errors are values, never panics. wasm-opt -Oz is configured in the crate's Cargo.toml.
import { spawnSync } from "node:child_process";
import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const env = {
  ...process.env,
  CARGO_PROFILE_RELEASE_OPT_LEVEL: "z",
  CARGO_PROFILE_RELEASE_PANIC: "abort",
  CARGO_PROFILE_RELEASE_STRIP: "true",
  CARGO_PROFILE_RELEASE_LTO: "true",
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS: "1",
};
const r = spawnSync(
  "wasm-pack",
  ["build", "../../crates/openwick-engine-wasm", "--release", "--target", "web", "--out-dir", "../../packages/engine-js/wasm", "--out-name", "openwick_engine"],
  { cwd: root, env, stdio: "inherit" },
);
if (r.status !== 0) process.exit(r.status ?? 1);
for (const f of ["wasm/.gitignore", "wasm/package.json"]) rmSync(new URL(`../${f}`, import.meta.url), { force: true });
