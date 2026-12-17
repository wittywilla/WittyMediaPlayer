//! The audio CD screen: its page, playing tracks, copying and naming. The CD phase fills this in.

use serde_json::Value;

use crate::app::Player;

impl Player {
    /// An audio CD the engine found at `path`; `cd` is its description.
    pub(crate) fn open_cd(&mut self, _path: &str, _cd: &Value) {
        self.engine.close();
        self.status("");
        self.go_home();
        self.not_yet("The CD screen");
    }
}
