//! Refuses to build against an FFmpeg older than 9.1, the one the player ships with.
//!
//! The player targets one FFmpeg line (the release scripts build 9.1), so there are no
//! version checks in the code. This says so plainly at build time instead of leaving an
//! older FFmpeg to fail later with a missing symbol.

use std::path::{Path, PathBuf};
use std::process::Command;

const NEED: (u32, u32) = (9, 1);

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let Some(include) = include_dir() else {
        println!(
            "cargo:warning=FFmpeg's headers were not found, so its version was not checked (FFmpeg {}.{} or newer is needed)",
            NEED.0, NEED.1
        );
        return;
    };
    match version(&include) {
        Some(found) if found < NEED => panic!(
            "\n\nWittyMediaPlayer needs FFmpeg {}.{} or newer, but the FFmpeg in {} is {}.{}.\n\
             Set FFMPEG_DIR (or PKG_CONFIG_PATH) to an FFmpeg {}.{} build; scripts/setup-toolchain*.sh builds one.\n\n",
            NEED.0,
            NEED.1,
            include.display(),
            found.0,
            found.1,
            NEED.0,
            NEED.1
        ),
        Some(_) => {}
        None => println!(
            "cargo:warning=FFmpeg's version could not be read from {}; FFmpeg {}.{} or newer is needed",
            include.display(),
            NEED.0,
            NEED.1
        ),
    }
}

/// Where FFmpeg's headers are: FFMPEG_DIR first, as ffmpeg-sys-next does, then pkg-config.
fn include_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("FFMPEG_DIR") {
        let p = Path::new(&dir).join("include");
        return p.join("libavutil").is_dir().then_some(p);
    }
    let out = Command::new("pkg-config")
        .args(["--variable=includedir", "libavutil"])
        .output()
        .ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    let p = PathBuf::from(dir.trim());
    (out.status.success() && p.join("libavutil").is_dir()).then_some(p)
}

/// The release from libavutil/ffversion.h ("9.1.1" or "n9.1.1"). A build from FFmpeg's
/// development branch has no release number there; its libavutil major version decides.
fn version(include: &Path) -> Option<(u32, u32)> {
    if let Ok(text) = std::fs::read_to_string(include.join("libavutil/ffversion.h"))
        && let Some(v) = text
            .lines()
            .find_map(|l| l.strip_prefix("#define FFMPEG_VERSION "))
    {
        let v = v.trim().trim_matches('"').trim_start_matches('n');
        let mut parts = v.split(['.', '-']).map(|p| p.parse::<u32>());
        if let (Some(Ok(major)), Some(Ok(minor))) = (parts.next(), parts.next()) {
            return Some((major, minor));
        }
    }
    // libavutil 61 is FFmpeg 9; with no release number, anything at 61 or above passes.
    let text = std::fs::read_to_string(include.join("libavutil/version.h")).ok()?;
    let major = text
        .lines()
        .find_map(|l| l.strip_prefix("#define LIBAVUTIL_VERSION_MAJOR"))?
        .trim()
        .parse::<u32>()
        .ok()?;
    Some(if major >= 61 {
        NEED
    } else {
        (major.saturating_sub(52), 0)
    })
}
