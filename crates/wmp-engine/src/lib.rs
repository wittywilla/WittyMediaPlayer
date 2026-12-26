//! WittyMediaPlayer's engine: discs, drives, copying and the pages about them.
//!
//! Disc engines run in a program of their own ([`remote`]), held down by the system and with a time limit on every
//! call ([`guard`]), so a hostile disc can't take the window down. Nothing here has network code: `wmp-updater` is the only crate that does.

pub mod cd;
pub mod disc;
pub mod drives;
pub mod guard;
pub mod helper;
pub mod imaging;
#[cfg(target_os = "macos")]
mod javastarter;
pub mod modupdate;
pub mod pages;
pub mod remote;

use std::path::{Path, PathBuf};

/// Where one of the player's other programs is: in a `bin` folder beside this one (Windows, and Linux's
/// `usr/bin/bin`), in the app's `Helpers` folder (macOS), or beside this one (a build). Nowhere else is looked. When
/// it is in none of them, where it should have been.
pub fn program(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().unwrap_or(Path::new("."));
    [
        dir.join("bin").join(name),
        dir.join("../Helpers").join(name),
        dir.join(name),
    ]
    .into_iter()
    // Never this program itself, whatever it is called: a system that ignores capitals finds it by another name, and
    // it would start itself over and over.
    .find(|p| p.is_file() && !same_file(p, &exe))
    .unwrap_or_else(|| {
        let p = dir.join(name);
        if same_file(&p, &exe) {
            dir.join("missing").join(name)
        } else {
            p
        }
    })
}

/// Whether two paths are one file: the same device and inode (on Windows, the same full path).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
    }
}

/// Programs started too often are started no more: three in a minute.
pub(crate) fn too_often(starts: &mut Vec<std::time::Instant>) -> bool {
    starts.retain(|t| t.elapsed() < std::time::Duration::from_secs(60));
    starts.len() >= 3
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn this_program_is_never_one_of_its_own_helpers() {
        let exe = std::env::current_exe().unwrap();
        assert!(same_file(&exe, &exe));
        let name = exe.file_name().unwrap().to_str().unwrap();
        assert_ne!(program(name), exe);
    }
}
