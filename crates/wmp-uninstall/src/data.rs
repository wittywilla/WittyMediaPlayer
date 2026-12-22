// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the player keeps for itself: settings, and the modules it downloaded.

use crate::paths::{self, join};
use crate::plan::{Group, Plan, empty_folder_item, file_item};
use crate::windows::APP_NAME;

/// Everything the player creates in `%APPDATA%\WittyMediaPlayer`: its settings file, the copy
/// written while saving, the themes a person imported, and the folder Blu-ray Java menus write in. Only what's on these lists is removed.
/// A test reads the player's source and fails if it starts writing somewhere new.
pub const SETTINGS_ENTRIES: &[(&str, &str)] = &[
    ("settings.json", "settings"),
    ("settings.json.tmp", "settings"),
    ("themes", "themes you imported"),
    ("bdj", "what Blu-ray menus written in Java saved"),
];

/// What may be left in `%LOCALAPPDATA%\WittyMediaPlayer` by an older player, which downloaded
/// disc modules there. Newer ones are built in, so nothing new is written; this is leftover data.
pub const LOCAL_ENTRIES: &[(&str, &str)] =
    &[("modules", "disc modules an older version downloaded")];

/// Where an older version's automated check kept its settings, in the temp folder: leftover data.
pub const SCRIPT_SETTINGS_FOLDER: &str = "wittymediaplayer-script-settings";

/// Adds what's ours in the folders of the person who asked.
pub(crate) fn plan_user_folders(pl: &mut Plan, local_app: &str, roaming: &str) {
    plan_known(pl, &join(&[roaming, APP_NAME]), SETTINGS_ENTRIES);
    plan_known(pl, &join(&[local_app, APP_NAME]), LOCAL_ENTRIES);
}

/// Adds the known names in a folder of ours, and reports anything else in it as left.
fn plan_known(pl: &mut Plan, dir: &str, known: &[(&str, &str)]) {
    let Ok(entries) = paths::read_dir_sorted(dir) else {
        return;
    };
    if !pl.first(dir) {
        return;
    }
    for (name, _) in entries {
        let p = join(&[dir, &name]);
        match lookup(known, &name) {
            Some(w) => pl.add(file_item(w, &p, Group::Data, false)),
            None => pl.keep(&p, "it wasn't made by WittyMediaPlayer"),
        }
    }
    pl.add(empty_folder_item(dir, Group::Data, false));
}

fn lookup<'a>(known: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    known
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name) || k.to_lowercase() == name.to_lowercase())
        .map(|(_, v)| *v)
}
