//! What the player asks Windows about drive letters. Reading the drives is the helper's.

use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;

const DRIVE_CDROM: u32 = 5;
const SEM_FAIL_CRITICAL_ERRORS: u32 = 0x0001;

/// The root of the optical drive a path is on.
fn optical_root(p: &str) -> Option<String> {
    // Stops Windows asking "there is no disk in the drive" in a dialog.
    // SAFETY: SetErrorMode takes a plain flag and has no pointers.
    unsafe {
        SetErrorMode(SEM_FAIL_CRITICAL_ERRORS);
    }
    let abs = std::path::absolute(p).ok()?.to_string_lossy().into_owned();
    let b = abs.as_bytes();
    if b.len() < 3 || b[1] != b':' || !b[0].is_ascii_alphabetic() {
        return None;
    }
    let root = format!("{}:\\", abs[..1].to_ascii_uppercase());
    let w: Vec<u16> = std::ffi::OsStr::new(&root)
        .encode_wide()
        .chain([0])
        .collect();
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
    (unsafe { GetDriveTypeW(w.as_ptr()) } == DRIVE_CDROM).then_some(root)
}

/// Says a path is on an optical drive.
pub fn is_drive(p: &str) -> bool {
    optical_root(p).is_some()
}

/// Says the drive holding a path has a readable disc.
pub fn has_media(p: &str) -> bool {
    optical_root(p).is_some_and(|r| std::fs::read_dir(r).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_folder_is_not_on_an_optical_drive() {
        assert!(!is_drive(r"C:\Windows"));
        assert!(!has_media(r"C:\Windows"));
    }
}
