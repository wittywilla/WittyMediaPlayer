//! How much room a folder's drive has.

/// Free bytes on the drive holding `dir`, where the system says so. Elsewhere it isn't checked yet: a full disk
/// still fails the write plainly.
#[cfg(not(windows))]
pub fn free_space(_dir: &std::path::Path) -> Option<u64> {
    None
}

#[cfg(windows)]
pub fn free_space(dir: &std::path::Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w = crate::drives::windows::wide(&dir.to_string_lossy());
    let mut free = 0u64;
    // SAFETY: `w` is NUL-terminated and outlives the call; `free` is writable; the other outputs are optional.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            w.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}
