# Sandbox: threat model and layers

Openwick runs code written by strangers on servers that hold paying subscribers' data. This document says what we
defend against, which layer stops what, and what is explicitly *not* guaranteed.

## Threat model

**Attacker:** a creator who can publish any script text (up to 64 KiB per file, 256 KiB in a project of up to 50 files) and choose its behaviour at run time. They
cannot choose the host's configuration, the runner binary or the market data.

**Goals we defend:**

| Goal of the attacker | Stopped by |
|---|---|
| read files (secrets, source of other creators' strategies, `/proc`, `/etc`) | language has no file access; Landlock deny-all; seccomp denies `open*` |
| open network connections / exfiltrate / reach internal services | language has no sockets; Landlock net rules (ABI 4+); seccomp denies `socket`/`connect` |
| spawn processes, load native code | language has no exec; `RLIMIT_NPROC=0`; seccomp denies `fork/clone/execve`; no executable `mmap`/`mprotect` |
| escalate privileges | `PR_SET_NO_NEW_PRIVS`; runner can be run as an unprivileged user |
| exhaust memory | heap budget (layer 1), `RLIMIT_AS` (layer 2), optional cgroup limit |
| burn CPU / hang a worker | step budget and wall clock (layer 1), `RLIMIT_CPU`, supervisor kill timeout (layer 2) |
| fill the disk | `RLIMIT_FSIZE=0`, no writable paths |
| read another job's data | one fresh process per job; nothing is shared; cleared environment, empty cwd |
| make the supervisor misbehave | capped stdout/stderr/job sizes; outcomes mapped to generic messages |
| crash the host service | all of the above run in a child process; crashes become `"Script was terminated"` |

**Not defended (out of scope):** a kernel vulnerability reachable through the allowed syscalls (about ten simple
ones); side channels (timing, speculative execution) between jobs on the same machine; denial of service by sheer
request volume (rate-limit upstream). Use the optional hardening below to shrink these further.

## Layer 1: the language and the interpreter (`openwick-script`)

Starlark was designed for untrusted configuration code: it has no I/O, no clock, no randomness and no global
mutable state by design. On top of that:

- `load()` is confined to the **in-memory project**: a project is a map of validated paths
  (`[a-z0-9_-]+(/[a-z0-9_-]+)*.star`, at most 4 segments, <= 50 files, 64 KiB per file, 256 KiB total) to sources,
  and a `load()` string is only ever used as a key into that map. There is no loader callback, no file system, no
  path resolution or normalisation: `../x`, `/etc/passwd`, `LIB/a.star` or a backslash path are simply "unknown
  module". Cycles are rejected before anything runs. A script can only see the builtins listed in
  `docs/LANGUAGE.md`; `while` does not parse;
- **multi-file runs are not nested**: the `load` graph is resolved and parsed up front (guard, parser and all other
  checks run per file, each file under the same limits), then modules are evaluated one at a time, dependencies
  first, each at most once, so only one interpreter is ever active and the call-depth limit and native stack use of
  a single-file run still hold. Step budget, heap budget and wall clock are **shared by the whole run** (a module
  gets what earlier modules left over; the wall clock is one deadline); outputs go to one collector with the usual
  caps;
- **loaded modules are frozen**, and Starlark's freeze recurses over value depth (a module that builds `x = [x]`
  a million times and then gets frozen would overflow the native stack: measured, it does). The top level of a
  loaded file therefore may allocate at most 512 KiB (`MAX_MODULE_TOPLEVEL_BYTES`), which bounds the depth of any
  frozen value to a few tens of thousands of levels, far below the stack in every host (8 MiB wasm, 16 MiB
  interpreter thread). `main.star` is never frozen and not capped; functions called from `main.star` allocate on its
  heap;
- the global environment is built from the standard Starlark builtins plus ours. No `json`, `struct`,
  `sleep`, `exit`, debugging or reflection helpers are registered;
- **step budget**: the interpreter counts "ticks" (one function call or one loop back-edge) and aborts at 10M;
  checked every 1000 ticks. Comprehensions and `lambda` calls are counted. Straight-line code is bounded by the
  64 KiB source limit. (Starlark 0.14 exposes `Evaluator::set_max_tick_count` rather than a per-statement hook
  (`before_stmt` is crate-private); ticks are the deterministic equivalent.)
- **wall clock**: the same periodic check also polls `Instant::now()` against a 2 s budget;
- **heap budget** (128 MiB, `set_max_heap_size`), best effort: it is checked periodically;
- **call depth** 50 (`set_max_callstack_size`); Starlark recursion is therefore bounded, not forbidden;
- the garbage collector is disabled (`Evaluator::disable_gc`): its traversal recurses over value depth and a
  script building a 100,000-deep nested list would overflow the native stack. The heap budget bounds garbage;
- **structural guard** (`guard.rs`): before parsing, a linear scan bounds bracket nesting, chains of operators
  and indentation depth. Without it `x = ((((...` or `1+1+1+...` (both fit in 64 KiB) overflow the stack of the
  recursive parser/compiler;
- `range()` is replaced by a version that refuses more than 1,000,000 items (`list(range(2**31-1))` would
  otherwise allocate 16 GB);
- source <= 64 KiB, bars <= 20,000, outputs capped (20 plots, 10 hlines, 5000 signals, 100 log lines of 500 chars);
  plot colors must be hex colors; names and notes are truncated;
- the interpreter runs on a dedicated thread with a 16 MiB stack (native) and every public entry point is wrapped
  in `catch_unwind`; errors carry a line number and, for multi-file projects, the project-relative path of the file (a validated
  `[a-z0-9_-/]` path chosen by the creator), never a host path.

### Known limits of layer 1

Starlark's own documentation says it "should not be considered secure against truly malicious code" for resource
use. Concretely, this layer cannot bound:

1. a **single native allocation**: `"a" * 1000000000` or `[0] * 200000000` allocates before any budget check;
2. **native recursion over runtime data depth**: a script that builds `x = [x]` a million times and then calls
   `str(x)` recurses natively;
3. a single native operation that is slow but allocation-free.

These are not mitigated in-process by design; they are exactly what layer 2 is for, and each has a test there
(memory bombs are killed by `RLIMIT_AS` and reported as `"Script exceeded its memory limit"`; crashes are
contained and reported as `"Script was terminated"`). **Never run untrusted scripts on a server without the
sandboxed runner.** In the browser the same limits protect the user's own tab only.

## Layer 2: the worker process (`openwick-sandbox`)

`openwick-runner` reads ONE job (length-prefixed JSON, at most 8 MiB) from stdin, runs it, writes the `RunResult`
JSON to stdout and exits. It locks itself down **before** it reads or parses the job:
The job is `{"source": "...", "input": {...}}` for a single script or `{"files": {"main.star": "...", ...},
"input": {...}}` for a multi-file project. When `files` is present `source` is ignored (it may be omitted): the
runner never tries to reconcile the two. The project is validated and `load()` resolved **inside the runner, after
lock-down**, from the job's in-memory map; the locked-down runner has no way to read any other file anyway
(Landlock denies all, seccomp denies `open*`).

1. close every inherited file descriptor above 2; `prctl(PR_SET_NO_NEW_PRIVS)`; resource limits:

   | Limit | Value |
   |---|---|
   | `RLIMIT_AS` | `memory_limit` (default 512 MiB) |
   | `RLIMIT_CPU` | `cpu_limit_secs` (default 5; `SIGXCPU` at the soft limit, `SIGKILL` one second later) |
   | `RLIMIT_NOFILE` | 8 |
   | `RLIMIT_NPROC` | 0 |
   | `RLIMIT_FSIZE` | 0 |
   | `RLIMIT_CORE` | 0 |
   | `RLIMIT_STACK` | 64 MiB (the interpreter runs on the main thread: a thread cannot be created after lock-down) |

2. **Landlock** (`landlock` crate, targeting ABI 6 and degrading best-effort): every filesystem access right, the
   TCP bind/connect rights (ABI 4+) and the abstract-unix-socket / signal scopes (ABI 6+) are *handled* and none is
   granted. The achieved level (`FullyEnforced`, `PartiallyEnforced`, `NotEnforced`) and the kernel ABI are
   printed on stderr and returned by `Supervisor::probe()`; `require_landlock` makes the runner refuse to start
   unless enforcement is full.
3. **seccomp-bpf** (`seccompiler`), installed last, default action `SECCOMP_RET_KILL_PROCESS` (the process dies with
   `SIGSYS`):

   | Syscall | Restriction | Seen in a real run? |
   |---|---|---|
   | `read` | fd 0 only | yes |
   | `write` | fd 1 and 2 only | yes |
   | `brk` | | yes |
   | `mmap` | `prot` must not contain `PROT_EXEC` | yes |
   | `munmap` | | yes |
   | `mremap` | | yes |
   | `mprotect` | `prot` must not contain `PROT_EXEC` | no (allocator safety) |
   | `madvise` | | no (allocator safety) |
   | `futex` | | no (std synchronisation safety) |
   | `clock_gettime` | | no (normally the vDSO; syscall fallback) |
   | `getrandom` | | yes (hash-map seeding) |
   | `sigaltstack` | | yes (runtime teardown) |
   | `rt_sigreturn`, `rt_sigprocmask` | | no (signal handling safety) |
   | `exit`, `exit_group` | | yes |

   The "seen" column comes from `strace -f` over all 24 example scripts on 20,000 bars; the other entries are the
   few extra calls the allocator and standard library may make on other libc versions. Everything else, notably
   `open/openat`, `socket`, `connect`, `execve`, `fork/vfork/clone/clone3`, `ptrace`, `kill`, `mount`, `bpf`,
   `io_uring_*`, is not on the list. The runner is single-threaded, so `clone` is denied too.

The runner also swaps the global allocator for one that exits with code 75 when an allocation fails (`RLIMIT_AS`),
so the supervisor can tell "out of memory" from other crashes.

On non-Linux platforms the runner **refuses to run** unless started with `--insecure-dev` (development only; no
sandbox at all). `--insecure-dev` has no effect on Linux.

### The supervisor

`Supervisor::run(&Job) -> RunResult` spawns the runner with a **cleared environment**, an **empty working
directory** (a private temporary directory), piped stdin/stdout/stderr and `kill_on_drop`; limits concurrency with a
semaphore; caps the job (8 MiB), stdout (16 MiB) and stderr (8 KiB kept); enforces the wall-clock `timeout` by
killing the runner; and maps every outcome to a `RunResult`:

| Outcome | `error.message` |
|---|---|
| runner exited 0 with a result | the result, untouched |
| wall timeout, or `SIGXCPU` | `Script exceeded its time limit` |
| exit code 75 (allocation failed) | `Script exceeded its memory limit` |
| stdout over the cap | `Script output was too large` |
| any other signal or exit code (seccomp kill, crash, malformed output) | `Script was terminated` |
| could not spawn / job too large | `Script could not be run` |

Details (exit codes, stderr, the lock-down report) are available from `Supervisor::run_raw` for logging and
monitoring but are never put into a `RunResult`.

## Optional hardening for production

These are cheap and independent of the code in this repository:

- **Run the runner as its own unprivileged user** (not the web service's user): `sudo -u openwick-runner` or
  systemd `User=`. `RLIMIT_NPROC` is per user, and a separate user makes ptrace/signal attacks on the host
  impossible even if every other layer failed.
- **Network namespace without interfaces**: run the *supervisor's host* container with `--network none` (Docker),
  or wrap the runner in `unshare --net`/`ip netns exec`, or systemd `PrivateNetwork=yes` and `IPAddressDeny=any`.
  (Unprivileged user namespaces may be disabled on your hosts; Docker/systemd do not need them for the service.)
- **cgroups v2**: `MemoryMax=`, `MemorySwapMax=0`, `TasksMax=` and `CPUQuota=` on the unit that hosts the
  runners; `memory.oom.group=1` so the kernel kills the whole group. `RLIMIT_AS` limits address space, cgroups limit
  resident memory.
- **Read-only root filesystem** and no secrets in the runner's container: `docker run --read-only --cap-drop ALL
  --security-opt no-new-privileges --pids-limit 64 --memory 1g --cpus 2`.
- **Verify on start-up**: call `Supervisor::probe()` and refuse to serve unless `report.is_full()`.
- Build the runner **without** the `sandbox-selftest` feature (a normal `cargo build --release` never enables it).
- Keep the kernel and `cargo audit` current.

## What the tests prove

`cargo test --workspace` runs these against the real binary (the runner under test is built with the test-only
`sandbox-selftest` feature through a self dev-dependency; the release runner does not contain it):

| Test | Proves |
|---|---|
| `lockdown_is_fully_active` | all layers report active (`FullyEnforced`, seccomp, rlimits, no_new_privs) |
| `normal_jobs_succeed_after_lockdown_and_match_in_process_results` | the allowlist is sufficient: all 24 examples on 2000 bars give results identical to an in-process run |
| `forbidden_operations_kill_the_process` | after full lock-down `open`, `creat`, `socket`, `connect`, `fork`, `execve`, `ptrace`, executable `mmap`, `kill`, `write(fd 3)` each end in `SIGSYS`, and nothing gets written |
| `landlock_alone_denies_filesystem_access` / `..._network_connect...` | with seccomp off, the kernel still refuses `open` (EACCES) and `connect` (EACCES): Landlock works independently, and the same `open` succeeds without it |
| `seccomp_alone_kills_forbidden_syscalls` | with Landlock off, seccomp alone kills |
| `rlimits_alone_block_process_creation` | `RLIMIT_NPROC=0` makes `fork` fail with EAGAIN |
| `environment_is_cleared_and_cwd_is_empty` | zero environment variables, empty working directory |
| `multi_file_projects_run_under_full_lockdown_...`, `project_errors_name_the_file...`, `job_files_win_over_source...` | a 3-file project runs under full lock-down with results identical to in-process; escape paths are "unknown module"; `files` beats `source`; invalid projects are refused in the runner |
| `host_file_descriptors_are_not_inherited` | an inheritable host fd is closed in the runner |
| `wall_clock_timeout_kills_the_runner` | the supervisor kills a runner that outlives the timeout |
| `cpu_limit_stops_a_cpu_hog...` | `RLIMIT_CPU` ends the process with `SIGXCPU` |
| `memory_bombs_hit_rlimit_as...` | string/list bombs exit with code 75 and are reported as a memory limit error |
| `crashes_are_contained...` | `SIGSEGV` and `abort` are reported as `Script was terminated`; the supervisor keeps working |
| `concurrency_limit_is_respected` | at most `max_concurrency` runners alive at once |
| `output_size_is_capped`, `oversized_jobs...`, `malformed_jobs...`, `missing_runner...` | size caps and clean failures without leaks |

Layer 1 is covered by `crates/openwick-script/tests/language.rs` (escapes, bombs, nesting, budgets).
