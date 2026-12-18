// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Puts the icon, the details Properties and Task Manager show, and the manifest into the
//! Windows program. Nothing happens for any other target.
//!
//! The manifest matters: Windows takes a program with "install" in its name for an installer and
//! asks for an administrator, unless the manifest says `asInvoker`.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/uninstall.manifest");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets this"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets this"));
    let icon = dir.join("../../resources/WittyMediaPlayer.ico");
    let manifest = dir.join("resources/uninstall.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u16>().unwrap_or(0));
    let (major, minor, patch) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    let quote = |p: &PathBuf| p.display().to_string().replace('\\', "/");
    let rc = format!(
        r#"#include <winver.h>

1 ICON "{icon}"
1 24 "{manifest}"

VS_VERSION_INFO VERSIONINFO
FILEVERSION     {major},{minor},{patch},0
PRODUCTVERSION  {major},{minor},{patch},0
FILEFLAGSMASK   VS_FFI_FILEFLAGSMASK
FILEFLAGS       0
FILEOS          VOS_NT_WINDOWS32
FILETYPE        VFT_APP
FILESUBTYPE     VFT2_UNKNOWN
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "WittyWilla"
            VALUE "FileDescription", "Uninstall WittyMediaPlayer"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "Uninstall WittyMediaPlayer"
            VALUE "LegalCopyright", "Copyright WittyWilla and contributors"
            VALUE "OriginalFilename", "Uninstall WittyMediaPlayer.exe"
            VALUE "ProductName", "WittyMediaPlayer"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        icon = quote(&icon),
        manifest = quote(&manifest),
    );
    let rc_path = out.join("uninstall.rc");
    fs::write(&rc_path, rc).expect("the resource script can be written");

    let result = embed_resource::compile(&rc_path, embed_resource::NONE);
    // A release is built on Windows, where the resource compiler is there, and it must not go out
    // without its manifest. A check from another system may lack the compiler, and carries on.
    if cfg!(windows) || env::var_os("WMP_REQUIRE_MANIFEST").is_some() {
        result
            .manifest_required()
            .expect("the manifest must be embedded");
    } else {
        let _ = result.manifest_optional();
    }
}
