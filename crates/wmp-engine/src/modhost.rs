//! Runs the player's disc modules the way WittyMediaServer runs its own: each has a built-in copy that always
//! works, and a newer signed release can replace it without a new player. A downloaded version runs as a
//! separate, limited process, is checked against its signature every time it starts, and is taken back out by
//! itself if it keeps failing.
//!
//! This module has no network code. Downloading is the updater's job, in a program of its own that only runs
//! when the viewer asks.

mod manifest;
mod protocol;
mod remote;
mod sandbox;
mod version;

pub use manifest::{
    API, DELIVERY_HELPER, HELPER_FLAG, MANIFEST_FILE, MIN_API, Manifest, Platform, Problem, STATUS_STABLE, archive_name,
    manifest_name, sums_name, top_folder,
};
pub use protocol::{CallError, Conn, Hello, MAX_BLOB, MAX_LINE, Reply};
pub use remote::{CALL_LIMIT, ModuleCalls, Remote, START_LIMIT, StartOptions};
pub use version::{at_most, compare, prerelease, valid};

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The public half of the key that signs this project's releases, the same one WittyMediaServer trusts.
pub const RELEASE_KEY: &str = "VsPm/CW2lhxXrMSbWZJYwAGtT420DWVEbTB3ub47CHE=";

/// In a version's folder, next to its files, so they can be checked again.
pub const SIGNED_LIST: &str = "SHA256SUMS.txt";
pub const SIGNED_SIG: &str = "SHA256SUMS.txt.sig";

/// How many calls in a row may fail at the process level (a crash, a hang, garbage) before that version is
/// taken back out. A disc a parser refuses isn't one.
pub const FAIL_LIMIT: u32 = 3;

/// A problem, in words the viewer can read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

impl Error {
    pub fn new(s: impl Into<String>) -> Error {
        Error(s.into())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        Error(e.to_string())
    }
}

/// One module the player knows. Only these are accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub repo: String,
    /// The built-in copy's version.
    pub builtin: String,
}

/// What's remembered about a module.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub active: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub previous: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub blocked: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub failures: u32,
    /// Says in plain words what last happened, for Settings.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The keys that may sign a module.
pub fn default_keys() -> Vec<VerifyingKey> {
    let raw = base64::engine::general_purpose::STANDARD.decode(RELEASE_KEY).unwrap_or_default();
    <[u8; 32]>::try_from(raw.as_slice()).ok().and_then(|b| VerifyingKey::from_bytes(&b).ok()).into_iter().collect()
}

/// Where modules live: the viewer's own data, never the program's folder.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("WMP_DATA").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d).join("modules"));
    }
    let cache = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    cache.map(|c| c.join("WittyMediaPlayer").join("modules"))
}

/// Checks a signature against the exact bytes of a checksum list.
pub fn verify_sums(sums: &[u8], sig: &[u8], keys: &[VerifyingKey]) -> Result<(), Error> {
    let bad = || Error::new("its signature is not valid");
    let text = std::str::from_utf8(sig).map_err(|_| bad())?;
    let raw = base64::engine::general_purpose::STANDARD.decode(text.trim()).map_err(|_| bad())?;
    let sig = Signature::from_slice(&raw).map_err(|_| bad())?;
    if keys.iter().any(|k| k.verify_strict(sums, &sig).is_ok()) { Ok(()) } else { Err(bad()) }
}

/// Reads a checksum list into name and lowercase hex digest.
pub fn parse_sums(b: &[u8]) -> Result<BTreeMap<String, String>, Error> {
    let text = String::from_utf8_lossy(b);
    let mut out = BTreeMap::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        // ^([0-9a-fA-F]{64}) [ *](.+)$
        let ok = bytes.len() > 66
            && bytes[..64].iter().all(u8::is_ascii_hexdigit)
            && bytes[64] == b' '
            && (bytes[65] == b' ' || bytes[65] == b'*');
        if !ok {
            return Err(Error::new("its checksum list is unreadable"));
        }
        out.insert(line[66..].to_string(), line[..64].to_ascii_lowercase());
    }
    if out.is_empty() {
        return Err(Error::new("its checksum list is empty"));
    }
    Ok(out)
}

/// The SHA-256 of some bytes, as hex.
pub fn sum(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn file_sum(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex(&h.finalize()))
}

/// A module as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub id: String,
    pub name: String,
    pub builtin: String,
    #[serde(rename = "inUse")]
    pub in_use: String,
    #[serde(rename = "isBuiltin")]
    pub is_builtin: bool,
    #[serde(rename = "canGoBack")]
    pub can_go_back: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// What plays a module's discs now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub version: String,
    pub dir: PathBuf,
    /// The program to run; `None` for the built-in copy.
    pub entry: Option<PathBuf>,
    /// Why it isn't what was chosen, in plain words.
    pub note: String,
}

/// Keeps the installed versions of the modules.
#[derive(Clone)]
pub struct Manager {
    /// `<data>/modules`
    pub dir: PathBuf,
    /// This player's version.
    pub host: String,
    pub keys: Vec<VerifyingKey>,
    pub modules: Vec<Module>,
    pub platform: Platform,
}

impl Manager {
    pub fn new(dir: PathBuf, host: &str, keys: Vec<VerifyingKey>, modules: Vec<Module>) -> Manager {
        Manager { dir, host: host.to_string(), keys, modules, platform: Platform::current() }
    }

    /// The player's own modules, with the project's key and the viewer's data folder. Keep each built-in
    /// version in step with the engine that ships in the player.
    pub fn for_player(host: &str, builtin_dvd: &str, builtin_bluray: &str) -> Manager {
        let modules = vec![
            Module { id: "wittydvdplayer".into(), name: "WittyDVD for WittyMediaPlayer".into(), repo: "wittywilla/WittyDVD".into(), builtin: builtin_dvd.into() },
            Module { id: "wittyblurayplayer".into(), name: "WittyBluray for WittyMediaPlayer".into(), repo: "wittywilla/WittyBluray".into(), builtin: builtin_bluray.into() },
        ];
        Manager::new(default_dir().unwrap_or_default(), host, default_keys(), modules)
    }

    /// Finds a known module.
    pub fn module(&self, id: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.id == id)
    }

    fn module_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    /// Where a version of a module is kept.
    pub fn version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.module_dir(id).join("versions").join(version)
    }

    /// Reads what's remembered. Nothing remembered is the built-in copy.
    pub fn load_state(&self, id: &str) -> State {
        std::fs::read(self.module_dir(id).join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Writes it atomically.
    pub fn save_state(&self, id: &str, s: &State) -> Result<(), Error> {
        let dir = self.module_dir(id);
        std::fs::create_dir_all(&dir)?;
        let b = serde_json::to_vec_pretty(s).map_err(|e| Error::new(e.to_string()))?;
        let tmp = dir.join(format!("state-{}.tmp", std::process::id()));
        std::fs::write(&tmp, b)?;
        if let Err(e) = std::fs::rename(&tmp, dir.join("state.json")) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    /// Says, in the viewer's words, why a version can't run on this player.
    pub fn supports(&self, man: &Manifest) -> Result<(), Error> {
        man.supports(&self.host, MIN_API, API)
    }

    /// Checks a folder against its signed list: every file there and no others, and a manifest for this
    /// module and version. It runs each time a version starts, so a file changed afterwards is refused.
    pub fn verify_dir(&self, module: &Module, version: &str, dir: &Path) -> Result<Manifest, Error> {
        let sums = std::fs::read(dir.join(SIGNED_LIST)).map_err(|e| Error::new(format!("its signed list is missing: {e}")))?;
        let sig = std::fs::read(dir.join(SIGNED_SIG)).map_err(|e| Error::new(format!("its signature is missing: {e}")))?;
        verify_sums(&sums, &sig, &self.keys)?;
        let list = parse_sums(&sums)?;
        let top = format!("{}/", top_folder(&module.id, version, &self.platform));
        let want: BTreeMap<&str, &String> = list.iter().filter_map(|(n, h)| n.strip_prefix(&top).map(|r| (r, h))).collect();
        if want.is_empty() {
            return Err(Error::new("it has no files for this computer"));
        }
        let mut seen = 0;
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d)? {
                let e = e?;
                let path = e.path();
                let t = e.file_type()?;
                let rel = path.strip_prefix(dir).map_err(|e| Error::new(e.to_string()))?.to_string_lossy().replace('\\', "/");
                if t.is_dir() {
                    stack.push(path);
                    continue;
                }
                if rel == SIGNED_LIST || rel == SIGNED_SIG {
                    continue;
                }
                if t.is_symlink() {
                    return Err(Error::new(format!("{rel} is a link")));
                }
                let Some(h) = want.get(rel.as_str()) else {
                    return Err(Error::new(format!("{rel} isn't in its signed list")));
                };
                if file_sum(&path)? != **h {
                    return Err(Error::new(format!("{rel} doesn't match its signed checksum")));
                }
                seen += 1;
            }
        }
        if seen != want.len() {
            return Err(Error::new("some of its files are missing"));
        }
        let man = Manifest::parse(&std::fs::read(dir.join(MANIFEST_FILE))?)?;
        if man.id != module.id || man.version != version || !man.repo.eq_ignore_ascii_case(&module.repo) || man.delivery != DELIVERY_HELPER {
            return Err(Error::new(format!("its manifest says {} {}", man.id, man.version)));
        }
        Ok(man)
    }

    /// Takes the first of these that passes: the chosen version, the previous one, the built-in copy. The
    /// built-in copy is also used if it's newer than what's installed.
    pub fn choose(&self, module: &Module) -> Choice {
        let s = self.load_state(&module.id);
        let mut note = String::new();
        for v in [&s.active, &s.previous] {
            if v.is_empty() {
                continue;
            }
            if let Some(why) = s.blocked.get(v) {
                note = format!("Version {v} isn't used: {why}");
                continue;
            }
            if compare(v, &module.builtin).is_le() {
                continue;
            }
            let dir = self.version_dir(&module.id, v);
            let checked = self.verify_dir(module, v, &dir).and_then(|man| self.supports(&man).map(|()| man));
            match checked {
                Ok(man) => {
                    let entry = dir.join(man.entry_file(self.platform.os));
                    return Choice { version: v.clone(), dir, entry: Some(entry), note };
                }
                Err(e) => note = format!("Version {v} isn't used: {e}."),
            }
        }
        Choice { version: module.builtin.clone(), dir: PathBuf::new(), entry: None, note }
    }

    /// Resets the count of failures in a row.
    pub fn call_ok(&self, module: &Module) {
        let mut s = self.load_state(&module.id);
        if s.failures != 0 {
            s.failures = 0;
            let _ = self.save_state(&module.id, &s);
        }
    }

    /// Counts a process-level failure, and takes the version back out after too many in a row. It says
    /// whether it did.
    pub fn call_failed(&self, module: &Module, version: &str, reason: &str) -> bool {
        let mut s = self.load_state(&module.id);
        s.failures += 1;
        let mut rolled = false;
        if s.failures >= FAIL_LIMIT {
            s.blocked.insert(version.to_string(), reason.to_string());
            s.failures = 0;
            s.note = format!("Version {version} kept failing ({reason}), so it was taken back out.");
            if s.active == version {
                s.active = std::mem::take(&mut s.previous);
            }
            rolled = true;
        }
        let _ = self.save_state(&module.id, &s);
        rolled
    }

    /// Goes back by hand, to the previous version or the built-in copy. The version left stays blocked from
    /// being chosen by itself, until it's installed again.
    pub fn rollback(&self, module: &Module) -> Result<String, Error> {
        let mut s = self.load_state(&module.id);
        if s.active.is_empty() {
            return Err(Error::new("this module is already using its built-in copy"));
        }
        s.blocked.insert(s.active.clone(), "you went back from it".into());
        s.active = std::mem::take(&mut s.previous);
        s.failures = 0;
        s.note.clear();
        self.save_state(&module.id, &s)?;
        Ok(self.choose(module).version)
    }

    /// Records a finished install, keeps only the versions that could be used, and clears any block on it,
    /// since the viewer chose it.
    pub fn installed(&self, module: &Module, version: &str) -> Result<(), Error> {
        let mut s = self.load_state(&module.id);
        if s.active != version {
            s.previous = std::mem::replace(&mut s.active, version.to_string());
        }
        s.blocked.remove(version);
        s.failures = 0;
        s.note.clear();
        self.save_state(&module.id, &s)?;
        let versions = self.module_dir(&module.id).join("versions");
        if let Ok(entries) = std::fs::read_dir(&versions) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name != s.active && name != s.previous {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        Ok(())
    }

    /// Lists every module.
    pub fn statuses(&self) -> Vec<Status> {
        self.modules
            .iter()
            .map(|m| {
                let c = self.choose(m);
                let s = self.load_state(&m.id);
                Status {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    builtin: m.builtin.clone(),
                    in_use: c.version,
                    is_builtin: c.entry.is_none(),
                    can_go_back: !s.active.is_empty(),
                    note: if c.note.is_empty() { s.note } else { c.note },
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_key_is_a_key() {
        assert_eq!(default_keys().len(), 1);
    }

    #[test]
    fn sums_are_read_strictly() {
        let h = "a".repeat(64);
        let l = parse_sums(format!("{h}  one\n{}  *two words\r\n\n", "B".repeat(64)).as_bytes()).unwrap();
        assert_eq!(l["one"], h);
        assert_eq!(l["two words"], "b".repeat(64));
        assert!(parse_sums(b"").is_err());
        assert!(parse_sums(b"xyz  file").is_err());
        assert_eq!(sum(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn signatures_are_checked() {
        assert!(verify_sums(b"x", b"!!", &default_keys()).is_err());
        assert!(verify_sums(b"x", base64::engine::general_purpose::STANDARD.encode([0u8; 64]).as_bytes(), &default_keys()).is_err());
    }
}
