// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The uninstaller's Windows details and manifest, and its texts in the player's languages. The
//! manifest matters: Windows takes a program with "install" in its name for an installer and asks
//! for an administrator, unless the manifest says `asInvoker`.

use std::fmt::Write;
use std::path::Path;

#[path = "src/texts.rs"]
#[allow(dead_code)]
mod texts;

fn main() {
    languages();
    wmp_winres::embed(&wmp_winres::Program {
        description: "Uninstall WittyMediaPlayer",
        original_filename: "Uninstall WittyMediaPlayer.exe",
        manifest: "resources/uninstall.manifest",
    });
}

/// Of each of the player's languages, the texts said here.
fn languages() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/texts.rs");
    println!("cargo:rerun-if-changed=../wmp-core/words");
    let mut files: Vec<_> = std::fs::read_dir("../wmp-core/words")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "po"))
        .collect();
    files.sort();
    let mut code = String::from("&[\n");
    for path in files {
        let tag = path.file_stem().unwrap().to_string_lossy().into_owned();
        let words = rspolib::pofile(&*path.to_string_lossy())
            .unwrap_or_else(|why| panic!("{} can't be read: {why}", path.display()));
        write!(code, "({tag:?}, &[").unwrap();
        for text in texts::ALL {
            let said = words
                .entries
                .iter()
                .find(|entry| entry.msgid == *text && !entry.fuzzy() && !entry.obsolete)
                .and_then(|entry| entry.msgstr.clone())
                .filter(|said| {
                    let same = |place: &&str| said.contains(*place) == text.contains(*place);
                    texts::PLACES.iter().all(same)
                })
                .unwrap_or_default();
            write!(code, "{said:?}, ").unwrap();
        }
        code.push_str("]),\n");
    }
    code.push(']');
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out).join("languages.rs"), code).unwrap();
}
