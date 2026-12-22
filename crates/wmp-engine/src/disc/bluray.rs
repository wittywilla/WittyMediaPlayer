//! WittyBluray, built in: `witty_bluray::session` behind the player's [`DiscEngine`].
//!
//! The Java they run on comes in the player's package ([`bundled_java`]). A Java of the viewer's runs only when they
//! name it, and no other is looked for.
//!
//! Java (BD-J) menus run when the window has said where Java is ([`DiscEngine::set_java`]) and asks for them
//! (`Prefs::bdj`): the session starts the disc's applications through [`LocalJava`] and the window draws their
//! frames (`Session::bdj`). Without either, such a disc plays from its playlists and the session's `Info.notes` says
//! so, which the window shows. An AACS disc is refused before anything on it is read.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use wmp_core::say;
use wmp_core::words::tr;

use witty_bluray::bdj::LocalJava;
use witty_bluray::session::{self as bd, BluraySession};

use super::{
    DiscEngine, DiscError, DiscFs, DiscSession, Guide, JavaPlace, Kind, ModuleInfo, Prefs,
    Presentation, session,
};

/// The version of WittyBluray the player is built with. It comes with a player update (RUST-PORT.md, decision 3).
pub const VERSION: &str = "0.7.0";

/// The built-in Blu-ray engine.
#[derive(Default)]
pub struct Bluray {
    java: Mutex<Option<Arc<LocalJava>>>,
}

impl Bluray {
    /// An engine with no Java: discs play from their playlists.
    pub fn new() -> Bluray {
        Bluray::default()
    }
}

/// The name of Java's program.
const JAVA: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// Where the package's Java runtime is, from the folders the player's programs are in: the window's first, then the
/// disc helper's. The build scripts (`scripts/build-*.sh`) put it there.
const BUNDLED: [&str; 2] = if cfg!(windows) {
    ["java", "../java"]
} else if cfg!(target_os = "macos") {
    // Contents/MacOS and Contents/Helpers are side by side.
    ["../Resources/java", "../Resources/java"]
} else {
    [
        "../lib/wittymediaplayer/java",
        "../../lib/wittymediaplayer/java",
    ]
};

/// The Java that comes with the player, or `None` in a copy without one, as a developer's build is.
fn bundled_java() -> Option<PathBuf> {
    bundled_beside(&std::env::current_exe().ok()?)
}

/// The package's Java, from where one of the player's programs is.
pub(super) fn bundled_beside(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    BUNDLED
        .iter()
        .map(|b| folder.join(b).join("bin").join(JAVA))
        .find(|java| java.is_file())
        // Without the `..`, for the status line that shows it. Windows' own long form is no use there.
        .map(|java| match java.canonicalize() {
            Ok(plain) if !cfg!(windows) => plain,
            _ => java,
        })
}

/// The Java to run: the one the viewer names (a program, or a folder holding `bin`), else the package's.
pub(super) fn choose_java(folder: &str, bundled: Option<PathBuf>) -> Result<PathBuf, String> {
    if folder.is_empty() {
        return bundled.ok_or_else(|| {
            tr("The Java that comes with WittyMediaPlayer is missing from this copy").to_owned()
        });
    }
    let mut java = PathBuf::from(folder);
    if java.is_dir() {
        java = java.join("bin").join(JAVA);
    }
    // One that is named and isn't there is said, never swapped for another.
    if java.is_file() {
        Ok(java)
    } else {
        Err(say!("There is no Java at {folder}", folder))
    }
}

/// Whether a disc's programs should run on this computer unless the viewer says otherwise, and why. The names and the
/// shape are WittyBluray's own `bdj::here()`, which takes this one's place with the next pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Here {
    pub on: bool,
    pub why: Why,
}

/// Why [`java_here`] says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Why {
    /// The sandbox round them has been tested to hold on this kind of system.
    Proven,
    /// Nobody has tested it on this kind of system yet.
    NotProvenHere,
    /// This system refuses the second wall, the one outside Java.
    NoSecondWall,
}

/// What is recommended for this computer. It answers before any Java starts.
pub fn java_here() -> Here {
    if cfg!(target_os = "linux") {
        Here {
            on: true,
            why: Why::Proven,
        }
    } else {
        Here {
            on: false,
            why: Why::NotProvenHere,
        }
    }
}

/// Which Java would run (its program), or why none can. `folder` is the viewer's own; empty is the package's.
pub fn find_java(folder: &str) -> Result<String, String> {
    choose_java(folder, bundled_java()).map(|j| j.display().to_string())
}

impl DiscEngine for Bluray {
    fn kind(&self) -> Kind {
        Kind::Bluray
    }

    fn module(&self) -> ModuleInfo {
        ModuleInfo {
            id: super::MODULE_BLURAY.into(),
            name: "WittyBluray".into(),
            version: VERSION.into(),
        }
    }

    fn open(
        &self,
        fs: Box<dyn DiscFs>,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError> {
        let java: Option<Arc<dyn bd::JavaLauncher>> = if prefs.bdj {
            self.java
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .map(|j| j as Arc<dyn bd::JavaLauncher>)
        } else {
            None
        };
        Ok(Box::new(Open(bd::open_session_with(
            fs, drive, prefs, java,
        )?)))
    }

    fn set_java(&self, place: Option<&JavaPlace>) {
        // The engine is always told which: with no path it would look over the computer for one.
        let launcher = place.and_then(|p| match find_java(&p.folder) {
            Ok(java) => Some(Arc::new(LocalJava::new(&p.data_dir).with_java(&java))),
            Err(why) => {
                log::warn!("Blu-rays' Java menus are off: {why}");
                None
            }
        });
        *self
            .java
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = launcher;
    }

    fn check_protected(&self, fs: Box<dyn DiscFs>, _drive: bool) -> Result<(), DiscError> {
        if bd::scrambled(fs.as_ref()) {
            return Err(DiscError::refuse(
                session::CODE_PROTECTED,
                session::MSG_BLURAY_PROTECTED,
            ));
        }
        Ok(())
    }
}

struct Open(BluraySession);

impl DiscSession for Open {
    fn contract(&mut self) -> &mut dyn session::Session {
        &mut self.0
    }

    fn guide(&mut self) -> Result<Guide, DiscError> {
        // The engine's guide is the same JSON as the player's, so one becomes the other.
        let value =
            serde_json::to_value(self.0.guide()).map_err(|e| DiscError::Failed(e.to_string()))?;
        serde_json::from_value(value).map_err(|e| DiscError::Failed(e.to_string()))
    }

    fn choose(&mut self, id: &str) -> Result<Presentation, DiscError> {
        self.0.choose(id).map_err(DiscError::from)
    }
}
