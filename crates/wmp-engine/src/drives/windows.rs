//! Drives on Windows: the system's drive letters. All the FFI of this module is here, each call with its reason.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;
use windows_sys::Win32::System::IO::DeviceIoControl;

use super::{Drive, DriveError, PROTECTION_UNKNOWN, is_drive_root};
use crate::imaging::Source;

const DRIVE_CDROM: u32 = 5;
const SEM_FAIL_CRITICAL_ERRORS: u32 = 0x0001;
const IOCTL_DISK_GET_LENGTH_INFO: u32 = 0x0007_405c;
const IOCTL_DVD_READ_STRUCTURE: u32 = 0x0033_5140;
const FSCTL_ALLOW_EXTENDED_DASD_IO: u32 = 0x0009_0083;
const ERROR_ACCESS_DENIED: i32 = 5;
const FILE_SHARE_READ_WRITE: u32 = 3;

/// Stops Windows asking "there is no disk in the drive" in a dialog.
pub(crate) fn quietly() {
    // SAFETY: SetErrorMode takes a plain flag and has no pointers.
    unsafe {
        SetErrorMode(SEM_FAIL_CRITICAL_ERRORS);
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn is_optical(root: &str) -> bool {
    let w = wide(root);
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { GetDriveTypeW(w.as_ptr()) == DRIVE_CDROM }
}

/// Reads a volume's label and says whether it has readable media.
fn volume_info(root: &str) -> Option<String> {
    let w = wide(root);
    let mut buf = [0u16; 261];
    // SAFETY: `w` is NUL-terminated; `buf` is writable for the 261 units given; the other outputs are optional and null.
    let ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// Finds the optical drives, with what is in each. Nothing here spins up a disc beyond what Windows already read
/// when it was inserted.
pub fn list() -> Result<Vec<Drive>, DriveError> {
    quietly();
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i) as char);
        if !is_optical(&root) {
            continue;
        }
        let mut d = Drive {
            path: root.clone(),
            name: root[..2].to_string(),
            ..Drive::default()
        };
        if let Some(label) = volume_info(&root) {
            d.label = label;
            d.media = true;
            d.audio = is_audio_cd(&root);
        }
        out.push(d);
    }
    Ok(out)
}

fn drive_letter_root(p: &str) -> Option<String> {
    let abs = std::path::absolute(p).ok()?.to_string_lossy().into_owned();
    let b = abs.as_bytes();
    (b.len() >= 3 && b[1] == b':' && b[0].is_ascii_alphabetic())
        .then(|| format!("{}:\\", abs[..1].to_ascii_uppercase()))
}

/// Says a path is on an optical drive.
pub fn is_drive(p: &str) -> bool {
    quietly();
    drive_letter_root(p).is_some_and(|r| is_optical(&r))
}

/// Says the drive holding a path has a readable disc.
pub fn has_media(p: &str) -> bool {
    quietly();
    drive_letter_root(p).is_some_and(|r| volume_info(&r).is_some())
}

/// Windows shows an audio CD as a folder of `.cda` tracks.
fn is_audio_cd(root: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    let mut any = false;
    for e in entries.flatten() {
        any = true;
        let is_cda = e
            .path()
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("cda"));
        if !is_cda {
            return false;
        }
    }
    any
}

pub(crate) fn device_path(root: &str) -> String {
    format!(r"\\.\{}:", root[..1].to_ascii_uppercase())
}

/// Opens a drive's device for reading, shared with everyone else.
pub(crate) fn open_device(root: &str) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(device_path(root))
}

/// Asks the drive whether the DVD in it is marked as protected. This reads the disc's own label and nothing else: it
/// unlocks nothing, it only lets the player say no sooner. Anything other than a clear answer is Unknown, and the
/// sample reads decide instead. (Other discs, such as Blu-rays, don't answer.)
pub fn protection(root: &str) -> i32 {
    quietly();
    let trimmed = format!("{}\\", root.trim_end_matches('\\'));
    if !is_drive_root(&trimmed) {
        return PROTECTION_UNKNOWN;
    }
    let Ok(f) = open_device(root) else {
        return PROTECTION_UNKNOWN;
    };
    // DVD_READ_STRUCTURE: BlockByteOffset (8), SessionId (4), Format (4), LayerNumber (4).
    let mut input = [0u8; 24];
    input[12..16].copy_from_slice(&1u32.to_le_bytes()); // DvdCopyrightDescriptor
    // DVD_DESCRIPTOR_HEADER (4) + DVD_COPYRIGHT_DESCRIPTOR (4).
    let mut out = [0u8; 8];
    let mut got = 0u32;
    // SAFETY: the handle is open for the call; both buffers are valid for the lengths given; `got` is writable.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            IOCTL_DVD_READ_STRUCTURE,
            input.as_ptr().cast(),
            input.len() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || got < 5 {
        PROTECTION_UNKNOWN
    } else {
        i32::from(out[4])
    }
}

/// A whole disc, read sector by sector.
#[derive(Debug)]
pub struct RawDisc {
    f: File,
    size: u64,
}

/// Opens the disc in a drive for reading sectors.
pub fn open_raw(root: &str) -> Result<RawDisc, DriveError> {
    quietly();
    let f = open_device(root).map_err(|e| {
        if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
            DriveError::Other(format!(
                "Windows didn't allow reading this drive directly: {e}"
            ))
        } else {
            DriveError::Other(e.to_string())
        }
    })?;
    let mut got = 0u32;
    // Without this, Windows stops reads at the end of the file system, and a disc's last sectors, which hold a copy
    // of its file system's anchor, go missing.
    // SAFETY: the handle is open; no buffers are given; `got` is writable.
    unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            FSCTL_ALLOW_EXTENDED_DASD_IO,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut got,
            std::ptr::null_mut(),
        );
    }
    let mut size = 0i64;
    // SAFETY: the output buffer is the 8 bytes of a LARGE_INTEGER; `got` is writable.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            IOCTL_DISK_GET_LENGTH_INFO,
            std::ptr::null(),
            0,
            (&mut size as *mut i64).cast(),
            8,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || size <= 0 {
        return Err(DriveError::Other(format!(
            "the size of the disc couldn't be read: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(RawDisc {
        f,
        size: size as u64,
    })
}

impl Source for RawDisc {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
        self.f.seek_read(buf, off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temp_folder_is_not_an_optical_drive_and_has_no_protection_answer() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            !is_drive(&dir.path().to_string_lossy())
                || list()
                    .unwrap()
                    .iter()
                    .any(|d| dir.path().starts_with(&d.path))
        );
        assert_eq!(protection(r"C:\Windows"), PROTECTION_UNKNOWN);
    }

    #[test]
    fn device_paths_are_upper_case_letters() {
        assert_eq!(device_path(r"d:\"), r"\\.\D:");
        assert_eq!(wide("A").last(), Some(&0));
    }
}
