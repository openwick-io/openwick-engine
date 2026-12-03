//! Process self-lock-down (Linux). Applied by `openwick-runner` *before* it reads the job, in this order:
//!
//! 1. `PR_SET_NO_NEW_PRIVS`, then resource limits (`RLIMIT_AS`, `RLIMIT_CPU`, `RLIMIT_NOFILE`, `RLIMIT_NPROC`,
//!    `RLIMIT_FSIZE`, `RLIMIT_CORE`, `RLIMIT_STACK`) and closing every inherited file descriptor above 2.
//! 2. Landlock: handle every filesystem (and, where the kernel knows them, network and scoping) access right and
//!    grant none, so the process can touch no path, connect/bind no socket, signal no foreign process.
//!    Best effort across kernel ABIs; the achieved level is reported.
//! 3. seccomp-bpf: a syscall allowlist ([`ALLOWED_SYSCALLS`]); any other syscall kills the whole process
//!    (`SECCOMP_RET_KILL_PROCESS`). Installed last, so everything above can still run.
//!
//! The runner is single-threaded: `clone`/`fork`/`vfork`/`execve` are simply not on the list.
use std::io;

pub use crate::config::{Layers, LockdownConfig, LockdownReport};

#[derive(Debug)]
pub struct LockdownError(pub String);

impl std::fmt::Display for LockdownError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LockdownError {}

fn err(what: &str, e: impl std::fmt::Display) -> LockdownError {
    LockdownError(format!("{what}: {e}"))
}

/// Names of the syscalls the locked-down runner may make (see [`filter`] for argument restrictions).
/// Everything else terminates the process.
pub const ALLOWED_SYSCALLS: &[&str] = &[
    "read (fd 0 only)",
    "write (fd 1 and 2 only)",
    "brk",
    "mmap (without PROT_EXEC)",
    "munmap",
    "mremap",
    "mprotect (without PROT_EXEC)",
    "madvise",
    "futex",
    "clock_gettime",
    "getrandom",
    "sigaltstack",
    "rt_sigreturn",
    "rt_sigprocmask",
    "exit",
    "exit_group",
];

fn setrlimit(resource: libc::__rlimit_resource_t, soft: u64, hard: u64) -> io::Result<()> {
    let lim = libc::rlimit {
        rlim_cur: soft as libc::rlim_t,
        rlim_max: hard as libc::rlim_t,
    };
    // SAFETY: plain syscall with a valid pointer.
    if unsafe { libc::setrlimit(resource, &lim) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Closes every file descriptor above 2 (inherited from the host).
fn close_inherited_fds() {
    // SAFETY: closes fds we do not use.
    let r = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
    if r != 0 {
        for fd in 3..1024 {
            unsafe { libc::close(fd) };
        }
    }
}

fn apply_rlimits(cfg: &LockdownConfig) -> Result<(), LockdownError> {
    let s = |r, soft, hard, what: &str| setrlimit(r, soft, hard).map_err(|e| err(what, e));
    s(libc::RLIMIT_CORE, 0, 0, "RLIMIT_CORE")?;
    s(
        libc::RLIMIT_AS,
        cfg.memory_bytes,
        cfg.memory_bytes,
        "RLIMIT_AS",
    )?;
    // SIGXCPU at the soft limit (default action: terminate), SIGKILL at the hard one.
    s(
        libc::RLIMIT_CPU,
        cfg.cpu_secs,
        cfg.cpu_secs + 1,
        "RLIMIT_CPU",
    )?;
    s(libc::RLIMIT_FSIZE, 0, 0, "RLIMIT_FSIZE")?;
    s(
        libc::RLIMIT_STACK,
        cfg.stack_bytes,
        cfg.stack_bytes,
        "RLIMIT_STACK",
    )?;
    s(libc::RLIMIT_NOFILE, cfg.nofile, cfg.nofile, "RLIMIT_NOFILE")?;
    s(libc::RLIMIT_NPROC, 0, 0, "RLIMIT_NPROC")?;
    Ok(())
}

fn set_no_new_privs() -> Result<(), LockdownError> {
    // SAFETY: prctl with constant arguments.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } == 0 {
        Ok(())
    } else {
        Err(err("PR_SET_NO_NEW_PRIVS", io::Error::last_os_error()))
    }
}

fn apply_landlock(report: &mut LockdownReport) -> Result<(), LockdownError> {
    use landlock::{Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetStatus, Scope, ABI};
    let abi = ABI::V6;
    let status = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .and_then(|r| r.handle_access(AccessNet::from_all(abi)))
        .and_then(|r| r.scope(Scope::from_all(abi)))
        .and_then(|r| r.create())
        .and_then(|r| r.restrict_self())
        .map_err(|e| err("landlock", e))?;
    report.landlock = match status.ruleset {
        RulesetStatus::FullyEnforced => "FullyEnforced",
        RulesetStatus::PartiallyEnforced => "PartiallyEnforced",
        RulesetStatus::NotEnforced => "NotEnforced",
    }
    .to_string();
    report.landlock_abi = landlock_abi();
    Ok(())
}

/// Landlock ABI version offered by the running kernel (0 if none).
pub fn landlock_abi() -> u32 {
    // landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)
    const VERSION_FLAG: libc::c_ulong = 1;
    // SAFETY: documented way to query the ABI version.
    let v = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            VERSION_FLAG,
        )
    };
    if v < 0 {
        0
    } else {
        v as u32
    }
}

/// The seccomp-bpf program (allowlist; mismatch kills the process).
pub fn filter() -> Result<seccompiler::BpfProgram, LockdownError> {
    use seccompiler::{
        SeccompAction, SeccompCmpArgLen as Len, SeccompCmpOp as Op, SeccompCondition as Cond,
        SeccompFilter, SeccompRule,
    };
    use std::collections::BTreeMap;
    let rule = |conds: Vec<Cond>| SeccompRule::new(conds).map_err(|e| err("seccomp rule", e));
    let eq =
        |arg: u8, v: u64| Cond::new(arg, Len::Dword, Op::Eq, v).map_err(|e| err("seccomp cond", e));
    let no_exec = |arg: u8| {
        Cond::new(arg, Len::Dword, Op::MaskedEq(libc::PROT_EXEC as u64), 0)
            .map_err(|e| err("seccomp cond", e))
    };
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    let mut allow = |nr: libc::c_long, r: Vec<SeccompRule>| {
        rules.insert(nr, r);
    };
    // stdin/stdout/stderr only
    allow(libc::SYS_read, vec![rule(vec![eq(0, 0)?])?]);
    allow(
        libc::SYS_write,
        vec![rule(vec![eq(0, 1)?])?, rule(vec![eq(0, 2)?])?],
    );
    // memory management; never executable
    allow(libc::SYS_brk, vec![]);
    allow(libc::SYS_mmap, vec![rule(vec![no_exec(2)?])?]);
    allow(libc::SYS_mprotect, vec![rule(vec![no_exec(2)?])?]);
    allow(libc::SYS_munmap, vec![]);
    allow(libc::SYS_mremap, vec![]);
    allow(libc::SYS_madvise, vec![]);
    // runtime plumbing
    allow(libc::SYS_futex, vec![]);
    allow(libc::SYS_clock_gettime, vec![]);
    allow(libc::SYS_getrandom, vec![]);
    allow(libc::SYS_sigaltstack, vec![]);
    allow(libc::SYS_rt_sigreturn, vec![]);
    allow(libc::SYS_rt_sigprocmask, vec![]);
    allow(libc::SYS_exit, vec![]);
    allow(libc::SYS_exit_group, vec![]);

    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|e| err("seccomp arch", format!("{e:?}")))?;
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        arch,
    )
    .map_err(|e| err("seccomp filter", e))?;
    filter
        .try_into()
        .map_err(|e| err("seccomp compile", format!("{e:?}")))
}

/// Applies the configured layers. Returns what was enforced; fails (leaving the process to exit) if a requested
/// layer cannot be installed.
pub fn apply(cfg: &LockdownConfig) -> Result<LockdownReport, LockdownError> {
    let mut report = LockdownReport {
        landlock: "Off".into(),
        landlock_abi: landlock_abi(),
        ..Default::default()
    };
    close_inherited_fds();
    set_no_new_privs()?;
    report.no_new_privs = true;
    if cfg.layers.rlimits {
        apply_rlimits(cfg)?;
        report.rlimits = true;
    }
    if cfg.layers.landlock {
        apply_landlock(&mut report)?;
        if cfg.require_landlock && report.landlock != "FullyEnforced" {
            return Err(LockdownError(format!(
                "Landlock is {} (kernel ABI {}), but full enforcement was required",
                report.landlock, report.landlock_abi
            )));
        }
    }
    if cfg.layers.seccomp {
        let program = filter()?;
        seccompiler::apply_filter(&program).map_err(|e| err("seccomp apply", e))?;
        report.seccomp = true;
    }
    Ok(report)
}
