//! The system's own file and folder pickers (`rfd`). Each is modal and returns what was chosen, or `None`.
//! Nothing in the tests calls these: they take a path straight into `Player::open_path` and the like.

use std::path::{Path, PathBuf};

use rfd::FileDialog;

/// What the Open dialog lists first; "All files" is always there for anything else.
const MEDIA: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "mpg", "mpeg", "vob", "wmv",
    "flv", "ogv", "mp3", "flac", "wav", "m4a", "aac", "ogg", "oga", "opus", "wma", "aiff", "ape",
    "wv", "cue", "toc", "ccd", "nrg", "chd", "bin", "iso", "img",
];

fn start(dialog: FileDialog, dir: &str) -> FileDialog {
    if !dir.is_empty() && Path::new(dir).is_dir() {
        dialog.set_directory(dir)
    } else {
        dialog
    }
}

/// Open a file, or a disc image.
pub fn open_file(last_dir: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Open a file")
            .add_filter("Video, audio and disc images", MEDIA),
        last_dir,
    )
    .pick_file()
}

/// Open a folder that is a disc: VIDEO_TS, BDMV, or a folder holding one.
pub fn open_disc_folder(last_dir: &str) -> Option<PathBuf> {
    start(FileDialog::new().set_title("Open a disc folder"), last_dir).pick_folder()
}

/// Where VLC is installed.
pub fn vlc_folder(current: &str) -> Option<PathBuf> {
    start(FileDialog::new().set_title("Choose VLC's folder"), current).pick_folder()
}

/// Where Java is installed.
pub fn java_folder(current: &str) -> Option<PathBuf> {
    start(FileDialog::new().set_title("Choose Java's folder"), current).pick_folder()
}

/// Where a CD's copies go.
pub fn rip_folder(current: &str) -> Option<PathBuf> {
    start(
        FileDialog::new().set_title("Copy to which folder?"),
        current,
    )
    .pick_folder()
}

/// Where a CD's image is saved.
pub fn save_cue(dir: &str, name: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Save the CD image as")
            .add_filter("CD image", &["cue"])
            .set_file_name(name),
        dir,
    )
    .save_file()
}

/// Where a disc's image is saved.
pub fn save_image(dir: &str, name: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Save the disc image")
            .add_filter("ISO image", &["iso"])
            .add_filter("IMG image", &["img"])
            .set_file_name(name),
        dir,
    )
    .save_file()
}

/// A theme ZIP to import.
pub fn theme_zip(last_dir: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Import a theme")
            .add_filter("Theme ZIP", &["zip"]),
        last_dir,
    )
    .pick_file()
}

/// Whether a media filter lists a kind of file, for the tests.
#[cfg(test)]
pub fn lists(extension: &str) -> bool {
    MEDIA.contains(&extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_dialog_lists_video_audio_and_disc_images() {
        for e in [
            "mkv", "mp4", "flac", "cue", "toc", "ccd", "nrg", "chd", "bin", "iso", "img",
        ] {
            assert!(lists(e), "{e}");
        }
        assert!(!lists("m3u"), "playlists aren't offered");
    }
}
