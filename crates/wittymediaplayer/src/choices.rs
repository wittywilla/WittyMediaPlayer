//! The settings page's presses: a choice made, a section set back, the search, the settings saved to a file and taken from one, and
//! the keys. What each choice may be is in [`wmp_core::options`].

use std::path::Path;
use wmp_core::say;
use wmp_core::words::tr;

use serde_json::Value;
use wmp_core::keys;
use wmp_core::kinds;
use wmp_core::options;
use wmp_core::words;
use wmp_engine::pages::{FileKind, KeyRow, PAGE_SETTINGS, SETTINGS_SEARCH, settings_found};

use witty_scene::NodeId;
use witty_shell::{Event, Key as Pressed, NamedKey};

use crate::app::{Player, Screen};
use crate::dialogs;
use crate::pages::Command;
use crate::sheets::{Dialog, Sure};

/// More than any file of settings has.
const MOST: u64 = 1 << 20;
/// The longest search, in characters.
const SEARCH_MOST: usize = 60;

/// The letters that can be changed, as they are now.
pub fn key_rows(chosen: &std::collections::BTreeMap<String, char>) -> Vec<KeyRow> {
    keys::BINDABLE
        .iter()
        .map(|b| KeyRow {
            id: b.id.into(),
            name: tr(b.name).into(),
            key: keys::key_name(keys::key_of(chosen, b)),
            changed: chosen.contains_key(b.id),
        })
        .collect()
}

/// What the player opens.
pub fn file_kinds() -> Vec<FileKind> {
    kinds::GROUPS
        .iter()
        .map(|(name, endings)| FileKind {
            name: tr(name).into(),
            endings: endings.join(", "),
        })
        .collect()
}

impl Player {
    /// A line at the top of the page on show, and said.
    pub(crate) fn page_note(&mut self, words: &str) {
        self.pages.notice = words.into();
        self.pages.changed();
        self.status(words);
    }

    /// What a press on a settings page asks for.
    pub(crate) fn settings_command(&mut self, command: Command) {
        match command {
            Command::Set { key, value } => self.choose(&key, &value),
            Command::Reset(page) => {
                if page == "all" || options::is_section(&page) {
                    self.ask_first(Sure::Reset(page));
                }
            }
            Command::Export => {
                if let Some(to) = dialogs::save_settings(&self.settings.last_dir) {
                    self.settings_save_to(&to);
                }
            }
            Command::Import => {
                if let Some(from) = dialogs::settings_file(&self.settings.last_dir) {
                    self.settings_take_from(&from);
                }
            }
            Command::PicturesFolder => {
                let now = self.pictures_folder().display().to_string();
                if let Some(folder) = dialogs::pictures_folder(&now) {
                    self.settings.choices.pictures = folder.display().to_string();
                    self.save();
                }
            }
            Command::KeyChange(id) => self.key_ask(&id),
            Command::FilesSystem => {
                if let Err(why) = crate::desktop::open_default_apps() {
                    self.page_note(&why);
                }
            }
            _ => {}
        }
    }

    fn choose(&mut self, key: &str, value: &Value) {
        match options::set(&mut self.settings, key, value) {
            Ok(()) => {
                self.save();
                self.apply_choices();
            }
            Err(why) => self.page_note(&why),
        }
    }

    /// Makes the player as the settings say. Doing it again changes nothing.
    pub(crate) fn apply_choices(&mut self) {
        if self.pb.volume != self.settings.volume {
            self.pb.set_volume(self.settings.volume);
            self.settings.muted = self.pb.muted;
        }
        self.pb.hardware = self.settings.choices.hardware;
        self.apply_delays();
        self.apply_level();
        words::speak(Some(&*self.settings.choices.words).filter(|w| !w.is_empty()));
        self.rtl = words::right_to_left();
        if self.look.flat != self.settings.flat_look {
            self.look.set_flat(self.settings.flat_look);
        }
        if self.look.theme.id != self.settings.theme {
            self.look.choose(&self.settings.theme);
            self.settings.theme = self.look.theme.id.clone();
        }
        self.disc_forced_changed();
        if !self.settings.choices.previews {
            self.time_forget();
        }
        if !self.settings.choices.resume {
            self.disc_left = None;
        }
        self.on_top_apply();
        if self.java_told != self.settings.java_menus {
            self.apply_java();
        }
        self.cd_options_again();
        self.pages.changed();
    }

    // ---------------------------------------------------------------- finding a setting

    /// The settings page is on show with nothing over it: what is typed goes to its search.
    pub(crate) fn settings_searching(&self) -> bool {
        self.screen == Screen::Pages && self.pages.current == PAGE_SETTINGS && !self.covered()
    }

    pub(crate) fn settings_search(&mut self, words: String) {
        self.pages.find.words = words.chars().take(SEARCH_MOST).collect();
        self.pages.changed();
    }

    /// A press on the settings page that changes what it shows.
    pub(crate) fn settings_find(&mut self, what: &str, item: &str) {
        match what {
            // From another page, or from the menu, too.
            "section" => {
                if self.screen != Screen::Pages || self.pages.current != PAGE_SETTINGS {
                    self.show_page(PAGE_SETTINGS);
                }
                self.pages.find.section = item.into();
                self.pages.find.open.clear();
            }
            "open" => self.pages.find.open = item.into(),
            "clear" => self.settings_search(String::new()),
            "letters" => {
                self.letters_open();
            }
            // Enter in the search goes to the first one found.
            _ => {
                let state = self.pages.state(&self.settings, &self.look, &self.drives);
                self.focus_want = settings_found(&state).1.map(|id| NodeId::of(&id));
            }
        }
        self.pages.changed();
    }

    /// A key on the settings page that is text goes to its search, wherever the focus is. `false` for the others.
    pub(crate) fn settings_typing(&mut self, event: &Event) -> bool {
        if !self.settings_searching() {
            return false;
        }
        let field = NodeId::of(SETTINGS_SEARCH);
        let empty = self.pages.find.words.is_empty();
        match event {
            // Space presses what has the focus, unless that is the search with words in it.
            Event::Key {
                key: Pressed::Char(c),
                ctrl: false,
                alt: false,
                ..
            } if !c.is_control() && (*c != ' ' || (!empty && self.focused == Some(field))) => {
                self.field_type(&c.to_string());
            }
            Event::Key {
                key: Pressed::Named(NamedKey::Backspace),
                ..
            } if !empty => {
                self.field_erase();
            }
            _ => return false,
        }
        self.focus_want = Some(field);
        true
    }

    /// Sets a section back, or all of them. The viewer has said yes.
    pub(crate) fn reset(&mut self, page: &str) {
        if page == "all" {
            for (page, _) in options::SECTIONS {
                options::reset(&mut self.settings, page);
            }
        } else {
            options::reset(&mut self.settings, page);
        }
        self.save();
        self.apply_choices();
        self.page_note(if page == "all" {
            tr("Every setting is as in a new player.")
        } else {
            tr("This section is as in a new player.")
        });
    }

    pub(crate) fn settings_save_to(&mut self, to: &Path) {
        let words = match std::fs::write(to, options::export(&self.settings)) {
            Ok(()) => say!("The settings are saved in {to}.", to = to.display()),
            Err(why) => say!("The settings couldn't be saved there: {why}.", why),
        };
        self.page_note(&words);
    }

    pub(crate) fn settings_take_from(&mut self, from: &Path) {
        let text = match std::fs::metadata(from) {
            Ok(m) if m.len() > MOST => {
                Err(tr("That file has no settings of WittyMediaPlayer in it."))
            }
            _ => std::fs::read_to_string(from).map_err(|_| tr("That file couldn't be read.")),
        };
        let taken = text
            .map_err(String::from)
            .and_then(|text| options::import(&mut self.settings, &text));
        let words = match taken {
            Ok(left) => {
                self.save();
                self.apply_choices();
                match left {
                    0 => tr("The settings of that file are in use.").to_string(),
                    n => say!(
                        "The settings of that file are in use, but for {n} this player doesn't know.",
                        n
                    ),
                }
            }
            Err(why) => say!("{why} Nothing was changed.", why),
        };
        self.page_note(&words);
    }

    /// Asks which key something should be on.
    fn key_ask(&mut self, id: &str) {
        let Some(what) = keys::BINDABLE.iter().find(|b| b.id == id) else {
            return;
        };
        self.menu_close();
        self.say_aloud(&say!("Press a key for {name}", name = tr(what.name)));
        self.dialog = Some(Dialog::Key {
            id: what.id,
            name: tr(what.name),
            note: String::new(),
        });
    }

    /// A key was pressed for it.
    pub(crate) fn key_chosen(&mut self, id: &str, key: char) {
        match keys::bind(&mut self.settings.choices.keys, id, key) {
            Ok(()) => {
                self.dialog = None;
                self.save();
                self.pages.changed();
            }
            Err(why) => {
                if let Some(Dialog::Key { note, .. }) = &mut self.dialog {
                    note.clone_from(&why);
                }
                self.say_aloud(&why);
            }
        }
    }

    /// Opens the page of a newer player in the browser. Only the project's own.
    pub(crate) fn update_open(&mut self) {
        let url = self.pages.player_update.as_ref().map(|u| u.url.clone());
        match url.filter(|u| u.starts_with("https://github.com/")) {
            Some(url) => self.link = Some(url),
            None => self.page_note(tr("There is no page to open.")),
        }
    }
}
