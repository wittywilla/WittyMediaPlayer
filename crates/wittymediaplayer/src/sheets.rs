//! The dialogs the window draws itself, over everything: a line of text to change (an album's name, a track's, how
//! files are named, the drive's offset), the choice of which release a disc is, and the Make disc image dialog.
//!
//! One dialog is open at a time. Each is made of [`crate::chrome::Sheet`], so it looks the same on every platform
//! and has a name for every control. Text typed by the shell arrives as `Event::Type` for the field, and Enter and
//! Escape as keys.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wmp_core::later;
use wmp_core::say;

use serde_json::{Value, json};
use witty_scene::Scene;
use witty_shell::{Event, Key as Pressed, NamedKey};
use wmp_core::keys::Key;
use wmp_core::words::{tr, tr_any};
use wmp_engine::drives;
use wmp_engine::imaging;

use crate::app::Player;
use crate::chrome::{
    self, SHEET_CALM, SHEET_CANCEL, SHEET_CHOOSE, SHEET_OK, Sheet, SheetButton, Ui,
};
use crate::work::{Done, Lines};

/// What a line of text is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFor {
    /// A track's name, by its number.
    Track(i32),
    /// `album`, `artist` or `year`.
    Field(&'static str),
    Template,
    Offset,
}

/// A disc the image dialog can copy.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSource {
    pub path: String,
    /// What it's called in the list.
    pub name: String,
    /// What an image of it is called.
    pub label: String,
}

const LOOKING: &str = later!("Looking for discs…");
const NO_DISC: &str = later!("There's no disc to copy. Put one in a drive and open this again.");

/// The Make disc image dialog.
pub struct ImageDialog {
    /// What was open when it was asked for.
    open: Option<String>,
    pub sources: Vec<ImageSource>,
    pub picked: usize,
    pub status: String,
    /// 0 to 1 while a copy runs or has run.
    pub progress: Option<f32>,
    /// Setting this stops the copy; present while it runs.
    pub running: Option<Arc<AtomicBool>>,
    pub out: String,
}

pub enum Dialog {
    Text {
        title: String,
        label: String,
        value: String,
        note: String,
        then: TextFor,
    },
    /// Which release a disc is, when a lookup found several.
    Release {
        options: Vec<String>,
        matches: Vec<Value>,
    },
    Image(ImageDialog),
    /// The notice about flashing light, before any visuals first start; then where they show.
    Flashing(Visuals),
    /// Something that can't be taken back, asked first.
    Sure(Sure),
    /// The next key pressed is the one something is on.
    Key {
        id: &'static str,
        name: &'static str,
        note: String,
    },
}

/// What is asked before it is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sure {
    /// What was opened is forgotten.
    History,
    /// A section of the settings is set back, or `all` of them.
    Reset(String),
    /// The queue is emptied.
    Queue,
}

impl Sure {
    /// The question, what it means, and the button that does it.
    fn words(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Sure::History => (
                tr("Clear what was opened?"),
                tr(
                    "The list of what was opened and where each one was left are forgotten. The files stay where they are.",
                ),
                tr("Clear"),
            ),
            Sure::Reset(page) if page == "all" => (
                tr("Set everything back?"),
                tr(
                    "Every setting becomes as in a new player: the look, the keys and the folders you chose too. \
                 What was opened and the queue stay.",
                ),
                tr("Set back"),
            ),
            Sure::Reset(_) => (
                tr("Set this section back?"),
                tr("Everything in this section becomes as in a new player."),
                tr("Set back"),
            ),
            Sure::Queue => (
                tr("Empty the queue?"),
                tr("The files stay where they are, and what plays goes on."),
                tr("Empty"),
            ),
        }
    }
}

/// Where visuals show: over the whole window, or on the CD screen under its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visuals {
    Window,
    CdScreen,
}

/// The notice about flashing light.
pub const FLASHING_TITLE: &str = later!("Before the visuals start");
pub const FLASHING_BODY: &str = later!(
    "The visuals are moving light that follows the music, and they can flash. Flashing light can harm \
     people with photosensitive epilepsy. A flash limiter keeps every picture under the limits of WCAG 2.3.1, and calm mode makes them \
     slower and softer; it is in Settings too. This is asked once."
);

pub(crate) fn size_text(bytes: f64) -> String {
    if bytes >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", bytes / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.0} MB", bytes / (1024.0 * 1024.0))
    }
}

/// Says that the thread of a disc copy is over when it goes, also when it broke off.
struct Ending(crate::work::Work);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.post(Done::Image(json!({ "event": "end" })));
    }
}

impl Player {
    /// A line of text to change.
    pub(crate) fn ask_text(&mut self, title: String, label: String, value: String, then: TextFor) {
        self.menu_close();
        self.say_aloud(&format!("{title}. {label}"));
        self.dialog = Some(Dialog::Text {
            title,
            label,
            value,
            note: String::new(),
            then,
        });
    }

    /// Asks before something that can't be taken back.
    pub(crate) fn ask_first(&mut self, what: Sure) {
        self.menu_close();
        let (title, body, _) = what.words();
        self.say_aloud(&format!("{title} {body}"));
        self.dialog = Some(Dialog::Sure(what));
    }

    fn sure(&mut self, what: Sure) {
        match what {
            Sure::History => {
                self.settings.clear_history();
                self.disc_left = None;
                self.save();
                self.status(tr("What was opened is forgotten."));
            }
            Sure::Reset(page) => self.reset(&page),
            Sure::Queue => {
                self.settings.queue.clear();
                self.save();
                self.status(tr("The queue is empty."));
            }
        }
        self.pages.changed();
    }

    #[allow(dead_code)]
    pub fn dialog_is_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// What the open text dialog holds (a test's way to read it).
    #[allow(dead_code)]
    pub fn dialog_text(&self) -> Option<&str> {
        match &self.dialog {
            Some(Dialog::Text { value, .. }) => Some(value),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn image_dialog(&self) -> Option<&ImageDialog> {
        match &self.dialog {
            Some(Dialog::Image(d)) => Some(d),
            _ => None,
        }
    }

    /// The dialog, over the scene.
    pub(crate) fn dialog_scene(&self, ui: &mut Ui<'_>, scene: &mut Scene) {
        let Some(dialog) = &self.dialog else { return };
        chrome::inert(scene);
        match dialog {
            Dialog::Text {
                title,
                label,
                value,
                note,
                ..
            } => {
                let buttons = [
                    SheetButton {
                        label: tr("Cancel"),
                        name: SHEET_CANCEL,
                        primary: false,
                        enabled: true,
                    },
                    SheetButton {
                        label: "OK",
                        name: SHEET_OK,
                        primary: true,
                        enabled: true,
                    },
                ];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title,
                        field: Some((label, value)),
                        status: note,
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
            Dialog::Release { options, .. } => {
                let choices: Vec<(String, bool)> =
                    options.iter().map(|o| (o.clone(), false)).collect();
                let buttons = [SheetButton {
                    label: tr("Cancel"),
                    name: SHEET_CANCEL,
                    primary: false,
                    enabled: true,
                }];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title: tr("Which release is this?"),
                        body: tr("MusicBrainz knows this disc by several releases:"),
                        choices: &choices,
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
            Dialog::Flashing(_) => {
                let buttons = [
                    SheetButton {
                        label: tr("Not now"),
                        name: SHEET_CANCEL,
                        primary: false,
                        enabled: true,
                    },
                    SheetButton {
                        label: tr("Turn on, calm"),
                        name: SHEET_CALM,
                        primary: false,
                        enabled: true,
                    },
                    SheetButton {
                        label: tr("Turn on"),
                        name: SHEET_OK,
                        primary: true,
                        enabled: true,
                    },
                ];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title: tr(FLASHING_TITLE),
                        body: tr(FLASHING_BODY),
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
            Dialog::Sure(what) => {
                let (title, body, yes) = what.words();
                let buttons = [
                    SheetButton {
                        label: tr("Cancel"),
                        name: SHEET_CANCEL,
                        primary: false,
                        enabled: true,
                    },
                    SheetButton {
                        label: yes,
                        name: SHEET_OK,
                        primary: true,
                        enabled: true,
                    },
                ];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title,
                        body,
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
            Dialog::Key { name, note, .. } => {
                let buttons = [SheetButton {
                    label: tr("Cancel"),
                    name: SHEET_CANCEL,
                    primary: false,
                    enabled: true,
                }];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title: name,
                        body: tr("Press the key it should be on. Escape leaves it as it is."),
                        status: note,
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
            Dialog::Image(d) => {
                let choices: Vec<(String, bool)> = d
                    .sources
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.name.clone(), i == d.picked))
                    .collect();
                let running = d.running.is_some();
                let buttons = [
                    SheetButton {
                        label: if running { tr("Stop") } else { tr("Close") },
                        name: SHEET_CANCEL,
                        primary: false,
                        enabled: true,
                    },
                    SheetButton {
                        label: tr("Choose where to save…"),
                        name: SHEET_CHOOSE,
                        primary: true,
                        enabled: !d.sources.is_empty() && !running,
                    },
                ];
                chrome::sheet(
                    ui,
                    scene,
                    &Sheet {
                        title: tr("Make a disc image"),
                        body: tr(
                            "Copies a disc to one file you can keep, play later, or add to a WittyMediaServer library. Copy-protected discs can't be copied.",
                        ),
                        choices: &choices,
                        progress: d.progress,
                        status: &d.status,
                        buttons: &buttons,
                        ..Sheet::default()
                    },
                );
            }
        }
    }

    /// A button of the dialog.
    pub(crate) fn dialog_button(&mut self, name: &str) {
        match name {
            SHEET_CANCEL => self.dialog_cancel(),
            SHEET_OK => self.dialog_accept(),
            SHEET_CALM => {
                self.set_calm(true);
                self.dialog_accept();
            }
            SHEET_CHOOSE => self.image_choose(),
            _ => {}
        }
    }

    /// A choice of the dialog was pressed.
    pub(crate) fn dialog_pick(&mut self, i: usize) {
        match &mut self.dialog {
            Some(Dialog::Release { matches, .. }) => {
                if let Some(found) = matches.get(i).cloned() {
                    self.dialog = None;
                    self.cd_apply_match(&found);
                }
            }
            Some(Dialog::Image(d)) if d.running.is_none() && i < d.sources.len() => d.picked = i,
            _ => {}
        }
    }

    pub(crate) fn dialog_accept(&mut self) {
        if let Some(Dialog::Flashing(then)) = self.dialog {
            self.dialog = None;
            self.settings.set_flashing_notice_seen();
            self.save();
            return self.visuals_start(then);
        }
        if let Some(Dialog::Sure(what)) = self.dialog.take_if(|d| matches!(d, Dialog::Sure(_))) {
            return self.sure(what);
        }
        let Some(Dialog::Text { value, then, .. }) = &self.dialog else {
            return;
        };
        let (value, then) = (value.clone(), *then);
        match self.cd_text(then, &value) {
            Ok(()) => self.dialog = None,
            Err(why) => {
                if let Some(Dialog::Text { note, .. }) = &mut self.dialog {
                    note.clone_from(&why);
                }
                self.say_aloud(&why);
            }
        }
    }

    /// Cancel, Escape, Back: closes the dialog, or stops a copy it is making.
    pub(crate) fn dialog_cancel(&mut self) {
        if let Some(Dialog::Image(d)) = &mut self.dialog
            && let Some(running) = &d.running
        {
            running.store(true, Ordering::Release);
            d.status = tr("Stopping…").into();
            return;
        }
        if matches!(self.dialog, Some(Dialog::Flashing(_))) && std::mem::take(&mut self.by_itself) {
            // It wasn't asked for, so it isn't asked again with every song.
            self.settings.choices.visuals = false;
            self.save();
            self.show_notice(tr("The visualizer stays off. V turns it on."));
        }
        self.dialog = None;
    }

    /// Text and keys while a dialog is open. `Some(used)` when the dialog was there to take it.
    pub(crate) fn dialog_event(&mut self, event: &Event) -> Option<bool> {
        self.dialog.as_ref()?;
        let editing = matches!(self.dialog, Some(Dialog::Text { .. }));
        if let (
            Some(Dialog::Key { id, .. }),
            Event::Key {
                key: Pressed::Char(c),
                ctrl: false,
                alt: false,
                ..
            },
        ) = (&self.dialog, event)
        {
            let (id, c) = (*id, *c);
            self.key_chosen(id, c);
            return Some(true);
        }
        match event {
            Event::Type(_, words) if editing => {
                if let Some(Dialog::Text { value, note, .. }) = &mut self.dialog {
                    value.push_str(words);
                    note.clear();
                }
                Some(true)
            }
            Event::Erase(_) if editing => {
                if let Some(Dialog::Text { value, note, .. }) = &mut self.dialog {
                    value.pop();
                    note.clear();
                }
                Some(true)
            }
            Event::Back => {
                self.dialog_cancel();
                Some(true)
            }
            Event::Key {
                key: Pressed::Named(NamedKey::Escape),
                ..
            } => {
                self.dialog_cancel();
                Some(true)
            }
            Event::Key {
                key: Pressed::Named(NamedKey::Enter),
                ..
            } if editing => {
                self.dialog_accept();
                Some(true)
            }
            // The rest is the shell's: Tab, Space and Enter on a button.
            _ => None,
        }
    }

    /// A key while a dialog is open, for what isn't an event of the shell's (a test's keyboard).
    pub(crate) fn dialog_key(&mut self, key: Key) -> bool {
        match key {
            Key::Escape => self.dialog_cancel(),
            Key::Enter if matches!(self.dialog, Some(Dialog::Text { .. })) => self.dialog_accept(),
            Key::Backspace => {
                if let Some(Dialog::Text { value, .. }) = &mut self.dialog {
                    value.pop();
                }
            }
            Key::Char(c) => {
                if let Some(Dialog::Key { id, .. }) = &self.dialog {
                    let id = *id;
                    self.key_chosen(id, c);
                } else if let Some(Dialog::Text { value, .. }) = &mut self.dialog {
                    value.push(c);
                }
            }
            _ => return false,
        }
        true
    }

    // ---------------------------------------------------------------- Make a disc image

    /// Opens the Make disc image dialog, with `source` (what is open, if it's a disc) chosen when it can be copied.
    pub fn open_image_dialog(&mut self, source: Option<&str>) {
        self.refresh_drives();
        self.menu_close();
        let open = source.filter(|p| !p.is_empty()).map(str::to_string);
        let (sources, picked) = self.image_sources(open.as_deref(), None);
        let status = self.image_status(&sources).to_string();
        self.say_aloud(tr("Make a disc image"));
        self.dialog = Some(Dialog::Image(ImageDialog {
            open,
            sources,
            picked,
            status,
            progress: None,
            running: None,
            out: String::new(),
        }));
    }

    /// What the dialog can copy, and which of it is chosen: `keep` when it is still there, else what is open.
    fn image_sources(&self, open: Option<&str>, keep: Option<&str>) -> (Vec<ImageSource>, usize) {
        let mut sources: Vec<ImageSource> = self
            .drives
            .iter()
            .filter(|d| d.media && !d.audio)
            .map(|d| ImageSource {
                path: d.path.clone(),
                name: format!("{} ({})", d.name, d.label),
                label: d.label.clone(),
            })
            .collect();
        let mut picked = 0;
        // What is open, when it is in a drive. A disc that is already an image file needs no copying.
        if let Some(path) = open {
            match sources
                .iter()
                .position(|s| path.to_lowercase().starts_with(&s.path.to_lowercase()))
            {
                Some(i) => picked = i,
                // A drive that isn't listed yet. A folder on a disk has no sectors to copy.
                None if drives::is_drive_path(path) => {
                    let name = Path::new(path)
                        .file_name()
                        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
                    sources.insert(
                        0,
                        ImageSource {
                            path: path.to_string(),
                            name: name.clone(),
                            label: name,
                        },
                    );
                }
                None => {}
            }
        }
        if let Some(i) = keep.and_then(|k| sources.iter().position(|s| s.path == k)) {
            picked = i;
        }
        (sources, picked)
    }

    fn image_status(&self, sources: &[ImageSource]) -> &'static str {
        match (sources.is_empty(), self.listing) {
            (false, _) => "",
            (true, true) => tr(LOOKING),
            (true, false) => tr(NO_DISC),
        }
    }

    /// The drives have been listed: an open image dialog that hasn't started copying shows them.
    pub(crate) fn image_drives_listed(&mut self) {
        let Some(Dialog::Image(d)) = &self.dialog else {
            return;
        };
        if !d.out.is_empty() {
            return;
        }
        let keep = d.sources.get(d.picked).map(|s| s.path.as_str());
        let (sources, picked) = self.image_sources(d.open.as_deref(), keep);
        let status = self.image_status(&sources);
        let Some(Dialog::Image(d)) = &mut self.dialog else {
            return;
        };
        d.sources = sources;
        d.picked = picked;
        // Anything else said (a name already taken) stays.
        if [tr(LOOKING), tr(NO_DISC), ""].contains(&d.status.as_str()) && d.status != status {
            d.status = status.into();
            if !status.is_empty() {
                self.say_aloud(status);
            }
        }
    }

    fn image_choose(&mut self) {
        let Some(Dialog::Image(d)) = &self.dialog else {
            return;
        };
        let Some(source) = d.sources.get(d.picked) else {
            return;
        };
        let name = wmp_core::rip::suggested_image_name(&source.label, "iso");
        let dir = [&self.settings.image_dir, &self.settings.last_dir]
            .into_iter()
            .find(|d| !d.is_empty())
            .cloned()
            .unwrap_or_default();
        if let Some(out) = crate::dialogs::save_image(&dir, &name) {
            self.image_start(&out.display().to_string());
        }
    }

    /// Copies the chosen disc to `out` on a worker thread.
    pub fn image_start(&mut self, out: &str) {
        let Some(Dialog::Image(d)) = &mut self.dialog else {
            return;
        };
        let Some(source) = d.sources.get(d.picked).cloned() else {
            return;
        };
        if d.running.is_some() {
            return;
        }
        if Path::new(out).exists() {
            d.status = tr("A file with that name is already there, and copying a disc never overwrites anything. Pick another name.").into();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        d.running = Some(cancel.clone());
        d.out = out.to_string();
        d.progress = Some(0.0);
        d.status = tr("Checking the disc…").into();
        if let Some(dir) = Path::new(out).parent() {
            self.settings.image_dir = dir.display().to_string();
            self.save();
        }
        let (work, checks, out) = (self.work.clone(), self.engine.checks(), out.to_string());
        std::thread::spawn(move || {
            let post = work.clone();
            let _end = Ending(work); // told however the copy ends
            let mut lines = Lines::new(move |line| post.post(Done::Image(line)));
            imaging::run_image_with(&source.path, &out, &cancel, checks.as_ref(), &mut lines);
        });
    }

    /// One line of the copy's progress.
    pub(crate) fn image_line(&mut self, line: &Value) {
        let Some(Dialog::Image(d)) = &mut self.dialog else {
            return;
        };
        match line["event"].as_str().unwrap_or_default() {
            "progress" => {
                let (done, total) = (
                    line["done"].as_f64().unwrap_or(0.0),
                    line["total"].as_f64().unwrap_or(0.0),
                );
                d.progress = Some(if total > 0.0 {
                    (done / total) as f32
                } else {
                    0.0
                });
                let mut text = say!(
                    "{size_text} of {size_text2}",
                    size_text = size_text(done),
                    size_text2 = size_text(total)
                );
                let speed = line["bytesPerSec"].as_f64().unwrap_or(0.0);
                if speed > 0.0 {
                    text.push_str(&say!(
                        ", about {max} minutes left",
                        max = (((total - done) / speed / 60.0) + 0.5).max(1.0) as i64
                    ));
                }
                let bad = line["badSectors"].as_i64().unwrap_or(0);
                if bad > 0 {
                    text.push_str(&say!(". {bad} unreadable so far", bad));
                }
                d.status = text;
            }
            "done" => {
                d.progress = Some(1.0);
                let mut text = say!("Saved {out}.", out = d.out);
                let bad = line["badSectors"].as_i64().unwrap_or(0);
                if bad > 0 {
                    text.push_str(&say!(" {bad} sectors couldn't be read and are blank, so parts of it may not play.", bad));
                }
                text.push_str(if line["verified"].as_bool().unwrap_or(false) {
                    tr(" WittyMediaServer's disc engines read it fine: put it in a folder your disc library watches and scan.")
                } else {
                    tr(" The disc engines couldn't read it back, so a library may not be able to use it.")
                });
                d.status = text;
            }
            "error" => {
                d.progress = None;
                d.status = line["message"]
                    .as_str()
                    .map_or_else(|| tr("The image couldn't be made.").to_string(), tr_any)
                    .to_string();
            }
            "end" => {
                d.running = None;
                if d.progress.is_some_and(|p| p < 1.0) {
                    d.progress = None;
                    d.status = tr("The copy stopped unexpectedly.").into();
                    let words = d.status.clone();
                    self.say_aloud(&words);
                    return;
                }
            }
            _ => {}
        }
        let words = d.status.clone();
        if line["event"] != "progress" && line["event"] != "end" {
            self.say_aloud(&words);
        }
    }
}
