// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `wittymediaplayer-uninstall`: the uninstaller, `Uninstall WittyMediaPlayer.exe`, which Installed
//! apps points at. The work is in the library.
//!
//! ```text
//! Uninstall WittyMediaPlayer.exe                 asks
//! Uninstall WittyMediaPlayer.exe /S              silently, keeps settings and modules
//! Uninstall WittyMediaPlayer.exe /S /RemoveData  silently, a full clean-up
//! ```
//!
//! It asks first, running unprivileged from wherever it is. The work is then done by a worker,
//! which may need raising to an administrator, and runs from a copy in the temp folder, since a
//! running program can't be deleted on Windows.

// No console of its own, so that one doesn't flash up behind its dialogs.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::process::exit;

use wmp_uninstall::dialog::{attach_console, confirm, show};
use wmp_uninstall::texts::{self, TITLE};
use wmp_uninstall::words::tr;
use wmp_uninstall::{
    Args, Group, USAGE, current_user_sid, dry_run, execute, here, make_plan, parse_args,
    remove_self_later, report_path, shorten, size, start_worker, wait_for_process, write_report,
};

fn main() {
    attach_console();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = match parse_args(&argv) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("{err}");
            // The arguments weren't read, so ask nothing and show the problem unless /S was given.
            if !argv.iter().any(|v| {
                matches!(
                    v.trim_start_matches(['-', '/']).to_lowercase().as_str(),
                    "s" | "yes"
                )
            }) {
                show(tr(TITLE), &format!("{err}\n\n{USAGE}"));
            }
            exit(2);
        }
    };
    if a.help {
        print!("{USAGE}");
        return;
    }
    let mut e = here(&a.user_sid);
    if !a.program_folder.is_empty() {
        e.self_root = a.program_folder.clone();
    }
    e.for_the_asker(&a);
    if a.stop_programs {
        // The installer's own step, before it replaces or removes the files in this folder.
        if !e.self_root.is_empty() {
            e.sys.stop_programs_in(&e.self_root);
        }
    } else if a.dry_run {
        let out = dry_run(&make_plan(&e));
        print!("{out}");
        if !a.report.is_empty()
            && let Err(err) = std::fs::write(&a.report, &out)
        {
            eprintln!("{err}");
            exit(1);
        }
    } else if a.worker {
        if a.parent != 0 {
            wait_for_process(a.parent);
        }
        exit(work(&e, &a));
    } else {
        exit(ask(&e, a));
    }
}

/// The part a person sees first.
fn ask(e: &wmp_uninstall::Env, mut a: Args) -> i32 {
    let pl = make_plan(e);
    if pl.items.is_empty() {
        if !a.yes {
            show(tr(TITLE), tr(texts::NOTHING));
        }
        return 0;
    }
    if !a.yes {
        if !confirm(tr(TITLE), tr(texts::REMOVE)) {
            return 1;
        }
        if !a.keep_data && !a.options.remove_data && pl.has(Group::Data) {
            a.options.remove_data = confirm(
                tr(TITLE),
                &tr(texts::DATA).replace("{size}", &size(pl.bytes(Group::Data))),
            );
        }
    }
    a.program_folder = e.self_root.clone();
    if a.report.is_empty() {
        a.report = report_path();
    }
    a.parent = std::process::id();
    a.unattended = a.yes;
    let elevate = pl.needs_admin(a.options) && !e.is_admin;
    if elevate {
        a.user_sid = current_user_sid();
        a.user_profile = e.getenv("USERPROFILE");
        a.app_data = e.getenv("APPDATA");
        a.local_app_data = e.getenv("LOCALAPPDATA");
    }
    if let Err(err) = start_worker(&a.flags(), elevate) {
        if !a.yes {
            if elevate {
                show(tr(TITLE), tr(texts::NO_PERMISSION));
            } else {
                show(tr(TITLE), &format!("{}\n\n{err}", tr(texts::NOT_REMOVED)));
            }
        } else {
            eprintln!("{err}");
        }
        return 1;
    }
    0
}

/// Removes everything, and says what happened.
fn work(e: &wmp_uninstall::Env, a: &Args) -> i32 {
    let res = execute(&make_plan(e), a.options);
    let report_err = write_report(&a.report, &res);
    remove_self_later();
    let code = i32::from(!res.ok());
    if a.unattended {
        return code;
    }
    let mut text = if res.ok() {
        tr(texts::REMOVED).to_string()
    } else {
        tr(texts::MOSTLY).to_string()
    };
    text.push_str("\n\n");
    text.push_str(&shorten(&res.summary(), 24));
    if !a.report.is_empty() && report_err.is_ok() {
        text.push_str(&format!("\n\n{}\n{}", tr(texts::LIST), a.report));
    }
    show(tr(TITLE), &text);
    code
}
