// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The real machine. Windows has the registry and the running programs; everywhere else the
//! program only exists so the plan and its tests build and run.

use std::process::Command;
use std::rc::Rc;

use crate::paths::dir_of;
use crate::plan::Env;
use crate::windows::read_package_list;

#[cfg(not(windows))]
pub use crate::system_other::{
    RealSystem, current_user_sid, is_admin, new_system, remove_self_later, start_worker,
    wait_for_process,
};
#[cfg(windows)]
pub use crate::system_windows::{
    RealSystem, current_user_sid, is_admin, new_system, wait_for_process,
};
#[cfg(windows)]
pub use crate::worker_windows::{remove_self_later, start_worker};

/// This machine, as the running program sees it. `user_sid` is the account that asked, for a
/// worker raised to an administrator: "HKCU" then still means that person, not the administrator.
pub fn here(user_sid: &str) -> Env {
    let mut root = String::new();
    if let Ok(self_path) = std::env::current_exe() {
        let dir = dir_of(&self_path.to_string_lossy());
        if read_package_list(&dir).is_ok() {
            root = dir;
        }
    }
    Env {
        vars: Rc::new(|k| std::env::var(k).unwrap_or_default()),
        is_admin: is_admin(),
        self_root: root,
        sys: Rc::new(new_system(user_sid)),
    }
}

/// The language Windows is set to for this person, as a tag; empty where that can't be told.
#[cfg(windows)]
pub fn language() -> String {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey("Control Panel\\International")
        .and_then(|key| key.get_value("LocaleName"))
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn language() -> String {
    String::new()
}

/// Runs a program with no window and waits. A failure says `exit status N`, and what the program
/// printed if it did.
pub(crate) fn run_program(name: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(name);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no window
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        return Ok(text);
    }
    let mut msg = match out.status.code() {
        Some(c) => format!("exit status {c}"),
        None => "stopped by a signal".to_string(),
    };
    let short: String = text.trim().chars().take(300).collect();
    if !short.is_empty() {
        msg = format!("{msg}: {short}");
    }
    Err(msg)
}
