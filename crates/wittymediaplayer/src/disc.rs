//! Discs: opening a DVD or Blu-ray, its menus and chapters, and the disc keys. The disc phase fills this in; until
//! then every entry point is here, compiles, and says so plainly instead of doing nothing.

use serde_json::Value;
use wmp_core::menus::Command as Menu;

use crate::app::Player;

impl Player {
    /// A disc (a drive, a folder or an image) the engine opened. `reply` is the engine's answer: kind, info, first
    /// presentation and guide.
    pub(crate) fn open_disc(&mut self, _path: &str, _reply: &Value) {
        self.engine.close();
        self.status("");
        self.go_home();
        self.not_yet("Playing discs");
    }

    /// A disc's menu entry, chapter button or key.
    pub(crate) fn disc_command(&mut self, _command: &Menu) {
        // With no disc open there is nothing to do: the entries are disabled then.
    }
}
