// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the uninstaller asks and says. `build.rs` reads this file too: of the player's translations it puts only these
//! texts in the program.

/// Marks a text for the translators, as the player's own `later!` does.
macro_rules! later {
    ($english:literal) => {
        $english
    };
}

pub const TITLE: &str = later!("Uninstall WittyMediaPlayer");
pub const NOTHING: &str = later!("Nothing of WittyMediaPlayer was found on this computer.");
pub const REMOVE: &str = later!(
    "Remove WittyMediaPlayer from this computer?\n\n\
     This closes it if it's open, and removes the program, its shortcuts and the file types it was set to open.\n\n\
     Your movies, music and discs, and the CDs and disc images you copied, are never touched."
);
pub const DATA: &str = later!(
    "Also delete your settings, and the disc modules it downloaded?\n\n\
     That's your volume, theme and window size, the themes you imported, and any newer WittyDVD or WittyBluray ({size}). \
     The player keeps no logs and no caches of its own.\n\n\
     Choose Yes for a full clean-up. Choose No to keep them, so they're still there if you install it again."
);
pub const NO_PERMISSION: &str = later!(
    "WittyMediaPlayer wasn't removed. It needs an administrator's permission, and that wasn't given."
);
pub const NOT_REMOVED: &str = later!("WittyMediaPlayer wasn't removed.");
pub const REMOVED: &str = later!("WittyMediaPlayer was removed.");
pub const MOSTLY: &str =
    later!("Most of WittyMediaPlayer was removed, but some of it couldn't be.");
pub const LIST: &str = later!("The full list is in this file:");

/// All of them.
pub const ALL: &[&str] = &[
    TITLE,
    NOTHING,
    REMOVE,
    DATA,
    NO_PERMISSION,
    NOT_REMOVED,
    REMOVED,
    MOSTLY,
    LIST,
];
