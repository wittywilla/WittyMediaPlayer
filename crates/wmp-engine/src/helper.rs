//! What the window asks about discs, drives and pages.
//!
//! The window calls an [`Engine`]: `open`, `pages`, `modules`, `close`, and, about the open disc,
//! `action`, `title`, `locate`, `art`, `sound`, `subs`, `subpic`, `guide` and `choose`. The disc itself is read by a
//! program of its own ([`crate::remote`]): the window's Engine has [`Config::helper`] set and passes those calls on.
//! The Engine inside the helper has none, and runs the disc engines, each call under [`crate::guard`]. Either way a
//! disc that breaks its engine is "This disc may be damaged", the disc is closed, and the window carries on.
//!
//! Imaging, drives and the CD runners are other modules' ([`crate::imaging`], [`crate::drives`],
//! [`crate::cd`]); the Engine only reads their answers through the small traits below, so each can be tested with a
//! stand-in and none of them is needed to answer a page.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wmp_core::say;
use wmp_core::words::tr;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::disc::{self, DiscError, DiscSession, Engines, Kind, Prefs, Start, session};
use crate::guard::{self, Guarded};
use crate::pages;
use crate::remote::Helper;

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
pub trait Modules: Send + Sync {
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
pub trait DriveProbe: Send + Sync {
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
pub trait AudioCd: Send + Sync {
    /// `Ok(None)` when it isn't an audio CD, for the rest of `open` to look at; the CD's description (the `cd` of
    /// the reply) when it is; an error only for what is clearly an audio CD and won't read.
    fn probe(&self, path: &str) -> Result<Option<Value>, CallError>;
}

/// The computer's own audio CDs: a drive holding one, or an image of one (`.cue`, `.toc`, `.ccd`, `.mds`, `.nrg`, `.chd`, and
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
            // It may be a DVD's or a Blu-ray's image.
            Err(crate::cd::CdError::NoAudio) => Ok(None),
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
#[derive(Clone)]
pub struct Config {
    /// The player's version.
    pub version: String,
    /// The disc engines.
    pub engines: Engines,
    /// The disc modules.
    pub modules: Arc<dyn Modules>,
    /// The drives.
    pub drives: Arc<dyn DriveProbe>,
    /// The audio CD reader.
    pub audio_cd: Arc<dyn AudioCd>,
    /// The longest an open may take.
    pub open_limit: Duration,
    /// The longest any other call may take.
    pub call_limit: Duration,
    /// The program that runs the disc engines for this one; none runs them here.
    pub helper: Option<PathBuf>,
}

impl Config {
    /// The usual: built-in modules, the computer's drives and audio CDs, two minutes to open a disc (a drive spins
    /// up and reads its tables) and half a minute for any call after.
    pub fn new(version: &str, engines: Engines) -> Config {
        Config {
            version: version.into(),
            modules: Arc::new(BuiltinModules(
                engines
                    .modules()
                    .into_iter()
                    .chain([crate::cd::module()])
                    .collect(),
            )),
            engines,
            drives: Arc::new(SystemDrives),
            audio_cd: Arc::new(SystemAudioCd),
            open_limit: Duration::from_secs(120),
            call_limit: Duration::from_secs(30),
            helper: None,
        }
    }
}

/// Answers the window's calls, and holds the one open disc.
pub struct Engine {
    cfg: Config,
    /// The disc, when it is read here.
    session: Option<Arc<Mutex<Box<dyn DiscSession>>>>,
    /// The helper that has the disc, when it isn't.
    remote: Option<Arc<Helper>>,
    java: Option<disc::JavaPlace>,
    stopper: Stopper,
}

/// Ends an [`Engine::open`] that goes on on another thread, when the viewer won't wait for it: the helper that reads
/// the disc is stopped, so the drive is free again. Without a helper the open goes on until its limit, unheard.
#[derive(Clone, Default)]
pub struct Stopper(Arc<Mutex<(bool, Option<Arc<Helper>>)>>);

impl Stopper {
    pub fn stop(&self) {
        let helper = {
            let mut s = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.0 = true;
            s.1.take()
        };
        if let Some(h) = helper {
            h.stop();
        }
    }

    /// Notes the helper to stop, or the lack of one. False when it was all stopped already.
    fn holds(&self, helper: Option<&Arc<Helper>>) -> bool {
        let mut s = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.1 = helper.cloned();
        !s.0
    }
}

/// Looks into a disc beside the one that plays, for a chapter's picture. It can go to another thread.
#[derive(Clone)]
pub struct Peeker {
    engines: Engines,
    helper: Option<PathBuf>,
    limit: Duration,
}

impl Peeker {
    /// What plays at a chapter's start, on a session of its own (a helper of its own, too, so whatever this meets
    /// the film goes on).
    pub fn media(
        &self,
        path: &str,
        kind: Kind,
        drive: bool,
        prefs: &Prefs,
        (ttn, chapter): (i64, i64),
    ) -> Option<session::Media> {
        let at = json!({ "path": path, "kind": kind.as_str(), "drive": drive, "prefs": prefs, "ttn": ttn, "chapter": chapter });
        let Some(program) = &self.helper else {
            let (engines, limit) = (self.engines.clone(), self.limit);
            return guard::call(limit, move || peek(&engines, &at)).ok()?.ok()?;
        };
        let helper = Helper::start(program, None).ok()?;
        helper.peek(&at, self.limit).ok()?
    }
}

fn peek(engines: &Engines, at: &Value) -> Result<Option<session::Media>, CallError> {
    let d: Disc = arg(at)?;
    let mut s = engines.open(&d.path, d.kind()?, d.drive, d.prefs)?;
    let contract = s.contract();
    let _ = contract.info();
    let p = contract.start(&Start::Title {
        ttn: d.ttn,
        chapter: d.chapter,
    });
    let _ = contract.close();
    Ok(p.media)
}

/// A disc a helper is asked about, and a chapter of it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Disc {
    path: String,
    kind: String,
    drive: bool,
    prefs: Prefs,
    ttn: i64,
    chapter: i64,
}

impl Disc {
    fn kind(&self) -> Result<Kind, CallError> {
        Kind::parse(&self.kind).ok_or_else(|| CallError::plain(tr("no such kind of disc")))
    }
}

impl Engine {
    /// An Engine with nothing open.
    pub fn new(cfg: Config) -> Engine {
        Engine {
            cfg,
            session: None,
            remote: None,
            java: None,
            stopper: Stopper::default(),
        }
    }

    /// An Engine like this one with nothing open: this one can then go to another thread to open something, while the
    /// window keeps asking the other.
    pub fn spare(&self) -> Engine {
        let mut spare = Engine::new(self.cfg.clone());
        spare.java = self.java.clone();
        spare
    }

    /// Takes over what the window told `spare` while this one was away.
    pub fn back_for(&mut self, spare: &Engine) {
        self.java = spare.java.clone();
    }

    /// What ends this Engine's [`Engine::open`] from another thread.
    pub fn stopper(&self) -> Stopper {
        self.stopper.clone()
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
                    .ok_or_else(|| CallError::plain(tr("open needs a path")))?;
                let prefs = params.get("prefs").cloned().unwrap_or(Value::Null);
                self.open(path, &prefs)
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

    /// Answers what the window's Engine asks a helper's ([`crate::remote`]).
    pub(crate) fn answer(&mut self, op: &str, p: &Value) -> Result<Reply, CallError> {
        match op {
            "classify" => {
                let d: Disc = arg(p)?;
                let kind = guard::call(self.cfg.open_limit, move || classify(&d.path))??;
                Ok(Reply::json(json!({ "kind": kind.as_str() })))
            }
            "open" => {
                let d: Disc = arg(p)?;
                self.close();
                self.open_disc(d.path.clone(), d.kind()?, d.drive, d.prefs)
            }
            // The disc's own structure says it is protected, or this answers with nothing.
            "unprotected" => {
                let d: Disc = arg(p)?;
                let (engines, kind) = (self.cfg.engines.clone(), d.kind()?);
                guard::call(self.cfg.open_limit, move || {
                    crate::imaging::DiscChecks::check_protected(
                        &engines,
                        std::path::Path::new(&d.path),
                        kind.as_str(),
                        d.drive,
                    )
                })?
                .map_err(|r| CallError {
                    code: r.code,
                    message: r.message,
                })?;
                Ok(Reply::empty())
            }
            "peek" => {
                let (engines, at) = (self.cfg.engines.clone(), p.clone());
                let media = guard::call(self.cfg.open_limit, move || peek(&engines, &at))??;
                json_of(&media)
            }
            "java" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Java {
                    folder: String,
                    data_dir: PathBuf,
                }
                let j: Java = arg(p)?;
                self.set_java(Some(&disc::JavaPlace {
                    folder: j.folder,
                    data_dir: j.data_dir,
                }));
                Ok(Reply::empty())
            }
            _ => self.call(op, p),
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
        if let Some(h) = self.remote.clone() {
            let r = h.open(&path, kind, drive, &prefs, self.cfg.open_limit);
            self.stopper.holds(None);
            if r.is_err() {
                self.close();
            }
            return r;
        }
        self.open_disc(path, kind, drive, prefs)
    }

    /// The drives, for the window to list and eject on threads of its own: a drive can take seconds to answer.
    pub fn drive_probe(&self) -> Arc<dyn DriveProbe> {
        self.cfg.drives.clone()
    }

    /// The document for one of the window's non-playback screens ([`pages`]). The window sends the page and what it
    /// keeps and the drives it last listed, so no drive is touched here; the disc modules are read here.
    pub fn pages(&self, params: &Value) -> Result<Value, CallError> {
        let mut req: pages::Request =
            serde_json::from_value(params.clone()).map_err(|e| CallError::plain(e.to_string()))?;
        req.modules = self.cfg.modules.statuses();
        pages::render_json(&req).map_err(|e| CallError::coded("bad-page", e.to_string()))
    }

    /// Each disc module's status.
    pub fn modules(&self) -> Value {
        serde_json::to_value(self.cfg.modules.statuses()).unwrap_or(Value::Null)
    }

    /// Ends the session in progress, if any.
    pub fn close(&mut self) {
        if let Some(h) = self.remote.take() {
            h.close();
        }
        let Some(s) = self.session.take() else { return };
        // Closing a session that hangs mustn't hang the window: it gets a moment, then is left behind.
        let _ = guard::call(Duration::from_secs(5), move || {
            if let Ok(mut s) = s.lock() {
                let _ = s.contract().close();
            }
        });
    }

    /// Tells the disc engines where Java is (for a Blu-ray's Java menus), or that it is nowhere.
    pub fn set_java(&mut self, place: Option<&disc::JavaPlace>) {
        self.java = place.cloned();
        self.cfg.engines.set_java(place);
    }

    /// What a copy asks about the disc: its kind, and whether it is protected.
    pub fn checks(&self) -> Box<dyn crate::imaging::DiscChecks + Send> {
        match &self.cfg.helper {
            Some(program) => Box::new(crate::remote::Checks {
                program: program.clone(),
                limit: self.cfg.open_limit,
            }),
            None => Box::new(self.cfg.engines.clone()),
        }
    }

    /// What looks into the disc for a chapter's picture.
    pub fn peeker(&self) -> Peeker {
        Peeker {
            engines: self.cfg.engines.clone(),
            helper: self.cfg.helper.clone(),
            limit: self.cfg.call_limit,
        }
    }

    /// The open disc's Java applications, when it runs them.
    pub fn bdj(&self) -> Option<Arc<dyn session::Bdj>> {
        if let Some(h) = &self.remote {
            return h.bdj();
        }
        let s = self.session.as_ref()?;
        let mut s = s.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.contract().bdj()
    }

    /// Whether a disc is open.
    pub fn has_disc(&self) -> bool {
        self.session.is_some() || self.remote.as_ref().is_some_and(|h| h.has_disc())
    }

    // ---------------------------------------------------------------- open

    /// Turns what the viewer opened into a path and kind, or a plain refusal.
    fn resolve(&mut self, path: &str) -> Result<(String, Kind, bool), CallError> {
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
        let kind = match &self.cfg.helper {
            // An image's file system is the disc's too: the helper reads it. A plain file needs none.
            Some(program) if disc::may_be_disc(&path) => {
                let h = Helper::start(program, self.java.as_ref())?;
                if !self.stopper.holds(Some(&h)) {
                    return Err(CallError::plain("stopped"));
                }
                let kind = h.classify(&path, self.cfg.open_limit)?;
                if matches!(kind, Kind::Dvd | Kind::Bluray) {
                    self.remote = Some(h);
                }
                kind
            }
            _ => classify(&path)?,
        };
        let d = &self.cfg.drives;
        if kind == Kind::Data {
            if drive && d.is_audio_cd(&path) {
                return Err(
                    DiscError::refuse(session::CODE_AUDIO_CD, session::MSG_AUDIO_CD).into(),
                );
            }
            return Err(DiscError::refuse(session::CODE_NOT_VIDEO, session::MSG_NOT_VIDEO).into());
        }
        if kind == Kind::Dvd && d.protection(&path) == crate::drives::PROTECTION_CSS {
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
        let op = Op::parse(method, params)?;
        if let Some(h) = self.remote.clone() {
            let r = h.ask(method, params, self.cfg.call_limit);
            if !h.has_disc() {
                self.close();
            }
            return r;
        }
        let Some(session) = self.session.clone() else {
            return Err(CallError::plain(tr("no disc is open")));
        };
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

/// What a path holds, or in plain words why that can't be said.
fn classify(path: &str) -> Result<Kind, CallError> {
    disc::classify(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            DiscError::refuse(
                session::CODE_UNREADABLE,
                tr("This can't be found. It may have been moved, or the disc taken out."),
            )
            .into()
        } else {
            CallError::plain(e.to_string())
        }
    })
}

/// The size a PNG has to be drawn at to be `tall` lines high in its own shape; `None` when it is that high already.
fn taller(png: &[u8], tall: u32) -> Option<(u32, u32)> {
    let at = |i: usize| Some(u32::from_be_bytes(png.get(i..i + 4)?.try_into().ok()?));
    let (w, h) = (at(16)?, at(20)?);
    let tall = tall.min(2160);
    (h > 0 && tall > h).then(|| {
        let wide = (u64::from(w) * u64::from(tall)).div_ceil(u64::from(h));
        (u32::try_from(wide).unwrap_or(u32::MAX).min(8192), tall)
    })
}

fn missing(what: &str) -> CallError {
    CallError::coded(session::CODE_MISSING, say!("no such {what}", what))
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
        tall: u32,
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
            tall: u32,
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
                    tall: i.tall,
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
            other => {
                return Err(CallError::plain(say!(
                    "unknown call {other}",
                    other = format_args!("{:?}", other)
                )));
            }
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
                tall,
            } => {
                let own = s
                    .contract()
                    .art(art, &kind, n, frame, None)
                    .ok_or_else(|| missing("picture"))?;
                // A DVD's menu is 480 or 576 lines: drawn again at the window's height it isn't blurred.
                let b = match taller(&own, tall) {
                    Some(size) => s
                        .contract()
                        .art(art, &kind, n, frame, Some(size))
                        .unwrap_or(own),
                    None => own,
                };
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
