// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Puts the icon, the details Properties and Task Manager show, and the manifest into the
//! Windows program. Nothing happens for any other target.
//!
//! The manifest matters: Windows takes a program with "install" in its name for an installer and
//! asks for an administrator, unless the manifest says `asInvoker`. The same resource builder as
//! the player's own program, so MSVC and MinGW builds both get it.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/uninstall.manifest");
    println!("cargo:rerun-if-changed=../../resources/WittyMediaPlayer.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../resources/WittyMediaPlayer.ico")
        .set_manifest_file("resources/uninstall.manifest")
        .set("ProductName", "WittyMediaPlayer")
        .set("FileDescription", "Uninstall WittyMediaPlayer")
        .set("InternalName", "Uninstall WittyMediaPlayer")
        .set("OriginalFilename", "Uninstall WittyMediaPlayer.exe")
        .set("CompanyName", "WittyWilla")
        .set("LegalCopyright", "Copyright WittyWilla and contributors");
    let result = res.compile();
    // A release is built on Windows, where the resource compiler is there, and it must not go out
    // without its manifest. A check from another system may lack the compiler, and carries on.
    if cfg!(windows) || env::var_os("WMP_REQUIRE_MANIFEST").is_some() {
        result.expect("the manifest must be embedded");
    } else if let Err(why) = result {
        println!("cargo:warning=no Windows resources: {why}");
    }
}
