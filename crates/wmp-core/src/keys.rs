//! The keyboard: which key does what, as a pure function of the key, the modifiers and what is on
//! screen. The window turns its own key events into [`Key`], asks [`action_for`] (or [`cd_action_for`]
//! while the CD screen is up) and carries out the [`Action`].

use crate::later;
use crate::say;
use crate::words::tr;
use std::collections::BTreeMap;

/// A key, by what it means rather than by the toolkit's code. Letters are lower case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Digit(u8),
    Space,
    Enter,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    /// The help page, everywhere.
    F1,
    /// Renames the track the list is on.
    F2,
    MediaPlayPause,
    MediaPlay,
    MediaPause,
    MediaStop,
    MediaNext,
    MediaPrevious,
    Other,
}

impl Key {
    /// A typed character: a letter becomes lower case, a digit a [`Key::Digit`], and a space a
    /// [`Key::Space`].
    pub fn from_char(c: char) -> Key {
        match c {
            ' ' => Key::Space,
            '0'..='9' => Key::Digit(c as u8 - b'0'),
            _ => Key::Char(c.to_lowercase().next().unwrap_or(c)),
        }
    }
}

/// Something a letter key does, which the viewer can put on another one.
pub struct Bindable {
    /// What the settings call it.
    pub id: &'static str,
    pub name: &'static str,
    /// Its own key.
    pub key: char,
}

const fn on(id: &'static str, name: &'static str, key: char) -> Bindable {
    Bindable { id, name, key }
}

pub const BINDABLE: &[Bindable] = &[
    on("play", later!("Play or pause (Space does too)"), 'k'),
    on("fullscreen", later!("Full screen"), 'f'),
    on("mute", later!("Mute, or a disc's menu"), 'm'),
    on("audio", later!("Next audio track"), 'a'),
    on(
        "subtitles",
        later!("Next subtitles; stop on the CD screen"),
        's',
    ),
    on("next", later!("Next chapter, file or track"), 'n'),
    on("previous", later!("Previous chapter, file or track"), 'p'),
    on("title", later!("A disc's title menu"), 't'),
    on("visualizer", later!("Visualizer"), 'v'),
    on("slower", later!("Slower"), '['),
    on("faster", later!("Faster"), ']'),
    on("normal", later!("Usual speed"), '\\'),
    on("frameBack", later!("One picture back"), ','),
    on("frameForward", later!("One picture forward"), '.'),
    on(
        "part",
        later!("Repeat a part: from here, to here, stop"),
        'l',
    ),
    on("subtitlesEarlier", later!("Subtitles earlier"), 'g'),
    on("subtitlesLater", later!("Subtitles later"), 'h'),
    on("shape", later!("Picture shape"), 'z'),
    on("keep", later!("Keep this picture"), 'c'),
    on("small", later!("Small window"), 'b'),
    on("onTop", later!("Window over the others"), 'o'),
    on("queue", later!("Queue"), 'u'),
    on("details", later!("Details of the file"), 'i'),
];

/// The keys that are always the same, by what they are for: the key, and what it does. The Keys and Help pages show them.
pub const FIXED: &[(&str, &[(&str, &str)])] = &[
    (
        later!("Always the same"),
        &[
            (later!("Space"), later!("Play or pause")),
            (later!("Left and Right"), later!("Back and forward")),
            (later!("Up and Down"), later!("Volume")),
            (
                later!("Numbers"),
                later!("A tenth of the way per number, or a disc's chapter"),
            ),
            (
                later!("Page Down, Page Up"),
                later!("Next and previous, as N and P"),
            ),
            (
                later!("Escape"),
                later!("Leave full screen, close, go back"),
            ),
            (later!("Two presses on the picture"), later!("Full screen")),
            ("F1", later!("This help")),
            (
                later!("Ctrl+O, Ctrl+Shift+O"),
                later!("Open a file, a folder"),
            ),
            (later!("Ctrl+I"), later!("Make a disc image")),
            (later!("Ctrl+R"), "WittyRemote"),
            (later!("Ctrl+Comma"), later!("Settings")),
            (later!("Ctrl+W, Ctrl+Q"), later!("Close what plays, quit")),
        ],
    ),
    (
        later!("In a disc's menu"),
        &[
            (later!("Arrows and Enter"), later!("Choose")),
            (later!("Backspace"), later!("Back")),
            (later!("Numbers"), later!("The disc's own numbers")),
        ],
    ),
    (
        later!("On the CD screen"),
        &[
            ("S", later!("Stop")),
            ("E", later!("Visuals under the tracks")),
            ("F2", later!("Change the name of a track")),
        ],
    ),
    (
        later!("With the visualizer over the whole screen"),
        &[
            (later!("Left and Right"), later!("Another effect")),
            ("R", later!("Any effect")),
            ("S", later!("Keep this one as a favourite")),
            ("+ and -", later!("Stronger and weaker")),
        ],
    ),
    (
        later!("On a controller"),
        &[
            (
                later!("Left button"),
                later!("To the controls and the menus"),
            ),
            (
                later!("Top button"),
                later!("Next subtitles, a disc's menu, or letters to type"),
            ),
            (later!("Shoulder buttons"), later!("Next and previous")),
            (later!("Triggers"), later!("Back and forward")),
            (later!("Start"), later!("Play or pause")),
            (later!("Right stick"), later!("Full screen")),
        ],
    ),
];

/// Keys that are something else's for good: the visualizer's and the CD screen's own.
const TAKEN: &str = "+-=_er";

/// The key something is on now.
pub fn key_of(chosen: &BTreeMap<String, char>, what: &Bindable) -> char {
    chosen.get(what.id).copied().unwrap_or(what.key)
}

/// Puts something on another key. A key that can't be one, or has something else on it, is refused in words.
pub fn bind(chosen: &mut BTreeMap<String, char>, id: &str, key: char) -> Result<(), String> {
    let what = BINDABLE
        .iter()
        .find(|b| b.id == id)
        .ok_or(tr("There is no such key to change."))?;
    let key = key.to_lowercase().next().unwrap_or(key);
    if key.is_whitespace() || key.is_control() || key.is_ascii_digit() || TAKEN.contains(key) {
        return Err(tr("That key has its own use in the player. Press another one.").into());
    }
    if let Some(other) = BINDABLE
        .iter()
        .find(|b| b.id != id && key_of(chosen, b) == key)
    {
        return Err(say!(
            "That key is for \"{name}\". Press another one, or change that one first.",
            name = tr(other.name)
        ));
    }
    if key == what.key {
        chosen.remove(id);
    } else {
        chosen.insert(id.into(), key);
    }
    Ok(())
}

/// The key as the rest of this file knows it: one the viewer put something on is that thing's own key, and a key whose
/// use went elsewhere does nothing.
pub fn translate(chosen: &BTreeMap<String, char>, key: Key) -> Key {
    let Key::Char(c) = key else { return key };
    if let Some(what) = BINDABLE.iter().find(|b| chosen.get(b.id) == Some(&c)) {
        return Key::Char(what.key);
    }
    let gone = BINDABLE
        .iter()
        .any(|b| b.key == c && chosen.contains_key(b.id));
    if gone { Key::Other } else { key }
}

/// A key as a page names it.
pub fn key_name(key: char) -> String {
    key.to_uppercase().collect()
}

/// Modifier keys. On macOS the window reports Command as `ctrl`: the shortcuts are the platform's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
        meta: false,
    };
    pub const CTRL: Mods = Mods {
        ctrl: true,
        shift: false,
        alt: false,
        meta: false,
    };
    pub const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        alt: false,
        meta: false,
    };

    fn any_command(&self) -> bool {
        self.ctrl || self.alt || self.meta
    }
}

/// What has the keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Focus {
    /// The picture, or nothing in particular.
    #[default]
    Picture,
    /// A slider keeps the arrows, Home and End.
    Slider,
    /// A button keeps Space and Enter.
    Button,
    /// One of a disc menu's buttons, which Space and Enter press for the disc.
    DiscButton,
    /// The start page keeps every key.
    StartPage,
    /// The message box over the picture keeps every key but Escape.
    Message,
    /// The CD screen's list of tracks.
    TrackList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Player,
    Cd,
}

/// What is on screen, as far as keys care.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Context {
    pub screen: Screen,
    pub focus: Focus,
    pub fullscreen: bool,
    pub disc_active: bool,
    /// A disc's menu is showing, so the arrows move its selection.
    pub in_menu: bool,
    /// A disc's pop-up menu is open, so Escape closes it.
    pub popup_open: bool,
    pub message_visible: bool,
    pub has_media: bool,
    /// A file has chapters, or the queue something beside it, for Next and Previous to go to.
    pub steps: bool,
    /// The media has a known length, so a number key can jump a tenth of the way.
    pub duration_known: bool,
    pub visualizer_showing: bool,
    /// The visualizer has the focus (it always has the keys while full screen).
    pub visualizer_focused: bool,
    // The CD screen.
    /// A track's stream is open, so the arrows seek.
    pub cd_stream_open: bool,
    pub cd_effects_showing: bool,
    pub cd_effects_focused: bool,
    pub cd_visual_full: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// The visualizer's own keys while it has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualizerKey {
    PreviousEffect,
    NextEffect,
    Random,
    Favourite,
    Stronger,
    Weaker,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// The key is the window's but there is nothing to do with it now.
    Nothing,
    TogglePlay,
    /// Stop and go back to the start page.
    Stop,
    /// Seconds, in a disc or a file.
    SeekBy(f64),
    /// Steps of volume, in percent.
    VolumeBy(i32),
    DiscMove(Direction),
    DiscPressSelected,
    ToggleFullscreen,
    LeaveFullscreen,
    DismissMessage,
    DiscBack,
    DiscTogglePopup,
    DiscTitleMenu,
    /// Each in a disc: next and previous chapter.
    NextChapter,
    PrevChapter,
    /// On a disc, a number key is the disc's own digit (a chapter, a menu number).
    DiscDigit(u8),
    /// On a file, a number key goes this many tenths of the way through.
    SeekTenths(u8),
    ToggleMute,
    CycleAudio,
    CycleSubtitle,
    ToggleVisualizer,
    Visualizer(VisualizerKey),
    // A file that plays.
    Slower,
    Faster,
    NormalSpeed,
    /// One picture on or back, standing still.
    Frame {
        forward: bool,
    },
    /// From here, to here, and no more: the part that is played over and over.
    RepeatPart,
    SubtitlesEarlier,
    SubtitlesLater,
    /// The next of the picture's shapes.
    NextShape,
    KeepPicture,
    SmallWindow,
    ToggleOnTop,
    ShowQueue,
    ShowDetails,
    ShowHelp,
    // Menu shortcuts.
    OpenFile,
    OpenFolder,
    MakeImage,
    OpenSettings,
    CloseMedia,
    Quit,
    ShowRemote,
    // The CD screen.
    CdTogglePlay,
    CdNext,
    CdPrevious,
    CdStop,
    CdToggleVisuals,
    CdToggleEffects,
    /// F2 on a track of the list: its name.
    CdRename,
}

/// The shortcuts of the menus: Ctrl+O, Ctrl+Shift+O, Ctrl+I, Ctrl+, Ctrl+W, Ctrl+Q and Ctrl+R.
pub fn shortcut_action(key: Key, mods: Mods) -> Option<Action> {
    if !mods.ctrl || mods.alt || mods.meta {
        return None;
    }
    match (key, mods.shift) {
        (Key::Char('o'), false) => Some(Action::OpenFile),
        (Key::Char('o'), true) => Some(Action::OpenFolder),
        (Key::Char('i'), false) => Some(Action::MakeImage),
        (Key::Char(','), false) => Some(Action::OpenSettings),
        (Key::Char('w'), false) => Some(Action::CloseMedia),
        (Key::Char('q'), false) => Some(Action::Quit),
        (Key::Char('r'), false) => Some(Action::ShowRemote),
        _ => None,
    }
}

fn visualizer_key(key: Key) -> Option<VisualizerKey> {
    Some(match key {
        Key::Left => VisualizerKey::PreviousEffect,
        Key::Right => VisualizerKey::NextEffect,
        Key::Char('r') => VisualizerKey::Random,
        Key::Char('s') => VisualizerKey::Favourite,
        Key::Char('+') | Key::Char('=') => VisualizerKey::Stronger,
        Key::Char('-') | Key::Char('_') => VisualizerKey::Weaker,
        _ => return None,
    })
}

/// What a key does. `None` means it isn't one of the window's keys and is left for the rest of the
/// program (a focused control, a menu, the system).
pub fn action_for(key: Key, mods: Mods, ctx: &Context) -> Option<Action> {
    if mods.any_command() {
        // Menu accelerators.
        return shortcut_action(key, mods);
    }
    if key == Key::F1 {
        return (ctx.focus != Focus::Message).then_some(Action::ShowHelp);
    }
    if ctx.screen == Screen::Cd {
        return cd_action_for(key, mods, ctx);
    }
    // The focused control keeps what it needs: arrows on the sliders, Space and Enter on a button, every
    // key on the start page, and every key but Escape in the message box.
    let arrow = matches!(
        key,
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End
    );
    let activate = matches!(key, Key::Space | Key::Enter);
    match ctx.focus {
        Focus::Slider if arrow => return None,
        Focus::Button if activate => return None,
        Focus::StartPage => return None,
        Focus::Message if key != Key::Escape => return None,
        _ => {}
    }
    // On the picture, or on the whole screen, the visualizer's own keys come first: the arrows change effect.
    if ctx.visualizer_showing
        && (ctx.fullscreen || ctx.visualizer_focused)
        && let Some(v) = visualizer_key(key)
    {
        return Some(Action::Visualizer(v));
    }
    let disc = ctx.disc_active;
    let file = ctx.has_media && !disc;
    match key {
        Key::Char('[') => file.then_some(Action::Slower),
        Key::Char(']') => file.then_some(Action::Faster),
        Key::Char('\\') => file.then_some(Action::NormalSpeed),
        Key::Char(',') => ctx.has_media.then_some(Action::Frame { forward: false }),
        Key::Char('.') => ctx.has_media.then_some(Action::Frame { forward: true }),
        Key::Char('l') => file.then_some(Action::RepeatPart),
        Key::Char('g') => file.then_some(Action::SubtitlesEarlier),
        Key::Char('h') => file.then_some(Action::SubtitlesLater),
        Key::Char('z') => ctx.has_media.then_some(Action::NextShape),
        Key::Char('c') => ctx.has_media.then_some(Action::KeepPicture),
        Key::Char('b') => ctx.has_media.then_some(Action::SmallWindow),
        Key::Char('i') => ctx.has_media.then_some(Action::ShowDetails),
        Key::Char('o') => Some(Action::ToggleOnTop),
        Key::Char('u') => Some(Action::ShowQueue),
        Key::Char('v') => Some(Action::ToggleVisualizer),
        Key::Up | Key::Down | Key::Left | Key::Right => {
            if ctx.disc_active && ctx.in_menu {
                return Some(Action::DiscMove(match key {
                    Key::Up => Direction::Up,
                    Key::Down => Direction::Down,
                    Key::Left => Direction::Left,
                    _ => Direction::Right,
                }));
            }
            Some(match key {
                Key::Up => Action::VolumeBy(5),
                Key::Down => Action::VolumeBy(-5),
                Key::Right if ctx.has_media => Action::SeekBy(10.0),
                Key::Left if ctx.has_media => Action::SeekBy(-10.0),
                _ => Action::Nothing,
            })
        }
        Key::Enter => (disc && ctx.in_menu).then_some(Action::DiscPressSelected),
        Key::Space | Key::Char('k') | Key::MediaPlayPause | Key::MediaPlay | Key::MediaPause => {
            Some(Action::TogglePlay)
        }
        Key::MediaStop => Some(Action::Stop),
        Key::Char('f') => Some(Action::ToggleFullscreen),
        Key::Escape => {
            if disc && ctx.popup_open {
                Some(Action::DiscBack)
            } else if ctx.message_visible {
                Some(Action::DismissMessage)
            } else if ctx.fullscreen {
                Some(Action::LeaveFullscreen)
            } else {
                None
            }
        }
        Key::Char('m') => Some(if disc {
            Action::DiscTogglePopup
        } else {
            Action::ToggleMute
        }),
        Key::Char('t') => disc.then_some(Action::DiscTitleMenu),
        Key::Char('a') => Some(Action::CycleAudio),
        Key::Char('s') => Some(Action::CycleSubtitle),
        Key::Char('n') | Key::PageDown | Key::MediaNext => {
            (disc || ctx.steps).then_some(Action::NextChapter)
        }
        Key::Char('p') | Key::PageUp | Key::MediaPrevious => {
            (disc || ctx.steps).then_some(Action::PrevChapter)
        }
        Key::Backspace => disc.then_some(Action::DiscBack),
        Key::Digit(d) => {
            if disc {
                Some(Action::DiscDigit(d))
            } else if ctx.has_media && ctx.duration_known {
                Some(Action::SeekTenths(d))
            } else if ctx.has_media {
                Some(Action::Nothing)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The CD screen's keys: Space plays unless a button or the list has it, K plays, N and P move between
/// tracks, S stops, V the visuals over the whole window, E the visuals on the screen, the arrows seek and change the
/// volume unless a slider or the list has them, F2 renames the track the list is on, and Escape leaves full screen.
pub fn cd_action_for(key: Key, mods: Mods, ctx: &Context) -> Option<Action> {
    if mods.any_command() {
        return shortcut_action(key, mods);
    }
    if key == Key::Escape && ctx.fullscreen {
        return Some(Action::LeaveFullscreen);
    }
    // On its picture, the effects' own keys come first: the arrows change effect.
    if ctx.cd_effects_showing
        && (ctx.cd_visual_full || ctx.cd_effects_focused)
        && let Some(v) = visualizer_key(key)
    {
        return Some(Action::Visualizer(v));
    }
    let on_slider = ctx.focus == Focus::Slider;
    let on_button = matches!(ctx.focus, Focus::Button | Focus::DiscButton);
    let on_list = ctx.focus == Focus::TrackList;
    match key {
        Key::F2 => on_list.then_some(Action::CdRename),
        Key::Space => (!(on_button || on_list)).then_some(Action::CdTogglePlay),
        Key::Char('k') | Key::MediaPlayPause | Key::MediaPlay | Key::MediaPause => {
            Some(Action::CdTogglePlay)
        }
        Key::Char('n') | Key::MediaNext => Some(Action::CdNext),
        Key::Char('p') | Key::MediaPrevious => Some(Action::CdPrevious),
        Key::Char('s') | Key::MediaStop => Some(Action::CdStop),
        Key::Char('v') => Some(Action::CdToggleVisuals),
        Key::Char('e') => Some(Action::CdToggleEffects),
        Key::Left | Key::Right => {
            if on_slider || on_list {
                return None;
            }
            Some(if ctx.cd_stream_open {
                Action::SeekBy(if key == Key::Left { -10.0 } else { 10.0 })
            } else {
                Action::Nothing
            })
        }
        Key::Up | Key::Down => {
            if on_slider || on_list {
                return None;
            }
            Some(Action::VolumeBy(if key == Key::Up { 5 } else { -5 }))
        }
        _ => None,
    }
}

/// A seek bar's own keys when it has the focus: ten seconds either way, the start, ten seconds
/// before the end. `now` and `duration` are in seconds; the answer is where to go.
pub fn seek_bar_key(key: Key, now: f64, duration: f64) -> Option<f64> {
    match key {
        Key::Left => Some((now - 10.0).max(0.0)),
        Key::Right => Some(now + 10.0),
        Key::Home => Some(0.0),
        Key::End => Some((duration - 10.0).max(0.0)),
        _ => None,
    }
}

/// The volume after a change of `step` percent, kept between 0 and 100.
pub fn stepped_volume(current: i32, step: i32) -> i32 {
    (current + step).clamp(0, 100)
}

/// The position a number key goes to: a tenth of the way per key.
pub fn tenths_position(duration: f64, digit: u8) -> f64 {
    duration * f64::from(digit) / 10.0
}

/// WittyRemote's keys, by what each does on the player: either a key of the keyboard, a move on the
/// disc, or something the remote has of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RemoteCommand {
    Key(Key),
    TopMenu,
    Menu,
    /// Next camera angle, if the disc has more than one.
    Angle,
    CycleAudio,
    CycleSubtitle,
    TogglePlay,
    Stop,
    /// Seconds to move.
    SeekBy(f64),
}

/// What a key of WittyRemote does. `None` for a key this player can't send to a disc.
pub fn remote_command(key: &str) -> Option<RemoteCommand> {
    use RemoteCommand::*;
    Some(match key {
        "topMenu" => TopMenu,
        "menu" => Menu,
        "angle" => Angle,
        "audio" => CycleAudio,
        "subtitle" => CycleSubtitle,
        "play" | "pause" => TogglePlay,
        "stop" | "eject" => Stop,
        "back" => SeekBy(-10.0),
        "forward" => SeekBy(30.0),
        "up" => Key(self::Key::Up),
        "down" => Key(self::Key::Down),
        "left" => Key(self::Key::Left),
        "right" => Key(self::Key::Right),
        "enter" => Key(self::Key::Enter),
        "previous" => Key(self::Key::Char('p')),
        "next" => Key(self::Key::Char('n')),
        "return" => Key(self::Key::Backspace),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
            Key(self::Key::Digit(k.as_bytes()[0] - b'0'))
        }
        _ => return None,
    })
}

/// The status line when the remote has no use for a key.
pub fn remote_unusable(key: &str) -> String {
    say!("This player can't send the {key} key to a disc.", key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> Context {
        Context {
            has_media: true,
            duration_known: true,
            ..Context::default()
        }
    }

    fn disc() -> Context {
        Context {
            has_media: true,
            disc_active: true,
            ..Context::default()
        }
    }

    fn k(c: char) -> Key {
        Key::from_char(c)
    }

    fn press(key: Key, ctx: &Context) -> Option<Action> {
        action_for(key, Mods::NONE, ctx)
    }

    // Was: tests/tst_core.cpp:windowKeyboard (the keys; the track notices are in the menus module)
    #[test]
    fn window_keyboard() {
        let ctx = file();
        // Space pauses and plays, as K and the media keys do.
        for key in [
            Key::Space,
            k('k'),
            Key::MediaPlayPause,
            Key::MediaPlay,
            Key::MediaPause,
        ] {
            assert_eq!(press(key, &ctx), Some(Action::TogglePlay), "{key:?}");
        }
        assert_eq!(press(Key::MediaStop, &ctx), Some(Action::Stop));
        // Right goes forward, S turns the subtitles on, A moves to the next audio track.
        assert_eq!(press(Key::Right, &ctx), Some(Action::SeekBy(10.0)));
        assert_eq!(press(Key::Left, &ctx), Some(Action::SeekBy(-10.0)));
        assert_eq!(press(k('s'), &ctx), Some(Action::CycleSubtitle));
        assert_eq!(press(k('a'), &ctx), Some(Action::CycleAudio));
        assert_eq!(press(Key::Up, &ctx), Some(Action::VolumeBy(5)));
        assert_eq!(press(Key::Down, &ctx), Some(Action::VolumeBy(-5)));
        assert_eq!(press(k('f'), &ctx), Some(Action::ToggleFullscreen));
        assert_eq!(press(k('m'), &ctx), Some(Action::ToggleMute));
        assert_eq!(press(k('v'), &ctx), Some(Action::ToggleVisualizer));
        // A number goes a tenth of the way per key.
        assert_eq!(press(Key::Digit(3), &ctx), Some(Action::SeekTenths(3)));
        assert_eq!(tenths_position(200.0, 3), 60.0);
        // Keys it doesn't use are left for the rest of the program.
        assert_eq!(press(k('q'), &ctx), None);
        assert_eq!(press(Key::Enter, &ctx), None);
        assert_eq!(press(Key::Escape, &ctx), None);
        // Nothing open: the arrows are still the window's, with nothing to do.
        assert_eq!(
            press(Key::Right, &Context::default()),
            Some(Action::Nothing)
        );
        assert_eq!(press(Key::Digit(5), &Context::default()), None);
        assert_eq!(
            press(
                Key::Digit(5),
                &Context {
                    has_media: true,
                    ..Context::default()
                }
            ),
            Some(Action::Nothing)
        );
    }

    #[test]
    fn disc_keys() {
        let mut ctx = disc();
        assert_eq!(press(k('n'), &ctx), Some(Action::NextChapter));
        assert_eq!(press(Key::PageDown, &ctx), Some(Action::NextChapter));
        assert_eq!(press(Key::MediaNext, &ctx), Some(Action::NextChapter));
        assert_eq!(press(k('p'), &ctx), Some(Action::PrevChapter));
        assert_eq!(press(Key::PageUp, &ctx), Some(Action::PrevChapter));
        assert_eq!(press(Key::MediaPrevious, &ctx), Some(Action::PrevChapter));
        assert_eq!(press(Key::Digit(7), &ctx), Some(Action::DiscDigit(7)));
        assert_eq!(press(k('m'), &ctx), Some(Action::DiscTogglePopup));
        assert_eq!(press(k('t'), &ctx), Some(Action::DiscTitleMenu));
        assert_eq!(press(Key::Backspace, &ctx), Some(Action::DiscBack));
        // The arrows move in the disc's menu; outside one they seek and set the volume.
        assert_eq!(press(Key::Enter, &ctx), None);
        assert_eq!(press(Key::Up, &ctx), Some(Action::VolumeBy(5)));
        ctx.in_menu = true;
        assert_eq!(press(Key::Up, &ctx), Some(Action::DiscMove(Direction::Up)));
        assert_eq!(
            press(Key::Right, &ctx),
            Some(Action::DiscMove(Direction::Right))
        );
        assert_eq!(press(Key::Enter, &ctx), Some(Action::DiscPressSelected));
        ctx.popup_open = true;
        assert_eq!(press(Key::Escape, &ctx), Some(Action::DiscBack));
    }

    // Was: tests/tst_core.cpp:chapterButtonsAreForDiscs (keys side: chapter keys are a disc's)
    #[test]
    fn chapter_keys_are_for_discs() {
        let ctx = file();
        for key in [
            k('n'),
            k('p'),
            Key::PageDown,
            Key::PageUp,
            Key::MediaNext,
            Key::MediaPrevious,
            k('t'),
            Key::Backspace,
        ] {
            assert_eq!(press(key, &ctx), None, "{key:?}");
        }
    }

    #[test]
    fn escape_goes_in_order() {
        let mut ctx = Context {
            fullscreen: true,
            message_visible: true,
            ..file()
        };
        assert_eq!(press(Key::Escape, &ctx), Some(Action::DismissMessage));
        ctx.message_visible = false;
        assert_eq!(press(Key::Escape, &ctx), Some(Action::LeaveFullscreen));
        ctx.fullscreen = false;
        assert_eq!(press(Key::Escape, &ctx), None);
    }

    #[test]
    fn visualizer_keys_come_first() {
        let mut ctx = Context {
            visualizer_showing: true,
            ..file()
        };
        // Not focused and not full screen: the usual keys.
        assert_eq!(press(Key::Right, &ctx), Some(Action::SeekBy(10.0)));
        assert_eq!(press(k('s'), &ctx), Some(Action::CycleSubtitle));
        ctx.visualizer_focused = true;
        assert_eq!(
            press(Key::Right, &ctx),
            Some(Action::Visualizer(VisualizerKey::NextEffect))
        );
        assert_eq!(
            press(Key::Left, &ctx),
            Some(Action::Visualizer(VisualizerKey::PreviousEffect))
        );
        assert_eq!(
            press(k('r'), &ctx),
            Some(Action::Visualizer(VisualizerKey::Random))
        );
        assert_eq!(
            press(k('s'), &ctx),
            Some(Action::Visualizer(VisualizerKey::Favourite))
        );
        assert_eq!(
            press(Key::Char('+'), &ctx),
            Some(Action::Visualizer(VisualizerKey::Stronger))
        );
        assert_eq!(
            press(Key::Char('-'), &ctx),
            Some(Action::Visualizer(VisualizerKey::Weaker))
        );
        assert_eq!(press(k('v'), &ctx), Some(Action::ToggleVisualizer));
        ctx.visualizer_focused = false;
        ctx.fullscreen = true;
        assert_eq!(
            press(Key::Left, &ctx),
            Some(Action::Visualizer(VisualizerKey::PreviousEffect))
        );
    }

    #[test]
    fn focused_controls_keep_their_keys() {
        let mut ctx = file();
        ctx.focus = Focus::Slider;
        assert_eq!(press(Key::Left, &ctx), None);
        assert_eq!(press(Key::Space, &ctx), Some(Action::TogglePlay));
        ctx.focus = Focus::Button;
        assert_eq!(press(Key::Space, &ctx), None);
        assert_eq!(press(Key::Left, &ctx), Some(Action::SeekBy(-10.0)));
        ctx.focus = Focus::StartPage;
        assert_eq!(press(k('f'), &ctx), None);
        ctx.focus = Focus::Message;
        assert_eq!(press(k('f'), &ctx), None);
        ctx.message_visible = true;
        assert_eq!(press(Key::Escape, &ctx), Some(Action::DismissMessage));
        // A disc's own menu buttons are pressed by the window, so they don't keep Space.
        ctx.focus = Focus::DiscButton;
        assert_eq!(press(Key::Space, &ctx), Some(Action::TogglePlay));
    }

    #[test]
    fn menu_shortcuts() {
        let ctx = Context::default();
        let a = |key, mods| action_for(key, mods, &ctx);
        assert_eq!(a(k('o'), Mods::CTRL), Some(Action::OpenFile));
        assert_eq!(a(k('o'), Mods::CTRL_SHIFT), Some(Action::OpenFolder));
        assert_eq!(a(k('i'), Mods::CTRL), Some(Action::MakeImage));
        assert_eq!(a(Key::Char(','), Mods::CTRL), Some(Action::OpenSettings));
        assert_eq!(a(k('w'), Mods::CTRL), Some(Action::CloseMedia));
        assert_eq!(a(k('q'), Mods::CTRL), Some(Action::Quit));
        assert_eq!(a(k('r'), Mods::CTRL), Some(Action::ShowRemote));
        // A command key with a plain key's letter is no plain key.
        assert_eq!(a(k('f'), Mods::CTRL), None);
        assert_eq!(
            a(
                k('k'),
                Mods {
                    alt: true,
                    ..Mods::NONE
                }
            ),
            None
        );
        // Shift alone doesn't stop a key (capital letters, plus).
        assert_eq!(
            a(
                k('A'),
                Mods {
                    shift: true,
                    ..Mods::NONE
                }
            ),
            Some(Action::CycleAudio)
        );
    }

    #[test]
    fn cd_screen_keys() {
        let ctx = Context {
            screen: Screen::Cd,
            cd_stream_open: true,
            ..Context::default()
        };
        let cd = |key, ctx: &Context| action_for(key, Mods::NONE, ctx);
        assert_eq!(cd(Key::Space, &ctx), Some(Action::CdTogglePlay));
        assert_eq!(cd(k('k'), &ctx), Some(Action::CdTogglePlay));
        assert_eq!(cd(k('n'), &ctx), Some(Action::CdNext));
        assert_eq!(cd(k('p'), &ctx), Some(Action::CdPrevious));
        assert_eq!(cd(k('s'), &ctx), Some(Action::CdStop));
        assert_eq!(cd(k('v'), &ctx), Some(Action::CdToggleVisuals));
        assert_eq!(cd(k('e'), &ctx), Some(Action::CdToggleEffects));
        assert_eq!(cd(Key::Right, &ctx), Some(Action::SeekBy(10.0)));
        assert_eq!(cd(Key::Down, &ctx), Some(Action::VolumeBy(-5)));
        let closed = Context {
            cd_stream_open: false,
            ..ctx
        };
        assert_eq!(cd(Key::Left, &closed), Some(Action::Nothing));
        let on_list = Context {
            focus: Focus::TrackList,
            ..ctx
        };
        assert_eq!(
            (
                cd(Key::Space, &on_list),
                cd(Key::Left, &on_list),
                cd(Key::Up, &on_list)
            ),
            (None, None, None)
        );
        assert_eq!(
            (cd(Key::F2, &on_list), cd(Key::F2, &ctx)),
            (Some(Action::CdRename), None)
        );
        // Away from the list, Space plays and the arrows seek and change the volume.
        let on_picture = Context {
            focus: Focus::Picture,
            ..ctx
        };
        assert_eq!(
            (cd(Key::Space, &on_picture), cd(Key::Up, &on_picture)),
            (Some(Action::CdTogglePlay), Some(Action::VolumeBy(5)))
        );
        let on_slider = Context {
            focus: Focus::Slider,
            ..ctx
        };
        assert_eq!(
            (
                cd(Key::Left, &on_slider),
                cd(Key::Down, &on_slider),
                cd(Key::Space, &on_slider)
            ),
            (None, None, Some(Action::CdTogglePlay))
        );
        // On the screen's own visuals with the focus, the arrows change the style.
        let fx_here = Context {
            cd_effects_showing: true,
            cd_effects_focused: true,
            ..on_picture
        };
        assert_eq!(
            cd(Key::Right, &fx_here),
            Some(Action::Visualizer(VisualizerKey::NextEffect))
        );
        let on_button = Context {
            focus: Focus::Button,
            ..ctx
        };
        assert_eq!(cd(Key::Space, &on_button), None);
        assert_eq!(
            cd(
                Key::Escape,
                &Context {
                    fullscreen: true,
                    ..ctx
                }
            ),
            Some(Action::LeaveFullscreen)
        );
        assert_eq!(cd(Key::Escape, &ctx), None);
        let fx = Context {
            cd_effects_showing: true,
            cd_visual_full: true,
            ..ctx
        };
        assert_eq!(
            cd(Key::Left, &fx),
            Some(Action::Visualizer(VisualizerKey::PreviousEffect))
        );
        assert_eq!(cd(k('q'), &ctx), None);
    }

    #[test]
    fn seek_bar_and_volume() {
        assert_eq!(seek_bar_key(Key::Left, 5.0, 100.0), Some(0.0));
        assert_eq!(seek_bar_key(Key::Right, 5.0, 100.0), Some(15.0));
        assert_eq!(seek_bar_key(Key::Home, 5.0, 100.0), Some(0.0));
        assert_eq!(seek_bar_key(Key::End, 5.0, 100.0), Some(90.0));
        assert_eq!(seek_bar_key(Key::Up, 5.0, 100.0), None);
        assert_eq!(stepped_volume(98, 5), 100);
        assert_eq!(stepped_volume(2, -5), 0);
    }

    #[test]
    fn remote_keys() {
        assert_eq!(remote_command("topMenu"), Some(RemoteCommand::TopMenu));
        assert_eq!(remote_command("forward"), Some(RemoteCommand::SeekBy(30.0)));
        assert_eq!(remote_command("back"), Some(RemoteCommand::SeekBy(-10.0)));
        assert_eq!(remote_command("7"), Some(RemoteCommand::Key(Key::Digit(7))));
        assert_eq!(
            remote_command("return"),
            Some(RemoteCommand::Key(Key::Backspace))
        );
        assert_eq!(remote_command("red"), None);
        assert_eq!(
            remote_unusable("red"),
            "This player can't send the red key to a disc."
        );
    }

    #[test]
    fn a_files_own_keys() {
        let go = |key, ctx: &Context| action_for(k(key), Mods::NONE, ctx);
        assert_eq!(go('[', &file()), Some(Action::Slower));
        assert_eq!(go('\\', &file()), Some(Action::NormalSpeed));
        assert_eq!(go('h', &file()), Some(Action::SubtitlesLater));
        assert_eq!(go('.', &file()), Some(Action::Frame { forward: true }));
        assert_eq!(go(',', &disc()), Some(Action::Frame { forward: false }));
        assert_eq!(go('l', &file()), Some(Action::RepeatPart));
        assert_eq!(go('l', &disc()), None);
        assert_eq!(go('[', &disc()), None, "a disc has its own time");
        assert_eq!(go('c', &disc()), Some(Action::KeepPicture));
        assert_eq!(go('c', &Context::default()), None);
        assert_eq!(go('n', &file()), None);
        let steps = Context {
            steps: true,
            ..file()
        };
        assert_eq!(go('n', &steps), Some(Action::NextChapter));
        assert_eq!(go('p', &steps), Some(Action::PrevChapter));
    }

    #[test]
    fn every_key_that_can_be_changed_does_something_and_is_there_once() {
        for b in BINDABLE {
            let steps = Context {
                steps: true,
                ..file()
            };
            assert!(
                action_for(k(b.key), Mods::NONE, &steps).is_some()
                    || action_for(k(b.key), Mods::NONE, &disc()).is_some(),
                "{}",
                b.id
            );
            let same = |o: &&Bindable| o.id == b.id || o.key == b.key;
            assert_eq!(BINDABLE.iter().filter(same).count(), 1, "{}", b.id);
            assert!(!TAKEN.contains(b.key), "{}", b.id);
        }
    }

    #[test]
    fn a_key_is_changed_and_one_in_use_is_refused() {
        let mut keys = BTreeMap::new();
        assert!(
            bind(&mut keys, "play", 'f')
                .unwrap_err()
                .contains("Full screen")
        );
        for bad in ['5', ' ', '+', 'e'] {
            assert!(bind(&mut keys, "play", bad).is_err(), "{bad:?}");
        }
        assert!(bind(&mut keys, "nothing", 'x').is_err());
        assert!(keys.is_empty(), "a refusal changes nothing");
        bind(&mut keys, "play", 'X').unwrap();
        assert_eq!(translate(&keys, Key::Char('x')), Key::Char('k'));
        assert_eq!(translate(&keys, Key::Char('k')), Key::Other);
        assert_eq!(translate(&keys, Key::Space), Key::Space);
        // K is free now, for something else.
        bind(&mut keys, "fullscreen", 'k').unwrap();
        assert_eq!(translate(&keys, Key::Char('k')), Key::Char('f'));
        assert!(bind(&mut keys, "play", 'k').is_err());
        bind(&mut keys, "fullscreen", 'f').unwrap();
        bind(&mut keys, "play", 'k').unwrap();
        assert!(keys.is_empty(), "back as they were");
    }
}
