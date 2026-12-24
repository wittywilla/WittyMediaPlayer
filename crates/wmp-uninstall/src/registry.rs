// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The registry, as `packaging/windows/WittyMediaPlayer.wxs` writes it. Everything there is
//! removed by Windows Installer too, but this must find it all if that failed or ever went
//! missing: a test fills a fake registry from the `.wxs` and checks nothing is left.

use std::rc::Rc;

use crate::paths::join;
use crate::plan::{Env, Group, Plan, Step, System, new_item};
use crate::windows::APP_NAME;

/// The entry in Installed apps, with `ProductCode` in it.
pub const UNINSTALL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WittyMediaPlayer";
pub(crate) const APP_PATHS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\App Paths\WittyMediaPlayer.exe";
pub const PUBLISHER_KEY: &str = r"Software\WittyWilla";
pub(crate) const PRODUCT_KEY: &str = r"Software\WittyWilla\WittyMediaPlayer";
/// Where Qt keeps settings in the registry. The player uses an INI file and doesn't write here,
/// but it's our name, and a key can't be left by accident this way.
pub(crate) const QT_NATIVE_KEY: &str = r"Software\WittyMediaPlayer";
pub(crate) const REGISTERED_APPS: &str = r"Software\RegisteredApplications";
pub(crate) const CLASSES_KEY: &str = r"Software\Classes";
pub(crate) const APPLICATIONS_KEY: &str = r"Software\Classes\Applications\WittyMediaPlayer.exe";
pub(crate) const SHELL_FOLDERS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
pub(crate) const APP_PATHS_PARENT: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
pub(crate) const UNINSTALL_PARENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
pub(crate) const APPLICATIONS: &str = r"Software\Classes\Applications";
// What Windows itself notes about programs, for this account only.
pub(crate) const FILE_EXTS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";
pub(crate) const TOASTS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts";
pub(crate) const MUI_CACHE_KEY: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
pub const EXE_NAME: &str = "WittyMediaPlayer.exe";

/// What the installer can offer to open, by the type it registers: what the player's File, Open
/// takes, and a test holds this list, the `.wxs` and the window together.
pub const FILE_TYPES: &[(&str, &[&str])] = &[
    (
        "WittyMediaPlayer.Video",
        &[
            ".mkv", ".mk3d", ".mp4", ".m4v", ".mov", ".qt", ".avi", ".divx", ".webm", ".ts",
            ".m2ts", ".mts", ".m2t", ".tp", ".trp", ".mpg", ".mpeg", ".mpe", ".m1v", ".m2v",
            ".vob", ".evo", ".wmv", ".asf", ".wtv", ".flv", ".f4v", ".ogv", ".ogm", ".3gp",
            ".3g2", ".mj2", ".mxf", ".gxf", ".nut", ".rm", ".rmvb", ".ivf", ".y4m", ".h261",
            ".h263", ".h264", ".264", ".avc", ".h265", ".265", ".hevc", ".h266", ".266", ".vvc",
            ".vc1", ".obu", ".drc", ".av1", ".dv", ".nsv", ".nuv", ".roq", ".bik", ".bk2",
            ".smk", ".mve", ".flc", ".fli", ".ismv", ".mod", ".tod", ".pva", ".ty", ".amv",
            ".xmv", ".thp", ".usm",
        ],
    ),
    (
        "WittyMediaPlayer.Music",
        &[
            ".mp3", ".mp2", ".mp1", ".mpa", ".m2a", ".flac", ".wav", ".w64", ".rf64", ".m4a",
            ".m4b", ".m4r", ".aac", ".adts", ".loas", ".latm", ".ogg", ".oga", ".opus", ".spx",
            ".wma", ".aiff", ".aif", ".aifc", ".afc", ".caf", ".ape", ".wv", ".tta", ".tak",
            ".mpc", ".shn", ".ac3", ".eac3", ".ec3", ".ac4", ".dts", ".dtshd", ".thd", ".truehd",
            ".mlp", ".amr", ".awb", ".au", ".snd", ".voc", ".ra", ".dsf", ".dff", ".mka",
            ".gsm", ".ilbc", ".lbc", ".c2", ".aa3", ".oma", ".at3", ".qcp", ".s3m", ".xm",
            ".it", ".mptm", ".stm", ".mtm", ".med", ".okt", ".ult", ".nsf", ".nsfe", ".spc",
            ".vgm", ".vgz", ".gbs", ".hes", ".kss", ".ay", ".gym", ".adx", ".aix",
        ],
    ),
    (
        "WittyMediaPlayer.Disc",
        &[
            ".iso", ".img", ".udf", ".cue", ".bin", ".mds", ".toc", ".ccd", ".nrg", ".chd",
        ],
    ),
];

/// "Play with WittyMediaPlayer" on folders and drives: our own key under each, beside the system's verbs.
pub(crate) const FOLDER_VERBS: &[&str] = &[
    r"Software\Classes\Directory\shell\WittyMediaPlayer",
    r"Software\Classes\Drive\shell\WittyMediaPlayer",
];

/// The extensions of one type, when it's one of ours.
pub fn extensions_of(prog_id: &str) -> Option<&'static [&'static str]> {
    FILE_TYPES
        .iter()
        .find(|(id, _)| *id == prog_id)
        .map(|(_, e)| *e)
}

/// Every type in one list.
pub fn all_exts() -> Vec<&'static str> {
    FILE_TYPES
        .iter()
        .flat_map(|(_, l)| l.iter().copied())
        .collect()
}

/// The kind of what [`find_windows_notes`] finds.
pub(crate) const NOTED: &str = "what Windows noted about it";

type Undo = Box<dyn Fn() -> Result<(), String>>;

pub(crate) fn plan_registry(e: &Env, pl: &mut Plan) {
    for hive in ["HKCU", "HKLM"] {
        let admin = hive == "HKLM";
        for (kind, key) in [
            ("Installed apps entry", UNINSTALL_KEY),
            ("the program's own registry key", PRODUCT_KEY),
            ("Run box entry", APP_PATHS_KEY),
            ("Open with entry", APPLICATIONS_KEY),
        ] {
            add_key(e, pl, kind, hive, key, Group::Program, admin);
        }
        for (prog_id, _) in FILE_TYPES {
            add_key(
                e,
                pl,
                "file type",
                hive,
                &format!(r"{CLASSES_KEY}\{prog_id}"),
                Group::Program,
                admin,
            );
        }
        for key in FOLDER_VERBS {
            add_key(e, pl, "folder menu entry", hive, key, Group::Program, admin);
        }
        add_key(e, pl, "settings", hive, QT_NATIVE_KEY, Group::Data, admin);
        if e.sys.reg_value(hive, REGISTERED_APPS, APP_NAME).is_some() {
            let (s1, s2) = (e.sys.clone(), e.sys.clone());
            let mut it = new_item(
                "Default apps entry",
                &format!(r"{hive}\{REGISTERED_APPS}\{APP_NAME}"),
                Group::Program,
                admin,
                Step::Files,
                Rc::new(move || s1.reg_delete_value(hive, REGISTERED_APPS, APP_NAME)),
            );
            it.gone = Some(Rc::new(move || {
                s2.reg_value(hive, REGISTERED_APPS, APP_NAME).is_none()
            }));
            pl.add(it);
        }
        if has_open_with(e, hive) {
            let s = e.sys.clone();
            pl.add(new_item(
                "Open with file types",
                &format!(r"{hive}\{CLASSES_KEY}\<type>\OpenWithProgids"),
                Group::Program,
                admin,
                Step::Files,
                Rc::new(move || remove_open_with(s.as_ref(), hive)),
            ));
        }
        // Ours went, so if nothing is left under the publisher's key, that goes as well. In this
        // account's registry the keys that held ours may only have been there for that. The
        // computer's have always been there, for everything else on it.
        if e.sys.reg_key_exists(hive, PRODUCT_KEY) || e.sys.reg_key_exists(hive, UNINSTALL_KEY) {
            let mut keys = vec![PUBLISHER_KEY];
            if hive == "HKCU" {
                keys.extend([
                    REGISTERED_APPS,
                    APPLICATIONS,
                    APP_PATHS_PARENT,
                    UNINSTALL_PARENT,
                    r"Software\Classes\Directory\shell",
                    r"Software\Classes\Directory",
                    r"Software\Classes\Drive\shell",
                    r"Software\Classes\Drive",
                ]);
            }
            for key in keys {
                let s = e.sys.clone();
                pl.add(new_item(
                    "registry key",
                    &format!(r"{hive}\{key}"),
                    Group::Program,
                    admin,
                    Step::EmptyFolders,
                    Rc::new(move || prune_key(s.as_ref(), hive, key)),
                ));
            }
        }
    }
    let notes = find_windows_notes(e, &program_folders(e));
    if !notes.is_empty() {
        let name = crate::words::tr(crate::texts::NOTES).replace("{n}", &notes.len().to_string());
        pl.add(new_item(
            NOTED,
            &name,
            Group::Program,
            false,
            Step::Files,
            Rc::new(move || {
                let mut first = Ok(());
                for n in &notes {
                    if let Err(err) = n()
                        && first.is_ok()
                    {
                        first = Err(err);
                    }
                }
                first
            }),
        ));
    }
}

/// Adds a key that's entirely ours, if it's there.
fn add_key(
    e: &Env,
    pl: &mut Plan,
    kind: &str,
    hive: &'static str,
    key: &str,
    g: Group,
    admin: bool,
) {
    if !e.sys.reg_key_exists(hive, key) {
        return;
    }
    let (s1, s2) = (e.sys.clone(), e.sys.clone());
    let (k1, k2) = (key.to_string(), key.to_string());
    let mut it = new_item(
        kind,
        &format!(r"{hive}\{key}"),
        g,
        admin,
        Step::Files,
        Rc::new(move || s1.reg_delete_tree(hive, &k1)),
    );
    it.gone = Some(Rc::new(move || !s2.reg_key_exists(hive, &k2)));
    pl.add(it);
}

fn has_open_with(e: &Env, hive: &str) -> bool {
    FILE_TYPES.iter().any(|(prog_id, exts)| {
        exts.iter().any(|ext| {
            e.sys
                .reg_value(
                    hive,
                    &format!(r"{CLASSES_KEY}\{ext}\OpenWithProgids"),
                    prog_id,
                )
                .is_some()
        })
    })
}

/// Takes this program out of each file type's Open with list. Other programs in the list stay,
/// and so does the file type, unless taking this out left it with nothing at all.
fn remove_open_with(sys: &dyn System, hive: &str) -> Result<(), String> {
    let mut errs: Vec<String> = Vec::new();
    for (prog_id, exts) in FILE_TYPES {
        for ext in *exts {
            let key = format!(r"{CLASSES_KEY}\{ext}\OpenWithProgids");
            if let Err(err) = sys.reg_delete_value(hive, &key, prog_id) {
                errs.push(err);
                continue;
            }
            if let Err(err) = prune_key(sys, hive, &key) {
                errs.push(err);
            }
            if let Err(err) = prune_key(sys, hive, &format!(r"{CLASSES_KEY}\{ext}")) {
                errs.push(err);
            }
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("\n"))
    }
}

/// Removes a key that has nothing in it. A default value counts as something. Only what's in the
/// plan's own list of names is ever asked about.
pub(crate) fn prune_key(sys: &dyn System, hive: &str, key: &str) -> Result<(), String> {
    if !sys.reg_key_exists(hive, key)
        || !sys.reg_value_names(hive, key).is_empty()
        || !sys.reg_subkeys(hive, key).is_empty()
    {
        return Ok(());
    }
    sys.reg_delete_tree(hive, key)
}

/// Everywhere the program may be: the usual two, this copy, and where the installer says it put it.
pub(crate) fn program_folders(e: &Env) -> Vec<String> {
    let mut out: Vec<String> = [
        join(&[&e.getenv("ProgramFiles"), APP_NAME]),
        join(&[&e.getenv("LOCALAPPDATA"), "Programs", APP_NAME]),
        e.self_root.clone(),
    ]
    .into_iter()
    .filter(|d| !d.is_empty())
    .collect();
    for hive in ["HKCU", "HKLM"] {
        if let Some(d) = e.sys.reg_value(hive, UNINSTALL_KEY, "InstallLocation")
            && !d.is_empty()
        {
            out.push(crate::paths::clean(&d));
        }
    }
    out
}

/// Says a progid, as Windows writes it, is this program's.
fn ours(prog_id: &str) -> bool {
    extensions_of(prog_id).is_some()
        || prog_id.eq_ignore_ascii_case(&format!(r"Applications\{EXE_NAME}"))
}

/// Finds what File Explorer wrote about this program once people used it: its place in Open with
/// lists, a default someone chose for it, the "new app" notices and the cached name of its file.
/// Each is a removal to do. Windows' own history of what was opened isn't ours.
fn find_windows_notes(e: &Env, folders: &[String]) -> Vec<Undo> {
    const HIVE: &str = "HKCU";
    let mut out: Vec<Undo> = Vec::new();
    let sys = &e.sys;
    let del_value = |out: &mut Vec<Undo>, key: &str, name: &str| {
        let (s, k, n) = (sys.clone(), key.to_string(), name.to_string());
        out.push(Box::new(move || s.reg_delete_value(HIVE, &k, &n)));
    };
    for ext in all_exts() {
        let base = format!(r"{FILE_EXTS_KEY}\{ext}");
        let with_progids = format!(r"{base}\OpenWithProgids");
        for name in sys.reg_value_names(HIVE, &with_progids) {
            if ours(&name) {
                del_value(&mut out, &with_progids, &name);
            }
        }
        // A default that points at a program that's gone only makes Windows ask, but it's ours.
        let choice = format!(r"{base}\UserChoice");
        if sys
            .reg_value(HIVE, &choice, "ProgId")
            .is_some_and(|id| ours(&id))
        {
            let s = sys.clone();
            out.push(Box::new(move || s.reg_delete_tree(HIVE, &choice)));
        }
        let list_key = format!(r"{base}\OpenWithList");
        for letter in sys.reg_value_names(HIVE, &list_key) {
            let v = sys.reg_value(HIVE, &list_key, &letter).unwrap_or_default();
            if v.eq_ignore_ascii_case(EXE_NAME) {
                let (s, k) = (sys.clone(), list_key.clone());
                out.push(Box::new(move || {
                    remove_from_mru(s.as_ref(), HIVE, &k, &letter)
                }));
            }
        }
    }
    for name in sys.reg_value_names(HIVE, TOASTS_KEY) {
        if let Some((id, _)) = name.split_once('_')
            && ours(id)
        {
            del_value(&mut out, TOASTS_KEY, &name);
        }
    }
    for name in sys.reg_value_names(HIVE, MUI_CACHE_KEY) {
        let lower = name.to_lowercase();
        if folders
            .iter()
            .any(|d| lower.starts_with(&format!("{}\\", d.to_lowercase())))
        {
            del_value(&mut out, MUI_CACHE_KEY, &name);
        }
    }
    out
}

/// Takes one lettered entry out of an Open with list, and out of the value that says what order
/// the letters go in.
fn remove_from_mru(sys: &dyn System, hive: &str, key: &str, letter: &str) -> Result<(), String> {
    sys.reg_delete_value(hive, key, letter)?;
    let Some(order) = sys.reg_value(hive, key, "MRUList") else {
        return Ok(());
    };
    sys.reg_set_value(hive, key, "MRUList", &order.replace(letter, ""))
}
