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

// The list of what went and what stayed.
pub const REMOVED_LIST: &str = later!("Removed:");
pub const FAILED_LIST: &str = later!("Couldn't be removed:");
pub const KEPT_LIST: &str = later!("Left in place:");
pub const ONE_SHORTCUT: &str = later!("1 shortcut");
pub const SHORTCUTS: &str = later!("{n} shortcuts");
pub const REGISTRY: &str =
    later!("its entries in the registry, and the file types it was set to open");
pub const NOTES: &str = later!("{n} registry entries in HKCU");
pub const YOURS: &str = later!("you chose to keep it");
pub const LOCKED: &str = later!("{n} files were in use or locked, the first being {first}");
pub const INSTALLER: &str = later!("Windows Installer stopped with code {code}");

/// What is filled in: a translation has to have the same places.
#[allow(dead_code)]
pub const PLACES: &[&str] = &["{size}", "{n}", "{first}", "{code}"];

/// All of them. Those without a name are the kinds of things and the reasons in the list, which are English in the plan
/// and looked up when it is shown.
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
    REMOVED_LIST,
    FAILED_LIST,
    KEPT_LIST,
    ONE_SHORTCUT,
    SHORTCUTS,
    REGISTRY,
    NOTES,
    YOURS,
    LOCKED,
    INSTALLER,
    later!("program files"),
    later!("anything running from"),
    later!("Windows Installer product"),
    later!("shortcut"),
    later!("folder"),
    later!("settings"),
    later!("themes you imported"),
    later!("what Blu-ray menus written in Java saved"),
    later!("disc modules an older version downloaded"),
    later!("settings from an automated check"),
    later!("Installed apps entry"),
    later!("the program's own registry key"),
    later!("Run box entry"),
    later!("Open with entry"),
    later!("file type"),
    later!("folder menu entry"),
    later!("Default apps entry"),
    later!("Open with file types"),
    later!("registry key"),
    later!("what Windows noted about it"),
    later!("it doesn't have WittyMediaPlayer's list of its files in it, so it was left alone"),
    later!("it wasn't made by WittyMediaPlayer"),
    later!("it is another person's settings"),
    later!("another installation was running, and didn't finish in time"),
    later!("that was cancelled"),
];
