// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Everywhere but Windows. The player is only built for Windows: this is here so the package's
//! plan and its tests build and run anywhere.

use crate::plan::System;
use crate::system::run_program;

pub struct RealSystem;

pub fn new_system(_user_sid: &str) -> RealSystem {
    RealSystem
}

pub fn is_admin() -> bool {
    false
}

const NOT_WINDOWS: &str = "there is no registry here";

impl System for RealSystem {
    fn run(&self, name: &str, args: &[&str]) -> Result<String, String> {
        run_program(name, args)
    }
    fn stop_programs_in(&self, _dir: &str) {}
    fn reg_key_exists(&self, _: &str, _: &str) -> bool {
        false
    }
    fn reg_value(&self, _: &str, _: &str, _: &str) -> Option<String> {
        None
    }
    fn reg_value_names(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn reg_subkeys(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn reg_set_value(&self, _: &str, _: &str, _: &str, _: &str) -> Result<(), String> {
        Err(NOT_WINDOWS.into())
    }
    fn reg_delete_tree(&self, _: &str, _: &str) -> Result<(), String> {
        Err(NOT_WINDOWS.into())
    }
    fn reg_delete_value(&self, _: &str, _: &str, _: &str) -> Result<(), String> {
        Err(NOT_WINDOWS.into())
    }
}

/// Starting a worker is for Windows.
pub fn start_worker(_flags: &[String], _elevate: bool) -> Result<(), String> {
    Err(NOT_WINDOWS.into())
}

/// Clearing a worker's folder is for Windows.
pub fn remove_self_later() {}

/// Waiting for a process is for Windows.
pub fn wait_for_process(_pid: u32) {}

/// This account's security ID is for Windows.
pub fn current_user_sid() -> String {
    String::new()
}
