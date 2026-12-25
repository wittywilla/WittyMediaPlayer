//! Linux and macOS: resource limits set in the forked child, plus, on Linux, a seccomp filter that denies
//! `socket()`; on macOS, a memory watchdog and a sandbox profile the child applies to itself.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{Exit, Limits, words_from_stderr};

/// macOS applies its sandbox from inside the child, so the parent waits for the child to say it did.
pub(crate) const NEEDS_HANDSHAKE: bool = cfg!(target_os = "macos");

pub(crate) struct Spawned {
    pub process: Process,
    pub stdin: File,
    pub stdout: File,
    pub stderr: File,
}

struct Shared {
    child: Mutex<std::process::Child>,
    status: Mutex<Option<ExitStatus>>,
    /// Set by the macOS watchdog when it ended the child for holding too much memory.
    over_memory: AtomicBool,
}

pub(crate) struct Process {
    shared: Arc<Shared>,
    pid: u32,
}

impl Shared {
    fn poll(&self) -> Option<ExitStatus> {
        if let Some(s) = *self.status.lock().ok()? {
            return Some(s);
        }
        let mut child = self.child.lock().ok()?;
        let st = child.try_wait().ok().flatten()?;
        *self.status.lock().ok()? = Some(st);
        Some(st)
    }
}

impl Process {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn wait_timeout(&self, timeout: Duration) -> Option<ExitStatus> {
        let until = Instant::now() + timeout;
        let mut step = Duration::from_millis(1);
        loop {
            if let Some(s) = self.shared.poll() {
                return Some(s);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            std::thread::sleep(step.min(left));
            step = (step * 2).min(Duration::from_millis(20));
        }
    }

    pub fn kill(&self) {
        if let Ok(mut c) = self.shared.child.lock() {
            let _ = c.kill();
        }
    }

    /// Kill and reap, so nothing is left behind.
    pub fn shutdown(&mut self) {
        if let Ok(mut c) = self.shared.child.lock() {
            let _ = c.kill();
            if let Ok(st) = c.wait()
                && let Ok(mut s) = self.shared.status.lock()
            {
                s.get_or_insert(st);
            }
        }
    }

    pub fn classify(&self, status: ExitStatus, stderr: &str, killed: bool) -> Exit {
        let Some(sig) = status.signal() else {
            return match status.code() {
                Some(0) => Exit::Ok,
                Some(c) => Exit::Failed(c),
                None => Exit::Crashed("ended unexpectedly".into()),
            };
        };
        let words = if self.shared.over_memory.load(Ordering::Acquire) {
            "out of memory"
        } else if killed {
            "killed"
        } else if let Some(w) = words_from_stderr(stderr) {
            w
        } else {
            match sig {
                libc::SIGABRT => "aborted",
                libc::SIGSEGV => "crashed (segmentation fault)",
                libc::SIGBUS => "crashed (bus error)",
                libc::SIGILL => "crashed (illegal instruction)",
                libc::SIGFPE => "crashed (arithmetic error)",
                libc::SIGKILL => "killed",
                libc::SIGTERM => "terminated",
                libc::SIGXCPU => "used too much processor time",
                libc::SIGSYS => "blocked by the sandbox",
                _ => "ended by a signal",
            }
        };
        Exit::Crashed(words.into())
    }
}

macro_rules! set_limit {
    ($res:expr, $cur:expr, $max:expr) => {{
        let r = libc::rlimit {
            rlim_cur: $cur as libc::rlim_t,
            rlim_max: $max as libc::rlim_t,
        };
        libc::setrlimit($res, &r)
    }};
}

pub(crate) fn spawn(exe: &Path, args: &[OsString], limits: &Limits) -> io::Result<Spawned> {
    spawn_passing(exe, args, limits, None)
}

pub(crate) fn spawn_passing(
    exe: &Path,
    args: &[OsString],
    limits: &Limits,
    pass: Option<std::os::fd::RawFd>,
) -> io::Result<Spawned> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Tells the child (macOS applies its own sandbox) whether the network stays open; it is closed unless this says so.
    if !limits.no_network {
        cmd.env("WMP_SANDBOX_NETWORK", "allow");
    } else {
        cmd.env_remove("WMP_SANDBOX_NETWORK");
    }
    if pass.is_some() {
        cmd.env(crate::channel::ENV, "1");
    } else {
        cmd.env_remove(crate::channel::ENV);
    }
    #[cfg(target_os = "macos")]
    cmd.env(macos::MEMORY, limits.memory_bytes.to_string());
    let memory = limits.memory_bytes;
    let cpu = limits.cpu_seconds;
    #[cfg(target_os = "linux")]
    let filter = if limits.no_network {
        Some(linux::network_filter()?)
    } else {
        None
    };

    // Runs in the forked child before exec: only async-signal-safe calls, no allocation.
    unsafe {
        cmd.pre_exec(move || {
            // The channel, at its number and kept over the start; dup2 and fcntl are safe here.
            if let Some(fd) = pass {
                let at = crate::channel::FD;
                let done = if fd == at {
                    libc::fcntl(at, libc::F_SETFD, 0)
                } else {
                    libc::dup2(fd, at)
                };
                if done < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            // No core files: a crash must not write the disc's data to disk.
            if set_limit!(libc::RLIMIT_CORE, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            {
                if set_limit!(libc::RLIMIT_AS, memory, memory) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            #[cfg(target_os = "macos")]
            {
                // Not enforced by the kernel for most allocations: the child's allocator is the cap, and the
                // parent's watchdog ends one that holds more in some other way.
                let _ = set_limit!(libc::RLIMIT_DATA, memory, memory);
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                let _ = memory;
            }
            if let Some(s) = cpu {
                // Soft limit sends SIGXCPU; one second later the hard limit sends SIGKILL.
                if set_limit!(libc::RLIMIT_CPU, s, s + 1) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            #[cfg(target_os = "linux")]
            linux::confine(filter.as_ref())?;
            Ok(())
        });
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();
    let stdin: OwnedFd = child.stdin.take().expect("piped").into();
    let stdout: OwnedFd = child.stdout.take().expect("piped").into();
    let stderr: OwnedFd = child.stderr.take().expect("piped").into();
    let shared = Arc::new(Shared {
        child: Mutex::new(child),
        status: Mutex::new(None),
        over_memory: AtomicBool::new(false),
    });
    #[cfg(target_os = "macos")]
    macos::watch_memory(Arc::clone(&shared), pid, limits.memory_bytes);
    Ok(Spawned {
        process: Process { shared, pid },
        stdin: stdin.into(),
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

/// Whether `file` has something to read (or has hit end of file) within `timeout`.
pub(crate) fn readable_within(file: &File, timeout: Duration) -> bool {
    let mut p = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
    unsafe { libc::poll(&mut p, 1, ms) > 0 }
}

#[cfg(target_os = "linux")]
pub(crate) fn enter_child_sandbox() -> io::Result<()> {
    // Confined by the parent before exec: nothing to do here.
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn enter_child_sandbox() -> io::Result<()> {
    macos::enter()
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io;

    #[repr(C)]
    struct SockFilter {
        code: u16,
        jt: u8,
        jf: u8,
        k: u32,
    }
    #[repr(C)]
    struct SockFprog {
        len: u16,
        filter: *const SockFilter,
    }

    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JEQ_K: u16 = 0x15;
    const BPF_JGE_K: u16 = 0x35;
    const BPF_RET_K: u16 = 0x06;
    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_KILL_PROCESS: u32 = 0x8000_0000;
    const RET_ERRNO: u32 = 0x0005_0000;
    const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
    const PR_SET_SECCOMP: libc::c_int = 22;
    const SECCOMP_MODE_FILTER: libc::c_ulong = 2;
    const X32_BIT: u32 = 0x4000_0000;

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7;

    pub struct Filter(Vec<SockFilter>);

    fn ins(code: u16, jt: u8, jf: u8, k: u32) -> SockFilter {
        SockFilter { code, jt, jf, k }
    }

    /// Denies `socket()` (every address family) and `io_uring_setup()` (which can open sockets too).
    /// `socketpair()` stays: it makes anonymous local pairs only.
    pub fn network_filter() -> io::Result<Filter> {
        build()
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    fn build() -> io::Result<Filter> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no network filter for this processor",
        ))
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn build() -> io::Result<Filter> {
        Ok(Filter(vec![
            ins(BPF_LD_W_ABS, 0, 0, 4),                            // 0: architecture
            ins(BPF_JEQ_K, 1, 0, AUDIT_ARCH),                      // 1: ours? skip the kill
            ins(BPF_RET_K, 0, 0, RET_KILL_PROCESS),                // 2: other ABI: kill
            ins(BPF_LD_W_ABS, 0, 0, 0),                            // 3: syscall number
            ins(BPF_JGE_K, 3, 0, X32_BIT),                         // 4: x32 ABI: deny
            ins(BPF_JEQ_K, 2, 0, libc::SYS_socket as u32),         // 5: socket: deny
            ins(BPF_JEQ_K, 1, 0, libc::SYS_io_uring_setup as u32), // 6: io_uring: deny
            ins(BPF_RET_K, 0, 0, RET_ALLOW),                       // 7
            ins(BPF_RET_K, 0, 0, RET_ERRNO | libc::EACCES as u32), // 8
        ]))
    }

    /// In the forked child: no new privileges, then the filter. No allocation.
    pub fn confine(filter: Option<&Filter>) -> io::Result<()> {
        let (one, zero): (libc::c_ulong, libc::c_ulong) = (1, 0);
        if unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, one, zero, zero, zero) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if let Some(f) = filter {
            let prog = SockFprog {
                len: f.0.len() as u16,
                filter: f.0.as_ptr(),
            };
            if unsafe {
                libc::prctl(
                    PR_SET_SECCOMP,
                    SECCOMP_MODE_FILTER,
                    &prog as *const SockFprog as libc::c_ulong,
                    zero,
                    zero,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};

    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }

    /// Tells the child its memory cap.
    pub const MEMORY: &str = "WMP_SANDBOX_MEMORY";

    /// Denies every network operation for the rest of this process's life, and caps its memory.
    pub fn enter() -> io::Result<()> {
        if let Some(bytes) = std::env::var(MEMORY).ok().and_then(|v| v.parse().ok()) {
            crate::alloc::cap(bytes);
        }
        if std::env::var_os("WMP_SANDBOX_NETWORK").is_some_and(|v| v == "allow") {
            return confirm();
        }
        let profile =
            CString::new("(version 1)\n(allow default)\n(deny network*)\n").expect("no nul");
        let mut err: *mut c_char = std::ptr::null_mut();
        let rc = unsafe { sandbox_init(profile.as_ptr(), 0, &mut err) };
        if rc != 0 {
            let msg = if err.is_null() {
                "sandbox_init failed".to_string()
            } else {
                let s = unsafe { std::ffi::CStr::from_ptr(err) }
                    .to_string_lossy()
                    .into_owned();
                unsafe { sandbox_free_error(err) };
                s
            };
            return Err(io::Error::other(msg));
        }
        confirm()
    }

    /// Tells the parent the sandbox step is done, straight to the pipe.
    fn confirm() -> io::Result<()> {
        let n = unsafe { libc::write(1, crate::HANDSHAKE.as_ptr().cast(), crate::HANDSHAKE.len()) };
        if n != crate::HANDSHAKE.len() as isize {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The kernel does not cap a macOS process's memory, so watch its footprint and end it over the limit.
    pub fn watch_memory(shared: Arc<Shared>, pid: u32, limit: u64) {
        let _ = std::thread::Builder::new()
            .name("wmp-sandbox-memory".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(50));
                    // Holding the child lock makes check-then-kill safe against the pid being reaped.
                    let Ok(mut child) = shared.child.lock() else {
                        return;
                    };
                    match child.try_wait() {
                        Ok(None) => {}
                        Ok(Some(st)) => {
                            if let Ok(mut s) = shared.status.lock() {
                                s.get_or_insert(st);
                            }
                            return;
                        }
                        Err(_) => return,
                    }
                    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
                    let rc = unsafe {
                        libc::proc_pid_rusage(
                            pid as c_int,
                            libc::RUSAGE_INFO_V2,
                            (&mut info as *mut libc::rusage_info_v2).cast(),
                        )
                    };
                    if rc == 0 && info.ri_phys_footprint > limit {
                        shared.over_memory.store(true, Ordering::Release);
                        let _ = child.kill();
                        return;
                    }
                }
            });
    }
}
