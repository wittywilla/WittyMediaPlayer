// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The uninstaller's Windows details and manifest. The manifest matters: Windows takes a program
//! with "install" in its name for an installer and asks for an administrator, unless the manifest
//! says `asInvoker`.
fn main() {
    wmp_winres::embed(&wmp_winres::Program {
        description: "Uninstall WittyMediaPlayer",
        original_filename: "Uninstall WittyMediaPlayer.exe",
        manifest: "resources/uninstall.manifest",
    });
}
