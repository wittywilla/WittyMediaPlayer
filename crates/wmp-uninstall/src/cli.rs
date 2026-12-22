// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! How the uninstaller is told what to do, and what it says back.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::plan::{Group, Options, Plan, UninstallResult};

/// How the uninstaller is told what to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub options: Options,
    /// The answer to the data question, given up front.
    pub keep_data: bool,
    /// Don't ask anything.
    pub yes: bool,
    /// Say what would go, and stop.
    pub dry_run: bool,
    /// Say how to use it.
    pub help: bool,
    /// Only close what's running from this folder: the installer asks this.
    pub stop_programs: bool,
    /// The folder a copy in the temp folder was started from.
    pub program_folder: String,
    /// The questions were asked: do the work.
    pub worker: bool,
    /// Write the result here as well.
    pub report: String,
    /// Nobody is there: a worker shows no dialog when it's done.
    pub unattended: bool,
    /// A worker waits for this process to end, so its file can go.
    pub parent: u32,
    /// The account that asked, when a worker was raised to an administrator.
    pub user_sid: String,
    /// That account's profile folder and its two application data folders: a worker raised with another
    /// account's password would otherwise look in that one's.
    pub user_profile: String,
    pub app_data: String,
    pub local_app_data: String,
}

/// How to use it, for `--help`.
pub const USAGE: &str = "Uninstall WittyMediaPlayer.exe                  asks first
Uninstall WittyMediaPlayer.exe /S               silently, keeps your settings and modules
Uninstall WittyMediaPlayer.exe /S /RemoveData   silently, a full clean-up

  /S, --yes             ask nothing. It returns at once and works in the background.
  /RemoveData           also delete settings and downloaded modules
  /KeepData             keep them, without being asked
  --dry-run             say what it would do, and change nothing
  --report <file>       write what it did to this file, which appears when it has finished
";

/// Reads `--name`, and `/Name` as Windows installers have them.
pub fn parse_args<S: AsRef<str>>(argv: &[S]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut i = 0;
    while i < argv.len() {
        let raw = argv[i].as_ref();
        let name = raw.trim_start_matches(['-', '/']).to_lowercase();
        let mut next = || -> Result<String, String> {
            i += 1;
            argv.get(i)
                .map(|v| v.as_ref().to_string())
                .ok_or_else(|| format!("{raw} needs a value"))
        };
        match name.as_str() {
            "uninstall" => {}
            "remove-data" | "removedata" => a.options.remove_data = true,
            "keep-data" | "keepdata" => a.keep_data = true,
            "yes" | "y" | "s" | "silent" | "quiet" | "q" => a.yes = true,
            "dry-run" | "dryrun" => a.dry_run = true,
            "help" | "h" | "?" => a.help = true,
            "stop-programs" => a.stop_programs = true,
            "worker" => a.worker = true,
            "unattended" => a.unattended = true,
            "program-folder" => a.program_folder = next()?,
            "report" => a.report = next()?,
            "user-sid" => a.user_sid = next()?,
            "user-profile" => a.user_profile = next()?,
            "app-data" => a.app_data = next()?,
            "local-app-data" => a.local_app_data = next()?,
            "parent" => {
                let v = next()?;
                a.parent = v.parse().map_err(|e| format!("{v}: {e}"))?;
            }
            _ => return Err(format!("unknown option {raw}")),
        }
        i += 1;
    }
    if a.options.remove_data && a.keep_data {
        return Err("/RemoveData and /KeepData can't go together".into());
    }
    Ok(a)
}

impl Args {
    /// The worker's command line for these answers.
    pub fn flags(&self) -> Vec<String> {
        let mut f: Vec<String> = vec!["--worker".into(), "--yes".into()];
        f.push(
            if self.options.remove_data {
                "--remove-data"
            } else {
                "--keep-data"
            }
            .into(),
        );
        if !self.program_folder.is_empty() {
            f.extend(["--program-folder".into(), self.program_folder.clone()]);
        }
        if !self.report.is_empty() {
            f.extend(["--report".into(), self.report.clone()]);
        }
        if !self.user_sid.is_empty() {
            f.extend(["--user-sid".into(), self.user_sid.clone()]);
        }
        for (name, folder) in [
            ("--user-profile", &self.user_profile),
            ("--app-data", &self.app_data),
            ("--local-app-data", &self.local_app_data),
        ] {
            if !folder.is_empty() {
                f.extend([name.into(), folder.clone()]);
            }
        }
        if self.parent != 0 {
            f.extend(["--parent".into(), self.parent.to_string()]);
        }
        if self.unattended {
            f.push("--unattended".into());
        }
        f
    }
}

/// A place for the list of what was removed that outlives everything removed. Its name is short
/// so that a dialog can show it whole, and a later uninstall replaces it.
pub fn report_path() -> String {
    let p: PathBuf = std::env::temp_dir().join("WittyMediaPlayer-uninstall.txt");
    p.to_string_lossy().into_owned()
}

/// Keeps the result where it was asked for. It appears all at once, so that a script waiting for
/// it knows the work is over.
pub fn write_report(path: &str, res: &UninstallResult) -> std::io::Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    let tmp = format!("{path}.part");
    std::fs::write(&tmp, res.report())?;
    std::fs::rename(&tmp, path)
}

/// What a plan would do, in plain words.
pub fn dry_run(pl: &Plan) -> String {
    let mut b = String::new();
    if pl.items.is_empty() {
        b.push_str("Nothing of WittyMediaPlayer was found on this computer.\n");
    } else {
        b.push_str("It would remove:\n");
        b.push_str(&pl.describe(Group::Program));
        if pl.has(Group::Data) {
            b.push_str("\nWith /RemoveData it would also remove:\n");
            b.push_str(&pl.describe(Group::Data));
        }
    }
    if !pl.kept.is_empty() {
        b.push_str("\nIt would leave in place:\n");
        for k in &pl.kept {
            let _ = writeln!(b, "  {}: {}", k.name, k.reason);
        }
    }
    b.push_str("\nNothing was changed.\n");
    b
}

/// Keeps a dialog on the screen: the full list is in the report.
pub fn shorten(s: &str, lines: usize) -> String {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if c == '\n' {
            n += 1;
            if n == lines {
                return format!("{}\n...", &s[..i]);
            }
        }
    }
    s.to_string()
}
