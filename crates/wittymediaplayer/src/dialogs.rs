//! The system's own file and folder pickers (`rfd`). Each is modal and returns what was chosen, or `None`.
//! Nothing in the tests calls these: they take a path straight into `Player::open_path` and the like.

use std::path::{Path, PathBuf};

use rfd::FileDialog;
use wmp_core::kinds;

/// What the Open dialog lists first; "All files" is always there for anything else.
fn media() -> Vec<&'static str> {
    [kinds::VIDEO, kinds::AUDIO, kinds::DISC_IMAGES].concat()
}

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
            .add_filter("Video, audio and disc images", &media()),
        last_dir,
    )
    .pick_file()
}

/// Files for the queue.
pub fn open_files(last_dir: &str) -> Vec<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Add to the queue")
            .add_filter("Video and audio", &[kinds::VIDEO, kinds::AUDIO].concat()),
        last_dir,
    )
    .pick_files()
    .unwrap_or_default()
}

/// A subtitle file for the video that plays.
pub fn subtitle_file(last_dir: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Add a subtitle file")
            .add_filter("Subtitles", kinds::SUBTITLES),
        last_dir,
    )
    .pick_file()
}

/// Open a folder: a disc (VIDEO_TS, BDMV, or a folder holding one), or one of video and audio.
pub fn open_folder(last_dir: &str) -> Option<PathBuf> {
    start(FileDialog::new().set_title("Open a folder"), last_dir).pick_folder()
}

/// Where pictures of the film are kept.
pub fn pictures_folder(current: &str) -> Option<PathBuf> {
    start(
        FileDialog::new().set_title("Keep pictures in which folder?"),
        current,
    )
    .pick_folder()
}

/// Where the settings are saved as a file.
pub fn save_settings(dir: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Save the settings as")
            .add_filter("Settings", &["json"])
            .set_file_name("WittyMediaPlayer settings.json"),
        dir,
    )
    .save_file()
}

/// A file of settings to use.
pub fn settings_file(dir: &str) -> Option<PathBuf> {
    start(
        FileDialog::new()
            .set_title("Use the settings of a file")
            .add_filter("Settings", &["json"]),
        dir,
    )
    .pick_file()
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
    media().contains(&extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_dialog_lists_video_audio_and_disc_images() {
        for e in [
            "mkv", "mp4", "flac", "cue", "toc", "ccd", "mds", "nrg", "chd", "bin", "iso", "img",
            "udf",
        ] {
            assert!(lists(e), "{e}");
        }
        assert!(!lists("m3u"), "playlists aren't offered");
    }
}
