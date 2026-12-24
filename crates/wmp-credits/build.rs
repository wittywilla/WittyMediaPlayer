//! Makes the credits: the crates of this target from `cargo metadata`, and the native libraries from
//! `licenses/THIRD-PARTY.tsv` and `licenses/THIRD-PARTY.txt`, each with its licence's full text. The build stops when
//! something that ships has no licence or no text, so a new dependency can't go out uncredited.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use serde_json::Value;
use witty_credits::{Bundle, Entry, Kind};

/// The packages whose programs are in the player's own packages.
const SHIPPED: [&str; 4] = [
    "wittymediaplayer",
    "wmp-updater",
    "wmp-disc-helper",
    "wmp-uninstall",
];

type Result<T> = std::result::Result<T, String>;

fn main() {
    if let Err(why) = run() {
        println!("cargo::error=the open-source credits: {why}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let here = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let root = here
        .parent()
        .and_then(Path::parent)
        .ok_or("the crate isn't in the workspace")?
        .to_path_buf();
    let (texts, licences) = (here.join("texts"), root.join("licenses"));
    for path in [
        &root.join("Cargo.lock"),
        &root.join("Cargo.toml"),
        &root.join("crates/wittymediaplayer/Cargo.toml"),
        &root.join("crates/wmp-engine/Cargo.toml"),
        &root.join("crates/wmp-media/Cargo.toml"),
        &licences,
        &texts,
        &here.join("build.rs"),
    ] {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    println!("cargo::rerun-if-env-changed=WMP_FFMPEG_PROFILE");

    let mut made = Made {
        target: var("TARGET")?,
        store: env::var("WMP_FFMPEG_PROFILE").is_ok_and(|p| p == "store"),
        texts,
        licences,
        places: HashMap::new(),
        bundle: Bundle::default(),
    };
    made.crates(&root)?;
    made.rust()?;
    made.libraries()?;
    made.artwork()?;
    for e in &made.bundle.entries {
        if e.licence.trim().is_empty() || e.texts.is_empty() || !e.source.starts_with("https://") {
            return Err(format!(
                "{} {} needs a licence, its text and an https source (licence: {:?}, texts: {}, source: {:?})",
                e.name,
                e.version,
                e.licence,
                e.texts.len(),
                e.source
            ));
        }
    }
    let out = PathBuf::from(var("OUT_DIR")?).join("credits.bin");
    fs::write(&out, made.bundle.pack()).map_err(|e| format!("{}: {e}", out.display()))
}

fn var(name: &str) -> Result<String> {
    env::var(name).map_err(|e| format!("{name}: {e}"))
}

fn read(path: &Path) -> Result<String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // A few old licence files aren't UTF-8 (an é in a name).
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    Ok(text.trim_start_matches('\u{feff}').trim_end().to_owned())
}

struct Made {
    target: String,
    /// The store builds, which don't carry the drive helper.
    store: bool,
    texts: PathBuf,
    licences: PathBuf,
    /// Where each text is in the bundle: many crates share one.
    places: HashMap<String, u32>,
    bundle: Bundle,
}

impl Made {
    fn text(&mut self, text: String) -> u32 {
        if let Some(at) = self.places.get(&text) {
            return *at;
        }
        let at = self.bundle.texts.len() as u32;
        self.places.insert(text.clone(), at);
        self.bundle.texts.push(text);
        at
    }

    // ------------------------------------------------------------ crates

    fn crates(&mut self, root: &Path) -> Result<()> {
        let meta = metadata(root, &self.target)?;
        let packages: HashMap<&str, &Value> = list(&meta["packages"])
            .filter_map(|p| Some((p["id"].as_str()?, p)))
            .collect();
        let nodes: HashMap<&str, &Value> = list(&meta["resolve"]["nodes"])
            .filter_map(|n| Some((n["id"].as_str()?, n)))
            .collect();
        let own: HashSet<&str> = list(&meta["workspace_members"])
            .filter_map(Value::as_str)
            .collect();
        let mut todo: Vec<&str> = own
            .iter()
            .copied()
            .filter(|id| {
                packages
                    .get(id)
                    .is_some_and(|p| SHIPPED.contains(&p["name"].as_str().unwrap_or("")))
            })
            .collect();
        if todo.len() != SHIPPED.len() {
            return Err("a package of the player is missing from the workspace".into());
        }
        let mut seen: BTreeSet<&str> = todo.iter().copied().collect();
        while let Some(id) = todo.pop() {
            let Some(node) = nodes.get(id) else { continue };
            for dep in list(&node["deps"]) {
                // Built into a program: not what only builds or tests it.
                let normal = list(&dep["dep_kinds"]).any(|k| k["kind"].is_null());
                if let Some(id) = dep["pkg"].as_str()
                    && normal
                    && seen.insert(id)
                {
                    todo.push(id);
                }
            }
        }
        for id in seen {
            if own.contains(id) {
                continue;
            }
            let package = packages
                .get(id)
                .ok_or_else(|| format!("{id} isn't in cargo's list"))?;
            self.one_crate(package)?;
        }
        Ok(())
    }

    fn one_crate(&mut self, p: &Value) -> Result<()> {
        let word = |key: &str| p[key].as_str().unwrap_or("").trim().to_owned();
        let (name, version) = (word("name"), word("version"));
        let manifest = PathBuf::from(word("manifest_path"));
        let folder = manifest
            .parent()
            .ok_or_else(|| format!("{name} has no folder"))?;
        let mut files = licence_files(folder);
        // A crate of a repository of many: the licence is at the repository's top.
        let mut up = folder;
        while files.is_empty()
            && up.components().any(|c| c.as_os_str() == "checkouts")
            && !up.join(".git").exists()
        {
            let Some(parent) = up.parent() else { break };
            up = parent;
            files = licence_files(up);
        }
        if let Some(file) = p["license_file"].as_str() {
            let file = folder.join(file);
            if file.is_file() && !files.contains(&file) {
                files.push(file);
            }
        }
        let mut licence = word("license").replace('/', " OR ");
        if licence.is_empty() && !files.is_empty() {
            licence = "its own licence".into();
        }
        let mut texts = Vec::new();
        for file in files {
            let text = read(&file)?;
            if !text.is_empty() {
                texts.push(self.text(text));
            }
        }
        if texts.is_empty() {
            let authors: Vec<String> = list(&p["authors"])
                .filter_map(Value::as_str)
                .map(|a| a.split('<').next().unwrap_or(a).trim().to_owned())
                .filter(|a| !a.is_empty())
                .collect();
            let holder = if authors.is_empty() {
                format!("the {name} developers")
            } else {
                authors.join(", ")
            };
            texts = self.standard(&licence, &holder).ok_or_else(|| {
                format!("{name} {version} comes without a licence text, and crates/wmp-credits/texts has none for {licence:?}")
            })?;
        }
        texts.dedup();
        let source = [word("repository"), word("homepage")]
            .into_iter()
            .find(|s| s.starts_with("http"))
            .map_or_else(
                || format!("https://crates.io/crates/{name}"),
                |s| s.replacen("http://", "https://", 1),
            );
        self.bundle.entries.push(Entry {
            name,
            version,
            licence,
            texts,
            source,
            note: String::new(),
            kind: Kind::Crate,
        });
        Ok(())
    }

    /// The standard texts of a licence expression, for a crate that comes without its own: all that an AND names, and
    /// those we have of an OR, of which one is enough.
    fn standard(&mut self, licence: &str, holder: &str) -> Option<Vec<u32>> {
        let plain = licence.replace(['(', ')'], " ");
        let mut found = Vec::new();
        for all in plain.split(" AND ") {
            let before = found.len();
            for one in all.split(" OR ") {
                found.extend(self.standard_one(one.trim(), holder).unwrap_or_default());
            }
            if found.len() == before {
                return None;
            }
        }
        Some(found)
    }

    fn standard_one(&mut self, id: &str, holder: &str) -> Option<Vec<u32>> {
        let (id, exception) = id
            .split_once(" WITH ")
            .map_or((id, None), |(a, b)| (a, Some(b)));
        let mut texts = Vec::new();
        match id.trim_end_matches("-or-later").trim_end_matches("-only") {
            "MIT" => {
                let text = read(&self.texts.join("MIT.txt")).ok()?;
                texts.push(format!("Copyright (c) {holder}\n\n{text}"));
            }
            "GPL-3.0" => texts.push(read(&self.licences.join("GPL-3.0.txt")).ok()?),
            "AGPL-3.0" => texts.push(read(&self.licences.join("AGPL-3.0.txt")).ok()?),
            // Any later version may be used, and the player uses 3, whose text builds on the GPL's.
            "LGPL-3.0" | "LGPL-2.1" | "LGPL-2.0" => {
                texts.push(read(&self.licences.join("LGPL-3.0.txt")).ok()?);
                texts.push(read(&self.licences.join("GPL-3.0.txt")).ok()?);
            }
            other => {
                let file = format!("{other}.txt");
                let ours = read(&self.texts.join(&file));
                texts.push(ours.or_else(|_| read(&self.licences.join(&file))).ok()?);
            }
        }
        if let Some(exception) = exception {
            // Also when it is somewhere in the licence's own file, as OpenJDK's is: it is what a reader looks for.
            texts.push(read(&self.texts.join(format!("{exception}.txt"))).ok()?);
        }
        Some(texts.into_iter().map(|t| self.text(t)).collect())
    }

    /// Rust's own library, which is in every program and which cargo doesn't list.
    fn rust(&mut self) -> Result<()> {
        let said = Command::new(var("RUSTC")?)
            .arg("--version")
            .output()
            .map_err(|e| format!("rustc: {e}"))?;
        let version = String::from_utf8_lossy(&said.stdout)
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .to_owned();
        let licence = "MIT OR Apache-2.0";
        let texts = self
            .standard(licence, "The Rust Project Developers")
            .ok_or("no text for Rust's standard library")?;
        self.bundle.entries.push(Entry {
            name: "Rust standard library".into(),
            version,
            licence: licence.into(),
            texts,
            source: "https://github.com/rust-lang/rust".into(),
            note: "Built into every program of the player.".into(),
            kind: Kind::Library,
        });
        Ok(())
    }

    // ------------------------------------------------------------ native libraries

    fn libraries(&mut self) -> Result<()> {
        let table = read(&self.licences.join("THIRD-PARTY.tsv"))?;
        let notices = sections(&read(&self.licences.join("THIRD-PARTY.txt"))?);
        for line in table.lines().skip(1).filter(|l| !l.trim().is_empty()) {
            let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
            let [name, version, licence, source, linked, token] = cells[..] else {
                return Err(format!("THIRD-PARTY.tsv: not six columns: {line}"));
            };
            if !self.ships(name, linked, token) {
                continue;
            }
            let mut texts = Vec::new();
            if let Some(notice) = notice_of(&notices, name, token) {
                texts.push(self.text(notice.to_owned()));
            }
            // The notice names the standard licences, which come whole after it. A licence of a few lines is in the
            // notice itself, with whose it is.
            match self.standard(licence, &format!("the {name} developers")) {
                Some(more) if texts.is_empty() || long(licence) => texts.extend(more),
                _ => {}
            }
            if texts.is_empty() {
                return Err(format!(
                    "{name} has no notice in THIRD-PARTY.txt, and crates/wmp-credits/texts has no text for {licence:?}"
                ));
            }
            let version = if version == "-" { "" } else { version };
            self.bundle.entries.push(Entry {
                name: name.into(),
                version: version.into(),
                licence: licence.into(),
                texts,
                source: source.into(),
                note: how(linked).into(),
                kind: if licence.starts_with("OFL") {
                    Kind::Asset
                } else {
                    Kind::Library
                },
            });
        }
        Ok(())
    }

    /// Whether a row of the list is in this target's package.
    fn ships(&self, name: &str, linked: &str, token: &str) -> bool {
        // A Fire TV's Vega OS has desktop Linux's targets, and is told apart by `--cfg vega`.
        let vega = std::env::var_os("CARGO_CFG_VEGA").is_some();
        let (windows, linux) = (
            self.target.contains("windows"),
            self.target.contains("linux") && !self.target.contains("android") && !vega,
        );
        let desktop = !vega
            && !["android", "ios", "tvos"]
                .iter()
                .any(|os| self.target.contains(os));
        // The desktop systems there are packages for, which is what scripts/java-runtime.lock has a Java for.
        let packaged = windows || linux || self.target.contains("apple-darwin");
        match linked {
            // Cargo knows these better, and a sysroot isn't shipped.
            "rust" | "cross-sysroot" => false,
            "cross-static" => token.split_whitespace().any(|t| self.target.starts_with(t)),
            "cd-helper" => desktop && !self.store && !(windows && name.starts_with("libcdio")),
            // The Java runtime, for Blu-rays' menus; its fonts are for Linux, where there may be none.
            // Windows on Arm has a build of its own.
            "java-runtime" if name.starts_with("OpenJDK") => {
                packaged
                    && name.ends_with("Windows on Arm")
                        == self.target.starts_with("aarch64-pc-windows")
            }
            "java-runtime" => packaged && (linux || !token.contains(".ttf")),
            // What these cross systems have of their own is another row, or the system's.
            "ffmpeg-static" if vega => name == "zlib",
            "ffmpeg-static" if name == "zlib" => !self.target.starts_with("aarch64-pc-windows"),
            "bundled-static" => linux,
            _ if token.contains(".dll") => windows,
            _ if token.contains(".so") => linux,
            _ => true,
        }
    }

    fn artwork(&mut self) -> Result<()> {
        let licence = "Apache-2.0";
        let texts = self
            .standard(licence, "")
            .ok_or("no text for the icons' licence")?;
        self.bundle.entries.push(Entry {
            name: "Material Icons".into(),
            version: String::new(),
            licence: licence.into(),
            texts,
            source: "https://github.com/google/material-design-icons".into(),
            note: "Some of the shapes of the icons on the player's pages follow them.".into(),
            kind: Kind::Asset,
        });
        Ok(())
    }
}

/// Licences whose text isn't in the notice, which only names them.
fn long(licence: &str) -> bool {
    ["GPL", "Apache", "MPL"].iter().any(|l| licence.contains(l))
}

fn how(linked: &str) -> &'static str {
    match linked {
        "ffmpeg-libs" => {
            "Reads and decodes the media. It is beside the program and can be replaced."
        }
        "ffmpeg-static" => "Built into the FFmpeg that comes with the player.",
        "cd-helper" => "Reads optical drives, in a program of its own beside the player.",
        "java-runtime" => {
            "Runs the Java menus of Blu-rays, in a program of its own beside the player."
        }
        "cross-static" => "Built into the FFmpeg that comes with the player, by the compiler.",
        _ => "Comes in the player's package.",
    }
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn metadata(root: &Path, target: &str) -> Result<Value> {
    let ask = |offline: bool| {
        let mut c = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        c.current_dir(root)
            .args(["metadata", "--format-version", "1", "--locked"])
            .args(["--filter-platform", target]);
        if offline {
            c.arg("--offline");
        }
        c.output().map_err(|e| format!("cargo metadata: {e}"))
    };
    // What is being built is already here. Only a crate of another system may not be.
    let mut out = ask(true)?;
    if !out.status.success() {
        out = ask(false)?;
    }
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr)
            .trim()
            .replace('\n', "; ");
        return Err(format!("cargo metadata: {why}"));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))
}

/// The licence, copying and notice files of a folder, and those in a folder called `licenses` there, in order.
fn licence_files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in entries(folder) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let named = ["licen", "unlicen", "copying", "copyright", "notice", "ofl"]
            .iter()
            .any(|start| name.starts_with(start));
        if !named {
            continue;
        }
        if path.is_dir() {
            found.extend(entries(&path).into_iter().filter(|p| is_text(p)));
        } else if is_text(&path) {
            found.push(path);
        }
    }
    found
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    all.sort();
    all
}

fn is_text(path: &Path) -> bool {
    let other = [
        "rs", "toml", "json", "csv", "tsv", "py", "sh", "html", "hbs",
    ];
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    path.is_file() && !other.contains(&extension.to_lowercase().as_str())
}

/// The notices of `THIRD-PARTY.txt`, by their heading: two blank lines come before each.
fn sections(text: &str) -> Vec<(String, String)> {
    text.split("\n\n\n")
        .map(str::trim)
        .filter_map(|s| Some((s.lines().next()?.to_lowercase(), s.to_owned())))
        .collect()
}

/// The notice of a row: the heading that begins with or lists its name, or else names one of its files.
fn notice_of<'a>(notices: &'a [(String, String)], name: &str, token: &str) -> Option<&'a str> {
    let name = name.to_lowercase();
    let has = |heading: &str, name: &str| {
        heading.match_indices(name).any(|(at, _)| {
            let ends = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '-');
            ends(heading[..at].chars().next_back())
                && ends(heading[at + name.len()..].chars().next())
        })
    };
    notices
        .iter()
        .find(|(heading, _)| has(heading, &name))
        .or_else(|| {
            notices.iter().find(|(heading, _)| {
                token
                    .split_whitespace()
                    .any(|t| t.len() > 3 && has(heading, &t.to_lowercase()))
            })
        })
        .map(|(_, text)| text.as_str())
}
