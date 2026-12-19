//! The player's settings: one JSON file in the player's settings folder (`settings.json`, beside the
//! `themes` folder, where the uninstaller looks).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::theme::settings_dir;

pub const FILE_NAME: &str = "settings.json";
/// How many files the Recent menu keeps.
pub const MAX_RECENT: usize = 8;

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
    /// Where Java is, for a Blu-ray's menus that are Java programs (BD-J). Empty looks for it.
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
        s.theme = crate::theme::migrate(&s.theme);
        // Keys of settings that no longer exist are not carried into the next save.
        s.extra.remove("use_vlc");
        s.extra.remove("vlc_folder");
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
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    pub fn save_default(&self) -> std::io::Result<()> {
        self.save(&Settings::default_path())
    }

    /// Puts a path at the top of the Recent list, once, keeping the newest eight.
    pub fn remember_recent(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(MAX_RECENT);
    }

    pub fn clear_recent(&mut self) {
        self.recent.clear();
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
        std::fs::write(&path, r#"{"theme":"dark-blue","volume":-4,"recent":["1","2","3","4","5","6","7","8","9","10"]}"#).unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.theme, "midnight");
        assert_eq!(s.volume, 0);
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert!(s.obey_locks); // a missing key is its default
    }

    #[test]
    fn keys_of_removed_settings_load_and_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(
            &path,
            r#"{"volume":40,"use_vlc":true,"vlc_folder":"/opt/x","obey_locks":false}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert_eq!(
            (s.volume, s.obey_locks),
            (40, false),
            "the rest still loads"
        );
        assert!(!s.extra.contains_key("use_vlc") && !s.extra.contains_key("vlc_folder"));
        s.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.to_lowercase().contains("vlc"), "{text}");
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
        s.clear_recent();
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
}
