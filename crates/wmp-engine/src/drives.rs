//! Finds the computer's optical drives and what is in them.
//!
//! The drives themselves are read by the helper program `witty-cd-drive` ([`Helper`]): their list, an audio CD's
//! contents and sectors, a data disc's sectors, what protection a drive reports, and opening the tray. What is left
//! here asks only the system about its file systems: where a disc is mounted, and whether a path is on a disc drive.

use serde::{Deserialize, Serialize};
use wmp_core::words::tr;

use crate::imaging::Source;

pub mod mounts;
mod process;
#[cfg(windows)]
mod windows;

pub use process::{DriveError, Helper, InUse, Limits, PROGRAM, shutdown, system};

/// One optical drive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drive {
    /// What to open: `D:\` on Windows; elsewhere the mount point of a disc with files, or the device (`/dev/sr0`) of
    /// an audio CD and of a drive with nothing mounted.
    pub path: String,
    /// What to call the drive: `D:` or `/dev/sr0`.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// A disc is in the drive and can be opened.
    pub media: bool,
    /// The disc is an audio CD, which has no files to read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audio: bool,
}

/// Copyright types a DVD drive reports for its disc.
pub const PROTECTION_NONE: i32 = witty_disc_drive::PROTECTION_NONE;
pub const PROTECTION_CSS: i32 = witty_disc_drive::PROTECTION_CSS;
pub const PROTECTION_UNKNOWN: i32 = witty_disc_drive::PROTECTION_UNKNOWN;

/// Says a path is the root of a drive letter, like `D:` or `D:\`.
pub fn is_drive_root(p: &str) -> bool {
    let b = p.as_bytes();
    match b.len() {
        2 => b[0].is_ascii_alphabetic() && b[1] == b':',
        3 => b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'),
        _ => false,
    }
}

/// Turns `D:` into `D:\`.
pub fn normalize_root(p: &str) -> String {
    format!("{}:\\", p[..1].to_ascii_uppercase())
}

/// Says a path names a drive itself rather than files: a drive letter on Windows, an optical or disk device
/// elsewhere.
pub fn is_drive_path(p: &str) -> bool {
    if cfg!(windows) {
        return is_drive_root(p);
    }
    p.strip_prefix("/dev/").is_some_and(|d| {
        ["sr", "scd", "cdrom", "dvd", "disk", "rdisk"]
            .iter()
            .any(|k| d.starts_with(k))
    })
}

/// The drives the helper finds, with where each disc's files are.
pub fn list_with(helper: &Helper) -> Result<Vec<Drive>, DriveError> {
    let found = helper.list()?;
    Ok(mounts::place(found, &mounts::current()))
}

/// The computer's optical drives.
pub fn list() -> Result<Vec<Drive>, DriveError> {
    list_with(system())
}

/// Says a path is on an optical drive.
pub fn is_drive(p: &str) -> bool {
    #[cfg(windows)]
    {
        windows::is_drive(p)
    }
    #[cfg(not(windows))]
    {
        mounts::is_drive(p)
    }
}

/// Says the drive holding a path has a readable disc.
pub fn has_media(p: &str) -> bool {
    #[cfg(windows)]
    {
        windows::has_media(p)
    }
    // Only a mounted disc counts as a drive's here, and a mounted disc is there.
    #[cfg(not(windows))]
    {
        is_drive(p)
    }
}

/// Asks the drive whether the DVD in it is marked as protected. This reads the disc's own label and nothing else: it
/// unlocks nothing, it only lets the player say no sooner. Anything other than a clear answer is Unknown, and the
/// sample reads decide instead.
///
/// `path` is the drive, or a folder of the disc in it where the system mounts discs; a path that is in no optical
/// drive is Unknown.
pub fn protection(path: &str) -> i32 {
    #[cfg(windows)]
    let device = (is_drive_root(path) && is_drive(path)).then(|| path.to_string());
    #[cfg(not(windows))]
    let device = mounts::device_at(path, &mounts::current()).filter(|device| {
        // On macOS a hard disk and a disc image are named the same way as a disc.
        !cfg!(target_os = "macos")
            || system().list().is_ok_and(|drives| {
                drives
                    .iter()
                    .any(|d| mounts::device_name(&d.path) == *device)
            })
    });
    device
        .and_then(|d| system().protection(&d).ok())
        .unwrap_or(PROTECTION_UNKNOWN)
}

/// Says the disc at a path is an audio CD in a drive, which has no files to put in an image.
pub fn is_audio_cd(path: &str) -> bool {
    let root = is_drive_root(path).then(|| normalize_root(path));
    if root.is_none() && !is_drive_path(path) {
        return false;
    }
    let path = root.as_deref().unwrap_or(path);
    list()
        .unwrap_or_default()
        .iter()
        .any(|d| d.audio && (d.path.eq_ignore_ascii_case(path) || d.name == path))
}

/// The drive `path` names: by a [`Drive`]'s path or name, or by another name of its device (`/dev/cdrom`).
pub fn find<'a>(drives: &'a [Drive], path: &str) -> Option<&'a Drive> {
    let wanted = if is_drive_root(path) {
        normalize_root(path)
    } else {
        path.to_string()
    };
    drives
        .iter()
        .find(|d| d.path.eq_ignore_ascii_case(&wanted) || d.name == wanted)
        .or_else(|| {
            let device =
                (!cfg!(windows) && is_drive_path(path)).then(|| mounts::device_name(path))?;
            drives
                .iter()
                .find(|d| mounts::device_name(&d.name) == device)
        })
}

/// Opens a drive's tray. `path` is a [`Drive`]'s path or name.
pub fn eject_with(helper: &Helper, path: &str) -> Result<(), DriveError> {
    let drives = list_with(helper)?;
    let drive = find(&drives, path).ok_or_else(|| DriveError::Refused {
        code: witty_disc_drive::codes::NO_DRIVE.into(),
        message: tr("That isn't a disc drive.").into(),
    })?;
    // The helper knows the drive by its letter's root or its device.
    helper.eject(if cfg!(windows) {
        &drive.path
    } else {
        &drive.name
    })
}

/// A whole disc, read sector by sector through the helper.
pub struct RawDisc {
    helper: Helper,
    path: String,
    size: u64,
    id: u64,
    _held: InUse,
}

/// Opens the disc in a drive for reading sectors.
pub fn open_raw_with(helper: &Helper, root: &str) -> Result<RawDisc, DriveError> {
    let (size, id, held) = helper.open_data(root)?;
    Ok(RawDisc {
        helper: helper.clone(),
        path: root.to_string(),
        size,
        id,
        _held: held,
    })
}

impl Source for RawDisc {
    fn size(&self) -> u64 {
        self.size
    }

    /// A helper that stopped, or a disc taken out, is a `BrokenPipe`, which ends a copy rather than counting as a bad
    /// sector.
    fn read_at(&self, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
        let mut done = 0;
        let want = (self.size.saturating_sub(off)).min(buf.len() as u64) as usize;
        while done < want {
            let n = (want - done).min(witty_disc_drive::MAX_DATA as usize);
            let got = self
                .helper
                .read_data(&self.path, self.id, off + done as u64, n as u32)
                .map_err(|e| {
                    let over = e == DriveError::Stopped
                        || e.code() == Some(witty_disc_drive::codes::NO_DISC);
                    if over {
                        std::io::Error::new(std::io::ErrorKind::BrokenPipe, e)
                    } else {
                        std::io::Error::other(e)
                    }
                })?;
            buf[done..done + n].copy_from_slice(&got);
            done += n;
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: engine/internal/drives/drives_test.go:TestDriveRoots
    #[test]
    fn drive_roots() {
        for p in ["D:", r"D:\", "d:/", "z:"] {
            assert!(is_drive_root(p), "{p} should be a drive root");
        }
        for p in [r"D:\VIDEO_TS", "movie.iso", "", "DD:", r"\\.\D:"] {
            assert!(!is_drive_root(p), "{p} isn't a drive root");
        }
        assert_eq!(normalize_root("d:"), r"D:\");
        assert_eq!(normalize_root(r"e:\"), r"E:\");
    }

    #[cfg(not(windows))]
    #[test]
    fn devices_are_drive_paths_and_files_are_not() {
        for p in ["/dev/sr0", "/dev/cdrom", "/dev/disk2", "/dev/rdisk2"] {
            assert!(is_drive_path(p), "{p}");
        }
        for p in ["/dev/sda", "/media/me/DISC", "album.cue", "/dev/"] {
            assert!(!is_drive_path(p), "{p}");
        }
    }

    #[test]
    fn drive_json_leaves_out_what_is_empty() {
        let d = Drive {
            path: "/mnt".into(),
            name: "/dev/sr0".into(),
            media: true,
            ..Drive::default()
        };
        assert_eq!(
            serde_json::to_string(&d).unwrap(),
            r#"{"path":"/mnt","name":"/dev/sr0","media":true}"#
        );
    }
}
