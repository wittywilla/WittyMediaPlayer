//! The window: one [`witty_shell::App`] with four screens. `Pages` is an SDUI page from the engine (start, settings,
//! look, credits…), `Playing` is the film with its control bar, subtitles and notices, `Visualizer` is music with its
//! effects, and `Cd` is the audio CD screen (a later phase). Over any of them: the menu bar (drawn in the scene, the
//! same on every platform), a drop-down when a menu is open, and the message box.
//!
//! Idle costs nothing: a scene is asked for only when something changed, a frame of the film only redraws, and the
//! one timer ([`App::alarm`]) is set only while something is due: the clock while playing (once a second),
//! a notice going away, the controls hiding in full screen, or the visualizer's next picture.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wmp_core::say;

use witty_page::Space;
use witty_paint::{Handles, Pictures, Pixels, Video, Views};
use witty_scene::{Access, Action, Direction, NodeId, Paint, Rect, Rgba, Role, Scene};
use witty_shell::{
    App, Ask, Button, Event, Geometry, Key as Pressed, NamedKey, Options, Viewport, Waker,
};
use witty_text::Text;
use wmp_core::keys::{self, Context, Focus, Key, Mods, Screen as KeyScreen, VisualizerKey};
use wmp_core::kinds;
use wmp_core::menus::{self, Command as Menu, Cycle, MenuState};
use wmp_core::options::DELAY_STEP;
use wmp_core::settings::{Place, Settings, WindowGeometry};
use wmp_core::theme::Themes;
use wmp_core::trouble::{Trouble, said};
use wmp_core::words::{self, tr};
use wmp_engine::drives::Drive;
use wmp_engine::helper::Engine;
use wmp_engine::pages::{PAGE_SETTINGS, SETTINGS_SEARCH};
use wmp_media::{AudioOutput, Event as Media, NullSink};
use wmp_visual::Visualizer;

use crate::cd::CdScreen;
use crate::chrome::{
    self, APP_MENU_CLOSE, APP_MESSAGE_OK, APP_OPEN_CANCEL, BarView, CONTROLS_H, MENU_H, Part, Ui,
    Zoom,
};
use crate::desktop::Desktop;
use crate::disc::Disc;
use crate::letters::Letters;
use crate::look::Look;
use crate::moving::Held;
use crate::music::Album;
use crate::pages::{Command, Pages, page_of};
use crate::playback::Playback;
use crate::remote::Remote;
use crate::sheets::{Dialog, Sure, Visuals};
use crate::thumbs::Thumbs;
use crate::troubles::Sound;
use crate::work::{self, Done, Opened, Work};
use crate::{dialogs, iconpic, keys as shell_keys};

/// What is on the screen under the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// An SDUI page from the engine.
    Pages,
    /// A file (or a disc) playing.
    Playing,
    /// The audio CD screen: the `cd` page, with the disc's tracks playing through the player.
    Cd,
    /// Music, with the visualizer's picture.
    Visualizer,
}

/// A message over everything.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub title: String,
    pub body: String,
}

/// Everything a window is made of, so a test can make one with no sound and no drives.
pub struct Parts {
    pub waker: Waker,
    pub audio: Arc<AudioOutput>,
    /// Opens the sound device, for looking again when there was none.
    pub sound: Option<Sound>,
    pub engine: Engine,
    pub settings: Settings,
    /// Where the settings are kept. `None` keeps them in memory only.
    pub settings_path: Option<PathBuf>,
    pub themes: Themes,
    /// The updater program, or `None` when there isn't one (`work::find_updater` looks for it).
    pub updater: Option<PathBuf>,
}

/// The window's icon, in the program as the .exe's is: for the shell's window-icon call, when it has one.
#[allow(dead_code)]
pub const ICON_PNG: &[u8] = include_bytes!("../../../resources/icon-256.png");
#[allow(dead_code)]
pub const ICON_SVG: &str = include_str!("../../../resources/icon.svg");

/// What the window is called before anything plays.
const APP_TITLE: &str = "WittyMediaPlayer";

/// How the window opens: the player takes every key, and the window is where and as big as it was left.
pub fn window_options(settings: &Settings) -> Options {
    Options {
        own_keys: true,
        size: settings.window.map(|w| (w.width as f32, w.height as f32)),
        position: settings.window.map(|w| (w.x, w.y)),
        fullscreen: settings.window.is_some_and(|w| w.fullscreen),
        own_frame: false,
    }
}

/// The nodes the arrows are kept on.
const PICTURE: &str = "video";
const SEEK: &str = "seek";
const VOLUME: &str = "volume";

const TICK: Duration = Duration::from_millis(250);
const NOTICE_FOR: Duration = Duration::from_millis(2800);
const CONTROLS_STAY: Duration = Duration::from_secs(3);
/// Opening something that takes longer than this is said over the window, with a way out.
const SHOW_OPENING: Duration = Duration::from_millis(400);
/// The pointer rests on a button this long before what it does is said beside it.
const TIP_AFTER: Duration = Duration::from_millis(600);
/// The list of drives is looked at again when somebody comes back to the start page and it is older than this.
const DRIVES_OLD: Duration = Duration::from_secs(5);
/// Two presses on the picture this close together are full screen.
const TWICE: Duration = Duration::from_millis(400);

/// What is being opened, on a thread of its own.
struct Opening {
    path: String,
    stopper: wmp_engine::helper::Stopper,
    /// It has taken long enough to be said over the window.
    shown: bool,
    show_at: Instant,
}

pub struct Player {
    pub(crate) settings: Settings,
    pub(crate) settings_path: Option<PathBuf>,
    pub(crate) look: Look,
    /// The CD screen's classic look, once it has been asked for.
    pub(crate) classic_look: Option<Look>,
    pub(crate) pictures: Pictures,
    pub(crate) engine: Engine,
    opening: Option<Opening>,
    /// How many times something was opened: which answer is the one waited for.
    openings: u64,
    pub(crate) pages: Pages,
    pub(crate) pb: Playback,
    pub(crate) waker: Waker,
    pub(crate) disc: Option<Disc>,
    pub(crate) thumbs: Thumbs,
    /// The chapter under the pointer on the seek bar, and where along it.
    pub(crate) hover_chapter: Option<(usize, f32)>,
    /// Pages opened over the film: how many pages are behind the first, and whether the film was playing.
    pub(crate) resume: Option<(usize, bool)>,
    pub(crate) focus_want: Option<NodeId>,
    pub(crate) art_fetched: usize,
    pub(crate) java_found: bool,
    /// The Java for them. Empty is the one that comes with the player; only a test names another.
    pub(crate) java_folder: String,
    /// The choice about them the engines were last told of.
    pub(crate) java_told: String,
    pub(crate) screen: Screen,
    pub(crate) cd: Option<CdScreen>,
    pub(crate) cd_generation: u64,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) remote: Option<Remote>,
    pub(crate) work: Work,
    pub(crate) updater: Option<PathBuf>,
    pub(crate) checking: bool,
    pub(crate) viewport: Option<Viewport>,
    menu_open: Option<usize>,
    /// The optical drives as last listed: what the menu, the start page and the image dialog show.
    pub(crate) drives: Vec<Drive>,
    /// A thread is listing the drives.
    pub(crate) listing: bool,
    /// The drives were asked for again during a listing.
    list_again: bool,
    message: Option<Message>,
    status: String,
    pub(crate) notice: Option<(String, Instant)>,
    /// Said to people who can't see the screen, at the next chance.
    say: Vec<String>,
    fullscreen: bool,
    /// What the shell is to be asked: set by [`Player::set_fullscreen`], read by `flush`.
    fullscreen_asked: Option<bool>,
    controls_until: Option<Instant>,
    pub(crate) tick_at: Option<Instant>,
    pub(crate) focused: Option<NodeId>,
    /// On the CD screen, what the focus is on as far as keys care, and the track when it is on one.
    pub(crate) cd_focus: (Focus, Option<String>),
    pub(crate) viz: Option<Visualizer>,
    pub(crate) viz_due: Option<Instant>,
    /// The graphics card the window draws with, once the visualizer has been drawn on it.
    pub(crate) gpu: Option<Handles>,
    /// That card can't draw the effects.
    pub(crate) viz_card_failed: bool,
    /// The visualizer moved between the card and the processor, which the scene has to follow.
    pub(crate) viz_swapped: bool,
    /// This many files are being dragged over the window.
    pub(crate) dragged: Option<usize>,
    /// Nothing of the window can be seen: it plays on, and draws nothing.
    hidden: bool,
    /// The open-source credits, while they are open.
    pub(crate) credits: Option<Box<crate::credits::Open>>,
    /// Letters on the screen, for a field.
    pub(crate) letters: Option<Letters>,
    /// What a press on what has focus does, and where focus starts, in the scene on the screen.
    focus_act: Option<Action>,
    focus_start: Option<NodeId>,
    pub(crate) title: String,
    /// The title the shell was last given.
    title_sent: String,
    /// The title bar's colours the shell was told last; none before the first time.
    pub(crate) title_look: Option<(bool, [Rgba; 3])>,
    /// The scene on the screen has the film's picture in it.
    picture_known: bool,
    pub(crate) desktop: Desktop,
    /// The window is the small one in a corner, and whether it was full screen before.
    pub(crate) small: bool,
    pub(crate) small_asked: Option<bool>,
    pub(crate) full_before: bool,
    /// The window was told to stay over the others.
    pub(crate) on_top_is: bool,
    /// When the place in what plays is written down next.
    pub(crate) keep_at: Option<Instant>,
    /// Where the open disc was left.
    pub(crate) disc_left: Option<Place>,
    /// Where the pointer is on a file's time line, and where it holds it, from 0 to 1.
    pub(crate) hover_at: Option<f32>,
    pub(crate) dragging: Option<f32>,
    /// Where the time line and the volume are.
    pub(crate) sliders: [Option<Rect>; 2],
    /// A page to open in the browser.
    pub(crate) link: Option<String>,
    /// The picture was pressed then: a second press soon after is full screen.
    picture_pressed: Option<Instant>,
    /// The small window is being moved or made larger, and whether it has its picture's shape yet.
    pub(crate) held: Option<Held>,
    pub(crate) small_fits: bool,
    /// The window is laid out for a language read from the right.
    pub(crate) rtl: bool,
    pub(crate) sound: Option<Sound>,
    /// The queue goes on by itself, and has passed over this many files in a row that wouldn't play.
    pub(crate) going_on: Option<usize>,
    /// Where what is being opened starts, instead of where it was left.
    pub(crate) go_to: Option<f64>,
    /// The cover of the music that plays is among the pictures: its width by its height.
    pub(crate) cover: Option<f32>,
    pub(crate) album: Album,
    /// The viewer turned the visualizer off, so it doesn't come on by itself.
    pub(crate) visuals_off: bool,
    /// The question about flashing light is there because music began, not because V was pressed.
    pub(crate) by_itself: bool,
    /// The button under the pointer, and when what it does is said beside it.
    tip: Option<(NodeId, Instant)>,
    tip_shown: bool,
    /// When the drives were last listed.
    drives_at: Instant,
    /// The time the scene on the screen shows, in whole seconds.
    second_shown: i64,
}

impl Player {
    /// The program's own: the system's sound, the real drives, the viewer's settings. What it is started
    /// with comes from the shell, once there is a window.
    pub fn new(waker: Waker) -> Player {
        let mut silent = false;
        let audio = AudioOutput::device().unwrap_or_else(|why| {
            log::warn!("no sound device: {why}");
            silent = true;
            NullSink::new()
        });
        let mut player = Player::with(Parts {
            waker,
            audio,
            sound: Some(AudioOutput::device),
            engine: work::engine(),
            settings: Settings::load_default(),
            settings_path: Some(Settings::default_path()),
            themes: Themes::at_default_location(),
            updater: work::find_updater(),
        });
        if player.settings.check_modules {
            player.check_for_updates(false);
        }
        if silent {
            player.pages.no_sound = true;
            player.status(Trouble::NoSound.title());
        }
        if !player.settings.look_chosen {
            player.pages.first_run = true;
            player.pages.show(wmp_engine::pages::PAGE_LOOK);
        }
        player
    }

    pub fn with(parts: Parts) -> Player {
        let Parts {
            waker,
            audio,
            sound,
            engine,
            settings,
            settings_path,
            themes,
            updater,
        } = parts;
        words::speak(Some(&*settings.choices.words).filter(|w| !w.is_empty()));
        let look = Look::load(themes, &settings.theme, settings.flat_look);
        let pb = Playback::new(audio, waker.clone(), settings.volume, settings.muted);
        let opened_full = settings.window.is_some_and(|w| w.fullscreen);
        let mut player = Player {
            settings,
            settings_path,
            look,
            classic_look: None,
            pictures: Pictures::default(),
            engine,
            opening: None,
            openings: 0,
            pages: Pages::default(),
            pb,
            thumbs: Thumbs::new(waker.clone()),
            waker: waker.clone(),
            disc: None,
            hover_chapter: None,
            resume: None,
            focus_want: None,
            art_fetched: 0,
            java_found: false,
            java_folder: String::new(),
            java_told: String::new(),
            screen: Screen::Pages,
            cd: None,
            cd_generation: 0,
            dialog: None,
            remote: None,
            work: Work::new(waker.clone()),
            updater,
            checking: false,
            viewport: None,
            menu_open: None,
            drives: Vec::new(),
            listing: false,
            list_again: false,
            message: None,
            status: String::new(),
            notice: None,
            say: Vec::new(),
            fullscreen: opened_full,
            fullscreen_asked: None,
            controls_until: None,
            tick_at: None,
            focused: None,
            cd_focus: (Focus::Picture, None),
            viz: None,
            viz_due: None,
            gpu: None,
            viz_card_failed: false,
            viz_swapped: false,
            dragged: None,
            hidden: false,
            credits: None,
            letters: None,
            focus_act: None,
            focus_start: None,
            title: String::new(),
            title_sent: APP_TITLE.into(),
            title_look: None,
            picture_known: false,
            desktop: Desktop::new(waker),
            small: false,
            small_asked: None,
            full_before: false,
            on_top_is: false,
            keep_at: None,
            disc_left: None,
            hover_at: None,
            dragging: None,
            sliders: [None, None],
            link: None,
            picture_pressed: None,
            held: None,
            small_fits: false,
            rtl: words::right_to_left(),
            sound,
            going_on: None,
            go_to: None,
            cover: None,
            album: Album::default(),
            visuals_off: false,
            by_itself: false,
            tip: None,
            tip_shown: false,
            drives_at: Instant::now(),
            second_shown: -1,
        };
        player.pb.hardware = player.settings.choices.hardware;
        player.apply_level();
        player.apply_delays();
        player.refresh_drives();
        player.apply_java();
        player
    }

    // ---------------------------------------------------------------- what a test (or the title bar) reads
    // Some are read only by the tests until the shell can set a window title.

    #[allow(dead_code)]
    pub fn shown_message(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    #[allow(dead_code)]
    pub fn status_text(&self) -> &str {
        &self.status
    }

    #[allow(dead_code)]
    pub fn shown_notice(&self) -> &str {
        self.notice.as_ref().map_or("", |(words, _)| words)
    }

    #[allow(dead_code)]
    pub fn screen(&self) -> Screen {
        self.screen
    }

    #[allow(dead_code)]
    pub fn window_title(&self) -> &str {
        &self.title
    }

    #[allow(dead_code)]
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    #[allow(dead_code)]
    pub fn menu_is_open(&self) -> bool {
        self.menu_open.is_some()
    }

    #[allow(dead_code)]
    pub fn playback(&self) -> &Playback {
        &self.pb
    }

    // ---------------------------------------------------------------- saying things

    /// A line of status, shown and said.
    pub(crate) fn status(&mut self, words: &str) {
        self.status = words.to_string();
        if !words.is_empty() {
            self.say.push(words.to_string());
        }
    }

    /// A line over the picture for a moment, and said.
    pub(crate) fn show_notice(&mut self, words: &str) {
        self.notice_for(words, NOTICE_FOR);
    }

    pub(crate) fn notice_for(&mut self, words: &str, long: Duration) {
        self.notice = Some((words.to_string(), Instant::now() + long));
        self.status(words);
    }

    /// A message over everything, with OK.
    pub(crate) fn show_message(&mut self, title: &str, body: &str) {
        self.menu_open = None;
        self.message = Some(Message {
            title: title.into(),
            body: body.into(),
        });
        self.say.push(if title.is_empty() {
            body.to_string()
        } else {
            format!("{title}. {body}")
        });
    }

    /// Said to people who can't see the screen, without showing anything.
    pub(crate) fn say_aloud(&mut self, words: &str) {
        self.say.push(words.to_string());
    }

    pub(crate) fn menu_close(&mut self) {
        self.menu_open = None;
    }

    /// The window's size in pixels; nothing before it is first drawn.
    pub(crate) fn viewport_pixels(&self) -> (u32, u32) {
        self.viewport.map_or((0, 0), |v| {
            let px = |n: f32| (n * v.scale).round() as u32;
            (px(v.size.0), px(v.size.1))
        })
    }

    /// What makes the window easy on the viewer: what the system asks for, and what was chosen on top of it.
    pub(crate) fn comfort(&self) -> witty_shell::Comfort {
        let mut c = self
            .viewport
            .map_or(witty_shell::Comfort::USUAL, |v| v.comfort);
        let own = &self.settings.choices;
        c.text_scale = (c.text_scale * own.text_size as f32 / 100.0).min(witty_shell::MOST_TEXT);
        c.reduce_motion |= own.less_motion;
        c.high_contrast |= own.contrast;
        c
    }

    /// How much larger a part of the window is drawn, by the viewer's text size and the room there is.
    pub(crate) fn zoom(&self, part: Part) -> f32 {
        let size = self.viewport.map_or((1000.0, 700.0), |v| v.size);
        chrome::zoom_of(part, self.comfort().text_scale, size)
    }

    pub(crate) fn bar_zoom(&self) -> f32 {
        self.zoom(if self.small {
            Part::SmallBar
        } else {
            Part::Bars
        })
    }

    /// The colours of the window's own screens.
    pub(crate) fn scene_theme(&self) -> witty_scene::Theme {
        self.contrasted(self.look.scene.clone())
    }

    /// A theme with plain words and edges, when high contrast is asked for.
    pub(crate) fn contrasted(&self, mut theme: witty_scene::Theme) -> witty_scene::Theme {
        if self.comfort().high_contrast {
            theme.text_secondary = theme.text;
            theme.border = theme.text;
        }
        theme
    }

    /// The room a panel of this size lays a page out in, with the viewer's comfort settings.
    pub(crate) fn space_of(&self, size: (f32, f32)) -> Space {
        let c = self.comfort();
        Space {
            size,
            insets: witty_scene::Insets::default(),
            letters: 0,
            text_scale: c.text_scale,
            right_to_left: self.rtl,
            reduce_motion: c.reduce_motion,
            high_contrast: c.high_contrast,
            bold_text: c.bold_text,
            reduce_transparency: c.reduce_transparency,
        }
    }

    /// Hands what was said to the shell, and asks it for what the window wants.
    fn flush(&mut self, ask: &mut Ask) {
        if let Some(words) = self.say.pop() {
            ask.announce(words);
        }
        self.say.clear();
        // The small window is for what plays, and too small for a question.
        let watching = matches!(self.screen, Screen::Playing | Screen::Visualizer);
        if self.small && (!watching || self.message.is_some() || self.dialog.is_some()) {
            self.small_set(false);
        }
        if let Some(on) = self.fullscreen_asked.take() {
            ask.fullscreen(on);
        }
        if let Some(on) = self.small_asked.take() {
            ask.small_window(on);
            // The shell puts the window among the others as it comes back, so it goes over them after that, in `wake`.
            self.on_top_is = false;
            self.waker.wake();
        }
        if let Some(url) = self.link.take() {
            ask.open_link(url);
        }
        self.follow_queue();
        self.desktop_follow();
        let title = if self.title.is_empty() {
            APP_TITLE
        } else {
            &self.title
        };
        if self.title_sent != title {
            self.title_sent = title.to_string();
            ask.title(title);
        }
        let look = chrome::title_bar(&self.scene_theme(), &self.look.finish());
        if self.title_look != Some(look) {
            self.title_look = Some(look);
            ask.dark_window(look.0, look.1);
        }
        if let Some(id) = self.focus_want.take() {
            ask.focus(id);
        }
        ask.refresh();
    }

    pub(crate) fn save(&self) {
        if let Some(path) = &self.settings_path
            && let Err(why) = self.settings.save(path)
        {
            log::warn!("the settings couldn't be saved: {why}");
        }
    }

    // ---------------------------------------------------------------- opening

    /// Opens what the viewer chose: a file, a disc folder or image, a drive.
    pub fn open_path(&mut self, path: &str) {
        self.going_on = None;
        self.open_this(path);
    }

    /// The same for one of the queue, which may go on from it.
    pub(crate) fn open_this(&mut self, path: &str) {
        if self.cd_busy() {
            self.show_message("", wmp_core::cd::say::busy_opening());
            return;
        }
        if self.refuse_address(path) {
            return;
        }
        self.first_run_done();
        self.go_to = None;
        self.message = None;
        self.menu_open = None;
        self.credits = None;
        if self.settings.choices.remember
            && let Some(dir) = std::path::Path::new(path).parent()
        {
            self.settings.last_dir = dir.display().to_string();
        }
        self.keep_place();
        self.settings.queue.opened(path);
        self.time_forget();
        let prefs = self.disc_prefs();
        self.give_up_opening();
        self.cd_close();
        self.disc_close();
        self.pb.stop();
        if matches!(self.screen, Screen::Cd | Screen::Visualizer) {
            self.viz_off();
            self.screen = Screen::Playing;
        }
        if self.resume.take().is_some() {
            // The page over the film was about the disc that has just been let go.
            self.pages.home();
        }
        self.status(tr(menus::say::OPENING));
        // A drive can take a minute to spin up, and a network folder to answer. The engine does that on a thread of
        // its own; the window asks another one meanwhile.
        self.openings += 1;
        let number = self.openings;
        let spare = self.engine.spare();
        let mut engine = std::mem::replace(&mut self.engine, spare);
        let stopper = engine.stopper();
        let at = path.to_string();
        if !self.work.spawn("open", move || {
            let answer = engine.open(&at, &prefs);
            let folder = std::path::Path::new(&at);
            let files = (answer.is_err() && folder.is_dir() && !kinds::is_disc_folder(folder))
                .then(|| kinds::media_in(folder, &wmp_media::plays));
            Done::Opened(Box::new(Opened {
                number,
                engine,
                answer,
                files,
            }))
        }) {
            self.show_trouble(Trouble::Other, path, "");
            return;
        }
        self.opening = Some(Opening {
            path: path.to_string(),
            stopper,
            shown: false,
            show_at: Instant::now() + SHOW_OPENING,
        });
    }

    /// The engine is back from opening what the viewer chose.
    fn opened(&mut self, opened: Opened) {
        let Opened {
            number,
            mut engine,
            answer,
            files,
        } = opened;
        let Some(opening) = self.opening.take_if(|_| number == self.openings) else {
            // The viewer chose something else, or nothing. Closing a disc can take a moment, so not here.
            let _ = std::thread::Builder::new()
                .name("open-close".into())
                .spawn(move || drop(engine));
            return;
        };
        engine.back_for(&self.engine);
        self.engine = engine;
        let path = opening.path.as_str();
        // A folder that is no disc is played file by file.
        match files {
            Some(files) if files.is_empty() => {
                return self.show_trouble(Trouble::EmptyFolder, path, "");
            }
            Some(files) => return self.play_these(&files),
            None => {}
        }
        match answer {
            Err(why) => self.wont_open(path, &why.code, &said(&why.code, &why.message)),
            Ok(reply) => match reply.json["kind"].as_str().unwrap_or_default() {
                "file" => self.play_file(path),
                "audiocd" => self.open_cd(path, &reply.json["cd"]),
                _ => self.open_disc(path, &reply.json),
            },
        }
    }

    /// Something is being opened.
    #[allow(dead_code)]
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// What is being opened takes long enough to be said over the window.
    pub(crate) fn opening_shown(&self) -> bool {
        self.opening.as_ref().is_some_and(|o| o.shown)
    }

    /// Stops waiting for what is being opened. `false` when nothing is.
    fn give_up_opening(&mut self) -> bool {
        let Some(opening) = self.opening.take() else {
            return false;
        };
        opening.stopper.stop();
        self.status("");
        true
    }

    /// The viewer won't wait any longer: the start page is back.
    fn cancel_opening(&mut self) -> bool {
        let was = self.give_up_opening();
        if was {
            self.go_home();
        }
        was
    }

    fn play_file(&mut self, path: &str) {
        let left = self.left_at(path);
        let start = self
            .go_to
            .take()
            .unwrap_or(left.as_ref().map_or(0.0, |p| p.at));
        // How late subtitles are is one file's own.
        self.settings.choices.subtitle_delay = 0;
        self.apply_delays();
        self.pb.open_file(path, start);
        self.screen = Screen::Playing;
        self.pages.home();
        self.resume = None;
        self.title = menus::say::window_title(&self.pb.name);
        let words = menus::say::playing_file(&self.pb.name);
        self.status(&words);
        if let Some(place) = left {
            let at = wmp_core::video::format_time(place.at);
            self.show_notice(&say!("Going on from {at}. 0 starts it over.", at));
        }
        self.tick_at = Some(Instant::now() + TICK);
        self.touch_controls();
    }

    /// Stops what plays and shows the start page.
    pub fn go_home(&mut self) {
        if self.cd_busy() {
            self.show_notice(wmp_core::cd::say::busy_opening());
            return;
        }
        self.keep_place();
        self.credits = None;
        self.give_up_opening();
        self.cd_close();
        self.disc_close();
        self.time_forget();
        self.cover_forget();
        self.sub_pictures_forget();
        self.pb.set_speed(1.0);
        self.engine.close();
        self.pb.stop();
        self.resume = None;
        self.viz_off();
        self.screen = Screen::Pages;
        self.pages.visualizer = false;
        self.pages.home();
        self.title.clear();
        self.tick_at = None;
        self.refresh_drives();
        self.leave_fullscreen();
    }

    pub(crate) fn set_window_title(&mut self, title: &str) {
        self.title = title.to_string();
    }

    pub(crate) fn drive_paths(&self) -> Vec<String> {
        self.drives.iter().map(|d| d.path.clone()).collect()
    }

    /// The position tick starts: the bar moves while something plays.
    pub(crate) fn start_tick(&mut self) {
        self.tick_at = Some(Instant::now() + TICK);
        self.touch_controls();
    }

    /// Back at the film from a page of the disc.
    pub(crate) fn leave_pages_for_film(&mut self) {
        if self.disc.is_none() && !self.pb.has_media {
            return;
        }
        self.credits = None;
        self.screen = Screen::Playing;
        self.pages.home();
        self.resume = None;
        self.pb.set_paused(false);
        self.start_tick();
    }

    /// The tracks the menus and keys work from: the disc's, or the file's.
    pub(crate) fn tracks(&self) -> menus::TrackState {
        self.disc_track_state()
            .unwrap_or_else(|| self.pb.track_state())
    }

    /// The control bar follows the player, and the disc.
    pub(crate) fn sync_bar(&mut self) {
        self.pb.sync_bar();
        if self.disc.is_some() {
            let tracks = self.tracks();
            let m = menus::track_menus(&tracks);
            self.pb
                .bar
                .set_has_tracks(m.has_audio_choice, m.has_subtitles);
            self.disc_sync_bar();
        } else {
            self.pb.bar.set_queued(self.queued());
            if let Some(at) = self.dragging {
                let length = self.pb.duration();
                self.pb.bar.set_position(f64::from(at) * length, length);
            }
        }
    }

    /// Lists the drives on a thread of its own ([`Done::Drives`]): a drive spinning up takes seconds. One listing
    /// runs at a time, and asking during one makes one more after it.
    pub(crate) fn refresh_drives(&mut self) {
        self.drives_at = Instant::now();
        if self.listing {
            self.list_again = true;
            return;
        }
        let probe = self.engine.drive_probe();
        self.listing = self.work.spawn("drive-list", move || {
            Done::Drives(probe.list().unwrap_or_else(|why| {
                log::warn!("the drives couldn't be listed: {why}");
                Vec::new()
            }))
        });
    }

    fn drives_listed(&mut self, drives: Vec<Drive>) {
        self.listing = false;
        if std::mem::take(&mut self.list_again) {
            self.refresh_drives();
        }
        if drives != self.drives {
            self.drives = drives;
            // A disc opened before its drive was listed is in a drive all the same.
            if let Some(disc) = &mut self.disc {
                disc.drive |= self.drives.iter().any(|d| d.path == disc.path);
            }
            self.pages.changed();
        }
        self.image_drives_listed();
    }

    // ---------------------------------------------------------------- full screen and the visualizer

    pub fn set_fullscreen(&mut self, on: bool) {
        if self.small {
            // Out of the small window first, which is as it was before.
            return self.small_set(false);
        }
        if self.fullscreen == on {
            return;
        }
        self.fullscreen_asked = Some(on);
        self.fullscreen_is(on);
    }

    /// The window is full screen, or isn't.
    pub(crate) fn fullscreen_is(&mut self, on: bool) {
        self.fullscreen = on;
        self.pb.bar.set_fullscreen(on);
        self.touch_controls();
    }

    fn leave_fullscreen(&mut self) {
        self.set_fullscreen(false);
    }

    /// The controls are wanted: in full screen they hide again after a few seconds.
    pub(crate) fn touch_controls(&mut self) {
        let hides = self.fullscreen || self.small;
        self.controls_until = hides.then(|| Instant::now() + CONTROLS_STAY);
    }

    fn controls_shown(&self) -> bool {
        !(self.fullscreen || self.small)
            || self.dragging.is_some()
            || self.message.is_some()
            || self.menu_open.is_some()
            || self.pb.paused()
            || self.pb.ended
            || self.controls_until.is_some_and(|t| t > Instant::now())
    }

    fn menu_bar_shown(&self) -> bool {
        !((self.fullscreen || self.small)
            && matches!(self.screen, Screen::Playing | Screen::Visualizer))
            || self.menu_open.is_some()
    }

    pub(crate) fn viz_off(&mut self) {
        if let Some(viz) = &mut self.viz {
            viz.set_running(false);
        }
        self.viz_due = None;
    }

    /// The visualizer's picture is on screen: over the whole window, or on the CD screen.
    pub(crate) fn viz_showing(&self) -> bool {
        self.screen == Screen::Visualizer || (self.screen == Screen::Cd && self.cd_visuals_on())
    }

    /// V: the visuals over the whole window, or back from them. On the CD screen they come back to it.
    pub(crate) fn toggle_visualizer(&mut self) {
        if self.screen == Screen::Visualizer {
            self.screen = if self.cd.is_some() {
                Screen::Cd
            } else {
                Screen::Playing
            };
            if !self.viz_showing() {
                self.viz_off();
            }
            self.pb.bar.set_visualizer(false);
            self.pages.visualizer = false;
            self.visuals_off = true;
            return;
        }
        let on_cd = self.screen == Screen::Cd && self.cd.is_some();
        if !(on_cd
            || (self.screen == Screen::Playing && self.pb.has_media && self.pb.is_audio_only()))
        {
            self.show_notice(tr(menus::say::VISUALIZER_FOR_MUSIC));
            return;
        }
        self.visuals_off = false;
        self.by_itself = false;
        self.ask_flashing(Visuals::Window);
    }

    /// Visuals start only once the notice about flashing light has been read, which is asked once.
    pub(crate) fn ask_flashing(&mut self, then: Visuals) {
        if self.settings.flashing_notice_seen() {
            return self.visuals_start(then);
        }
        self.menu_open = None;
        self.say_aloud(&format!(
            "{}. {}",
            tr(crate::sheets::FLASHING_TITLE),
            tr(crate::sheets::FLASHING_BODY)
        ));
        self.dialog = Some(Dialog::Flashing(then));
    }

    pub(crate) fn visuals_start(&mut self, then: Visuals) {
        self.viz_run();
        match then {
            Visuals::Window => {
                self.screen = Screen::Visualizer;
                self.pb.bar.set_visualizer(true);
                self.pages.visualizer = true;
            }
            Visuals::CdScreen => self.cd_visuals_shown(),
        }
    }

    // ---------------------------------------------------------------- the menu bar

    fn menu_state(&self) -> MenuState {
        MenuState {
            tracks: self.tracks(),
            disc: self.disc_menu_state(),
            recent: self.settings.recent.clone(),
            drives: self
                .drives
                .iter()
                .map(|d| menus::Drive {
                    path: d.path.clone(),
                    name: d.name.clone(),
                    label: d.label.clone(),
                    media: d.media,
                    audio: d.audio,
                })
                .collect(),
            obey_locks: self.settings.obey_locks,
            forced_captions: self.settings.forced_subs,
            visualizer_showing: self.screen == Screen::Visualizer,
            file: self.file_plays().then(|| menus::FileState {
                speed: self.pb.speed(),
                chapters: self.pb.chapters.clone(),
                sound_delay: self.settings.choices.sound_delay,
                subtitle_delay: self.settings.choices.subtitle_delay,
                part: self.pb.part(),
            }),
            picture: self.pb.aspect().is_some(),
            steps: self.steps(),
            step: self.settings.choices.step,
            shape: self.settings.choices.shape.clone(),
            small: self.small,
            music: self.music_on(),
            on_top: self.settings.choices.on_top,
            disc_left: self.disc_left.as_ref().map(|p| (p.title, p.at)),
        }
    }

    /// What a menu entry's path (`menu.entry.entry…`) is, in the menus as they are now.
    fn menu_command(&self, path: &str) -> Option<Menu> {
        let menus = menus::menu_bar(&self.menu_state());
        let mut at = path.split('.').map(|n| n.parse::<usize>().ok());
        let menu = menus.get(at.next()??)?;
        let mut entries = &menu.entries;
        loop {
            let entry = entries.get(at.next()??)?;
            match entry {
                menus::Entry::Item(item) if item.enabled => return Some(item.command.clone()),
                menus::Entry::Submenu(sub) => entries = &sub.entries,
                _ => return None,
            }
        }
    }

    /// Carries out a menu entry (or a key that is one).
    pub fn run(&mut self, command: Menu) {
        match command {
            Menu::OpenFile => self.pick_file(),
            Menu::OpenFolder => self.pick_folder(),
            Menu::OpenDrive(path) | Menu::OpenRecent(path) => self.open_path(&path),
            Menu::ClearRecent => self.ask_first(Sure::History),
            Menu::AddToQueue => self.queue_command("add", ""),
            Menu::ShowQueue => self.show_page(wmp_engine::pages::PAGE_QUEUE),
            Menu::ShowDetails => self.show_page(wmp_engine::pages::PAGE_DETAILS),
            Menu::Speed(speed) => self.speed_set(speed),
            Menu::FrameBack => self.frame_step(false),
            Menu::FrameForward => self.frame_step(true),
            Menu::RepeatFrom => self.part_from(),
            Menu::RepeatTo => self.part_to(),
            Menu::RepeatOff => self.part_off(),
            Menu::SoundBy(by) => self.delay_by(true, by),
            Menu::SubtitlesBy(by) => self.delay_by(false, by),
            Menu::AddSubtitles => {
                if let Some(path) = dialogs::subtitle_file(&self.settings.last_dir) {
                    self.drop_subtitles(&path);
                }
            }
            Menu::SubtitleLook => self.settings_find("section", wmp_core::options::SUBTITLES),
            Menu::KeepPicture => self.picture_keep(),
            Menu::Shape(id) => self.shape_set(&id),
            Menu::SmallWindow => self.small_set(!self.small),
            Menu::ToggleOnTop => self.on_top_toggle(),
            Menu::PreviousChapter => self.step_previous(),
            Menu::NextChapter => self.step_next(),
            Menu::PlayChapter(i) if self.disc.is_none() => self.chapter_play(i),
            Menu::MakeImage => {
                let source = self
                    .pb
                    .path
                    .clone()
                    .or_else(|| self.disc.as_ref().map(|d| d.path.clone()));
                self.open_image_dialog(source.as_deref());
            }
            Menu::Settings => self.show_page(wmp_engine::pages::PAGE_SETTINGS),
            Menu::Close => self.go_home(),
            // THE SPOT FOR QUIT: the menu has no `Ask`, so `act` and `key` end the program for it.
            Menu::Quit => {}
            Menu::TogglePlay => self.toggle_play(),
            Menu::SeekBack => self.step_by(-1.0),
            Menu::SeekForward => self.step_by(1.0),
            Menu::VolumeUp => self.volume_by(5),
            Menu::VolumeDown => self.volume_by(-5),
            Menu::SelectAudio(id) if self.disc.is_some() => self.disc_switch_audio(i64::from(id)),
            Menu::SelectSubtitle { id, .. } if self.disc.is_some() => {
                self.disc_switch_subtitle(i64::from(id))
            }
            Menu::SelectAudio(id) => self.pb.select_audio(id),
            Menu::SelectSubtitle { id, external } => self.pb.select_subtitle(id, external),
            Menu::ToggleObeyLocks => {
                self.settings.obey_locks = !self.settings.obey_locks;
                self.save();
            }
            Menu::ToggleForcedCaptions => {
                self.settings.forced_subs = !self.settings.forced_subs;
                self.save();
                self.disc_forced_changed();
            }
            Menu::ToggleFullscreen => self.set_fullscreen(!self.fullscreen),
            Menu::ToggleVisualizer => self.toggle_visualizer(),
            Menu::ShowLook => self.show_page(wmp_engine::pages::PAGE_LOOK),
            Menu::ShowRemote => self.show_remote(),
            Menu::ShowHelp => self.show_page(wmp_engine::pages::PAGE_HELP),
            Menu::ShowAlbum => self.show_page(wmp_engine::pages::PAGE_ALBUM),
            Menu::ShowAbout => self.show_page(wmp_engine::pages::PAGE_CREDITS),
            // Disc menus, chapters, titles and angles: the disc phase.
            Menu::DiscGoOn
            | Menu::DiscRootMenu
            | Menu::DiscTitleMenu
            | Menu::DiscResume
            | Menu::PlayMainFeature
            | Menu::WhyThis
            | Menu::DiscGuidePage
            | Menu::DiscHealthPage
            | Menu::MakeThisTheFeature
            | Menu::ForgetChosenFeature
            | Menu::SkipClip
            | Menu::PlayTitle(_)
            | Menu::ChooseGuide(_)
            | Menu::ChooseVersion { .. }
            | Menu::PlayChapter(_)
            | Menu::SwitchAngle(_) => self.disc_command(&command),
        }
    }

    pub(crate) fn show_page(&mut self, id: &str) {
        self.menu_open = None;
        self.credits = None;
        let from_film =
            self.screen == Screen::Playing && (self.pb.has_media || self.disc.is_some());
        if self.screen != Screen::Pages {
            // Going to a page leaves the film: a page over it pauses it, and Back brings it back. Music plays on.
            let music = self.music_on();
            let from_film = from_film || (music && self.screen == Screen::Visualizer);
            self.resume = from_film.then(|| (0, self.pb.playing() && !music));
            if !music {
                self.pb.set_paused(true);
            }
        }
        self.screen = Screen::Pages;
        self.viz_off();
        self.pb.bar.set_visualizer(false);
        self.pages.visualizer = false;
        self.keep_place();
        self.pages.show(id);
        if let Some(r) = self.resume.as_mut()
            && r.0 == 0
        {
            r.0 = self.pages.depth();
        }
    }

    fn pick_file(&mut self) {
        if let Some(path) = dialogs::open_file(&self.settings.last_dir) {
            self.open_path(&path.display().to_string());
        }
    }

    fn pick_folder(&mut self) {
        if let Some(path) = dialogs::open_folder(&self.settings.last_dir) {
            self.open_path(&path.display().to_string());
        }
    }

    // ---------------------------------------------------------------- playback commands

    pub fn toggle_play(&mut self) {
        if !self.pb.has_media {
            return;
        }
        if self.disc_locked("pause") && !self.pb.paused() {
            self.show_notice(tr("This disc doesn't allow pausing here."));
            return;
        }
        let words = self.pb.toggle_pause();
        self.keep_place();
        self.sync_bar();
        self.show_notice(words);
        self.pages.changed();
        self.tick_at = self.pb.playing().then(|| Instant::now() + TICK);
    }

    /// Back or forward by the viewer's step.
    fn step_by(&mut self, way: f64) {
        self.seek_by(way.signum() * self.settings.choices.step as f64);
    }

    pub(crate) fn seek_by(&mut self, delta: f64) {
        if self.disc.is_some() {
            self.disc_seek_by(delta);
        } else if self.pb.has_media {
            self.pb.seek_by(delta);
            self.sync_bar();
        }
    }

    fn volume_by(&mut self, delta: i32) {
        let to = self.pb.volume + delta;
        self.set_volume(to);
    }

    fn set_volume(&mut self, percent: i32) {
        self.pb.set_volume(percent);
        self.settings.set_volume(self.pb.volume);
        self.settings.muted = self.pb.muted;
        self.save();
        let words = say!("Volume {volume}%", volume = self.pb.volume);
        self.show_notice(&words);
    }

    pub(crate) fn toggle_mute(&mut self) {
        let on = !self.pb.muted;
        self.pb.set_muted(on);
        self.settings.muted = on;
        self.save();
        self.show_notice(if on { tr("Muted") } else { tr("Sound on") });
    }

    /// A: the next audio track.
    pub fn cycle_audio(&mut self) {
        let state = self.tracks();
        let menus = menus::track_menus(&state);
        match menus::cycle_audio(&menus, &state) {
            Cycle::Nothing => {}
            Cycle::Locked(why) => self.show_notice(&why),
            Cycle::Audio { id, notice } => {
                self.run(Menu::SelectAudio(id));
                self.show_notice(&notice);
            }
            Cycle::Subtitle { .. } => {}
        }
    }

    /// S: the next subtitle track, then off.
    pub fn cycle_subtitle(&mut self) {
        let state = self.tracks();
        let menus = menus::track_menus(&state);
        match menus::cycle_subtitle(&menus, &state) {
            Cycle::Nothing => {}
            Cycle::Locked(why) => self.show_notice(&why),
            Cycle::Subtitle {
                id,
                external,
                notice,
            } => {
                self.run(Menu::SelectSubtitle { id, external });
                self.show_notice(&notice);
            }
            Cycle::Audio { .. } => {}
        }
    }

    // ---------------------------------------------------------------- settings and the look

    fn choose_theme(&mut self, id: &str) {
        self.look.choose(id);
        self.settings.theme = self.look.theme.id.clone();
        self.settings.look_chosen = true;
        self.save();
    }

    /// What a press on one of the engine's pages asks for.
    pub fn page_command(&mut self, command: Command) {
        match command {
            Command::OpenFile => self.pick_file(),
            Command::OpenFolder => self.pick_folder(),
            Command::Open(path) => self.open_path(&path),
            Command::MakeImage(path) => self.open_image_dialog(Some(&path)),
            Command::ClearRecent => self.ask_first(Sure::History),
            Command::RecentRemove(path) => {
                self.settings.forget(&path);
                self.save();
            }
            Command::Queue { what, item } => self.queue_command(&what, &item),
            Command::UpdateOpen => self.update_open(),
            command @ (Command::Set { .. }
            | Command::Reset(_)
            | Command::Export
            | Command::Import
            | Command::PicturesFolder
            | Command::KeyChange(_)
            | Command::FilesSystem) => self.settings_command(command),
            Command::Forget => self.disc_forget_main(),
            Command::Find { what, item } => self.settings_find(&what, &item),
            Command::ModulesCheck => self.check_for_updates(true),
            Command::ThemeSet(id) => self.choose_theme(&id),
            Command::ThemeImport => {
                if let Some(zip) = dialogs::theme_zip(&self.settings.last_dir) {
                    let result = self.look.themes().clone().import_zip(&zip);
                    if result.ok {
                        let notes = if result.notes.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", result.notes.join(" "))
                        };
                        self.pages.theme_note = say!(
                            "{name} is imported and in use.{notes}",
                            name = result.name,
                            notes
                        );
                        self.choose_theme(&result.id);
                    } else {
                        self.pages.theme_note =
                            say!("That theme wasn't imported. {error}", error = result.error);
                    }
                }
            }
            Command::ThemeRemove(id) => {
                let in_use = self.look.theme.id == id;
                if self.look.themes().remove_imported(&id) {
                    self.pages.theme_note = "Removed.".into();
                    if in_use {
                        self.choose_theme("default");
                    }
                }
            }
            Command::FinishSet { flat } => {
                self.look.set_flat(flat);
                self.settings.flat_look = flat;
                self.save();
            }
            Command::Credits => self.credits_open(),
            Command::Calm(on) => self.set_calm(on),
            Command::FirstRunDone => {
                self.first_run_done();
                self.pages.home();
            }
            Command::FirstRunNext => self.first_run_next(),
            Command::SoundHelp => self.sound_help(),
            Command::SoundAgain => self.sound_again(),
            Command::Now(what) => self.now_command(&what),
            Command::Album { what, item } => self.album_command(&what, &item),
            Command::Disc { op, item, .. } => self.disc_page_command(&op, &item),
            Command::Cd { op, item, params } => self.cd_command(&op, &item, &params),
            Command::Remote { op, item, params } => self.remote_command(&op, &item, &params),
        }
        self.pages.changed();
    }

    // ---------------------------------------------------------------- keys

    pub(crate) fn key_context(&self) -> Context {
        let on_pages = self.screen == Screen::Pages;
        let cd = self.cd.is_some() && matches!(self.screen, Screen::Cd | Screen::Visualizer);
        Context {
            screen: if cd { KeyScreen::Cd } else { KeyScreen::Player },
            cd_stream_open: self.cd.as_ref().is_some_and(|c| c.streaming),
            cd_effects_showing: cd && self.viz_showing(),
            cd_effects_focused: self.screen == Screen::Cd
                && self.focused == Some(NodeId::of("cd-visual")),
            cd_visual_full: cd && self.screen == Screen::Visualizer,
            focus: if self.message.is_some() || self.opening_shown() || self.dialog.is_some() {
                Focus::Message
            } else if on_pages {
                Focus::StartPage
            } else if self.screen == Screen::Cd {
                self.cd_focus.0
            } else {
                self.playing_focus()
            },
            fullscreen: self.fullscreen,
            disc_active: self.disc.is_some(),
            // The keys of a disc's Java applications are theirs, as a menu's are the menu's.
            in_menu: self.disc_in_menu() || self.disc_java_on(),
            popup_open: self.disc_popup_open(),
            message_visible: self.message.is_some() || self.opening_shown(),
            has_media: self.pb.has_media,
            steps: self.steps(),
            duration_known: self.pb.duration() > 0.0,
            visualizer_showing: self.screen == Screen::Visualizer,
            visualizer_focused: self.screen == Screen::Visualizer
                && self.playing_focus() == Focus::Picture,
        }
    }

    /// What has the focus while something plays, as far as keys care.
    fn playing_focus(&self) -> Focus {
        if let Some(id) = self.focused.filter(|_| self.controls_shown()) {
            if [SEEK, VOLUME].map(NodeId::of).contains(&id) {
                return Focus::Slider;
            }
            if chrome::is_control(id) {
                return Focus::Button;
            }
        }
        if self.disc_in_menu() {
            Focus::DiscButton
        } else {
            Focus::Picture
        }
    }

    /// Something is over the screen that has the keys.
    pub(crate) fn covered(&self) -> bool {
        self.message.is_some()
            || self.opening_shown()
            || self.dialog.is_some()
            || self.menu_open.is_some()
            || self.remote.is_some()
            || self.credits.is_some()
    }

    /// The seek bar's and the volume's own keys, and what a screen reader sets them to. `false` for anything else.
    fn slider_event(&mut self, event: &Event, ask: &mut Ask) -> bool {
        let id = match event {
            Event::SetValue(id, _) => Some(*id),
            _ => self.focused,
        };
        let seek = id == Some(NodeId::of(SEEK));
        if self.covered() || !(seek || id == Some(NodeId::of(VOLUME))) {
            return false;
        }
        let key = match event {
            Event::Left => Key::Left,
            Event::Right => Key::Right,
            Event::Key {
                key: Pressed::Named(NamedKey::Home),
                ..
            } => Key::Home,
            Event::Key {
                key: Pressed::Named(NamedKey::End),
                ..
            } => Key::End,
            Event::SetValue(..) => Key::Other,
            _ => return false,
        };
        self.touch_controls();
        if !seek {
            let to = match (event, key) {
                (Event::SetValue(_, to), _) => to.round() as i32,
                (_, Key::Left) => keys::stepped_volume(self.pb.volume, -5),
                (_, Key::Right) => keys::stepped_volume(self.pb.volume, 5),
                (_, Key::Home) => 0,
                _ => 100,
            };
            self.set_volume(to);
            return true;
        }
        let (now, length) = match self.cd_place().filter(|_| self.screen == Screen::Cd) {
            Some(place) => place,
            None => (self.pb.position(), self.seek_length()),
        };
        let to = match event {
            Event::SetValue(_, to) => Some(*to),
            _ => keys::seek_bar_key(key, now, length),
        };
        if let Some(to) = to.filter(|_| length > 0.0) {
            self.own_command(SEEK, &(to / length).clamp(0.0, 1.0).to_string(), ask);
        }
        true
    }

    /// How long what the seek bar is of lasts.
    pub(crate) fn seek_length(&self) -> f64 {
        self.disc
            .as_ref()
            .map_or_else(|| self.pb.duration(), Disc::title_duration)
    }

    /// The menu beside the open one.
    fn menu_beside(&mut self, right: bool, ask: &mut Ask) {
        let Some(open) = self.menu_open else { return };
        let menus = menus::menu_bar(&self.menu_state());
        let count = menus.len();
        let by = if right { 1 } else { count - 1 };
        let next = (1..count)
            .map(|n| (open + n * by) % count)
            .find(|i| menus[*i].enabled);
        if let Some(i) = next {
            self.own_command("menu", &i.to_string(), ask);
        }
    }

    /// The buttons of a game controller that aren't keys. `None` leaves one to the keys, or the shell.
    fn controller(&mut self, button: Button, ask: &mut Ask) -> Option<bool> {
        let playing = matches!(self.screen, Screen::Playing | Screen::Visualizer);
        let open = !self.covered();
        match button {
            // The top one: letters for a field, the disc's menu, or the next subtitles.
            Button::Search if self.letters_open() => {}
            Button::Search if open && playing && self.disc.is_some() => self.disc_toggle_popup(),
            Button::Search if open && self.screen == Screen::Playing && self.pb.has_media => {
                self.cycle_subtitle()
            }
            // The left one: from the picture to the controls, to the menus, and back.
            Button::Options if open && self.screen != Screen::Pages => {
                self.touch_controls();
                let on = |id: &str| Some(NodeId::of(id));
                let menu = (0..menus::menu_bar(&self.menu_state()).len())
                    .any(|i| self.focused == on(&format!("menu:{i}")));
                let bar = self.focused.is_some_and(chrome::is_control)
                    || [on(SEEK), on(VOLUME)].contains(&self.focused);
                self.focus_want = if menu || (bar && !self.menu_bar_shown()) {
                    self.focus_start
                } else if bar {
                    on("menu:0")
                } else {
                    on("ctl:play-pause")
                };
            }
            // Start opens the menus where there is nothing to pause.
            Button::Menu if self.menu_open.is_some() => self.menu_open = None,
            Button::Menu if open && self.screen == Screen::Pages => {
                self.own_command("menu", "0", ask)
            }
            Button::RightStick if open && playing => self.set_fullscreen(!self.fullscreen),
            Button::LeftTrigger if open && playing => self.step_by(-1.0),
            Button::RightTrigger if open && playing => self.step_by(1.0),
            _ => return None,
        }
        Some(true)
    }

    /// A key, whatever the shell's event it came from. Returns whether the window used it; what it doesn't use is the
    /// shell's (focus, the system's).
    pub fn key(&mut self, key: Key, mods: Mods, ask: &mut Ask) -> bool {
        self.touch_controls();
        if self.dialog.is_some() {
            return self.dialog_key(key);
        }
        if key == Key::Escape && self.hide_remote() {
            return true;
        }
        if key == Key::Escape && self.menu_open.take().is_some() {
            return true;
        }
        let key = if mods.ctrl || mods.meta || mods.alt {
            key
        } else {
            keys::translate(&self.settings.choices.keys, key)
        };
        let Some(action) = keys::action_for(key, mods, &self.key_context()) else {
            // Escape with nothing else to close goes back: out of a page, or out of the film.
            if key == Key::Escape && mods == Mods::NONE {
                return self.back();
            }
            return false;
        };
        use keys::Action as A;
        match action {
            A::Nothing => {}
            A::TogglePlay => self.toggle_play(),
            A::CdTogglePlay => self.cd_toggle_play(),
            A::Stop => self.go_home(),
            A::CdStop => self.cd_stop_playing(),
            A::SeekBy(d) => self.step_by(d),
            A::VolumeBy(p) => self.volume_by(p),
            A::ToggleFullscreen => self.set_fullscreen(!self.fullscreen),
            A::LeaveFullscreen => self.leave_fullscreen(),
            A::DismissMessage => {
                if self.message.take().is_none() {
                    self.cancel_opening();
                }
            }
            A::ToggleMute => self.toggle_mute(),
            A::CycleAudio => self.cycle_audio(),
            A::CycleSubtitle => self.cycle_subtitle(),
            A::ToggleVisualizer | A::CdToggleVisuals => self.toggle_visualizer(),
            A::CdToggleEffects => self.cd_toggle_visuals(),
            A::Visualizer(k) => self.visualizer_key(k),
            A::SeekTenths(d) => {
                if self.disc.is_some() {
                    let at = self.pb.duration() * f64::from(d) / 10.0;
                    self.disc_seek_to(at, false);
                } else if self.pb.has_media {
                    self.pb.seek_fraction(f64::from(d) / 10.0);
                    self.sync_bar();
                }
            }
            A::OpenFile => self.pick_file(),
            A::OpenFolder => self.pick_folder(),
            A::MakeImage => self.run(Menu::MakeImage),
            A::OpenSettings => self.run(Menu::Settings),
            A::CloseMedia => self.go_home(),
            A::Quit => ask.quit(),
            A::ShowRemote => self.show_remote(),
            // Keys of a disc and of the CD screen: those phases.
            A::DiscMove(d) => self.disc_move(d),
            A::DiscPressSelected => self.disc_press_selected(),
            A::DiscBack => self.disc_back(),
            A::DiscTogglePopup => self.disc_toggle_popup(),
            A::DiscTitleMenu => self.disc_title_menu(),
            A::NextChapter => self.step_next(),
            A::PrevChapter => self.step_previous(),
            A::Slower => self.speed_step(false),
            A::Faster => self.speed_step(true),
            A::NormalSpeed => self.speed_set(1.0),
            A::Frame { forward } => self.frame_step(forward),
            A::RepeatPart => match self.pb.part() {
                (None, _) => self.part_from(),
                (Some(_), None) => self.part_to(),
                _ => self.part_off(),
            },
            A::SubtitlesEarlier => self.delay_by(false, Some(-DELAY_STEP)),
            A::SubtitlesLater => self.delay_by(false, Some(DELAY_STEP)),
            A::NextShape => self.shape_next(),
            A::KeepPicture => self.picture_keep(),
            A::SmallWindow => self.small_set(!self.small),
            A::ToggleOnTop => self.on_top_toggle(),
            A::ShowQueue => self.run(Menu::ShowQueue),
            A::ShowDetails => self.run(Menu::ShowDetails),
            A::ShowHelp => self.run(Menu::ShowHelp),
            A::DiscDigit(d) => self.disc_digit(d),
            A::CdNext => self.cd_next(),
            A::CdPrevious => self.cd_previous(),
            A::CdRename => {
                if let Some(item) = self.cd_focus.1.clone() {
                    self.cd_command("app.cd.rename", &item, &serde_json::Value::Null);
                }
            }
        }
        true
    }

    /// Back: a message, a menu, full screen, then a page, then the film.
    fn back(&mut self) -> bool {
        if self.letters_close() {
            return true;
        }
        if self.dialog.is_some() {
            self.dialog_cancel();
            return true;
        }
        if self.hide_remote() {
            return true;
        }
        if self.message.take().is_some() || self.menu_open.take().is_some() {
            return true;
        }
        if self.cancel_opening() || self.credits_back() {
            return true;
        }
        if self.fullscreen || self.small {
            self.leave_fullscreen();
            return true;
        }
        if self.screen == Screen::Pages && self.pages.close_options() {
            return true;
        }
        if self.settings_searching() && !self.pages.find.words.is_empty() {
            self.settings_search(String::new());
            return true;
        }
        match self.screen {
            Screen::Pages
                if self
                    .resume
                    .is_some_and(|(depth, _)| self.pages.depth() <= depth) =>
            {
                let playing = self.resume.take().is_some_and(|r| r.1);
                self.screen = Screen::Playing;
                self.pages.home();
                if playing {
                    self.pb.set_paused(false);
                }
                if self.pb.playing() {
                    self.start_tick();
                }
                true
            }
            Screen::Pages => self.pages.back(),
            // Back from the visuals over the window is the CD screen they came from.
            Screen::Visualizer if self.cd.is_some() => {
                self.toggle_visualizer();
                true
            }
            Screen::Playing | Screen::Visualizer | Screen::Cd => {
                self.go_home();
                true
            }
        }
    }

    /// Somebody is at the start page: a disc may have gone in or out since they last were.
    fn drives_watched(&mut self) {
        if self.screen == Screen::Pages
            && self.pages.current == wmp_engine::pages::PAGE_START
            && !self.listing
            && self.drives_at.elapsed() > DRIVES_OLD
        {
            self.refresh_drives();
        }
    }

    /// The pointer rested on a button of the control bar: what it does, and its key.
    fn tip_scene(&self, ui: &mut Ui<'_>, scene: &mut Scene) {
        let Some((id, _)) = self.tip.filter(|t| t.1 <= Instant::now()) else {
            return;
        };
        let model = match self.cd_bar_model() {
            Some(cd) if self.screen == Screen::Cd => cd,
            _ => self.pb.bar.clone(),
        };
        let button = model
            .buttons()
            .into_iter()
            .find(|b| b.visible && chrome::is_button(id, b.id));
        if let Some((button, node)) = button.zip(scene.node(id).map(|n| n.rect)) {
            chrome::tip(ui, scene, node, &button.tooltip);
        }
    }

    /// The picture was pressed once and not again: that plays and pauses, or shows another effect.
    fn picture_pressed_once(&mut self) {
        if self.covered() || self.disc_in_menu() || self.disc_java_on() {
        } else if self.screen == Screen::Visualizer {
            self.visualizer_key(VisualizerKey::NextEffect);
        } else if self.screen == Screen::Playing {
            self.toggle_play();
        }
    }

    /// The picture was pressed. Two presses are full screen, and back.
    fn picture_press(&mut self) {
        self.touch_controls();
        let now = Instant::now();
        let twice = self
            .picture_pressed
            .replace(now)
            .is_some_and(|before| now - before < TWICE);
        if twice && !self.covered() && !self.disc_in_menu() && !self.disc_java_on() {
            self.picture_pressed = None;
            self.set_fullscreen(!self.fullscreen);
        }
    }

    // ---------------------------------------------------------------- drawing

    fn space(&self, viewport: &Viewport) -> Space {
        let mut insets = viewport.insets;
        if self.menu_bar_shown() {
            insets.top += MENU_H * self.bar_zoom();
        }
        Space {
            insets,
            ..self.space_of(viewport.size)
        }
    }

    fn area(&self, size: (f32, f32), controls: bool) -> Rect {
        let zoom = self.bar_zoom();
        let top = if self.menu_bar_shown() {
            MENU_H * zoom
        } else {
            0.0
        };
        let bottom = if controls { CONTROLS_H * zoom } else { 0.0 };
        Rect::new(0.0, top, size.0, (size.1 - top - bottom).max(0.0))
    }

    /// The film's scene: the picture, subtitles, notices and the control bar.
    fn playing_scene(&mut self, viewport: &Viewport, text: &mut Text) -> Scene {
        let theme = self.scene_theme();
        let finish = self.look.finish();
        let mut scene = Scene::new("Playing", viewport.size, &theme);
        scene.ring = None;
        scene.background = Rgba([0, 0, 0, 255]);
        let controls = self.controls_shown();
        // The small window's bar lies on the picture.
        let area = self.area(viewport.size, controls && !self.small);
        self.sync_bar();
        let visual = self.screen == Screen::Visualizer;
        let mut ui = Ui {
            theme: &theme,
            finish: &finish,
            text,
            rtl: self.rtl,
            zoom: 1.0,
        };

        let (picture, whole) = if visual {
            (Some(area), area)
        } else {
            match self.picture_at(area) {
                Some((shown, whole)) => (Some(shown), whole),
                None => (None, area),
            }
        };
        let subtitle_look = crate::watching::subtitle_look(&self.settings.choices);
        self.picture_known = picture.is_some();
        let label = if visual {
            say!("Visualizer for {name}", name = self.pb.name)
        } else if picture.is_some() {
            say!("Video: {name}", name = self.pb.name)
        } else {
            say!("Playing {name}", name = self.pb.name)
        };
        let paints = match picture {
            Some(_) if visual => self.viz_paints(),
            Some(_) => vec![Paint::Video],
            None => Vec::new(),
        };
        for paint in paints {
            chrome::nobody(&mut scene, picture.unwrap_or(area), None, paint);
        }
        if self.pb.has_media {
            // The picture has the focus to begin with: the arrows are the film's there, or the disc's.
            let node = scene.push(PICTURE, picture.unwrap_or(area), None, Paint::None);
            node.access = Some(Access::new(Role::Image, label));
            node.focus = Some(witty_scene::Focus {
                order: 19,
                group: Some("picture".into()),
            });
            // Enter plays and pauses, unless a disc's menu is up.
            node.action = (self.disc_in_menu() || self.disc_java_on())
                .then(|| chrome::command("disc-choose", ""));
            scene.default_focus = Some(node.id);
        }
        if picture.is_some() {
        } else if self.pb.has_media {
            if self.pb.is_audio_only() {
                let (title, artist, album) = self.song();
                let last = if self.pb.ended {
                    tr(menus::say::FINISHED).to_string()
                } else {
                    album
                };
                let cover = self.cover.map(|shape| (crate::music::COVER, shape));
                chrome::song(&mut ui, &mut scene, area, cover, [&title, &artist, &last]);
            } else {
                let words = if self.pb.ended {
                    tr(menus::say::FINISHED)
                } else {
                    tr(menus::say::OPENING)
                };
                chrome::centred(&mut ui, &mut scene, tr(words), area, 22.0);
            }
        }
        if visual && controls && !self.small && self.music_on() {
            let (title, artist, album) = self.song();
            let cover = self.cover.map(|shape| (crate::music::COVER, shape));
            let around = Zoom::begin(&mut scene, self.bar_zoom());
            let area = around.inside(area);
            chrome::song_corner(&mut ui, &mut scene, area, cover, [&title, &artist, &album]);
            around.end(&mut scene);
        }
        let shape = picture.unwrap_or(area);
        // Subtitles.
        if !visual && self.pb.has_media {
            let (track, _) = match &self.disc {
                Some(d) => (d.title.as_ref().map_or(-1, |t| t.sub_n as i32), false),
                None => self.pb.current_subtitle(),
            };
            if track >= 0 || self.settings.forced_subs {
                let cues = self.pb.cues(track < 0);
                // The pictures of subtitles that have gone go too: a film has thousands.
                self.sub_pictures_keep(&cues);
                for (slot, cue) in cues.iter().enumerate() {
                    if let Some(image) = &cue.image {
                        let url = format!("sub:{}", cue.id);
                        if !self.pictures.contains(&url)
                            && let Some(p) =
                                Pictures::from_rgba(image.width, image.height, &image.rgba)
                        {
                            self.pictures.insert(url.clone(), p);
                        }
                        let [x, y, w, h] = image.rect;
                        let mut at = Rect::new(
                            whole.x + x * whole.w,
                            whole.y + y * whole.h,
                            w * whole.w,
                            h * whole.h,
                        );
                        // Where the picture's foot is cut off, its subtitles still show.
                        at.y = at.y.min(shape.bottom() - at.h).max(shape.y.min(at.y));
                        scene
                            .push(
                                "",
                                at,
                                None,
                                Paint::Image {
                                    url,
                                    fill: false,
                                    radius: 0.0,
                                    placeholder: Rgba::TRANSPARENT,
                                },
                            )
                            .id = NodeId(0);
                    } else if !cue.text.is_empty() {
                        chrome::subtitle(
                            &mut ui,
                            &mut scene,
                            &cue.text,
                            shape,
                            slot,
                            &subtitle_look,
                        );
                    }
                }
            }
        }
        if self.disc.is_some() {
            self.disc_scene(&mut ui, &mut scene, whole);
        }
        if self.pb.ended && picture.is_some() && self.disc.is_none() {
            chrome::centred(&mut ui, &mut scene, tr(menus::say::FINISHED), area, 26.0);
        }
        if let Some((words, until)) = &self.notice
            && *until > Instant::now()
        {
            let words = words.clone();
            let around = Zoom::begin(&mut scene, self.bar_zoom());
            let area = around.inside(area);
            chrome::notice(&mut ui, &mut scene, &words, area);
            around.end(&mut scene);
        }
        if controls {
            let around = Zoom::begin(&mut scene, self.bar_zoom());
            let pictures = &mut self.pictures;
            let duration = self.pb.duration();
            let view = BarView {
                model: &self.pb.bar,
                position: self
                    .dragging
                    .map_or_else(|| self.pb.position(), |at| f64::from(at) * duration),
                duration,
                volume: self.pb.volume,
                muted: self.pb.muted,
                seek_name: tr("Seek"),
            };
            let mut icons = |icon, colour| iconpic::ensure(pictures, icon, 48, colour);
            if self.small {
                chrome::small_bar(&mut ui, &mut scene, &view, &mut icons);
                for corner in self.corners(scene.size) {
                    let white = witty_scene::Fill::Solid(Rgba([255, 255, 255, 200]));
                    let paint = chrome::box_paint(white, 1.5, None);
                    chrome::nobody(&mut scene, corner, None, paint);
                }
            } else {
                chrome::control_bar(&mut ui, &mut scene, &view, &mut icons);
            }
            self.disc_hover_scene(&mut ui, &mut scene);
            self.time_scene(&mut ui, &mut scene);
            around.end(&mut scene);
        }
        if scene.default_focus.is_none() {
            scene.default_focus = Some(NodeId::of("ctl:play-pause"));
        }
        scene
    }

    /// The scene under the menu bar.
    fn body_scene(
        &mut self,
        viewport: &Viewport,
        before: Option<&Scene>,
        text: &mut Text,
    ) -> Scene {
        if let Some(mut credits) = self.credits.take() {
            let theme = self.scene_theme();
            let finish = self.look.finish();
            let mut ui = Ui {
                theme: &theme,
                finish: &finish,
                text,
                rtl: self.rtl,
                zoom: 1.0,
            };
            let top = self.space(viewport).insets.top;
            let mut viewport = *viewport;
            viewport.comfort = self.comfort();
            let scene = credits.scene(&mut ui, &viewport, top, before);
            self.credits = Some(credits);
            return scene;
        }
        match self.screen {
            Screen::Pages | Screen::Cd => {
                let mut space = self.space(viewport);
                let cd = self.screen == Screen::Cd;
                if cd {
                    // The CD's page stands over its now-playing strip and the control bar.
                    space.size.1 = (space.size.1 - self.cd_foot()).max(0.0);
                }
                self.pages.disc = self.disc_page_state();
                self.pages.cd = self.cd_page_state();
                self.pages.calm = self.calm();
                self.music_pages();
                self.pages.details = if self.pages.current == wmp_engine::pages::PAGE_DETAILS {
                    self.details()
                } else {
                    Vec::new()
                };
                if cd {
                    self.cd_look();
                }
                let classic = cd && self.settings.cd.classic;
                let Player {
                    pages,
                    engine,
                    settings,
                    look,
                    classic_look,
                    drives,
                    ..
                } = self;
                let look = classic_look.as_ref().filter(|_| classic).unwrap_or(&*look);
                let mut scene = pages.scene(engine, settings, look, drives, &space, before, text);
                if cd {
                    scene.size = viewport.size;
                    let page = scene.nodes.len();
                    self.cd_chrome(&mut scene, text);
                    after(&mut scene.nodes[page..], 1_000_000);
                } else if pages.current == PAGE_SETTINGS {
                    settings_field(&mut scene, &pages.find.words);
                }
                // The menu bar comes before the page, for the keys.
                after(&mut scene.nodes, 1000);
                scene
            }
            Screen::Playing | Screen::Visualizer => self.playing_scene(viewport, text),
        }
    }

    /// The menu bar, a drop-down when one is open, and the message box, over a scene.
    fn overlay(&mut self, scene: &mut Scene, before: Option<&Scene>, text: &mut Text) {
        self.remote_overlay(scene, text);
        let theme = self.scene_theme();
        let finish = self.look.finish();
        let bars = Zoom::begin(scene, self.bar_zoom());
        let mut ui = Ui {
            theme: &theme,
            finish: &finish,
            text,
            rtl: self.rtl,
            zoom: self.bar_zoom(),
        };
        let menus = menus::menu_bar(&self.menu_state());
        if self.menu_bar_shown() {
            let open = self.menu_open.filter(|i| *i < menus.len());
            if open.is_some() {
                chrome::inert(scene);
            }
            let titles = chrome::menu_bar(&mut ui, scene, &menus, open, scene.size.0);
            if let Some(i) = open {
                chrome::dropdown(&mut ui, scene, &menus[i], i, titles[i], before);
            }
        }
        if !self.covered() && !self.small {
            self.tip_scene(&mut ui, scene);
        }
        bars.end(scene);
        ui.zoom = self.zoom(Part::Dialog);
        let dialogs = Zoom::begin(scene, ui.zoom);
        self.dialog_scene(&mut ui, scene);
        self.letters_scene(&mut ui, scene);
        if let Some(message) = &self.message {
            chrome::inert(scene);
            let ok = ("OK", APP_MESSAGE_OK);
            chrome::message(&mut ui, scene, &message.title, &message.body, ok, before);
        } else if let Some(opening) = self.opening.as_ref().filter(|o| o.shown) {
            let drive = self.drives.iter().any(|d| d.path == opening.path);
            let words = if drive {
                tr(menus::say::DRIVE_STARTING).to_string()
            } else {
                crate::disc::file_name(&opening.path).to_string()
            };
            chrome::inert(scene);
            let cancel = (tr("Cancel"), APP_OPEN_CANCEL);
            chrome::message(
                &mut ui,
                scene,
                tr(menus::say::OPENING),
                &words,
                cancel,
                before,
            );
        }
        if let Some(words) = self.drop_words() {
            chrome::drop_here(&mut ui, scene, words);
        }
        dialogs.end(scene);
    }

    /// The scene at a size, for a test.
    #[allow(dead_code)]
    pub fn scene_at(&mut self, size: (f32, f32), text: &mut Text) -> Scene {
        let viewport = Viewport {
            size,
            scale: 1.0,
            insets: witty_scene::Insets::default(),
            tv: false,
            comfort: witty_shell::Comfort::USUAL,
        };
        self.scene(&viewport, None, text)
    }
}

/// The settings page's search is a field to the keyboard and to a screen reader, which also hears how many were found.
fn settings_field(scene: &mut Scene, words: &str) {
    let [field, count] = [SETTINGS_SEARCH, "settings-count"].map(NodeId::of);
    for node in &mut scene.nodes {
        if node.id == field {
            let name = tr("Search the settings");
            node.access = Some(Access::new(Role::SearchField, name).value(words));
        } else if node.id == count
            && let Some(access) = &mut node.access
        {
            access.role = Role::Status;
        }
    }
}

/// Puts nodes later in the order focus goes in.
fn after(nodes: &mut [witty_scene::Node], by: u32) {
    for focus in nodes.iter_mut().filter_map(|n| n.focus.as_mut()) {
        // Some pages number a node so high that adding would run over: it stays last then.
        focus.order = focus.order.saturating_add(by);
    }
}

impl App for Player {
    fn scene(&mut self, viewport: &Viewport, before: Option<&Scene>, text: &mut Text) -> Scene {
        self.viewport = Some(*viewport);
        let mut scene = self.body_scene(viewport, before, text);
        scene.size = viewport.size;
        self.overlay(&mut scene, before, text);
        let shown = match self.screen {
            Screen::Visualizer => Some(viewport.size),
            Screen::Cd if self.cd_visuals_on() => {
                Some((viewport.size.0, chrome::VISUALS_H * self.bar_zoom()))
            }
            _ => None,
        };
        if let Some((w, h)) = shown {
            self.viz_sized(w * viewport.scale, h * viewport.scale);
        }
        self.sliders = [SEEK, VOLUME].map(|name| scene.node(NodeId::of(name)).map(|n| n.rect));
        self.focus_start = scene.default_focus;
        self.focus_act = self.focused.and_then(|id| {
            scene
                .node(id)?
                .focus
                .as_ref()
                .and(scene.node(id)?.action.clone())
        });
        scene
    }

    /// The picture and a disc's menu keep the arrows; a slider keeps left and right.
    fn keeps(&self, _scene: &Scene, from: NodeId, direction: Direction) -> bool {
        let side = matches!(direction, Direction::Left | Direction::Right);
        let arrow = side || matches!(direction, Direction::Up | Direction::Down);
        if !arrow || self.covered() || self.letters.is_some() {
            return false;
        }
        if [SEEK, VOLUME].map(NodeId::of).contains(&from) {
            return side;
        }
        match self.screen {
            Screen::Playing | Screen::Visualizer => {
                from == NodeId::of(PICTURE) || self.disc_button_at(from).is_some()
            }
            Screen::Cd => side && from == NodeId::of("cd-visual"),
            Screen::Pages => false,
        }
    }

    /// A press beside a disc's buttons chooses none of them: the picture's action is for its Enter.
    /// Two of them are full screen.
    fn pointed(&mut self, id: NodeId, _x: f32, _y: f32, ask: &mut Ask) -> bool {
        if id != NodeId::of(PICTURE) {
            return false;
        }
        self.picture_press();
        self.flush(ask);
        true
    }

    fn attach(&mut self, window: witty_shell::RawWindowHandle) {
        self.desktop.attach(window);
        self.on_top_is = false;
        self.on_top_apply();
    }

    /// The time line and the volume are held on to and moved, and so is the small window, by its picture.
    fn grabs(&self, scene: &Scene, id: NodeId) -> bool {
        !self.covered()
            && self.letters.is_none()
            && (self.slider_at(scene, id).is_some()
                || (self.small && id == NodeId::of(PICTURE) && self.desktop.place().is_some()))
    }

    fn grabbed(&mut self, id: NodeId, x: f32, y: f32, done: bool, ask: &mut Ask) {
        self.touch_controls();
        if id == NodeId::of(PICTURE) {
            if self.window_held(x, y, done) {
                self.picture_press(); // it wasn't moved: that was a press
            }
            return self.flush(ask);
        }
        let volume = id == NodeId::of(VOLUME)
            || (0..=10).any(|i| NodeId::of(&format!("volume-slice-{i}")) == id);
        self.slide(!volume, x, done, ask);
        self.flush(ask);
    }

    /// The pointer brings the controls back where they hide.
    fn stirred(&mut self, ask: &mut Ask) {
        self.drives_watched();
        if self.fullscreen || self.small {
            let hidden = !self.controls_shown();
            self.touch_controls();
            if hidden {
                ask.refresh();
            }
        }
    }

    /// Only the film is on the screen.
    fn bare(&self) -> bool {
        self.fullscreen
            && matches!(self.screen, Screen::Playing | Screen::Visualizer)
            && !self.covered()
            && !self.controls_shown()
    }

    fn views(&mut self, gpu: Option<&Handles>, views: &mut Views) {
        self.viz_view(gpu, views);
    }

    fn next(&self, scene: &Scene, from: NodeId, direction: Direction) -> Option<NodeId> {
        if self.letters.is_some() {
            return crate::letters::next(from, direction);
        }
        if self.credits.is_some() {
            return None;
        }
        if self.dialog.is_none()
            && let Some(remote) = &self.remote
        {
            return remote.pages.page()?.next(scene, from, direction);
        }
        if matches!(self.screen, Screen::Pages | Screen::Cd)
            && self.message.is_none()
            && self.menu_open.is_none()
        {
            return self.pages.page()?.next(scene, from, direction);
        }
        None
    }

    fn focused(&mut self, scene: &Scene, id: NodeId) -> bool {
        self.focused = Some(id);
        self.focus_act = scene.node(id).and_then(|n| n.action.clone());
        if self.letters.is_some() || self.credits.is_some() {
            return false;
        }
        if self.screen == Screen::Cd {
            self.cd_focus = crate::cd::focus_of(scene, id);
        }
        if self.dialog.is_none()
            && let Some(remote) = &mut self.remote
            && let Some(page) = remote.pages.page_mut()
        {
            page.focused(scene, id);
            return false;
        }
        if matches!(self.screen, Screen::Pages | Screen::Cd)
            && let Some(page) = self.pages.page_mut()
        {
            page.focused(scene, id);
        }
        false
    }

    fn hovered(&mut self, _scene: &Scene, id: Option<NodeId>) -> bool {
        let mut changed = false;
        let on = id.filter(|id| chrome::is_control(*id));
        if on != self.tip.map(|t| t.0) {
            changed = self.tip.take().is_some_and(|t| t.1 <= Instant::now());
            self.tip = on.map(|id| (id, Instant::now() + TIP_AFTER));
            self.waker.wake(); // for its alarm
        }
        // The pointer over the picture brings the controls back in full screen.
        if self.fullscreen && !self.controls_shown() {
            self.touch_controls();
            changed = true;
        }
        if !self.pb.has_media {
            return changed;
        }
        // Over the seek bar, the place is named.
        let slice = id.and_then(|id| {
            (0..chrome::SEEK_SLICES).find(|i| NodeId::of(&format!("seek-slice-{i}")) == id)
        });
        let fraction =
            slice.map(|i| ((i as f32 + 0.5) / chrome::SEEK_SLICES as f32).clamp(0.0, 1.0));
        if self.disc.is_some() {
            // Over a menu's button selects it.
            if let Some(n) = id.and_then(|id| self.disc_button_at(id)) {
                self.disc_hover(n);
                changed = true;
            }
            changed |= self.disc_hover_seek(fraction);
        } else {
            changed |= self.time_hover(fraction);
        }
        changed
    }

    fn reveal(&self, scene: &mut Scene, id: NodeId) {
        match (self.screen, self.pages.page()) {
            (Screen::Pages | Screen::Cd, Some(page)) if self.credits.is_none() => {
                page.reveal(scene, id)
            }
            _ => scene.reveal(id),
        }
    }

    fn pictures(&mut self) -> &mut Pictures {
        &mut self.pictures
    }

    fn sources(&mut self) -> (&mut Pictures, Option<Video<'_>>) {
        let video = match self.screen {
            Screen::Visualizer | Screen::Cd if self.viz_showing() && !self.viz_on_card() => {
                self.viz.as_mut().and_then(|v| v.frame()).map(|f| Video {
                    width: f.width,
                    height: f.height,
                    pixels: Pixels::Rgba(f.pixels),
                    hdr: None,
                    // Colours already: there is nothing to turn into them.
                    matrix: witty_paint::Matrix::Bt709,
                    full_range: false,
                    serial: f.serial,
                    placement: crate::playback::AS_PLACED,
                    subtitles: &[],
                })
            }
            Screen::Playing => self.pb.video(),
            Screen::Pages | Screen::Cd | Screen::Visualizer => None,
        };
        (&mut self.pictures, video)
    }

    fn act(&mut self, action: Action, ask: &mut Ask) {
        self.touch_controls();
        match action {
            Action::Navigate(to) => match page_of(&to) {
                Some(id) => self.show_page(id),
                None => log::warn!("nothing opens {to}"),
            },
            Action::Back => {
                self.back();
            }
            Action::Command {
                op, item, params, ..
            } if op.starts_with("app.") => match Command::parse(&op, &item, &params) {
                Some(command) => self.page_command(command),
                None => log::error!("nothing does {op}"),
            },
            Action::Command { op, item, .. } if op == chrome::SHEET_PICK => {
                if let Ok(i) = item.parse::<usize>() {
                    self.dialog_pick(i);
                }
            }
            Action::Command { op, item, .. } => self.own_command(&op, &item, ask),
            Action::App(APP_MESSAGE_OK) => self.message = None,
            Action::App(APP_OPEN_CANCEL) => {
                self.cancel_opening();
            }
            Action::App(
                name @ (chrome::SHEET_OK
                | chrome::SHEET_CANCEL
                | chrome::SHEET_CHOOSE
                | chrome::SHEET_CALM),
            ) => self.dialog_button(name),
            // Enter in the field.
            Action::App("sheet.field") => self.dialog_accept(),
            Action::App("sheet.cover") => {}
            Action::App(APP_MENU_CLOSE) => self.menu_open = None,
            Action::App(chrome::APP_CD_LCD) => self.cd_switch_time(),
            Action::App(chrome::APP_CD_LOOK) => self.cd_switch_look(),
            Action::App(chrome::APP_CD_VISUAL) => self.visualizer_key(VisualizerKey::NextEffect),
            Action::App(witty_page::OPTIONS) => self.pages.toggle_options(),
            Action::App(witty_page::OPTIONS_SHEET) => {}
            Action::App(other) => log::debug!("nothing does {other}"),
            Action::Play { .. } | Action::Frame(_) | Action::Control { .. } => {}
        }
        self.flush(ask);
    }

    fn event(&mut self, event: Event, ask: &mut Ask) -> bool {
        match &event {
            Event::FilesOver(count) => return self.files_over(*count),
            Event::FilesLeft => {
                self.dragged = None;
                return true;
            }
            Event::FilesDropped(paths) => {
                self.files_dropped(paths);
                ask.front();
                self.flush(ask);
                return true;
            }
            Event::FilesOpened(paths) => {
                self.files_opened(paths);
                self.flush(ask);
                return true;
            }
            Event::Hidden => {
                self.hidden = true;
                self.pb.set_seen(false);
                return false;
            }
            Event::Shown => {
                self.hidden = false;
                self.pb.set_seen(true);
                self.viz_due = Some(Instant::now());
                // The time went on meanwhile, and nothing was made of it.
                ask.refresh();
                return true;
            }
            // Enter on an empty field, with a controller.
            Event::Typing(_) => return self.letters_open(),
            // What a controller's left button does, which is this too: to the controls and the menus.
            Event::Context(_) if self.letters.is_none() => {
                let used = self.controller(Button::Options, ask).unwrap_or(false);
                self.flush(ask);
                return used;
            }
            _ => {}
        }
        if self.letters.is_some() {
            match event {
                // The left button takes a letter away, as a console's keyboard does.
                Event::Button(Button::Options) => {
                    self.field_erase();
                }
                Event::Back | Event::Button(Button::Search | Button::Menu) => {
                    self.letters_close();
                }
                Event::Type(_, ref words) => {
                    self.field_type(words);
                }
                Event::Key {
                    key: Pressed::Char(' '),
                    ..
                } => {
                    if let Some(action) = self.focus_act.clone() {
                        self.act(action, ask);
                    }
                }
                Event::Key {
                    key: Pressed::Char(c),
                    ctrl: false,
                    alt: false,
                    ..
                } => {
                    self.field_type(&c.to_string());
                }
                Event::Key {
                    key: Pressed::Named(NamedKey::Backspace),
                    ..
                } => {
                    self.field_erase();
                }
                _ => return false,
            }
            self.flush(ask);
            return true;
        }
        if let Some(used) = self.dialog_event(&event) {
            self.flush(ask);
            return used;
        }
        let typed = match &event {
            Event::Type(_, words) => self.field_type(words),
            Event::Erase(_) => self.field_erase(),
            _ => false,
        };
        if typed || self.slider_event(&event, ask) {
            self.flush(ask);
            return true;
        }
        if self.menu_open.is_some() && matches!(event, Event::Left | Event::Right) {
            self.menu_beside(event == Event::Right, ask);
            self.flush(ask);
            return true;
        }
        if let Event::Button(button) = event
            && let Some(used) = self.controller(button, ask)
        {
            self.flush(ask);
            return used;
        }
        if self.remote.is_some() && matches!(event, Event::Back) {
            self.hide_remote();
            self.flush(ask);
            return true;
        }
        if self.settings_typing(&event) {
            self.flush(ask);
            return true;
        }
        let Some((key, mods)) = shell_keys::from_event(&event) else {
            return false;
        };
        let used = self.key(key, mods, ask);
        if used {
            self.flush(ask);
        } else if (key, mods) == (Key::Space, Mods::NONE)
            && let Some(action) = self.focus_act.clone()
        {
            // Space presses what has focus, as Enter does. The shell leaves it to the player, whose key it is too.
            self.act(action, ask);
            return true;
        }
        used
    }

    fn closing(&mut self, geometry: &Geometry) {
        self.keep_place();
        // A copy, an image, a lookup and what plays all stop; a copy's unfinished file is removed.
        self.cd_close();
        // In full screen the shell reports the size and place the window had before, which is what to come back to.
        let (x, y) = geometry
            .position
            .or(self.settings.window.map(|w| (w.x, w.y)))
            .unwrap_or((0, 0));
        let (width, height) = (
            geometry.size.0.round() as u32,
            geometry.size.1.round() as u32,
        );
        self.settings.window = Some(WindowGeometry {
            x,
            y,
            width,
            height,
            maximized: false,
            fullscreen: geometry.fullscreen,
        });
        self.save();
    }

    fn goes_back(&self) -> bool {
        self.message.is_some()
            || self.opening.is_some()
            || self.dialog.is_some()
            || self.credits.is_some()
            || self.remote.is_some()
            || self.menu_open.is_some()
            || self.fullscreen
            || self.small
            || self.pages.options_open()
            || self.screen != Screen::Pages
            || self.pages.can_go_back()
    }

    fn wake(&mut self, ask: &mut Ask) {
        let heard = self.pb.hear();
        // The window has just opened: its title bar gets its colours.
        let mut changed = self.title_look.is_none();
        for event in heard.events {
            changed = true;
            match event {
                Media::Opened => {
                    if let Some(path) = self.pb.path.clone() {
                        self.settings.remember_recent(&path);
                        self.save();
                        self.pages.changed();
                        self.going_on = self.going_on.map(|_| 0);
                    }
                    self.music_opened();
                }
                Media::Next(path) => self.went_on(&path),
                Media::TracksChanged | Media::FirstFrame | Media::Frame => {}
                Media::Ended if self.disc.is_some() => self.disc_clip_ended(),
                Media::Ended | Media::Failed(_) if self.cd_disc_gone() => {}
                Media::Ended if self.cd_ended() => {}
                Media::Failed(why) if self.disc.is_some() => self.show_notice(&why),
                Media::Ended if self.file_ended() => {}
                Media::Ended => {
                    self.status(tr(menus::say::FINISHED));
                    self.tick_at = None;
                    self.touch_controls();
                }
                Media::Failed(why) => self.wont_play(&why),
            }
        }
        for done in self.work.take() {
            changed = true;
            self.work_done(done);
        }
        for heard in self.desktop.take() {
            changed = true;
            self.desktop_heard(heard, ask);
        }
        changed |= self.time_pictures();
        self.on_top_apply();
        self.small_fit();
        let now = Instant::now();
        if self.disc_wake(now) {
            changed = true;
        }
        let ticked = self.tick_at.is_some_and(|t| t <= now);
        if ticked {
            self.tick_at = self.pb.playing().then(|| now + self.next_tick());
            self.cd_tick();
            if self.keep_at.is_none_or(|t| t <= now) {
                self.keep_place();
            }
            changed |= self.time_shows();
        }
        if let Some(opening) = self
            .opening
            .as_mut()
            .filter(|o| !o.shown && o.show_at <= now)
        {
            opening.shown = true;
            changed = true;
        }
        if self.notice.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.notice = None;
            changed = true;
        }
        // Asked when something was heard, when there is room again, and while time goes on: a drive that keeps what
        // plays waiting tells nobody.
        if changed || ticked {
            changed |= self.notice_new();
        }
        if self.picture_pressed.is_some_and(|t| t + TWICE <= now) {
            self.picture_pressed = None;
            self.picture_pressed_once();
            changed = true;
        }
        if self.tip.is_some_and(|t| t.1 <= now) && !self.tip_shown {
            changed = true;
        }
        self.tip_shown = self.tip.is_some_and(|t| t.1 <= now);
        if self.controls_until.is_some_and(|t| t <= now) {
            self.controls_until = None;
            changed = true;
        }
        if self.viz_showing() && !self.hidden && self.viz_due.is_some_and(|t| t <= now) {
            let (drawn, again) = self.viz_step();
            changed |= again;
            if drawn {
                ask.redraw();
            }
        }
        if heard.frame && self.screen == Screen::Playing {
            // The picture came: if its shape is new the scene has to be made again, else only drawn.
            if self.pb.aspect().is_some() && !self.picture_known {
                changed = true;
            } else if !self.hidden {
                ask.redraw();
            }
        }
        if changed {
            self.flush(ask);
        }
    }

    fn alarm(&self) -> Option<Instant> {
        [
            self.title_look.is_none().then(Instant::now),
            self.tick_at,
            self.disc_alarm(),
            self.notice.as_ref().map(|(_, t)| *t),
            self.opening
                .as_ref()
                .filter(|o| !o.shown)
                .map(|o| o.show_at),
            self.controls_until,
            self.picture_pressed.map(|t| t + TWICE),
            self.tip.filter(|_| !self.tip_shown).map(|t| t.1),
            self.viz_due.filter(|_| self.viz_showing() && !self.hidden),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

impl Player {
    /// Until the time on the screen is another, or other subtitles are to show: nothing has to be looked at before.
    fn next_tick(&self) -> Duration {
        if self.cd.is_some() || self.disc.is_some() {
            return TICK; // their own clocks are finer
        }
        let into = self.pb.position().max(0.0).fract();
        let cue = self.pb.cues_change_in().unwrap_or(1.0);
        let wait = (1.0 - into).min(cue) / self.pb.speed().max(0.1);
        Duration::from_secs_f64(wait.clamp(0.02, 1.0)) + Duration::from_millis(4)
    }

    /// The scene has to be made again because time went on.
    fn time_shows(&mut self) -> bool {
        if self.hidden {
            return false;
        }
        if self.cd.is_some() || self.disc.is_some() {
            return true;
        }
        if !matches!(self.screen, Screen::Playing | Screen::Visualizer) {
            return false; // a page has no time on it
        }
        let second = self.pb.position() as i64;
        let time = self.controls_shown() && self.second_shown != second;
        self.second_shown = second;
        let cues = self.pb.cue_ids();
        time || self.pb.cues_shown.replace(cues.clone()).as_ref() != Some(&cues)
    }

    pub(crate) fn sub_pictures_keep(&mut self, cues: &[wmp_media::SubtitleCue]) {
        let of = |url: &str| {
            url.strip_prefix("sub:")
                .is_none_or(|id| cues.iter().any(|c| c.id.to_string() == id))
        };
        self.pictures.retain(of);
    }

    pub(crate) fn sub_pictures_forget(&mut self) {
        self.sub_pictures_keep(&[]);
    }

    /// What a worker thread or the updater left.
    fn work_done(&mut self, done: Done) {
        match done {
            Done::Rip(g, notice) if self.cd.as_ref().is_some_and(|c| c.generation == g) => {
                self.cd_rip_notice(notice)
            }
            Done::CdImage(g, line) if self.cd.as_ref().is_some_and(|c| c.generation == g) => {
                self.cd_image_line(&line)
            }
            Done::Lookup(g, answer) => self.cd_lookup_answer(g, answer),
            Done::Cover(g, answer) => self.cd_cover(g, answer),
            Done::Update { asked, answer } => self.updates_answer(asked, answer),
            Done::Image(line) => self.image_line(&line),
            Done::Drives(drives) => self.drives_listed(drives),
            Done::Subtitles { plays, name, file } => {
                self.subtitles_read(plays, &name, file.map(|f| *f))
            }
            Done::Opened(opened) => self.opened(*opened),
            Done::Picture(kept) => self.picture_kept(kept),
            Done::Art(of, cover) => self.cover_read(&of, cover),
            Done::Album(folder, songs) => self.album_is(&folder, songs),
            Done::Ejected(answer) => {
                if let Err(why) = answer {
                    self.status(&why);
                }
                self.refresh_drives();
            }
            Done::Rip(..) | Done::CdImage(..) => {}
        }
    }

    /// The ops the window's own controls carry.
    pub(crate) fn own_command(&mut self, op: &str, item: &str, ask: &mut Ask) {
        match op {
            "menu" => {
                let Ok(i) = item.parse::<usize>() else { return };
                if self.menu_open == Some(i) {
                    self.menu_open = None;
                } else {
                    if i == 0 {
                        self.refresh_drives();
                    }
                    self.menu_open = Some(i);
                    let menus = menus::menu_bar(&self.menu_state());
                    if let Some(id) = menus.get(i).and_then(|m| chrome::first_entry(i, m)) {
                        ask.focus(id);
                    }
                }
            }
            "menu-item" => {
                self.menu_open = None;
                match self.menu_command(item) {
                    Some(Menu::Quit) => ask.quit(),
                    Some(command) => self.run(command),
                    None => {}
                }
            }
            "control" if self.screen == Screen::Cd && self.cd.is_some() => {
                if let Some(id) = chrome::control_of(item) {
                    self.cd_control(id);
                }
            }
            "control" => match chrome::control_of(item) {
                Some(menus::ControlId::PlayPause) => self.toggle_play(),
                Some(menus::ControlId::Stop) => self.go_home(),
                Some(menus::ControlId::Mute) => self.toggle_mute(),
                Some(menus::ControlId::Audio) => self.own_command("menu", "2", ask),
                Some(menus::ControlId::Subtitles) => self.own_command("menu", "3", ask),
                Some(menus::ControlId::Visualizer) => self.toggle_visualizer(),
                Some(menus::ControlId::Fullscreen) => self.set_fullscreen(!self.fullscreen),
                Some(menus::ControlId::Previous) => self.run(Menu::PreviousChapter),
                Some(menus::ControlId::Next) => self.run(Menu::NextChapter),
                Some(menus::ControlId::DiscMenu) => self.run(Menu::DiscRootMenu),
                Some(menus::ControlId::TitleMenu) => self.run(Menu::DiscTitleMenu),
                None => log::debug!("no control called {item}"),
            },
            crate::credits::OP => self.credits_command(item, ask),
            crate::letters::OP => self.letters_command(item),
            "small" => self.small_set(false),
            "disc-choose" => self.disc_press_selected(),
            "disc-press" => {
                if let Ok(n) = item.parse::<i64>() {
                    self.disc_press(n);
                }
            }
            "disc-pointer" => {
                if let Some((x, y)) = item
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
                {
                    self.disc_pointer(x, y);
                }
            }
            "seek" if self.screen == Screen::Cd => {
                if let Ok(fraction) = item.parse::<f64>() {
                    self.cd_seek_in_track(fraction);
                }
            }
            "seek" => {
                if let Ok(fraction) = item.parse::<f64>() {
                    if self.disc.is_some() {
                        let d = self.disc.as_ref().map_or(0.0, Disc::title_duration);
                        self.disc_seek_to(d * fraction.clamp(0.0, 1.0), false);
                    } else {
                        self.pb.seek_fraction(fraction);
                    }
                    self.sync_bar();
                }
            }
            "volume" => {
                if let Ok(percent) = item.parse::<i32>() {
                    self.set_volume(percent);
                }
            }
            other => log::debug!("nothing does {other}"),
        }
    }
}
