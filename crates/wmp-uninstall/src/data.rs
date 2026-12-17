// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the player keeps for itself: settings, and the modules it downloaded.

use crate::paths::{self, join};
use crate::plan::{Group, Plan, empty_folder_item, file_item};
use crate::windows::APP_NAME;

/// Everything the player creates in `%APPDATA%\WittyMediaPlayer`, which is where an INI file of
/// its settings is kept. Only what's on these lists is removed. A test reads the source and fails
/// if the player starts writing somewhere new.
pub const SETTINGS_ENTRIES: &[(&str, &str)] = &[
    ("WittyMediaPlayer.ini", "settings"),
    ("WittyMediaPlayer.ini.lock", "settings"),
    ("themes", "themes you imported"),
];

/// Everything the player creates in `%LOCALAPPDATA%\WittyMediaPlayer`.
pub const LOCAL_ENTRIES: &[(&str, &str)] = &[("modules", "disc modules it downloaded")];

/// The modules the player can download. A folder of modules the player was told to use by
/// `WMP_DATA` is only taken for ours if it holds nothing else.
pub const MODULE_IDS: &[&str] = &["wittydvd", "wittybluray"];

/// Where an automated check (`--script`) keeps its settings, in the temp folder.
pub const SCRIPT_SETTINGS_FOLDER: &str = "wittymediaplayer-script-settings";

/// The copy written before a new settings file is put in place:
/// `WittyMediaPlayer.ini.` and six letters or digits, in any case.
fn is_settings_temp(name: &str) -> bool {
    let prefix = "WittyMediaPlayer.ini.";
    let lower = name.to_lowercase();
    match lower.strip_prefix(&prefix.to_lowercase()) {
        Some(tail) => tail.len() == 6 && tail.chars().all(|c| c.is_ascii_alphanumeric()),
        None => false,
    }
}

/// Adds what's ours in one account's folders.
pub(crate) fn plan_user_folders(pl: &mut Plan, local_app: &str, roaming: &str, admin: bool) {
    plan_known(pl, &join(&[roaming, APP_NAME]), SETTINGS_ENTRIES, true, admin);
    plan_known(pl, &join(&[local_app, APP_NAME]), LOCAL_ENTRIES, false, admin);
}

/// Adds the known names in a folder of ours, and reports anything else in it as left.
fn plan_known(pl: &mut Plan, dir: &str, known: &[(&str, &str)], settings_temp: bool, admin: bool) {
    let Ok(entries) = paths::read_dir_sorted(dir) else { return };
    if !pl.first(dir) {
        return;
    }
    for (name, _) in entries {
        let p = join(&[dir, &name]);
        let mut what = lookup(known, &name);
        if what.is_none() && settings_temp && is_settings_temp(&name) {
            what = Some("settings");
        }
        match what {
            Some(w) => pl.add(file_item(w, &p, Group::Data, admin)),
            None => pl.keep(&p, "it wasn't made by WittyMediaPlayer"),
        }
    }
    pl.add(empty_folder_item(dir, Group::Data, admin));
}

fn lookup<'a>(known: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    known.iter().find(|(k, _)| k.eq_ignore_ascii_case(name) || k.to_lowercase() == name.to_lowercase()).map(|(_, v)| *v)
}

/// For a player that was told to keep its modules elsewhere by `WMP_DATA`. The folder itself was
/// someone's choice, so it stays.
pub(crate) fn plan_modules_override(pl: &mut Plan, data_dir: &str) {
    let dir = join(&[data_dir, "modules"]);
    let Ok(entries) = paths::read_dir_sorted(&dir) else { return };
    if !pl.first(&dir) {
        return;
    }
    if entries.iter().any(|(name, _)| !MODULE_IDS.contains(&name.to_lowercase().as_str())) {
        pl.keep(&dir, "it has more in it than WittyMediaPlayer's modules");
        return;
    }
    pl.add(file_item("disc modules it downloaded", &dir, Group::Data, false));
}
