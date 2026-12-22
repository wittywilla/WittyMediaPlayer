//! WittyRemote (Ctrl+R): the engine's `remote` page, shown over whatever is on the screen. Its keys do what the same
//! key does on the keyboard or in the controls, and a key the open thing has no use for stays where it is, dimmed.
//! Escape, Back or its Close button hides it.

use serde_json::Value;
use witty_scene::{Rect, Scene, TextMeasure};
use witty_shell::Ask;
use wmp_core::keys::{self, Mods, RemoteCommand};
use wmp_core::menus::Command as Menu;
use wmp_engine::pages::{self, RemoteState};

use crate::app::{Player, Screen};
use crate::chrome::{self, Ui};
use crate::pages::Pages;

/// The open remote: its own page, and which of its two pages of keys a narrow window shows.
pub struct Remote {
    pub pages: Pages,
}

impl Remote {
    pub fn new() -> Remote {
        let mut pages = Pages::default();
        pages.current = pages::PAGE_REMOTE.into();
        Remote { pages }
    }
}

/// Puts a page's scene into another, `dx` and `dy` along.
pub fn merge(into: &mut Scene, from: Scene, dx: f32, dy: f32) {
    let base = into.scrollers.len();
    for mut s in from.scrollers {
        s.parent = s.parent.map(|p| p + base);
        if s.parent.is_none() {
            s.viewport = s.viewport.translated(dx, dy);
        }
        into.scrollers.push(s);
    }
    for mut n in from.nodes {
        n.scroller = n.scroller.map(|i| i + base);
        if n.scroller.is_none() {
            n.rect = n.rect.translated(dx, dy);
        }
        into.nodes.push(n);
    }
    into.default_focus = from.default_focus.or(into.default_focus);
}

impl Player {
    pub(crate) fn show_remote(&mut self) {
        self.menu_close();
        if self.remote.is_none() {
            self.remote = Some(Remote::new());
            self.say_aloud("WittyRemote");
        }
    }

    pub(crate) fn hide_remote(&mut self) -> bool {
        self.remote.take().is_some()
    }

    #[allow(dead_code)]
    pub fn remote_is_open(&self) -> bool {
        self.remote.is_some()
    }

    /// What the remote needs to know to dim its keys.
    pub(crate) fn remote_state(&self) -> RemoteState {
        let page = self.remote.as_ref().map_or(0, |r| r.pages.remote.page);
        let (kind, angles) = match (&self.disc, self.screen) {
            (Some(d), _) => (
                d.kind.as_str().to_string(),
                self.disc_menu_state().map_or(1, |m| i64::from(m.angles)),
            ),
            (None, Screen::Cd) => ("cd".to_string(), 1),
            _ => ("video".to_string(), 1),
        };
        RemoteState { kind, angles, page }
    }

    /// The remote's panel over a scene.
    pub(crate) fn remote_overlay(&mut self, scene: &mut Scene, text: &mut dyn TextMeasure) {
        if self.remote.is_none() {
            return;
        }
        let state = self.remote_state();
        let (width, height) = scene.size;
        chrome::inert(scene);
        let w = (width - 40.0).clamp(280.0, 600.0);
        let panel = Rect::new(
            (width - w) / 2.0,
            40.0,
            w,
            (height - 80.0).clamp(200.0, 640.0),
        );
        let space = self.space_of((panel.w, panel.h));
        let theme = self.scene_theme();
        let finish = self.look.finish();
        {
            let ui = Ui {
                theme: &theme,
                finish: &finish,
                text: &mut *text,
                rtl: self.rtl,
                zoom: 1.0,
            };
            chrome::panel(&ui, scene, panel, "WittyRemote");
        }
        let Player {
            engine,
            settings,
            look,
            remote,
            drives,
            ..
        } = self;
        let Some(remote) = remote else { return };
        remote.pages.remote = state;
        let inner = remote
            .pages
            .scene(engine, settings, look, drives, &space, None, text);
        merge(scene, inner, panel.x, panel.y);
    }

    /// A press on the remote.
    pub(crate) fn remote_command(&mut self, op: &str, item: &str, params: &Value) {
        match op {
            "app.remote.page" => {
                if let Some(r) = &mut self.remote {
                    r.pages.remote.page = params.get("page").and_then(Value::as_i64).unwrap_or(0);
                    r.pages.changed();
                }
            }
            "app.remote.close" => {
                self.hide_remote();
            }
            "app.remote.key" => self.remote_key(item),
            _ => {}
        }
    }

    /// A key of the remote does what the same key does on the keyboard or in the controls.
    pub fn remote_key(&mut self, key: &str) {
        let Some(command) = keys::remote_command(key) else {
            let words = keys::remote_unusable(key);
            return self.status(&words);
        };
        // Eject opens the tray when what is open is in a drive; otherwise it stops.
        if key == "eject" && self.eject_disc() {
            self.pages.changed();
            return;
        }
        let on_cd = self.screen == Screen::Cd;
        match command {
            RemoteCommand::Key(k) => {
                self.key(k, Mods::NONE, &mut Ask::default());
            }
            RemoteCommand::TopMenu => self.run(Menu::DiscTitleMenu),
            RemoteCommand::Menu => self.run(Menu::DiscRootMenu),
            RemoteCommand::Angle => {
                if let Some(d) = self.disc_menu_state().filter(|d| d.angles > 1) {
                    self.run(Menu::SwitchAngle(d.angle % d.angles + 1));
                }
            }
            RemoteCommand::CycleAudio => self.cycle_audio(),
            RemoteCommand::CycleSubtitle => self.cycle_subtitle(),
            RemoteCommand::TogglePlay if on_cd => self.cd_toggle_play(),
            RemoteCommand::TogglePlay => self.toggle_play(),
            RemoteCommand::Stop if on_cd => self.cd_stop_playing(),
            RemoteCommand::Stop => self.go_home(),
            RemoteCommand::SeekBy(d) => self.seek_by(d),
        }
        self.pages.changed();
    }
}
