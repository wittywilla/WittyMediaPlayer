//! Finds the computer's optical drives and what is in them.
//!
//! Windows asks the system for drive letters (`drives/windows.rs`); elsewhere the list of mounts is read
//! (`drives/other.rs`). Reading a whole disc sector by sector ([`RawDisc`]) is built on Windows only for now.

use serde::{Deserialize, Serialize};

#[cfg(not(windows))]
mod other;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(not(windows))]
pub use other::*;
#[cfg(windows)]
pub use windows::*;

/// One optical drive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drive {
    /// Where the disc's files are: `D:\` on Windows, a mount point elsewhere.
    pub path: String,
    /// What to call the drive: `D:` or `/dev/sr0`.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// A disc is in the drive and readable as files.
    pub media: bool,
    /// The disc is an audio CD, which has no files to read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audio: bool,
}

/// Copyright types a DVD drive reports for its disc.
pub const PROTECTION_NONE: i32 = 0;
pub const PROTECTION_CSS: i32 = 1;
pub const PROTECTION_UNKNOWN: i32 = -1;

#[derive(Debug, thiserror::Error)]
pub enum DriveError {
    #[error("reading a whole disc isn't supported on this system yet")]
    NoRawAccess,
    #[error("{0}")]
    Other(String),
}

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

/// Says the disc at a path is an audio CD in a drive, which has no files to put in an image.
pub fn is_audio_cd(path: &str) -> bool {
    let volume = if path.len() >= 2 && path.as_bytes()[1] == b':' {
        format!("{}\\", &path[..2])
    } else {
        "\\".to_string()
    };
    list()
        .unwrap_or_default()
        .iter()
        .find(|d| d.path.eq_ignore_ascii_case(&volume) || d.path == path)
        .is_some_and(|d| d.audio)
}

/// The `--drives` output: the list of drives as one line of JSON.
pub fn drives_json() -> Result<String, DriveError> {
    let list = list()?;
    serde_json::to_string(&list).map_err(|e| DriveError::Other(e.to_string()))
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

    // Listing never fails or hangs, with or without a drive on the machine.
    // Was: engine/internal/drives/drives_test.go:TestListWorks
    #[test]
    fn list_works() {
        for d in list().unwrap() {
            assert!(
                !d.path.is_empty() && !d.name.is_empty(),
                "incomplete drive: {d:?}"
            );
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
        assert!(drives_json().unwrap().starts_with('['));
    }
}
