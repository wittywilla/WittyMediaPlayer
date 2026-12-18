//! Every screen that isn't playback is a server-driven page the engine makes from the window's state: the start page,
//! Settings, Look, the disc modules, credits, and (in the later phases) the disc and CD pages and WittyRemote.
//!
//! This keeps the page on show, asks the engine for its document when something changed, draws it with the client's
//! page code in the chosen theme, and turns what a press on it asks for into a [`Command`]. Every op in
//! `wmp_engine::pages::ACTIONS` is read by [`Command::parse`], in one match, so nothing is silently dropped.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;
use witty_page::{Page, Space};
use witty_scene::{Action, Scene, TextMeasure};
use wmp_core::settings::Settings;
use wmp_engine::helper::Engine;
use wmp_engine::pages::{self, PAGE_START};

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
    VlcSet(bool),
    VlcFolder,
    JavaFolder,
    ModulesCheck,
    ModulesAtStart(bool),
    ThemeSet(String),
    ThemeImport,
    ThemeRemove(String),
    FinishSet {
        flat: bool,
    },
    FirstRunDone,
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

/// The separator between an action's item and the parameters the page's document gave it.
const PARAMS: char = '\u{1f}';

impl Command {
    /// What `op` with `item` (and the page's parameters) means. `None` for an op that isn't the player's.
    pub fn parse(op: &str, item: &str) -> Option<Command> {
        let (item, params) = match item.split_once(PARAMS) {
            Some((item, json)) => (
                item,
                serde_json::from_str::<Value>(json).unwrap_or(Value::Null),
            ),
            None => (item, Value::Null),
        };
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
            "app.vlc.set" => Command::VlcSet(on()),
            "app.vlc.folder" => Command::VlcFolder,
            "app.java.folder" => Command::JavaFolder,
            "app.modules.check" => Command::ModulesCheck,
            "app.modules.atStart" => Command::ModulesAtStart(on()),
            "app.theme.set" => Command::ThemeSet(item_s),
            "app.theme.import" => Command::ThemeImport,
            "app.theme.remove" => Command::ThemeRemove(item_s),
            "app.finish.set" => Command::FinishSet {
                flat: item == "flat",
            },
            "app.firstRun.done" => Command::FirstRunDone,
            "app.disc.locks" | "app.disc.forced" | "app.disc.choose" | "app.disc.makeMain"
            | "app.disc.forget" => Command::Disc {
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
            _ => return None,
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
    /// The parameters the document's actions carry, by the node they belong to.
    params: BTreeMap<u64, (String, String, Value)>,
    pub notice: String,
    pub vlc_status: String,
    pub theme_note: String,
    pub module_note: String,
    /// A newer player a look for updates found.
    pub player_update: Option<pages::PlayerUpdate>,
    /// The open CD, for the CD page.
    pub cd: Option<pages::CD>,
    /// What WittyRemote is for, and which of its pages shows.
    pub remote: pages::RemoteState,
    pub first_run: bool,
    pub visualizer: bool,
    /// The open disc, for the disc pages.
    pub disc: Option<pages::Disc>,
    /// What the Settings page says of Java.
    pub java_status: String,
}

impl Default for Pages {
    fn default() -> Self {
        Pages {
            current: PAGE_START.into(),
            page: None,
            trail: Vec::new(),
            dirty: true,
            params: BTreeMap::new(),
            notice: String::new(),
            vlc_status: String::new(),
            theme_note: String::new(),
            module_note: String::new(),
            player_update: None,
            cd: None,
            remote: pages::RemoteState::default(),
            first_run: false,
            visualizer: false,
            disc: None,
            java_status: String::new(),
        }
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
            self.page = None;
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
    pub fn state(&self, settings: &Settings, look: &Look) -> pages::State {
        let flat = look.flat;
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
        let mut vlc_folder = settings.vlc_folder.clone();
        if vlc_folder.is_empty()
            && settings.use_vlc
            && let Some(found) = wmp_media::vlc::detect_folder()
        {
            vlc_folder = found.display().to_string();
        }
        pages::State {
            version: env!("CARGO_PKG_VERSION").into(),
            recent: settings
                .recent
                .iter()
                .map(|path| pages::Recent {
                    path: path.clone(),
                    gone: !Path::new(path).exists(),
                })
                .collect(),
            use_vlc: settings.use_vlc,
            vlc_folder,
            vlc_status: self.vlc_status.clone(),
            check_modules: settings.check_modules,
            player_update: self.player_update.clone(),
            cd: self.cd.clone(),
            remote: self.remote.clone(),
            module_note: self.module_note.clone(),
            theme: look.theme.id.clone(),
            themes,
            finish: if flat { "flat" } else { "theme" }.into(),
            finishes: look.theme.finish.any(),
            first_run: self.first_run,
            theme_note: self.theme_note.clone(),
            notice: self.notice.clone(),
            obey_locks: settings.obey_locks,
            forced_subs: settings.forced_subs,
            visualizer: self.visualizer,
            disc: self.disc.clone(),
            java: Some(pages::Java {
                folder: settings.java_folder.clone(),
                status: self.java_status.clone(),
            }),
            theme_import: true,
            ..pages::State::default()
        }
    }

    /// Makes the document of the page on show, if it is out of date. Says why not when the engine can't.
    fn refresh(
        &mut self,
        engine: &Engine,
        settings: &Settings,
        look: &Look,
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
            state: self.state(settings, look),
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
                    self.notice = format!("That page isn't available: {why}");
                    return self.refresh(engine, settings, look, space, text);
                }
                return;
            }
        };
        self.params.clear();
        collect_params(&json["root"], &mut self.params);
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
    pub fn scene(
        &mut self,
        engine: &Engine,
        settings: &Settings,
        look: &Look,
        space: &Space,
        before: Option<&Scene>,
        text: &mut dyn TextMeasure,
    ) -> Scene {
        self.refresh(engine, settings, look, space, text);
        let Some(page) = &mut self.page else {
            return Scene::new("WittyMediaPlayer", space.size, &look.scene);
        };
        page.set_theme(&look.page, text);
        let mut scene = page.scene(space, before, text);
        // A page's actions carry parameters the scene's don't: put them in the item, where `Command::parse` reads them.
        for node in &mut scene.nodes {
            if let Some(Action::Command { op, item }) = &mut node.action
                && let Some((want_op, want_item, params)) = self.params.get(&node.id.0)
                && want_op == op
                && want_item == item
            {
                item.push(PARAMS);
                item.push_str(&params.to_string());
            }
        }
        scene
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

/// The parameters of every command in a document's JSON, by the scene id of the node they belong to.
fn collect_params(node: &Value, out: &mut BTreeMap<u64, (String, String, Value)>) {
    if let (Some(id), Some(action)) = (node["id"].as_str(), node.get("action"))
        && action["type"] == "command"
        && action["params"].as_object().is_some_and(|p| !p.is_empty())
    {
        let key = witty_scene::NodeId::of(id).0;
        out.insert(
            key,
            (
                action["op"].as_str().unwrap_or_default().to_string(),
                action["item"].as_str().unwrap_or_default().to_string(),
                action["params"].clone(),
            ),
        );
    }
    for child in node["children"].as_array().into_iter().flatten() {
        collect_params(child, out);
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
                Command::parse(op, "x").is_some(),
                "{op} isn't read by Command::parse"
            );
        }
        assert_eq!(Command::parse("app.nothing", ""), None);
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
        let item = format!("{PARAMS}{}", json!({"on": true}));
        assert_eq!(
            Command::parse("app.vlc.set", &item),
            Some(Command::VlcSet(true))
        );
        assert_eq!(
            Command::parse("app.vlc.set", ""),
            Some(Command::VlcSet(false))
        );
        assert_eq!(
            Command::parse("app.finish.set", "flat"),
            Some(Command::FinishSet { flat: true })
        );
        let open = format!("/a/b.mkv{PARAMS}{}", json!({"path": "/a/b.mkv"}));
        assert_eq!(
            Command::parse("app.open", &open),
            Some(Command::Open("/a/b.mkv".into()))
        );
    }
}
