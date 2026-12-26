//! The drive helper, `witty-cd-drive`: the native program that does the reading of optical drives, so no drive code is
//! in the player and a stuck drive can't hang it.
//!
//! It is found only in the player's own folder ([`crate::program`]; never through `PATH` or a system folder), started when
//! a drive is first needed, kept while a disc is in use, ended after a while with nothing to do and when the player
//! closes, and started afresh after it dies. Nothing polls: with no helper running there is no thread of ours at all,
//! and with one, one thread waits on its output and one sleeps until it has been idle long enough.

use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};
use wmp_core::say;
use wmp_core::trouble::said;
use wmp_core::words::tr;

use witty_disc_drive::{
    Client, Drive as Found, DriveError as LinkError, Sectors, Toc, Transport, codes,
};
use witty_disc_wire::{Error as WireError, Frame, read_frame, write_frame};

/// The helper's file name.
pub const PROGRAM: &str = if cfg!(windows) {
    "witty-cd-drive.exe"
} else {
    "witty-cd-drive"
};

/// How long the helper is given.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// With no disc in use, how long it stays before it is ended.
    pub idle: Duration,
    /// The longest one read may take; a scratched disc is slow.
    pub answer: Duration,
    /// The longest any other request may take.
    pub quick: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            idle: Duration::from_secs(20),
            answer: Duration::from_secs(180),
            quick: Duration::from_secs(30),
        }
    }
}

/// Why a drive didn't do what it was asked, in words for the viewer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriveError {
    /// No helper beside the player: a build without drive support.
    #[error("This copy of the player can't use disc drives: its drive helper is missing.")]
    Missing,
    #[error("{}", say!("The drive helper wouldn't start: {why}.", why = _0))]
    Start(String),
    /// The helper died, hung or answered nonsense. The next request starts another.
    #[error("The drive stopped answering.")]
    Stopped,
    /// The helper's own refusal (`witty_disc_drive::codes`).
    #[error("{}", said(code, message))]
    Refused { code: String, message: String },
}

impl DriveError {
    /// The refusal's code, if it was one.
    pub fn code(&self) -> Option<&str> {
        match self {
            DriveError::Refused { code, .. } => Some(code),
            _ => None,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Frames to the helper's stdin, and from its stdout by way of a thread, so that an answer that never comes is given
/// up on even when the helper can't be ended (a process stuck in the drive's driver).
struct Pipe {
    to: BufWriter<ChildStdin>,
    from: Receiver<Frame>,
    limit: Arc<Mutex<Duration>>,
}

impl Transport for Pipe {
    fn send(&mut self, f: &Frame) -> Result<(), WireError> {
        write_frame(&mut self.to, f)
    }

    fn recv(&mut self) -> Result<Option<Frame>, WireError> {
        let limit = *lock(&self.limit);
        match self.from.recv_timeout(limit) {
            Ok(f) => Ok(Some(f)),
            Err(RecvTimeoutError::Disconnected) => Ok(None),
            Err(RecvTimeoutError::Timeout) => {
                Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into())
            }
        }
    }
}

/// What the helper has open, so a source knows when to open its disc again.
#[derive(Default)]
struct Open {
    audio: Option<String>,
    data: Option<String>,
}

/// The one request at a time.
#[derive(Default)]
struct Session {
    client: Option<Client<Pipe>>,
    limit: Arc<Mutex<Duration>>,
    id: u64,
    open: Open,
}

/// The process, for whoever may end it while a request is under way.
struct State {
    child: Option<Child>,
    id: u64,
    users: usize,
    busy: bool,
    used: Instant,
    closed: bool,
    /// When a helper ended on its own or stopped answering.
    failed: Vec<Instant>,
}

struct Life {
    state: Mutex<State>,
    changed: Condvar,
}

/// Ends a process without waiting on one that won't die.
fn end(mut child: Child) {
    let _ = child.kill();
    if !matches!(child.try_wait(), Ok(Some(_))) {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Sleeps until helper number `id` has been idle for `idle`, and ends it. Leaves when that helper is gone.
fn watch(life: &Life, id: u64, idle: Duration) {
    let mut s = lock(&life.state);
    while s.id == id && s.child.is_some() {
        if s.busy || s.users > 0 {
            s = life.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let left = idle.saturating_sub(s.used.elapsed());
        if left.is_zero() {
            if let Some(c) = s.child.take() {
                end(c);
            }
            break;
        }
        s = life
            .changed
            .wait_timeout(s, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

struct Shared {
    program: Option<PathBuf>,
    limits: Limits,
    session: Mutex<Session>,
    life: Arc<Life>,
    listed: Mutex<Option<Vec<Found>>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let mut s = lock(&self.life.state);
        if let Some(c) = s.child.take() {
            end(c);
        }
        self.life.changed.notify_all();
    }
}

/// The drive helper. Clones share one process.
#[derive(Clone)]
pub struct Helper(Arc<Shared>);

/// Keeps the helper running while a disc is in use.
pub struct InUse(Helper);

impl Drop for InUse {
    fn drop(&mut self) {
        let mut s = lock(&self.0.0.life.state);
        s.users -= 1;
        s.used = Instant::now();
        self.0.0.life.changed.notify_all();
    }
}

/// The helper beside this program.
pub fn system() -> &'static Helper {
    static SYSTEM: OnceLock<Helper> = OnceLock::new();
    SYSTEM.get_or_init(Helper::in_app_folder)
}

/// Ends the helper for good: the player is closing.
pub fn shutdown() {
    system().close();
}

impl Helper {
    /// The helper in the player's own folder ([`crate::program`]), and nowhere else.
    pub fn in_app_folder() -> Helper {
        Helper::make(Some(crate::program(PROGRAM)), Limits::default())
    }

    /// The helper at a path of the caller's choosing: for tests.
    pub fn at(program: impl Into<PathBuf>, limits: Limits) -> Helper {
        Helper::make(Some(program.into()), limits)
    }

    fn make(program: Option<PathBuf>, limits: Limits) -> Helper {
        Helper(Arc::new(Shared {
            program,
            limits,
            session: Mutex::default(),
            life: Arc::new(Life {
                state: Mutex::new(State {
                    child: None,
                    id: 0,
                    users: 0,
                    busy: false,
                    used: Instant::now(),
                    closed: false,
                    failed: Vec::new(),
                }),
                changed: Condvar::new(),
            }),
            listed: Mutex::new(None),
        }))
    }

    /// Whether a helper process is running now.
    pub fn running(&self) -> bool {
        lock(&self.0.life.state)
            .child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    /// Ends the helper and starts no other. A request under way fails.
    pub fn close(&self) {
        let mut s = lock(&self.0.life.state);
        s.closed = true;
        if let Some(c) = s.child.take() {
            end(c);
        }
        self.0.life.changed.notify_all();
    }

    fn start(&self) -> Result<(Child, Pipe), DriveError> {
        let program = self
            .0
            .program
            .as_ref()
            .filter(|p| p.is_absolute() && p.is_file())
            .ok_or(DriveError::Missing)?;
        let mut command = Command::new(program);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        {
            // No console window: the helper is spoken to on its pipes.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| DriveError::Start(e.to_string()))?;
        let (Some(to), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
            end(child);
            return Err(DriveError::Start(tr("it has no pipes").into()));
        };
        let (tx, from) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            while let Ok(Some(f)) = read_frame(&mut out) {
                if tx.send(f).is_err() {
                    break;
                }
            }
        });
        let pipe = Pipe {
            to: BufWriter::new(to),
            from,
            limit: Arc::default(),
        };
        Ok((child, pipe))
    }

    /// Sees that a helper is running for `session` and marks it busy.
    fn ready(&self, session: &mut Session) -> Result<(), DriveError> {
        let mut s = lock(&self.0.life.state);
        if s.closed {
            return Err(DriveError::Stopped);
        }
        let alive = session.client.is_some()
            && session.id == s.id
            && s.child
                .as_mut()
                .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !alive {
            // One that ended on its own while idle is replaced without a word.
            session.client = None;
            if let Some(mut c) = s.child.take() {
                if matches!(c.try_wait(), Ok(Some(status)) if !status.success()) {
                    s.failed.push(Instant::now());
                }
                end(c);
            }
            self.0.life.changed.notify_all();
            // One that keeps ending isn't started again and again.
            if crate::too_often(&mut s.failed) {
                return Err(DriveError::Start(
                    tr("it keeps ending; try again in a minute").into(),
                ));
            }
            let (child, pipe) = self.start()?;
            s.child = Some(child);
            s.id += 1;
            session.id = s.id;
            session.limit = pipe.limit.clone();
            session.open = Open::default();
            session.client = Some(Client::new(pipe));
            let (life, id, idle) = (self.0.life.clone(), s.id, self.0.limits.idle);
            std::thread::spawn(move || watch(&life, id, idle));
        }
        s.busy = true;
        Ok(())
    }

    fn ask_on<T>(
        &self,
        session: &mut Session,
        limit: Duration,
        ask: impl FnOnce(&mut Client<Pipe>, &mut Open) -> Result<T, LinkError>,
    ) -> Result<T, DriveError> {
        self.ready(session)?;
        *lock(&session.limit) = limit;
        let answer = match session.client.as_mut() {
            Some(c) => ask(c, &mut session.open),
            None => Err(LinkError::Gone),
        };
        let mut s = lock(&self.0.life.state);
        s.busy = false;
        s.used = Instant::now();
        let answer = match answer {
            Ok(v) => Ok(v),
            Err(LinkError::Refused(w)) => Err(DriveError::Refused {
                code: w.code,
                message: w.detail,
            }),
            Err(e) => {
                log::warn!("the drive helper: {e}");
                session.client = None;
                if let Some(c) = s.child.take() {
                    end(c);
                }
                s.failed.push(Instant::now());
                Err(DriveError::Stopped)
            }
        };
        self.0.life.changed.notify_all();
        answer
    }

    fn ask<T>(
        &self,
        limit: Duration,
        ask: impl FnOnce(&mut Client<Pipe>, &mut Open) -> Result<T, LinkError>,
    ) -> Result<T, DriveError> {
        self.ask_on(&mut lock(&self.0.session), limit, ask)
    }

    /// The optical drives. While another request is under way (a slow read), the last list is given rather than
    /// keeping the caller waiting.
    pub fn list(&self) -> Result<Vec<Found>, DriveError> {
        let mut session = match self.0.session.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => match lock(&self.0.listed).clone() {
                Some(l) => return Ok(l),
                None => lock(&self.0.session),
            },
        };
        let list = self.ask_on(&mut session, self.0.limits.quick, |c, _| c.list())?;
        *lock(&self.0.listed) = Some(list.clone());
        Ok(list)
    }

    fn hold(&self) -> InUse {
        lock(&self.0.life.state).users += 1;
        InUse(self.clone())
    }

    /// Opens the audio CD in a drive. The helper stays while the returned [`InUse`] is held.
    pub fn open_audio(&self, path: &str) -> Result<(Toc, InUse), DriveError> {
        let held = self.hold();
        let toc = self.ask(self.0.limits.quick, |c, open| {
            *open = Open::default();
            let toc = c.open(path)?;
            open.audio = Some(path.to_string());
            Ok(toc)
        })?;
        Ok((toc, held))
    }

    /// Reads audio sectors of the disc `toc` describes, opening it again if the helper has another open or is new.
    pub fn read_audio(
        &self,
        path: &str,
        toc: &Toc,
        from: i64,
        count: u32,
        verify: bool,
    ) -> Result<Sectors, DriveError> {
        self.ask(self.0.limits.answer, |c, open| {
            if open.audio.as_deref() != Some(path) {
                *open = Open::default();
                let now = c.open(path)?;
                if now.tracks != toc.tracks || now.lead_out != toc.lead_out {
                    return Err(LinkError::refused(
                        codes::NO_DISC,
                        tr("The disc was taken out of the drive."),
                    ));
                }
                open.audio = Some(path.to_string());
            }
            c.read(from, count, verify)
        })
    }

    /// Opens a data disc to be copied: its size, and which helper has it.
    pub fn open_data(&self, path: &str) -> Result<(u64, u64, InUse), DriveError> {
        let held = self.hold();
        let mut session = lock(&self.0.session);
        let size = self.ask_on(&mut session, self.0.limits.quick, |c, open| {
            open.data = None;
            let size = c.size(path)?;
            open.data = Some(path.to_string());
            Ok(size)
        })?;
        Ok((size, session.id, held))
    }

    /// Reads from the data disc [`Helper::open_data`] opened. A helper started since then has not got it: that copy is
    /// over, as the disc may no longer be the same one.
    pub fn read_data(
        &self,
        path: &str,
        helper: u64,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, DriveError> {
        let mut session = lock(&self.0.session);
        // One that has ended since, noticed or not, takes the copy with it.
        if session.id != helper || session.client.is_none() || !self.running() {
            return Err(DriveError::Stopped);
        }
        self.ask_on(&mut session, self.0.limits.answer, |c, open| {
            if open.data.as_deref() != Some(path) {
                c.size(path)?;
                open.data = Some(path.to_string());
            }
            c.read_data(offset, length)
        })
    }

    /// The copy protection the drive reports; detection only.
    pub fn protection(&self, path: &str) -> Result<i32, DriveError> {
        self.ask(self.0.limits.quick, |c, _| c.protection(path))
    }

    /// Opens a drive's tray.
    pub fn eject(&self, path: &str) -> Result<(), DriveError> {
        self.ask(self.0.limits.quick, |c, open| {
            *open = Open::default();
            c.eject(path)
        })
    }
}
