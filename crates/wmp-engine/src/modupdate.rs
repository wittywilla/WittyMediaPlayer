//! Looks for and installs newer signed releases of the player's disc modules.
//!
//! This code has no network access at all: the updater program fetches bytes, and this checks them. It asks for
//! them through [`Fetch`], which only `wmp-updater` implements. Everything is believed only after its signature,
//! its checksum and its manifest are checked, and a release that doesn't fit this player is refused.

mod archive;

use crate::modhost::{self, Error, Manager, Manifest, Module, Remote};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::Path;
use std::time::Duration;

/// Limits on a release, as for the server's modules.
pub const MAX_LIST: u64 = 2 << 20;
pub const MAX_SUMS: u64 = 256 << 10;
pub const MAX_SIG: u64 = 4 << 10;
pub const MAX_MANIFEST: u64 = 64 << 10;
pub const MAX_ARCHIVE: u64 = 256 << 20;
pub const MAX_UNPACKED: u64 = 2 * MAX_ARCHIVE;
/// Newer releases looked at, newest first.
pub const TOO_MANY: usize = 5;

/// Where releases are listed.
pub const GITHUB_API: &str = "https://api.github.com";

/// How the updater program gets bytes. The one implementation that touches a network is in `wmp-updater`;
/// here it is only a question: what is at this address, at most this many bytes?
pub trait Fetch {
    /// The body at `url`, or why it couldn't be had. It may stop reading past `limit` bytes and say so.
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
    pub assets: Vec<GhAsset>,
}

/// Reads GitHub's list of releases.
pub fn parse_releases(b: &[u8]) -> Result<Vec<GhRelease>, Error> {
    serde_json::from_slice(b).map_err(|_| Error::new("GitHub's answer is unreadable"))
}

/// Whether an address is one modules come from: HTTPS, and GitHub.
pub fn allowed(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("https://") else { return false };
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

/// What a check found for one module.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Reads a module's release tag: `<id>-v1.2.3`. The engine's own tags are left alone.
pub fn version_of<'a>(id: &str, tag: &'a str) -> Option<&'a str> {
    let v = tag.strip_prefix(id)?.strip_prefix("-v")?;
    modhost::valid(v).then_some(v)
}

fn asset<'a>(g: &'a GhRelease, name: &str) -> Option<&'a GhAsset> {
    g.assets.iter().find(|a| a.name == name)
}

/// A release whose list and manifest have been verified.
struct Verified {
    man: Manifest,
    sums: Vec<u8>,
    sig: Vec<u8>,
    archive: GhAsset,
}

/// Talks to GitHub through a [`Fetch`].
pub struct Updater<'a, F: Fetch> {
    pub mgr: &'a Manager,
    pub fetch: F,
    /// Where releases are listed. Tests point it elsewhere, along with `any_host`.
    pub api: String,
    pub any_host: bool,
}

impl<'a, F: Fetch> Updater<'a, F> {
    /// An updater for GitHub, over HTTPS only.
    pub fn new(mgr: &'a Manager, fetch: F) -> Self {
        Updater { mgr, fetch, api: GITHUB_API.to_string(), any_host: false }
    }

    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, Error> {
        if !self.any_host && !allowed(url) {
            return Err(Error::new("that address isn't one modules come from"));
        }
        let b = self.fetch.get(url, limit).map_err(Error)?;
        if b.len() as u64 > limit {
            return Err(Error::new("that file is bigger than it should be"));
        }
        Ok(b)
    }

    fn releases(&self, module: &Module) -> Result<Vec<GhRelease>, Error> {
        parse_releases(&self.get(&format!("{}/repos/{}/releases?per_page=50", self.api, module.repo), MAX_LIST)?)
    }

    /// Fetches a release's small files and believes nothing before checking them.
    fn verified(&self, module: &Module, version: &str, g: &GhRelease) -> Result<Verified, Error> {
        let p = &self.mgr.platform;
        let sums_name = modhost::sums_name(&module.id, version);
        let sig_name = format!("{sums_name}.sig");
        let man_name = modhost::manifest_name(&module.id, version);
        let (Some(sums_a), Some(sig_a), Some(man_a)) = (asset(g, &sums_name), asset(g, &sig_name), asset(g, &man_name)) else {
            return Err(Error::new("its files are incomplete"));
        };
        let Some(arc) = asset(g, &modhost::archive_name(&module.id, version, p)) else {
            return Err(Error::new("it has no build for this computer"));
        };
        let sums = self.get(&sums_a.url, MAX_SUMS)?;
        let sig = self.get(&sig_a.url, MAX_SIG)?;
        modhost::verify_sums(&sums, &sig, &self.mgr.keys)?;
        let list = modhost::parse_sums(&sums)?;
        let raw = self.get(&man_a.url, MAX_MANIFEST)?;
        if list.get(&man_a.name) != Some(&modhost::sum(&raw)) {
            return Err(Error::new("its manifest doesn't match its signed checksum"));
        }
        let man = Manifest::parse(&raw)?;
        // The signature says who made it, and this says it's this version of this module, so a release of one
        // can't be passed off as another, or an old one under a new tag.
        if man.id != module.id || man.version != version || !man.repo.eq_ignore_ascii_case(&module.repo) || man.delivery != modhost::DELIVERY_HELPER {
            return Err(Error::new(format!("its manifest says {} {}", man.id, man.version)));
        }
        Ok(Verified { man, sums, sig, archive: arc.clone() })
    }

    /// Looks for the newest release that fits this player. A newer one that doesn't fit is reported, so the
    /// reason can be seen.
    pub fn check(&self, module: &Module) -> Offer {
        let mut out = Offer { id: module.id.clone(), ..Default::default() };
        let all = match self.releases(module) {
            Ok(a) => a,
            Err(e) => {
                out.note = format!("Couldn't look for updates: {e}");
                return out;
            }
        };
        let now = self.mgr.choose(module).version;
        let host_pre = modhost::prerelease(&self.mgr.host);
        let mut list: Vec<(&str, &GhRelease)> = all
            .iter()
            .filter_map(|g| version_of(&module.id, &g.tag).map(|v| (v, g)))
            // A pre-release only goes to a player that's one itself, or already has one.
            .filter(|(v, g)| {
                !g.draft && modhost::compare(v, &now) == Ordering::Greater && !(modhost::prerelease(v) && !host_pre && !modhost::prerelease(&now))
            })
            .collect();
        list.sort_by(|a, b| modhost::compare(b.0, a.0));
        let blocked = self.mgr.load_state(&module.id).blocked;
        for (v, g) in list.into_iter().take(TOO_MANY) {
            let note = match self.verified(module, v, g) {
                Err(e) => format!("Version {v} can't be used: {e}."),
                Ok(r) => match self.mgr.supports(&r.man) {
                    Err(e) => format!("{e}."),
                    Ok(()) => match blocked.get(v) {
                        Some(why) => format!("Version {v} isn't offered: {why}."),
                        None => {
                            out.version = v.to_string();
                            out.note.clear();
                            return out;
                        }
                    },
                },
            };
            if out.note.is_empty() {
                out.note = note;
            }
        }
        out
    }

    /// Fetches a version and makes it the one in use. Each step leaves what's in use untouched if it fails.
    pub fn install(&self, module: &Module, version: &str) -> Result<(), Error> {
        if !modhost::valid(version) {
            return Err(Error::new("that isn't a version"));
        }
        let all = self.releases(module)?;
        let Some(g) = all.iter().rfind(|g| version_of(&module.id, &g.tag) == Some(version)) else {
            return Err(Error::new(format!("there's no release of version {version}")));
        };
        // 1. The signature, then the manifest and whether it fits this player.
        let r = self.verified(module, version, g).map_err(|e| Error::new(format!("version {version} can't be used: {e}")))?;
        self.mgr.supports(&r.man)?;
        let list = modhost::parse_sums(&r.sums)?;
        // 2. The archive, which must match the signed list.
        if r.archive.size > MAX_ARCHIVE as i64 {
            return Err(Error::new("that release is bigger than it should be"));
        }
        let arc = self.get(&r.archive.url, MAX_ARCHIVE)?;
        if list.get(&r.archive.name) != Some(&modhost::sum(&arc)) {
            return Err(Error::new("the download doesn't match its signed checksum"));
        }
        let dest = self.mgr.version_dir(&module.id, version);
        let versions = dest.parent().ok_or_else(|| Error::new("no place to keep it"))?.to_path_buf();
        std::fs::create_dir_all(&versions)?;
        let stage = tempfile_in(&versions)?;
        let result = self.stage_and_move(module, version, &r, &arc, &stage, &dest);
        let _ = std::fs::remove_dir_all(&stage);
        result?;
        self.mgr.installed(module, version)
    }

    fn stage_and_move(&self, module: &Module, version: &str, r: &Verified, arc: &[u8], stage: &Path, dest: &Path) -> Result<(), Error> {
        // 3. Unpacked with no links, and nothing climbing out of its folder.
        let top = modhost::top_folder(&module.id, version, &self.mgr.platform);
        archive::unpack(arc, &top, stage)?;
        std::fs::write(stage.join(modhost::SIGNED_LIST), &r.sums)?;
        std::fs::write(stage.join(modhost::SIGNED_SIG), &r.sig)?;
        // 4. Every file against the signed list, with nothing extra and nothing missing.
        let man = self.mgr.verify_dir(module, version, stage)?;
        // 5. It has to start and say it's what it's supposed to be.
        let mut rem = Remote::start(&stage.join(man.entry_file(self.mgr.platform.os)), &module.id, version)
            .map_err(|e| Error::new(format!("version {version}: {e}")))?;
        rem.stop();
        // 6. Moved into place.
        let _ = std::fs::remove_dir_all(dest);
        rename_soon(stage, dest)
    }
}

/// A new, empty folder in `dir`, named `.install-*`.
fn tempfile_in(dir: &Path) -> Result<std::path::PathBuf, Error> {
    let pid = std::process::id();
    for n in 0u32..1000 {
        let p = dir.join(format!(".install-{pid}-{n}"));
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::new("no place to unpack it"))
}

/// Allows for a program that has only just run: on Windows, the system or a virus scanner can hold on to its
/// folder for a moment after it ends.
fn rename_soon(from: &Path, to: &Path) -> Result<(), Error> {
    let mut last = None;
    for _ in 0..50 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last.map(Error::from).unwrap_or_else(|| Error::new("it couldn't be moved into place")))
}

#[cfg(test)]
mod tests;
