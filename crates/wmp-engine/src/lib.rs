//! WittyMediaPlayer's engine: discs, drives, copying and the pages about them.
//!
//! Disc engines run in a program of their own ([`remote`]), held down by the system and with a time limit on every
//! call ([`guard`]), so a hostile disc can't take the window down. Nothing here has network code: `wmp-updater` is the only crate that does.

pub mod cd;
pub mod disc;
pub mod drives;
pub mod guard;
pub mod helper;
pub mod imaging;
#[cfg(target_os = "macos")]
mod javastarter;
pub mod modupdate;
pub mod pages;
pub mod remote;

use std::path::{Path, PathBuf};

/// Where one of the player's other programs is: in a `bin` folder beside this one (Windows, and Linux's
/// `usr/bin/bin`), in the app's `Helpers` folder (macOS), or beside this one (a build). Nowhere else is looked. When
/// it is in none of them, where it should have been.
pub fn program(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().unwrap_or(Path::new("."));
    [
        dir.join("bin").join(name),
        dir.join("../Helpers").join(name),
        dir.join(name),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .unwrap_or_else(|| dir.join(name))
}
