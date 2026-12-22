// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Looking at a Windows computer for what's ours. This is plain logic over an [`Env`], so it runs
//! and is tested on any system.

use std::fs;
use std::io::{BufRead, BufReader};
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use crate::data::{SCRIPT_SETTINGS_FOLDER, plan_user_folders};
use crate::paths::{self, clean, join};
use crate::plan::{Env, Group, Plan, Step, file_item, new_item};
use crate::registry::{SHELL_FOLDERS_KEY, UNINSTALL_KEY, plan_registry, program_folders};
use crate::texts;
use crate::words::tr;

pub(crate) const APP_NAME: &str = "WittyMediaPlayer";

/// Names the file in a program folder that lists the folder's files. The build writes it, and
/// it's how a folder is known to be ours: nothing else in a folder is ever removed.
pub const PACKAGE_LIST: &str = "package-files.txt";

/// Its first line.
pub const PACKAGE_LIST_HEADER: &str = "# WittyMediaPlayer package files";

/// Reads a program folder's list of its files, as slash paths relative to it. It fails if the
/// folder has no list, or one that names anything outside the folder.
pub fn read_package_list(dir: &str) -> Result<Vec<String>, String> {
    let f = fs::File::open(join(&[dir, PACKAGE_LIST])).map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(f).lines();
    match lines.next() {
        Some(Ok(first)) if first.trim() == PACKAGE_LIST_HEADER => {}
        Some(Err(e)) => return Err(e.to_string()),
        _ => return Err("it isn't a list of WittyMediaPlayer's files".into()),
    }
    let mut out = Vec::new();
    for line in lines {
        let line = line.map_err(|e| e.to_string())?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !paths::is_local(line) {
            return Err(format!("it names \"{line}\", outside the folder"));
        }
        out.push(line.to_string());
    }
    if out.is_empty() {
        return Err("it's empty".into());
    }
    Ok(out)
}

/// Adds what's ours in a folder holding the program, if it can vouch for it.
fn plan_program_folder(pl: &mut Plan, dir: &str, admin: bool) {
    if dir.is_empty() || !paths::is_dir(dir) || !pl.first(dir) {
        return;
    }
    let Ok(files) = read_package_list(dir) else {
        pl.keep(
            dir,
            "it doesn't have WittyMediaPlayer's list of its files in it, so it was left alone",
        );
        return;
    };
    let ours: std::collections::HashSet<String> = files.iter().map(|f| f.to_lowercase()).collect();
    let mut size = 0u64;
    for f in &files {
        if let Ok(st) = fs::symlink_metadata(join(&[dir, &paths::from_slash(f)]))
            && st.is_file()
        {
            size += st.len();
        }
    }
    let mut strangers = Vec::new();
    paths::walk_files(dir, &mut |p| {
        let rel = p
            .strip_prefix(dir)
            .unwrap_or(p)
            .trim_start_matches(std::path::MAIN_SEPARATOR);
        if !ours.contains(&paths::to_slash(rel).to_lowercase()) {
            strangers.push(p.to_string());
        }
    });
    for p in strangers {
        pl.keep(&p, "it wasn't made by WittyMediaPlayer");
    }
    let (d1, d2) = (dir.to_string(), dir.to_string());
    let mut it = new_item(
        "program files",
        dir,
        Group::Program,
        admin,
        Step::Files,
        Rc::new(move || remove_listed(&d1, &files)),
    );
    it.bytes = size;
    it.gone = Some(Rc::new(move || !paths::exists(&d2)));
    pl.add(it);
}

/// Removes the files on a package's list, then whichever of their folders are now empty, deepest
/// first, and then the folder itself if nothing is left in it.
fn remove_listed(dir: &str, files: &[String]) -> Result<(), String> {
    let mut failed: Vec<&str> = Vec::new();
    let mut folders = std::collections::BTreeSet::new();
    for f in files {
        let p = join(&[dir, &paths::from_slash(f)]);
        if let Err(e) = paths::remove(&p)
            && !paths::is_not_found(&e)
        {
            failed.push(f);
        }
        let mut d = f.as_str();
        while let Some((parent, _)) = d.rsplit_once('/') {
            folders.insert(parent.to_string());
            d = parent;
        }
    }
    let mut folders: Vec<String> = folders.into_iter().collect();
    folders.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for d in folders {
        let _ = paths::remove(&join(&[dir, &paths::from_slash(&d)]));
    }
    if !paths::not_empty(dir)
        && let Err(e) = paths::remove(dir)
        && !paths::is_not_found(&e)
    {
        return Err(e.to_string());
    }
    if let Some(first) = failed.first() {
        return Err(tr(texts::LOCKED)
            .replace("{n}", &failed.len().to_string())
            .replace("{first}", first));
    }
    Ok(())
}

pub(crate) fn plan_windows(e: &Env, pl: &mut Plan) {
    let tool = |n: &str| join(&[&e.getenv("SystemRoot"), "System32", n]);
    let program_files = join(&[&e.getenv("ProgramFiles"), APP_NAME]);
    let (local_app, roaming) = (e.getenv("LOCALAPPDATA"), e.getenv("APPDATA"));
    let per_user = join(&[&local_app, "Programs", APP_NAME]);

    // What runs: a file in use can't be removed.
    let mut seen_run = std::collections::HashSet::new();
    for dir in program_folders(e) {
        if dir.is_empty() || !seen_run.insert(dir.to_lowercase()) || !paths::is_dir(&dir) {
            continue;
        }
        let sys = e.sys.clone();
        let d = dir.clone();
        pl.add(new_item(
            "anything running from",
            &dir,
            Group::Program,
            false,
            Step::Stop,
            Rc::new(move || {
                sys.stop_programs_in(&d);
                Ok(())
            }),
        ));
    }

    // The installer takes out what it put in, first: its database has to agree.
    for hive in ["HKLM", "HKCU"] {
        if let Some(code) = e.sys.reg_value(hive, UNINSTALL_KEY, "ProductCode")
            && code.starts_with('{')
        {
            let (sys, msiexec, c) = (e.sys.clone(), tool("msiexec.exe"), code.clone());
            pl.add(new_item(
                "Windows Installer product",
                &code,
                Group::Program,
                hive == "HKLM",
                Step::Installer,
                Rc::new(move || run_msi(sys.as_ref(), &msiexec, &c)),
            ));
        }
    }

    plan_registry(e, pl);

    // Shortcuts, in this account and for everyone.
    let desktop = join(&[&e.getenv("USERPROFILE"), "Desktop"]);
    let lnk = format!("{APP_NAME}.lnk");
    let mut shortcuts: Vec<(String, bool)> = vec![
        (
            join(&[
                &roaming,
                "Microsoft",
                "Windows",
                "Start Menu",
                "Programs",
                &lnk,
            ]),
            false,
        ),
        (
            join(&[
                &e.getenv("ProgramData"),
                "Microsoft",
                "Windows",
                "Start Menu",
                "Programs",
                &lnk,
            ]),
            true,
        ),
        (join(&[&desktop, &lnk]), false),
        (join(&[&e.getenv("PUBLIC"), "Desktop", &lnk]), true),
    ];
    // A desktop can have been moved, to OneDrive for one.
    if let Some(d) = e.sys.reg_value("HKCU", SHELL_FOLDERS_KEY, "Desktop")
        && !d.is_empty()
        && !paths::same_path(&d, &desktop)
    {
        shortcuts.push((join(&[&d, &lnk]), false));
    }
    for (path, admin) in shortcuts {
        if paths::exists(&path) {
            pl.add(file_item("shortcut", &path, Group::Program, admin));
        }
    }

    // The program, wherever it is. Where the installer says it put it goes first, as that's right
    // about who can remove it.
    if let Some(d) = e.sys.reg_value("HKCU", UNINSTALL_KEY, "InstallLocation")
        && !d.is_empty()
    {
        let d = clean(&d);
        let admin = paths::same_path(&d, &program_files);
        plan_program_folder(pl, &d, admin);
    }
    if let Some(d) = e.sys.reg_value("HKLM", UNINSTALL_KEY, "InstallLocation")
        && !d.is_empty()
    {
        plan_program_folder(pl, &clean(&d), true);
    }
    plan_program_folder(pl, &program_files, true);
    plan_program_folder(pl, &per_user, false);
    plan_program_folder(pl, &e.self_root, false);

    // Settings and modules.
    plan_user_folders(pl, &local_app, &roaming);
    let temp = e.getenv("TEMP");
    if !temp.is_empty() {
        let d = join(&[&temp, SCRIPT_SETTINGS_FOLDER]);
        if paths::is_dir(&d) {
            pl.add(file_item(
                "settings from an automated check",
                &d,
                Group::Data,
                false,
            ));
        }
    }

    // Other accounts on this computer used the player too. An administrator can clear their shortcuts, which
    // would point at nothing. Their settings are theirs: nobody was asked about them.
    let profile = e.getenv("USERPROFILE");
    if !e.is_admin || profile.is_empty() {
        return;
    }
    let users = paths::dir_of(&profile);
    let Ok(entries) = paths::read_dir_sorted(&users) else {
        return;
    };
    for (name, kind) in entries {
        let base = join(&[&users, &name]);
        if !kind.is_dir() || paths::same_path(&base, &profile) {
            continue;
        }
        let theirs = join(&[&base, "AppData", "Roaming", APP_NAME]);
        if paths::is_dir(&theirs) {
            pl.keep(&theirs, "it is another person's settings");
        }
        for s in [
            join(&[
                &base,
                "AppData",
                "Roaming",
                "Microsoft",
                "Windows",
                "Start Menu",
                "Programs",
                &lnk,
            ]),
            join(&[&base, "Desktop", &lnk]),
        ] {
            if paths::exists(&s) {
                pl.add(file_item("shortcut", &s, Group::Program, true));
            }
        }
    }
}

/// How long to wait for another install to finish, which Windows Installer won't run beside.
pub(crate) const MSI_BUSY_TRIES: u32 = 24;
pub(crate) const MSI_BUSY_WAIT: Duration = Duration::from_secs(5);

thread_local! {
    /// Tests make the wait short.
    pub(crate) static MSI_WAIT: std::cell::Cell<Duration> = const { std::cell::Cell::new(MSI_BUSY_WAIT) };
}

/// The number after `exit status` in an error, if it's there.
fn exit_status(err: &str) -> Option<&str> {
    let tail = &err[err.find("exit status ")? + "exit status ".len()..];
    let end = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    (end > 0).then(|| &tail[..end])
}

/// Removes the product. Its exit code says more than yes or no.
fn run_msi(sys: &dyn crate::plan::System, msiexec: &str, code: &str) -> Result<(), String> {
    let mut attempt = 0;
    loop {
        let err = match sys.run(msiexec, &["/x", code, "/qn", "/norestart"]) {
            Ok(_) => return Ok(()),
            Err(e) => e,
        };
        let Some(status) = exit_status(&err) else {
            return Err(err);
        };
        match status {
            // It wasn't installed after all, or it's gone and a restart will finish it.
            "1605" | "1614" | "3010" | "1641" => return Ok(()),
            "1618" => {
                if attempt < MSI_BUSY_TRIES {
                    attempt += 1;
                    thread::sleep(MSI_WAIT.with(|w| w.get()));
                    continue;
                }
                return Err("another installation was running, and didn't finish in time".into());
            }
            "1602" => return Err("that was cancelled".into()),
            other => return Err(tr(texts::INSTALLER).replace("{code}", other)),
        }
    }
}
