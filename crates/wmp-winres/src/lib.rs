// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One build-script helper for every Windows program the player ships (the window, the uninstaller
//! and the updater), so each carries the same icon, company, copyright and version, and its own
//! name and manifest. The version is the workspace's, from Cargo. Nothing happens for any other target.

use std::env;
use std::path::Path;

/// What sets one program apart from the others.
pub struct Program<'a> {
    /// What Properties and Task Manager call it.
    pub description: &'a str,
    /// The file name it is installed under.
    pub original_filename: &'a str,
    /// Its manifest, relative to the calling crate.
    pub manifest: &'a str,
}

/// Embeds the resources; call it from a build script.
pub fn embed(p: &Program) {
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/WittyMediaPlayer.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", p.manifest);
    println!("cargo:rerun-if-env-changed=WMP_REQUIRE_MANIFEST");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    // winresource takes FileVersion and ProductVersion from the calling crate's CARGO_PKG_VERSION.
    res.set_icon(&icon.to_string_lossy())
        .set_manifest_file(p.manifest)
        .set("ProductName", "WittyMediaPlayer")
        .set("FileDescription", p.description)
        .set("InternalName", p.description)
        .set("OriginalFilename", p.original_filename)
        .set("CompanyName", "WittyWilla")
        .set("LegalCopyright", "Copyright WittyWilla and contributors");
    let result = res.compile();
    // A release is built on Windows, where the resource compiler is there, and must not go out
    // without its details. A check from another system may lack the compiler, and carries on.
    if cfg!(windows) || env::var_os("WMP_REQUIRE_MANIFEST").is_some() {
        result.expect("the Windows resources must be embedded");
    } else if let Err(why) = result {
        println!("cargo:warning=no Windows resources: {why}");
    }
}
