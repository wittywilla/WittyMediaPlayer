// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Removes WittyMediaPlayer from a Windows computer. `Uninstall WittyMediaPlayer.exe` is this
//! crate with a way of asking.
//!
//! It works from a [`Plan`]: it looks at the machine, lists everything of ours that it finds, and
//! removes only what is on the list. The crate has no network code, and a test keeps it so.

#![deny(unsafe_code)]

pub mod cli;
pub mod data;
pub mod dialog;
mod paths;
pub mod plan;
pub mod registry;
pub mod system;
#[cfg(not(windows))]
mod system_other;
#[cfg(windows)]
#[allow(unsafe_code)]
mod system_windows;
pub mod texts;
pub mod windows;
pub mod words;
#[cfg(windows)]
#[allow(unsafe_code)]
mod worker_windows;

pub use cli::{Args, USAGE, dry_run, parse_args, report_path, shorten, write_report};
pub use plan::{
    Env, Failure, Group, Item, Note, Options, Plan, System, UninstallResult, execute, make_plan,
    size,
};
pub use system::{current_user_sid, here, remove_self_later, start_worker, wait_for_process};
pub use windows::{PACKAGE_LIST, read_package_list};

#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod stale_tests;
#[cfg(all(test, windows))]
mod system_windows_tests;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod uninstall_tests;
