//! Discs: opening a DVD or Blu-ray, its menus, stills and timers, chapters, tracks, the viewer's locks and choices,
//! and a Blu-ray's Java menus. A port of the disc controller of the Qt window, working on the engine in this process.
//!
//! The engine (`wmp_engine::helper::Engine`) holds the open disc and answers one call at a time; each answer is a
//! [`Presentation`]: what to show now. A title or menu clip is bytes the window decodes itself (the presentation's
//! extents, read by an `ExtentReader`); the menu's buttons and highlights are pictures drawn over the video, and the
//! buttons are also scene nodes, so the pointer and a screen reader reach them. Everything that is due later (a
//! still's end, the disc's own timer, a button animation, a pop-up menu going away) is a deadline in [`Disc`] that
//! [`Player::disc_alarm`] reports and [`Player::disc_wake`] carries out, so a paused menu costs nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use wmp_core::say;
use wmp_core::words::tr;

use serde_json::{Value, json};
use witty_paint::Pictures;
use witty_scene::{Access, Fill, NodeId, Paint, Rect, Rgba, Role, Scene};
use wmp_core::disc_guide::DiscGuide;
use wmp_core::disc_memory::{self, DiscPick};
use wmp_core::extent_reader::StopHandle;
use wmp_core::keys::Direction;
use wmp_core::menus::{self, Command as Menu, DiscState, DiscTitle, Track, TrackState};
use wmp_core::trouble::{Trouble, said};
use wmp_core::words::tr_any;
use wmp_engine::disc::session::{
    self, Action, BdjPoll, Info, Media, Menu as MenuView, Presentation, SubEvent, TitleView,
};
use wmp_engine::disc::{Kind, Prefs, Why};
use wmp_engine::helper::{CallError, Reply};
use wmp_engine::pages;

use crate::app::{Player, Screen};
use crate::bdj::Feed;
use crate::chrome::{self, SubLook, Ui};
use crate::playback::DiscStream;
use crate::thumbs;

/// How much of an outside subtitle track is asked for at a time, in seconds.
const EXTERNAL_WINDOW: f64 = 120.0;
/// A menu's buttons, their times and the disc's forced action are looked at this often while one is due.
const TICK: Duration = Duration::from_millis(100);
/// Pictures of menus kept before the old ones go.
const ART_KEPT: usize = 256;

/// A subtitle that is not in the stream the window decodes: the engine gave it for a time span.
#[derive(Clone, Debug, Default)]
pub struct External {
    pub start: f64,
    pub end: f64,
    /// Where it goes, in 0..1 of the picture: x, y, width, height.
    pub rect: [f32; 4],
    pub text: String,
    pub forced: bool,
    /// The address of its picture once fetched.
    pub picture: Option<String>,
    pub look: SubLook,
}

/// One open disc, as the window follows it.
pub struct Disc {
    pub path: String,
    pub kind: Kind,
    /// What the disc was opened with, kept for a second session (a chapter's picture).
    pub prefs: Prefs,
    pub drive: bool,
    pub info: Info,
    pub guide: DiscGuide,
    pub page_guide: Option<pages::Guide>,
    pub fingerprint: String,
    pub pick: DiscPick,
    /// What is showing: `menu`, `title` or `stop`.
    pub now: String,
    pub serial: i64,
    pub token: String,
    pub media: Option<Media>,
    pub menu: Option<MenuView>,
    pub title: Option<TitleView>,
    pub selected: i64,
    pub popup_open: bool,
    pub show_buttons: bool,
    forced_done: bool,
    ended_for: bool,
    hl_frame: i64,
    effect: Option<usize>,
    art_key: i64,
    pub nav_at: Option<Instant>,
    pub still_at: Option<Instant>,
    popup_at: Option<Instant>,
    hl_at: Option<Instant>,
    effect_at: Option<Instant>,
    tick_at: Option<Instant>,
    pub external: Vec<External>,
    external_window: i64,
    external_stream: i64,
    pub bdj: Option<Feed>,
    pub bdj_url: Option<String>,
    bdj_count: u64,
    pub(crate) bdj_view: Option<session::BdjView>,
    reader: Option<StopHandle>,
    lost: Option<Arc<AtomicBool>>,
    bad: Option<Arc<AtomicU64>>,
    bad_told: bool,
    /// Pictures asked for and not there: not asked for again.
    art_missing: Vec<String>,
    /// The sounds its buttons and applications made so far, ready to be played. Empty for one that can't be read.
    sounds: std::collections::HashMap<i64, Arc<[i16]>>,
}

impl Disc {
    pub fn in_title(&self) -> bool {
        self.now == "title"
    }

    pub fn has_popup(&self) -> bool {
        self.in_title()
            && self
                .menu
                .as_ref()
                .is_some_and(|m| m.popup && !m.buttons.is_empty())
    }

    /// A menu shows and its buttons work: arrows move among them and Enter presses one.
    pub fn in_menu(&self) -> bool {
        let Some(m) = &self.menu else { return false };
        if m.buttons.is_empty() {
            return false;
        }
        (self.now == "menu" && self.show_buttons) || (self.has_popup() && self.popup_open)
    }

    pub fn ttn(&self) -> i32 {
        self.title.as_ref().map_or(0, |t| t.ttn as i32)
    }

    pub fn chapters(&self) -> Vec<f64> {
        self.title
            .as_ref()
            .map(|t| t.chapters.clone())
            .unwrap_or_default()
    }

    /// Whether the disc forbids something now (`seek`, `skip`, `pause`, `chapter`, `audio`, `subtitle`, `angle`).
    /// A viewer who turned the disc's restrictions off is never refused.
    pub fn locked(&self, what: &str, obey: bool) -> bool {
        obey && self
            .title
            .as_ref()
            .is_some_and(|t| t.locks.iter().any(|l| l == what))
    }

    pub fn title_duration(&self) -> f64 {
        self.title.as_ref().map_or(0.0, |t| t.duration)
    }

    pub fn current_chapter(&self, at: f64) -> usize {
        let mut cur = 0;
        for (i, c) in self.chapters().iter().enumerate() {
            if *c <= at + 1.0 {
                cur = i;
            }
        }
        cur
    }

    /// The viewer's own film for this disc is still on it, so Play main feature plays it.
    pub fn pick_usable(&self) -> bool {
        if !self.pick.valid() {
            return false;
        }
        if !self.pick.id.is_empty() && self.guide.present {
            let c = self.guide.find(&self.pick.id);
            if c.valid() {
                return c.title == self.pick.title;
            }
        }
        self.info
            .titles
            .iter()
            .any(|t| t.n == i64::from(self.pick.title))
    }

    fn selected_button(&self) -> Option<&session::ButtonView> {
        self.menu
            .as_ref()?
            .buttons
            .iter()
            .find(|b| b.n == self.selected)
    }

    /// The disc's guide and what it plays, as the menus read it.
    pub fn menu_state(&self, obey: bool) -> DiscState {
        DiscState {
            guide: self.guide.clone(),
            titles: self
                .info
                .titles
                .iter()
                .map(|t| DiscTitle {
                    n: t.n as i32,
                    duration: t.duration,
                    chapters: t.chapters as i32,
                    main: t.main,
                })
                .collect(),
            chapters: self.chapters(),
            angles: self.title.as_ref().map_or(1, |t| t.angles as i32),
            angle: self.title.as_ref().map_or(1, |t| t.angle as i32),
            locked: self
                .title
                .as_ref()
                .map(|t| t.locks.clone())
                .filter(|_| obey)
                .unwrap_or_default(),
            pick: self.pick.clone(),
            pick_usable: self.pick_usable(),
            fingerprint: self.fingerprint.clone(),
            in_title: self.in_title(),
            ttn: self.ttn(),
            main_title: self.info.main as i32,
        }
    }

    fn stop_reading(&mut self) {
        if let Some(r) = self.reader.take() {
            r.stop();
        }
        self.lost = None;
        self.bad = None;
    }
}

/// A Java menu's picture is cut into this many cells across and down, for a press to say where it landed.
const POINTER_COLS: usize = 32;
const POINTER_ROWS: usize = 18;
/// The frame the applications draw on.
const FRAME: (i64, i64) = (1920, 1080);

/// The middle of a pointer cell, on the applications' frame.
pub(crate) fn pointer_cell(col: usize, row: usize) -> (i64, i64) {
    let (cw, ch) = (FRAME.0 / POINTER_COLS as i64, FRAME.1 / POINTER_ROWS as i64);
    (col as i64 * cw + cw / 2, row as i64 * ch + ch / 2)
}

fn art_url(art: i64, kind: &str, n: i64, frame: i64) -> String {
    format!("disc:art:{art}:{kind}:{n}:{frame}")
}

/// A PNG as 8-bit RGBA.
pub fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((info.width, info.height, rgba))
}

/// `4:3` and `16:9` as a width over a height.
fn aspect_of(text: &str) -> Option<f64> {
    let (w, h) = text.split_once(':')?;
    let (w, h) = (w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?);
    (w > 0.0 && h > 0.0).then_some(w / h)
}

fn action(kind: &str) -> Action {
    Action {
        kind: kind.into(),
        ..Action::default()
    }
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
}

impl Player {
    // ---------------------------------------------------------------- state the rest of the window reads

    #[allow(dead_code)]
    pub fn disc_active(&self) -> bool {
        self.disc.is_some()
    }

    #[allow(dead_code)]
    pub fn disc(&self) -> Option<&Disc> {
        self.disc.as_ref()
    }

    /// A disc's menu shows its buttons (the arrow keys are theirs).
    pub(crate) fn disc_in_menu(&self) -> bool {
        self.disc.as_ref().is_some_and(Disc::in_menu)
    }

    pub(crate) fn disc_popup_open(&self) -> bool {
        self.disc.as_ref().is_some_and(|d| d.popup_open)
    }

    pub(crate) fn disc_locked(&self, what: &str) -> bool {
        self.disc
            .as_ref()
            .is_some_and(|d| d.locked(what, self.settings.obey_locks))
    }

    /// The Disc menu's state, when a disc is open.
    pub(crate) fn disc_menu_state(&self) -> Option<DiscState> {
        self.disc
            .as_ref()
            .map(|d| d.menu_state(self.settings.obey_locks))
    }

    /// The audio and subtitle choices of the disc's title, as the track menus want them.
    pub(crate) fn disc_track_state(&self) -> Option<TrackState> {
        let d = self.disc.as_ref()?;
        let t = d.title.as_ref().filter(|_| d.in_title());
        let convert = |tracks: &[session::Track]| -> Vec<Track> {
            tracks
                .iter()
                .map(|t| Track {
                    id: t.n as i32,
                    language: t.language.clone(),
                    title: String::new(),
                    codec: t.codec.clone(),
                    purpose: t.purpose.clone(),
                    channels: t.channels as u32,
                    external: t.external,
                    forced: t.purpose == "forced",
                })
                .collect()
        };
        Some(TrackState {
            disc_active: true,
            has_media: true,
            audio: t.map(|t| convert(&t.audio)).unwrap_or_default(),
            subtitles: t.map(|t| convert(&t.subtitles)).unwrap_or_default(),
            current_audio: t.map_or(-1, |t| t.audio_n as i32),
            current_subtitle: t.map_or(-1, |t| t.sub_n as i32),
            current_subtitle_external: false,
            audio_locked: d.locked("audio", self.settings.obey_locks),
            subtitle_locked: d.locked("subtitle", self.settings.obey_locks),
        })
    }

    /// The disc as the engine's pages show it (the guide, what was chosen, what plays).
    pub(crate) fn disc_page_state(&self) -> Option<pages::Disc> {
        let d = self.disc.as_ref()?;
        Some(pages::Disc {
            kind: d.kind.as_str().into(),
            label: d.info.label.clone(),
            guide: d.page_guide.clone(),
            chosen: if d.pick_usable() {
                d.pick.id.clone()
            } else {
                String::new()
            },
            playing_title: if d.in_title() { i64::from(d.ttn()) } else { 0 },
        })
    }

    /// What the control bar shows of the disc: the chapters, and whether the bar may seek.
    pub(crate) fn disc_sync_bar(&mut self) {
        let obey = self.settings.obey_locks;
        let Some(d) = self.disc.as_ref() else { return };
        let (chapters, seekable, duration) = (
            d.chapters(),
            d.in_title() && !d.locked("seek", obey),
            d.title_duration(),
        );
        self.pb.bar.set_chapters(chapters);
        self.pb.bar.set_seekable(seekable);
        let position = self.pb.position();
        self.pb.bar.set_position(
            position,
            if duration > 0.0 {
                duration
            } else {
                self.pb.duration()
            },
        );
    }

    // ---------------------------------------------------------------- opening

    /// The preferences a disc is opened with: the viewer's languages, the machine's weight, whether its locks are
    /// obeyed, and whether the Blu-ray's Java menus run (when Java is there).
    pub(crate) fn disc_prefs(&self) -> Value {
        let locale = std::env::var("LANG")
            .ok()
            .map(|l| l.chars().take(2).collect::<String>().to_lowercase())
            .filter(|l| l.len() == 2 && l != "c.")
            .unwrap_or_else(|| "en".into());
        json!({
            "menuLanguage": locale,
            "audioLanguage": self.settings.audio_language.clone().unwrap_or_else(|| locale.clone()),
            "subtitleLanguage": self.settings.subtitle_language,
            "lowPower": std::thread::available_parallelism().map_or(true, |n| n.get() < 4),
            "wide": true,
            "ignoreLocks": !self.settings.obey_locks,
            "bdj": self.java_found,
        })
    }

    /// Tells the engines whether discs' Java menus run, as the viewer chose or as is recommended for this computer, and
    /// with which Java. It counts from the next disc.
    pub(crate) fn apply_java(&mut self) {
        let folder = self.java_folder.clone();
        let here = wmp_engine::disc::java_here();
        self.java_told.clone_from(&self.settings.java_menus);
        let wanted = match self.java_told.as_str() {
            "on" => true,
            "off" => false,
            _ => here.on,
        };
        let data_dir = self
            .settings_path
            .as_ref()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
            // With no settings folder there is nowhere the uninstaller knows to write Java's files: none is
            // given, and the engine then runs no Java.
            .unwrap_or_default();
        let found = wmp_engine::disc::find_java(&folder);
        self.java_found = wanted && found.is_ok();
        let place = wmp_engine::disc::JavaPlace { folder, data_dir };
        // Without Java the disc reader isn't given the memory Java would take.
        self.engine.set_java(self.java_found.then_some(&place));
        self.pages.java_status = match found {
            _ if self.java_told == "off" => {
                tr("They are off: a disc that has one plays its film.").into()
            }
            _ if !wanted => match here.why {
                Why::NoSecondWall => tr(
                    "They are off on this computer: its system refuses a part of what shuts a disc's program in. A disc that has one plays its film.",
                ),
                _ => tr(
                    "They are off on this computer: nobody has proven yet that a disc's program stays shut in on this system. A disc that has one plays its film.",
                ),
            }
            .into(),
            Err(why) => {
                say!(
                    "{why}. Blu-rays with Java menus play from their playlists instead.",
                    why
                )
            }
            Ok(_) if here.on => {
                tr("They run on this computer: that a disc's program stays shut in has been proven here.").into()
            }
            Ok(_) => tr(
                "They run because you turned them on: nobody has proven yet that a disc's program stays shut in on this system.",
            )
            .into(),
        };
        self.pages.changed();
    }

    /// A disc (a drive, a folder or an image) the engine opened. `reply` is the engine's answer: kind, info, first
    /// presentation and guide.
    pub(crate) fn open_disc(&mut self, path: &str, reply: &Value) {
        self.disc_close();
        let kind = Kind::parse(reply["kind"].as_str().unwrap_or_default()).unwrap_or(Kind::Dvd);
        let info: Info = serde_json::from_value(reply["info"].clone()).unwrap_or_default();
        let mut guide = DiscGuide::from_json(&reply["guide"]);
        if guide.present && guide.kind.is_empty() {
            guide.kind = kind.as_str().into();
        }
        let mut fingerprint = reply["fingerprint"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !disc_memory::valid_fingerprint(&fingerprint) {
            fingerprint.clear();
        }
        let prefs: Prefs = serde_json::from_value(self.disc_prefs()).unwrap_or_default();
        let presentation: Presentation =
            serde_json::from_value(reply["presentation"].clone()).unwrap_or_default();
        let pick = disc_memory::load(&self.settings, &fingerprint);
        let drive = self.drive_paths().iter().any(|d| d == path);
        let label = info.label.clone();
        let feed = self
            .engine
            .bdj()
            .map(|b| Feed::follow(b, self.waker.clone()));
        self.disc = Some(Disc {
            path: path.to_string(),
            kind,
            prefs,
            drive,
            info,
            guide,
            page_guide: serde_json::from_value(reply["guide"].clone()).ok(),
            fingerprint,
            pick,
            now: String::new(),
            serial: -1,
            token: String::new(),
            media: None,
            menu: None,
            title: None,
            selected: 0,
            popup_open: false,
            show_buttons: true,
            forced_done: false,
            ended_for: false,
            hl_frame: 0,
            effect: None,
            art_key: 0,
            nav_at: None,
            still_at: None,
            popup_at: None,
            hl_at: None,
            effect_at: None,
            tick_at: None,
            external: Vec::new(),
            external_window: -1,
            external_stream: -1,
            bdj: feed,
            bdj_url: None,
            bdj_count: 0,
            bdj_view: None,
            reader: None,
            lost: None,
            bad: None,
            bad_told: false,
            art_missing: Vec::new(),
            sounds: std::collections::HashMap::new(),
        });
        self.settings.remember_recent(path);
        self.save();
        self.pages.changed();
        self.screen = Screen::Playing;
        self.pages.home();
        self.resume = None;
        self.pb.stop();
        self.pb.bar.set_disc_mode(true);
        self.pb.bar.set_has_media(true);
        self.set_window_title(&menus::say::window_title(if label.is_empty() {
            file_name(path)
        } else {
            &label
        }));
        self.disc_apply(presentation);
        let Some(d) = self.disc.as_ref() else { return };
        let words = menus::say::disc_opened(&d.info.notes, d.pick_usable(), &d.pick, &d.guide, "");
        let (notes, low, unit) = (d.info.notes.clone(), d.guide.level == "low", d.guide.unit());
        let (feature_ok, usable) = (d.guide.present && d.guide.feature.valid(), d.pick_usable());
        if !words.is_empty() {
            self.status(&words);
        }
        if let Some(note) = notes.first() {
            self.show_notice(&tr_any(note));
        } else if feature_ok && low && !usable {
            self.show_notice(&menus::say::not_sure_which(unit));
        }
        self.disc_find_place();
        self.start_tick();
    }

    /// Lets go of the disc: its timers, its feed, the bytes being read. The engine's session closes with it.
    pub(crate) fn disc_close(&mut self) {
        if let Some(mut d) = self.disc.take() {
            d.stop_reading();
            self.pictures.retain(|u| !u.starts_with("disc:"));
        }
        self.disc_left = None;
        self.time_forget();
        self.hover_chapter = None;
        self.pb.stop_music();
        self.pb.display_aspect = None;
        self.pb.bar.set_disc_mode(false);
        self.pb.bar.set_chapters(Vec::new());
    }

    // ---------------------------------------------------------------- calls

    /// Asks the engine, and deals with its failing: a disc the guard stopped, one taken out, a refusal.
    fn disc_call(&mut self, method: &str, params: &Value) -> Option<Reply> {
        match self.engine.call(method, params) {
            Ok(reply) => Some(reply),
            Err(why) => {
                self.disc_failed(&why);
                None
            }
        }
    }

    fn disc_failed(&mut self, why: &CallError) {
        if !self.engine.has_disc()
            || why.code == session::CODE_UNREADABLE
            || why.code == session::CODE_PROTECTED
        {
            // The disc can't be used any more: said plainly, with what to do next.
            let path = self
                .disc
                .as_ref()
                .map_or_else(String::new, |d| d.path.clone());
            self.show_trouble(
                Trouble::of_refusal(&why.code),
                &path,
                &said(&why.code, &why.message),
            );
        } else {
            self.show_notice(&said(&why.code, &why.message));
        }
    }

    /// Sends an action to the disc and applies what it shows next. A `quiet` one (a highlight moving) only matters
    /// when the disc moved on meanwhile.
    pub(crate) fn disc_act(&mut self, a: Action, quiet: bool) {
        let Some(d) = self.disc.as_ref() else { return };
        let serial = d.serial;
        let Some(reply) = self.disc_call("action", &serde_json::to_value(&a).unwrap_or_default())
        else {
            return;
        };
        let Ok(p) = serde_json::from_value::<Presentation>(reply.json) else {
            return;
        };
        if quiet && p.serial == serial {
            return;
        }
        self.disc_apply(p);
    }

    fn with_position(&self, mut a: Action) -> Action {
        a.position_sec = if self.disc.as_ref().is_some_and(Disc::in_title) {
            self.pb.position()
        } else {
            0.0
        };
        a
    }

    // ---------------------------------------------------------------- what the disc shows

    /// Takes what the disc shows now: a menu, a title, or the end.
    pub(crate) fn disc_apply(&mut self, p: Presentation) {
        let Some(d) = self.disc.as_mut() else { return };
        let token = p
            .media
            .as_ref()
            .map(|m| m.token.clone())
            .unwrap_or_default();
        if let Some(pause) = p.pause {
            self.pb.set_paused(pause);
        }
        // The same screen and stream: only the highlight (or a message) changed.
        if p.serial == d.serial && token == d.token && p.kind == d.now {
            let closed = p.menu.as_ref().is_some_and(|m| m.closed);
            d.menu = p.menu.clone();
            d.selected = d.menu.as_ref().map_or(0, |m| m.selected);
            d.art_key = d.menu.as_ref().map_or(0, |m| m.art);
            d.title = p.title.clone();
            if closed {
                d.popup_open = false;
            }
            self.disc_subtitle_stream();
            self.disc_load_art();
            self.disc_refresh_layer();
            self.disc_changed();
            return;
        }
        let same_stream = !token.is_empty() && token == d.token;
        let was_title = d.in_title();
        d.popup_open = false;
        d.still_at = None;
        d.nav_at = None;
        d.popup_at = None;
        d.effect_at = None;
        d.effect = None;
        d.forced_done = false;
        d.ended_for = false;
        d.hl_frame = 0;
        d.serial = p.serial;
        d.token = token;
        d.now = p.kind.clone();
        d.media = p.media.clone();
        d.title = p.title.clone();
        d.menu = p.menu.clone();
        d.selected = d.menu.as_ref().map_or(0, |m| m.selected);
        d.art_key = d.menu.as_ref().map_or(0, |m| m.art);
        d.bdj_view = p.bdj.clone();

        if p.kind == "stop" {
            let reason = p.reason.clone();
            self.go_home();
            if !reason.is_empty() {
                self.show_message("", &reason);
            }
            return;
        }

        if !p.reason.is_empty() {
            self.show_notice(&p.reason);
        }
        let Some(d) = self.disc.as_mut() else { return };
        let from = d.menu.as_ref().map_or(0.0, |m| m.buttons_from_sec);
        d.show_buttons = from <= 0.3;
        let shape = if d.in_title() {
            d.title.as_ref().map(|t| t.aspect.clone())
        } else {
            d.menu.as_ref().map(|m| m.aspect.clone())
        };
        self.pb.display_aspect = shape.as_deref().and_then(aspect_of);

        let in_title = d.in_title();
        if same_stream && was_title && in_title {
            // The same stream from another place (a pop-up menu chose a chapter): seek.
            let start = d.title.as_ref().map_or(0.0, |t| t.start_sec);
            if (self.pb.position() - start).abs() > 1.5 {
                self.disc_seek_to(start, true);
            }
        } else if let Some(media) = p.media.clone().filter(|m| m.kind == "clip") {
            self.disc_play(&media);
        } else {
            // A menu with nothing behind it: its pictures are all there is.
            self.pb.stop_clip();
        }
        let Some(d) = self.disc.as_mut() else { return };
        d.external.clear();
        d.external_window = -1;
        d.external_stream = -1;
        if p.timer_sec > 0.0 {
            d.nav_at =
                Some(Instant::now() + Duration::from_millis((p.timer_sec * 1000.0) as u64 + 150));
        }
        self.disc_music(p.music.as_ref());
        self.disc_subtitle_stream();
        self.disc_load_art();
        self.disc_effect_start();
        self.disc_refresh_layer();
        self.disc_changed();
    }

    /// Music under a still or a slideshow: a second stream on its own clock, mixed in beside the first. It goes on
    /// while its token stays, and stops when the disc shows none.
    pub(crate) fn disc_music(&mut self, music: Option<&Media>) {
        let Some(media) = music.filter(|m| m.kind == "clip" && !m.extents.is_empty()) else {
            self.pb.stop_music();
            return;
        };
        let Some(reader) = thumbs::reader_for(media) else {
            return;
        };
        let name = if media.container == "mpegts" {
            "music.m2ts"
        } else {
            "music.vob"
        };
        self.pb
            .play_music(Box::new(reader), name, &media.token, true);
    }

    /// Plays a clip's bytes through the player.
    fn disc_play(&mut self, media: &Media) {
        let Some(reader) = thumbs::reader_for(media) else {
            self.show_notice(tr("This part of the disc could not be read."));
            return;
        };
        let (stop, lost, bad) = (
            reader.stop_handle(),
            reader.lost_handle(),
            reader.bad_handle(),
        );
        let Some(d) = self.disc.as_mut() else { return };
        let d_palette = d
            .title
            .as_ref()
            .map(|t| t.palette.clone())
            .unwrap_or_default();
        let label = if d.info.label.is_empty() {
            tr("Disc").to_string()
        } else {
            d.info.label.clone()
        };
        d.stop_reading();
        d.reader = Some(stop);
        d.lost = Some(lost);
        d.bad = Some(bad);
        let name = if media.container == "mpegts" {
            "title.m2ts"
        } else {
            "title.vob"
        };
        let palette = d_palette
            .iter()
            .filter_map(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
            .collect();
        let stream = DiscStream {
            segments: media
                .segments
                .iter()
                .map(|g| wmp_media::TimeSegment {
                    start_sec: g.start_sec,
                    duration_sec: g.duration,
                    base_pts: g.base_pts,
                })
                .collect(),
            palette,
            deinterlace: media.deinterlace,
        };
        self.pb.open_stream(
            Box::new(reader),
            name,
            &label,
            media.start_sec.max(0.0),
            stream,
        );
        self.start_tick();
    }

    /// The status line, the chapters on the bar and the menus follow the disc.
    fn disc_changed(&mut self) {
        self.pages.changed();
        let Some(d) = self.disc.as_ref() else { return };
        let words = menus::say::disc_changed(
            &d.now,
            d.ttn(),
            &d.info.label,
            d.in_menu(),
            d.menu.as_ref().map_or(0, |m| m.buttons.len()),
        );
        self.focus_want = d
            .in_menu()
            .then(|| NodeId::of(&format!("disc-button-{}", d.selected)));
        if let Some(words) = words {
            self.status(&words);
        }
        self.disc_sync_bar();
    }

    /// Which of the disc's subtitle streams the player shows: the viewer's, else the forced one. The player's
    /// streams and the disc's pair up by order (the disc's by stream id) when the player says no ids of its own.
    fn disc_subtitle_stream(&mut self) {
        let forced = self.settings.forced_subs;
        let Some(d) = self.disc.as_ref() else { return };
        let Some(t) = d.title.as_ref().filter(|_| d.in_title()) else {
            self.pb.select_subtitle(-1, false);
            return;
        };
        let want = if t.sub_n >= 0 {
            t.sub_n
        } else if forced {
            t.forced_stream
        } else {
            -1
        };
        let Some(track) = t
            .subtitles
            .iter()
            .find(|s| s.n == want)
            .filter(|s| !s.external)
        else {
            self.pb.select_subtitle(-1, false);
            return;
        };
        let mut ids: Vec<i64> = t
            .subtitles
            .iter()
            .filter(|s| !s.external)
            .map(|s| s.id)
            .collect();
        ids.sort_unstable();
        let at = ids.iter().position(|i| *i == track.id).unwrap_or(0);
        let tracks = self.pb.subtitle_tracks();
        match tracks.get(at).or(tracks.first()) {
            Some(found) => self.pb.select_subtitle(found.index, false),
            None => self.pb.select_subtitle(-1, false),
        }
    }

    /// The player's audio stream for the disc's chosen one (the same pairing by order).
    fn disc_audio_stream(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        let Some(t) = d.title.as_ref().filter(|_| d.in_title()) else {
            return;
        };
        let Some(track) = t.audio.iter().find(|a| a.n == t.audio_n) else {
            return;
        };
        let mut ids: Vec<i64> = t.audio.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        let at = ids.iter().position(|i| *i == track.id).unwrap_or(0);
        let tracks = self.pb.audio_tracks();
        if tracks.len() == ids.len()
            && let Some(found) = tracks.get(at)
        {
            self.pb.select_audio(found.index);
        }
    }

    // ---------------------------------------------------------------- the menu's pictures

    fn disc_load_art(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        let Some(menu) = d.menu.as_ref() else { return };
        let key = d.art_key;
        let (overlay, highlights) = (menu.has_overlay, menu.has_highlights);
        let lit: Vec<i64> = menu.buttons.iter().filter(|b| b.lit).map(|b| b.n).collect();
        // The old menus' pictures go once this one has its own.
        if self.art_fetched > ART_KEPT {
            let mine = format!("disc:art:{key}:");
            self.pictures
                .retain(|u| !u.starts_with("disc:art:") || u.starts_with(&mine));
            self.art_fetched = 0;
            if let Some(d) = self.disc.as_mut() {
                d.art_missing.clear();
            }
        }
        if overlay {
            self.disc_fetch_art(key, "overlay", 0, 0);
        }
        if highlights {
            for n in lit {
                self.disc_fetch_art(key, "highlight", n, 0);
            }
        }
    }

    /// How many lines the window has, in pixels.
    fn lines(&self) -> u32 {
        self.viewport_pixels().1
    }

    fn disc_fetch_art(&mut self, art: i64, kind: &str, n: i64, frame: i64) {
        let url = art_url(art, kind, n, frame);
        if self.pictures.contains(&url)
            || self
                .disc
                .as_ref()
                .is_none_or(|d| d.art_missing.contains(&url))
        {
            return;
        }
        let params =
            json!({ "art": art, "kind": kind, "n": n, "frame": frame, "tall": self.lines() });
        let got = self
            .engine
            .call("art", &params)
            .ok()
            .and_then(|r| r.blob)
            .and_then(|b| decode_png(&b));
        match got.and_then(|(w, h, rgba)| Pictures::from_rgba(w, h, &rgba)) {
            Some(picture) => {
                self.pictures.insert(url, picture);
                self.art_fetched += 1;
            }
            None => {
                if let Some(d) = self.disc.as_mut() {
                    d.art_missing.push(url);
                }
            }
        }
    }

    /// A page's opening transition: its pictures, one after another, for as long as each says.
    fn disc_effect_start(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        let Some(menu) = d.menu.as_ref() else { return };
        if menu.in_effect.is_empty() || (d.in_title() && !d.popup_open) {
            return;
        }
        let first = menu.in_effect[0];
        let key = d.art_key;
        d.effect = Some(0);
        d.effect_at =
            Some(Instant::now() + Duration::from_millis(((first * 1000.0) as u64).max(16)));
        self.disc_fetch_art(key, "effect", 0, 0);
    }

    fn disc_effect_step(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        let Some(menu) = d.menu.as_ref() else { return };
        let next = d.effect.map_or(0, |i| i + 1);
        d.effect_at = None;
        if next >= menu.in_effect.len() {
            d.effect = None;
            return;
        }
        d.effect = Some(next);
        d.effect_at = Some(
            Instant::now()
                + Duration::from_millis(((menu.in_effect[next] * 1000.0) as u64).max(16)),
        );
        let key = d.art_key;
        self.disc_fetch_art(key, "effect", next as i64, 0);
    }

    /// Timers that follow what shows: the selected button's animation, the pop-up menu's going away, and the
    /// disc's clock while something waits on it.
    fn disc_refresh_layer(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        d.hl_at = None;
        if d.in_menu()
            && let Some(b) = d.selected_button()
            && b.frames > 1
            && b.fps > 0.0
        {
            d.hl_at =
                Some(Instant::now() + Duration::from_millis((1000.0 / b.fps.max(1.0)) as u64));
        }
        if d.has_popup() && d.popup_open {
            let secs = d.menu.as_ref().map_or(0.0, |m| m.user_timeout_sec);
            if secs > 0.0 {
                d.popup_at = Some(Instant::now() + Duration::from_millis((secs * 1000.0) as u64));
            }
        }
        self.disc_clock_timer();
    }

    fn disc_clock_timer(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        let menu_timed = d.now == "menu"
            && d.menu
                .as_ref()
                .is_some_and(|m| m.buttons_from_sec > 0.0 || m.buttons_until_sec > 0.0);
        let forced = d
            .menu
            .as_ref()
            .is_some_and(|m| m.forced_action > 0 && m.action_at_sec > 0.0)
            && !d.forced_done;
        d.tick_at = (menu_timed || forced).then(|| Instant::now() + TICK);
    }

    // ---------------------------------------------------------------- timers

    /// When the disc next needs the window, if it does.
    pub(crate) fn disc_alarm(&self) -> Option<Instant> {
        let d = self.disc.as_ref()?;
        [
            d.nav_at,
            d.still_at,
            d.popup_at,
            d.hl_at,
            d.effect_at,
            d.tick_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Carries out what is due, and takes what the disc's helpers left. Returns whether the scene changed.
    pub(crate) fn disc_wake(&mut self, now: Instant) -> bool {
        let Some(d) = self.disc.as_mut() else {
            return false;
        };
        let mut changed = false;
        let due = |t: &mut Option<Instant>| t.is_some_and(|x| x <= now).then(|| t.take()).is_some();
        let (nav, still, popup, hl, effect, tick) = (
            due(&mut d.nav_at),
            due(&mut d.still_at),
            due(&mut d.popup_at),
            due(&mut d.hl_at),
            due(&mut d.effect_at),
            due(&mut d.tick_at),
        );
        if nav {
            self.disc_act(action("tick"), false);
            changed = true;
        }
        if still {
            self.disc_act(action("ended"), false);
            changed = true;
        }
        if popup {
            if let Some(d) = self.disc.as_mut() {
                d.popup_open = false;
            }
            self.disc_refresh_layer();
            self.disc_changed();
            changed = true;
        }
        if hl {
            if let Some(d) = self.disc.as_mut()
                && let Some((n, frames)) = d
                    .selected_button()
                    .filter(|b| b.frames > 1)
                    .map(|b| (b.n, b.frames))
            {
                d.hl_frame = (d.hl_frame + 1) % frames;
                let (key, frame) = (d.art_key, d.hl_frame);
                self.disc_fetch_art(key, "highlight", n, frame);
            }
            self.disc_refresh_layer();
            changed = true;
        }
        if effect {
            self.disc_effect_step();
            changed = true;
        }
        if tick {
            self.disc_on_tick();
            changed = true;
        }
        changed |= self.disc_take_helpers();
        changed
    }

    /// The disc's own clock: when its buttons work, the button it presses by itself, outside subtitles, and a drive
    /// that gave out.
    pub(crate) fn disc_on_tick(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        let t = self.pb.position();
        if d.now == "menu"
            && let Some(m) = d.menu.as_ref()
        {
            let on = (m.buttons_from_sec <= 0.0 || t >= m.buttons_from_sec)
                && (m.buttons_until_sec <= 0.0 || t < m.buttons_until_sec);
            if on != d.show_buttons && (on || m.buttons_until_sec > 0.0) {
                if let Some(d) = self.disc.as_mut() {
                    d.show_buttons = on;
                }
                self.disc_refresh_layer();
                self.disc_changed();
            }
        }
        let Some(d) = self.disc.as_ref() else { return };
        if let Some(m) = d.menu.as_ref()
            && !d.forced_done
            && m.forced_action > 0
            && m.action_at_sec > 0.0
            && t >= m.action_at_sec
        {
            let n = m.forced_action;
            if let Some(d) = self.disc.as_mut() {
                d.forced_done = true;
            }
            self.disc_press(n);
        }
        if self.disc.as_ref().is_some_and(Disc::in_title) {
            self.disc_poll_external();
        }
        self.disc_check_reader();
        self.disc_clock_timer();
    }

    /// A disc taken out of its drive, or blocks that wouldn't read: said once.
    fn disc_check_reader(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        if d.lost.as_ref().is_some_and(|l| l.load(Ordering::SeqCst)) {
            let path = d.path.clone();
            self.show_trouble(Trouble::TakenOut, &path, "");
            return;
        }
        if !d.bad_told && d.bad.as_ref().is_some_and(|b| b.load(Ordering::SeqCst) > 0) {
            d.bad_told = true;
            self.show_notice(tr("Part of this disc couldn't be read and was skipped. It may be scratched or dirty: see Disc, Disc health."));
        }
    }

    /// The clip played to its end: again if it loops, a held picture if the disc says so, else the disc goes on.
    pub(crate) fn disc_clip_ended(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        if d.lost.as_ref().is_some_and(|l| l.load(Ordering::SeqCst)) {
            self.disc_check_reader();
            return;
        }
        if d.ended_for {
            return;
        }
        let Some(m) = d.media.as_ref() else { return };
        if m.r#loop {
            self.pb.restart_clip();
            return;
        }
        let after = m.still_sec;
        if after < 0.0 {
            return; // hold the last picture until the viewer acts
        }
        d.ended_for = true;
        d.still_at = Some(Instant::now() + Duration::from_millis((after * 1000.0) as u64));
    }

    // ---------------------------------------------------------------- subtitles outside the stream

    fn disc_poll_external(&mut self) {
        let forced_ok = self.settings.forced_subs;
        let Some(d) = self.disc.as_mut() else { return };
        let Some(t) = d.title.as_ref() else { return };
        let want = if t.sub_n >= 0 {
            t.sub_n
        } else if forced_ok {
            t.forced_stream
        } else {
            -1
        };
        let external = t.subtitles.iter().any(|s| s.n == want && s.external);
        if !external {
            d.external.clear();
            d.external_window = -1;
            d.external_stream = -1;
            return;
        }
        let window = (self.pb.position() / EXTERNAL_WINDOW) as i64;
        if window == d.external_window && want == d.external_stream {
            return;
        }
        d.external_window = window;
        d.external_stream = want;
        let (ttn, frame) = (d.ttn(), (t.frame_w, t.frame_h));
        let params = json!({ "ttn": ttn, "stream": want, "from": window as f64 * EXTERNAL_WINDOW, "to": (window + 1) as f64 * EXTERNAL_WINDOW });
        let Ok(reply) = self.engine.call("subs", &params) else {
            return;
        };
        let events: Vec<SubEvent> = serde_json::from_value(reply.json).unwrap_or_default();
        let mut out = Vec::new();
        for e in events {
            let rect = if frame.0 > 0 && frame.1 > 0 {
                [
                    e.x as f32 / frame.0 as f32,
                    e.y as f32 / frame.1 as f32,
                    e.w as f32 / frame.0 as f32,
                    e.h as f32 / frame.1 as f32,
                ]
            } else {
                [0.0; 4]
            };
            let mut picture = None;
            if !e.pic.is_empty() {
                let url = format!("disc:sub:{}", e.pic);
                if !self.pictures.contains(&url) {
                    let got = self
                        .engine
                        .call("subpic", &json!({ "key": e.pic }))
                        .ok()
                        .and_then(|r| r.blob)
                        .and_then(|b| decode_png(&b));
                    if let Some(p) = got.and_then(|(w, h, rgba)| Pictures::from_rgba(w, h, &rgba)) {
                        self.pictures.insert(url.clone(), p);
                    }
                }
                picture = self.pictures.contains(&url).then_some(url);
            }
            out.push(External {
                start: e.start,
                end: e.end,
                rect,
                text: e.text.clone(),
                forced: e.forced,
                picture,
                look: SubLook {
                    color: e.color.clone(),
                    outline: e.outline.clone(),
                    size: e.size,
                    frame_h: frame.1,
                    halign: e.halign,
                    valign: e.valign,
                    bold: e.bold,
                },
            });
        }
        if let Some(d) = self.disc.as_mut() {
            d.external = out;
        }
    }

    // ---------------------------------------------------------------- helpers: Java menus, chapter pictures

    /// What the Java applications and the chapter pictures made since the window looked.
    fn disc_take_helpers(&mut self) -> bool {
        let mut changed = false;
        for key in self.thumbs.collect() {
            if let Some(t) = self.thumbs.get(key)
                && let Some(p) = Pictures::from_rgba(t.width, t.height, &t.rgba)
            {
                self.pictures
                    .insert(format!("disc:thumb:{}:{}", key.0, key.1), p);
            }
            changed = true;
        }
        if self.thumbs.want.is_some()
            && let Some(d) = self.disc.as_ref()
        {
            let (path, kind, drive, prefs) = (d.path.clone(), d.kind, d.drive, d.prefs.clone());
            let peeker = self.engine.peeker();
            self.thumbs.start_wanted(peeker, &path, kind, drive, &prefs);
        }
        let Some(d) = self.disc.as_mut() else {
            return changed;
        };
        let Some(feed) = d.bdj.as_ref() else {
            return changed;
        };
        let got = feed.take();
        if let Some(png) = got.frame
            && let Some((w, h, rgba)) = decode_png(&png)
            && let Some(p) = Pictures::from_rgba(w, h, &rgba)
        {
            d.bdj_count += 1;
            let url = format!("disc:bdj:{}", d.bdj_count);
            if let Some(old) = d.bdj_url.replace(url.clone()) {
                self.pictures.retain(|u| u != old);
            }
            self.pictures.insert(url, p);
            changed = true;
        }
        let polls: Vec<BdjPoll> = got.polls;
        for poll in polls {
            changed = true;
            if let Some(p) = poll.presentation {
                self.disc_apply(p);
            }
            for id in poll.sounds {
                self.disc_sound(id);
            }
            if let Some(pause) = poll.pause {
                self.pb.set_paused(pause);
            }
            if let Some(sec) = poll.seek {
                self.pb.seek(sec);
            }
            if poll.gone
                && let Some(d) = self.disc.as_mut()
            {
                d.bdj_view = None;
                if let Some(url) = d.bdj_url.take() {
                    self.pictures.retain(|u| u != url);
                }
            }
        }
        changed
    }

    /// The disc's Java applications are on screen: their picture lies over the video and the keys are theirs.
    pub(crate) fn disc_java_on(&self) -> bool {
        self.disc.as_ref().is_some_and(|d| d.bdj_view.is_some())
    }

    /// Sends a key to the disc's Java applications. `false` when there are none on screen.
    pub(crate) fn disc_java_key(&mut self, key: &str) -> bool {
        let on = self.disc_java_on();
        if on {
            self.disc_act(
                Action {
                    kind: "key".into(),
                    key: key.into(),
                    ..Action::default()
                },
                false,
            );
        }
        on
    }

    // ---------------------------------------------------------------- the viewer

    /// Plays one of the disc's own short sounds.
    fn disc_sound(&mut self, id: i64) {
        let Some(d) = self.disc.as_ref() else { return };
        let sound = match d.sounds.get(&id) {
            Some(sound) => sound.clone(),
            None => {
                // A sound that isn't there is no reason to say anything.
                let wav = self.engine.call("sound", &json!({ "id": id }));
                let wav = wav.ok().and_then(|r| r.blob).unwrap_or_default();
                let sound = self.pb.short_sound(wav);
                if let Some(d) = self.disc.as_mut() {
                    d.sounds.insert(id, sound.clone());
                }
                sound
            }
        };
        if !sound.is_empty() {
            self.pb.chime(&sound);
        }
    }

    /// The sound a menu's button makes when it is selected, or pressed. The disc counts them from 1.
    fn disc_button_sound(&mut self, n: i64, pressed: bool) {
        let menu = self.disc.as_ref().and_then(|d| d.menu.as_ref());
        let id = menu
            .filter(|m| m.has_sounds)
            .and_then(|m| m.buttons.iter().find(|b| b.n == n))
            .map_or(0, |b| {
                if pressed {
                    b.sound_press
                } else {
                    b.sound_select
                }
            });
        if id > 0 {
            self.disc_sound(id - 1);
        }
    }

    pub(crate) fn disc_press(&mut self, n: i64) {
        self.disc_button_sound(n, true);
        let a = self.with_position(Action {
            kind: "press".into(),
            button: n,
            ..Action::default()
        });
        self.disc_act(a, false);
    }

    /// A press on the Java applications' picture, at a place of their 1920 by 1080 frame.
    pub(crate) fn disc_pointer(&mut self, x: i64, y: i64) {
        if !self
            .disc
            .as_ref()
            .is_some_and(|d| d.bdj_view.as_ref().is_some_and(|v| v.pointer))
        {
            return;
        }
        self.disc_act(
            Action {
                kind: "pointer".into(),
                x,
                y,
                ..Action::default()
            },
            false,
        );
    }

    pub(crate) fn disc_press_selected(&mut self) {
        if self.disc_java_key("enter") {
            return;
        }
        let Some(d) = self.disc.as_ref() else { return };
        if d.in_menu() && d.selected != 0 {
            let n = d.selected;
            self.disc_press(n);
        }
    }

    /// The pointer is on a button: it is selected, here at once and then for the disc.
    pub(crate) fn disc_hover(&mut self, n: i64) {
        let Some(d) = self.disc.as_mut() else { return };
        if n == d.selected
            || !d.in_menu()
            || !d
                .menu
                .as_ref()
                .is_some_and(|m| m.buttons.iter().any(|b| b.n == n))
        {
            return;
        }
        d.selected = n;
        d.hl_frame = 0;
        self.disc_button_sound(n, false);
        self.disc_refresh_layer();
        self.disc_act(
            Action {
                kind: "select".into(),
                button: n,
                ..Action::default()
            },
            true,
        );
    }

    pub(crate) fn disc_move(&mut self, dir: Direction) {
        if self.disc_java_key(match dir {
            Direction::Up => "up",
            Direction::Down => "down",
            Direction::Left => "left",
            Direction::Right => "right",
        }) {
            return;
        }
        let Some(d) = self.disc.as_ref() else { return };
        if !d.in_menu() {
            return;
        }
        let Some(menu) = d.menu.as_ref() else { return };
        let Some(cur) = menu
            .buttons
            .iter()
            .find(|b| b.n == d.selected)
            .or(menu.buttons.first())
        else {
            return;
        };
        let next = match dir {
            Direction::Up => cur.up,
            Direction::Down => cur.down,
            Direction::Left => cur.left,
            Direction::Right => cur.right,
        };
        let Some(target) = menu.buttons.iter().find(|b| b.n == next && b.n != cur.n) else {
            return;
        };
        let (n, auto) = (target.n, target.auto);
        if auto {
            self.disc_press(n);
            return;
        }
        if let Some(d) = self.disc.as_mut() {
            d.selected = n;
            d.hl_frame = 0;
        }
        self.disc_button_sound(n, false);
        self.disc_refresh_layer();
        self.focus_want = Some(NodeId::of(&format!("disc-button-{n}")));
        self.disc_act(
            Action {
                kind: "select".into(),
                button: n,
                ..Action::default()
            },
            true,
        );
    }

    pub(crate) fn disc_digit(&mut self, digit: u8) {
        if self.disc_java_key(&format!("digit{digit}")) {
            return;
        }
        let Some(d) = self.disc.as_ref() else { return };
        let want = i64::from(digit);
        if d.in_menu() {
            let hit = d
                .menu
                .as_ref()
                .and_then(|m| {
                    m.buttons
                        .iter()
                        .find(|b| (if b.num != 0 { b.num } else { b.n }) == want)
                })
                .map(|b| b.n);
            if let Some(n) = hit {
                self.disc_press(n);
            }
        } else {
            let chapters = d.chapters();
            if digit >= 1 && usize::from(digit) <= chapters.len() {
                self.disc_seek_to(chapters[usize::from(digit) - 1], false);
            }
        }
    }

    pub(crate) fn disc_root_menu(&mut self) {
        let a = self.with_position(Action {
            kind: "menu".into(),
            menu: "root".into(),
            ..Action::default()
        });
        self.disc_act(a, false);
    }

    pub(crate) fn disc_title_menu(&mut self) {
        let a = self.with_position(Action {
            kind: "menu".into(),
            menu: "title".into(),
            ..Action::default()
        });
        self.disc_act(a, false);
    }

    pub(crate) fn disc_resume(&mut self) {
        self.disc_act(action("resume"), false);
    }

    /// Back: closes a pop-up menu, else the disc's own Return.
    pub(crate) fn disc_back(&mut self) {
        if self.disc_popup_open() && !self.disc_java_on() {
            if let Some(d) = self.disc.as_mut() {
                d.popup_open = false;
                d.popup_at = None;
            }
            self.disc_refresh_layer();
            self.disc_changed();
        } else {
            let a = self.with_position(Action {
                kind: "key".into(),
                key: "return".into(),
                ..Action::default()
            });
            self.disc_act(a, false);
        }
    }

    pub(crate) fn disc_toggle_popup(&mut self) {
        if self.disc_java_key("popup") {
            return;
        }
        let Some(d) = self.disc.as_ref() else { return };
        if !d.has_popup() {
            self.disc_root_menu();
            return;
        }
        if let Some(d) = self.disc.as_mut() {
            d.popup_open = !d.popup_open;
        }
        self.disc_refresh_layer();
        self.disc_changed();
    }

    pub(crate) fn disc_skip(&mut self) {
        self.disc_act(action("ended"), false);
    }

    /// Seeks the title to a time; the disc's locks and a shown reason apply unless the viewer turned them off.
    pub(crate) fn disc_seek_to(&mut self, sec: f64, force: bool) {
        let Some(d) = self.disc.as_ref() else { return };
        if !d.in_title() {
            return;
        }
        if !force && d.locked("seek", self.settings.obey_locks) {
            self.show_notice(tr("This disc doesn't allow skipping here."));
            return;
        }
        let sec = sec.clamp(0.0, (d.title_duration() - 0.5).max(0.0));
        self.pb.seek(sec);
        self.disc_sync_bar();
    }

    pub(crate) fn disc_seek_by(&mut self, delta: f64) {
        let at = self.pb.position() + delta;
        self.disc_seek_to(at, false);
    }

    pub(crate) fn disc_next_chapter(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        if !d.in_title() {
            self.disc_act(
                Action {
                    kind: "chapter".into(),
                    chapter: 1,
                    ..Action::default()
                },
                false,
            );
            return;
        }
        if d.locked("skip", self.settings.obey_locks) {
            self.show_notice(tr("This disc doesn't allow skipping here."));
            return;
        }
        let chapters = d.chapters();
        let cur = d.current_chapter(self.pb.position());
        // On the last scene, or a one-scene clip such as a warning or a trailer, Next goes on to what the disc plays next.
        if cur + 1 >= chapters.len() {
            self.disc_skip();
            return;
        }
        self.disc_seek_to(chapters[cur + 1], false);
    }

    pub(crate) fn disc_prev_chapter(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        if !d.in_title() {
            self.disc_act(
                Action {
                    kind: "chapter".into(),
                    chapter: -1,
                    ..Action::default()
                },
                false,
            );
            return;
        }
        if d.locked("skip", self.settings.obey_locks) {
            self.show_notice(tr("This disc doesn't allow skipping here."));
            return;
        }
        let (chapters, p) = (d.chapters(), self.pb.position());
        // A slideshow's first picture and earlier: the disc's previous item.
        if chapters.len() <= 1 && p < 3.0 {
            self.disc_act(
                Action {
                    kind: "key".into(),
                    key: "prev".into(),
                    ..Action::default()
                },
                false,
            );
            return;
        }
        if chapters.is_empty() {
            return;
        }
        let cur = d.current_chapter(p);
        let to = if p - chapters[cur] > 3.0 {
            chapters[cur]
        } else {
            chapters[cur.saturating_sub(1)]
        };
        self.disc_seek_to(to, false);
    }

    pub(crate) fn disc_play_title(&mut self, ttn: i64, chapter: i64) {
        let Some(reply) = self.disc_call("title", &json!({ "ttn": ttn, "chapter": chapter }))
        else {
            return;
        };
        if let Ok(p) = serde_json::from_value::<Presentation>(reply.json) {
            self.disc_apply(p);
        }
    }

    pub(crate) fn disc_choose(&mut self, id: &str) {
        if id.is_empty() || self.disc.is_none() {
            return;
        }
        match self.engine.call("choose", &json!({ "id": id })) {
            Ok(reply) => {
                if let Ok(p) = serde_json::from_value::<Presentation>(reply.json) {
                    self.disc_apply(p);
                }
            }
            Err(why) => self.disc_failed(&why),
        }
    }

    /// Plays the disc's main feature, whatever the menus are doing: the viewer's own choice for this disc when there
    /// is one, else the engine's pick (whole, and in the disc's order when its guide says how), else the main title.
    pub(crate) fn disc_play_main(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        let (usable, pick, guide, main) = (
            d.pick_usable(),
            d.pick.clone(),
            d.guide.clone(),
            d.info.main,
        );
        if usable {
            if !pick.id.is_empty() && guide.find(&pick.id).valid() {
                self.disc_choose(&pick.id);
            } else {
                self.disc_play_title(i64::from(pick.title), 0);
            }
        } else if guide.present && guide.feature.valid() {
            self.disc_choose(&guide.feature.id);
        } else {
            self.disc_play_title(main, 0);
        }
    }

    /// Asks the engine for its guide again, for the counts that change as a disc is read.
    pub(crate) fn disc_refresh_guide(&mut self) {
        let Some(d) = self.disc.as_ref() else { return };
        if !d.guide.present {
            return;
        }
        let Ok(reply) = self.engine.call("guide", &Value::Null) else {
            return;
        };
        if !reply.json.is_object() {
            return;
        }
        if let Some(d) = self.disc.as_mut() {
            let kind = d.guide.kind.clone();
            d.guide = DiscGuide::from_json(&reply.json);
            if d.guide.kind.is_empty() {
                d.guide.kind = kind;
            }
            d.page_guide = serde_json::from_value(reply.json).ok();
        }
        self.pages.changed();
    }

    pub(crate) fn disc_play_chapter(&mut self, chapter: usize) {
        let Some(d) = self.disc.as_ref() else { return };
        if let Some(at) = d.chapters().get(chapter).copied() {
            self.disc_seek_to(at, false);
        }
    }

    pub(crate) fn disc_switch_audio(&mut self, n: i64) {
        if self.disc_locked("audio") {
            self.show_notice(tr("This disc doesn't allow changing the audio here."));
            return;
        }
        let language = self
            .disc
            .as_ref()
            .and_then(|d| d.title.as_ref())
            .and_then(|t| t.audio.iter().find(|a| a.n == n))
            .map(|a| a.language.clone());
        if let Some(language) = language {
            self.settings.audio_language = Some(language);
            self.save();
        }
        let a = Action {
            kind: "audio".into(),
            stream: n,
            position_sec: self.pb.position(),
            ..Action::default()
        };
        self.disc_act(a, false);
        self.disc_audio_stream();
    }

    pub(crate) fn disc_switch_subtitle(&mut self, n: i64) {
        if self.disc_locked("subtitle") {
            self.show_notice(tr("This disc doesn't allow changing the subtitles here."));
            return;
        }
        let language = self
            .disc
            .as_ref()
            .and_then(|d| d.title.as_ref())
            .and_then(|t| t.subtitles.iter().find(|s| s.n == n))
            .map(|s| s.language.clone());
        self.settings.subtitle_language = if n < 0 {
            String::new()
        } else {
            language.unwrap_or_default()
        };
        self.save();
        self.disc_act(
            Action {
                kind: "subtitle".into(),
                stream: n.max(0),
                on: n >= 0,
                ..Action::default()
            },
            false,
        );
    }

    pub(crate) fn disc_switch_angle(&mut self, n: i64) {
        if self.disc_locked("angle") {
            self.show_notice(tr("This disc doesn't allow changing the angle here."));
            return;
        }
        let a = Action {
            kind: "angle".into(),
            stream: n,
            position_sec: self.pb.position(),
            ..Action::default()
        };
        self.disc_act(a, false);
    }

    /// Show forced captions or not: the stream follows.
    pub(crate) fn disc_forced_changed(&mut self) {
        self.disc_subtitle_stream();
    }

    // ---------------------------------------------------------------- the viewer's own main feature

    fn remember_feature(&mut self, pick: DiscPick) {
        let Some(d) = self.disc.as_mut() else { return };
        if d.fingerprint.is_empty() || !pick.valid() {
            return;
        }
        disc_memory::save(&mut self.settings, &d.fingerprint, &pick);
        d.pick = pick.clone();
        self.save();
        self.pages.changed();
        let words = menus::say::main_now_plays(&pick.label);
        self.status(&words);
    }

    pub(crate) fn disc_make_main(&mut self) {
        let Some(d) = self.disc.as_ref().filter(|d| d.in_title()) else {
            return;
        };
        let ttn = d.ttn();
        let (id, label) = menus::say::title_as_feature_label(&d.guide, ttn);
        self.remember_feature(DiscPick::new(&id, ttn, &label));
    }

    pub(crate) fn disc_forget_main(&mut self) {
        let Some(d) = self.disc.as_mut() else { return };
        if !d.pick.valid() {
            return;
        }
        disc_memory::forget(&mut self.settings, &d.fingerprint);
        d.pick = DiscPick::default();
        self.save();
        self.pages.changed();
        self.status(menus::say::main_plays_engines_pick());
    }

    // ---------------------------------------------------------------- commands

    /// A disc's menu entry, chapter button or key.
    pub(crate) fn disc_command(&mut self, command: &Menu) {
        if self.disc.is_none() {
            return;
        }
        match command {
            Menu::PreviousChapter => self.disc_prev_chapter(),
            Menu::NextChapter => self.disc_next_chapter(),
            Menu::DiscRootMenu => self.disc_root_menu(),
            Menu::DiscTitleMenu => self.disc_title_menu(),
            Menu::DiscResume => self.disc_resume(),
            Menu::DiscGoOn => self.disc_go_on(),
            Menu::PlayMainFeature => self.disc_play_main(),
            Menu::WhyThis => {
                self.disc_refresh_guide();
                self.show_page(pages::PAGE_WHY);
            }
            Menu::DiscGuidePage => {
                self.disc_refresh_guide();
                self.show_page(pages::PAGE_DISC);
            }
            Menu::DiscHealthPage => {
                self.disc_refresh_guide();
                self.show_page(pages::PAGE_DIAGNOSIS);
            }
            Menu::MakeThisTheFeature => self.disc_make_main(),
            Menu::ForgetChosenFeature => self.disc_forget_main(),
            Menu::SkipClip => self.disc_skip(),
            Menu::PlayTitle(n) => self.disc_play_title(i64::from(*n), 0),
            Menu::ChooseGuide(id) => self.disc_choose(id),
            Menu::ChooseVersion {
                id,
                title,
                label,
                main,
            } => {
                self.disc_choose(id);
                // A version chosen is the film the viewer wants on this disc, until they choose the engine's pick
                // again or forget it.
                if *main {
                    self.disc_forget_main();
                } else {
                    self.remember_feature(DiscPick::new(id, *title, label));
                }
            }
            Menu::PlayChapter(i) => self.disc_play_chapter(*i),
            Menu::SwitchAngle(n) => self.disc_switch_angle(i64::from(*n)),
            _ => {}
        }
    }

    /// An action of the engine's disc pages.
    pub(crate) fn disc_page_command(&mut self, op: &str, item: &str) {
        match op {
            "app.disc.choose" => {
                // Choosing from the guide plays it, and the viewer is back at the film.
                self.disc_choose(item);
                self.leave_pages_for_film();
            }
            "app.disc.makeMain" => self.disc_make_main(),
            "app.disc.forget" => self.disc_forget_main(),
            _ => {}
        }
        self.pages.changed();
    }

    // ---------------------------------------------------------------- chapter pictures

    /// The pointer is over the seek bar at a place of the film (0 to 1), or has left it. True when the chapter
    /// under it changed.
    pub(crate) fn disc_hover_seek(&mut self, fraction: Option<f32>) -> bool {
        let before = self.hover_chapter.map(|c| c.0);
        let Some(d) = self.disc.as_ref() else {
            self.hover_chapter = None;
            return before.is_some();
        };
        let chapters = d.chapters();
        let duration = d.title_duration();
        self.hover_chapter = match fraction {
            Some(f) if d.in_title() && duration > 0.0 && !chapters.is_empty() => {
                let t = f64::from(f) * duration;
                Some((chapters.iter().rposition(|c| *c <= t).unwrap_or(0), f))
            }
            _ => None,
        };
        if let Some((chapter, _)) = self.hover_chapter {
            self.thumbs.want = Some((i64::from(d.ttn()), chapter as i64 + 1));
        }
        before != self.hover_chapter.map(|c| c.0)
    }

    /// The chapter picture and its name over the seek bar, while the pointer is on a chapter.
    pub(crate) fn disc_hover_scene(&mut self, ui: &mut Ui<'_>, scene: &mut Scene) {
        let Some((chapter, at_fraction)) = self.hover_chapter else {
            return;
        };
        let Some(d) = self.disc.as_ref() else { return };
        let at = d.chapters().get(chapter).copied().unwrap_or(0.0);
        let label = say!(
            "Scene {chapter}, {format_time}",
            chapter = chapter + 1,
            format_time = wmp_core::video::format_time(at)
        );
        let key = (i64::from(d.ttn()), chapter as i64 + 1);
        self.preview_box(ui, scene, at_fraction, key, &label);
    }

    /// Words over the time line at a place of it, with the picture that was made for it when there is one.
    pub(crate) fn preview_box(
        &self,
        ui: &mut Ui<'_>,
        scene: &mut Scene,
        at_fraction: f32,
        key: crate::thumbs::Key,
        label: &str,
    ) {
        let track = scene
            .node(NodeId::of("seek"))
            .map_or_else(|| chrome::seek_track(scene.size), |n| n.rect);
        let width = 170.0;
        let thumb = self.thumbs.get(key).map(|t| (t.width, t.height));
        let h = thumb.map_or(0.0, |(w, h)| (width - 10.0) * h as f32 / w.max(1) as f32);
        let x = (track.x + track.w * at_fraction - width / 2.0)
            .clamp(4.0, (scene.size.0 - width - 4.0).max(4.0));
        let box_h = h + 36.0;
        let rect = Rect::new(x, track.y - box_h - 6.0, width, box_h);
        chrome::nobody(
            scene,
            rect,
            None,
            Paint::Box {
                fill: Fill::Solid(Rgba([0, 0, 0, 210])),
                radius: 6.0,
                border: None,
            },
        );
        if thumb.is_some() {
            let url = format!("disc:thumb:{}:{}", key.0, key.1);
            chrome::nobody(
                scene,
                Rect::new(rect.x + 5.0, rect.y + 5.0, width - 10.0, h),
                None,
                Paint::Image {
                    url,
                    fill: false,
                    radius: 3.0,
                    placeholder: Rgba::TRANSPARENT,
                },
            );
        }
        chrome::line(
            ui,
            scene,
            None,
            Rect::new(rect.x, rect.bottom() - 26.0, width, 22.0),
            label,
            chrome::style(13.0, Rgba([255, 255, 255, 255])).centered(),
        );
        let n = scene.push("chapter-picture", rect, None, Paint::None);
        n.access = Some(Access::new(Role::Text, label));
    }

    // ---------------------------------------------------------------- drawing

    /// What a disc adds to the picture: the menu's pictures, its buttons, the Java applications, and subtitles it
    /// keeps outside the stream. `shape` is where the picture is.
    pub(crate) fn disc_scene(&mut self, ui: &mut Ui<'_>, scene: &mut Scene, shape: Rect) {
        let Some(d) = self.disc.as_ref() else { return };
        let whole = |scene: &mut Scene, url: String| {
            chrome::nobody(
                scene,
                shape,
                None,
                Paint::Image {
                    url,
                    fill: false,
                    radius: 0.0,
                    placeholder: Rgba::TRANSPARENT,
                },
            );
        };
        let have = |url: &String| self.pictures.contains(url);
        let menu_on = d.now == "menu" || (d.has_popup() && d.popup_open);
        if menu_on && let Some(menu) = d.menu.as_ref() {
            let effect_url = d
                .effect
                .map(|i| art_url(d.art_key, "effect", i as i64, 0))
                .filter(have);
            if let Some(url) = effect_url {
                whole(scene, url);
            } else if menu.has_overlay {
                let url = art_url(d.art_key, "overlay", 0, 0);
                if have(&url) {
                    whole(scene, url);
                }
            }
            if d.in_menu() {
                let count = menu.buttons.len();
                let (sx, sy) = (
                    shape.w / menu.width.max(1) as f32,
                    shape.h / menu.height.max(1) as f32,
                );
                for (i, b) in menu.buttons.iter().enumerate() {
                    if b.n == d.selected && b.lit {
                        let frame = if b.frames > 1 { d.hl_frame } else { 0 };
                        let mut url = art_url(d.art_key, "highlight", b.n, frame);
                        if !have(&url) {
                            url = art_url(d.art_key, "highlight", b.n, 0);
                        }
                        if have(&url) {
                            whole(scene, url);
                        }
                    }
                    let rect = Rect::new(
                        shape.x + b.x1 as f32 * sx,
                        shape.y + b.y1 as f32 * sy,
                        ((b.x2 - b.x1) as f32 * sx).max(4.0),
                        ((b.y2 - b.y1) as f32 * sy).max(4.0),
                    );
                    if b.n == d.selected && !b.lit {
                        // A button the disc gives no highlight picture for still shows where it is.
                        chrome::nobody(
                            scene,
                            rect,
                            None,
                            Paint::Box {
                                fill: Fill::Solid(Rgba::TRANSPARENT),
                                radius: 2.0,
                                border: Some((3.0, ui.theme.focus)),
                            },
                        );
                    }
                    let name = menus::say::menu_option(i + 1, count);
                    let act = Some(chrome::command("disc-press", b.n.to_string()));
                    chrome::control(
                        ui,
                        scene,
                        &format!("disc-button-{}", b.n),
                        rect,
                        None,
                        Access::new(Role::Button, name),
                        act,
                        20 + i as u32,
                        "disc",
                        2.0,
                    );
                }
                scene.default_focus = Some(NodeId::of(&format!("disc-button-{}", d.selected)));
            }
        }
        // The Java applications' picture.
        if let Some(url) = d.bdj_url.clone().filter(|_| d.bdj_view.is_some()) {
            whole(scene, url);
        }
        // Where the applications take a pointer, the picture is a grid of cells that each say where they are.
        if d.bdj_view.as_ref().is_some_and(|v| v.pointer) {
            let (w, h) = (shape.w / POINTER_COLS as f32, shape.h / POINTER_ROWS as f32);
            for row in 0..POINTER_ROWS {
                for col in 0..POINTER_COLS {
                    let (x, y) = pointer_cell(col, row);
                    let cell = Rect::new(
                        shape.x + w * col as f32,
                        shape.y + h * row as f32,
                        w + 0.5,
                        h + 0.5,
                    );
                    scene
                        .push(
                            &format!("disc-pointer-{col}-{row}"),
                            cell,
                            None,
                            Paint::None,
                        )
                        .action = Some(chrome::command("disc-pointer", format!("{x},{y}")));
                }
            }
        }
        // Subtitles the engine keeps outside the stream.
        if d.in_title() {
            let t = self.pb.position();
            let off = d.title.as_ref().is_none_or(|t| t.sub_n < 0);
            let forced_ok = self.settings.forced_subs;
            let mut slot = 0;
            for e in &d.external {
                if e.start > t || e.end <= t || (off && !(e.forced && forced_ok)) {
                    continue;
                }
                if let Some(url) = &e.picture {
                    let at = Rect::new(
                        shape.x + e.rect[0] * shape.w,
                        shape.y + e.rect[1] * shape.h,
                        e.rect[2] * shape.w,
                        e.rect[3] * shape.h,
                    );
                    chrome::nobody(
                        scene,
                        at,
                        None,
                        Paint::Image {
                            url: url.clone(),
                            fill: false,
                            radius: 0.0,
                            placeholder: Rgba::TRANSPARENT,
                        },
                    );
                } else if !e.text.is_empty() {
                    chrome::styled_subtitle(ui, scene, &e.text, shape, slot, &e.look);
                    slot += 1;
                }
            }
        }
    }

    /// A button of the menu under the pointer, by the scene node it is.
    pub(crate) fn disc_button_at(&self, id: NodeId) -> Option<i64> {
        let d = self.disc.as_ref()?;
        d.menu
            .as_ref()?
            .buttons
            .iter()
            .find(|b| NodeId::of(&format!("disc-button-{}", b.n)) == id)
            .map(|b| b.n)
    }
}
