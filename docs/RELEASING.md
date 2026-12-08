# Releasing

Releases are cut by pushing a tag `vX.Y.Z`. The [release workflow](../.github/workflows/release.yml) then creates a
GitHub Release whose notes are the matching section of [CHANGELOG.md](../CHANGELOG.md). It uses only the built-in
`GITHUB_TOKEN`.

1. Bump the version in `Cargo.toml` (`[workspace.package] version`) and in `packages/engine-js/package.json`, and
   update the `version = "..."` requirement of the path dependencies on `openwick-script` and `openwick-backtest`
   (`grep -rn 'path = "../openwick' crates`).
2. Run `cargo build --workspace` so `Cargo.lock` is updated.
3. In `CHANGELOG.md`, rename `## [Unreleased]` content into a new `## [X.Y.Z] - YYYY-MM-DD` section, add a fresh empty
   `## [Unreleased]` above it, and update the compare links at the bottom.
4. Check everything: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`.
5. Commit (`Release X.Y.Z`), push to `main`, then tag and push the tag:

   ```sh
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin vX.Y.Z
   ```

The workflow fails if the tag does not match the version in `Cargo.toml` or if `CHANGELOG.md` has no section for it.
A tag containing a hyphen (for example `v0.2.0-rc.1`) is published as a pre-release; its changelog heading must match
the version exactly (`## [0.2.0-rc.1]`).
