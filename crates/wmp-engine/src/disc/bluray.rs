//! WittyBluray, built in: `witty_bluray::session` behind the player's [`DiscEngine`].
//!
//! Java (BD-J) menus don't run yet: such a disc plays from its playlists, and the session's `Info.notes` says so,
//! which the window shows (MPL-088). An AACS disc is refused before anything on it is read.

use witty_bluray::session::{self as bd, BluraySession};

use super::{DiscEngine, DiscError, DiscFs, DiscSession, Guide, Kind, ModuleInfo, Prefs, Presentation, session};

/// The version of WittyBluray the player is built with. It comes with a player update (RUST-PORT.md, decision 3).
pub const VERSION: &str = "0.7.0";

/// The built-in Blu-ray engine.
pub struct Bluray;

impl DiscEngine for Bluray {
    fn kind(&self) -> Kind {
        Kind::Bluray
    }

    fn module(&self) -> ModuleInfo {
        ModuleInfo { id: super::MODULE_BLURAY.into(), name: "WittyBluray".into(), version: VERSION.into() }
    }

    fn open(&self, fs: Box<dyn DiscFs>, drive: bool, prefs: Prefs) -> Result<Box<dyn DiscSession>, DiscError> {
        Ok(Box::new(Open(bd::open_session(fs, drive, prefs)?)))
    }

    fn check_protected(&self, fs: Box<dyn DiscFs>, _drive: bool) -> Result<(), DiscError> {
        if bd::scrambled(fs.as_ref()) {
            return Err(DiscError::refuse(session::CODE_PROTECTED, session::MSG_BLURAY_PROTECTED));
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
        let value = serde_json::to_value(self.0.guide()).map_err(|e| DiscError::Failed(e.to_string()))?;
        serde_json::from_value(value).map_err(|e| DiscError::Failed(e.to_string()))
    }

    fn choose(&mut self, id: &str) -> Result<Presentation, DiscError> {
        self.0.choose(id).map_err(DiscError::from)
    }
}
