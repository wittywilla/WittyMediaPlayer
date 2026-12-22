//! The player's own update check, with no network code at all.
//!
//! The disc engines are the ones the player was built with; a newer engine reaches the viewer as a newer player.
//! This looks at GitHub's list of the player's releases, which the updater program has fetched, and believes
//! nothing before its signature is checked: the signed list of checksums, then that the release is newer, fits
//! this computer, and is allowed to be offered (a pre-release only goes to a player that is one). It asks for
//! bytes through [`Fetch`], which only `wmp-updater` implements.

mod version;

pub use version::{compare, prerelease, valid};

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use wmp_core::say;
use wmp_core::words::tr;

/// The public half of the key that signs this project's releases.
pub const RELEASE_KEY: &str = "VsPm/CW2lhxXrMSbWZJYwAGtT420DWVEbTB3ub47CHE=";
/// Where the player's releases are listed.
pub const REPO: &str = "wittywilla/WittyMediaPlayer";
pub const GITHUB_API: &str = "https://api.github.com";

/// Limits on what is read.
pub const MAX_LIST: u64 = 2 << 20;
pub const MAX_SUMS: u64 = 256 << 10;
pub const MAX_SIG: u64 = 4 << 10;
/// Newer releases looked at, newest first.
pub const TOO_MANY: usize = 5;

/// A problem, in words the viewer can read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

impl Error {
    fn new(s: impl Into<String>) -> Error {
        Error(s.into())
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

    /// `windows-amd64`, as release files name it (a 32-bit ARM Linux build is `linux-armv7`).
    pub fn label(&self) -> String {
        let arch = if self.os == "linux" && self.arch == "arm" {
            "armv7"
        } else {
            self.arch
        };
        format!("{}-{arch}", self.os)
    }
}

/// The keys that may sign a release.
pub fn default_keys() -> Vec<VerifyingKey> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(RELEASE_KEY)
        .unwrap_or_default();
    <[u8; 32]>::try_from(raw.as_slice())
        .ok()
        .and_then(|b| VerifyingKey::from_bytes(&b).ok())
        .into_iter()
        .collect()
}

/// Checks a signature against the exact bytes of a checksum list.
pub fn verify_sums(sums: &[u8], sig: &[u8], keys: &[VerifyingKey]) -> Result<(), Error> {
    let bad = || Error::new(tr("its signature is not valid"));
    let text = std::str::from_utf8(sig).map_err(|_| bad())?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| bad())?;
    let sig = Signature::from_slice(&raw).map_err(|_| bad())?;
    if keys.iter().any(|k| k.verify_strict(sums, &sig).is_ok()) {
        Ok(())
    } else {
        Err(bad())
    }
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
        // <64 hex digits> <space> <space or *> <name>
        let ok = bytes.len() > 66
            && bytes[..64].iter().all(u8::is_ascii_hexdigit)
            && bytes[64] == b' '
            && matches!(bytes[65], b' ' | b'*');
        if !ok {
            return Err(Error::new(tr("its checksum list is unreadable")));
        }
        out.insert(line[66..].to_string(), line[..64].to_ascii_lowercase());
    }
    if out.is_empty() {
        return Err(Error::new(tr("its checksum list is empty")));
    }
    Ok(out)
}

/// The SHA-256 of some bytes, as hex.
pub fn sum(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .fold(String::with_capacity(64), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
}

/// How the updater program gets bytes. The one implementation that touches a network is in `wmp-updater`;
/// here it is only a question: what is at this address, at most this many bytes?
pub trait Fetch {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String>;
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GhAsset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    pub size: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GhRelease {
    #[serde(rename = "tag_name")]
    pub tag: String,
    pub draft: bool,
    pub prerelease: bool,
    #[serde(rename = "html_url")]
    pub page: String,
    pub assets: Vec<GhAsset>,
}

/// Reads GitHub's list of releases.
pub fn parse_releases(b: &[u8]) -> Result<Vec<GhRelease>, Error> {
    serde_json::from_slice(b).map_err(|_| Error::new(tr("GitHub's answer is unreadable")))
}

/// Whether an address is one releases come from: HTTPS, and GitHub.
pub fn allowed(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', '\\', ' ']) {
        return false;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return false,
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com")
}

/// How steady a release is, from least to most. Nightlies never carry a `v*` tag, so no
/// tagged release is one; the variant is there for a nightly player, which takes alpha and steadier releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Nightly,
    Alpha,
    Beta,
    Stable,
}

impl Channel {
    /// The channel a version belongs to: `-alpha` is alpha, `-beta` and `-rc` are beta, no suffix is stable.
    /// Any other suffix counts as alpha, the least steady channel that releases.
    pub fn of(version: &str) -> Channel {
        let v = version.strip_prefix('v').unwrap_or(version);
        match v.split_once('-').map(|(_, pre)| {
            pre.split(['.', '+'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        }) {
            None => Channel::Stable,
            Some(pre) if pre == "beta" || pre == "rc" => Channel::Beta,
            Some(pre) if pre == "nightly" => Channel::Nightly,
            Some(_) => Channel::Alpha,
        }
    }

    /// Its name, as the updater takes it on its command line.
    pub fn name(self) -> &'static str {
        match self {
            Channel::Nightly => "nightly",
            Channel::Alpha => "alpha",
            Channel::Beta => "beta",
            Channel::Stable => "stable",
        }
    }

    pub fn parse(name: &str) -> Option<Channel> {
        match name.to_ascii_lowercase().as_str() {
            "nightly" => Some(Channel::Nightly),
            "alpha" => Some(Channel::Alpha),
            "beta" => Some(Channel::Beta),
            "stable" | "master" => Some(Channel::Stable),
            _ => None,
        }
    }

    /// Whether a release of `release`'s channel may reach a player on this one: the same channel or a steadier one.
    pub fn takes(self, release: Channel) -> bool {
        release >= self
    }
}

/// Reads a release tag of the player: `v1.2.3-alpha`.
pub fn version_of(tag: &str) -> Option<&str> {
    let v = tag.strip_prefix('v')?;
    valid(v).then_some(v)
}

/// The signed list of a release's checksums; its signature adds `.sig`.
pub fn sums_name(ver: &str) -> String {
    format!(
        "wittymediaplayer-{}-SHA256SUMS.txt",
        ver.strip_prefix('v').unwrap_or(ver)
    )
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub current: String,
    /// The newest release that fits, or the current version when there is none.
    pub latest: String,
    pub newer: bool,
    /// Where the release is, for the viewer to open; empty when nothing is newer.
    pub url: String,
    /// Why a newer release isn't offered, or why the check failed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Looks for a newer player through a [`Fetch`].
pub struct Checker<F: Fetch> {
    pub fetch: F,
    pub keys: Vec<VerifyingKey>,
    pub platform: Platform,
    /// Where releases are listed. Tests point it elsewhere, along with `any_host`.
    pub api: String,
    pub any_host: bool,
    /// The player's channel. `None` takes it from the running version.
    pub channel: Option<Channel>,
}

impl<F: Fetch> Checker<F> {
    /// A checker for GitHub, over HTTPS only, with the project's key.
    pub fn new(fetch: F) -> Self {
        Checker {
            fetch,
            keys: default_keys(),
            platform: Platform::current(),
            api: GITHUB_API.into(),
            any_host: false,
            channel: None,
        }
    }

    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, Error> {
        if !self.any_host && !allowed(url) {
            return Err(Error::new(tr("that address isn't one releases come from")));
        }
        let b = self.fetch.get(url, limit).map_err(Error)?;
        if b.len() as u64 > limit {
            return Err(Error::new(tr("that file is bigger than it should be")));
        }
        Ok(b)
    }

    /// Believes nothing before checking it: the signed list, then that it names a build for this computer.
    fn verified(&self, version: &str, g: &GhRelease) -> Result<(), Error> {
        let name = sums_name(version);
        let find = |n: &str| g.assets.iter().find(|a| a.name == n);
        let (Some(sums_a), Some(sig_a)) = (find(&name), find(&format!("{name}.sig"))) else {
            return Err(Error::new(tr("its files are incomplete")));
        };
        let sums = self.get(&sums_a.url, MAX_SUMS)?;
        let sig = self.get(&sig_a.url, MAX_SIG)?;
        verify_sums(&sums, &sig, &self.keys)?;
        let list = parse_sums(&sums)?;
        let label = self.platform.label();
        if !list.keys().any(|n| n.contains(&label)) {
            return Err(Error::new(tr("it has no build for this computer")));
        }
        Ok(())
    }

    /// Looks for the newest release that is newer than `current` and fits. A newer one that doesn't fit is
    /// reported in the note, so the reason can be seen.
    pub fn check(&self, current: &str) -> Found {
        let mut out = Found {
            current: current.into(),
            latest: current.into(),
            newer: false,
            url: String::new(),
            note: String::new(),
        };
        let all = match self
            .get(
                &format!("{}/repos/{REPO}/releases?per_page=50", self.api),
                MAX_LIST,
            )
            .and_then(|b| parse_releases(&b))
        {
            Ok(a) => a,
            Err(e) => {
                out.note = say!("Couldn't look for updates: {e}", e);
                return out;
            }
        };
        let channel = self.channel.unwrap_or_else(|| Channel::of(current));
        let mut list: Vec<(&str, &GhRelease)> = all
            .iter()
            .filter_map(|g| version_of(&g.tag).map(|v| (v, g)))
            // Only the player's own channel or a steadier one. GitHub's pre-release mark never reaches a stable player.
            .filter(|(v, g)| {
                let of = if g.prerelease {
                    Channel::of(v).min(Channel::Beta)
                } else {
                    Channel::of(v)
                };
                !g.draft && compare(v, current) == Ordering::Greater && channel.takes(of)
            })
            .collect();
        list.sort_by(|a, b| compare(b.0, a.0));
        for (v, g) in list.into_iter().take(TOO_MANY) {
            match self.verified(v, g) {
                Ok(()) => {
                    out.latest = v.to_string();
                    out.newer = true;
                    out.url = g.page.clone();
                    out.note.clear();
                    return out;
                }
                Err(e) if out.note.is_empty() => {
                    out.note = say!("Version {v} can't be used: {e}.", v, e)
                }
                Err(_) => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
