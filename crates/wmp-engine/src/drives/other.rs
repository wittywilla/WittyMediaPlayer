//! Drives on systems that list their mounts in `/proc/mounts` (Linux). Elsewhere the list is empty, as the old
//! helper's was: those systems' lists come with their releases.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use super::{Drive, DriveError, PROTECTION_UNKNOWN};
use crate::imaging::Source;

/// Only Windows asks the drive for now; the sample reads decide here.
pub fn protection(_root: &str) -> i32 {
    PROTECTION_UNKNOWN
}

/// Picks out optical drives from the system's list of mounts.
pub fn parse_mounts(r: impl Read) -> Vec<Drive> {
    let mut out = Vec::new();
    for line in BufReader::new(r).lines().map_while(Result::ok) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 {
            continue;
        }
        let base = Path::new(f[0])
            .file_name()
            .and_then(|b| b.to_str())
            .unwrap_or("");
        if !(base.starts_with("sr") || base.starts_with("cdrom")) || !f[0].starts_with("/dev/") {
            continue;
        }
        let mount = f[1].replace("\\040", " ");
        let label = Path::new(&mount)
            .file_name()
            .map(|l| l.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".into());
        out.push(Drive {
            path: mount,
            name: f[0].to_string(),
            label,
            media: true,
            audio: false,
        });
    }
    out
}

/// Finds mounted optical drives.
pub fn list() -> Result<Vec<Drive>, DriveError> {
    match std::fs::File::open("/proc/mounts") {
        Ok(f) => Ok(parse_mounts(f)),
        Err(_) => Ok(Vec::new()),
    }
}

/// Says a path is a mounted optical drive.
pub fn is_drive(p: &str) -> bool {
    let Ok(abs) = std::path::absolute(p) else {
        return false;
    };
    let abs = abs.to_string_lossy().into_owned();
    list()
        .unwrap_or_default()
        .iter()
        .any(|d| abs == d.path || abs.starts_with(&format!("{}/", d.path)))
}

/// True for anything mounted.
pub fn has_media(p: &str) -> bool {
    is_drive(p)
}

/// A whole disc, read sector by sector. Not built on this system yet.
#[derive(Debug)]
pub struct RawDisc(());

/// Not built on this system yet.
pub fn open_raw(_root: &str) -> Result<RawDisc, DriveError> {
    Err(DriveError::NoRawAccess)
}

impl Source for RawDisc {
    fn size(&self) -> u64 {
        0
    }
    fn read_at(&self, _buf: &mut [u8], _off: u64) -> std::io::Result<usize> {
        Err(std::io::Error::other(DriveError::NoRawAccess))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: engine/internal/drives/mounts_test.go:TestParseMounts
    #[test]
    fn parse_mounts_finds_optical_drives() {
        let list = parse_mounts(
            "/dev/sda1 / ext4 rw 0 0\n/dev/sr0 /media/me/MY\\040DISC udf ro 0 0\nproc /proc proc rw 0 0\n".as_bytes(),
        );
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].path, "/media/me/MY DISC");
        assert_eq!(list[0].name, "/dev/sr0");
        assert_eq!(list[0].label, "MY DISC");
    }

    #[test]
    fn raw_discs_are_not_built_here() {
        assert!(matches!(open_raw("/dev/sr0"), Err(DriveError::NoRawAccess)));
    }
}
