// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Every program with no reason to reach the network stays that way. The words looked for are put
//! together here, so that this file isn't a hit for its own search.

use std::fs;
use std::path::{Path, PathBuf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for ent in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = ent.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// The crates that mean network code.
fn network_crates() -> Vec<String> {
    [
        ["ur", "eq"].concat(),
        ["req", "west"].concat(),
        ["hy", "per"].concat(),
        ["rus", "tls"].concat(),
        ["native", "-", "tls"].concat(),
        ["cu", "rl"].concat(),
        ["sur", "f"].concat(),
        ["is", "ahc"].concat(),
        ["tun", "stenite"].concat(),
        ["so", "cket2"].concat(),
    ]
    .into_iter()
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .collect()
}

// Was: stale_test.go:TestTheUninstallerHasNoNetworkCode
#[test]
fn the_uninstaller_has_no_network_code() {
    let words = [
        ["std", "::", "net"].concat(),
        ["Tcp", "Stream"].concat(),
        ["Tcp", "Listener"].concat(),
        ["Udp", "Socket"].concat(),
        ["ht", "tp"].concat(),
        ["to_socket", "_addrs"].concat(),
    ];
    let mut files = vec![crate_dir().join("build.rs")];
    rust_files(&crate_dir().join("src"), &mut files);
    assert!(files.len() > 5, "the sources weren't found");
    for f in files {
        let text = fs::read_to_string(&f).unwrap().to_lowercase();
        for w in &words {
            assert!(
                !text.contains(&w.to_lowercase()),
                "{} brings in {w}",
                f.display()
            );
        }
    }
}

// Was: (new) the same promise, for what the crate depends on.
#[test]
fn the_uninstaller_depends_on_no_network_crate() {
    let manifest = fs::read_to_string(crate_dir().join("Cargo.toml")).unwrap();
    let banned = network_crates();
    for line in manifest.lines() {
        let name = line.trim().split(['=', ' ', '.']).next().unwrap_or("");
        assert!(
            !banned.iter().any(|b| b == name),
            "Cargo.toml depends on {name}"
        );
    }
    // And what those bring in, as the lock file has them.
    let lock = crate_dir().join("../../Cargo.lock");
    let Ok(text) = fs::read_to_string(lock) else {
        return;
    };
    let mut deps: std::collections::HashMap<String, Vec<String>> = Default::default();
    let (mut name, mut in_deps) = (String::new(), false);
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("name = \"") {
            name = n.trim_end_matches('"').to_string();
            deps.entry(name.clone()).or_default();
            in_deps = false;
        } else if line.starts_with("dependencies = [") {
            in_deps = true;
        } else if in_deps && line.trim() == "]" {
            in_deps = false;
        } else if in_deps {
            let d = line.trim().trim_matches(|c| c == ',' || c == '"');
            let d = d.split(' ').next().unwrap_or("");
            deps.get_mut(&name).unwrap().push(d.to_string());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut todo = vec!["wmp-uninstall".to_string()];
    while let Some(c) = todo.pop() {
        if !seen.insert(c.clone()) {
            continue;
        }
        assert!(!banned.contains(&c), "wmp-uninstall pulls in {c}");
        todo.extend(deps.get(&c).cloned().unwrap_or_default());
    }
}
