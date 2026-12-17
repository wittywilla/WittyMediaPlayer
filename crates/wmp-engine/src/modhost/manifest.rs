//! A module's manifest (`module.json`), as signed releases carry it, and the names of a release's files.

use super::version::{at_most, parse_max, valid, Max};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The module API this player speaks: the contract between a host and its modules.
pub const API: u32 = 6;
/// The oldest module API a player takes.
pub const MIN_API: u32 = 6;
/// The manifest's name in a module's folder and in a release.
pub const MANIFEST_FILE: &str = "module.json";
/// What a helper is started with.
pub const HELPER_FLAG: &str = "--wms-helper";

pub const DELIVERY_HELPER: &str = "helper";
pub const DELIVERY_PROGRAM: &str = "program";
pub const DELIVERY_WEB: &str = "web";
pub const DELIVERY_LIBRARY: &str = "library";
pub const DELIVERY_BUILTIN: &str = "builtin";

pub const STATUS_STABLE: &str = "stable";
pub const STATUS_BETA: &str = "beta";
pub const STATUS_EXPERIMENTAL: &str = "experimental";
pub const STATUS_INCOMPLETE: &str = "incomplete";

const MAX_STATUS_NOTE: usize = 500;
const MAX_TEXT: usize = 2000;
const MAX_LISTED: usize = 64;
const MAX_CAPABILITIES: usize = 4096;
const MAX_PAGES: usize = 16;

/// A page a module adds to the app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub r#where: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
}

/// One version of a module.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub repo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub license: String,
    pub delivery: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entry: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub style: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_entry: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_style: String,
    pub api: u32,
    pub min_server: String,
    pub max_server: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub capabilities: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub data_format: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub data_from: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updates: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stays: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub core: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Page>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status_note: String,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn all(s: &str, first: impl Fn(char) -> bool, rest: impl Fn(char) -> bool, max: usize) -> bool {
    let mut it = s.chars();
    match it.next() {
        Some(c) if first(c) => {}
        _ => return false,
    }
    s.len() <= max && it.all(rest)
}

fn is_id(s: &str) -> bool {
    // ^[a-z][a-z0-9]{1,63}$
    s.len() >= 2 && all(s, |c| c.is_ascii_lowercase(), |c| c.is_ascii_lowercase() || c.is_ascii_digit(), 64)
}

fn is_entry(s: &str) -> bool {
    // ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$
    all(s, |c| c.is_ascii_alphanumeric(), |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'), 64)
}

fn is_word(s: &str) -> bool {
    // ^[a-z][a-z0-9-]{0,63}$
    all(s, |c| c.is_ascii_lowercase(), |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-', 64)
}

fn is_repo(s: &str) -> bool {
    // ^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$
    let Some((owner, name)) = s.split_once('/') else { return false };
    !owner.is_empty()
        && !name.is_empty()
        && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn hidden_rune(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x061c | 0x200b | 0x200e | 0x200f | 0x2060 | 0xfeff) || (0x202a..=0x202e).contains(&u) || (0x2066..=0x2069).contains(&u)
}

/// One line of plain text: no control characters and nothing that hides what it says.
fn plain_text(s: &str, limit: usize, lines: bool) -> bool {
    if s.len() > limit {
        return false;
    }
    s.chars().all(|c| (lines && (c == '\n' || c == '\t')) || !(c.is_control() || hidden_rune(c)))
}

/// One thing wrong with a manifest: the field, as `module.json` spells it, and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub field: String,
    pub message: String,
}

impl Manifest {
    /// Reads and checks a manifest.
    pub fn parse(raw: &[u8]) -> Result<Manifest, super::Error> {
        let m: Manifest = serde_json::from_slice(raw).map_err(|e| super::Error::new(format!("unreadable manifest: {e}")))?;
        m.validate()?;
        Ok(m)
    }

    /// Checks that a manifest makes sense on its own, and reports the first problem.
    pub fn validate(&self) -> Result<(), super::Error> {
        match self.problems().into_iter().next() {
            None => Ok(()),
            Some(p) if p.field == "id" => Err(super::Error::new(format!("manifest: {}", p.message))),
            Some(p) => Err(super::Error::new(format!("manifest of {}: {}", self.id, p.message))),
        }
    }

    pub fn has_web(&self) -> bool {
        self.delivery == DELIVERY_WEB || !self.web_entry.is_empty()
    }

    pub fn per_platform(&self) -> bool {
        self.delivery == DELIVERY_HELPER || self.delivery == DELIVERY_PROGRAM
    }

    /// Everything wrong with a manifest on its own, in the order of its fields.
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        let mut bad = |field: &str, message: String| out.push(Problem { field: field.to_string(), message });
        if !is_id(&self.id) {
            bad("id", format!("{:?} is not a module id (lowercase letters and digits)", self.id));
        }
        if self.name.is_empty() {
            bad("name", "no name".into());
        } else if !plain_text(&self.name, 64, false) {
            bad("name", "the name must be one line of plain text, at most 64 bytes, with no hidden characters".into());
        }
        if !valid(&self.version) {
            bad("version", format!("{:?} is not a version", self.version));
        }
        if !is_repo(&self.repo) {
            bad("repo", format!("{:?} is not a GitHub repository (owner/name)", self.repo));
        }
        if self.api < 1 {
            bad("api", "api must be 1 or more".into());
        }
        let min_ok = valid(&self.min_server);
        if !min_ok {
            bad("minServer", format!("minServer {:?} is not a version", self.min_server));
        }
        match parse_max(&self.max_server) {
            None => bad("maxServer", format!("maxServer {:?} is not a version or a series such as 0.5.x", self.max_server)),
            Some(max) => {
                if min_ok && !at_most(&self.min_server, &self.max_server) {
                    bad("maxServer", format!("minServer {} is past maxServer {}", self.min_server, self.max_server));
                } else if let Max::Series(s) = max
                    && self.api >= 6
                    && s.len() < 2
                {
                    bad(
                        "maxServer",
                        format!("maxServer {} covers every {}.x server: from module API 6 it is one series, such as 0.9.x", self.max_server, s[0]),
                    );
                }
            }
        }
        if self.api >= 6 && self.status.is_empty() {
            bad(
                "status",
                format!(
                    "from module API 6 every version says how finished it is: {STATUS_STABLE}, {STATUS_BETA}, {STATUS_EXPERIMENTAL} or {STATUS_INCOMPLETE}"
                ),
            );
        }
        match self.delivery.as_str() {
            DELIVERY_HELPER | DELIVERY_PROGRAM => {
                if !is_entry(&self.entry) {
                    bad("entry", format!("entry {:?} is not a program name", self.entry));
                }
            }
            DELIVERY_WEB => {
                for (field, name) in [("entry", &self.entry), ("style", &self.style)] {
                    if !name.is_empty() && !is_entry(name) {
                        bad(field, format!("{name:?} is not a file name in the bundle"));
                    }
                }
            }
            DELIVERY_LIBRARY | DELIVERY_BUILTIN => {}
            d => bad("delivery", format!("delivery {d:?} is not helper, program, web, library or builtin")),
        }
        if self.data_format < 0 || self.data_from < 0 || self.data_from > self.data_format {
            bad("dataFrom", format!("dataFrom {} and dataFormat {} don't make sense", self.data_from, self.data_format));
        }
        for (field, s) in [("group", &self.group), ("summary", &self.summary), ("updates", &self.updates), ("stays", &self.stays)] {
            if s.len() > MAX_TEXT {
                bad(field, format!("a description is too long (at most {MAX_TEXT} bytes)"));
            }
        }
        for (field, n) in [
            ("needs", self.needs.len()),
            ("permissions", self.permissions.len()),
            ("libraries", self.libraries.len()),
            ("requires", self.requires.len()),
        ] {
            if n > MAX_LISTED {
                bad(field, format!("too many entries in a list (at most {MAX_LISTED})"));
            }
        }
        for (i, s) in self.needs.iter().enumerate() {
            if s.len() > MAX_TEXT {
                bad(&format!("needs[{i}]"), "a need is described at too great a length".into());
            }
        }
        for (i, p) in self.permissions.iter().enumerate() {
            if !matches!(p.as_str(), "network" | "programs" | "devices" | "data") {
                bad(&format!("permissions[{i}]"), format!("{p:?} is not a permission"));
            }
        }
        if !self.pages.is_empty() && !self.has_web() {
            bad("pages", "only a web bundle can draw a page".into());
        }
        if self.programs.len() > MAX_LISTED {
            bad("programs", "too many programs".into());
        }
        for (i, p) in self.programs.iter().enumerate() {
            if !is_entry(p) || !self.per_platform() {
                bad(&format!("programs[{i}]"), format!("{p:?} is not a program that can come with it"));
            }
        }
        for (field, name) in [("webEntry", &self.web_entry), ("webStyle", &self.web_style)] {
            if !name.is_empty() && (!is_entry(name) || !self.per_platform()) {
                bad(field, format!("{name:?} is not a file of a helper's web part"));
            }
        }
        if self.pages.len() > MAX_PAGES {
            bad("pages", format!("too many pages (at most {MAX_PAGES})"));
        }
        let mut seen: Vec<&str> = Vec::new();
        for (i, p) in self.pages.iter().enumerate() {
            let at = format!("pages[{i}]");
            if !is_word(&p.id) || seen.contains(&p.id.as_str()) {
                bad(&format!("{at}.id"), format!("{:?} is not a page's id, or there are two of it", p.id));
            } else if p.title.is_empty() || !plain_text(&p.title, 64, false) {
                bad(&format!("{at}.title"), format!("page {} needs a title, in one line of plain text", p.id));
            } else if p.r#where != "main" && p.r#where != "settings" {
                bad(&format!("{at}.where"), format!("page {} is listed in {:?}, not main or settings", p.id, p.r#where));
            } else if !p.icon.is_empty() && !is_word(&p.icon) {
                bad(&format!("{at}.icon"), format!("page {} has {:?} for an icon", p.id, p.icon));
            }
            seen.push(&p.id);
        }
        let total: usize = self.capabilities.iter().map(|(k, v)| k.len() + v.len() + v.iter().map(String::len).sum::<usize>()).sum();
        if total > MAX_CAPABILITIES {
            bad("capabilities", format!("its capabilities are too large (at most {MAX_CAPABILITIES} bytes)"));
        }
        match self.status.as_str() {
            "" | STATUS_STABLE | STATUS_BETA | STATUS_EXPERIMENTAL | STATUS_INCOMPLETE => {}
            s => bad(
                "status",
                format!("{s:?} is not a status: it is {STATUS_STABLE}, {STATUS_BETA}, {STATUS_EXPERIMENTAL} or {STATUS_INCOMPLETE} (or left out, which is {STATUS_STABLE})"),
            ),
        }
        let note = &self.status_note;
        if note.chars().count() > MAX_STATUS_NOTE || !plain_text(note, 4 * MAX_STATUS_NOTE, false) {
            bad("statusNote", format!("it is one line of plain text of at most {MAX_STATUS_NOTE} characters, with no control characters"));
        } else if note.trim().is_empty() && (self.status == STATUS_EXPERIMENTAL || self.status == STATUS_INCOMPLETE) {
            bad("statusNote", format!("a version that says it is {} says what isn't done or may break, in statusNote", self.status));
        }
        out
    }

    /// Says, in the viewer's words, why this version can't run on a player of this version and module API range.
    pub fn supports(&self, player: &str, min_api: u32, max_api: u32) -> Result<(), super::Error> {
        use super::version::compare;
        use std::cmp::Ordering;
        let e = |s: String| Err(super::Error::new(s));
        if !valid(player) {
            return e(format!("this player's version ({player:?}) can't be compared, so it can't use {}", self.name));
        }
        if compare(player, &self.min_server) == Ordering::Less {
            return e(format!("{} {} needs WittyMediaPlayer {} or newer, and this player is {player}", self.name, self.version, self.min_server));
        }
        if !at_most(player, &self.max_server) {
            return e(format!("{} {} supports WittyMediaPlayer up to {}, and this player is {player}", self.name, self.version, self.max_server));
        }
        if self.api > max_api {
            return e(format!(
                "{} {} needs a newer player: it uses module API {}, and this player has up to {max_api}",
                self.name, self.version, self.api
            ));
        }
        if self.api < min_api {
            return e(format!(
                "{} {} is too old for this player: it uses module API {}, and this player needs at least {min_api}. Install a version built for module API {min_api}",
                self.name, self.version, self.api
            ));
        }
        Ok(())
    }

    /// The helper program's file name on a system (`windows`, `linux`, `darwin`...).
    pub fn entry_file(&self, os: &str) -> String {
        if os == "windows" { format!("{}.exe", self.entry) } else { self.entry.clone() }
    }
}

/// The platform names a release's files use: `linux`/`darwin`/`windows`, `amd64`/`arm64`/`arm`/`386`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Platform {
    /// The platform this player was built for.
    pub fn current() -> Platform {
        let os = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else if cfg!(target_os = "freebsd") {
            "freebsd"
        } else {
            "linux"
        };
        let arch = if cfg!(target_arch = "x86_64") {
            "amd64"
        } else if cfg!(target_arch = "aarch64") {
            "arm64"
        } else if cfg!(target_arch = "arm") {
            "arm"
        } else {
            "386"
        };
        Platform { os, arch }
    }
}

fn bare(ver: &str) -> &str {
    ver.strip_prefix('v').unwrap_or(ver)
}

/// The one folder inside a release's archive.
pub fn top_folder(id: &str, ver: &str, p: &Platform) -> String {
    let label = if p.os == "linux" && p.arch == "arm" { "armv7" } else { p.arch };
    format!("{id}-{}-{}-{label}", bare(ver), p.os)
}

/// The release archive for a platform.
pub fn archive_name(id: &str, ver: &str, p: &Platform) -> String {
    let ext = if p.os == "windows" { ".zip" } else { ".tar.gz" };
    format!("{}{ext}", top_folder(id, ver, p))
}

/// The signed list of a release's hashes; its signature adds `.sig`.
pub fn sums_name(id: &str, ver: &str) -> String {
    format!("{id}-{}-SHA256SUMS.txt", bare(ver))
}

/// The copy of the manifest attached to a release.
pub fn manifest_name(id: &str, ver: &str) -> String {
    format!("{id}-{}-module.json", bare(ver))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Manifest {
        Manifest {
            id: "wittydvdplayer".into(),
            name: "WittyDVD for WittyMediaPlayer".into(),
            version: "0.1.0".into(),
            repo: "wittywilla/WittyDVD".into(),
            delivery: DELIVERY_HELPER.into(),
            entry: "wittydvd-player".into(),
            api: API,
            min_server: "0.1.0".into(),
            max_server: "0.1.x".into(),
            status: STATUS_STABLE.into(),
            ..Default::default()
        }
    }

    #[test]
    fn manifests_are_checked() {
        let raw = serde_json::to_vec(&good()).unwrap();
        assert_eq!(Manifest::parse(&raw).unwrap(), good());
        let mut m = good();
        m.status.clear();
        assert!(m.validate().unwrap_err().to_string().contains("how finished"));
        let mut m = good();
        m.max_server = "0.x".into();
        assert!(m.validate().is_err());
        let mut m = good();
        m.name = "evil\u{202e}name".into();
        assert!(m.validate().is_err());
        assert!(Manifest::parse(b"{").is_err());
    }

    #[test]
    fn files_are_named_as_releases_name_them() {
        let linux = Platform { os: "linux", arch: "arm" };
        assert_eq!(top_folder("x", "v1.2.3", &linux), "x-1.2.3-linux-armv7");
        assert_eq!(archive_name("x", "1.2.3", &Platform { os: "windows", arch: "amd64" }), "x-1.2.3-windows-amd64.zip");
        assert_eq!(archive_name("x", "1.2.3", &Platform { os: "darwin", arch: "arm64" }), "x-1.2.3-darwin-arm64.tar.gz");
        assert_eq!(sums_name("x", "1.2.3"), "x-1.2.3-SHA256SUMS.txt");
        assert_eq!(manifest_name("x", "1.2.3"), "x-1.2.3-module.json");
        assert_eq!(good().entry_file("windows"), "wittydvd-player.exe");
    }
}
