# Security policy

## Reporting a vulnerability

Please report vulnerabilities **privately** to **security@openwick.io**. Do not open public issues or pull requests
for security problems. Include what you found, a minimal script or job that reproduces it, the commit or version, and
your kernel and architecture if it concerns the sandbox. We acknowledge reports within three working days and
coordinate disclosure with you; we credit reporters who want to be credited.

## Scope and threat model

This repository exists to run **untrusted creator scripts** safely, so the following are in scope and are treated as
high severity:

- any way for a script to read or write files, open network connections, spawn processes, load native code or read
  the environment of the host, on the server (`openwick-runner`) or through the Rust API (`openwick-script`);
- any way to defeat a layer of the sandbox: Landlock rules, the seccomp allowlist, rlimits, the supervisor's caps and
  timeouts, the runner's lock-down ordering;
- a script that crashes, hangs or exhausts a **supervisor** (not just its own runner process);
- any way for `load()` to reach anything other than a file of the in-memory project, or for a multi-file project to
  exceed the limits a single script has (budgets are shared by the whole run);
- leaking host details (paths, internals) through `RunResult.error`;
- a change in `RunResult` JSON or limits that weakens the above.

Known and documented limits (not vulnerabilities by themselves; they are why layer 2 exists): the interpreter cannot
bound a single huge native allocation or native recursion over runtime data depth. A script reaching those only
ever kills its own sandboxed runner process. Reports of *new* classes, or of a way to make the process layer fail
to contain them, are welcome.

Out of scope: vulnerabilities in your own deployment that does not use `openwick-runner`, kernel bugs outside the
syscalls we allow (report those upstream), side channels between jobs, volumetric denial of service.

The full threat model and every layer is described in [docs/SANDBOX.md](docs/SANDBOX.md).

## Supported versions

Only the latest release and `main` receive security fixes while the project is pre-1.0.
