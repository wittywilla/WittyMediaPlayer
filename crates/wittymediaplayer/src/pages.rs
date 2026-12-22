//! Every screen that isn't playback is a server-driven page the engine makes from the window's state: the start page,
//! Settings, Look, the disc modules, credits, and (in the later phases) the disc and CD pages and WittyRemote.
//!
//! This keeps the page on show, asks the engine for its document when something changed, draws it with the client's
//! page code in the chosen theme, and turns what a press on it asks for into a [`Command`]. Every op in
//! `wmp_engine::pages::ACTIONS` is read by [`Command::parse`], in one match, so nothing is silently dropped.

use std::path::Path;
use wmp_core::say;

use serde_json::Value;
use witty_page::{Page, Space};
use witty_scene::{Scene, TextMeasure};
use wmp_core::options;
use wmp_core::settings::Settings;
use wmp_core::video::format_time;
use wmp_engine::drives::Drive;
use wmp_engine::helper::Engine;
use wmp_engine::pages::{self, PAGE_START};

use crate::choices;
use crate::look::Look;

/// What a press on a page asks the window to do. Parameters a page carries are in the variant.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    OpenFile,
    OpenFolder,
    Open(String),
    MakeImage(String),
    ClearRecent,
    /// A disc's remembered main feature is forgotten (the page's own button).
    Forget,
    ModulesCheck,
    /// The page of a newer player, in the browser.
    UpdateOpen,
    /// One of the settings pages' choices.
    Set {
        key: String,
        value: Value,
    },
    /// A settings page is set back, or `all` of them.
    Reset(String),
    /// What the settings page shows: its search, its sections, its long lists.
    Find {
        what: String,
        item: String,
    },
    Export,
    Import,
    PicturesFolder,
    KeyChange(String),
    /// The system's own page of programs for files.
    FilesSystem,
    RecentRemove(String),
    /// What the Queue page asks for, and of which one.
    Queue {
        what: String,
        item: String,
    },
    ThemeSet(String),
    ThemeImport,
    ThemeRemove(String),
    FinishSet {
        flat: bool,
    },
    /// The first run's second step, and its end.
    FirstRunNext,
    FirstRunDone,
    /// What to do without a sound device, and looking for one again.
    SoundHelp,
    SoundAgain,
    /// The row that says what music plays: `play`, `next`, `previous` or `show`.
    Now(String),
    /// The Album page: `play` a song, `mix` them, or `add` them to the queue.
    Album {
        what: String,
        item: String,
    },
    /// The open-source credits.
    Credits,
    /// The visualizer's calm mode, on or off.
    Calm(bool),
    Cd {
        op: String,
        item: String,
        params: Value,
    },
    Disc {
        op: String,
        item: String,
        params: Value,
    },
    Remote {
        op: String,
        item: String,
        params: Value,
    },
}

impl Command {
    /// What `op` with `item` and the page's parameters (a JSON object, or nothing) means. `None` for an op that isn't the player's.
    pub fn parse(op: &str, item: &str, params: &str) -> Option<Command> {
        let params: Value = serde_json::from_str(params).unwrap_or(Value::Null);
        let on = || params.get("on").and_then(Value::as_bool).unwrap_or(false);
        let item_s = item.to_string();
        let path = || {
            params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or(item)
                .to_string()
        };
        Some(match op {
            "app.openFile" => Command::OpenFile,
            "app.openFolder" => Command::OpenFolder,
            "app.open" => Command::Open(path()),
            "app.makeImage" => Command::MakeImage(path()),
            "app.clearRecent" => Command::ClearRecent,
            "app.forget" => Command::Forget,
            "app.modules.check" => Command::ModulesCheck,
            "app.update.open" => Command::UpdateOpen,
            "app.set" => Command::Set {
                key: item_s,
                value: params.get("value").cloned().unwrap_or(Value::Null),
            },
            "app.settings.reset" => Command::Reset(item_s),
            "app.settings.find"
            | "app.settings.letters"
            | "app.settings.clear"
            | "app.settings.section"
            | "app.settings.open" => Command::Find {
                what: op["app.settings.".len()..].into(),
                item: item_s,
            },
            "app.settings.export" => Command::Export,
            "app.settings.import" => Command::Import,
            "app.pictures.folder" => Command::PicturesFolder,
            "app.key.change" => Command::KeyChange(item_s),
            "app.files.system" => Command::FilesSystem,
            "app.recent.remove" => Command::RecentRemove(item_s),
            "app.theme.set" => Command::ThemeSet(item_s),
            "app.theme.import" => Command::ThemeImport,
            "app.theme.remove" => Command::ThemeRemove(item_s),
            "app.finish.set" => Command::FinishSet {
                flat: item == "flat",
            },
            "app.firstRun.next" => Command::FirstRunNext,
            "app.firstRun.done" => Command::FirstRunDone,
            "app.sound.help" => Command::SoundHelp,
            "app.sound.again" => Command::SoundAgain,
            "app.now.play" | "app.now.next" | "app.now.previous" | "app.now.show" => {
                Command::Now(op["app.now.".len()..].into())
            }
            "app.album.play" | "app.album.mix" | "app.album.add" => Command::Album {
                what: op["app.album.".len()..].into(),
                item: item_s,
            },
            "app.credits" => Command::Credits,
            "app.visuals.calm" => Command::Calm(on()),
            "app.disc.choose" | "app.disc.makeMain" | "app.disc.forget" => Command::Disc {
                op: op.into(),
                item: item_s,
                params,
            },
            "app.remote.key" | "app.remote.page" | "app.remote.close" => Command::Remote {
                op: op.into(),
                item: item_s,
                params,
            },
            o if o.starts_with("app.cd.") && pages::ACTIONS.contains(&o) => Command::Cd {
                op: op.into(),
                item: item_s,
                params,
            },
            o => Command::Queue {
                what: o
                    .strip_prefix("app.queue.")
                    .filter(|_| pages::ACTIONS.contains(&o))?
                    .into(),
                item: item_s,
            },
        })
    }
}

/// The page on show and what it is made of.
pub struct Pages {
    /// The page's id.
    pub current: String,
    page: Option<Page>,
    /// The pages before this one, to go back to.
    trail: Vec<String>,
    /// Something changed since the document was made.
    dirty: bool,
    pub notice: String,
    pub theme_note: String,
    pub module_note: String,
    /// A newer player a look for updates found.
    pub player_update: Option<pages::PlayerUpdate>,
    /// The open CD, for the CD page.
    pub cd: Option<pages::CD>,
    /// What WittyRemote is for, and which of its pages shows.
    pub remote: pages::RemoteState,
    pub first_run: bool,
    /// What kept something from playing, for its page.
    pub trouble: pages::Trouble,
    pub no_sound: bool,
    /// The music that plays on under the pages.
    pub now: Option<pages::Now>,
    pub album: pages::Album,
    pub visualizer: bool,
    /// The open disc, for the disc pages.
    pub disc: Option<pages::Disc>,
    /// What plays, for the Details page.
    pub details: Vec<pages::Details>,
    /// What is looked for on the settings page.
    pub find: pages::Find,
    /// What the settings page says of Java.
    pub java_status: String,
    /// The visualizer's calm mode is on.
    pub calm: bool,
}

impl Default for Pages {
    fn default() -> Self {
        Pages {
            current: PAGE_START.into(),
            page: None,
            trail: Vec::new(),
            dirty: true,
            notice: String::new(),
            theme_note: String::new(),
            module_note: String::new(),
            player_update: None,
            cd: None,
            remote: pages::RemoteState::default(),
            first_run: false,
            trouble: pages::Trouble::default(),
            no_sound: false,
            now: None,
            album: pages::Album::default(),
            visualizer: false,
            disc: None,
            details: Vec::new(),
            find: pages::Find::default(),
            java_status: String::new(),
            calm: false,
        }
    }
}

/// Whether something opened lately has gone. A drive isn't looked at, as that waits on it: the window's list says.
fn gone(path: &str, drives: &[Drive]) -> bool {
    match drives.iter().find(|d| d.path == path) {
        Some(drive) => !drive.media,
        None => !wmp_engine::drives::is_drive_path(path) && !Path::new(path).exists(),
    }
}

/// A page's id from the route an action navigates to: `/` is the start page, `/page/<id>` another.
pub fn page_of(route: &str) -> Option<&str> {
    match route {
        "/" | "" => Some(PAGE_START),
        r => r
            .strip_prefix("/page/")
            .filter(|id| pages::ALL_PAGES.contains(id)),
    }
}

impl Pages {
    /// Shows a page, keeping the one before it to go back to. The page is made when it is next drawn.
    pub fn show(&mut self, id: &str) {
        if id != self.current {
            if id == PAGE_START {
                self.trail.clear();
            } else {
                self.trail
                    .push(std::mem::replace(&mut self.current, id.to_string()));
            }
            self.current = id.to_string();
            self.find = pages::Find::default();
            self.page = None;
            self.notice.clear();
        }
        self.dirty = true;
    }

    /// Back one page. False at the start page.
    pub fn back(&mut self) -> bool {
        if self.current == PAGE_START && self.trail.is_empty() {
            return false;
        }
        self.current = self.trail.pop().unwrap_or_else(|| PAGE_START.into());
        self.page = None;
        self.notice.clear();
        self.dirty = true;
        true
    }

    pub fn can_go_back(&self) -> bool {
        self.current != PAGE_START
    }

    /// How many pages are behind this one.
    pub fn depth(&self) -> usize {
        self.trail.len()
    }

    /// The start page, with nothing behind it.
    pub fn home(&mut self) {
        self.show(PAGE_START);
    }

    /// The document is out of date: make it again before the next scene.
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    /// What the window keeps, as the pages ask for it.
    pub fn state(&self, settings: &Settings, look: &Look, drives: &[Drive]) -> pages::State {
        let flat = look.flat;
        let on = |page: &str| self.current == page;
        let themes = look
            .themes()
            .all_ids()
            .iter()
            .map(|id| {
                let t = look.themes().load(id);
                let hex = |c: wmp_core::color::Rgba| c.to_hex();
                pages::Theme {
                    id: t.id.clone(),
                    name: t.name.clone(),
                    scheme: t.scheme.clone(),
                    desc: t.description.clone(),
                    imported: t.imported,
                    finish: if t.finish.any() {
                        "theme".into()
                    } else {
                        String::new()
                    },
                    tokens: [
                        ("bg", t.bg),
                        ("bg2", t.bg2),
                        ("bg3", t.bg3),
                        ("bg4", t.bg4),
                        ("fg", t.fg),
                        ("accent", t.accent),
                        ("focus", t.focus),
                    ]
                    .into_iter()
                    .map(|(k, c)| (k.to_string(), hex(c)))
                    .collect(),
                }
            })
            .collect();
        pages::State {
            version: env!("CARGO_PKG_VERSION").into(),
            recent: settings
                .recent
                .iter()
                .map(|path| pages::Recent {
                    path: path.clone(),
                    gone: gone(path, drives),
                    left: settings
                        .place(path)
                        .filter(|_| settings.choices.resume)
                        .map_or_else(String::new, |p| {
                            say!(
                                "{format_time} of {format_time2}",
                                format_time = format_time(p.at),
                                format_time2 = format_time(p.length)
                            )
                        }),
                })
                .collect(),
            options: match self.current.as_str() {
                pages::PAGE_SETTINGS => options::rows(settings),
                pages::PAGE_WELCOME => options::first_rows(settings),
                pages::PAGE_LOOK if self.first_run => options::look_rows(settings),
                _ => Vec::new(),
            },
            find: self.find.clone(),
            cd_copies: if on(pages::PAGE_SETTINGS) {
                let copies = crate::cd::copies(settings);
                pages::CdCopies {
                    folder: copies.folder,
                    template: copies.template,
                    offset: copies.offset,
                }
            } else {
                pages::CdCopies::default()
            },
            keys: if on(pages::PAGE_SETTINGS) || on(pages::PAGE_HELP) {
                choices::key_rows(&settings.choices.keys)
            } else {
                Vec::new()
            },
            file_kinds: if on(pages::PAGE_FILES) {
                choices::file_kinds()
            } else {
                Vec::new()
            },
            default_apps: crate::desktop::default_apps(),
            pictures_folder: if settings.choices.pictures.is_empty() {
                wmp_core::settings::pictures_folder().display().to_string()
            } else {
                settings.choices.pictures.clone()
            },
            queue: if on(pages::PAGE_QUEUE) {
                let queue = &settings.queue;
                let of = |(i, path): (usize, &String)| pages::Queued {
                    path: path.clone(),
                    here: queue.at == Some(i),
                    // Looking at each takes a moment, which a long queue would make a wait.
                    gone: queue.items.len() <= 100 && gone(path, drives),
                };
                queue.items.iter().enumerate().map(of).collect()
            } else {
                Vec::new()
            },
            details: self.details.clone(),
            player_update: self.player_update.clone(),
            cd: self.cd.clone(),
            remote: self.remote.clone(),
            module_note: self.module_note.clone(),
            theme: look.theme.id.clone(),
            themes,
            finish: if flat { "flat" } else { "theme" }.into(),
            finishes: look.theme.finish.any(),
            first_run: self.first_run,
            trouble: self.trouble.clone(),
            no_sound: self.no_sound,
            now: self.now.clone(),
            album: if on(pages::PAGE_ALBUM) {
                self.album.clone()
            } else {
                pages::Album::default()
            },
            theme_note: self.theme_note.clone(),
            notice: self.notice.clone(),
            visualizer: self.visualizer,
            disc: self.disc.clone(),
            java: self.java_status.clone(),
            theme_import: true,
            calm: Some(self.calm),
        }
    }

    /// Makes the document of the page on show, if it is out of date. Says why not when the engine can't.
    fn refresh(
        &mut self,
        engine: &Engine,
        settings: &Settings,
        look: &Look,
        drives: &[Drive],
        space: &Space,
        text: &mut dyn TextMeasure,
    ) {
        if !self.dirty && self.page.is_some() {
            return;
        }
        self.dirty = false;
        let request = pages::Request {
            page: self.current.clone(),
            width: space.size.0 as i64,
            height: space.size.1 as i64,
            state: self.state(settings, look, drives),
            drives: drives.iter().map(pages::Drive::from).collect(),
            ..Default::default()
        };
        let made = serde_json::to_value(&request)
            .map_err(|e| e.to_string())
            .and_then(|params| engine.pages(&params).map_err(|e| e.message));
        let json = match made {
            Ok(json) => json,
            Err(why) => {
                log::warn!("the {} page couldn't be made: {why}", self.current);
                // A page that can't be made (no disc is open, say) leaves the one before it.
                if self.current != PAGE_START {
                    self.back();
                    self.notice = say!("That page isn't available: {why}", why);
                    return self.refresh(engine, settings, look, drives, space, text);
                }
                return;
            }
        };
        let bytes = serde_json::to_vec(&json).unwrap_or_default();
        match witty_page::parse(&bytes) {
            Ok(document) => match &mut self.page {
                Some(page) => {
                    page.set_theme(&look.page, text);
                    page.replace(document, text);
                }
                None => self.page = Some(Page::new(document, space.clone(), &look.page, text)),
            },
            Err(why) => log::error!("the {} page isn't a page: {why}", self.current),
        }
    }

    /// The page as a scene (empty before it could be made).
    #[allow(clippy::too_many_arguments)]
    pub fn scene(
        &mut self,
        engine: &Engine,
        settings: &Settings,
        look: &Look,
        drives: &[Drive],
        space: &Space,
        before: Option<&Scene>,
        text: &mut dyn TextMeasure,
    ) -> Scene {
        self.refresh(engine, settings, look, drives, space, text);
        let Some(page) = &mut self.page else {
            return Scene::new("WittyMediaPlayer", space.size, &look.scene);
        };
        page.set_theme(&look.page, text);
        page.scene(space, before, text)
    }

    /// The page, for the focus rules.
    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    /// The dock's sheet is open.
    pub fn options_open(&self) -> bool {
        self.page.as_ref().is_some_and(Page::options_open)
    }

    /// Opens or closes the dock's sheet.
    pub fn toggle_options(&mut self) {
        if let Some(page) = &mut self.page {
            let open = page.options_open();
            page.set_options(!open);
        }
    }

    /// Closes the dock's sheet. Whether one was open, which is what Back closes first.
    pub fn close_options(&mut self) -> bool {
        let open = self.options_open();
        if open && let Some(page) = &mut self.page {
            page.set_options(false);
        }
        open
    }

    pub fn page_mut(&mut self) -> Option<&mut Page> {
        self.page.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_op_the_pages_carry_is_read() {
        for op in pages::ACTIONS {
            assert!(
                Command::parse(op, "x", "").is_some(),
                "{op} isn't read by Command::parse"
            );
        }
        assert_eq!(Command::parse("app.nothing", "", ""), None);
    }

    #[test]
    fn routes_name_pages() {
        assert_eq!(page_of("/"), Some("start"));
        assert_eq!(page_of("/page/settings"), Some("settings"));
        assert_eq!(page_of("/page/nope"), None);
        assert_eq!(page_of("native:x"), None);
    }

    #[test]
    fn parameters_come_with_the_item() {
        let on = json!({"on": true}).to_string();
        assert_eq!(
            Command::parse("app.visuals.calm", "", &on),
            Some(Command::Calm(true))
        );
        assert_eq!(
            Command::parse("app.visuals.calm", "", ""),
            Some(Command::Calm(false))
        );
        let step = json!({"value": "30"}).to_string();
        assert_eq!(
            Command::parse("app.set", "playback.step", &step),
            Some(Command::Set {
                key: "playback.step".into(),
                value: json!("30")
            })
        );
        assert_eq!(Command::parse("app.queue.nothing", "", ""), None);
        assert_eq!(
            Command::parse("app.finish.set", "flat", ""),
            Some(Command::FinishSet { flat: true })
        );
        let open = json!({"path": "/a/b.mkv"}).to_string();
        assert_eq!(
            Command::parse("app.open", "/a/b.mkv", &open),
            Some(Command::Open("/a/b.mkv".into()))
        );
    }
}
