//! The player's settings: one JSON file in the player's settings folder (`settings.json`, beside the
//! `themes` folder, where the uninstaller looks).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::options::{self, Choices};
use crate::queue::Queue;
use crate::theme::settings_dir;

pub const FILE_NAME: &str = "settings.json";
/// How many files the Recent menu keeps.
pub const MAX_RECENT: usize = 8;
/// How many places are kept.
pub const MAX_PLACES: usize = 200;
/// Something shorter than this starts over: there is no place in it to keep.
const SHORTEST: f64 = 120.0;

/// Where the window was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
    /// Closed in full screen: the window opens in full screen again.
    #[serde(default)]
    pub fullscreen: bool,
}

/// What the viewer chose for a disc's film, kept by the disc's fingerprint (see [`crate::disc_memory`]).
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiscFilmEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: i32,
    #[serde(default)]
    pub label: String,
    /// Seconds since 1970, to know which are oldest.
    #[serde(default)]
    pub when: i64,
}

/// Where pictures of a film are kept until the viewer chooses another folder.
pub fn pictures_folder() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
        .join("WittyMediaPlayer")
}

/// Where something was left.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// A file's path, or a disc's fingerprint after `disc:`.
    pub of: String,
    /// The disc's title; 0 for a file.
    pub title: i32,
    /// In seconds.
    pub at: f64,
    pub length: f64,
}

/// The CD screen's choices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CdSettings {
    /// The early-desktop look rather than the app's theme.
    pub classic: bool,
    pub visual: i32,
    pub visuals_on: bool,
    pub format: String,
    /// The quality last used with each format.
    pub quality: BTreeMap<String, String>,
    pub folder: Option<String>,
    pub template: Option<String>,
    pub secure: bool,
    pub offset: i32,
    /// Compare copies with other people's. It asks two databases, so it is off until somebody turns it on.
    pub compare: bool,
}

impl Default for CdSettings {
    fn default() -> Self {
        CdSettings {
            classic: true,
            visual: 0,
            visuals_on: false,
            format: "flac".into(),
            quality: BTreeMap::new(),
            folder: None,
            template: None,
            secure: true,
            offset: 0,
            compare: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub window: Option<WindowGeometry>,
    /// 0 to 100.
    pub volume: i32,
    pub muted: bool,
    pub theme: String,
    /// Draw no gloss, glass, bevel or scene: the flat look.
    pub flat_look: bool,
    /// Obey a disc's restrictions on skipping and changing tracks (default on).
    pub obey_locks: bool,
    /// Show forced captions when subtitles are off (default on).
    pub forced_subs: bool,
    /// The first-run look has been chosen.
    pub look_chosen: bool,
    /// A Java of the viewer's own, for a Blu-ray's menus that are Java programs (BD-J). Empty is the one that comes
    /// with the player.
    pub java_folder: String,
    /// Look for disc module updates at start (default off: then the player never touches the network).
    pub check_modules: bool,
    pub recent: Vec<String>,
    pub last_dir: String,
    pub image_dir: String,
    pub audio_language: Option<String>,
    pub subtitle_language: String,
    pub disc_film: BTreeMap<String, DiscFilmEntry>,
    pub cd: CdSettings,
    /// What the settings pages change.
    pub choices: Choices,
    pub queue: Queue,
    /// Where things were left, the newest first.
    pub places: Vec<Place>,
    /// Keys other parts of the player keep (the visualizer's, say), which survive a load and a save.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            window: None,
            volume: 100,
            muted: false,
            theme: "default".into(),
            flat_look: false,
            obey_locks: true,
            forced_subs: true,
            look_chosen: false,
            java_folder: String::new(),
            check_modules: false,
            recent: Vec::new(),
            last_dir: String::new(),
            image_dir: String::new(),
            audio_language: None,
            subtitle_language: String::new(),
            disc_film: BTreeMap::new(),
            cd: CdSettings::default(),
            choices: Choices::default(),
            queue: Queue::default(),
            places: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The settings file in the player's settings folder.
    pub fn default_path() -> PathBuf {
        settings_dir().join(FILE_NAME)
    }

    /// Reads a settings file. One that isn't there, or can't be read, gives the defaults.
    pub fn load(path: &Path) -> Settings {
        let mut s: Settings = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::warn!(
                    "the settings file {} can't be read ({e}): using the defaults",
                    path.display()
                );
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        s.volume = s.volume.clamp(0, 100);
        s.recent.truncate(MAX_RECENT);
        s.places.truncate(MAX_PLACES);
        s.queue.tidy();
        options::tidy(&mut s);
        s
    }

    pub fn load_default() -> Settings {
        Settings::load(&Settings::default_path())
    }

    /// Writes the file whole or not at all: to a temporary beside it, then into place.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // The queue names what was opened too, so it is written only when that may be remembered.
        let text = if self.choices.remember {
            serde_json::to_string_pretty(self)
        } else {
            serde_json::to_string_pretty(&Self {
                queue: Default::default(),
                ..self.clone()
            })
        }
        .map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    pub fn save_default(&self) -> std::io::Result<()> {
        self.save(&Settings::default_path())
    }

    /// Puts a path at the top of the Recent list, once, keeping the newest eight. Nothing is kept when the viewer
    /// wants nothing remembered.
    pub fn remember_recent(&mut self, path: &str) {
        if !self.choices.remember {
            return;
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(MAX_RECENT);
    }

    /// Takes one out of the Recent list, and its place with it.
    pub fn forget(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.places.retain(|p| p.of != path);
    }

    /// Forgets everything that was opened: the list, the places, and the folders the dialogs start in.
    pub fn clear_history(&mut self) {
        self.recent.clear();
        self.places.clear();
        self.last_dir.clear();
        self.image_dir.clear();
    }

    /// Keeps where something was left. At its very start or in its last twentieth there is nothing to go on from, so
    /// the place it had goes. Whether anything changed.
    pub fn keep_place(&mut self, place: Place) -> bool {
        let had = self.places.len();
        let same = self.places.first() == Some(&place);
        self.places.retain(|p| p.of != place.of);
        let worth = self.choices.remember
            && !place.of.is_empty()
            && place.length >= SHORTEST
            && place.at >= 10.0
            && place.at < place.length * 0.95;
        if worth {
            self.places.insert(0, place);
            self.places.truncate(MAX_PLACES);
            return !same;
        }
        had != self.places.len()
    }

    /// Where something was left.
    pub fn place(&self, of: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.of == of)
    }

    /// The notice about flashing light was read and accepted: it is asked once for the whole player, before any
    /// visuals first start.
    pub fn flashing_notice_seen(&self) -> bool {
        self.extra
            .get("visualizer")
            .and_then(|v| v.get("notice"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_flashing_notice_seen(&mut self) {
        let v = self
            .extra
            .entry("visualizer".into())
            .or_insert_with(|| Value::Object(Default::default()));
        match v.as_object_mut() {
            Some(o) => {
                o.insert("notice".into(), Value::Bool(true));
            }
            None => *v = serde_json::json!({ "notice": true }),
        }
    }

    pub fn set_volume(&mut self, percent: i32) {
        self.volume = percent.clamp(0, 100);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_players() {
        let s = Settings::default();
        assert!(
            s.obey_locks && s.forced_subs && !s.look_chosen && !s.check_modules && !s.flat_look
        );
        assert_eq!((s.volume, s.theme.as_str()), (100, "default"));
        assert!(s.cd.secure && s.cd.classic);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn settings_round_trip_and_keep_strangers_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep").join(FILE_NAME);
        assert_eq!(Settings::load(&path), Settings::default()); // nothing there yet
        let mut s = Settings::default();
        s.window = Some(WindowGeometry {
            x: 10,
            y: 20,
            width: 1120,
            height: 720,
            maximized: false,
            fullscreen: true,
        });
        s.set_volume(250);
        s.theme = "aeroday".into();
        s.look_chosen = true;
        s.remember_recent("/a.mkv");
        s.extra
            .insert("visualizer".into(), serde_json::json!({"notice": true}));
        s.save(&path).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        let back = Settings::load(&path);
        assert_eq!(back, s);
        assert_eq!(back.volume, 100);
        assert_eq!(back.extra["visualizer"]["notice"], true);
    }

    #[test]
    fn damaged_or_old_files_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(
            &path,
            r#"{"volume":-4,"recent":["1","2","3","4","5","6","7","8","9","10"]}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.volume, 0);
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert!(s.obey_locks); // a missing key is its default
    }

    #[test]
    fn recent_keeps_eight_newest_once() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.remember_recent(&format!("/f{i}"));
        }
        s.remember_recent("/f5");
        assert_eq!(s.recent.len(), 8);
        assert_eq!(s.recent[0], "/f5");
        assert_eq!(s.recent.iter().filter(|p| *p == "/f5").count(), 1);
        s.clear_history();
        assert!(s.recent.is_empty());
    }

    // Was: src/visual (confirmFirstUse: asked once for the whole app, kept as visualizer/notice)
    #[test]
    fn the_flashing_notice_is_asked_once() {
        let mut s = Settings::default();
        assert!(!s.flashing_notice_seen());
        s.extra
            .insert("visualizer".into(), serde_json::json!({ "effect": "bars" }));
        s.set_flashing_notice_seen();
        assert!(s.flashing_notice_seen());
        assert_eq!(
            s.extra["visualizer"]["effect"], "bars",
            "what else the visualizer keeps stays"
        );
    }

    fn left(of: &str, at: f64) -> Place {
        Place {
            of: of.into(),
            title: 0,
            at,
            length: 3600.0,
        }
    }

    #[test]
    fn a_place_is_kept_until_the_end_is_near() {
        let mut s = Settings::default();
        assert!(s.keep_place(left("/a.mkv", 600.0)));
        assert!(!s.keep_place(left("/a.mkv", 600.0)), "nothing new");
        assert!(s.keep_place(left("/b.mkv", 60.0)));
        assert!(s.keep_place(left("/a.mkv", 700.0)));
        assert_eq!(s.places.len(), 2);
        assert_eq!(s.place("/a.mkv").unwrap().at, 700.0);
        assert!(s.keep_place(left("/a.mkv", 3500.0)), "seen to the end");
        assert!(s.place("/a.mkv").is_none());
        assert!(!s.keep_place(left("/c.mkv", 3.0)), "hardly begun");
        let short = Place {
            length: 60.0,
            ..left("/song.flac", 30.0)
        };
        assert!(!s.keep_place(short));
        for i in 0..MAX_PLACES + 9 {
            s.keep_place(left(&format!("/{i}"), 600.0));
        }
        assert_eq!(s.places.len(), MAX_PLACES);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn the_history_goes_whole_and_the_settings_and_the_queue_stay() {
        let mut s = Settings::default();
        s.volume = 40;
        s.last_dir = "/films".into();
        s.image_dir = "/images".into();
        s.queue.add(["/q.mkv".to_string()]);
        for path in ["/a.mkv", "/b.mkv"] {
            s.remember_recent(path);
            s.keep_place(left(path, 600.0));
        }
        s.forget("/a.mkv");
        assert_eq!(s.recent, ["/b.mkv"]);
        assert!(s.place("/a.mkv").is_none() && s.place("/b.mkv").is_some());
        s.clear_history();
        let mut want = Settings::default();
        want.volume = 40;
        want.queue = s.queue.clone();
        assert_eq!(s, want);
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("/films") && !text.contains("/b.mkv"));
    }

    #[test]
    fn nothing_is_remembered_when_the_viewer_wants_that() {
        let mut s = Settings::default();
        s.keep_place(left("/a.mkv", 600.0));
        s.choices.remember = false;
        s.remember_recent("/b.mkv");
        s.keep_place(left("/b.mkv", 600.0));
        assert!(s.recent.is_empty());
        assert!(s.place("/b.mkv").is_none());
    }

    #[test]
    fn a_file_with_impossible_choices_loads_with_the_usual_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(
            &path,
            r#"{"choices":{"shape":"round","step":7,"text_size":4000,"keys":{"play":"5","mute":"x"}},
                "queue":{"items":["/a.mkv"],"at":9}}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert_eq!((s.choices.shape.as_str(), s.choices.step), ("auto", 10));
        assert_eq!(s.choices.text_size, 100);
        assert_eq!(s.choices.keys.len(), 1, "a digit can't be a key's");
        assert_eq!(s.queue.at, None);
    }
}
