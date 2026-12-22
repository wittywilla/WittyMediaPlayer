// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Telling a person things and asking them. Elsewhere than Windows it prints, so the program
//! compiles and runs anywhere.

#[cfg(windows)]
pub use crate::system_windows::dialog::{attach_console, confirm, show};

#[cfg(not(windows))]
pub fn show(_caption: &str, text: &str) {
    println!("{text}");
}

#[cfg(not(windows))]
pub fn confirm(_caption: &str, text: &str) -> bool {
    println!("{text}");
    false
}

#[cfg(not(windows))]
pub fn attach_console() {}
