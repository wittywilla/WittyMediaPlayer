//! The disc engines in a program of their own.
//!
//! A damaged or hostile disc can do what no `catch_unwind` stops: overflow the stack, abort, or ask for all the
//! memory there is. So the window never runs a disc engine: it starts `wmp-disc-helper` from its own folder for each
//! disc, held down by the system (`wmp-sandbox`: a memory limit, no network, no writing to the viewer's files), and
//! asks it over its standard input and output. When the helper ends by itself the disc "may be damaged", the window
//! goes on, and the next disc gets a new helper.
//!
//! The two talk in `witty-disc-wire` frames. A request's payload is its parameters as JSON; an answer's is the JSON's
//! length (`u32`, little-endian), the JSON, then the picture or sound that goes with it. An answer longer than a
//! frame comes in several, all but the last saying `more`. Requests about a Blu-ray's Java menus are answered beside
//! the others, because one waits for something to happen.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use wmp_core::say;
use wmp_core::words::tr;

use serde_json::{Value, json};
use witty_disc_wire::{Frame, Header, read_frame, write_frame};
use wmp_sandbox::{Child, Limits};

use crate::disc::session::{Bdj, BdjPoll, Media};
use crate::disc::{JavaPlace, Kind, Prefs};
use crate::guard::Guarded;
use crate::helper::{CallError, Config, Engine, Reply};
use crate::imaging::{DiscChecks, Refusal};

/// The helper's file name, in the folder the player gives.
pub const PROGRAM: &str = if cfg!(windows) {
    "wmp-disc-helper.exe"
} else {
    "wmp-disc-helper"
};

/// The most memory a disc may take. On Linux it counts address space, which threads and maps reserve far more of
/// than they use.
const MEMORY: u64 = if cfg!(target_os = "linux") {
    4 << 30
} else {
    1 << 30
};
/// The same while Java may run for a Blu-ray's menus: the Java machine's own limits (heap, classes and code) come to
/// 1.7 GB with the engine beside it, and it reserves several times that.
const MEMORY_WITH_JAVA: u64 = if cfg!(target_os = "linux") {
    16 << 30
} else {
    2 << 30
};

/// What one frame of an answer carries, well inside the protocol's limit.
const PART: usize = 900 << 10;
/// The most an answer may come to: more is a helper that has lost its way.
const MOST: usize = 256 << 20;
/// How much longer than the helper's own time limit the window waits: the helper gives up on a call first, and says so.
const GRACE: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------ the helper's side

/// Takes the channel to the window, in a helper that was given one.
pub fn take_window() {
    #[cfg(target_os = "macos")]
    if let Some(channel) = wmp_sandbox::channel::take_channel() {
        crate::javastarter::set_window(channel);
    }
}

/// Answers the window until it hangs up. `cfg` holds the disc engines.
pub fn serve(mut input: impl Read, output: impl Write + Send + 'static, cfg: Config) {
    let output = Arc::new(Mutex::new(output));
    let mut engine = Engine::new(cfg);
    while let Ok(Some(frame)) = read_frame(&mut input) {
        let id = frame.header.id;
        let op = frame.header.op;
        let params = match frame.payload.as_slice() {
            [] => Ok(Value::Null),
            b => serde_json::from_slice::<Value>(b).map_err(|e| CallError::plain(e.to_string())),
        };
        if op.starts_with("bdj-") {
            // These may wait: a thread of their own, so a key pressed meanwhile gets through.
            let (bdj, output) = (engine.bdj(), output.clone());
            let started = std::thread::Builder::new()
                .name("wmp-bdj-answer".into())
                .spawn(move || {
                    let answer = params.and_then(|p| bdj_answer(bdj, &op, &p));
                    let _ = write_answer(&mut *lock(&output), Header::answer(id), answer);
                });
            if started.is_err() {
                break;
            }
            continue;
        }
        let answer = params.and_then(|p| engine.answer(&op, &p));
        let header = Header::answer(id)
            .with("open", engine.has_disc())
            .with("bdj", op == "open" && engine.bdj().is_some());
        if write_answer(&mut *lock(&output), header, answer).is_err() {
            break; // the window has gone
        }
    }
    engine.close();
}

fn bdj_answer(bdj: Option<Arc<dyn Bdj>>, op: &str, p: &Value) -> Result<Reply, CallError> {
    let gone = || CallError::plain(tr("no Java menus are running"));
    let bdj = bdj.ok_or_else(gone)?;
    if op == "bdj-poll" {
        let since = p["since"].as_i64().unwrap_or_default();
        let wait = Duration::from_millis(p["waitMs"].as_u64().unwrap_or_default().min(10_000));
        let json = serde_json::to_value(bdj.poll(since, wait))
            .map_err(|e| CallError::plain(e.to_string()))?;
        return Ok(Reply { json, blob: None });
    }
    Ok(Reply {
        json: Value::Null,
        blob: Some(bdj.frame().ok_or_else(gone)?),
    })
}

fn write_answer(
    out: &mut impl Write,
    header: Header,
    answer: Result<Reply, CallError>,
) -> Result<(), witty_disc_wire::Error> {
    let reply = match answer {
        Ok(r) => r,
        Err(e) => {
            let mut header = header;
            header.error = Some(witty_disc_wire::WireError {
                code: e.code,
                // A header has little room, and a viewer little patience.
                detail: e.message.chars().take(2000).collect(),
            });
            return write_frame(out, &Frame::new(header));
        }
    };
    let json = serde_json::to_vec(&reply.json).unwrap_or_default();
    let mut body = Vec::with_capacity(5 + json.len() + reply.blob.as_ref().map_or(0, Vec::len));
    body.extend_from_slice(&(json.len() as u32).to_le_bytes());
    body.extend_from_slice(&json);
    body.push(u8::from(reply.blob.is_some()));
    body.extend_from_slice(&reply.blob.unwrap_or_default());
    let mut parts = body.chunks(PART).peekable();
    while let Some(part) = parts.next() {
        let mut header = header.clone();
        if parts.peek().is_some() {
            header = header.with("more", true);
        }
        write_frame(
            out,
            &Frame {
                header,
                payload: part.to_vec(),
            },
        )?;
    }
    Ok(())
}

fn read_body(mut b: Vec<u8>) -> Option<Reply> {
    let len = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let json = serde_json::from_slice(b.get(4..4 + len)?).ok()?;
    let has_blob = *b.get(4 + len)? != 0;
    let blob = has_blob.then(|| b.split_off(5 + len));
    Some(Reply { json, blob })
}

// ------------------------------------------------------------------ the window's side

/// The questions a copy asks about a disc, each put to a helper of its own.
pub struct Checks {
    /// The helper.
    pub program: std::path::PathBuf,
    /// The longest one may take.
    pub limit: Duration,
}

impl DiscChecks for Checks {
    fn classify(&self, path: &Path) -> std::io::Result<String> {
        // A missing disc has its own words; the system says so without reading it.
        std::fs::metadata(path)?;
        Helper::start(&self.program, None)
            .and_then(|h| h.classify(&path.to_string_lossy(), self.limit))
            .map(|k| k.as_str().to_string())
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    fn check_protected(&self, path: &Path, kind: &str, drive: bool) -> Result<(), Refusal> {
        let at = json!({ "path": path.to_string_lossy(), "kind": kind, "drive": drive });
        Helper::start(&self.program, None)
            .and_then(|h| h.ask("unprotected", &at, self.limit))
            .map(|_| ())
            .map_err(|e| Refusal::new(&e.code, &e.message))
    }
}

/// Whether the helper at `program` starts, under its limits, and answers: what a package is tried with.
pub fn check(program: &Path) -> Result<(), String> {
    let folder = program.parent().unwrap_or(program).display().to_string();
    Helper::start(program, None)
        .and_then(|h| h.classify(&folder, Duration::from_secs(20)))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What came for a request: the last frame's header, and everything they carried.
type Answer = (Header, Vec<u8>);

/// The requests being waited for; none once the helper has gone.
#[derive(Default)]
struct Waiting {
    by_id: HashMap<u64, (Vec<u8>, SyncSender<Answer>)>,
    gone: bool,
}

/// A running helper with one disc.
pub struct Helper {
    child: Mutex<Option<Child>>,
    input: Mutex<Option<File>>,
    waiting: Arc<Mutex<Waiting>>,
    next: AtomicU64,
    open: AtomicBool,
    bdj: AtomicBool,
}

impl Helper {
    /// Starts the helper at `program`. `java` is where a Blu-ray's Java menus may run.
    pub fn start(program: &Path, java: Option<&JavaPlace>) -> Result<Arc<Helper>, CallError> {
        let java = java.filter(|j| !j.data_dir.as_os_str().is_empty());
        let mut limits = Limits {
            memory_bytes: MEMORY,
            // Windows takes the network away only together with every file of the viewer's, the disc's too; there
            // the helper runs at low integrity instead. No disc code has a use for the network either way.
            no_network: !cfg!(windows),
            cpu_seconds: None,
            processes: 1,
            writable: Vec::new(),
        };
        if let Some(j) = java {
            // The engine keeps everything of Java's in this one folder.
            let own = j.data_dir.join("bdj");
            if std::fs::create_dir_all(&own).is_ok() {
                limits.memory_bytes = MEMORY_WITH_JAVA;
                limits.processes = 4;
                limits.writable.push(own);
            }
        }
        // Where the helper can't start Java itself, this program does, and hands it the pipes.
        #[cfg(target_os = "macos")]
        let started = match java.filter(|_| limits.processes > 1) {
            Some(j) => {
                wmp_sandbox::channel::spawn_with_channel(program, &[], &limits).map(|(c, to)| {
                    if let Ok(java) = crate::disc::find_java() {
                        witty_bluray::bdj::set_bundled_java(java);
                    }
                    let data = j.data_dir.clone();
                    // With no thread, the channel closes and the helper is told there is no Java.
                    let _ = std::thread::Builder::new()
                        .name("wmp-disc-java".into())
                        .spawn(move || crate::javastarter::serve(to, data));
                    c
                })
            }
            None => wmp_sandbox::spawn(program, &[], &limits),
        };
        #[cfg(not(target_os = "macos"))]
        let started = wmp_sandbox::spawn(program, &[], &limits);
        let mut child = started.map_err(|e| {
            log::error!("{} wouldn't start: {e}", program.display());
            CallError::plain(
                tr("The part of WittyMediaPlayer that plays discs is missing or can't run. Install WittyMediaPlayer again."),
            )
        })?;
        let pipes = child
            .stdin()
            .try_clone()
            .and_then(|i| child.stdout().try_clone().map(|o| (i, o)))
            .map_err(|e| CallError::plain(e.to_string()))?;
        child.close_stdin();
        let (input, mut output) = pipes;
        let waiting = Arc::new(Mutex::new(Waiting::default()));
        let inbox = waiting.clone();
        // Blocked in a read for as long as the helper says nothing.
        std::thread::Builder::new()
            .name("wmp-disc-answers".into())
            .spawn(move || {
                while let Ok(Some(f)) = read_frame(&mut output) {
                    if !deliver(&inbox, f) {
                        break;
                    }
                }
                let mut w = lock(&inbox);
                w.gone = true;
                w.by_id.clear(); // everyone waiting is told
            })
            .map_err(|e| CallError::plain(e.to_string()))?;
        let helper = Arc::new(Helper {
            child: Mutex::new(Some(child)),
            input: Mutex::new(Some(input)),
            waiting,
            next: AtomicU64::new(1),
            open: AtomicBool::new(false),
            bdj: AtomicBool::new(false),
        });
        if let Some(j) = java {
            helper.ask(
                "java",
                &json!({ "dataDir": j.data_dir }),
                Duration::from_secs(10),
            )?;
        }
        Ok(helper)
    }

    /// What a path holds.
    pub fn classify(&self, path: &str, limit: Duration) -> Result<Kind, CallError> {
        let r = self.ask("classify", &json!({ "path": path }), limit)?;
        r.json["kind"]
            .as_str()
            .and_then(Kind::parse)
            .ok_or_else(|| CallError::plain(tr("the disc helper gave no kind")))
    }

    /// Opens a disc of a known kind.
    pub fn open(
        &self,
        path: &str,
        kind: Kind,
        drive: bool,
        prefs: &Prefs,
        limit: Duration,
    ) -> Result<Reply, CallError> {
        self.ask(
            "open",
            &json!({ "path": path, "kind": kind.as_str(), "drive": drive, "prefs": prefs }),
            limit,
        )
    }

    /// The media of a chapter, on a session made for the question.
    pub fn peek(&self, at: &Value, limit: Duration) -> Result<Option<Media>, CallError> {
        let r = self.ask("peek", at, limit)?;
        serde_json::from_value(r.json).map_err(|e| CallError::plain(e.to_string()))
    }

    /// Asks the helper, and waits for its answer up to `limit` and a little longer. When it has ended or doesn't
    /// answer, it is stopped for good and the disc is at fault.
    pub fn ask(&self, op: &str, params: &Value, limit: Duration) -> Result<Reply, CallError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = sync_channel(1);
        {
            let mut w = lock(&self.waiting);
            if !w.gone {
                w.by_id.insert(id, (Vec::new(), tx));
            }
        }
        let payload = serde_json::to_vec(params).map_err(|e| CallError::plain(e.to_string()))?;
        let frame = Frame {
            header: Header::request(id, op),
            payload,
        };
        // A write that fails is a helper that has ended: the wait below says so at once.
        if let Some(i) = lock(&self.input).as_mut()
            && let Err(e) = write_frame(i, &frame)
        {
            if let witty_disc_wire::Error::TooBig(_) = e {
                lock(&self.waiting).by_id.remove(&id);
                return Err(CallError::plain(e.to_string()));
            }
            log::debug!("the disc helper can't be asked: {e}");
        }
        let (header, body) = match rx.recv_timeout(limit + GRACE) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => {
                self.stop();
                return Err(Guarded::TimedOut.into());
            }
            Err(RecvTimeoutError::Disconnected) => return Err(self.ended().into()),
        };
        if let Some(open) = header.get::<bool>("open") {
            self.open.store(open, Ordering::Release);
        }
        if op == "open" {
            self.bdj.store(
                header.get::<bool>("bdj").unwrap_or(false),
                Ordering::Release,
            );
        }
        if let Some(e) = header.error {
            return Err(CallError {
                code: e.code,
                message: e.detail,
            });
        }
        read_body(body).ok_or_else(|| {
            self.stop();
            Guarded::Panicked(tr("an answer that can't be read").into()).into()
        })
    }

    /// The helper ended by itself: what it died of.
    fn ended(&self) -> Guarded {
        let how = lock(&self.child)
            .take()
            .and_then(|mut c| c.wait_timeout(Duration::from_secs(2)));
        self.stop();
        Guarded::Panicked(match how {
            Some(e) => say!("the disc helper ended: {e}", e = format_args!("{:?}", e)),
            None => tr("the disc helper hung up").into(),
        })
    }

    /// Whether a disc is open in it.
    pub fn has_disc(&self) -> bool {
        self.open.load(Ordering::Acquire) && !lock(&self.waiting).gone
    }

    /// The open disc's Java menus, when it runs them.
    pub fn bdj(self: &Arc<Self>) -> Option<Arc<dyn Bdj>> {
        self.bdj
            .load(Ordering::Acquire)
            .then(|| Arc::new(RemoteBdj(self.clone())) as Arc<dyn Bdj>)
    }

    /// Ends it now.
    pub(crate) fn stop(&self) {
        self.open.store(false, Ordering::Release);
        lock(&self.input).take();
        if let Some(mut c) = lock(&self.child).take() {
            c.kill();
        }
    }

    /// Lets the helper close its disc and end, without the window waiting for it.
    pub fn close(&self) {
        self.open.store(false, Ordering::Release);
        // The end of its input tells it to.
        lock(&self.input).take();
        let Some(mut child) = lock(&self.child).take() else {
            return;
        };
        let leaving = move || {
            if child.wait_timeout(Duration::from_secs(8)).is_none() {
                child.kill();
            }
        };
        // With no thread to wait on, `child` is dropped here, which ends it.
        let _ = std::thread::Builder::new()
            .name("wmp-disc-close".into())
            .spawn(leaving);
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.close();
    }
}

/// Hands a frame to who waits for it. False when the helper has lost its way.
fn deliver(waiting: &Mutex<Waiting>, f: Frame) -> bool {
    let mut w = lock(waiting);
    let id = f.header.id;
    // Nobody waits for an answer that came too late.
    let Some((body, _)) = w.by_id.get_mut(&id) else {
        return true;
    };
    if body.len() + f.payload.len() > MOST {
        return false;
    }
    body.extend_from_slice(&f.payload);
    if f.header.get::<bool>("more").unwrap_or(false) {
        return true;
    }
    if let Some((body, tx)) = w.by_id.remove(&id) {
        let _ = tx.try_send((f.header, body));
    }
    true
}

/// The Java menus of the helper's disc.
struct RemoteBdj(Arc<Helper>);

impl Bdj for RemoteBdj {
    fn poll(&self, since: i64, wait: Duration) -> BdjPoll {
        let ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        self.0
            .ask("bdj-poll", &json!({ "since": since, "waitMs": ms }), wait)
            .ok()
            .and_then(|r| serde_json::from_value(r.json).ok())
            .unwrap_or(BdjPoll {
                change: since + 1,
                gone: true,
                ..BdjPoll::default()
            })
    }

    fn frame(&self) -> Option<Vec<u8>> {
        self.0
            .ask("bdj-frame", &Value::Null, Duration::from_secs(10))
            .ok()?
            .blob
    }
}
