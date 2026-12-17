//! A running helper of one version of a module.

use super::manifest::{HELPER_FLAG, API, MIN_API};
use super::protocol::{CallError, Conn, Hello, Reply};
use super::sandbox;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long one call may take. A slow drive can take a while over a menu, so it's generous; a helper that's
/// truly stuck is ended, and that counts against it.
pub const CALL_LIMIT: Duration = Duration::from_secs(120);
/// How long a helper has to say hello.
pub const START_LIMIT: Duration = Duration::from_secs(30);
/// How long a helper has to leave once told to.
const STOP_LIMIT: Duration = Duration::from_secs(2);

/// What the disc module calls to talk to a module, wherever it runs: a built-in engine in this process
/// or a downloaded version in its own.
pub trait ModuleCalls {
    /// Asks for something, with its blob if there is one. A [`CallError::Refused`] is a plain no and anything
    /// else is the module failing.
    fn call_blob(&mut self, method: &str, params: Value) -> Result<Reply, CallError>;

    /// Asks for something, and takes the JSON result.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
        Ok(self.call_blob(method, params)?.json)
    }
}

type Job = (String, Value, Sender<Result<Reply, CallError>>);

/// A running helper, limited as far as the system allows.
pub struct Remote {
    child: Child,
    jobs: Option<Sender<Job>>,
    worker: Option<JoinHandle<()>>,
    _held: sandbox::Held,
    stopped: bool,
    call_limit: Duration,
    /// The version it said it is.
    pub version: String,
}

/// Options for [`Remote::start_with`].
pub struct StartOptions {
    pub start_limit: Duration,
    pub call_limit: Duration,
    /// Hears what the helper says unasked. It is untrusted.
    pub on_notify: Option<Box<dyn FnMut(&str, &Value) + Send>>,
}

impl Default for StartOptions {
    fn default() -> Self {
        StartOptions { start_limit: START_LIMIT, call_limit: CALL_LIMIT, on_notify: None }
    }
}

fn worker<R: Read, W: std::io::Write>(mut conn: Conn<R, W>, hello: Sender<Result<Hello, CallError>>, jobs: Receiver<Job>) {
    let h = conn.read_hello();
    let ok = h.is_ok();
    if hello.send(h).is_err() || !ok {
        return;
    }
    // Waits without using the processor until it's asked something, and ends when the Remote lets go.
    while let Ok((method, params, reply)) = jobs.recv() {
        let _ = reply.send(conn.call(&method, &params));
    }
}

impl Remote {
    /// Runs a helper and checks that it says it's the version it's supposed to be.
    pub fn start(entry: &Path, id: &str, version: &str) -> Result<Remote, super::Error> {
        Remote::start_with(entry, id, version, StartOptions::default())
    }

    pub fn start_with(entry: &Path, id: &str, version: &str, opts: StartOptions) -> Result<Remote, super::Error> {
        let mut cmd = Command::new(entry);
        cmd.arg(HELPER_FLAG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        sandbox::prepare(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| super::Error::new(format!("it wouldn't start: {e}")))?;
        let held = sandbox::lock_down(&child);
        let stdin: ChildStdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let (hello_tx, hello_rx) = mpsc::channel();
        let mut conn = Conn::new(stdout, stdin);
        if let Some(f) = opts.on_notify {
            conn.on_notify(f);
        }
        let thread = std::thread::Builder::new()
            .name("module-host".into())
            .spawn(move || worker(conn, hello_tx, jobs_rx))
            .map_err(|e| super::Error::new(format!("it wouldn't start: {e}")))?;
        let mut r = Remote {
            child,
            jobs: Some(jobs_tx),
            worker: Some(thread),
            _held: held,
            stopped: false,
            call_limit: opts.call_limit,
            version: version.to_string(),
        };
        match hello_rx.recv_timeout(opts.start_limit) {
            Ok(Ok(h)) => {
                if h.module != id || h.version != version || h.api < MIN_API || h.api > API {
                    r.stop();
                    return Err(super::Error::new(format!("it says it is {} {}", h.module, h.version)));
                }
            }
            Ok(Err(e)) => {
                r.stop();
                return Err(super::Error::new(format!("it didn't start properly: {e}")));
            }
            Err(RecvTimeoutError::Timeout) => {
                r.stop();
                return Err(super::Error::new("it didn't start in time"));
            }
            Err(RecvTimeoutError::Disconnected) => {
                r.stop();
                return Err(super::Error::new("it didn't start properly"));
            }
        }
        Ok(r)
    }

    /// Ends the helper at once, as a crash would. For tests.
    pub fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    /// Ends the helper: closing stdin is how it knows to leave.
    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.jobs = None;
        // The worker ends when the helper's output does; dropping our end of stdin happens with the worker's Conn.
        let deadline = std::time::Instant::now() + STOP_LIMIT;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

impl ModuleCalls for Remote {
    fn call_blob(&mut self, method: &str, params: Value) -> Result<Reply, CallError> {
        let Some(jobs) = self.jobs.as_ref() else { return Err(CallError::Failed("it isn't running".into())) };
        let (tx, rx) = mpsc::channel();
        if jobs.send((method.to_string(), params, tx)).is_err() {
            return Err(CallError::Failed("it isn't running".into()));
        }
        match rx.recv_timeout(self.call_limit) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                self.stop();
                Err(CallError::Failed("it stopped answering".into()))
            }
            Err(RecvTimeoutError::Disconnected) => Err(CallError::Failed("it stopped answering".into())),
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop();
    }
}
