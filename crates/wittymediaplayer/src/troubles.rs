//! What a person meets first, and when something won't play: the two steps of the first run, the page of what went
//! wrong with its next step, and a sound device that came later.

use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use wmp_core::queue::Repeat;
use wmp_core::say;
use wmp_core::trouble::Trouble;
use wmp_core::words::{tr, tr_any};
use wmp_engine::pages::{self, PAGE_TROUBLE, PAGE_WELCOME};
use wmp_media::AudioOutput;

use crate::app::{Player, Screen};
use crate::disc::file_name;
use crate::playback::Playback;

/// Opens the system's sound device. A test has none.
pub type Sound = fn() -> Result<Arc<AudioOutput>, String>;

/// This many files of the queue in a row are passed over before the player stops and says so.
const PASSED_OVER: usize = 20;

/// What a file that wouldn't play is, as far as a look at it tells.
fn trouble_of_file(path: &Path) -> Trouble {
    let looked = if path.is_dir() {
        std::fs::read_dir(path).map(drop)
    } else {
        File::open(path).map(drop)
    };
    match looked.map_err(|why| why.kind()) {
        Err(ErrorKind::PermissionDenied) => Trouble::NotAllowed,
        Err(ErrorKind::NotFound) => Trouble::Gone,
        Err(_) => Trouble::Unreadable,
        Ok(()) => Trouble::Unsupported,
    }
}

impl Player {
    /// What kept something from playing is on the screen: what it is.
    #[allow(dead_code)]
    pub fn shown_trouble(&self) -> Option<Trouble> {
        (self.screen == Screen::Pages && self.pages.current == PAGE_TROUBLE)
            .then(|| Trouble::of(&self.pages.trouble.kind))
    }

    /// Nothing plays any more, and the page of what went wrong is open.
    pub(crate) fn show_trouble(&mut self, kind: Trouble, path: &str, detail: &str) {
        self.status("");
        self.go_home();
        let detail = tr_any(detail);
        self.pages.trouble = pages::Trouble {
            kind: kind.id().into(),
            path: path.into(),
            // What only says the same again is left out.
            detail: if matches!(
                kind,
                Trouble::Unsupported | Trouble::Unreadable | Trouble::Other
            ) {
                detail
            } else {
                String::new()
            },
            listed: self.settings.recent.iter().any(|r| r == path),
        };
        self.say_aloud(&format!("{}. {}", kind.title(), kind.what()));
        self.show_page(PAGE_TROUBLE);
    }

    /// The engine wouldn't open what the viewer chose.
    pub(crate) fn wont_open(&mut self, path: &str, code: &str, why: &str) {
        if !self.pass_over(path) {
            self.show_trouble(trouble_of_opening(path, code), path, why);
        }
    }

    /// A file that was opened wouldn't play.
    pub(crate) fn wont_play(&mut self, why: &str) {
        let path = self.pb.path.clone().unwrap_or_default();
        if self.pass_over(&path) {
            return;
        }
        let kind = if let Some(kind) = Trouble::of_playing(why) {
            kind
        } else if path.is_empty() {
            Trouble::Unreadable
        } else {
            trouble_of_file(Path::new(&path))
        };
        self.show_trouble(kind, &path, why);
    }

    /// While the queue goes on by itself, one of it that won't play doesn't end it: the next one does. Whether it went on.
    fn pass_over(&mut self, path: &str) -> bool {
        let Some(passed) = self.going_on.filter(|n| *n < PASSED_OVER) else {
            return false;
        };
        let Some(next) = self.settings.queue.after(Repeat::Off) else {
            return false;
        };
        self.queue_play(next);
        self.going_on = Some(passed + 1);
        let name = file_name(path);
        self.show_notice(&say!("{name} can't be played, so the next one is", name));
        true
    }

    // ---------------------------------------------------------------- the first run

    /// The look is chosen: on to the second step.
    pub(crate) fn first_run_next(&mut self) {
        self.settings.look_chosen = true;
        self.save();
        self.pages.show(PAGE_WELCOME);
    }

    /// The first run is over, by its last button or because something was opened.
    pub(crate) fn first_run_done(&mut self) {
        if std::mem::take(&mut self.pages.first_run) || !self.settings.look_chosen {
            self.settings.look_chosen = true;
            self.save();
        }
    }

    // ---------------------------------------------------------------- sound

    /// There is no sound device: what to do about it.
    pub(crate) fn sound_help(&mut self) {
        self.pages.trouble = pages::Trouble {
            kind: Trouble::NoSound.id().into(),
            ..pages::Trouble::default()
        };
        self.show_page(PAGE_TROUBLE);
    }

    /// Looks for a sound device again. What played goes on from where it was.
    pub(crate) fn sound_again(&mut self) {
        let Some(open) = self.sound else { return };
        let audio = match open() {
            Ok(audio) => audio,
            Err(why) => {
                log::warn!("still no sound device: {why}");
                return self.page_note(tr("There is still no sound device."));
            }
        };
        let was = self.pb.path.clone().map(|path| (path, self.pb.position()));
        self.go_home();
        self.pb = Playback::new(
            audio,
            self.waker.clone(),
            self.settings.volume,
            self.settings.muted,
        );
        // The visualizer listened to the output there was.
        self.viz = None;
        self.pages.no_sound = false;
        self.apply_choices();
        match was {
            Some((path, at)) => {
                self.open_path(&path);
                self.go_to = Some(at);
            }
            None => self.page_note(tr("Sound is on.")),
        }
    }
}

/// The engine's refusal, which says less of a file than a look at it does.
fn trouble_of_opening(path: &str, code: &str) -> Trouble {
    let said = Trouble::of_refusal(code);
    if !matches!(said, Trouble::Unreadable | Trouble::Other) || path.is_empty() {
        return said;
    }
    // Looking at a drive waits for it.
    if wmp_engine::drives::is_drive_path(path) {
        return Trouble::Unreadable;
    }
    match trouble_of_file(Path::new(path)) {
        Trouble::Unsupported => said,
        looked => looked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_at_the_file_says_what_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("notes.mkv");
        std::fs::write(&there, "words").unwrap();
        assert_eq!(trouble_of_file(&there), Trouble::Unsupported);
        let gone = dir.path().join("gone.mkv");
        assert_eq!(trouble_of_file(&gone), Trouble::Gone);
        let gone = gone.display().to_string();
        assert_eq!(trouble_of_opening(&gone, "unreadable"), Trouble::Gone);
        assert_eq!(trouble_of_opening(&gone, "protected"), Trouble::Protected);
        #[cfg(unix)]
        if std::process::Command::new("chmod")
            .arg("000")
            .arg(&there)
            .status()
            .is_ok_and(|s| s.success())
            && File::open(&there).is_err()
        {
            assert_eq!(trouble_of_file(&there), Trouble::NotAllowed);
        }
    }
}
