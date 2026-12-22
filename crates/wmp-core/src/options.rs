//! What the settings pages change, as one table: each choice's page, words, values and place in [`Settings`]. The
//! pages are drawn from it, a page is set back from it, and settings are exported and imported by it, so a file from
//! elsewhere can only choose what a person could have chosen here.

use crate::later;
use crate::say;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::keys;
use crate::settings::Settings;
use crate::subtitles::language_name;
use crate::words::{self, tr};

pub const PLAYBACK: &str = "settings";
pub const PICTURE: &str = "picture";
pub const SOUND: &str = "sound";
pub const SUBTITLES: &str = "subtitles";
pub const DISCS: &str = "discs";
pub const KEYS: &str = "keys";
pub const LOOK: &str = "look";
pub const UPDATES: &str = "modules";
/// Every page that can be set back.
pub const PAGES: &[&str] = &[
    PLAYBACK, PICTURE, SOUND, SUBTITLES, DISCS, KEYS, LOOK, UPDATES,
];

/// What the viewer chose for the player itself. The table below says what each may be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// Go on from where a file was left.
    pub resume: bool,
    /// Keep a list of what was opened, and where it was left.
    pub remember: bool,
    /// Seconds the arrows go.
    pub step: i64,
    /// Go on with the queue when a file ends.
    pub go_on: bool,
    /// `off`, `one` or `all`.
    pub repeat: String,
    /// The computer doesn't go to sleep while something plays.
    pub awake: bool,
    /// Decode with the graphics hardware where there is some.
    pub hardware: bool,
    /// The picture's shape: see [`SHAPES`].
    pub shape: String,
    /// Pictures of the film over the time line.
    pub previews: bool,
    pub on_top: bool,
    /// Where pictures of the film are kept. Empty is the player's own folder among the person's pictures.
    pub pictures: String,
    /// The player's own words are in this language, by its tag; empty is the system's.
    pub words: String,
    /// Which loudness the files' tags are followed for: `off`, `track` or `album`.
    pub level: String,
    /// The visualizer comes on by itself while music plays.
    pub visuals: bool,
    /// Milliseconds the sound is heard later than the file says; less than nothing is earlier.
    pub sound_delay: i64,
    /// Milliseconds subtitles come later.
    pub subtitle_delay: i64,
    /// Percent.
    pub subtitle_size: i64,
    pub subtitle_colour: String,
    pub subtitle_back: String,
    pub subtitle_place: String,
    /// Percent of the size the system asks for.
    pub text_size: i64,
    pub less_motion: bool,
    pub contrast: bool,
    /// The keys the viewer changed, by what they do (see [`keys::BINDABLE`]).
    pub keys: BTreeMap<String, char>,
}

impl Default for Choices {
    fn default() -> Self {
        Choices {
            resume: true,
            remember: true,
            step: 10,
            go_on: true,
            repeat: "off".into(),
            awake: true,
            hardware: true,
            shape: "auto".into(),
            previews: true,
            on_top: false,
            pictures: String::new(),
            words: String::new(),
            level: "track".into(),
            visuals: true,
            sound_delay: 0,
            subtitle_delay: 0,
            subtitle_size: 100,
            subtitle_colour: "white".into(),
            subtitle_back: "edge".into(),
            subtitle_place: "low".into(),
            text_size: 100,
            less_motion: false,
            contrast: false,
            keys: BTreeMap::new(),
        }
    }
}

/// The picture's shapes, by name and in words.
pub const SHAPES: &[(&str, &str)] = &[
    ("auto", later!("As the film is")),
    ("fill", later!("Fill the window, edges cut off")),
    ("stretch", later!("Stretched to the window")),
    ("4:3", "4:3"),
    ("16:9", "16:9"),
    ("2.39:1", "2.39:1"),
];

/// How far a delay goes either way, and by how much at a time.
pub const DELAY_MOST: i64 = 10_000;
pub const DELAY_STEP: i64 = 50;

const LANGUAGES: &[&str] = &[
    "", "en", "ar", "zh", "cs", "da", "nl", "fi", "fr", "de", "el", "he", "hi", "hu", "it", "ja",
    "ko", "no", "pl", "pt", "ro", "ru", "es", "sv", "th", "tr", "uk", "vi",
];

/// What a choice may be.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Switch,
    /// One of these, by value and in words.
    Pick(&'static [(&'static str, &'static str)]),
    /// A number from the first to the second, by the third, with its unit.
    Step(i64, i64, i64, &'static str),
    /// A language, or as the file has it.
    Language,
    /// A language the player's own words can be had in, or the system's.
    Words,
}

pub struct Choice {
    pub key: &'static str,
    pub page: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub kind: Kind,
    get: fn(&Settings) -> Value,
    put: fn(&mut Settings, &Value),
}

macro_rules! switch {
    ($key:literal, $page:expr, $title:expr, $note:expr, $($at:ident).+) => {
        Choice {
            key: $key,
            page: $page,
            title: $title,
            note: $note,
            kind: Kind::Switch,
            get: |s| json!(s.$($at).+),
            put: |s, v| s.$($at).+ = v.as_bool().unwrap_or_default(),
        }
    };
}
macro_rules! pick {
    ($key:literal, $page:expr, $title:expr, $note:expr, $of:expr, $($at:ident).+) => {
        Choice {
            key: $key,
            page: $page,
            title: $title,
            note: $note,
            kind: Kind::Pick($of),
            get: |s| json!(s.$($at).+.to_string()),
            put: |s, v| {
                if let Some(to) = v.as_str().and_then(|v| v.parse().ok()) {
                    s.$($at).+ = to;
                }
            },
        }
    };
}
macro_rules! step {
    ($key:literal, $page:expr, $title:expr, $note:expr, $range:expr, $($at:ident).+) => {
        Choice {
            key: $key,
            page: $page,
            title: $title,
            note: $note,
            kind: Kind::Step($range.0, $range.1, $range.2, $range.3),
            get: |s| json!(s.$($at).+),
            put: |s, v| s.$($at).+ = v.as_i64().unwrap_or_default() as _,
        }
    };
}

pub const CHOICES: &[Choice] = &[
    switch!(
        "playback.resume",
        PLAYBACK,
        later!("Go on from where a file was left"),
        later!("0 on the keyboard starts it over."),
        choices.resume
    ),
    switch!(
        "playback.remember",
        PLAYBACK,
        later!("Remember what was opened"),
        later!(
            "The list on the start page, where each one was left, and the queue. It stays on this computer."
        ),
        choices.remember
    ),
    switch!(
        "playback.goOn",
        PLAYBACK,
        later!("Go on with the queue when a file ends"),
        "",
        choices.go_on
    ),
    switch!(
        "playback.awake",
        PLAYBACK,
        later!("Keep the computer awake while something plays"),
        "",
        choices.awake
    ),
    switch!(
        "playback.hardware",
        PLAYBACK,
        later!("Use the graphics hardware for video"),
        later!("Turn this off if pictures come out broken. It counts from the next file."),
        choices.hardware
    ),
    pick!(
        "playback.repeat",
        PLAYBACK,
        later!("Repeat"),
        "",
        &[
            ("off", later!("Off")),
            ("one", later!("This file")),
            ("all", later!("The whole queue"))
        ],
        choices.repeat
    ),
    pick!(
        "playback.step",
        PLAYBACK,
        later!("How far back and forward go"),
        "",
        &[
            ("5", "5 seconds"),
            ("10", "10 seconds"),
            ("15", "15 seconds"),
            ("30", "30 seconds"),
            ("60", "1 minute")
        ],
        choices.step
    ),
    switch!(
        "picture.previews",
        PICTURE,
        later!("Pictures over the time line"),
        later!("A small picture of the place the pointer is at."),
        choices.previews
    ),
    switch!(
        "picture.onTop",
        PICTURE,
        later!("Keep the window over the others"),
        "",
        choices.on_top
    ),
    pick!(
        "picture.shape",
        PICTURE,
        later!("Picture shape"),
        "",
        SHAPES,
        choices.shape
    ),
    step!(
        "sound.volume",
        SOUND,
        later!("Volume"),
        "",
        (0, 100, 5, "%"),
        volume
    ),
    pick!(
        "sound.level",
        SOUND,
        later!("Make music equally loud"),
        later!(
            "From what the files say about how loud they are. One that says nothing plays as it is."
        ),
        &[
            ("track", later!("Every song")),
            ("album", later!("Every album")),
            ("off", later!("Off"))
        ],
        choices.level
    ),
    switch!(
        "sound.visuals",
        SOUND,
        later!("Show the visualizer while music plays"),
        later!("V turns it off and on at any time."),
        choices.visuals
    ),
    step!(
        "sound.delay",
        SOUND,
        later!("Sound later or earlier than the picture"),
        later!("For headphones and speakers that are late: less than nothing is earlier."),
        (-DELAY_MOST, DELAY_MOST, DELAY_STEP, "ms"),
        choices.sound_delay
    ),
    Choice {
        key: "sound.language",
        page: SOUND,
        title: later!("Language to hear"),
        note: later!("Used when a file or a disc has it."),
        kind: Kind::Language,
        get: |s| json!(s.audio_language.clone().unwrap_or_default()),
        put: |s, v| {
            s.audio_language = v.as_str().filter(|v| !v.is_empty()).map(str::to_string);
        },
    },
    pick!(
        "subtitles.size",
        SUBTITLES,
        later!("Size"),
        "",
        &[
            ("75", later!("Small")),
            ("100", later!("Usual")),
            ("125", later!("Large")),
            ("150", later!("Larger")),
            ("200", later!("Largest"))
        ],
        choices.subtitle_size
    ),
    pick!(
        "subtitles.colour",
        SUBTITLES,
        later!("Colour"),
        "",
        &[
            ("white", later!("White")),
            ("yellow", later!("Yellow")),
            ("cyan", later!("Light blue")),
            ("green", later!("Green"))
        ],
        choices.subtitle_colour
    ),
    pick!(
        "subtitles.back",
        SUBTITLES,
        later!("Behind the words"),
        "",
        &[
            ("edge", later!("A dark edge")),
            ("shade", "A shade"),
            ("solid", later!("Solid black"))
        ],
        choices.subtitle_back
    ),
    pick!(
        "subtitles.place",
        SUBTITLES,
        later!("Place"),
        "",
        &[
            ("low", later!("At the foot")),
            ("raised", later!("Higher up")),
            ("top", later!("At the top"))
        ],
        choices.subtitle_place
    ),
    step!(
        "subtitles.delay",
        SUBTITLES,
        later!("Subtitles later or earlier"),
        later!(
            "For the file that plays: the next one starts without. Less than nothing is earlier."
        ),
        (-DELAY_MOST, DELAY_MOST, DELAY_STEP, "ms"),
        choices.subtitle_delay
    ),
    pick!(
        "subtitles.language",
        SUBTITLES,
        later!("Language to read"),
        later!("Turned on when a file or a disc has it."),
        &[],
        subtitle_language
    )
    .language(),
    switch!(
        "discs.locks",
        DISCS,
        later!("Obey the disc's restrictions"),
        later!(
            "Some discs forbid skipping warnings or changing tracks at certain points, as a disc player would."
        ),
        obey_locks
    ),
    switch!(
        "discs.forced",
        DISCS,
        later!("Show forced captions when subtitles are off"),
        "",
        forced_subs
    ),
    switch!(
        "discs.secure",
        DISCS,
        later!("Read a CD twice when copying it"),
        later!("Slower, and finds what a scratch hides."),
        cd.secure
    ),
    switch!(
        "discs.compare",
        DISCS,
        later!("Compare copies of a CD with other people's"),
        later!("Sends the disc's table of contents to two databases, and nothing else."),
        cd.compare
    ),
    switch!(
        "discs.classic",
        DISCS,
        later!("The CD screen's classic look"),
        "",
        cd.classic
    ),
    pick!(
        "look.words",
        LOOK,
        later!("Language"),
        later!("The player's own words. What nobody has translated yet is in English."),
        &[],
        choices.words
    )
    .words(),
    pick!(
        "look.text",
        LOOK,
        later!("Text size"),
        later!("Of the pages, on top of what the system asks for."),
        &[
            ("100", later!("Usual")),
            ("125", later!("Large")),
            ("150", later!("Larger")),
            ("200", later!("Largest"))
        ],
        choices.text_size
    ),
    switch!(
        "look.motion",
        LOOK,
        later!("Less motion"),
        later!("Also when the system asks for it."),
        choices.less_motion
    ),
    switch!(
        "look.contrast",
        LOOK,
        later!("High contrast"),
        later!("Stronger borders and plain text colours. Also when the system asks for it."),
        choices.contrast
    ),
    switch!(
        "updates.atStart",
        UPDATES,
        later!("Look when the player starts"),
        "",
        check_modules
    ),
];

impl Choice {
    const fn words(mut self) -> Choice {
        self.kind = Kind::Words;
        self
    }

    const fn language(mut self) -> Choice {
        self.kind = Kind::Language;
        self
    }

    fn allows(&self, v: &Value) -> bool {
        match self.kind {
            Kind::Switch => v.is_boolean(),
            Kind::Pick(of) => v.as_str().is_some_and(|v| of.iter().any(|(k, _)| *k == v)),
            Kind::Step(least, most, ..) => v.as_i64().is_some_and(|v| (least..=most).contains(&v)),
            Kind::Language => v.as_str().is_some_and(|v| LANGUAGES.contains(&v)),
            Kind::Words => v
                .as_str()
                .is_some_and(|v| v.is_empty() || words::languages().any(|l| l.0 == v)),
        }
    }
}

/// One choice as a page shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub key: String,
    pub title: String,
    pub note: String,
    /// A switch, and whether it is on.
    pub on: Option<bool>,
    /// What can be picked: the value, its words, and whether it is the one.
    pub picks: Vec<(String, String, bool)>,
    /// A number in words, and what a step down and up would make it.
    pub number: Option<(String, Option<i64>, Option<i64>)>,
}

fn choice(key: &str) -> Option<&'static Choice> {
    CHOICES.iter().find(|c| c.key == key)
}

/// A page's choices, as they are now.
pub fn rows(s: &Settings, page: &str) -> Vec<Row> {
    rows_of(s, |c| c.page == page)
}

/// The choices the first run asks for.
pub fn first_rows(s: &Settings) -> Vec<Row> {
    rows_of(s, |c| {
        ["playback.remember", "updates.atStart"].contains(&c.key)
    })
}

fn rows_of(s: &Settings, wanted: impl Fn(&Choice) -> bool) -> Vec<Row> {
    CHOICES
        .iter()
        .filter(|c| wanted(c))
        .map(|c| {
            let now = (c.get)(s);
            let is = now.as_str().unwrap_or_default();
            let mut row = Row {
                key: c.key.into(),
                title: tr(c.title).into(),
                note: tr(c.note).into(),
                ..Row::default()
            };
            match c.kind {
                Kind::Switch => row.on = now.as_bool(),
                Kind::Pick(of) => {
                    row.picks = of
                        .iter()
                        .map(|(k, words)| (k.to_string(), tr(words).to_string(), *k == is))
                        .collect();
                }
                Kind::Language => {
                    row.picks = LANGUAGES
                        .iter()
                        .map(|k| {
                            let words = if k.is_empty() {
                                tr("As the file has it").to_string()
                            } else {
                                language_name(k)
                            };
                            (k.to_string(), words, *k == is)
                        })
                        .collect();
                }
                Kind::Words => {
                    let system = ("", tr("As the computer has it"));
                    row.picks = std::iter::once(system)
                        .chain(words::languages())
                        .map(|(k, words)| (k.to_string(), words.to_string(), k == is))
                        .collect();
                }
                Kind::Step(least, most, by, unit) => {
                    let n = now.as_i64().unwrap_or(least);
                    row.number = Some((
                        format!("{n} {}", tr(unit)),
                        (n > least).then(|| (n - by).max(least)),
                        (n < most).then(|| (n + by).min(most)),
                    ));
                }
            }
            row
        })
        .collect()
}

/// Makes a choice. What it can't be is refused, and nothing changes.
pub fn set(s: &mut Settings, key: &str, value: &Value) -> Result<(), String> {
    let c = choice(key).ok_or_else(|| say!("There is no setting called {key}.", key))?;
    if !c.allows(value) {
        return Err(say!("{title} can't be set to that.", title = c.title));
    }
    (c.put)(s, value);
    Ok(())
}

/// Sets a page back as it was when the player was new. Nothing that was opened is forgotten by it.
pub fn reset(s: &mut Settings, page: &str) {
    let new = Settings::default();
    for c in CHOICES.iter().filter(|c| c.page == page) {
        (c.put)(s, &(c.get)(&new));
    }
    match page {
        PLAYBACK => {
            // The visualizer's own choices, but not that the notice about flashing light was read.
            if let Some(v) = s.extra.get_mut("visualizer").and_then(Value::as_object_mut) {
                v.retain(|k, _| k == "notice");
            }
        }
        PICTURE => s.choices.pictures.clear(),
        DISCS => s.java_folder.clear(),
        KEYS => s.choices.keys.clear(),
        LOOK => {
            s.theme = new.theme;
            s.flat_look = new.flat_look;
        }
        _ => {}
    }
}

/// Puts right what a settings file has and a page couldn't have made.
pub(crate) fn tidy(s: &mut Settings) {
    let new = Settings::default();
    for c in CHOICES {
        if !c.allows(&(c.get)(s)) {
            (c.put)(s, &(c.get)(&new));
        }
    }
    let had = std::mem::take(&mut s.choices.keys);
    for (id, key) in had {
        let _ = keys::bind(&mut s.choices.keys, &id, key);
    }
}

const FILE_IS: &str = "WittyMediaPlayer settings";

/// The settings as a file to take to another computer: the choices, the theme and the keys. Not what was opened, nor
/// any folder of this computer.
pub fn export(s: &Settings) -> String {
    let choices: Map<String, Value> = CHOICES
        .iter()
        .map(|c| (c.key.to_string(), (c.get)(s)))
        .collect();
    let file = json!({
        "file": FILE_IS,
        "choices": choices,
        "theme": s.theme,
        "flat": s.flat_look,
        "keys": s.choices.keys,
    });
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Takes the settings of a file made by [`export`]. A file that isn't one is refused whole. What this player doesn't
/// have, or can't be, is left as it is; the answer is how many were.
pub fn import(s: &mut Settings, text: &str) -> Result<usize, String> {
    let file: Value = serde_json::from_str(text)
        .ok()
        .filter(|v: &Value| v["file"] == FILE_IS)
        .ok_or(tr("That file has no settings of WittyMediaPlayer in it."))?;
    let mut left = 0;
    for (key, value) in file["choices"].as_object().into_iter().flatten() {
        left += usize::from(set(s, key, value).is_err());
    }
    if let Some(theme) = file["theme"].as_str() {
        s.theme = theme.into();
    }
    if let Some(flat) = file["flat"].as_bool() {
        s.flat_look = flat;
    }
    if let Some(changed) = file["keys"].as_object() {
        s.choices.keys.clear();
        for (id, key) in changed {
            let mut key = key.as_str().unwrap_or_default().chars();
            let bound = match (key.next(), key.next()) {
                (Some(c), None) => keys::bind(&mut s.choices.keys, id, c).is_ok(),
                _ => false,
            };
            left += usize::from(!bound);
        }
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_starts_as_something_it_may_be() {
        let s = Settings::default();
        for c in CHOICES {
            assert!(c.allows(&(c.get)(&s)), "{}", c.key);
            assert!(PAGES.contains(&c.page), "{}", c.key);
            assert_eq!(
                CHOICES.iter().filter(|o| o.key == c.key).count(),
                1,
                "{} is there once",
                c.key
            );
        }
        for page in PAGES {
            for row in rows(&s, page) {
                let shown = row.on.is_some()
                    || row.number.is_some()
                    || row.picks.iter().filter(|p| p.2).count() == 1;
                assert!(shown, "{}", row.key);
            }
        }
    }

    #[test]
    fn a_choice_that_cannot_be_is_refused_and_changes_nothing() {
        let mut s = Settings::default();
        for (key, value) in [
            ("picture.shape", json!("round")),
            ("sound.delay", json!(99_999)),
            ("sound.delay", json!("50")),
            ("playback.resume", json!("yes")),
            ("subtitles.language", json!("xx")),
            ("recent", json!([])),
        ] {
            assert!(set(&mut s, key, &value).is_err(), "{key} {value}");
        }
        assert_eq!(s, Settings::default());
        set(&mut s, "playback.step", &json!("30")).unwrap();
        set(&mut s, "sound.delay", &json!(-150)).unwrap();
        set(&mut s, "sound.language", &json!("fr")).unwrap();
        assert_eq!((s.choices.step, s.choices.sound_delay), (30, -150));
        assert_eq!(s.audio_language.as_deref(), Some("fr"));
    }

    fn changed() -> Settings {
        let mut s = Settings::default();
        for c in CHOICES {
            let now = (c.get)(&s);
            let to = match c.kind {
                Kind::Switch => json!(!now.as_bool().unwrap()),
                Kind::Pick(of) => json!(of.iter().find(|(k, _)| now != *k).unwrap().0),
                Kind::Step(least, ..) => json!(least),
                Kind::Language => json!("fr"),
                Kind::Words => json!("en"),
            };
            set(&mut s, c.key, &to).unwrap();
        }
        keys::bind(&mut s.choices.keys, "play", 'x').unwrap();
        s.theme = "paper".into();
        s.flat_look = true;
        s.java_folder = "/java".into();
        s.choices.pictures = "/pictures".into();
        s.remember_recent("/films/a.mkv");
        s.queue.add(["/films/b.mkv".to_string()]);
        s
    }

    #[test]
    fn a_page_is_set_back_and_the_others_and_the_history_stay() {
        for page in PAGES {
            let mut s = changed();
            let before = s.clone();
            reset(&mut s, page);
            for c in CHOICES {
                let same_as = if c.page == *page {
                    &Settings::default()
                } else {
                    &before
                };
                assert_eq!((c.get)(&s), (c.get)(same_as), "{page}: {}", c.key);
            }
            assert_eq!(s.choices.keys.is_empty(), *page == KEYS, "{page}");
            assert_eq!(s.theme == "default", *page == LOOK, "{page}");
            assert_eq!(s.java_folder.is_empty(), *page == DISCS, "{page}");
            assert_eq!(s.choices.pictures.is_empty(), *page == PICTURE, "{page}");
            assert_eq!((&s.recent, &s.queue), (&before.recent, &before.queue));
        }
        let mut s = changed();
        for page in PAGES {
            reset(&mut s, page);
        }
        let mut new = Settings::default();
        (new.recent, new.queue) = (s.recent.clone(), s.queue.clone());
        assert_eq!(s, new, "all of them set back is a new player's settings");
    }

    #[test]
    fn setting_playback_back_does_not_ask_about_flashing_light_again() {
        let mut s = Settings::default();
        s.extra
            .insert("visualizer".into(), json!({"notice": true, "calm": 1}));
        reset(&mut s, PLAYBACK);
        assert!(s.flashing_notice_seen());
        assert_eq!(s.extra["visualizer"], json!({"notice": true}));
    }

    #[test]
    fn settings_go_to_another_computer_without_its_history_or_folders() {
        let s = changed();
        let file = export(&s);
        for private in ["/films", "/java", "/pictures"] {
            assert!(!file.contains(private), "{private} stays here");
        }
        let mut there = Settings::default();
        there.remember_recent("/there.mkv");
        assert_eq!(import(&mut there, &file), Ok(0));
        for c in CHOICES {
            assert_eq!((c.get)(&there), (c.get)(&s), "{}", c.key);
        }
        assert_eq!((there.theme.as_str(), there.flat_look), ("paper", true));
        assert_eq!(there.choices.keys, s.choices.keys);
        assert_eq!(there.recent, ["/there.mkv"], "what is there stays");
    }

    #[test]
    fn a_file_that_is_no_settings_is_refused() {
        let mut s = changed();
        let before = s.clone();
        for text in ["", "{", "[]", "{\"volume\": 3}", "{\"file\": \"other\"}"] {
            assert!(import(&mut s, text).is_err(), "{text}");
        }
        assert_eq!(s, before);
        // One with strange things in it: they are counted and left.
        let text = json!({
            "file": FILE_IS,
            "choices": {"sound.volume": 900, "discs.locks": true, "shell": "rm"},
            "keys": {"play": "xy", "nothing": "q"},
        });
        assert_eq!(import(&mut s, &text.to_string()), Ok(4));
        assert!(s.obey_locks);
        assert_eq!(s.volume, before.volume);
    }
}
