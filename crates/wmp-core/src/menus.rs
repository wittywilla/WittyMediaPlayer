//! The menu bar as data: File, Playback, Audio, Subtitles, Disc, View and Help, built from the player's
//! state, with labels, enabled and checked states and shortcut hints. The window draws them and turns a
//! chosen entry's [`Command`] into what it does.

use crate::disc_guide::{DiscGuide, MAX_CHOICES, lower_first, upper_first};
use crate::disc_memory::DiscPick;
use crate::later;
use crate::say;
use crate::subtitles::language_name;
use crate::video::format_time;
use crate::words::tr;

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    OpenFile,
    OpenFolder,
    OpenDrive(String),
    OpenRecent(String),
    ClearRecent,
    MakeImage,
    Settings,
    Close,
    Quit,
    TogglePlay,
    SeekBack,
    SeekForward,
    PreviousChapter,
    NextChapter,
    VolumeUp,
    VolumeDown,
    SelectAudio(i32),
    SelectSubtitle {
        id: i32,
        external: bool,
    },
    DiscRootMenu,
    DiscTitleMenu,
    DiscResume,
    PlayMainFeature,
    WhyThis,
    DiscGuidePage,
    DiscHealthPage,
    MakeThisTheFeature,
    ForgetChosenFeature,
    SkipClip,
    PlayTitle(i32),
    /// A choice of the disc guide by id: an episode, or "play all".
    ChooseGuide(String),
    /// A version of the film: chosen, and kept as the viewer's main feature unless it is the engine's pick.
    ChooseVersion {
        id: String,
        title: i32,
        label: String,
        main: bool,
    },
    PlayChapter(usize),
    SwitchAngle(i32),
    ToggleObeyLocks,
    ToggleForcedCaptions,
    ToggleFullscreen,
    ToggleVisualizer,
    ShowLook,
    ShowRemote,
    /// Files that go at the end of the queue.
    AddToQueue,
    ShowQueue,
    /// The page of the album that plays.
    ShowAlbum,
    ShowDetails,
    /// Times the usual speed.
    Speed(f64),
    FrameBack,
    FrameForward,
    /// The part that is played over and over starts here, ends here, or is one no more.
    RepeatFrom,
    RepeatTo,
    RepeatOff,
    /// The sound comes this many milliseconds later; `None` is as the file has it.
    SoundBy(Option<i64>),
    SubtitlesBy(Option<i64>),
    AddSubtitles,
    SubtitleLook,
    KeepPicture,
    /// One of [`crate::options::SHAPES`].
    Shape(String),
    SmallWindow,
    ToggleOnTop,
    /// On with a disc from where it was left.
    DiscGoOn,
    ShowHelp,
    ShowAbout,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: String,
    pub enabled: bool,
    /// `Some` for an entry that can be ticked.
    pub checked: Option<bool>,
    /// A hint, such as `Ctrl+O` or `Space`.
    pub shortcut: Option<String>,
    pub tooltip: Option<String>,
    pub command: Command,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submenu {
    pub label: String,
    pub enabled: bool,
    /// A submenu a disc doesn't have is hidden.
    pub visible: bool,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item(MenuItem),
    /// A line of text that does nothing, dimmed: "Nothing yet", "No subtitles".
    Note(String),
    Separator,
    Submenu(Submenu),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// With `&` marking the mnemonic: `&File`.
    pub title: String,
    pub enabled: bool,
    pub entries: Vec<Entry>,
}

impl Menu {
    pub fn plain_title(&self) -> String {
        self.title.replace('&', "")
    }

    /// The items of a menu, flattened, including those in submenus.
    pub fn items(&self) -> Vec<&MenuItem> {
        fn walk<'a>(es: &'a [Entry], out: &mut Vec<&'a MenuItem>) {
            for e in es {
                match e {
                    Entry::Item(i) => out.push(i),
                    Entry::Submenu(s) => walk(&s.entries, out),
                    _ => {}
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.entries, &mut v);
        v
    }

    pub fn submenu(&self, label: &str) -> Option<&Submenu> {
        self.entries.iter().find_map(|e| match e {
            Entry::Submenu(s) if s.label == label => Some(s),
            _ => None,
        })
    }
}

fn item(label: &str, command: Command) -> MenuItem {
    MenuItem {
        label: label.into(),
        enabled: true,
        checked: None,
        shortcut: None,
        tooltip: None,
        command,
    }
}

fn with_key(label: &str, key: &str, command: Command) -> Entry {
    Entry::Item(MenuItem {
        shortcut: Some(key.into()),
        ..item(label, command)
    })
}

fn plain(label: &str, command: Command) -> Entry {
    Entry::Item(item(label, command))
}

fn checkable(label: &str, on: bool, command: Command) -> Entry {
    Entry::Item(MenuItem {
        checked: Some(on),
        ..item(label, command)
    })
}

// ------------------------------------------------------------------ tracks

/// An audio or subtitle track, from a file or a disc.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Track {
    /// The player's id for it: a stream index in a file, a track number on a disc.
    pub id: i32,
    pub language: String,
    pub title: String,
    pub codec: String,
    /// What a disc says it is for: "commentary", "forced".
    pub purpose: String,
    pub channels: u32,
    pub external: bool,
    pub forced: bool,
}

/// "English (Commentary, AC3, Stereo)".
pub fn track_label(language: &str, detail: &str) -> String {
    let lang = language_name(language);
    if detail.is_empty() {
        lang
    } else {
        format!("{lang} ({detail})")
    }
}

/// Mono, Stereo, 5.1; nothing for no channels.
pub fn channels_text(n: u32) -> String {
    match n {
        0 => String::new(),
        1 => tr("Mono").into(),
        2 => tr("Stereo").into(),
        n => format!("{}.1", n - 1),
    }
}

fn audio_label(t: &Track, first_detail: &str) -> String {
    let mut d: Vec<String> = Vec::new();
    if !first_detail.is_empty() {
        d.push(first_detail.into());
    }
    if !t.codec.is_empty() {
        d.push(t.codec.to_uppercase());
    }
    if t.channels > 0 {
        d.push(channels_text(t.channels));
    }
    track_label(&t.language, &d.join(", "))
}

/// What is playing, as the track menus need it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TrackState {
    pub disc_active: bool,
    pub has_media: bool,
    pub audio: Vec<Track>,
    pub subtitles: Vec<Track>,
    pub current_audio: i32,
    /// -1 for subtitles off.
    pub current_subtitle: i32,
    pub current_subtitle_external: bool,
    /// A disc may forbid changing these at certain points.
    pub audio_locked: bool,
    pub subtitle_locked: bool,
}

/// The Audio and Subtitles menus, and what the keys cycle through.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackMenus {
    pub audio: Menu,
    pub subtitles: Menu,
    pub audio_ids: Vec<i32>,
    pub subtitle_ids: Vec<i32>,
    pub subtitle_external: Vec<bool>,
    pub audio_labels: Vec<String>,
    pub subtitle_labels: Vec<String>,
    /// More than one audio track to choose from, and any subtitles: what the control bar's buttons need.
    pub has_audio_choice: bool,
    pub has_subtitles: bool,
}

pub fn track_menus(s: &TrackState) -> TrackMenus {
    let mut audio_entries = Vec::new();
    let mut sub_entries = Vec::new();
    let (mut audio_ids, mut sub_ids, mut sub_ext) = (Vec::new(), Vec::new(), Vec::new());
    let (mut audio_labels, mut sub_labels) = (Vec::new(), Vec::new());
    let (mut has_audio, mut has_subs) = (false, false);
    let mut add_audio = |label: String, id: i32, current: bool, enabled: bool| {
        audio_entries.push(Entry::Item(MenuItem {
            enabled,
            checked: Some(current),
            ..item(&label, Command::SelectAudio(id))
        }));
        audio_ids.push(id);
        audio_labels.push(label);
    };
    let mut add_sub = |label: String, id: i32, external: bool, current: bool, enabled: bool| {
        sub_entries.push(Entry::Item(MenuItem {
            enabled,
            checked: Some(current),
            ..item(&label, Command::SelectSubtitle { id, external })
        }));
        sub_ids.push(id);
        sub_ext.push(external);
        sub_labels.push(label);
    };
    if s.disc_active {
        for t in &s.audio {
            add_audio(
                audio_label(t, &t.purpose),
                t.id,
                t.id == s.current_audio,
                !s.audio_locked,
            );
        }
        add_sub(
            tr("Off").into(),
            -1,
            false,
            s.current_subtitle < 0,
            !s.subtitle_locked,
        );
        for t in &s.subtitles {
            add_sub(
                track_label(&t.language, &t.purpose),
                t.id,
                t.external,
                t.id == s.current_subtitle,
                !s.subtitle_locked,
            );
        }
        has_audio = s.audio.len() > 1;
        has_subs = !s.subtitles.is_empty();
    } else if s.has_media {
        for t in &s.audio {
            add_audio(
                audio_label(t, &t.title),
                t.id,
                t.id == s.current_audio,
                true,
            );
        }
        add_sub(tr("Off").into(), -1, false, s.current_subtitle < 0, true);
        for t in &s.subtitles {
            let mut d: Vec<&str> = Vec::new();
            if !t.title.is_empty() {
                d.push(&t.title);
            }
            if t.forced {
                d.push("forced");
            }
            add_sub(
                track_label(&t.language, &d.join(", ")),
                t.id,
                t.external,
                t.id == s.current_subtitle && t.external == s.current_subtitle_external,
                true,
            );
        }
        has_audio = s.audio.len() > 1;
        has_subs = !s.subtitles.is_empty();
    }
    if audio_entries.is_empty() {
        audio_entries.push(Entry::Note(tr("No audio tracks").into()));
    }
    if sub_entries.is_empty() {
        sub_entries.push(Entry::Note(tr("No subtitles").into()));
    }
    TrackMenus {
        audio: Menu {
            title: tr("&Audio").into(),
            enabled: true,
            entries: audio_entries,
        },
        subtitles: Menu {
            title: tr("&Subtitles").into(),
            enabled: true,
            entries: sub_entries,
        },
        audio_ids,
        subtitle_ids: sub_ids,
        subtitle_external: sub_ext,
        audio_labels,
        subtitle_labels: sub_labels,
        has_audio_choice: has_audio,
        has_subtitles: has_subs,
    }
}

/// What the A or S key does.
#[derive(Clone, Debug, PartialEq)]
pub enum Cycle {
    /// Fewer than two tracks to go between.
    Nothing,
    /// The disc forbids it: say so.
    Locked(String),
    Audio {
        id: i32,
        notice: String,
    },
    Subtitle {
        id: i32,
        external: bool,
        notice: String,
    },
}

/// A: the next audio track, wrapping round.
pub fn cycle_audio(menus: &TrackMenus, state: &TrackState) -> Cycle {
    if menus.audio_ids.len() < 2 {
        return Cycle::Nothing;
    }
    if state.disc_active && state.audio_locked {
        return Cycle::Locked(tr("The disc doesn't allow changing the audio here").into());
    }
    let at = menus
        .audio_ids
        .iter()
        .position(|&i| i == state.current_audio)
        .map_or(-1, |p| p as i32);
    let k = (at + 1).rem_euclid(menus.audio_ids.len() as i32) as usize;
    Cycle::Audio {
        id: menus.audio_ids[k],
        notice: say!(
            "Audio: {audio_labels}",
            audio_labels = menus.audio_labels[k]
        ),
    }
}

/// S: the next subtitle track, then off, wrapping round.
pub fn cycle_subtitle(menus: &TrackMenus, state: &TrackState) -> Cycle {
    let n = menus.subtitle_ids.len();
    if n < 2 {
        return Cycle::Nothing;
    }
    if state.disc_active && state.subtitle_locked {
        return Cycle::Locked(tr("The disc doesn't allow changing the subtitles here").into());
    }
    let mut at = 0usize;
    if state.disc_active {
        at = menus
            .subtitle_ids
            .iter()
            .position(|&i| i == state.current_subtitle)
            .unwrap_or(0);
    } else {
        for i in 0..n {
            if menus.subtitle_ids[i] == state.current_subtitle
                && menus.subtitle_external[i] == state.current_subtitle_external
            {
                at = i;
            }
        }
    }
    let k = (at + 1) % n;
    let id = menus.subtitle_ids[k];
    let notice = if id < 0 {
        tr("Subtitles off").to_string()
    } else {
        say!(
            "Subtitles: {subtitle_labels}",
            subtitle_labels = menus.subtitle_labels[k]
        )
    };
    Cycle::Subtitle {
        id,
        external: menus.subtitle_external[k],
        notice,
    }
}

// ------------------------------------------------------------------ the disc

#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiscTitle {
    pub n: i32,
    pub duration: f64,
    pub chapters: i32,
    pub main: bool,
}

/// What an open disc says, as the menus need it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DiscState {
    pub guide: DiscGuide,
    pub titles: Vec<DiscTitle>,
    /// Chapter start times, in seconds.
    pub chapters: Vec<f64>,
    pub angles: i32,
    pub angle: i32,
    /// What the disc forbids right now: "chapter", "angle", "seek", "audio", "subtitle".
    pub locked: Vec<String>,
    /// The viewer's own film for this disc, and whether it can be played.
    pub pick: DiscPick,
    pub pick_usable: bool,
    pub fingerprint: String,
    pub in_title: bool,
    /// The title playing now.
    pub ttn: i32,
    /// The title the engine took as the main one when it has no guide.
    pub main_title: i32,
}

impl DiscState {
    pub fn is_locked(&self, what: &str) -> bool {
        self.locked.iter().any(|l| l == what)
    }

    /// Offered while a title plays that isn't the film as Play main feature has it.
    pub fn can_make_main(&self) -> bool {
        if self.fingerprint.is_empty() || !self.in_title {
            return false;
        }
        if self.pick_usable {
            self.ttn != self.pick.title
        } else if self.guide.present && self.guide.feature.valid() {
            self.guide.feature.title != self.ttn && !self.guide.feature.titles.contains(&self.ttn)
        } else {
            self.ttn != self.main_title
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Drive {
    pub path: String,
    pub name: String,
    pub label: String,
    pub media: bool,
    pub audio: bool,
}

/// Everything the menu bar is made from.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MenuState {
    pub tracks: TrackState,
    pub disc: Option<DiscState>,
    pub recent: Vec<String>,
    pub drives: Vec<Drive>,
    pub obey_locks: bool,
    pub forced_captions: bool,
    pub visualizer_showing: bool,
    /// The file that plays, when one does.
    pub file: Option<FileState>,
    /// Something plays that has a picture, a file's or a disc's.
    pub picture: bool,
    /// Next and Previous have somewhere to go: a file's chapters, or the queue.
    pub steps: bool,
    /// Seconds the arrows go; 0 is the usual 10.
    pub step: i64,
    pub shape: String,
    pub small: bool,
    /// A file of music plays.
    pub music: bool,
    pub on_top: bool,
    /// Where the disc was left: its title, and the seconds into it.
    pub disc_left: Option<(i32, f64)>,
}

/// A file that plays, as the menus need it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct FileState {
    pub speed: f64,
    /// Where each chapter starts, and its title.
    pub chapters: Vec<(f64, String)>,
    /// Milliseconds.
    pub sound_delay: i64,
    pub subtitle_delay: i64,
    /// Where the part that is repeated starts and ends.
    pub part: Part,
}

/// A part of a file, in seconds, as far as it was chosen.
pub type Part = (Option<f64>, Option<f64>);

/// The part that is repeated, in words; `None` while it has no end.
pub fn part_text(part: Part) -> Option<String> {
    let (from, to) = (part.0?, part.1?);
    Some(say!(
        "Repeating {from} to {to}",
        from = format_time(from),
        to = format_time(to)
    ))
}

/// The speeds the menu offers.
pub const SPEEDS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// "1.25 times".
pub fn speed_text(speed: f64) -> String {
    if (speed - 1.0).abs() < 1e-6 {
        tr("Usual speed").into()
    } else {
        say!("{it} times", it = (speed * 100.0).round() / 100.0)
    }
}

/// A chapter in words: its number, its title and its time.
pub fn chapter_text(i: usize, title: &str, at: f64) -> String {
    if title.is_empty() {
        say!(
            "Chapter {i}, {format_time}",
            i = i + 1,
            format_time = format_time(at)
        )
    } else {
        format!("{}. {title}, {}", i + 1, format_time(at))
    }
}

/// "150 ms later", "50 ms earlier".
pub fn delay_text(ms: i64) -> String {
    match ms {
        0 => tr("as the file has it").into(),
        1.. => say!("{ms} ms later", ms),
        _ => say!("{ms} ms earlier", ms = -ms),
    }
}

fn when(enabled: bool, e: Entry) -> Entry {
    match e {
        Entry::Item(i) => Entry::Item(MenuItem { enabled, ..i }),
        e => e,
    }
}

fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
}

pub fn file_menu(s: &MenuState) -> Menu {
    let drives: Vec<Entry> = if s.drives.is_empty() {
        vec![Entry::Note(tr("No disc drive found").into())]
    } else {
        s.drives
            .iter()
            .map(|d| {
                let what = if !d.media {
                    tr("no disc").to_string()
                } else if d.audio {
                    tr("audio CD").to_string()
                } else if d.label.is_empty() {
                    "disc".to_string()
                } else {
                    d.label.clone()
                };
                Entry::Item(MenuItem {
                    enabled: d.media,
                    ..item(
                        &format!("{} ({})", d.name, what),
                        Command::OpenDrive(d.path.clone()),
                    )
                })
            })
            .collect()
    };
    let recent: Vec<Entry> = if s.recent.is_empty() {
        vec![Entry::Note(tr("Nothing yet").into())]
    } else {
        let mut v: Vec<Entry> = s
            .recent
            .iter()
            .map(|p| {
                Entry::Item(MenuItem {
                    tooltip: Some(p.clone()),
                    ..item(file_name_of(p), Command::OpenRecent(p.clone()))
                })
            })
            .collect();
        v.push(Entry::Separator);
        v.push(plain(tr("Clear this list"), Command::ClearRecent));
        v
    };
    Menu {
        title: tr("&File").into(),
        enabled: true,
        entries: vec![
            with_key(tr("&Open file…"), tr("Ctrl+O"), Command::OpenFile),
            with_key(tr("Open &folder…"), tr("Ctrl+Shift+O"), Command::OpenFolder),
            plain(tr("&Add to the queue…"), Command::AddToQueue),
            Entry::Submenu(Submenu {
                label: tr("Play from &drive").into(),
                enabled: true,
                visible: true,
                entries: drives,
            }),
            Entry::Submenu(Submenu {
                label: tr("&Recent").into(),
                enabled: true,
                visible: true,
                entries: recent,
            }),
            Entry::Separator,
            with_key(tr("Make disc &image…"), tr("Ctrl+I"), Command::MakeImage),
            with_key(tr("&Settings…"), tr("Ctrl+,"), Command::Settings),
            Entry::Separator,
            with_key(tr("&Close"), tr("Ctrl+W"), Command::Close),
            with_key(tr("&Quit"), tr("Ctrl+Q"), Command::Quit),
        ],
    }
}

/// Playback. Next and Previous are for a disc, a file with chapters and the queue, as on the control bar.
pub fn playback_menu(s: &MenuState) -> Menu {
    let disc = s.disc.is_some();
    let chapter = |label: &str, key: &str, c: Command| {
        Entry::Item(MenuItem {
            enabled: disc || s.steps,
            shortcut: Some(key.into()),
            ..item(label, c)
        })
    };
    let step = if s.step == 0 { 10 } else { s.step };
    let file = s.file.as_ref();
    let speeds = SPEEDS
        .iter()
        .map(|x| {
            let on = file.is_some_and(|f| (f.speed - x).abs() < 1e-6);
            when(
                file.is_some(),
                checkable(&speed_text(*x), on, Command::Speed(*x)),
            )
        })
        .collect();
    let chapters: Vec<Entry> = file
        .iter()
        .flat_map(|f| f.chapters.iter().enumerate())
        .map(|(i, (at, title))| plain(&chapter_text(i, title, *at), Command::PlayChapter(i)))
        .collect();
    let part = file.map_or((None, None), |f| f.part);
    let mut repeat = vec![plain(tr("From here"), Command::RepeatFrom)];
    if let Some(from) = part.0 {
        let words = say!("From {from} to here", from = format_time(from));
        repeat.push(plain(&words, Command::RepeatTo));
        repeat.push(plain(tr("Stop repeating"), Command::RepeatOff));
    }
    let still = |label: &str, key: &str, c: Command| {
        when(
            s.picture && (file.is_some() || disc),
            with_key(label, key, c),
        )
    };
    Menu {
        title: tr("&Playback").into(),
        enabled: true,
        entries: vec![
            with_key(tr("Play or pause"), tr("Space"), Command::TogglePlay),
            with_key(
                &say!("Back {step} seconds", step),
                tr("Left"),
                Command::SeekBack,
            ),
            with_key(
                &say!("Forward {step} seconds", step),
                tr("Right"),
                Command::SeekForward,
            ),
            chapter(tr("Previous"), "P", Command::PreviousChapter),
            chapter(tr("Next"), "N", Command::NextChapter),
            still(tr("One picture back"), ",", Command::FrameBack),
            still(tr("One picture forward"), ".", Command::FrameForward),
            Entry::Submenu(Submenu {
                label: tr("Repeat a part (L)").into(),
                enabled: file.is_some(),
                visible: true,
                entries: repeat,
            }),
            Entry::Separator,
            with_key(tr("Volume up"), tr("Up"), Command::VolumeUp),
            with_key(tr("Volume down"), tr("Down"), Command::VolumeDown),
            Entry::Separator,
            with_key(tr("Queue…"), "U", Command::ShowQueue),
            when(s.music, plain(tr("Album…"), Command::ShowAlbum)),
            when(
                s.file.is_some() || disc,
                with_key(tr("Details…"), "I", Command::ShowDetails),
            ),
            Entry::Submenu(Submenu {
                label: tr("Chapters").into(),
                enabled: !chapters.is_empty(),
                visible: !chapters.is_empty(),
                entries: chapters,
            }),
            Entry::Submenu(Submenu {
                label: tr("Speed ([ and ])").into(),
                enabled: s.file.is_some(),
                visible: true,
                entries: speeds,
            }),
        ],
    }
}

pub fn view_menu(s: &MenuState) -> Menu {
    Menu {
        title: tr("&View").into(),
        enabled: true,
        entries: vec![
            with_key(tr("Full screen"), "F", Command::ToggleFullscreen),
            Entry::Item(MenuItem {
                checked: Some(s.visualizer_showing),
                shortcut: Some("V".into()),
                ..item(tr("Visualizer"), Command::ToggleVisualizer)
            }),
            plain(tr("&Look…"), Command::ShowLook),
            with_key(tr("&WittyRemote"), tr("Ctrl+R"), Command::ShowRemote),
            Entry::Separator,
            when(
                s.picture,
                with_key(tr("Keep this picture"), "C", Command::KeepPicture),
            ),
            Entry::Item(MenuItem {
                enabled: s.picture || s.small,
                checked: Some(s.small),
                shortcut: Some("B".into()),
                ..item(tr("Small window"), Command::SmallWindow)
            }),
            Entry::Item(MenuItem {
                checked: Some(s.on_top),
                shortcut: Some("O".into()),
                ..item(tr("Keep over other windows"), Command::ToggleOnTop)
            }),
            Entry::Submenu(Submenu {
                label: tr("Picture shape (Z)").into(),
                enabled: true,
                visible: true,
                entries: crate::options::SHAPES
                    .iter()
                    .map(|(id, words)| {
                        checkable(tr(words), s.shape == *id, Command::Shape(id.to_string()))
                    })
                    .collect(),
            }),
        ],
    }
}

pub fn help_menu() -> Menu {
    Menu {
        title: tr("&Help").into(),
        enabled: true,
        entries: vec![
            with_key(tr("Help and keys"), "F1", Command::ShowHelp),
            plain(tr("About WittyMediaPlayer"), Command::ShowAbout),
        ],
    }
}

/// The Disc menu, whole: off with no disc open.
pub fn disc_menu(s: &MenuState) -> Menu {
    let d = s.disc.as_ref();
    let on = d.is_some();
    let empty = DiscState::default();
    let d = d.unwrap_or(&empty);
    let guide = &d.guide;
    let guided = on && guide.present;

    let mut main_label = if guided && guide.feature.valid() {
        say!(
            "Play main feature ({lower_first}, {format_time})",
            lower_first = lower_first(&guide.feature.label),
            format_time = format_time(guide.feature.duration)
        )
    } else {
        tr("Play main feature").to_string()
    };
    if on && d.pick_usable {
        main_label = say!(
            "Play main feature (your choice: {label})",
            label = d.pick.label
        );
    }
    let why_label = if guided && guide.kind == "bluray" {
        tr("Why this playlist…")
    } else {
        tr("Why this title…")
    };
    let offer = on && d.can_make_main();
    let make_label = if offer {
        say!(
            "Play {unit} {ttn} as the main feature from now on",
            unit = guide.unit(),
            ttn = d.ttn
        )
    } else {
        tr("Play this as the main feature from now on").to_string()
    };

    let mut entries = vec![
        with_key(tr("Disc menu"), "M", Command::DiscRootMenu),
        with_key(tr("Title menu"), "T", Command::DiscTitleMenu),
        plain(tr("Resume"), Command::DiscResume),
        Entry::Item(MenuItem {
            tooltip: guided.then(|| guide.why.clone()),
            ..item(&main_label, Command::PlayMainFeature)
        }),
    ];
    if let Some((title, at)) = s.disc_left.filter(|_| on) {
        let words = say!(
            "Go on from {format_time} of title {title}",
            format_time = format_time(at),
            title
        );
        entries.insert(0, plain(&words, Command::DiscGoOn));
    }
    // Only a guided disc has a reason to give: the entry is dropped from the list otherwise.
    if guided {
        entries.push(plain(why_label, Command::WhyThis));
    }
    entries.push(Entry::Item(MenuItem {
        enabled: on,
        ..item(tr("Disc guide…"), Command::DiscGuidePage)
    }));
    entries.push(Entry::Item(MenuItem {
        enabled: on,
        ..item(tr("Disc health…"), Command::DiscHealthPage)
    }));
    if offer {
        entries.push(plain(&make_label, Command::MakeThisTheFeature));
    }
    if on && d.pick.valid() {
        entries.push(Entry::Item(MenuItem {
            enabled: !d.fingerprint.is_empty(),
            ..item(
                tr("Forget your main feature for this disc"),
                Command::ForgetChosenFeature,
            )
        }));
    }
    entries.push(plain(tr("Skip this clip"), Command::SkipClip));

    // Titles the guide doesn't list are decoys, or more than a menu can hold: they go one level down, so a
    // disc with ninety-nine titles still shows its few real ones.
    let mut titles = Vec::new();
    let mut more: Vec<Entry> = Vec::new();
    let mut more_left = 0;
    for t in &d.titles {
        let mut text = say!(
            "Title {n}, {format_time}",
            n = t.n,
            format_time = format_time(t.duration)
        );
        if t.main {
            text.push_str(tr(" (main feature)"));
        } else if guided {
            let detail = guide.detail_for(t.n);
            if !detail.is_empty() {
                text.push_str(&format!(" ({detail})"));
            }
        }
        let entry = plain(&text, Command::PlayTitle(t.n));
        if guided && !t.main && !guide.lists(t.n) {
            if more.len() >= MAX_CHOICES {
                more_left += 1;
                continue;
            }
            more.push(entry);
        } else {
            titles.push(entry);
        }
    }
    if !more.is_empty() {
        if more_left > 0 {
            more.push(Entry::Note(say!(
                "and {more_left} more, which the disc's own menu can reach",
                more_left
            )));
        }
        titles.push(Entry::Separator);
        titles.push(Entry::Submenu(Submenu {
            label: tr("More titles").into(),
            enabled: true,
            visible: true,
            entries: more,
        }));
    }
    entries.push(Entry::Submenu(Submenu {
        label: tr("Titles").into(),
        enabled: true,
        visible: true,
        entries: titles,
    }));

    // A film's other cuts and a TV disc's episodes, as the disc engine found them. Each shows only on a
    // disc that has some.
    let versions: Vec<Entry> = if guided {
        guide
            .versions
            .iter()
            .map(|c| {
                plain(
                    &c.menu_label(),
                    Command::ChooseVersion {
                        id: c.id.clone(),
                        title: c.title,
                        label: c.label.clone(),
                        main: c.main,
                    },
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    entries.push(Entry::Submenu(Submenu {
        label: if guided {
            guide.versions_name().to_string()
        } else {
            tr("Versions").to_string()
        },
        enabled: true,
        visible: guided && !guide.versions.is_empty(),
        entries: versions,
    }));
    let mut episodes: Vec<Entry> = Vec::new();
    if guided {
        if guide.play_all.valid() && !guide.episodes.is_empty() {
            episodes.push(plain(
                &guide.play_all.menu_label(),
                Command::ChooseGuide(guide.play_all.id.clone()),
            ));
            episodes.push(Entry::Separator);
        }
        for c in &guide.episodes {
            episodes.push(plain(&c.menu_label(), Command::ChooseGuide(c.id.clone())));
        }
    }
    entries.push(Entry::Submenu(Submenu {
        label: tr("Episodes").into(),
        enabled: true,
        visible: guided && !guide.episodes.is_empty(),
        entries: episodes,
    }));

    let chapters: Vec<Entry> = d
        .chapters
        .iter()
        .enumerate()
        .map(|(i, t)| {
            plain(
                &say!(
                    "Chapter {i}, {format_time}",
                    i = i + 1,
                    format_time = format_time(*t)
                ),
                Command::PlayChapter(i),
            )
        })
        .collect();
    entries.push(Entry::Submenu(Submenu {
        label: tr("Chapters").into(),
        enabled: !d.chapters.is_empty() && !d.is_locked("chapter"),
        visible: true,
        entries: chapters,
    }));
    let angles: Vec<Entry> = (1..=d.angles)
        .map(|i| {
            Entry::Item(MenuItem {
                checked: Some(i == d.angle),
                ..item(&say!("Angle {i}", i), Command::SwitchAngle(i))
            })
        })
        .collect();
    entries.push(Entry::Submenu(Submenu {
        label: tr("Camera angle").into(),
        enabled: d.angles > 1 && !d.is_locked("angle"),
        visible: true,
        entries: angles,
    }));

    entries.push(Entry::Separator);
    entries.push(Entry::Item(MenuItem {
        tooltip: Some(tr("Some discs forbid skipping warnings or changing tracks at certain points, as a disc player would.").into()),
        checked: Some(s.obey_locks),
        ..item(tr("Obey the disc's restrictions"), Command::ToggleObeyLocks)
    }));
    entries.push(checkable(
        tr("Show forced captions when subtitles are off"),
        s.forced_captions,
        Command::ToggleForcedCaptions,
    ));
    Menu {
        title: tr("&Disc").into(),
        enabled: on,
        entries,
    }
}

/// What the Audio and Subtitles menus have under a file's tracks.
fn file_extras(t: &mut TrackMenus, f: &FileState, picture: bool) {
    if picture {
        t.audio.entries.extend([
            Entry::Separator,
            Entry::Note(say!(
                "Sound: {delay_text}",
                delay_text = delay_text(f.sound_delay)
            )),
            plain(tr("Sound earlier"), Command::SoundBy(Some(-50))),
            plain(tr("Sound later"), Command::SoundBy(Some(50))),
            plain(tr("Sound as the file has it"), Command::SoundBy(None)),
        ]);
    }
    t.subtitles.entries.extend([
        Entry::Separator,
        plain(tr("Add a subtitle file…"), Command::AddSubtitles),
        Entry::Note(say!(
            "Subtitles: {delay_text}",
            delay_text = delay_text(f.subtitle_delay)
        )),
        with_key(
            tr("Subtitles earlier"),
            "G",
            Command::SubtitlesBy(Some(-50)),
        ),
        with_key(tr("Subtitles later"), "H", Command::SubtitlesBy(Some(50))),
        plain(
            tr("Subtitles as the file has them"),
            Command::SubtitlesBy(None),
        ),
        plain(tr("How subtitles look…"), Command::SubtitleLook),
    ]);
}

/// The whole menu bar, in order.
pub fn menu_bar(s: &MenuState) -> Vec<Menu> {
    let mut t = track_menus(&s.tracks);
    if let Some(f) = &s.file {
        file_extras(&mut t, f, s.picture);
    }
    vec![
        file_menu(s),
        playback_menu(s),
        t.audio,
        t.subtitles,
        disc_menu(s),
        view_menu(s),
        help_menu(),
    ]
}

// ------------------------------------------------------------------ the control bar

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ControlId {
    Previous,
    PlayPause,
    /// The CD screen's: stop, and stay on the screen.
    Stop,
    Next,
    Mute,
    DiscMenu,
    TitleMenu,
    Audio,
    Subtitles,
    Visualizer,
    Fullscreen,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ControlButton {
    pub id: ControlId,
    /// What a screen reader says.
    pub name: String,
    pub tooltip: String,
    pub icon: crate::icons::Icon,
    pub enabled: bool,
    pub visible: bool,
    /// For a toggle: whether it is on.
    pub checked: Option<bool>,
}

/// The strip of controls under the picture, as state: the window sets it as the player changes and
/// draws what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlBarModel {
    playing: bool,
    has_media: bool,
    disc: bool,
    /// The CD screen's bar: tracks rather than chapters, a stop button, no disc menus or track choices.
    cd: bool,
    seekable: bool,
    fullscreen: bool,
    volume: i32,
    muted: bool,
    has_audio: bool,
    has_subs: bool,
    visualizer_on: bool,
    position: f64,
    duration: f64,
    chapters: Vec<f64>,
    part: Part,
    /// Next and Previous have somewhere to go in the queue.
    queued: bool,
}

impl Default for ControlBarModel {
    fn default() -> Self {
        let mut m = ControlBarModel {
            playing: false,
            has_media: false,
            disc: false,
            cd: false,
            seekable: false,
            fullscreen: false,
            volume: 100,
            muted: false,
            has_audio: false,
            has_subs: false,
            visualizer_on: false,
            position: 0.0,
            duration: 0.0,
            chapters: Vec::new(),
            part: (None, None),
            queued: false,
        };
        m.set_disc_mode(false);
        m.set_has_media(false);
        m
    }
}

impl ControlBarModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn set_position(&mut self, pos: f64, dur: f64) {
        self.position = pos;
        self.duration = dur;
    }

    pub fn set_chapters(&mut self, chapters: Vec<f64>) {
        self.chapters = chapters;
    }

    /// The part that is repeated, for its marks on the time line.
    pub fn set_part(&mut self, part: Part) {
        self.part = part;
    }

    pub fn part(&self) -> Part {
        self.part
    }

    pub fn set_queued(&mut self, queued: bool) {
        self.queued = queued;
    }

    pub fn set_volume(&mut self, percent: i32, muted: bool) {
        self.volume = percent.clamp(0, 100);
        self.muted = muted;
    }

    pub fn set_fullscreen(&mut self, on: bool) {
        self.fullscreen = on;
    }

    pub fn set_disc_mode(&mut self, disc: bool) {
        self.disc = disc;
    }

    /// The CD screen's bar: Previous track, Play or pause, Stop, Next track, the volume and the visuals.
    pub fn set_cd_mode(&mut self, cd: bool) {
        self.cd = cd;
    }

    pub fn set_seekable(&mut self, on: bool) {
        self.seekable = on;
    }

    pub fn set_has_media(&mut self, on: bool) {
        self.has_media = on;
        self.seekable = on;
        if !on {
            self.duration = 0.0;
            self.position = 0.0;
            self.chapters.clear();
            self.part = (None, None);
            self.queued = false;
        }
    }

    pub fn set_has_tracks(&mut self, audio: bool, subs: bool) {
        self.has_audio = audio;
        self.has_subs = subs;
    }

    pub fn set_visualizer(&mut self, on: bool) {
        self.visualizer_on = on;
    }

    pub fn seekable(&self) -> bool {
        self.seekable
    }

    pub fn chapters(&self) -> &[f64] {
        &self.chapters
    }

    /// The time at the left of the seek bar and the length at its right.
    pub fn time_texts(&self) -> (String, String) {
        (format_time(self.position), format_time(self.duration))
    }

    /// The icon a mute button has: muted, or at zero, is the crossed-out speaker.
    pub fn mute_icon(&self) -> crate::icons::Icon {
        if self.muted || self.volume == 0 {
            crate::icons::Icon::Mute
        } else {
            crate::icons::Icon::Volume
        }
    }

    /// The buttons, left to right.
    pub fn buttons(&self) -> Vec<ControlButton> {
        use crate::icons::Icon;
        let b = |id, name: &str, tip: &str, icon, enabled, visible, checked| ControlButton {
            id,
            name: name.into(),
            tooltip: tip.into(),
            icon,
            enabled,
            visible,
            checked,
        };
        let chapters = self.has_media && (self.disc || self.queued || !self.chapters.is_empty());
        let cd = self.cd;
        let (prev, prev_tip, next, next_tip) = if cd {
            (
                tr("Previous track"),
                tr("Previous track (P)"),
                tr("Next track"),
                tr("Next track (N)"),
            )
        } else if self.queued && self.chapters.is_empty() && !self.disc {
            (
                tr("Previous in the queue"),
                tr("Previous in the queue (P)"),
                tr("Next in the queue"),
                tr("Next in the queue (N)"),
            )
        } else {
            (
                tr("Previous chapter"),
                tr("Previous chapter (P)"),
                tr("Next chapter"),
                tr("Next chapter (N)"),
            )
        };
        vec![
            b(
                ControlId::Previous,
                prev,
                prev_tip,
                Icon::Prev,
                chapters || cd,
                true,
                None,
            ),
            b(
                ControlId::PlayPause,
                if self.playing {
                    tr("Pause")
                } else {
                    tr("Play")
                },
                tr("Play or pause (Space)"),
                if self.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                self.has_media || cd,
                true,
                None,
            ),
            b(
                ControlId::Stop,
                tr("Stop"),
                tr("Stop (S)"),
                Icon::Stop,
                self.has_media,
                cd,
                None,
            ),
            b(
                ControlId::Next,
                next,
                next_tip,
                Icon::Next,
                chapters || cd,
                true,
                None,
            ),
            b(
                ControlId::Mute,
                if self.muted { tr("Unmute") } else { tr("Mute") },
                tr("Mute"),
                self.mute_icon(),
                true,
                true,
                None,
            ),
            b(
                ControlId::DiscMenu,
                tr("Disc menu"),
                tr("Disc menu (M)"),
                Icon::Menu,
                true,
                self.disc && !cd,
                None,
            ),
            b(
                ControlId::TitleMenu,
                tr("Title menu"),
                tr("Title menu (T)"),
                Icon::Title,
                true,
                self.disc && !cd,
                None,
            ),
            b(
                ControlId::Audio,
                tr("Audio track"),
                tr("Audio track (A)"),
                Icon::Audio,
                self.has_audio,
                !cd,
                None,
            ),
            b(
                ControlId::Subtitles,
                tr("Subtitles"),
                tr("Subtitles (S)"),
                Icon::Subtitles,
                self.has_subs,
                !cd,
                None,
            ),
            b(
                ControlId::Visualizer,
                tr("Visualizer"),
                tr("Visualizer (V)"),
                Icon::Visualizer,
                true,
                true,
                Some(self.visualizer_on),
            ),
            b(
                ControlId::Fullscreen,
                if self.fullscreen {
                    tr("Leave full screen")
                } else {
                    tr("Full screen")
                },
                tr("Full screen (F)"),
                if self.fullscreen {
                    Icon::ExitFullscreen
                } else {
                    Icon::Fullscreen
                },
                true,
                !cd,
                None,
            ),
        ]
    }

    pub fn button(&self, id: ControlId) -> ControlButton {
        self.buttons()
            .into_iter()
            .find(|b| b.id == id)
            .expect("every control is listed")
    }
}

// ------------------------------------------------------------------ what is said

/// Lines the window says to a screen reader and shows over the picture.
pub mod say {
    use super::*;

    pub const PAUSED: &str = later!("Paused");
    pub const PLAYING: &str = later!("Playing");
    pub const FINISHED: &str = later!("Finished");
    pub const OPENING: &str = later!("Opening…");
    /// Under it, for a disc in a drive.
    pub const DRIVE_STARTING: &str = later!("The drive is starting. That can take up to a minute.");
    pub const CD_BEING_COPIED_OPEN: &str =
        later!("A CD is being copied. Stop that or let it finish first.");
    pub const NO_ADDRESSES: &str = later!(
        "WittyMediaPlayer opens files and discs on this computer. It never plays from an \
                                    address on a network."
    );
    pub const VISUALIZER_FOR_MUSIC: &str =
        later!("The visualizer is for music: open an audio file first.");

    pub fn paused(now_paused: bool) -> &'static str {
        if now_paused { PAUSED } else { PLAYING }
    }

    pub fn playing_file(name: &str) -> String {
        say!("Playing {name}", name)
    }

    /// "Playing title 2 of Disc name".
    pub fn disc_title(ttn: i32, label: &str) -> String {
        say!("Playing title {ttn} of {label}", ttn, label)
    }

    /// A disc's menu: how many buttons, and how to use them.
    pub fn disc_menu(buttons: usize) -> String {
        say!(
            "Disc menu, {buttons} options. Use the arrow keys and Enter.",
            buttons
        )
    }

    pub fn disc_playing(label: &str) -> String {
        say!("Playing {label}", label)
    }

    /// What a disc says as it changes: a title's, or a menu's.
    pub fn disc_changed(
        presentation: &str,
        ttn: i32,
        label: &str,
        in_menu: bool,
        buttons: usize,
    ) -> Option<String> {
        match presentation {
            "title" => Some(disc_title(ttn, label)),
            "menu" => Some(if in_menu {
                disc_menu(buttons)
            } else {
                disc_playing(label)
            }),
            _ => None,
        }
    }

    /// The accessible name of one of a disc menu's buttons.
    pub fn menu_option(i: usize, n: usize) -> String {
        say!("Menu option {i} of {n}", i, n)
    }

    pub fn not_sure_which(unit: &str) -> String {
        say!(
            "Not sure which {unit} is the film. See Disc, Why this {unit}",
            unit
        )
    }

    pub fn main_now_plays(label: &str) -> String {
        say!(
            "Play main feature now plays {label} on this disc. Disc, Forget your main feature undoes it.",
            label
        )
    }

    pub fn main_plays_engines_pick() -> &'static str {
        tr("Play main feature plays the disc engine's pick again.")
    }

    pub fn main_plays_your_choice(label: &str) -> String {
        say!(
            "Play main feature plays your choice for this disc, {label}.",
            label
        )
    }

    /// What is said when a disc opens: its first note, else the viewer's choice, else the guide's pick.
    pub fn disc_opened(
        notes: &[String],
        pick_usable: bool,
        pick: &DiscPick,
        guide: &DiscGuide,
        status_so_far: &str,
    ) -> String {
        if let Some(n) = notes.first() {
            return n.clone();
        }
        if pick_usable {
            return main_plays_your_choice(&pick.label);
        }
        let summary = guide.summary();
        if summary.is_empty() {
            status_so_far.to_string()
        } else if status_so_far.is_empty() {
            summary
        } else {
            format!("{status_so_far} {summary}")
        }
    }

    /// The window's title.
    pub fn window_title(what: &str) -> String {
        if what.is_empty() {
            "WittyMediaPlayer".into()
        } else {
            say!("{what} — WittyMediaPlayer", what)
        }
    }

    pub fn cd_title(title: &str) -> String {
        window_title(if title.is_empty() {
            tr("Audio CD")
        } else {
            title
        })
    }

    /// The label of a feature the viewer chose from the title playing, by the guide's own entry when it has one.
    pub fn title_as_feature_label(guide: &DiscGuide, ttn: i32) -> (String, String) {
        let c = guide.find(&format!("title:{ttn}"));
        if c.valid() && c.title == ttn {
            (c.id, c.label)
        } else {
            let unit = if guide.present { guide.unit() } else { "title" };
            (String::new(), format!("{} {}", upper_first(unit), ttn))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::Icon;
    use serde_json::json;

    fn labels(m: &Menu) -> Vec<String> {
        m.entries
            .iter()
            .map(|e| match e {
                Entry::Item(i) => i.label.clone(),
                Entry::Note(n) => n.clone(),
                Entry::Separator => "-".into(),
                Entry::Submenu(s) => s.label.clone(),
            })
            .collect()
    }

    // Was: tests/tst_core.cpp:chapterButtonsAreForDiscs
    // Previous and next chapter do nothing on a file, so they can't be pressed there.
    #[test]
    fn chapter_buttons_are_for_discs() {
        let mut bar = ControlBarModel::new();
        let on = |bar: &ControlBarModel| {
            (
                bar.button(ControlId::Previous).enabled,
                bar.button(ControlId::Next).enabled,
            )
        };
        assert_eq!(on(&bar), (false, false));
        // In the order the window sets them when it opens a file, then a disc.
        bar.set_has_media(true);
        bar.set_disc_mode(false);
        assert_eq!(on(&bar), (false, false));
        bar.set_disc_mode(true);
        assert_eq!(on(&bar), (true, true));
        bar.set_has_media(false);
        assert_eq!(on(&bar), (false, false));
        assert_eq!(bar.button(ControlId::Previous).name, "Previous chapter");
        assert_eq!(bar.button(ControlId::Next).name, "Next chapter");
    }

    // Was: src/cdpage.cpp:build (the gel buttons: Previous track, Play or pause, Stop, Next track)
    // The CD screen's bar moves by tracks, stops, and has no disc menus, track choices or full screen.
    #[test]
    fn the_cd_bar_moves_by_tracks_and_stops() {
        let mut bar = ControlBarModel::new();
        bar.set_cd_mode(true);
        let shown: Vec<ControlId> = bar
            .buttons()
            .into_iter()
            .filter(|b| b.visible)
            .map(|b| b.id)
            .collect();
        assert_eq!(
            shown,
            vec![
                ControlId::Previous,
                ControlId::PlayPause,
                ControlId::Stop,
                ControlId::Next,
                ControlId::Mute,
                ControlId::Visualizer
            ]
        );
        let p = bar.button(ControlId::Previous);
        assert_eq!(
            (p.name.as_str(), p.tooltip.as_str(), p.enabled),
            ("Previous track", "Previous track (P)", true)
        );
        assert_eq!(bar.button(ControlId::Next).tooltip, "Next track (N)");
        // Play starts a stopped disc; Stop needs something playing.
        assert!(bar.button(ControlId::PlayPause).enabled);
        assert!(!bar.button(ControlId::Stop).enabled);
        bar.set_has_media(true);
        assert_eq!(bar.button(ControlId::Stop).tooltip, "Stop (S)");
        assert!(bar.button(ControlId::Stop).enabled);
        bar.set_cd_mode(false);
        assert!(!bar.button(ControlId::Stop).visible);
    }

    #[test]
    fn control_bar_states() {
        let mut bar = ControlBarModel::new();
        assert!(!bar.button(ControlId::PlayPause).enabled);
        assert!(
            !bar.button(ControlId::DiscMenu).visible && !bar.button(ControlId::TitleMenu).visible
        );
        assert!(!bar.button(ControlId::Audio).enabled && !bar.button(ControlId::Subtitles).enabled);
        bar.set_has_media(true);
        bar.set_playing(true);
        let p = bar.button(ControlId::PlayPause);
        assert_eq!(
            (p.name.as_str(), p.icon, p.enabled),
            ("Pause", Icon::Pause, true)
        );
        bar.set_playing(false);
        assert_eq!(bar.button(ControlId::PlayPause).name, "Play");
        // Mute: its name says what it will do, its icon what you hear.
        bar.set_volume(60, false);
        let m = bar.button(ControlId::Mute);
        assert_eq!((m.name.as_str(), m.icon), ("Mute", Icon::Volume));
        bar.set_volume(60, true);
        assert_eq!(
            (
                bar.button(ControlId::Mute).name.as_str(),
                bar.button(ControlId::Mute).icon
            ),
            ("Unmute", Icon::Mute)
        );
        bar.set_volume(0, false);
        assert_eq!(
            (
                bar.button(ControlId::Mute).name.as_str(),
                bar.button(ControlId::Mute).icon
            ),
            ("Mute", Icon::Mute)
        );
        bar.set_fullscreen(true);
        let f = bar.button(ControlId::Fullscreen);
        assert_eq!(
            (f.name.as_str(), f.icon),
            ("Leave full screen", Icon::ExitFullscreen)
        );
        bar.set_has_tracks(true, false);
        assert!(bar.button(ControlId::Audio).enabled && !bar.button(ControlId::Subtitles).enabled);
        bar.set_visualizer(true);
        assert_eq!(bar.button(ControlId::Visualizer).checked, Some(true));
        assert_eq!(
            bar.button(ControlId::PlayPause).tooltip,
            "Play or pause (Space)"
        );
        assert_eq!(bar.button(ControlId::Audio).tooltip, "Audio track (A)");
        bar.set_position(65.9, 3725.0);
        assert_eq!(
            bar.time_texts(),
            ("1:05".to_string(), "1:02:05".to_string())
        );
        // A disc can forbid seeking; losing the media clears the chapters.
        bar.set_chapters(vec![0.0, 60.0]);
        bar.set_seekable(false);
        assert!(!bar.seekable());
        bar.set_has_media(false);
        assert!(bar.chapters().is_empty() && bar.time_texts().1 == "0:00");
    }

    // Was: tests/tst_core.cpp:trackMenusWithNothingOpen
    // With nothing open each track menu says so, and remaking the lists leaves nothing behind.
    #[test]
    fn track_menus_with_nothing_open() {
        let mut last = None;
        for _ in 0..5 {
            let t = track_menus(&TrackState::default());
            for m in [&t.audio, &t.subtitles] {
                assert_eq!(m.entries.len(), 1);
                assert!(matches!(m.entries[0], Entry::Note(_)));
            }
            assert_eq!(t.subtitles.entries[0], Entry::Note("No subtitles".into()));
            assert_eq!(t.audio.entries[0], Entry::Note("No audio tracks".into()));
            assert!(!t.has_audio_choice && !t.has_subtitles);
            // A and S remake the lists before looking at them: with nothing open they do nothing.
            assert_eq!(cycle_audio(&t, &TrackState::default()), Cycle::Nothing);
            assert_eq!(cycle_subtitle(&t, &TrackState::default()), Cycle::Nothing);
            if let Some(prev) = &last {
                assert_eq!(&t, prev);
            }
            last = Some(t);
        }
        assert_eq!(last.unwrap().audio.plain_title(), "Audio");
    }

    // Was: tests/tst_core.cpp:windowKeyboard (the notices the A and S keys say)
    #[test]
    fn track_keys_say_which_was_chosen() {
        let mut st = TrackState {
            has_media: true,
            audio: vec![
                Track {
                    id: 1,
                    language: "eng".into(),
                    codec: "ac3".into(),
                    channels: 2,
                    ..Track::default()
                },
                Track {
                    id: 2,
                    language: "fra".into(),
                    codec: "ac3".into(),
                    channels: 6,
                    title: "Dub".into(),
                    ..Track::default()
                },
            ],
            subtitles: vec![
                Track {
                    id: 3,
                    language: "spa".into(),
                    forced: true,
                    ..Track::default()
                },
                Track {
                    id: 0,
                    language: "en".into(),
                    external: true,
                    title: "m.en.srt".into(),
                    ..Track::default()
                },
            ],
            current_audio: 1,
            current_subtitle: -1,
            ..TrackState::default()
        };
        let m = track_menus(&st);
        assert_eq!(
            m.audio_labels,
            ["English (AC3, Stereo)", "French (Dub, AC3, 5.1)"]
        );
        assert_eq!(
            m.subtitle_labels,
            ["Off", "Spanish (forced)", "English (m.en.srt)"]
        );
        assert!(m.has_audio_choice && m.has_subtitles);
        // The current one is ticked, and only one.
        let ticked = |menu: &Menu| {
            menu.items()
                .iter()
                .filter(|i| i.checked == Some(true))
                .map(|i| i.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ticked(&m.audio), ["English (AC3, Stereo)"]);
        assert_eq!(ticked(&m.subtitles), ["Off"]);
        assert_eq!(
            cycle_subtitle(&m, &st),
            Cycle::Subtitle {
                id: 3,
                external: false,
                notice: "Subtitles: Spanish (forced)".into()
            }
        );
        assert_eq!(
            cycle_audio(&m, &st),
            Cycle::Audio {
                id: 2,
                notice: "Audio: French (Dub, AC3, 5.1)".into()
            }
        );
        st.current_audio = 2;
        assert!(matches!(cycle_audio(&m, &st), Cycle::Audio { id: 1, .. })); // wraps
        // The external track with the same number as an internal one is not the same track.
        st.current_subtitle = 0;
        st.current_subtitle_external = true;
        assert_eq!(
            cycle_subtitle(&track_menus(&st), &st),
            Cycle::Subtitle {
                id: -1,
                external: false,
                notice: "Subtitles off".into()
            }
        );
        // A disc can forbid it.
        st.disc_active = true;
        st.audio_locked = true;
        let m = track_menus(&st);
        assert!(m.audio.items().iter().all(|i| !i.enabled));
        assert_eq!(
            cycle_audio(&m, &st),
            Cycle::Locked("The disc doesn't allow changing the audio here".into())
        );
    }

    fn disc_guide() -> DiscGuide {
        DiscGuide::from_json(&json!({"kind":"dvd","level":"high","why":"because",
            "feature":{"id":"feature","label":"Titles 7, 3","title":7,"titles":[7,3],"durationSec":7200},
            "versions":[{"id":"cut:1","label":"Shorter cut","title":1,"durationSec":3600}],
            "episodes":[{"id":"episode:1","label":"Episode 1","title":5,"durationSec":1296}],
            "playAll":{"id":"playall","label":"Play all","title":5,"durationSec":8046},
            "others":[{"id":"title:6","label":"Title 6","detail":"trailer","title":6,"durationSec":150}]}))
    }

    #[test]
    fn disc_menu_follows_the_disc() {
        // No disc: the menu is off, and says nothing it can't do.
        let s = MenuState {
            obey_locks: true,
            forced_captions: true,
            ..MenuState::default()
        };
        let m = disc_menu(&s);
        assert!(!m.enabled);
        assert!(!m.submenu("Versions").unwrap().visible && !m.submenu("Episodes").unwrap().visible);
        assert!(!m.items().iter().any(|i| i.label.starts_with("Why this")));

        let titles: Vec<DiscTitle> = [
            (7, true),
            (3, false),
            (1, false),
            (6, false),
            (5, false),
            (4, false),
            (9, false),
        ]
        .iter()
        .map(|&(n, main)| DiscTitle {
            n,
            duration: 60.0 * n as f64,
            chapters: 3,
            main,
        })
        .collect();
        let disc = DiscState {
            guide: disc_guide(),
            titles,
            chapters: vec![0.0, 61.0],
            angles: 2,
            angle: 2,
            fingerprint: "0123456789abcdef0123456789abcdef".into(),
            in_title: true,
            ttn: 6,
            ..DiscState::default()
        };
        let s = MenuState {
            disc: Some(disc.clone()),
            obey_locks: true,
            forced_captions: false,
            ..MenuState::default()
        };
        let m = disc_menu(&s);
        assert!(m.enabled);
        let all = labels(&m);
        assert!(
            all.contains(&"Play main feature (titles 7, 3, 2:00:00)".to_string()),
            "{all:?}"
        );
        assert!(all.contains(&"Why this title…".to_string()));
        assert!(all.contains(&"Play title 6 as the main feature from now on".to_string()));
        assert!(!all.contains(&"Forget your main feature for this disc".to_string()));
        let main = m
            .items()
            .into_iter()
            .find(|i| i.command == Command::PlayMainFeature)
            .unwrap();
        assert_eq!(main.tooltip.as_deref(), Some("because"));
        // Titles: the guide's own are listed, a decoy goes under "More titles".
        let t = m.submenu("Titles").unwrap();
        let tl: Vec<String> = t
            .entries
            .iter()
            .filter_map(|e| {
                if let Entry::Item(i) = e {
                    Some(i.label.clone())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            tl,
            [
                "Title 7, 7:00 (main feature)",
                "Title 3, 3:00 (part 2 of the main feature)",
                "Title 1, 1:00",
                "Title 6, 6:00 (trailer)",
                "Title 5, 5:00"
            ]
        );
        let more = t
            .entries
            .iter()
            .find_map(|e| {
                if let Entry::Submenu(s) = e {
                    Some(s)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(more.label, "More titles");
        assert_eq!(more.entries.len(), 2);
        // Versions and episodes show because the disc has some.
        let v = m.submenu("Versions").unwrap();
        assert!(v.visible);
        assert_eq!(labels_of(&v.entries), ["Shorter cut, 1:00:00"]);
        let e = m.submenu("Episodes").unwrap();
        assert!(e.visible);
        assert_eq!(
            labels_of(&e.entries),
            ["Play all, 2:14:06", "-", "Episode 1, 21:36"]
        );
        let ch = m.submenu("Chapters").unwrap();
        assert!(ch.enabled);
        assert_eq!(
            labels_of(&ch.entries),
            ["Chapter 1, 0:00", "Chapter 2, 1:01"]
        );
        let an = m.submenu("Camera angle").unwrap();
        assert!(an.enabled);
        assert_eq!(
            an.entries[1],
            Entry::Item(MenuItem {
                checked: Some(true),
                ..item("Angle 2", Command::SwitchAngle(2))
            })
        );
        // Locks switch menus off.
        let mut locked = disc.clone();
        locked.locked = vec!["chapter".into(), "angle".into()];
        let m2 = disc_menu(&MenuState {
            disc: Some(locked),
            ..MenuState::default()
        });
        assert!(
            !m2.submenu("Chapters").unwrap().enabled
                && !m2.submenu("Camera angle").unwrap().enabled
        );
        // The viewer's own film: named, and can be forgotten.
        let mut picked = disc;
        picked.pick = DiscPick::new("cut:1", 1, "Shorter & cut");
        picked.pick_usable = true;
        picked.ttn = 1;
        let m3 = disc_menu(&MenuState {
            disc: Some(picked),
            ..MenuState::default()
        });
        let l3 = labels(&m3);
        assert!(
            l3.contains(&"Play main feature (your choice: Shorter & cut)".to_string()),
            "{l3:?}"
        );
        assert!(l3.contains(&"Forget your main feature for this disc".to_string()));
        assert!(
            !l3.iter()
                .any(|l| l.contains("as the main feature from now on"))
        );
        // Checkable settings reflect the player's.
        let ob = m
            .items()
            .into_iter()
            .find(|i| i.command == Command::ToggleObeyLocks)
            .unwrap();
        let fc = m
            .items()
            .into_iter()
            .find(|i| i.command == Command::ToggleForcedCaptions)
            .unwrap();
        assert_eq!((ob.checked, fc.checked), (Some(true), Some(false)));
    }

    fn labels_of(es: &[Entry]) -> Vec<String> {
        labels(&Menu {
            title: String::new(),
            enabled: true,
            entries: es.to_vec(),
        })
    }

    #[test]
    fn many_titles_are_cut_with_a_count() {
        let titles: Vec<DiscTitle> = (10..10 + 150)
            .map(|n| DiscTitle {
                n,
                duration: 10.0,
                chapters: 1,
                main: false,
            })
            .collect();
        let disc = DiscState {
            guide: disc_guide(),
            titles,
            ..DiscState::default()
        };
        let m = disc_menu(&MenuState {
            disc: Some(disc),
            ..MenuState::default()
        });
        let t = m.submenu("Titles").unwrap();
        let more = t
            .entries
            .iter()
            .find_map(|e| {
                if let Entry::Submenu(s) = e {
                    Some(s)
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(more.entries.len(), MAX_CHOICES + 1);
        assert_eq!(
            more.entries.last(),
            Some(&Entry::Note(
                "and 50 more, which the disc's own menu can reach".into()
            ))
        );
    }

    #[test]
    fn bluray_words() {
        let g = DiscGuide::from_json(
            &json!({"kind":"bluray","feature":{"id":"feature","label":"Playlist 00100","title":100,"durationSec":60},
            "versions":[{"id":"e","label":"Cut","title":101}]}),
        );
        let m = disc_menu(&MenuState {
            disc: Some(DiscState {
                guide: g,
                ..DiscState::default()
            }),
            ..MenuState::default()
        });
        assert!(labels(&m).contains(&"Why this playlist…".to_string()));
        assert!(m.submenu("Editions").is_some() && m.submenu("Versions").is_none());
    }

    #[test]
    fn file_playback_and_view_menus() {
        let s = MenuState {
            recent: vec!["/films/a.mkv".into(), "C:\\x\\b.mp4".into()],
            drives: vec![
                Drive {
                    path: "D:".into(),
                    name: "D:".into(),
                    label: "MY_DISC".into(),
                    media: true,
                    audio: false,
                },
                Drive {
                    path: "E:".into(),
                    name: "E:".into(),
                    media: false,
                    ..Drive::default()
                },
                Drive {
                    path: "F:".into(),
                    name: "F:".into(),
                    media: true,
                    audio: true,
                    ..Drive::default()
                },
            ],
            ..MenuState::default()
        };
        let f = file_menu(&s);
        assert_eq!(f.plain_title(), "File");
        let file_items = f.items();
        let open = file_items
            .iter()
            .find(|i| i.command == Command::OpenFile)
            .unwrap();
        assert_eq!(open.shortcut.as_deref(), Some("Ctrl+O"));
        assert_eq!(
            file_items
                .iter()
                .find(|i| i.command == Command::OpenFolder)
                .unwrap()
                .shortcut
                .as_deref(),
            Some("Ctrl+Shift+O")
        );
        assert_eq!(
            file_items
                .iter()
                .find(|i| i.command == Command::Quit)
                .unwrap()
                .shortcut
                .as_deref(),
            Some("Ctrl+Q")
        );
        let drives = f.submenu("Play from &drive").unwrap();
        assert_eq!(
            labels_of(&drives.entries),
            ["D: (MY_DISC)", "E: (no disc)", "F: (audio CD)"]
        );
        assert!(!matches!(&drives.entries[1], Entry::Item(i) if i.enabled));
        let recent = f.submenu("&Recent").unwrap();
        assert_eq!(
            labels_of(&recent.entries),
            ["a.mkv", "b.mp4", "-", "Clear this list"]
        );
        let none = file_menu(&MenuState::default());
        assert_eq!(
            labels_of(&none.submenu("&Recent").unwrap().entries),
            ["Nothing yet"]
        );
        assert_eq!(
            labels_of(&none.submenu("Play from &drive").unwrap().entries),
            ["No disc drive found"]
        );
        // Chapters in Playback are a disc's.
        let p = playback_menu(&MenuState::default());
        let chap = p
            .items()
            .into_iter()
            .filter(|i| matches!(i.command, Command::PreviousChapter | Command::NextChapter))
            .collect::<Vec<_>>();
        assert!(chap.iter().all(|i| !i.enabled));
        let p = playback_menu(&MenuState {
            disc: Some(DiscState::default()),
            ..MenuState::default()
        });
        assert!(p.items()[..8].iter().all(|i| i.enabled));
        assert!(
            p.items()
                .iter()
                .filter(|i| matches!(i.command, Command::Speed(_)))
                .all(|i| !i.enabled),
            "a disc has its own time"
        );
        assert_eq!(p.items()[0].shortcut.as_deref(), Some("Space"));
        let v = view_menu(&MenuState {
            visualizer_showing: true,
            ..MenuState::default()
        });
        assert_eq!(v.items()[1].checked, Some(true));
        assert_eq!(help_menu().items().len(), 2);
        let bar = menu_bar(&s);
        assert_eq!(
            bar.iter().map(Menu::plain_title).collect::<Vec<_>>(),
            [
                "File",
                "Playback",
                "Audio",
                "Subtitles",
                "Disc",
                "View",
                "Help"
            ]
        );
    }

    #[test]
    fn a_file_has_its_chapters_speed_and_timing_in_the_menus() {
        let s = MenuState {
            file: Some(FileState {
                speed: 1.5,
                chapters: vec![(0.0, "Start".into()), (90.0, String::new())],
                sound_delay: -100,
                subtitle_delay: 0,
                part: (Some(62.0), None),
            }),
            picture: true,
            steps: true,
            step: 30,
            shape: "fill".into(),
            disc_left: Some((3, 60.0)),
            ..MenuState::default()
        };
        let p = playback_menu(&s);
        assert!(p.items().iter().all(|i| i.enabled));
        assert!(labels(&p).contains(&"Forward 30 seconds".to_string()));
        assert_eq!(
            labels_of(&p.submenu("Repeat a part (L)").unwrap().entries),
            ["From here", "From 1:02 to here", "Stop repeating"]
        );
        assert_eq!(part_text((Some(62.0), None)), None);
        assert_eq!(
            part_text((Some(62.0), Some(70.0))).as_deref(),
            Some("Repeating 1:02 to 1:10")
        );
        assert_eq!(
            labels_of(&p.submenu("Chapters").unwrap().entries),
            ["1. Start, 0:00", "Chapter 2, 1:30"]
        );
        let ticked = |m: &Menu| -> Vec<Command> {
            m.items()
                .into_iter()
                .filter(|i| i.checked == Some(true))
                .map(|i| i.command.clone())
                .collect()
        };
        assert_eq!(ticked(&p), [Command::Speed(1.5)]);
        assert_eq!(ticked(&view_menu(&s)), [Command::Shape("fill".into())]);
        let bar = menu_bar(&s);
        assert!(labels(&bar[2]).contains(&"Sound: 100 ms earlier".to_string()));
        assert!(
            bar[3]
                .items()
                .iter()
                .any(|i| i.command == Command::AddSubtitles)
        );
        assert!(
            !bar[4]
                .items()
                .iter()
                .any(|i| i.command == Command::DiscGoOn),
            "no disc is open"
        );
        let mut bar = ControlBarModel::new();
        bar.set_has_media(true);
        bar.set_queued(true);
        assert_eq!(bar.button(ControlId::Next).name, "Next in the queue");
        assert!(bar.button(ControlId::Next).enabled);
        bar.set_chapters(vec![0.0, 90.0]);
        assert_eq!(bar.button(ControlId::Next).name, "Next chapter");
    }

    #[test]
    fn what_is_said() {
        assert_eq!(say::disc_title(2, "My Disc"), "Playing title 2 of My Disc");
        assert_eq!(
            say::disc_menu(5),
            "Disc menu, 5 options. Use the arrow keys and Enter."
        );
        assert_eq!(
            say::disc_changed("menu", 1, "X", false, 0),
            Some("Playing X".into())
        );
        assert_eq!(say::disc_changed("still", 1, "X", false, 0), None);
        assert_eq!(say::paused(true), "Paused");
        assert_eq!(say::paused(false), "Playing");
        assert_eq!(say::FINISHED, "Finished");
        assert_eq!(say::menu_option(2, 6), "Menu option 2 of 6");
        assert_eq!(
            say::not_sure_which("playlist"),
            "Not sure which playlist is the film. See Disc, Why this playlist"
        );
        assert_eq!(say::window_title(""), "WittyMediaPlayer");
        assert_eq!(say::cd_title(""), "Audio CD — WittyMediaPlayer");
        assert_eq!(say::playing_file("a.mkv"), "Playing a.mkv");
        let g = disc_guide();
        assert_eq!(
            say::disc_opened(&[], false, &DiscPick::default(), &g, ""),
            "The main feature is titles 7, 3, 2:00:00. The disc engine is sure of it."
        );
        assert!(
            say::disc_opened(&[], false, &DiscPick::default(), &g, "Hi.")
                .starts_with("Hi. The main feature")
        );
        assert_eq!(
            say::disc_opened(&["Note".into()], true, &DiscPick::default(), &g, ""),
            "Note"
        );
        assert_eq!(
            say::title_as_feature_label(&g, 6),
            ("title:6".to_string(), "Title 6".to_string())
        );
        assert_eq!(
            say::title_as_feature_label(&g, 9),
            (String::new(), "Title 9".to_string())
        );
        assert_eq!(
            say::title_as_feature_label(&DiscGuide::default(), 4).1,
            "Title 4"
        );
    }
}
