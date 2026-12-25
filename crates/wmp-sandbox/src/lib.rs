//! Runs a helper executable as a limited, sandboxed child process.
//!
//! The player will run its disc engines (DVD, Blu-ray, CD menus and reads) through this, so a damaged
//! disc that aborts, overflows its stack or eats memory ends the helper, not the window, and disc code
//! never has the network. The parent talks to the child over its stdin and stdout.
//!
//! What each OS enforces is spelled out in `docs/RUST-PORT.md` ("Disc sandbox").
//!
//! The child's first act must be [`enter_child_sandbox`]; on macOS that is what applies the sandbox, and
//! [`spawn`] refuses a child that does not confirm it.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod alloc;
pub use alloc::CappedAlloc;

#[cfg(unix)]
pub mod channel;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(not(any(unix, windows)))]
compile_error!("wmp-sandbox supports Windows, Linux and macOS only");

/// What the child may not do.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Most memory the child may hold. Allocating past it fails: the system sees to it on Windows and
    /// Linux, the child's [`CappedAlloc`] on macOS, where the parent also ends a child it finds over the limit.
    pub memory_bytes: u64,
    /// The child gets no network at all.
    pub no_network: bool,
    /// Most processor time the child may use; `None` for no cap.
    pub cpu_seconds: Option<u64>,
    /// How many processes there may be, the child with those it starts (Windows).
    pub processes: u32,
    /// Folders the child may write to. On Windows it may write nowhere else; elsewhere it writes as the viewer.
    pub writable: Vec<std::path::PathBuf>,
}

/// How the child ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Exited with code 0.
    Ok,
    /// Exited on its own with a non-zero code.
    Failed(i32),
    /// Ended abnormally; plain words such as "aborted", "stack overflow", "out of memory", "killed".
    Crashed(String),
}

/// A running sandboxed child and its pipes.
pub struct Child {
    process: sys::Process,
    stdin: Option<File>,
    stdout: Option<File>,
    stderr: Arc<StderrLog>,
    exit: Option<Exit>,
    killed: bool,
}

/// The last of the child's stderr, kept so a crash can be named ("has overflowed its stack").
struct StderrLog {
    text: Mutex<String>,
    done: AtomicBool,
}

const STDERR_KEEP: usize = 16 * 1024;

impl StderrLog {
    fn start(mut pipe: File) -> Arc<StderrLog> {
        use std::io::Read;
        let log = Arc::new(StderrLog {
            text: Mutex::new(String::new()),
            done: AtomicBool::new(false),
        });
        let shared = Arc::clone(&log);
        // Blocked in read() while the child is quiet: no CPU.
        let spawned = std::thread::Builder::new()
            .name("wmp-sandbox-stderr".into())
            .spawn(move || {
                let mut buf = [0u8; 2048];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut t) = shared.text.lock() {
                        t.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if t.len() > STDERR_KEEP {
                            let mut cut = t.len() - STDERR_KEEP;
                            while !t.is_char_boundary(cut) {
                                cut += 1;
                            }
                            t.drain(..cut);
                        }
                    }
                }
                shared.done.store(true, Ordering::Release);
            });
        if spawned.is_err() {
            log.done.store(true, Ordering::Release);
        }
        log
    }

    /// The text so far, after giving the reader a moment to reach end of file.
    fn settled(&self) -> String {
        let until = Instant::now() + Duration::from_millis(300);
        while !self.done.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.text.lock().map(|t| t.clone()).unwrap_or_default()
    }
}

/// Words for a crash the child's own stderr explains; shared by every OS.
pub(crate) fn words_from_stderr(stderr: &str) -> Option<&'static str> {
    if stderr.contains("has overflowed its stack") {
        Some("stack overflow")
    } else if stderr.contains("memory allocation of") && stderr.contains("failed") {
        Some("out of memory")
    } else {
        None
    }
}

/// Starts `exe` with `args` under `limits`. The child's stdin, stdout and stderr are pipes.
pub fn spawn(exe: &Path, args: &[OsString], limits: &Limits) -> io::Result<Child> {
    started(sys::spawn(exe, args, limits)?)
}

/// The same with a descriptor of this program's handed to the child (see [`channel`]).
#[cfg(unix)]
pub(crate) fn spawn_passing(
    exe: &Path,
    args: &[OsString],
    limits: &Limits,
    pass: Option<std::os::fd::RawFd>,
) -> io::Result<Child> {
    started(sys::spawn_passing(exe, args, limits, pass)?)
}

fn started(spawned: sys::Spawned) -> io::Result<Child> {
    let mut child = Child {
        process: spawned.process,
        stdin: Some(spawned.stdin),
        stdout: Some(spawned.stdout),
        stderr: StderrLog::start(spawned.stderr),
        exit: None,
        killed: false,
    };
    if sys::NEEDS_HANDSHAKE
        && let Err(e) = child.read_handshake()
    {
        child.kill();
        return Err(e);
    }
    Ok(child)
}

/// Called by the child, first thing in `main`. On macOS it applies the sandbox profile (no network) and
/// tells the parent so; on Windows and Linux the parent has already confined the child and this does
/// nothing.
pub fn enter_child_sandbox() -> io::Result<()> {
    sys::enter_child_sandbox()
}

pub(crate) const HANDSHAKE: &[u8] = b"WMP-SANDBOX-READY\n";

impl Child {
    /// The child's stdin (parent writes).
    pub fn stdin(&mut self) -> &mut File {
        self.stdin.as_mut().expect("stdin already closed")
    }

    /// The child's stdout (parent reads).
    pub fn stdout(&mut self) -> &mut File {
        self.stdout.as_mut().expect("stdout is always present")
    }

    /// Closes the child's stdin, so a child reading it sees end of file.
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// The operating system's process id.
    pub fn id(&self) -> u32 {
        self.process.id()
    }

    /// Waits up to `timeout` for the child to end. `None` if it is still running.
    pub fn wait_timeout(&mut self, timeout: Duration) -> Option<Exit> {
        if let Some(e) = &self.exit {
            return Some(e.clone());
        }
        let status = self.process.wait_timeout(timeout)?;
        let stderr = self.stderr.settled();
        let exit = self.process.classify(status, &stderr, self.killed);
        self.exit = Some(exit.clone());
        Some(exit)
    }

    /// Ends the child now and reaps it.
    pub fn kill(&mut self) {
        if self.exit.is_none() {
            self.killed = true;
            self.process.kill();
            self.wait_timeout(Duration::from_secs(5));
        }
    }

    fn read_handshake(&mut self) -> io::Result<()> {
        let mut got = Vec::new();
        let out = self.stdout.as_mut().expect("stdout");
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.len() < HANDSHAKE.len() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !sys::readable_within(out, left) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the child did not confirm its sandbox",
                ));
            }
            let mut b = [0u8; 1];
            match io::Read::read(out, &mut b)? {
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the child ended before confirming its sandbox",
                    ));
                }
                _ => got.push(b[0]),
            }
            if !HANDSHAKE.starts_with(&got) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the child did not confirm its sandbox",
                ));
            }
        }
        Ok(())
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // Windows: closing the job ends the child; elsewhere, kill and reap. Never leaves it running.
        self.stdin = None;
        self.process.shutdown();
    }
}
