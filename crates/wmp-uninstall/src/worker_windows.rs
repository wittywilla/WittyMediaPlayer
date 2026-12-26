// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A copy of the program that does the work, because Windows won't delete a running program.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WORKER_FOLDER_PREFIX: &str = "wittymediaplayer-uninstall-";

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// A folder in the temp folder of its own, which the worker is copied to.
fn make_temp_dir() -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for n in 0..100u32 {
        let dir = base.join(format!(
            "{WORKER_FOLDER_PREFIX}{}-{}",
            stamp % 1_000_000_000,
            n
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(
        "no free folder name in the temp folder",
    ))
}

/// Whether `program` is in a folder made for the uninstaller's own copy.
fn in_worker_folder(program: &std::path::Path) -> bool {
    program
        .parent()
        .and_then(|d| d.file_name())
        .is_some_and(|n| {
            n.to_string_lossy()
                .to_lowercase()
                .starts_with(WORKER_FOLDER_PREFIX)
        })
}

/// Copies this program to the temp folder and starts the copy, because Windows won't delete a
/// running program, and the copy can delete this one. It doesn't wait: this process has to end
/// for its own file to go.
pub fn start_worker(flags: &[String], elevate: bool) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    // A copy starts no copy of itself.
    if in_worker_folder(&me) {
        return Err("the uninstaller's own copy would not remove anything".to_string());
    }
    let dir = make_temp_dir().map_err(|e| e.to_string())?;
    let copy = dir.join(me.file_name().unwrap_or_default());
    if let Err(e) = std::fs::copy(&me, &copy) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e.to_string());
    }
    if elevate {
        return run_elevated(&copy, &dir, flags);
    }
    match Command::new(&copy)
        .args(flags)
        .current_dir(&dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(_child) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e.to_string())
        }
    }
}

/// Quotes one argument the way Windows programs read a command line.
pub(crate) fn escape_arg(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".into();
    }
    if !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

fn run_elevated(file: &Path, dir: &Path, flags: &[String]) -> Result<(), String> {
    let args = flags
        .iter()
        .map(|f| escape_arg(f))
        .collect::<Vec<_>>()
        .join(" ");
    let (verb, exe, args, wd) = (
        wide("runas".as_ref()),
        wide(file.as_os_str()),
        wide(args.as_ref()),
        wide(dir.as_os_str()),
    );
    // SAFETY: every string is zero-ended and lives through the call.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            args.as_ptr(),
            wd.as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    // Above 32 is success.
    if (r as isize) <= 32 {
        let _ = std::fs::remove_dir_all(dir);
        return Err("it needs an administrator's permission, and that wasn't given".into());
    }
    Ok(())
}

/// Clears a worker's temp folder after it has exited. Programs by their full path: cmd.exe looks
/// in the current folder first, and anything may be in a temp folder.
pub fn remove_self_later() {
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = me.parent() else { return };
    if !in_worker_folder(&me) {
        return;
    }
    let sys = PathBuf::from(std::env::var("SystemRoot").unwrap_or_default()).join("System32");
    let mut cmd = Command::new(sys.join("cmd.exe"));
    // cmd.exe takes off the first and last quote of what follows /c, so the whole of it is in quotes.
    cmd.current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .raw_arg(format!(
            "/d /c \"\"{}\" -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"\"",
            sys.join("PING.EXE").display(),
            dir.display()
        ));
    let _ = cmd.spawn();
}

#[cfg(test)]
mod tests {
    use super::escape_arg;

    // Was: (new) quoting for the elevated command line, which Go had in syscall.EscapeArg.
    #[test]
    fn escape_arg_quotes_like_windows_reads() {
        assert_eq!(escape_arg("plain"), "plain");
        assert_eq!(escape_arg(""), "\"\"");
        assert_eq!(escape_arg(r"C:\a b.txt"), r#""C:\a b.txt""#);
        assert_eq!(escape_arg(r"C:\p q\"), r#""C:\p q\\""#);
        assert_eq!(escape_arg(r#"a"b"#), r#""a\"b""#);
    }
}
