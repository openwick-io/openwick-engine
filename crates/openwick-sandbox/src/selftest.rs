//! TEST ONLY (feature `sandbox-selftest`). After lock-down the runner can be told to attempt one forbidden
//! operation. A surviving attempt prints `denied errno=N` (or `allowed`) on stdout and exits 0; with the seccomp
//! layer active the process is killed by `SIGSYS` before it gets that far.
use std::ffi::CString;

fn report(outcome: &str, errno: i32) -> i32 {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{outcome} errno={errno}");
    let _ = std::io::stdout().flush();
    0
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

pub fn run(name: &str) -> i32 {
    // SAFETY: deliberately issuing forbidden syscalls to prove they are blocked.
    unsafe {
        match name {
            "open_passwd" => {
                let p = CString::new("/etc/passwd").unwrap();
                let fd = libc::open(p.as_ptr(), libc::O_RDONLY);
                if fd >= 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "create_file" => {
                let p = CString::new("/tmp/openwick-selftest-should-not-exist").unwrap();
                let fd = libc::open(p.as_ptr(), libc::O_WRONLY | libc::O_CREAT, 0o600);
                if fd >= 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "socket" => {
                let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
                if fd >= 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "fork" => {
                let pid = libc::fork();
                if pid == 0 {
                    libc::_exit(0);
                }
                if pid > 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "execve" => {
                let p = CString::new("/bin/true").unwrap();
                let argv = [p.as_ptr(), std::ptr::null()];
                let envp = [std::ptr::null()];
                libc::execve(p.as_ptr(), argv.as_ptr(), envp.as_ptr());
                report("denied", errno())
            }
            "ptrace" => {
                let r = libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0);
                if r == 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "mmap_exec" => {
                let p = libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                if p != libc::MAP_FAILED {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "kill_parent" => {
                let r = libc::kill(libc::getppid(), 0);
                if r == 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "write_fd3" => {
                let r = libc::write(3, b"x".as_ptr().cast(), 1);
                if r >= 0 {
                    report("allowed", 0)
                } else {
                    report("denied", errno())
                }
            }
            "connect" => {
                let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
                if fd < 0 {
                    return report("denied", errno());
                }
                let addr = libc::sockaddr_in {
                    sin_family: libc::AF_INET as u16,
                    sin_port: 9u16.to_be(),
                    sin_addr: libc::in_addr {
                        s_addr: u32::from_be_bytes([127, 0, 0, 1]).to_be(),
                    },
                    sin_zero: [0; 8],
                };
                let r = libc::connect(
                    fd,
                    (&addr as *const libc::sockaddr_in).cast(),
                    std::mem::size_of::<libc::sockaddr_in>() as u32,
                );
                // ECONNREFUSED means the connect was attempted (nothing listens on port 9): not blocked.
                if r == 0 || errno() == libc::ECONNREFUSED {
                    report("allowed", errno())
                } else {
                    report("denied", errno())
                }
            }
            "segv" => {
                std::ptr::write_volatile(std::ptr::null_mut::<u8>(), 1);
                report("allowed", 0)
            }
            "abort" => libc::abort(),
            "env" => {
                let n = std::env::vars_os().count() as i32;
                report("env", n)
            }
            "cwd_entries" => {
                let n = std::fs::read_dir(".")
                    .map(|d| d.count() as i32)
                    .unwrap_or(-1);
                report("cwd", n)
            }
            "noop" => report("allowed", 0),
            _ => crate::protocol::EXIT_SETUP,
        }
    }
}
