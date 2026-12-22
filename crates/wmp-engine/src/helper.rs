//! What the Go helper process did for the window, now an [`Engine`] in the player's own process.
//!
//! The window calls it the way it called the helper: `open`, `drives`, `pages`, `modules`,
//! `close`, and, about the open disc, `action`, `title`, `locate`, `art`, `sound`, `subs`, `subpic`, `guide` and
//! `choose`. Each answers the same JSON the helper wrote. Every call into a disc engine runs under
//! [`crate::guard`]: a panic or a call that takes too long is "This disc may be damaged", the disc is closed, and
//! the window carries on.
//!
//! Imaging, drives and the CD runners are other modules' ([`crate::imaging`], [`crate::drives`],
//! [`crate::cd`]); the Engine only reads their answers through the small traits below, so each can be tested with a
//! stand-in and none of them is needed to answer a page.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::disc::{self, DiscError, DiscSession, Engines, Kind, Prefs, Start, session};
use crate::guard::{self, Guarded};
use crate::pages;

/// The most bytes of guide sent with an open disc, well inside a protocol's line.
pub const MAX_GUIDE: usize = 256 << 10;

/// An answer to a call: JSON, and sometimes a blob (a picture, a sound).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// The result.
    pub json: Value,
    /// Bytes that go with it.
    pub blob: Option<Vec<u8>>,
}

impl Reply {
    fn json(v: Value) -> Reply {
        Reply {
            json: v,
            blob: None,
        }
    }

    fn empty() -> Reply {
        Reply::json(json!({}))
    }
}

/// A call that failed. A `code` says it is a plain no the window words itself (`protected`, `no-media`, `not-video`,
/// `audio-cd`, `unreadable`, `missing`, `bad-page`, `nothing-to-do`); no code is an ordinary error.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallError {
    /// What kind of no.
    pub code: String,
    /// In words for the viewer.
    pub message: String,
}

impl CallError {
    /// An error with no code.
    pub fn plain(message: impl Into<String>) -> CallError {
        CallError {
            code: String::new(),
            message: message.into(),
        }
    }

    /// A refusal.
    pub fn coded(code: &str, message: impl Into<String>) -> CallError {
        CallError {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CallError {}

impl From<DiscError> for CallError {
    fn from(e: DiscError) -> CallError {
        match e {
            DiscError::Refused(r) => CallError {
                code: r.code,
                message: r.message,
            },
            DiscError::Failed(m) => CallError::plain(m),
        }
    }
}

impl From<Guarded> for CallError {
    fn from(g: Guarded) -> CallError {
        log::warn!("a disc call was stopped: {g}");
        CallError::coded(session::CODE_UNREADABLE, g.plain())
    }
}

/// The disc modules and their versions: the part of module management the helper's answers need.
pub trait Modules: Send {
    /// Each module's status, for `modules` and the Disc modules page.
    fn statuses(&self) -> Vec<pages::Module>;
}

/// Modules that are only their built-in copies: a newer one comes with a newer player.
pub struct BuiltinModules(pub Vec<disc::ModuleInfo>);

impl Modules for BuiltinModules {
    fn statuses(&self) -> Vec<pages::Module> {
        self.0
            .iter()
            .map(|m| pages::Module {
                id: m.id.clone(),
                name: m.name.clone(),
                in_use: m.version.clone(),
                builtin: true,
                ..pages::Module::default()
            })
            .collect()
    }
}

/// What the Engine asks about drives. [`SystemDrives`] answers from [`crate::drives`].
pub trait DriveProbe: Send {
    /// The optical drives.
    fn list(&self) -> Result<Vec<crate::drives::Drive>, String>;
    /// `D:` or `D:\`.
    fn is_drive_root(&self, p: &str) -> bool;
    /// `D:` as `D:\`.
    fn normalize_root(&self, p: &str) -> String;
    /// The path is a disc drive.
    fn is_drive(&self, p: &str) -> bool;
    /// A disc is in it.
    fn has_media(&self, p: &str) -> bool;
    /// What copyright type the drive reports ([`crate::drives::PROTECTION_CSS`] and the others).
    fn protection(&self, root: &str) -> i32;
    /// It holds an audio CD.
    fn is_audio_cd(&self, p: &str) -> bool;
    /// Opens the drive's tray.
    fn eject(&self, p: &str) -> Result<(), String>;
}

/// The computer's own drives.
pub struct SystemDrives;

impl DriveProbe for SystemDrives {
    fn list(&self) -> Result<Vec<crate::drives::Drive>, String> {
        crate::drives::list().map_err(|e| e.to_string())
    }

    fn is_drive_root(&self, p: &str) -> bool {
        crate::drives::is_drive_root(p)
    }

    fn normalize_root(&self, p: &str) -> String {
        crate::drives::normalize_root(p)
    }

    fn is_drive(&self, p: &str) -> bool {
        crate::drives::is_drive(p)
    }

    fn has_media(&self, p: &str) -> bool {
        crate::drives::has_media(p)
    }

    fn protection(&self, root: &str) -> i32 {
        crate::drives::protection(root)
    }

    fn is_audio_cd(&self, p: &str) -> bool {
        crate::drives::is_audio_cd(p)
    }

    fn eject(&self, p: &str) -> Result<(), String> {
        crate::drives::eject_with(crate::drives::system(), p).map_err(|e| e.to_string())
    }
}

/// What `open` asks the CD code first: whether a path is an audio CD (a drive's or an image), and what it holds.
pub trait AudioCd: Send {
    /// `Ok(None)` when it isn't an audio CD, for the rest of `open` to look at; the CD's description (the `cd` of
    /// the reply) when it is; an error only for what is clearly an audio CD and won't read.
    fn probe(&self, path: &str) -> Result<Option<Value>, CallError>;
}

/// The computer's own audio CDs: a drive holding one, or an image of one (`.cue`, `.toc`, `.ccd`, `.nrg`, `.chd`, and
/// a `.iso`, `.img` or `.bin` that turns out to be CD audio).
pub struct SystemAudioCd;

impl AudioCd for SystemAudioCd {
    fn probe(&self, path: &str) -> Result<Option<Value>, CallError> {
        let drive = crate::drives::is_drive_path(path) && crate::drives::is_audio_cd(path);
        let image = crate::cd::is_image(path);
        if !(drive || image || crate::cd::may_be_image(path)) {
            return Ok(None);
        }
        match crate::cd::open(path) {
            Ok(source) => serde_json::to_value(source.info())
                .map(Some)
                .map_err(|e| CallError::plain(e.to_string())),
            // A name that only might be a CD isn't one when it won't open as one; the rest of `open` looks at it.
            Err(_) if !drive && !image => Ok(None),
            Err(e) => Err(CallError::plain(format!(
                "{}.",
                crate::imaging::capitalize(&e.to_string())
            ))),
        }
    }
}

/// No audio CD support, for an Engine that has none to ask.
pub struct NoAudioCd;

impl AudioCd for NoAudioCd {
    fn probe(&self, _path: &str) -> Result<Option<Value>, CallError> {
        Ok(None)
    }
}

/// What an [`Engine`] is made of.
pub struct Config {
    /// The player's version.
    pub version: String,
    /// The disc engines.
    pub engines: Engines,
    /// The disc modules.
    pub modules: Box<dyn Modules>,
    /// The drives.
    pub drives: Box<dyn DriveProbe>,
    /// The audio CD reader.
    pub audio_cd: Box<dyn AudioCd>,
    /// The longest an open may take.
    pub open_limit: Duration,
    /// The longest any other call may take.
    pub call_limit: Duration,
}

impl Config {
    /// The usual: built-in modules, the computer's drives and audio CDs, two minutes to open a disc (a drive spins
    /// up and reads its tables) and half a minute for any call after.
    pub fn new(version: &str, engines: Engines) -> Config {
        Config {
            version: version.into(),
            modules: Box::new(BuiltinModules(
                engines
                    .modules()
                    .into_iter()
                    .chain([crate::cd::module()])
                    .collect(),
            )),
            engines,
            drives: Box::new(SystemDrives),
            audio_cd: Box::new(SystemAudioCd),
            open_limit: Duration::from_secs(120),
            call_limit: Duration::from_secs(30),
        }
    }
}

/// The helper: answers the window's calls, and holds the one open disc.
pub struct Engine {
    cfg: Config,
    session: Option<Arc<Mutex<Box<dyn DiscSession>>>>,
}

impl Engine {
    /// An Engine with nothing open.
    pub fn new(cfg: Config) -> Engine {
        Engine { cfg, session: None }
    }

    /// The commands the window carries out for the pages ([`pages::ACTIONS`]).
    pub fn app_actions() -> &'static [&'static str] {
        pages::ACTIONS
    }

    /// Answers one call by its name and parameters, as the helper's protocol did.
    pub fn handle(&mut self, method: &str, params: &Value) -> Result<Reply, CallError> {
        match method {
            "open" => {
                let path = params
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CallError::plain("open needs a path"))?;
                let prefs = params.get("prefs").cloned().unwrap_or(Value::Null);
                self.open(path, &prefs)
            }
            "drives" => self.drives().map(Reply::json),
            "eject" => {
                let path = params
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CallError::plain("eject needs a path"))?;
                // Nothing of the disc stays open while the tray moves.
                self.close();
                self.cfg.drives.eject(path).map_err(CallError::plain)?;
                Ok(Reply::empty())
            }
            "pages" => self.pages(params).map(Reply::json),
            "modules" => Ok(Reply::json(self.modules())),
            "close" => {
                self.close();
                Ok(Reply::empty())
            }
            _ => self.call(method, params),
        }
    }

    /// Opens what the viewer chose: a plain file (`{"kind":"file"}`, for the window to play itself), an audio CD
    /// (`{"kind":"audiocd","cd":{..}}`), or a disc: its kind, fingerprint, info, the first presentation and the
    /// engine's guide. Anything the player won't play is a [`CallError`] with a code and a plain message.
    pub fn open(&mut self, path: &str, prefs: &Value) -> Result<Reply, CallError> {
        self.close();
        if let Some(cd) = self.cfg.audio_cd.probe(path)? {
            return Ok(Reply::json(json!({ "kind": "audiocd", "cd": cd })));
        }
        let (path, kind, drive) = self.resolve(path)?;
        if kind == Kind::File {
            return Ok(Reply::json(json!({ "kind": "file" })));
        }
        let prefs: Prefs = if prefs.is_null() {
            Prefs::default()
        } else {
            serde_json::from_value(prefs.clone()).map_err(|e| CallError::plain(e.to_string()))?
        };
        self.open_disc(path, kind, drive, prefs)
    }

    /// The optical drives, as JSON.
    pub fn drives(&self) -> Result<Value, CallError> {
        let list = self.cfg.drives.list().map_err(CallError::plain)?;
        serde_json::to_value(list).map_err(|e| CallError::plain(e.to_string()))
    }

    /// The document for one of the window's non-playback screens ([`pages`]). The window sends the page and what it
    /// keeps; the drives and the disc modules are read here.
    pub fn pages(&self, params: &Value) -> Result<Value, CallError> {
        let mut req: pages::Request =
            serde_json::from_value(params.clone()).map_err(|e| CallError::plain(e.to_string()))?;
        req.modules = self.cfg.modules.statuses();
        if req.page == pages::PAGE_START
            && let Ok(list) = self.cfg.drives.list()
        {
            req.drives = list.iter().map(pages::Drive::from).collect();
        }
        pages::render_json(&req).map_err(|e| CallError::coded("bad-page", e.to_string()))
    }

    /// Each disc module's status.
    pub fn modules(&self) -> Value {
        serde_json::to_value(self.cfg.modules.statuses()).unwrap_or(Value::Null)
    }

    /// Ends the session in progress, if any.
    pub fn close(&mut self) {
        let Some(s) = self.session.take() else { return };
        // Closing a session that hangs mustn't hang the window: it gets a moment, then is left behind.
        let _ = guard::call(Duration::from_secs(5), move || {
            if let Ok(mut s) = s.lock() {
                let _ = s.contract().close();
            }
        });
    }

    /// Tells the disc engines where Java is (for a Blu-ray's Java menus), or that it is nowhere.
    pub fn set_java(&self, place: Option<&disc::JavaPlace>) {
        self.cfg.engines.set_java(place);
    }

    /// The disc engines, to open a second session of the open disc (a chapter's picture, say).
    pub fn engines(&self) -> &Engines {
        &self.cfg.engines
    }

    /// The open disc's Java applications, when it runs them.
    pub fn bdj(&self) -> Option<Arc<dyn session::Bdj>> {
        let s = self.session.as_ref()?;
        let mut s = s.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.contract().bdj()
    }

    /// Whether a disc is open.
    pub fn has_disc(&self) -> bool {
        self.session.is_some()
    }

    // ---------------------------------------------------------------- open

    /// Turns what the viewer opened into a path and kind, or a plain refusal.
    fn resolve(&self, path: &str) -> Result<(String, Kind, bool), CallError> {
        let d = &self.cfg.drives;
        let mut path = path.to_string();
        let mut drive = false;
        if d.is_drive_root(&path) {
            path = d.normalize_root(&path);
        }
        if d.is_drive(&path) {
            drive = true;
            if !d.has_media(&path) {
                return Err(
                    DiscError::refuse(session::CODE_NO_MEDIA, session::MSG_NO_MEDIA).into(),
                );
            }
        }
        let kind = match disc::classify(&path) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(DiscError::refuse(
                    session::CODE_UNREADABLE,
                    "This can't be found. It may have been moved, or the disc taken out.",
                )
                .into());
            }
            Err(e) => return Err(CallError::plain(e.to_string())),
        };
        if kind == Kind::Data {
            if drive && d.is_audio_cd(&path) {
                return Err(
                    DiscError::refuse(session::CODE_AUDIO_CD, session::MSG_AUDIO_CD).into(),
                );
            }
            return Err(DiscError::refuse(session::CODE_NOT_VIDEO, session::MSG_NOT_VIDEO).into());
        }
        if kind == Kind::Dvd
            && drive
            && d.is_drive_root(&path)
            && d.protection(&path) == crate::drives::PROTECTION_CSS
        {
            return Err(
                DiscError::refuse(session::CODE_PROTECTED, session::MSG_DVD_PROTECTED).into(),
            );
        }
        Ok((path, kind, drive))
    }

    fn open_disc(
        &mut self,
        path: String,
        kind: Kind,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Reply, CallError> {
        let engines = self.cfg.engines.clone();
        let opened = guard::call(self.cfg.open_limit, move || {
            engines.open(path, kind, drive, prefs)
        })??;
        let session = Arc::new(Mutex::new(opened));
        // The info, the first screen and the engine's guide come in one guarded call: a disc that can't be read
        // for its guide is no disc to leave open.
        let s = session.clone();
        let first = guard::call(self.cfg.call_limit, move || {
            let mut s = s.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let info = s.contract().info();
            let presentation = s.contract().start(&Start::Disc);
            let guide = s.guide();
            (info, presentation, guide)
        });
        let (info, presentation, guide) = first?;
        self.session = Some(session);
        let mut out = Map::new();
        out.insert("kind".into(), json!(kind.as_str()));
        let fp = disc::fingerprint(&info);
        if !fp.is_empty() {
            out.insert("fingerprint".into(), json!(fp));
        }
        out.insert(
            "info".into(),
            serde_json::to_value(&info).map_err(|e| CallError::plain(e.to_string()))?,
        );
        out.insert(
            "presentation".into(),
            serde_json::to_value(&presentation).map_err(|e| CallError::plain(e.to_string()))?,
        );
        // An engine from before the guide refuses it; the disc plays all the same, and the window shows no chooser.
        if let Ok(g) = guide
            && let Ok(v) = serde_json::to_value(&g)
            && v.to_string().len() < MAX_GUIDE
        {
            out.insert("guide".into(), v);
        }
        Ok(Reply::json(Value::Object(out)))
    }

    // ---------------------------------------------------------------- the open disc

    /// Answers a call about the open disc: `action`, `title`, `locate`, `art`, `sound`, `subs`, `subpic`, `guide`,
    /// `choose`.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Reply, CallError> {
        let Some(session) = self.session.clone() else {
            return Err(CallError::plain("no disc is open"));
        };
        let op = Op::parse(method, params)?;
        let out = guard::call(self.cfg.call_limit, move || {
            let mut s = session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            op.run(&mut **s)
        });
        match out {
            Ok(r) => r,
            Err(g) => {
                // The disc can't be trusted any more: it is closed, and the window goes on.
                self.session = None;
                Err(g.into())
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

fn missing(what: &str) -> CallError {
    CallError::coded(session::CODE_MISSING, format!("no such {what}"))
}

fn json_of<T: serde::Serialize>(v: &T) -> Result<Reply, CallError> {
    serde_json::to_value(v)
        .map(Reply::json)
        .map_err(|e| CallError::plain(e.to_string()))
}

/// One call about the open disc, its parameters read.
enum Op {
    Action(session::Action),
    Title {
        ttn: i64,
        chapter: i64,
    },
    Locate(f64),
    Art {
        art: i64,
        kind: String,
        n: i64,
        frame: i64,
    },
    Sound(i64),
    Subs {
        ttn: i64,
        stream: i64,
        from: f64,
        to: f64,
    },
    SubPic(String),
    Guide,
    Choose(String),
}

fn arg<T: for<'de> Deserialize<'de>>(params: &Value) -> Result<T, CallError> {
    let v = if params.is_null() {
        json!({})
    } else {
        params.clone()
    };
    serde_json::from_value(v).map_err(|e| CallError::plain(e.to_string()))
}

impl Op {
    fn parse(method: &str, p: &Value) -> Result<Op, CallError> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            ttn: i64,
            chapter: i64,
            sec: f64,
            art: i64,
            kind: String,
            n: i64,
            frame: i64,
            id: i64,
            stream: i64,
            from: f64,
            to: f64,
            key: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Choose {
            id: String,
        }
        Ok(match method {
            "action" => Op::Action(arg(p)?),
            "title" => {
                let i: In = arg(p)?;
                Op::Title {
                    ttn: i.ttn,
                    chapter: i.chapter,
                }
            }
            "locate" => Op::Locate(arg::<In>(p)?.sec),
            "art" => {
                let i: In = arg(p)?;
                Op::Art {
                    art: i.art,
                    kind: i.kind,
                    n: i.n,
                    frame: i.frame,
                }
            }
            "sound" => Op::Sound(arg::<In>(p)?.id),
            "subs" => {
                let i: In = arg(p)?;
                Op::Subs {
                    ttn: i.ttn,
                    stream: i.stream,
                    from: i.from,
                    to: i.to,
                }
            }
            "subpic" => Op::SubPic(arg::<In>(p)?.key),
            "guide" => Op::Guide,
            "choose" => Op::Choose(arg::<Choose>(p)?.id),
            other => return Err(CallError::plain(format!("unknown call {other:?}"))),
        })
    }

    fn run(self, s: &mut dyn DiscSession) -> Result<Reply, CallError> {
        match self {
            Op::Action(a) => json_of(&s.contract().do_action(a)),
            Op::Title { ttn, chapter } => {
                json_of(&s.contract().start(&Start::Title { ttn, chapter }))
            }
            Op::Locate(sec) => json_of(&s.contract().locate(sec).map_err(DiscError::from)?),
            Op::Art {
                art,
                kind,
                n,
                frame,
            } => {
                let b = s
                    .contract()
                    .art(art, &kind, n, frame, None)
                    .ok_or_else(|| missing("picture"))?;
                Ok(Reply {
                    json: json!({}),
                    blob: Some(b),
                })
            }
            Op::Sound(id) => {
                let b = s.contract().sound(id).ok_or_else(|| missing("sound"))?;
                Ok(Reply {
                    json: json!({}),
                    blob: Some(b),
                })
            }
            Op::Subs {
                ttn,
                stream,
                from,
                to,
            } => json_of(
                &s.contract()
                    .subtitles(ttn, stream, from, to)
                    .map_err(DiscError::from)?,
            ),
            Op::SubPic(key) => {
                let b = s
                    .contract()
                    .sub_pic(&key)
                    .ok_or_else(|| missing("picture"))?;
                Ok(Reply {
                    json: json!({}),
                    blob: Some(b),
                })
            }
            Op::Guide => json_of(&s.guide()?),
            Op::Choose(id) => json_of(&s.choose(&id)?),
        }
    }
}

#[cfg(test)]
mod tests;
