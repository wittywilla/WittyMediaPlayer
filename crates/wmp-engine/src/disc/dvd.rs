//! WittyDVD, built in: `witty_dvd::player` behind the player's [`DiscEngine`].

use witty_dvd::player::{self as dvd, DvdSession};

use super::{
    DiscEngine, DiscError, DiscFs, DiscSession, Guide, Kind, ModuleInfo, Prefs, Presentation,
    session,
};

/// The version of WittyDVD the player is built with. It comes with a player update (RUST-PORT.md, decision 3).
pub const VERSION: &str = "0.10.0";

/// The built-in DVD engine.
pub struct Dvd;

impl DiscEngine for Dvd {
    fn kind(&self) -> Kind {
        Kind::Dvd
    }

    fn module(&self) -> ModuleInfo {
        ModuleInfo {
            id: super::MODULE_DVD.into(),
            name: "WittyDVD".into(),
            version: VERSION.into(),
        }
    }

    fn open(
        &self,
        fs: Box<dyn DiscFs>,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError> {
        Ok(Box::new(Open(dvd::open_session(fs, drive, prefs)?)))
    }

    fn check_protected(&self, fs: Box<dyn DiscFs>, drive: bool) -> Result<(), DiscError> {
        let label = fs.label().to_string();
        let opened =
            witty_dvd::Opened::from_fs(fs, &label).map_err(|e| DiscError::Failed(e.to_string()))?;
        dvd::check_protection(&opened, drive).map_err(DiscError::from)
    }
}

struct Open(DvdSession);

impl DiscSession for Open {
    fn contract(&mut self) -> &mut dyn session::Session {
        &mut self.0
    }

    fn guide(&mut self) -> Result<Guide, DiscError> {
        // The two guides are the same JSON (WittyDVD wrote its shape from the player's), so one becomes the other.
        let value =
            serde_json::to_value(self.0.guide()).map_err(|e| DiscError::Failed(e.to_string()))?;
        serde_json::from_value(value).map_err(|e| DiscError::Failed(e.to_string()))
    }

    fn choose(&mut self, id: &str) -> Result<Presentation, DiscError> {
        self.0.choose(id).map_err(DiscError::from)
    }
}
