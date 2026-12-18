// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The real Windows machine: the registry through `winreg`, and programs, tokens and windows
//! through `windows-sys`. This is the only module here with `unsafe`, in small functions that each
//! say why they're sound.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LocalFree, MAX_PATH};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};
use winreg::RegKey;
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE,
    KEY_READ, KEY_SET_VALUE, RegType,
};

use crate::paths::{base_of, clean};
use crate::plan::System;
use crate::registry::EXE_NAME;
use crate::system::run_program;

/// The registry and the running programs of this computer.
pub struct RealSystem {
    user_sid: String,
}

pub fn new_system(user_sid: &str) -> RealSystem {
    RealSystem {
        user_sid: user_sid.to_string(),
    }
}

fn wide(s: &str) -> Vec<u16> {
    Path::new(s)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end])
        .to_string_lossy()
        .into_owned()
}

/// A handle that is closed when it goes.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from a call that opened it, and nothing else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

fn own_token() -> Option<Owned> {
    let mut tok: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process is always valid, and `tok` is a place for one handle.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) };
    (ok != 0).then_some(Owned(tok))
}

/// Says this process runs with an administrator's rights.
pub fn is_admin() -> bool {
    let Some(tok) = own_token() else { return false };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut n = 0u32;
    // SAFETY: the buffer is a TOKEN_ELEVATION and the size given is its size.
    let ok = unsafe {
        GetTokenInformation(
            tok.0,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        )
    };
    ok != 0 && elevation.TokenIsElevated != 0
}

/// This account's security ID as text.
pub fn current_user_sid() -> String {
    let Some(tok) = own_token() else {
        return String::new();
    };
    let mut need = 0u32;
    // SAFETY: asking for the size, with no buffer.
    unsafe { GetTokenInformation(tok.0, TokenUser, std::ptr::null_mut(), 0, &mut need) };
    if need == 0 {
        return String::new();
    }
    // u64 elements keep the buffer aligned for a TOKEN_USER.
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `need` bytes.
    let ok =
        unsafe { GetTokenInformation(tok.0, TokenUser, buf.as_mut_ptr().cast(), need, &mut need) };
    if ok == 0 {
        return String::new();
    }
    // SAFETY: the call above filled the buffer with a TOKEN_USER.
    let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` points into the buffer, which is alive; on success `text` is a string that
    // LocalFree releases.
    let ok = unsafe { ConvertSidToStringSidW(sid, &mut text) };
    if ok == 0 || text.is_null() {
        return String::new();
    }
    // SAFETY: Windows gave a zero-ended string.
    let s = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        from_wide(std::slice::from_raw_parts(text, len))
    };
    // SAFETY: `text` was allocated for us by the call above.
    unsafe { LocalFree(text.cast()) };
    s
}

impl RealSystem {
    /// Where a key starts: HKCU is the person who asked, and only they know that once a worker is
    /// running as an administrator.
    fn root(&self, hive: &str, key: &str) -> (RegKey, String) {
        if hive == "HKLM" {
            (RegKey::predef(HKEY_LOCAL_MACHINE), key.to_string())
        } else if !self.user_sid.is_empty() {
            (
                RegKey::predef(HKEY_USERS),
                format!(r"{}\{key}", self.user_sid),
            )
        } else {
            (RegKey::predef(HKEY_CURRENT_USER), key.to_string())
        }
    }

    fn open(&self, hive: &str, key: &str, access: u32) -> io::Result<RegKey> {
        let (root, sub) = self.root(hive, key);
        root.open_subkey_with_flags(sub, access)
    }
}

fn text_of(v: &winreg::RegValue) -> Option<String> {
    if !matches!(v.vtype, RegType::REG_SZ | RegType::REG_EXPAND_SZ) {
        return None;
    }
    let units: Vec<u16> = v
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    Some(from_wide(&units))
}

impl System for RealSystem {
    fn run(&self, name: &str, args: &[&str]) -> Result<String, String> {
        run_program(name, args)
    }

    fn stop_programs_in(&self, dir: &str) {
        // Asks the window to close first, which saves its place and stops a copy properly, and
        // the helpers go with it. Whatever still runs after a while is ended.
        for pid in running(dir) {
            if base_of(&image_path(pid)).eq_ignore_ascii_case(EXE_NAME) {
                close_windows_of(pid);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if running(dir).is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        for pid in running(dir) {
            kill(pid);
        }
        std::thread::sleep(Duration::from_secs(1));
    }

    fn reg_key_exists(&self, hive: &str, key: &str) -> bool {
        self.open(hive, key, KEY_READ).is_ok()
    }

    fn reg_value(&self, hive: &str, key: &str, name: &str) -> Option<String> {
        let k = self.open(hive, key, KEY_QUERY_VALUE).ok()?;
        let v = k.get_raw_value(name).ok()?;
        // There, but maybe not text: then it's "".
        if v.bytes.is_empty() || v.bytes.len() > 1 << 20 {
            return Some(String::new());
        }
        Some(text_of(&v).unwrap_or_default())
    }

    fn reg_value_names(&self, hive: &str, key: &str) -> Vec<String> {
        let Ok(k) = self.open(hive, key, KEY_QUERY_VALUE) else {
            return Vec::new();
        };
        k.enum_values()
            .map_while(Result::ok)
            .map(|(name, _)| name)
            .collect()
    }

    fn reg_subkeys(&self, hive: &str, key: &str) -> Vec<String> {
        let Ok(k) = self.open(hive, key, KEY_ENUMERATE_SUB_KEYS) else {
            return Vec::new();
        };
        k.enum_keys().map_while(Result::ok).collect()
    }

    fn reg_set_value(&self, hive: &str, key: &str, name: &str, value: &str) -> Result<(), String> {
        let k = self
            .open(hive, key, KEY_SET_VALUE)
            .map_err(|e| e.to_string())?;
        k.set_value(name, &value).map_err(|e| e.to_string())
    }

    fn reg_delete_tree(&self, hive: &str, key: &str) -> Result<(), String> {
        let (root, sub) = self.root(hive, key);
        match root.delete_subkey_all(sub) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }

    fn reg_delete_value(&self, hive: &str, key: &str, name: &str) -> Result<(), String> {
        let k = match self.open(hive, key, KEY_SET_VALUE) {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        match k.delete_value(name) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// A path's full, long form in lower case for comparing (Windows may name the same folder
/// `C:\Users\LONGNA~1`).
fn long_path(p: &str) -> String {
    let mut p = clean(p);
    let src = wide(&p);
    let mut buf = vec![0u16; 32768];
    // SAFETY: `src` is zero-ended and `buf` has the length given.
    let n = unsafe { GetLongPathNameW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n > 0 && (n as usize) < buf.len() {
        p = from_wide(&buf[..n as usize]);
    }
    p.to_lowercase()
}

fn image_path(pid: u32) -> String {
    // SAFETY: a plain call: a failure is a null handle.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return String::new();
    }
    let h = Owned(h);
    let mut buf = vec![0u16; 32768];
    let mut n = buf.len() as u32;
    // SAFETY: `buf` has `n` units, and the process handle is open.
    let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) };
    if ok == 0 {
        return String::new();
    }
    long_path(&from_wide(&buf[..n as usize]))
}

/// The processes whose program is inside `dir`, but not this one.
fn running(dir: &str) -> Vec<u32> {
    // SAFETY: a plain call: a failure is an invalid handle, which `Owned` closes harmlessly.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap as isize == -1 {
        return Vec::new();
    }
    let snap = Owned(snap);
    // SAFETY: an all-zero PROCESSENTRY32W is valid, and its size is set before use.
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let prefix = format!(r"{}\", long_path(dir));
    // SAFETY: the snapshot is open and `e` has its size set.
    let mut more = unsafe { Process32FirstW(snap.0, &mut e) } != 0;
    // SAFETY: a plain call.
    let me = unsafe { GetCurrentProcessId() };
    let mut out = Vec::new();
    while more {
        if e.th32ProcessID != me
            && e.th32ProcessID != 0
            && image_path(e.th32ProcessID).starts_with(&prefix)
        {
            out.push(e.th32ProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.0, &mut e) } != 0;
    }
    out
}

fn kill(pid: u32) {
    // SAFETY: a plain call: a failure is a null handle.
    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        return;
    }
    let h = Owned(h);
    // SAFETY: the handle is open with the right to end the process.
    unsafe { TerminateProcess(h.0, 1) };
}

/// Asks a program's windows to close, as clicking their X does.
fn close_windows_of(pid: u32) {
    unsafe extern "system" fn each(hwnd: HWND, param: LPARAM) -> i32 {
        let mut owner = 0u32;
        // SAFETY: `hwnd` is given by EnumWindows, and `owner` is a place for a number.
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        if owner == param as u32 {
            // SAFETY: a plain call on a window handle.
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        1
    }
    // SAFETY: the callback has the signature EnumWindows wants, and takes the pid as its parameter.
    unsafe { EnumWindows(Some(each), pid as LPARAM) };
}

/// Waits a few seconds for a process to end.
pub fn wait_for_process(pid: u32) {
    // SAFETY: a plain call: a failure is a null handle.
    let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if h.is_null() {
        return;
    }
    let h = Owned(h);
    // SAFETY: the handle is open with the right to wait on it.
    unsafe { WaitForSingleObject(h.0, 10_000) };
}

/// The longest a path can be before Windows says so.
#[allow(dead_code)]
const _PATH: u32 = MAX_PATH;

/// Dialogs, and answering in the terminal this was started from.
pub mod dialog {
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };

    use super::wide;

    fn message_box(caption: &str, text: &str, flags: u32) -> i32 {
        let (t, c) = (wide(text), wide(caption));
        // SAFETY: both strings are zero-ended and live through the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                t.as_ptr(),
                c.as_ptr(),
                flags | MB_SETFOREGROUND,
            )
        }
    }

    pub fn show(caption: &str, text: &str) {
        message_box(caption, text, MB_OK | MB_ICONINFORMATION);
    }

    pub fn confirm(caption: &str, text: &str) -> bool {
        message_box(caption, text, MB_YESNO | MB_ICONQUESTION) == IDYES
    }

    /// Answers in the terminal this was started from. It's built with no console of its own, so
    /// that one doesn't flash up behind its dialogs.
    pub fn attach_console() {
        // SAFETY: plain calls; a null or invalid handle is the answer "nowhere".
        unsafe {
            let out = GetStdHandle(STD_OUTPUT_HANDLE);
            if !out.is_null() && out != INVALID_HANDLE_VALUE {
                return; // already going somewhere: a file, or a pipe someone is reading
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return;
            }
            let name = wide("CONOUT$");
            let h = CreateFileW(
                name.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if h != INVALID_HANDLE_VALUE {
                SetStdHandle(STD_OUTPUT_HANDLE, h);
                SetStdHandle(STD_ERROR_HANDLE, h);
            }
        }
    }
}
