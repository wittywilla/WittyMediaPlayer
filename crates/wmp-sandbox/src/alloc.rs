//! The child's own memory cap, for macOS: its kernel caps no process's memory, and the parent only looks every so often,
//! so a child that allocates fast would pass the cap and be done before anyone saw. With [`CappedAlloc`] as the child's
//! global allocator the allocation that would pass it fails there and then, as it does on Windows and Linux.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

static CAP: AtomicU64 = AtomicU64::new(u64::MAX);
static USED: AtomicU64 = AtomicU64::new(0);

/// From now on no more than `bytes` are given out.
#[cfg(target_os = "macos")]
pub(crate) fn cap(bytes: u64) {
    CAP.store(bytes, Ordering::Relaxed);
}

/// The system's allocator, up to the cap the parent set. For a child's `#[global_allocator]`.
pub struct CappedAlloc;

fn take(n: usize) -> bool {
    let n = n as u64;
    let before = USED.fetch_add(n, Ordering::Relaxed);
    if before.saturating_add(n) > CAP.load(Ordering::Relaxed) {
        USED.fetch_sub(n, Ordering::Relaxed);
        return false;
    }
    true
}

fn give(n: usize) {
    USED.fetch_sub(n as u64, Ordering::Relaxed);
}

// SAFETY: every call goes to `System` with the caller's own arguments, or returns null, which says there is no memory.
unsafe impl GlobalAlloc for CappedAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !take(l.size()) {
            return std::ptr::null_mut();
        }
        let p = unsafe { System.alloc(l) };
        if p.is_null() {
            give(l.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if !take(l.size()) {
            return std::ptr::null_mut();
        }
        let p = unsafe { System.alloc_zeroed(l) };
        if p.is_null() {
            give(l.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        give(l.size());
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let more = new.saturating_sub(l.size());
        if !take(more) {
            return std::ptr::null_mut();
        }
        let q = unsafe { System.realloc(p, l, new) };
        if q.is_null() {
            give(more);
        } else {
            give(l.size().saturating_sub(new));
        }
        q
    }
}
