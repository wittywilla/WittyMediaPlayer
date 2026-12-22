//! What the player knows of discs: what a path holds, how a disc is named, and the two traits a disc engine
//! (WittyDVD, WittyBluray) is plugged in through.
//!
//! This is a thin layer over WittyDisc's crates. `witty-disc-fs` reads a folder, an image or a drive the same way and
//! `witty-disc-session` is the contract an engine answers (menus, buttons, titles, chapters, angles, audio and
//! subtitle choice, seeks, and the byte extents the window decodes). What lives here is what only the player needs:
//! classifying a path without reading more than it must, refusal messages, the disc fingerprint, the engine's guide
//! to the disc, and the seam the engines are plugged into. Calls into an engine run under [`crate::guard`].
//!
//! No copy protection is ever removed: a scrambled DVD or an AACS Blu-ray is refused by its engine with
//! [`session::MSG_DVD_PROTECTED`] or [`session::MSG_BLURAY_PROTECTED`].

mod bluray;
mod dvd;
mod guide;

#[cfg(any(test, feature = "testing"))]
pub mod fake;

pub use bluray::{Bluray, Here, Why, find_java, java_here};
pub use dvd::Dvd;

#[cfg(test)]
mod tests;

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;
use wmp_core::say;
use wmp_core::words::tr;

use sha2::{Digest, Sha256};

pub use guide::{Guide, GuideChoice};
pub use witty_disc_fs::{self as fs, DiscFs};
use witty_disc_image::Disc;
use witty_disc_image::UserData;
use witty_disc_image::fs::{ReadAt, StdFs};
pub use witty_disc_session as session;
pub use witty_disc_session::{Action, Info, Prefs, Presentation, RefusalError, Start, TitleInfo};

/// The kinds a path can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A plain file, played as it is.
    File,
    /// A DVD-Video: a disc, a `VIDEO_TS` folder or an image of one.
    Dvd,
    /// A Blu-ray or an AVCHD recording.
    Bluray,
    /// A disc or image with no video structure.
    Data,
}

impl Kind {
    /// The word the window and the saved choices use: `file`, `dvd`, `bluray` or `data`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dvd => "dvd",
            Kind::Bluray => "bluray",
            Kind::Data => "data",
        }
    }

    /// The kind a word names.
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "file" => Kind::File,
            "dvd" => Kind::Dvd,
            "bluray" => Kind::Bluray,
            "data" => Kind::Data,
            _ => return None,
        })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Module id of the DVD engine's module.
pub const MODULE_DVD: &str = "wittydvdplayer";
/// Module id of the Blu-ray engine's module.
pub const MODULE_BLURAY: &str = "wittyblurayplayer";

/// Which module plays a kind of disc.
pub fn module_for(kind: Kind) -> &'static str {
    if kind == Kind::Bluray {
        MODULE_BLURAY
    } else {
        MODULE_DVD
    }
}

/// Image files that keep a disc's sectors in a form of their own, or a sheet that names the file they are in.
const TRACK_IMAGES: [&str; 7] = ["bin", "nrg", "chd", "cue", "ccd", "toc", "mds"];

/// Whether a path names a disc image by its extension.
fn is_image_path(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(fs::is_image_name)
        || TRACK_IMAGES.iter().any(|e| has_ending(p, e))
}

fn has_ending(p: &Path, ending: &str) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ending))
}

/// An image's bytes, as the file system reader asks for them: every read filled unless the image ends.
struct Bytes(UserData);

impl fs::Image for Bytes {
    fn read_at(&self, buf: &mut [u8], offset: i64) -> io::Result<usize> {
        let offset =
            u64::try_from(offset).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut done = 0;
        while done < buf.len() {
            match self.0.read_at(&mut buf[done..], offset + done as u64)? {
                0 => break,
                n => done += n,
            }
        }
        Ok(done)
    }
}

/// Opens a disc image's file system: one of plain 2048-byte sectors as it is, and any other through its data tracks,
/// taking the one that holds a film.
fn open_image(p: &Path) -> io::Result<fs::ImageFs> {
    if !TRACK_IMAGES.iter().any(|e| has_ending(p, e)) || has_ending(p, "bin") {
        match fs::ImageFs::open(p) {
            Err(e) if has_ending(p, "udf") || e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
            opened => return opened,
        }
    }
    let disc =
        Arc::new(Disc::open(Arc::new(StdFs), p).map_err(|e| io::Error::other(e.to_string()))?);
    let mut data = None;
    for track in disc.tracks.iter().filter(|t| !t.audio) {
        let Some(sectors) = disc.user_data(track.number) else {
            continue;
        };
        let size = sectors.len();
        let Ok(found) = fs::ImageFs::from_image(&p.to_string_lossy(), Bytes(sectors), size) else {
            continue;
        };
        if fs::kind(&found).is_some() {
            return Ok(found);
        }
        data = data.or(Some(found));
    }
    data.ok_or_else(|| io::Error::other(tr("no track of this image holds files")))
}

/// Whether a folder has an entry called `name` (a path with `/` between parts), ignoring case.
fn folder_has(dir: &Path, name: &str) -> bool {
    let mut cur = dir.to_path_buf();
    for part in name.split('/') {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            return false;
        };
        let Some(hit) = rd
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))
        else {
            return false;
        };
        cur = hit.path();
    }
    true
}

/// Whether a path may hold a disc: a folder, or a file named like a disc image. Any other file is played as it is.
pub fn may_be_disc(path: impl AsRef<Path>) -> bool {
    let p = path.as_ref();
    is_image_path(p) || p.is_dir()
}

/// Says what a path holds without reading more than it has to.
///
/// A folder is a DVD if it is `VIDEO_TS` or holds one, a Blu-ray if it is `BDMV` or `BDAV` or holds one of those
/// (or `AVCHD`), else data. A file that isn't named like a disc image is a plain file. An image is read through its
/// file system for the same folders; one that can't be read is data, never a failure.
pub fn classify(path: impl AsRef<Path>) -> io::Result<Kind> {
    let p = path.as_ref();
    let meta = std::fs::metadata(p)?;
    if meta.is_dir() {
        let base = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        if base == "VIDEO_TS" || folder_has(p, "VIDEO_TS") {
            return Ok(Kind::Dvd);
        }
        if matches!(base.as_str(), "BDMV" | "BDAV")
            || ["BDMV", "BDAV", "AVCHD", "PRIVATE/AVCHD"]
                .iter()
                .any(|n| folder_has(p, n))
        {
            return Ok(Kind::Bluray);
        }
        return Ok(Kind::Data);
    }
    if !is_image_path(p) {
        return Ok(Kind::File);
    }
    let Ok(disc) = open_image(p) else {
        // Not a file system this reader knows. Files of any kind are called `.bin`, so that one may still play.
        return Ok(if has_ending(p, "bin") {
            Kind::File
        } else {
            Kind::Data
        });
    };
    let (mut dvd, mut bd) = (false, false);
    for f in disc.files() {
        let up = f.path.to_ascii_uppercase();
        dvd = dvd || up.starts_with("VIDEO_TS/");
        bd = bd || up.starts_with("BDMV/") || up.starts_with("BDAV/") || up.contains("AVCHD/");
    }
    Ok(if bd {
        Kind::Bluray
    } else if dvd {
        Kind::Dvd
    } else {
        Kind::Data
    })
}

/// Names a disc for the window to remember things by, such as the title a viewer chose to play as its film.
///
/// It is worked out from what the disc's index says (its kind, and each title's number, length to the second and
/// chapters), so the same disc gets the same name from a drive, a folder or an image, whichever engine read it. The
/// label is left out, because a folder's is its name and an image's is the disc's, and so is which title the engine
/// picked as the film, so a newer engine's better pick doesn't make a viewer's own choice forgotten. Two discs can
/// only share one if every title matches. It is empty for a disc with no titles.
pub fn fingerprint(info: &Info) -> String {
    use std::fmt::Write;
    if info.titles.is_empty() {
        return String::new();
    }
    let mut b = format!("wmp-disc-1\0{}\0", info.kind);
    for t in &info.titles {
        let d = if t.duration.is_finite() && t.duration >= 0.0 {
            t.duration
        } else {
            0.0
        };
        let _ = write!(b, "{}:{}:{}\0", t.n, d.round() as i64, t.chapters);
    }
    let sum = Sha256::digest(b.as_bytes());
    sum[..16].iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// Why a disc call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscError {
    /// A disc the player won't or can't play, in words for the viewer. This is a plain no, not a failure of the
    /// engine.
    #[error("{}", .0.message)]
    Refused(RefusalError),
    /// Anything else, as the engine said it.
    #[error("{0}")]
    Failed(String),
}

impl DiscError {
    /// A refusal of `code` with `message`.
    pub fn refuse(code: &str, message: &str) -> DiscError {
        DiscError::Refused(RefusalError::new(code, message))
    }

    /// Says the disc is copy-protected.
    pub fn is_protected(&self) -> bool {
        matches!(self, DiscError::Refused(r) if r.code == session::CODE_PROTECTED)
    }

    /// The words for the viewer.
    pub fn plain(&self) -> String {
        match self {
            DiscError::Refused(r) => r.message.clone(),
            DiscError::Failed(m) => say!("This part of the disc could not be read: {m}", m),
        }
    }
}

impl From<session::BoxError> for DiscError {
    fn from(e: session::BoxError) -> DiscError {
        let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e.as_ref());
        while let Some(err) = cur {
            if let Some(r) = err.downcast_ref::<RefusalError>() {
                return DiscError::Refused(r.clone());
            }
            if let Some(d) = err.downcast_ref::<DiscError>() {
                return d.clone();
            }
            cur = err.source();
        }
        DiscError::Failed(e.to_string())
    }
}

impl From<RefusalError> for DiscError {
    fn from(r: RefusalError) -> DiscError {
        DiscError::Refused(r)
    }
}

/// One open disc, as the player's helper calls it: the contract of `witty-disc-session` and the two calls an engine
/// adds about its ranking of the disc, answered with the same shape by both engines so the window draws one chooser.
///
/// Calls come one at a time and always from a guarded worker thread ([`crate::guard`]), so an implementation need
/// not defend against a hostile disc beyond returning errors; it is still `Send` because the worker owns it.
pub trait DiscSession: Send {
    /// The contract's session: menus and buttons ([`Session::do_action`](session::Session::do_action)), title,
    /// chapter, angle, audio and subtitle choice (by [`Action`]), seeks ([`locate`](session::Session::locate)),
    /// the byte extents to read ([`Presentation::media`]), menu art, sounds and subtitles.
    fn contract(&mut self) -> &mut dyn session::Session;

    /// The title or playlist the engine picked as the film, why, how sure, and what else can be chosen: versions,
    /// episodes, other titles. Also what the disc's health page shows. Refuses (code `missing`) from an engine that
    /// has no guide; the window then does without.
    fn guide(&mut self) -> Result<Guide, DiscError>;

    /// Plays one of the guide's choices by its id. An id the disc doesn't have is a refusal with code `missing`.
    fn choose(&mut self, id: &str) -> Result<Presentation, DiscError>;
}

/// Wraps a contract session from an engine that has no guide ([`DiscSession::guide`] refuses with `missing`).
pub struct Plain(pub Box<dyn session::Session>);

impl DiscSession for Plain {
    fn contract(&mut self) -> &mut dyn session::Session {
        self.0.as_mut()
    }

    fn guide(&mut self) -> Result<Guide, DiscError> {
        Err(DiscError::refuse(session::CODE_MISSING, tr("no such call")))
    }

    fn choose(&mut self, _id: &str) -> Result<Presentation, DiscError> {
        Err(DiscError::refuse(session::CODE_MISSING, tr("no such call")))
    }
}

/// A disc engine: WittyDVD or WittyBluray, built in. The real ones are adapters over
/// `witty_dvd::player::open` and `witty_bluray::player::open` plus their `guide`; tests use [`fake::FakeDisc`].
pub trait DiscEngine: Send + Sync {
    /// Which kind of disc it plays.
    fn kind(&self) -> Kind;
    /// Its module's id, name and version, for the Disc modules page.
    fn module(&self) -> ModuleInfo;
    /// Opens a disc. `drive` says it is read straight from a disc drive, where a read failure means something
    /// different than in a file. A scrambled or encrypted disc is refused with [`DiscError::is_protected`].
    fn open(
        &self,
        fs: Box<dyn DiscFs>,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError>;
    /// Refuses a disc that carries copy protection without starting a session (what imaging asks first).
    fn check_protected(&self, fs: Box<dyn DiscFs>, drive: bool) -> Result<(), DiscError>;
    /// Says where Java is, for an engine whose discs have menus that are Java programs (`None`: nowhere, so such a
    /// disc plays from its playlists). An engine with no use for it ignores this.
    fn set_java(&self, _place: Option<&JavaPlace>) {}
}

/// Where a Blu-ray engine finds Java and keeps what it writes for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaPlace {
    /// The viewer's own Java, a folder or a program; empty is the one that comes with the player.
    pub folder: String,
    /// A folder the engine may write to: the Java runtime's files and each session's working folder.
    pub data_dir: std::path::PathBuf,
}

/// What the Disc modules page says of an engine's module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    /// `wittydvdplayer` or `wittyblurayplayer`.
    pub id: String,
    /// `WittyDVD` or `WittyBluray`.
    pub name: String,
    /// The built-in copy's version.
    pub version: String,
}

/// The engines the player has, by kind.
#[derive(Clone, Default)]
pub struct Engines {
    dvd: Option<Arc<dyn DiscEngine>>,
    bluray: Option<Arc<dyn DiscEngine>>,
}

impl Engines {
    /// No engines.
    pub fn new() -> Engines {
        Engines::default()
    }

    /// The engines the player is built with: WittyDVD and WittyBluray.
    pub fn builtin() -> Engines {
        Engines::new()
            .with(Arc::new(Dvd))
            .with(Arc::new(Bluray::new()))
    }

    /// Adds an engine, for the kind it says it plays.
    #[must_use]
    pub fn with(mut self, e: Arc<dyn DiscEngine>) -> Engines {
        match e.kind() {
            Kind::Dvd => self.dvd = Some(e),
            Kind::Bluray => self.bluray = Some(e),
            Kind::File | Kind::Data => {}
        }
        self
    }

    /// The engine for a kind.
    pub fn get(&self, kind: Kind) -> Option<&Arc<dyn DiscEngine>> {
        match kind {
            Kind::Dvd => self.dvd.as_ref(),
            Kind::Bluray => self.bluray.as_ref(),
            Kind::File | Kind::Data => None,
        }
    }

    /// Tells every engine where Java is.
    pub fn set_java(&self, place: Option<&JavaPlace>) {
        for e in [&self.dvd, &self.bluray].into_iter().flatten() {
            e.set_java(place);
        }
    }

    /// Each engine's module, DVD first.
    pub fn modules(&self) -> Vec<ModuleInfo> {
        [&self.dvd, &self.bluray]
            .into_iter()
            .flatten()
            .map(|e| e.module())
            .collect()
    }

    /// Opens a disc of a known kind with its built-in engine. `drive` says it is read straight from a drive.
    /// Anything that isn't a DVD or Blu-ray is refused as not video.
    pub fn open(
        &self,
        path: impl AsRef<Path>,
        kind: Kind,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError> {
        let engine = match kind {
            Kind::Dvd | Kind::Bluray => self.get(kind).ok_or_else(|| {
                DiscError::refuse(
                    session::CODE_UNREADABLE,
                    &say!("This player was built without its {kind} engine.", kind),
                )
            })?,
            Kind::File | Kind::Data => {
                return Err(DiscError::refuse(
                    session::CODE_NOT_VIDEO,
                    session::MSG_NOT_VIDEO,
                ));
            }
        };
        let fs = open_fs(path.as_ref())?;
        engine.open(fs, drive, prefs)
    }

    /// Refuses a disc of a known kind that carries copy protection, without starting a session. It always uses the
    /// built-in engines, so what it says doesn't rest on anything downloaded.
    pub fn check_protected(
        &self,
        path: impl AsRef<Path>,
        kind: Kind,
        drive: bool,
    ) -> Result<(), DiscError> {
        match self.get(kind) {
            Some(e) => {
                let fs = open_fs(path.as_ref())?;
                e.check_protected(fs, drive)
            }
            None => Ok(()),
        }
    }
}

fn open_fs(path: &Path) -> Result<Box<dyn DiscFs>, DiscError> {
    let opened = if is_image_path(path) && !path.is_dir() {
        open_image(path).map(|fs| Box::new(fs) as Box<dyn DiscFs>)
    } else {
        fs::open_path(path)
    };
    opened.map_err(|e| {
        DiscError::refuse(
            session::CODE_UNREADABLE,
            &say!("This disc couldn't be read: {e}", e),
        )
    })
}

/// The checks a disc image copy makes before it starts, answered by the built-in engines.
impl crate::imaging::DiscChecks for Engines {
    fn classify(&self, path: &Path) -> std::io::Result<String> {
        classify(path).map(|k| k.as_str().to_string())
    }

    fn check_protected(
        &self,
        path: &Path,
        kind: &str,
        drive: bool,
    ) -> Result<(), crate::imaging::Refusal> {
        let Some(kind) = Kind::parse(kind) else {
            return Ok(());
        };
        Engines::check_protected(self, path, kind, drive).map_err(|e| match e {
            DiscError::Refused(r) => crate::imaging::Refusal {
                code: r.code,
                message: r.message,
            },
            DiscError::Failed(m) => crate::imaging::Refusal {
                code: crate::imaging::CODE_UNREADABLE.into(),
                message: m,
            },
        })
    }
}
