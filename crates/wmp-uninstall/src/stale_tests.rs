// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! These tests fail when the player starts writing somewhere the uninstaller doesn't know, or the
//! installer writes something it won't clean up. If one fails, add the new place to `data.rs` or
//! `registry.rs`, and say so in the question the uninstaller asks.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::data::{LOCAL_ENTRIES, SETTINGS_ENTRIES};
use crate::plan::execute;
use crate::plan::{Options, make_plan};
use crate::registry::*;
use crate::testkit::Machine;
use crate::windows::APP_NAME;

/// The repository's top folder, when it's here.
fn repo() -> Option<PathBuf> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    p.join("crates").is_dir().then_some(p)
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Walks a folder for files with these endings, as paths relative to it.
fn sources(root: &Path, ends: &[&str]) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, ends: &[&str], out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().into_owned();
            let Ok(kind) = ent.file_type() else { continue };
            if kind.is_dir() {
                if !matches!(name.as_str(), ".build" | "node_modules" | "target" | ".git") {
                    walk(&p, root, ends, out);
                }
            } else if ends.iter().any(|e| name.ends_with(e)) {
                out.push(
                    p.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, ends, &mut out);
    out.sort();
    out
}

// Was: stale_test.go:TestThePlayerWritesOnlyWhereTheUninstallerLooks
// The player's settings file and themes folder are where the uninstaller looks.
#[test]
fn the_player_writes_only_where_the_uninstaller_looks() {
    let Some(root) = repo() else { return };
    let settings = root.join("crates/wmp-core/src/settings.rs");
    if settings.exists() {
        let text = read(&settings);
        assert!(
            text.contains(r#"FILE_NAME: &str = "settings.json""#),
            "the settings file moved, and the uninstaller still looks for the old one"
        );
        assert!(
            text.contains(r#"with_extension("json.tmp")"#),
            "the copy written while saving is named differently now"
        );
    }
    let themes = root.join("crates/wmp-core/src/theme.rs");
    if themes.exists() {
        assert!(
            read(&themes).contains(r#"settings_dir().join("themes")"#),
            "imported themes moved"
        );
    }
    let helper = root.join("crates/wmp-engine/src/remote.rs");
    assert!(
        read(&helper).contains(r#"data_dir.join("bdj")"#),
        "Java menus write somewhere else now"
    );
    for want in ["settings.json", "settings.json.tmp", "themes", "bdj"] {
        assert!(
            SETTINGS_ENTRIES.iter().any(|(n, _)| *n == want),
            "{want} is off the list"
        );
    }
}

// Was: stale_test.go:TestTheHelpersWriteOnlyWhereTheUninstallerLooks
// Everywhere the Rust crates ask for a place of their own to write.
#[test]
fn the_helpers_write_only_where_the_uninstaller_looks() {
    let Some(root) = repo() else { return };
    let crates = root.join("crates");
    // Each place a crate may ask the system for, and what in this package covers it.
    let known: HashMap<&str, &str> = HashMap::from([
        // %APPDATA%\WittyMediaPlayer: SETTINGS_ENTRIES
        ("wmp-core/src/theme.rs", "settings and imported themes"),
        // The person's own pictures (kept frames): theirs, and left when the player goes.
        ("wmp-core/src/settings.rs", "the person's pictures stay"),
        // A folder for one run of `--check-start`, removed when the check ends.
        (
            "wittymediaplayer/src/startcheck.rs",
            "nothing is left to uninstall",
        ),
    ]);
    let calls = Regex::new(r"\benv::temp_dir\b|\bdirs::\w+\(|\btempfile::").unwrap();
    for f in sources(&crates, &[".rs"]) {
        if f.starts_with("wmp-uninstall/")
            || f.contains("/tests/")
            || f.contains("_tests.rs")
            || f.ends_with("/tests.rs")
            || f.contains("/benches/")
        {
            continue;
        }
        let text = read(&crates.join(&f));
        // What a file's tests do isn't the program's.
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        if let Some(m) = calls.find(code) {
            assert!(
                known.contains_key(f.as_str()),
                "{f} calls {}: tell the uninstaller about that place",
                m.as_str()
            );
        }
    }
    assert_eq!(APP_NAME, "WittyMediaPlayer");
    assert!(
        LOCAL_ENTRIES.iter().any(|(n, _)| *n == "modules"),
        "an older version's modules aren't cleared"
    );
}

/// Reads what the installer's source writes to the registry, with its lists unrolled: the
/// values as (key, name), and every key.
fn wxs_registry(path: &Path) -> (Vec<(String, String)>, Vec<String>) {
    let text = expand_wxs(&read(path));
    let doc =
        roxmltree::Document::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut values = Vec::new();
    let mut keys = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        let attr = |n: &str| node.attribute(n).unwrap_or("").to_string();
        match node.tag_name().name() {
            "RegistryKey" => keys.push(attr("Key")),
            "RegistryValue" => {
                // The nearest enclosing key, then this value's own Key beneath it.
                let parent = node
                    .ancestors()
                    .skip(1)
                    .find(|a| a.tag_name().name() == "RegistryKey")
                    .and_then(|a| a.attribute("Key"));
                let own = attr("Key");
                let key = match (parent, own.is_empty()) {
                    (Some(p), true) => p.to_string(),
                    (Some(p), false) => format!(r"{p}\{own}"),
                    (None, _) => own,
                };
                values.push((key, attr("Name")));
            }
            _ => {}
        }
    }
    (values, keys)
}

fn wxs_defines(text: &str) -> HashMap<String, String> {
    let re = Regex::new(r#"<\?define\s+(\w+)\s*=\s*"?([^"?]*?)"?\s*\?>"#).unwrap();
    re.captures_iter(text)
        .map(|m| (m[1].to_string(), m[2].to_string()))
        .collect()
}

fn expand_wxs(text: &str) -> String {
    let defs = wxs_defines(text);
    let foreach =
        Regex::new(r"(?s)<\?foreach\s+(\w+)\s+in\s+\$\(var\.(\w+)\)\s*\?>(.*?)<\?endforeach\s*\?>")
            .unwrap();
    let text = foreach.replace_all(text, |m: &regex::Captures| {
        let list = defs
            .get(&m[2])
            .unwrap_or_else(|| panic!("a list isn't defined: {}", &m[2]));
        list.split(';')
            .map(|v| m[3].replace(&format!("$(var.{})", &m[1]), v))
            .collect::<String>()
    });
    let define = Regex::new(r#"<\?define\s+(\w+)\s*=\s*"?([^"?]*?)"?\s*\?>"#).unwrap();
    let text = define.replace_all(&text, "");
    Regex::new(r"<\?(if|endif|else)[^?]*\?>")
        .unwrap()
        .replace_all(&text, "")
        .into_owned()
}

// Was: stale_test.go:TestEverythingTheInstallerWritesIsRemoved
// Fills a registry from the .wxs and checks that nothing it wrote is left after removing.
#[test]
fn everything_the_installer_writes_is_removed() {
    let Some(root) = repo() else { return };
    let wxs = root.join("packaging/windows/WittyMediaPlayer.wxs");
    if !wxs.exists() {
        return;
    }
    let (values, keys) = wxs_registry(&wxs);
    assert!(
        values.len() >= 40,
        "that's not much of an installer: {} registry values",
        values.len()
    );
    for hive in ["HKCU", "HKLM"] {
        let m = Machine::new();
        // Windows has these whether or not the player is installed.
        m.sys.set(hive, REGISTERED_APPS, "SomeOtherPlayer", "x");
        m.sys.set(
            hive,
            &format!(r"{CLASSES_KEY}\.mkv\OpenWithProgids"),
            "SomeOtherPlayer.mkv",
            "",
        );
        for k in &keys {
            m.sys.set_key(hive, k);
        }
        for (k, n) in &values {
            m.sys.set(hive, k, n, "x");
        }
        m.sys.set(
            hive,
            UNINSTALL_KEY,
            "ProductCode",
            "{11111111-2222-3333-4444-555555555555}",
        );
        // It's the worst case: Windows Installer failed, and this has to find everything itself.
        m.sys
            .answer("msiexec.exe /x", || Err("exit status 1603".into()));
        execute(&make_plan(&m.env), Options { remove_data: true });
        for (k, n) in &values {
            assert!(
                !m.sys.has_value(hive, k, n),
                "{hive}\\{k}\\{n} is left in the registry"
            );
        }
        for key in m.sys.keys.borrow().iter() {
            assert!(
                !key.to_lowercase().contains("witty"),
                "{key} is left in the registry"
            );
        }
        assert!(
            m.sys.has_value(hive, REGISTERED_APPS, "SomeOtherPlayer"),
            "another program's Default apps entry went too"
        );
        assert!(
            m.sys.has_value(
                hive,
                &format!(r"{CLASSES_KEY}\.mkv\OpenWithProgids"),
                "SomeOtherPlayer.mkv"
            ),
            "another program's Open with entry went too"
        );
    }
}

// Was: stale_test.go:TestFileTypesAgree
// The installer, this package and the player's File, Open agree on what it opens.
#[test]
fn file_types_agree() {
    let Some(root) = repo() else { return };
    let wxs = root.join("packaging/windows/WittyMediaPlayer.wxs");
    if !wxs.exists() {
        return;
    }
    let defs = wxs_defines(&read(&wxs));
    for (prog_id, want) in [
        ("WittyMediaPlayer.Video", "VideoTypes"),
        ("WittyMediaPlayer.Music", "MusicTypes"),
        ("WittyMediaPlayer.Disc", "DiscTypes"),
    ] {
        let installer: BTreeSet<&str> = defs[want].split(';').collect();
        let ours: BTreeSet<&str> = extensions_of(prog_id).unwrap().iter().copied().collect();
        assert_eq!(
            installer, ours,
            "{prog_id}: the installer and the uninstaller differ"
        );
    }
    let kinds = read(&root.join("crates/wmp-core/src/kinds.rs"));
    let mut opens = BTreeSet::new();
    for name in ["VIDEO", "AUDIO", "DISC_IMAGES"] {
        let list = Regex::new(&format!(r"(?s)const {name}: &\[&str\] = &\[(.*?)\];"))
            .unwrap()
            .captures(&kinds)
            .expect("File, Open's lists aren't where they were");
        for m in Regex::new(r#""(\w+)""#).unwrap().captures_iter(&list[1]) {
            opens.insert(format!(".{}", &m[1]));
        }
    }
    let offered: BTreeSet<&str> = all_exts().into_iter().collect();
    for ext in &offered {
        assert!(
            opens.contains(*ext),
            "the installer offers {ext}, which File, Open doesn't take"
        );
    }
    for ext in &opens {
        assert!(
            offered.contains(ext.as_str()),
            "File, Open takes {ext}, and the installer doesn't offer it"
        );
    }
}
