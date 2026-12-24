//! Files and folders dropped on the window, or opened with the player from the system: one opens as **File, Open file**
//! opens it, and a subtitle file goes with the video that plays.

use std::path::{Path, PathBuf};
use wmp_core::say;
use wmp_core::words::tr;

use wmp_core::trouble::Trouble;
use wmp_core::{kinds, subtitles};

use crate::app::Player;
use crate::sheets::Dialog;
use crate::work::Done;

impl Player {
    /// They are over the window. `false` refuses them, while a question waits for its answer.
    pub(crate) fn files_over(&mut self, count: usize) -> bool {
        let takes = self.dialog.is_none() && self.letters.is_none();
        self.dragged = takes.then_some(count);
        takes
    }

    /// The words over the window while they are.
    pub(crate) fn drop_words(&self) -> Option<&'static str> {
        Some(match self.dragged? {
            0 | 1 => tr("Drop it here to play it"),
            _ => tr("Drop them here to play them one after another"),
        })
    }

    pub(crate) fn files_dropped(&mut self, paths: &[PathBuf]) {
        self.dragged = None;
        let subtitle = |p: &&PathBuf| subtitles::is_subtitle_file(p);
        let Some(path) = paths.iter().find(|p| !subtitle(p)) else {
            if let Some(path) = paths.first() {
                self.drop_subtitles(path);
            }
            return;
        };
        let media: Vec<PathBuf> = paths
            .iter()
            .filter(|p| kinds::is_media_or(p, &wmp_media::plays))
            .cloned()
            .collect();
        if media.len() > 1 {
            return self.play_these(&media);
        }
        self.open_path(&path.to_string_lossy());
        // Subtitles beside the video are found by their names.
        if paths.iter().filter(|p| !subtitle(p)).count() > 1 && self.is_opening() {
            self.show_notice(tr(
                "One thing plays at a time, so only the first was opened.",
            ));
        }
    }

    /// The system opened them with the player, as it started or since.
    pub(crate) fn files_opened(&mut self, paths: &[PathBuf]) {
        if matches!(&self.dialog, Some(Dialog::Image(image)) if image.running.is_some()) {
            return self.show_message(
                "",
                tr("A disc is being copied to an image. Open this again when the copy has finished."),
            );
        }
        // A question about what was open before goes with it.
        if !self.cd_busy() {
            self.dialog = None;
            self.letters = None;
        }
        self.files_dropped(paths);
    }

    /// The command line named something that isn't there.
    pub fn not_there(&mut self, name: &str) {
        if self.refuse_address(name) {
            return;
        }
        self.show_trouble(Trouble::Gone, name, "");
    }

    pub(crate) fn drop_subtitles(&mut self, path: &Path) {
        let film = self.pb.has_media && self.disc.is_none() && self.cd.is_none();
        if !film || self.pb.is_audio_only() {
            let why = if self.disc.is_some() {
                tr("A disc has its own subtitles. Subtitle files go with a video file.")
            } else {
                tr("Open the video first, then add its subtitles or drop them on it.")
            };
            return self.show_message("", why);
        }
        let (path, plays) = (path.to_path_buf(), self.pb.path.clone());
        self.work.spawn("subtitles", move || {
            let name = crate::disc::file_name(&path.to_string_lossy()).to_string();
            Done::Subtitles {
                plays,
                name,
                file: subtitles::read_file(&path).map(Box::new),
            }
        });
    }

    /// A subtitle file was read, for the video that played then.
    pub(crate) fn subtitles_read(
        &mut self,
        plays: Option<String>,
        name: &str,
        file: Option<subtitles::SidecarTrack>,
    ) {
        if self.pb.path != plays || !self.pb.has_media {
            return;
        }
        match file {
            Some(file) => {
                self.pb.add_subtitles(file);
                self.show_notice(&say!("Subtitles: {name}", name));
            }
            None => self.show_message("", &say!("There are no subtitles to read in {name}.", name)),
        }
    }
}
