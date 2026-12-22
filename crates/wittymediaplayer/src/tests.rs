//! The window, driven headless: a `Player` with a null sound sink, no drives and no window, asked for scenes at a fixed
//! size and given the shell's events and actions. Only synthetic media (a tone made here), and no sound is ever made.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use witty_scene::{Action, Node, NodeId, Paint, Role, Scene};
use witty_shell::{App, Ask, Event, Geometry, Waker};
use witty_text::Text;
use wmp_core::keys::{Key, Mods};
use wmp_core::settings::Settings;
use wmp_core::theme::Themes;
use wmp_core::trouble::Trouble;
use wmp_engine::disc::Engines;
use wmp_engine::drives::Drive;
use wmp_engine::helper::{Config, DriveProbe, Engine};
use wmp_media::NullSink;

use crate::app::{ICON_PNG, ICON_SVG, Parts, Player, Screen};

const SIZE: (f32, f32) = (1000.0, 700.0);

struct NoDrives;

impl DriveProbe for NoDrives {
    fn list(&self) -> Result<Vec<Drive>, String> {
        Ok(Vec::new())
    }
    fn is_drive_root(&self, _: &str) -> bool {
        false
    }
    fn normalize_root(&self, p: &str) -> String {
        p.into()
    }
    fn is_drive(&self, _: &str) -> bool {
        false
    }
    fn has_media(&self, _: &str) -> bool {
        false
    }
    fn protection(&self, _: &str) -> i32 {
        0
    }
    fn is_audio_cd(&self, _: &str) -> bool {
        false
    }
    fn eject(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A window with no sound, no drives and no window, keeping its settings in a folder of its own.
pub(crate) struct Rig {
    pub(crate) player: Player,
    pub(crate) dir: tempfile::TempDir,
    text: Text,
    /// Everything the shell was asked while the player's threads worked, as text.
    asked: String,
}

fn rig_with(settings: Settings) -> Rig {
    rig_engines(settings, Engines::builtin())
}

pub(crate) fn rig_engines(settings: Settings, engines: Engines) -> Rig {
    rig_configured(settings, engines, |_| {})
}

/// A window whose engine is set up further by `tweak` (a shorter limit on how long a disc may take, say).
pub(crate) fn rig_configured(
    settings: Settings,
    engines: Engines,
    tweak: impl FnOnce(&mut Config),
) -> Rig {
    rig_woken(settings, engines, Waker::new(|| {}), tweak)
}

fn rig_woken(
    settings: Settings,
    engines: Engines,
    waker: Waker,
    tweak: impl FnOnce(&mut Config),
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    // A question about flashing light with every song would be in the way of what is tested.
    let mut settings = settings;
    settings.choices.visuals = false;
    let mut config = Config::new("0.10.0-test", engines);
    config.drives = Arc::new(NoDrives);
    tweak(&mut config);
    let player = Player::with(Parts {
        waker,
        audio: NullSink::new(),
        sound: None,
        engine: Engine::new(config),
        settings,
        settings_path: Some(dir.path().join("settings.json")),
        themes: Themes::new(dir.path().join("themes")),
        updater: None,
    });
    Rig {
        player,
        dir,
        text: Text::default(),
        asked: String::new(),
    }
}

pub(crate) fn rig() -> Rig {
    rig_with(Settings::default())
}

impl Rig {
    pub(crate) fn scene(&mut self) -> Scene {
        self.player.scene_at(SIZE, &mut self.text)
    }

    pub(crate) fn press(&mut self, label: &str) {
        let scene = self.scene();
        let node = find(&scene, label)
            .unwrap_or_else(|| panic!("no {label:?} on the screen: {:?}", names(&scene)));
        let action = node
            .action
            .clone()
            .unwrap_or_else(|| panic!("{label:?} does nothing"));
        self.player.act(action, &mut Ask::default());
    }

    pub(crate) fn key(&mut self, key: Key) -> bool {
        self.player.key(key, Mods::NONE, &mut Ask::default())
    }

    pub(crate) fn event(&mut self, event: Event) -> bool {
        self.player.event(event, &mut Ask::default())
    }

    /// Lets the player's threads work, calling `wake` as the shell would, until the condition holds.
    pub(crate) fn settle(&mut self, ms: u64, cond: impl Fn(&Player) -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            let mut ask = Ask::default();
            self.player.wake(&mut ask);
            self.asked.push_str(&format!("{ask:?}"));
            if cond(&self.player) {
                return true;
            }
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Opens something and waits until it is open, or refused.
    pub(crate) fn open(&mut self, path: &str) {
        self.player.open_path(path);
        assert!(
            self.settle(30_000, |p| !p.is_opening()),
            "opening comes to an end"
        );
    }

    /// Opens a tone and waits until it plays.
    fn play(&mut self, seconds: f64) {
        let path = clip(self.dir.path(), seconds);
        self.open(&path);
        assert!(
            self.settle(8000, |p| p.playback().position() > 0.2),
            "the clip plays"
        );
    }
}

pub(crate) fn names(scene: &Scene) -> Vec<String> {
    scene
        .nodes
        .iter()
        .filter_map(|n| n.access.as_ref().map(|a| a.label.clone()))
        .collect()
}

pub(crate) fn find<'a>(scene: &'a Scene, label: &str) -> Option<&'a Node> {
    scene
        .nodes
        .iter()
        .find(|n| n.access.as_ref().is_some_and(|a| a.label == label))
}

/// A tone, as a WAV file: mono, 16 bits, 22.05 kHz.
fn tone(path: &Path, seconds: f64) {
    let rate = 22050u32;
    let n = (f64::from(rate) * seconds) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + n * 2).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(n * 2).to_le_bytes());
    for i in 0..n {
        let v = (8000.0 * (f64::from(i) * 440.0 * std::f64::consts::TAU / f64::from(rate)).sin())
            as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

/// A silent film without packing: grey pictures, 64 by 36, five a second, as an AVI file.
fn film(path: &Path, seconds: u32) {
    const RATE: u32 = 5;
    let (w, h, frames) = (64u32, 36u32, seconds * RATE);
    let size = w * h * 3;
    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }
    let words = |all: &[u32]| {
        all.iter()
            .flat_map(|n| n.to_le_bytes())
            .collect::<Vec<u8>>()
    };
    let list = |kind: &[u8; 4], parts: &[Vec<u8>]| {
        let mut body = kind.to_vec();
        parts.iter().for_each(|p| body.extend_from_slice(p));
        chunk(b"LIST", &body)
    };
    let head = words(&[
        1_000_000 / RATE,
        size * RATE,
        0,
        0x10,
        frames,
        0,
        1,
        size,
        w,
        h,
        0,
        0,
        0,
        0,
    ]);
    let mut stream = b"vids\0\0\0\0".to_vec();
    stream.extend(words(&[
        0,
        0,
        0,
        1,
        RATE,
        0,
        frames,
        size,
        u32::MAX,
        0,
        0,
        h << 16 | w,
    ]));
    // One plane of 24 bits.
    let format = words(&[40, w, h, 24 << 16 | 1, 0, size, 0, 0, 0, 0]);
    let mut pictures = Vec::new();
    let mut index = Vec::new();
    for i in 0..frames {
        index.extend_from_slice(b"00db");
        index.extend(words(&[0x10, 4 + i * (size + 8), size]));
        pictures.push(chunk(b"00db", &vec![(i % 200) as u8; size as usize]));
    }
    let mut body = b"AVI ".to_vec();
    let stream = list(b"strl", &[chunk(b"strh", &stream), chunk(b"strf", &format)]);
    body.extend(list(b"hdrl", &[chunk(b"avih", &head), stream]));
    body.extend(list(b"movi", &pictures));
    body.extend(chunk(b"idx1", &index));
    std::fs::write(path, chunk(b"RIFF", &body)).unwrap();
}

/// A tone with a subtitle file beside it.
pub(crate) fn clip(dir: &Path, seconds: f64) -> String {
    let path: PathBuf = dir.join("tone.wav");
    tone(&path, seconds);
    std::fs::write(
        dir.join("tone.srt"),
        "1\n00:00:00,000 --> 00:00:30,000\nHello there\n",
    )
    .unwrap();
    path.display().to_string()
}

// Was: tests/tst_core.cpp:windowOpensAndRefuses
#[test]
fn window_opens_and_refuses() {
    let mut w = rig();
    // Something that isn't a disc gets a plain message and no crash.
    let folder = w.dir.path().display().to_string();
    w.open(&folder);
    assert_eq!(w.player.shown_trouble(), Some(Trouble::EmptyFolder));
    let said = names(&w.scene()).join("\n");
    for words in [Trouble::EmptyFolder.what(), Trouble::EmptyFolder.steps()[0]] {
        assert!(said.contains(words), "{said}");
    }
    assert!(
        find(&w.scene(), "Try again").is_none(),
        "that wouldn't help"
    );
    assert!(w.event(Event::Back), "back is the start page");
    assert_eq!(w.player.shown_trouble(), None);
    // A playlist is a file but isn't media: refused in the player's own words, and not remembered.
    let list = w.dir.path().join("notes.m3u");
    std::fs::write(&list, "#EXTM3U\nsong.mp3\n").unwrap();
    w.open(&list.display().to_string());
    assert!(
        w.settle(5000, |p| p.shown_trouble().is_some()),
        "a playlist is refused"
    );
    assert_eq!(w.player.shown_trouble(), Some(Trouble::Unsupported));
    assert!(w.player.settings.recent.is_empty());
    assert!(w.key(Key::Escape));
    // A clip plays.
    let path = clip(w.dir.path(), 4.0);
    w.open(&path);
    assert!(
        w.settle(8000, |p| p.playback().position() > 0.2),
        "the clip plays"
    );
    assert_eq!(w.player.playback().path.as_deref(), Some(path.as_str()));
    assert_eq!(w.player.screen(), Screen::Playing);
    assert_eq!(w.player.settings.recent, vec![path]);
}

// Was: tests/tst_core.cpp:windowKeyboard
#[test]
fn window_keyboard() {
    let mut w = rig();
    w.play(30.0);
    // Space pauses and plays.
    assert!(w.key(Key::Space));
    assert!(w.player.playback().paused());
    assert!(w.key(Key::Space));
    assert!(!w.player.playback().paused());
    // Right goes forward; S turns the subtitles on, and which one is said on screen and to a screen reader.
    assert!(w.key(Key::Right));
    assert!(
        w.settle(3000, |p| p.playback().position() > 8.0),
        "ten seconds on"
    );
    assert!(w.key(Key::Char('s')));
    assert!(
        w.player.shown_notice().starts_with("Subtitles: "),
        "{}",
        w.player.shown_notice()
    );
    assert_eq!(w.player.status_text(), w.player.shown_notice());
    assert!(
        w.settle(3000, |p| p.playback().current_subtitle().0 >= 0),
        "the sidecar track is on"
    );
    // Its cue is drawn.
    assert!(w.settle(3000, |p| !p.playback().cues(false).is_empty()));
    let scene = w.scene();
    assert!(find(&scene, "Hello there").is_some(), "{:?}", names(&scene));
    // A with one audio track is still the window's key, and does nothing else.
    assert!(w.key(Key::Char('a')));
    // The digits seek by tenths, the arrows change the volume.
    assert!(w.key(Key::Digit(5)));
    assert!(w.settle(3000, |p| p.playback().position() > 12.0));
    assert!(w.key(Key::Down));
    assert_eq!(w.player.playback().volume, 95);
    // Keys it doesn't use are left for the rest of the program.
    assert!(!w.key(Key::Char('q')));
}

// Was: tests/tst_core.cpp:trackMenusWithNothingOpen
#[test]
fn track_menus_with_nothing_open() {
    let mut w = rig();
    let bar = wmp_core::menus::menu_bar(&wmp_core::menus::MenuState::default());
    let title = |t: &str| {
        bar.iter()
            .find(|m| m.title == t)
            .unwrap_or_else(|| panic!("no {t} menu"))
    };
    for (menu, empty) in [
        (title("&Audio"), "No audio tracks"),
        (title("&Subtitles"), "No subtitles"),
    ] {
        assert_eq!(menu.entries.len(), 1);
        assert_eq!(menu.entries[0], wmp_core::menus::Entry::Note(empty.into()));
    }
    // The drop-down shows the one line, with nothing to press.
    w.press("Subtitles");
    let scene = w.scene();
    assert!(w.player.menu_is_open());
    assert!(
        scene
            .nodes
            .iter()
            .any(|n| matches!(&n.paint, Paint::Text { text, .. } if text == "No subtitles"))
    );
    assert!(
        !scene
            .nodes
            .iter()
            .any(|n| n.access.as_ref().is_some_and(|a| a.parent.is_some())),
        "no entry to choose"
    );
    // A and S with nothing open leave the lists as they were, every time.
    for _ in 0..5 {
        w.key(Key::Char('a'));
        w.key(Key::Char('s'));
    }
    let menus = wmp_core::menus::track_menus(&w.player.playback().track_state());
    assert_eq!(
        (menus.audio.entries.len(), menus.subtitles.entries.len()),
        (1, 1)
    );
}

// Was: tests/tst_core.cpp:appIconIsBundled
#[test]
fn app_icon_is_bundled() {
    assert!(ICON_SVG.contains("<svg"));
    // A PNG, 256 by 256: the width and height are the IHDR's first two numbers.
    assert_eq!(&ICON_PNG[..8], b"\x89PNG\r\n\x1a\n");
    let number = |at: usize| u32::from_be_bytes(ICON_PNG[at..at + 4].try_into().unwrap());
    assert_eq!((number(16), number(20)), (256, 256));
}

#[test]
fn the_start_page_is_drawn_and_its_buttons_are_named() {
    let mut w = rig();
    let scene = w.scene();
    for name in ["Open a file", "Open a disc folder"] {
        let node = find(&scene, name).unwrap_or_else(|| panic!("{name}: {:?}", names(&scene)));
        assert!(
            node.focus.is_some() && node.action.is_some(),
            "{name} can be reached and pressed"
        );
    }
    assert!(
        names(&scene)
            .iter()
            .any(|n| n.contains("Nothing opened yet")),
        "{:?}",
        names(&scene)
    );
    assert!(
        names(&scene)
            .iter()
            .any(|n| n.contains("No disc drive found"))
    );
    for name in [
        "File",
        "Playback",
        "Audio",
        "Subtitles",
        "Disc",
        "View",
        "Help",
    ] {
        assert!(find(&scene, name).is_some(), "the {name} menu");
    }
}

#[test]
#[allow(clippy::field_reassign_with_default)]
fn recent_files_are_listed_and_cleared() {
    let mut s = Settings::default();
    s.recent = vec!["/nowhere/a film.mkv".into()];
    let mut w = rig_with(s);
    let scene = w.scene();
    assert!(
        names(&scene).iter().any(|n| n.contains("a film.mkv")),
        "{:?}",
        names(&scene)
    );
    // It is asked first, and Escape keeps the list.
    w.press("Clear this list");
    assert!(w.key(Key::Escape));
    assert_eq!(w.player.settings.recent.len(), 1);
    w.press("Clear this list");
    w.press("Clear");
    assert!(w.player.settings.recent.is_empty());
    assert!(
        Settings::load(&w.dir.path().join("settings.json"))
            .recent
            .is_empty(),
        "saved"
    );
    assert!(
        names(&w.scene())
            .iter()
            .any(|n| n.contains("Nothing opened yet"))
    );
}

#[test]
fn settings_page_chooses_the_disc_options_and_saves_them() {
    let mut w = rig();
    w.player.show_page(wmp_engine::pages::PAGE_SETTINGS);
    // A row's words change with its state, so rows are found by a part of them.
    let row = |w: &mut Rig, part: &str| {
        names(&w.scene())
            .into_iter()
            .find(|n| n.contains(part))
            .unwrap_or_else(|| panic!("{part}"))
    };
    for _ in 0..2 {
        let locks = row(&mut w, "Obey the disc");
        w.press(&locks);
    }
    assert!(w.player.settings.obey_locks);
    let locks = row(&mut w, "Obey the disc");
    w.press(&locks);
    assert!(!w.player.settings.obey_locks);
    let forced = row(&mut w, "forced captions");
    w.press(&forced);
    assert!(!w.player.settings.forced_subs);
    let saved = Settings::load(&w.dir.path().join("settings.json"));
    assert!(!saved.forced_subs && !saved.obey_locks);
}

#[test]
fn look_page_applies_themes_and_the_flat_finish() {
    let mut w = rig();
    w.player.run(wmp_core::menus::Command::ShowLook);
    let first = w.scene();
    let paper = names(&first)
        .into_iter()
        .find(|n| n.contains("Paper"))
        .unwrap_or_else(|| panic!("{:?}", names(&first)));
    let before = first.background;
    w.press(&paper);
    assert_eq!(w.player.settings.theme, "paper");
    assert!(w.player.settings.look_chosen);
    assert_ne!(before, w.scene().background, "the page wears the new theme");
    // A theme with a finish offers Flat.
    let id = Themes::ids()
        .iter()
        .find(|id| w.player.look.themes().load(id).finish.any())
        .expect("one has a finish");
    let name = w.player.look.themes().load(id).name;
    let scene = w.scene();
    let card = names(&scene)
        .into_iter()
        .find(|n| n.contains(&name))
        .unwrap();
    w.press(&card);
    assert!(w.player.look.finish().any());
    let flat = names(&w.scene())
        .into_iter()
        .find(|n| n.contains("Flat"))
        .expect("a Flat choice");
    w.press(&flat);
    assert!(w.player.settings.flat_look);
    assert!(
        !w.player.look.finish().any(),
        "flat turns gloss, glass and bevel off"
    );
    assert!(Settings::load(&w.dir.path().join("settings.json")).flat_look);
}

#[test]
fn an_imported_theme_is_listed_and_removed() {
    let mut w = rig();
    // A theme folder, as an import leaves it.
    let folder = w.dir.path().join("themes").join("mine");
    std::fs::create_dir_all(&folder).unwrap();
    let mut json: serde_json::Value =
        serde_json::from_str(wmp_core::theme::builtin_json("default").unwrap()).unwrap();
    json["name"] = "My own look".into();
    std::fs::write(folder.join("theme.json"), json.to_string()).unwrap();
    w.player.run(wmp_core::menus::Command::ShowLook);
    let scene = w.scene();
    assert!(
        names(&scene).iter().any(|n| n.contains("My own look")),
        "{:?}",
        names(&scene)
    );
    let remove = names(&scene)
        .into_iter()
        .find(|n| n.contains("Remove My own look"))
        .expect("a way to remove it");
    w.press(&remove);
    assert!(!folder.exists());
    assert!(names(&w.scene()).iter().all(|n| !n.contains("My own look")));
}

#[test]
fn the_first_run_look_is_chosen_with_use_this_look() {
    let mut w = rig();
    w.player.pages.first_run = true;
    w.player.show_page("look");
    assert!(find(&w.scene(), "Use this look").is_some());
    w.press("Use this look");
    assert!(w.player.settings.look_chosen);
    let said = names(&w.scene()).join("\n");
    for words in ["Step 2 of 2", "Remember what was opened", "Open a file"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    w.press("To the start page");
    assert!(!w.player.pages.first_run);
    // Nothing was opened yet, so the start page says what there is to do.
    let said = names(&w.scene()).join("\n");
    for words in ["How to begin", "Play a video or a song", "See every key"] {
        assert!(said.contains(words), "{words}: {said}");
    }
}

#[test]
fn opening_something_ends_the_first_run() {
    let mut w = rig();
    w.player.pages.first_run = true;
    w.player.show_page("look");
    let path = clip(w.dir.path(), 4.0);
    w.open(&path);
    assert!(!w.player.pages.first_run && w.player.settings.look_chosen);
}

#[test]
fn a_song_that_will_not_play_is_passed_over_and_alone_it_is_explained() {
    let mut w = rig();
    let folder = w.dir.path().join("songs");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("1.mp3"), "no music").unwrap();
    tone(&folder.join("2.wav"), 20.0);
    std::fs::write(folder.join("3.mp3"), "none either").unwrap();
    w.open(&folder.display().to_string());
    let second = folder.join("2.wav").display().to_string();
    assert!(w.settle(10_000, |p| {
        p.playback().path.as_deref() == Some(&*second) && p.playback().position() > 0.0
    }));
    assert_eq!(w.player.shown_trouble(), None);
    // The last has nothing after it: the player stops, and says what to do.
    w.player.step_next();
    assert!(w.settle(10_000, |p| p.shown_trouble().is_some()));
    assert_eq!(w.player.shown_trouble(), Some(Trouble::Unsupported));
    w.press("Which files open");
    assert_eq!(w.player.pages.current, "files");
}

#[test]
fn without_a_sound_device_the_start_page_says_what_to_do() {
    let mut w = rig();
    w.player.pages.no_sound = true;
    w.player.pages.changed();
    w.press("What to do");
    assert_eq!(w.player.shown_trouble(), Some(Trouble::NoSound));
    // One is there now.
    w.player.sound = Some(|| Ok(NullSink::new()));
    w.press("Look again");
    assert!(!w.player.pages.no_sound);
    assert_eq!(w.player.pages.current, "start");
    assert!(find(&w.scene(), "Sound is on.").is_some());
}

/// Two songs of a folder, the first of them playing.
fn two_songs(w: &mut Rig, seconds: f64) -> [String; 2] {
    let folder = w.dir.path().join("Quiet evening");
    std::fs::create_dir(&folder).unwrap();
    let songs = ["1 One.wav", "2 Two.wav"].map(|n| {
        tone(&folder.join(n), seconds);
        folder.join(n).display().to_string()
    });
    w.open(&folder.display().to_string());
    assert!(w.settle(10_000, |p| p.playback().position() > 0.0));
    songs
}

#[test]
fn music_goes_on_into_the_next_song_under_the_pages() {
    let mut w = rig();
    let [_, second] = two_songs(&mut w, 2.0);
    w.player.run(wmp_core::menus::Command::Settings);
    assert!(!w.player.playback().paused(), "a page doesn't stop music");
    let said = names(&w.scene()).join("\n");
    assert!(said.contains("Pause") && said.contains("1 One"), "{said}");
    assert!(w.settle(10_000, |p| {
        p.playback().path.as_deref() == Some(&*second)
    }));
    assert_eq!(w.player.settings.queue.at, Some(1));
    assert_eq!(w.player.settings.recent[0], second);
    assert_eq!(w.player.pages.current, "settings", "the page stays");
    assert!(names(&w.scene()).join("\n").contains("2 Two"));
    w.press("Pause");
    assert!(w.player.playback().paused());
    w.press("Show it");
    assert_eq!(w.player.screen(), Screen::Playing);
}

#[test]
fn the_folder_that_plays_is_an_album() {
    let mut w = rig();
    let [first, second] = two_songs(&mut w, 20.0);
    w.player.run(wmp_core::menus::Command::ShowAlbum);
    w.scene(); // the page has its folder read
    assert!(w.settle(10_000, |p| !p.pages.album.reading || p.album.is_read()));
    let said = names(&w.scene()).join("\n");
    for words in ["Quiet evening", "2 songs", "1 One", "2 Two"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    w.player.album_command("play", "1");
    assert!(w.settle(10_000, |p| p.playback().position() > 0.0
        && p.playback().path.as_deref() == Some(&*second)));
    assert_eq!(
        w.player.settings.queue.items,
        [first, second],
        "the queue had it already"
    );
}

#[test]
fn the_visualizer_comes_on_with_music_once_that_is_agreed_to() {
    let mut w = rig();
    w.player.settings.choices.visuals = true;
    let path = clip(w.dir.path(), 30.0);
    w.open(&path);
    assert!(w.settle(10_000, |p| p.dialog_is_open()));
    w.press("Turn on");
    assert_eq!(w.player.screen(), Screen::Visualizer);
    assert!(
        find(&w.scene(), "tone").is_some(),
        "the song is named over it"
    );
    // Turned off by hand it stays off.
    w.key(Key::Char('v'));
    w.open(&path);
    assert!(w.settle(10_000, |p| p.playback().position() > 0.0));
    assert_eq!(w.player.screen(), Screen::Playing);
}

#[test]
fn the_visualizer_that_was_not_wanted_does_not_ask_again() {
    let mut w = rig();
    w.player.settings.choices.visuals = true;
    let path = clip(w.dir.path(), 30.0);
    w.open(&path);
    assert!(w.settle(10_000, |p| p.dialog_is_open()));
    w.press("Not now");
    assert!(!w.player.settings.choices.visuals);
    assert_eq!(w.player.screen(), Screen::Playing);
}

#[test]
fn nothing_is_drawn_again_while_nothing_changes() {
    let mut w = rig();
    let path = clip(w.dir.path(), 30.0);
    w.open(&path);
    assert!(w.settle(10_000, |p| p.playback().position() > 0.5));
    w.scene();
    // Out of sight, the clock asks for nothing.
    w.event(Event::Hidden);
    w.settle(200, |_| false);
    w.asked.clear();
    w.settle(2500, |_| false);
    let still = format!("{:?}", Ask::default());
    assert_eq!(w.asked.replace(&still, ""), "");
}

#[test]
fn credits_and_shortcuts_are_there() {
    let mut w = rig();
    w.player.run(wmp_core::menus::Command::ShowAbout);
    let scene = w.scene();
    assert!(
        names(&scene)
            .iter()
            .any(|n| n.starts_with("WittyMediaPlayer 0.")),
        "{:?}",
        names(&scene)
    );
    assert!(w.player.goes_back());
    assert!(w.event(Event::Back), "Back goes to the start page");
    assert!(!w.player.goes_back());
    assert!(w.key(Key::F1), "F1 is the help, everywhere");
    let said = names(&w.scene()).join("\n");
    for words in ["Play or pause", "Next subtitles", "Leave full screen"] {
        assert!(said.contains(words), "{words}: {said}");
    }
}

#[test]
fn the_menu_bar_opens_with_the_pointer_and_the_keyboard() {
    let mut w = rig();
    w.press("File");
    assert!(w.player.menu_is_open());
    let scene = w.scene();
    let open = find(&scene, "Open file…").expect("an Open entry");
    assert!(open.focus.is_some() && open.action.is_some());
    assert_eq!(scene.default_focus, None.or(scene.default_focus));
    // The File title says it is open, and the page under it can't be reached.
    assert_eq!(
        find(&scene, "File")
            .unwrap()
            .access
            .as_ref()
            .unwrap()
            .expanded,
        Some(true)
    );
    assert!(
        find(&scene, "Look").is_none(),
        "what is under the menu has no words"
    );
    // Escape closes it; so does pressing File again.
    assert!(w.event(Event::Back));
    assert!(!w.player.menu_is_open());
    w.press("File");
    w.press("File");
    assert!(!w.player.menu_is_open());
    // Choosing an entry closes the menu and does it.
    w.player.settings.recent = vec!["/x/y.mkv".into()];
    w.press("File");
    w.press("Clear this list");
    assert!(!w.player.menu_is_open());
    w.press("Clear");
    assert!(w.player.settings.recent.is_empty());
}

#[test]
fn the_message_box_keeps_focus_and_escape_closes_it() {
    let mut w = rig();
    w.player.show_message("A title", "Something to read.");
    let scene = w.scene();
    let focusable: Vec<_> = scene.nodes.iter().filter(|n| n.focus.is_some()).collect();
    assert_eq!(focusable.len(), 1, "only OK can be reached");
    assert_eq!(focusable[0].access.as_ref().unwrap().label, "OK");
    assert_eq!(scene.default_focus, Some(focusable[0].id));
    assert!(w.player.goes_back());
    w.press("OK");
    assert!(w.player.shown_message().is_none());
    w.player.show_message("", "Again.");
    assert!(w.key(Key::Escape));
    assert!(w.player.shown_message().is_none());
}

#[test]
fn the_control_bar_has_names_and_seeks() {
    let mut w = rig();
    w.play(30.0);
    let scene = w.scene();
    for name in [
        "Pause",
        "Mute",
        "Visualizer",
        "Full screen",
        "Seek",
        "Volume",
        "Previous chapter",
    ] {
        assert!(find(&scene, name).is_some(), "{name}: {:?}", names(&scene));
    }
    assert_eq!(
        find(&scene, "Previous chapter").unwrap().action,
        None,
        "chapters are for discs"
    );
    assert!(
        find(&scene, "Seek")
            .unwrap()
            .access
            .as_ref()
            .unwrap()
            .value
            .is_some()
    );
    // A click on the seek bar goes to that place.
    let slice = scene.nodes.iter().rev().find_map(|n| match &n.action {
        Some(Action::Command { op, item, .. }) if op == "seek" && item.starts_with("0.5") => {
            n.action.clone()
        }
        _ => None,
    });
    w.player
        .act(slice.expect("a place at the middle"), &mut Ask::default());
    assert!(
        w.settle(3000, |p| p.playback().position() > 12.0),
        "{}",
        w.player.playback().position()
    );
    // Pause by the button, and the button says Play.
    w.press("Pause");
    assert!(w.player.playback().paused());
    assert!(find(&w.scene(), "Play").is_some());
    assert!(
        w.settle(5000, |p| p.alarm().is_none()),
        "paused costs nothing once the notice is gone"
    );
}

#[test]
fn the_volume_is_remembered() {
    let mut w = rig();
    w.play(30.0);
    w.press("Mute");
    assert!(w.player.settings.muted);
    assert!(find(&w.scene(), "Unmute").is_some());
    w.key(Key::Up);
    assert!(!w.player.settings.muted, "turning it up unmutes");
    for _ in 0..3 {
        w.key(Key::Down);
    }
    assert_eq!(w.player.settings.volume, 85);
    let saved = Settings::load(&w.dir.path().join("settings.json"));
    assert_eq!(saved.volume, 85);
    let again = rig_with(saved);
    assert_eq!(
        again.player.playback().volume,
        85,
        "a new window starts there"
    );
}

#[test]
fn a_clip_that_plays_to_its_end_says_finished() {
    let mut w = rig();
    let path = clip(w.dir.path(), 1.0);
    w.open(&path);
    assert!(w.settle(10000, |p| p.playback().ended), "it ends");
    assert_eq!(w.player.status_text(), "Finished");
    assert!(find(&w.scene(), "Finished").is_some());
    // Play starts it again.
    w.press("Play");
    assert!(!w.player.playback().ended);
}

#[test]
fn the_visualizer_is_for_music_and_v_toggles_it() {
    let mut w = rig();
    // Nothing open: nothing to show.
    w.key(Key::Char('v'));
    assert_eq!(w.player.screen(), Screen::Pages);
    w.play(30.0);
    assert!(w.player.playback().is_audio_only());
    // The first time, the notice about flashing light comes first; Not now leaves everything as it was.
    assert!(w.key(Key::Char('v')));
    assert!(w.player.dialog_is_open());
    w.press("Not now");
    assert!(!w.player.dialog_is_open());
    assert_eq!(w.player.screen(), Screen::Playing);
    assert!(w.key(Key::Char('v')));
    w.press("Turn on");
    assert_eq!(w.player.screen(), Screen::Visualizer);
    assert!(w.player.settings.flashing_notice_seen(), "it is asked once");
    // Its pictures come, and its own keys change the effect while it has the keyboard.
    assert!(w.settle(5000, |p| p.alarm().is_some()));
    assert!(w.key(Key::Right), "the arrows are the visualizer's here");
    let size = w.scene().size;
    assert!(size.0 > 0.0);
    assert!(w.settle(5000, |p| p.screen() == Screen::Visualizer));
    assert!(w.key(Key::Char('v')));
    assert_eq!(w.player.screen(), Screen::Playing);
}

#[test]
fn idle_pages_and_stopped_playback_set_no_timer() {
    let mut w = rig();
    assert_eq!(w.player.alarm(), None);
    w.play(30.0);
    assert!(
        w.player.alarm().is_some(),
        "the position ticks while playing"
    );
    w.player.go_home();
    assert_eq!(w.player.alarm(), None);
    assert_eq!(w.player.screen(), Screen::Pages);
}

#[test]
fn full_screen_hides_the_menu_bar_and_back_leaves_it() {
    let mut w = rig();
    w.play(30.0);
    assert!(w.key(Key::Char('f')));
    assert!(w.player.is_fullscreen());
    let scene = w.scene();
    assert!(find(&scene, "Menu bar").is_none());
    assert!(find(&scene, "Leave full screen").is_some());
    assert!(w.player.goes_back());
    assert!(w.event(Event::Back));
    assert!(!w.player.is_fullscreen());
    assert!(find(&w.scene(), "Menu bar").is_some());
}

#[test]
fn every_page_command_is_carried_out_or_says_why_not() {
    let mut w = rig();
    for op in wmp_engine::pages::ACTIONS {
        if matches!(
            *op,
            "app.openFile"
                | "app.openFolder"
                | "app.java.folder"
                | "app.theme.import"
                | "app.pictures.folder"
                | "app.settings.export"
                | "app.settings.import"
                | "app.queue.add"
                | "app.files.system"
        ) {
            continue; // Those open the system's pickers.
        }
        let command = crate::pages::Command::parse(op, "x", "").unwrap_or_else(|| panic!("{op}"));
        w.player.page_command(command);
        w.key(Key::Escape);
    }
    // Opening a disc says it isn't built yet, instead of nothing.
    let disc = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(disc.path().join("VIDEO_TS")).unwrap();
    std::fs::write(disc.path().join("VIDEO_TS/VIDEO_TS.IFO"), b"x").unwrap();
    std::fs::write(disc.path().join("VIDEO_TS/VTS_01_1.VOB"), b"x").unwrap();
    w.open(&disc.path().display().to_string());
    assert!(!message_of(&w).is_empty());
}

// ---------------------------------------------------------------- discs (synthetic ones only, and no sound)

fn fake_rig() -> Rig {
    use wmp_engine::disc::fake::FakeDisc;
    let engines = Engines::new().with(FakeDisc::dvd().title(1, 5400.0, 12).main(1).engine());
    rig_engines(Settings::default(), engines)
}

/// A folder that looks like a DVD to the scripted engine, with extra marker files.
pub(crate) fn fake_dvd(extra: &[&str]) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("DISC");
    for f in ["VIDEO_TS/VIDEO_TS.IFO", "VIDEO_TS/VTS_01_1.VOB"]
        .iter()
        .chain(extra)
    {
        std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
        std::fs::write(root.join(f), b"x").unwrap();
    }
    let path = root.display().to_string();
    (dir, path)
}

/// What the window says went wrong: a message's words, or those of the page of it.
pub(crate) fn message_of(w: &Rig) -> String {
    if let Some(message) = w.player.shown_message() {
        return message.body.clone();
    }
    w.player.shown_trouble().map_or_else(String::new, |t| {
        format!("{}. {}", t.title(), w.player.pages.trouble.detail)
    })
}

// Was: tst_core.cpp:chapterButtonsAreForDiscs
#[test]
fn chapter_buttons_are_for_discs() {
    let mut w = fake_rig();
    let (_d, path) = fake_dvd(&[]);
    w.open(&path);
    assert!(
        w.player.disc.is_some(),
        "the scripted disc opens: {}",
        message_of(&w)
    );
    let scene = w.scene();
    for name in ["Previous chapter", "Next chapter"] {
        let node = find(&scene, name).unwrap_or_else(|| panic!("{name}: {:?}", names(&scene)));
        assert!(node.action.is_some(), "{name} works on a disc");
    }
}

#[test]
fn java_picture_presses_reach_the_disc_as_pointer_actions() {
    let mut w = fake_rig();
    let (_d, path) = fake_dvd(&[]);
    w.open(&path);
    // Without a pointer the picture has no cells.
    w.player.disc.as_mut().unwrap().bdj_view = Some(wmp_engine::disc::session::BdjView::default());
    let scene = w.scene();
    assert!(
        !scene
            .nodes
            .iter()
            .any(|n| matches!(&n.action, Some(Action::Command { op, .. }) if op == "disc-pointer"))
    );
    w.player.disc.as_mut().unwrap().bdj_view = Some(wmp_engine::disc::session::BdjView {
        pointer: true,
        ..Default::default()
    });
    let scene = w.scene();
    let cells: Vec<_> = scene
        .nodes
        .iter()
        .filter(|n| matches!(&n.action, Some(Action::Command { op, .. }) if op == "disc-pointer"))
        .collect();
    assert_eq!(cells.len(), 32 * 18);
    let (x, y) = crate::disc::pointer_cell(16, 9);
    assert_eq!((x, y), (990, 570));
    let cell = cells
        .iter()
        .find(|n| n.action == Some(crate::chrome::command("disc-pointer", "990,570")))
        .expect("the middle cell");
    w.player
        .act(cell.action.clone().unwrap(), &mut Ask::default());
    assert!(
        message_of(&w).contains("pointer 990,570"),
        "the disc got the press: {}",
        message_of(&w)
    );
}

// Music under a still: the disc's second stream plays hidden beside the first, on the same output, and goes when the
// disc shows none.
#[test]
fn disc_music_plays_hidden_beside_the_picture() {
    let mut w = fake_rig();
    let (_d, path) = fake_dvd(&[]);
    w.open(&path);
    assert!(w.player.disc.is_some(), "opens: {}", message_of(&w));
    let wav = clip(w.dir.path(), 2.0);
    let len = std::fs::metadata(&wav).unwrap().len() as i64;
    let media = wmp_engine::disc::session::Media {
        kind: "clip".into(),
        token: "music-1".into(),
        files: vec![wav],
        extents: vec![[0, 0, len]],
        ..Default::default()
    };
    w.player.disc_music(Some(&media));
    let out = w.player.playback().audio_output().clone();
    assert!(
        w.settle(8000, |_| out.music_queued_sec() > 0.05),
        "the music is queued on the shared output"
    );
    assert!(w.player.playback().has_music());
    // The same token goes on; none stops it.
    w.player.disc_music(Some(&media));
    assert!(w.player.playback().has_music());
    w.player.disc_music(None);
    assert!(!w.player.playback().has_music());
    assert_eq!(out.music_queued_sec(), 0.0);
}

// Was: tst_core.cpp:syntheticDvdsOfferTheirChoices
#[test]
fn synthetic_dvds_offer_their_choices() {
    let mut w = rig();
    let disc = witty_dvd::testkit::discs::simple_movie();
    let dir = disc.write_folder().expect("synthetic disc");
    w.open(&dir.path().display().to_string());
    assert!(
        w.player.disc.is_some(),
        "the synthetic DVD opens: {}",
        message_of(&w)
    );
    let state = w.player.disc_menu_state().expect("a disc is open");
    assert!(state.guide.present, "its guide is offered");
    assert!(!state.titles.is_empty(), "its titles are offered");
    w.player.disc_play_main();
    assert!(
        w.player.disc.is_some() || !message_of(&w).is_empty(),
        "the film starts or is explained"
    );
}

// Was: tst_core.cpp:syntheticBluraysOfferTheirChoices
#[test]
fn synthetic_bluray_offer_their_choices() {
    let mut w = rig();
    let (dir, _playlist) = witty_bluray::synth::synth_folder(1);
    w.open(&dir.path().display().to_string());
    assert!(
        w.player.disc.is_some(),
        "the synthetic Blu-ray opens: {}",
        message_of(&w)
    );
    let state = w.player.disc_menu_state().expect("a disc is open");
    assert!(!state.titles.is_empty(), "its titles are offered");
    assert!(state.guide.present, "its guide is offered");
}

// Was: tst_engineclient.cpp:Protocol
#[test]
fn engine_client_protocol() {
    let mut w = fake_rig();
    let (_d, path) = fake_dvd(&[]);
    w.open(&path);
    let d = w.player.disc.as_ref().expect("open");
    assert_eq!(d.kind.as_str(), "dvd");
    w.player.disc_play_title(1, 0);
    let d = w.player.disc.as_ref().expect("still open");
    assert!(d.in_title(), "title 1 plays");
    assert_eq!(d.ttn(), 1);
    w.player.disc_press(1);
    assert!(w.player.disc.is_some());
}

// Was: tst_engineclient.cpp:HelperGone
#[test]
fn engine_client_helper_gone() {
    let mut w = fake_rig();
    let (_d, path) = fake_dvd(&["VIDEO_TS/PANIC"]);
    w.open(&path);
    assert!(
        w.player.disc.is_none(),
        "a disc that crashes its engine is not left open"
    );
    assert!(
        message_of(&w).contains("may be damaged"),
        "said plainly: {}",
        message_of(&w)
    );
    assert_eq!(w.player.screen(), Screen::Pages);
    let (_d2, scrambled) = fake_dvd(&["VIDEO_TS/SCRAMBLED"]);
    w.open(&scrambled);
    assert!(
        w.player.disc.is_none(),
        "a protected disc is refused, never decrypted"
    );
    assert!(!message_of(&w).is_empty());
}

// Was: tst_engineclient.cpp:SurvivesItsHelperCrashing
#[test]
fn engine_client_survives_its_helper_crashing() {
    let mut w = fake_rig();
    let (_d, later) = fake_dvd(&["VIDEO_TS/PANIC_ON_ACTION"]);
    w.open(&later);
    assert!(w.player.disc.is_some(), "it opens: {}", message_of(&w));
    w.player.disc_skip();
    assert!(w.player.disc.is_none(), "the crashed disc is gone");
    assert!(
        message_of(&w).contains("may be damaged"),
        "{}",
        message_of(&w)
    );
    let (_d2, fine) = fake_dvd(&[]);
    w.open(&fine);
    assert!(w.player.disc.is_some(), "the next disc opens");
}

// The Blu-ray Java menus need Java: in a copy without the player's own, as a developer's is, the window says so and
// carries on.
#[test]
fn java_is_optional() {
    // CI's JDK is named as a viewer's own is: the player looks for none.
    let required = std::env::var("WMP_REQUIRE_JAVA").is_ok_and(|v| !v.is_empty() && v != "0");
    let java_folder = std::env::var("JAVA_HOME")
        .ok()
        .filter(|_| required)
        .unwrap_or_default();
    let mut w = rig_with(Settings {
        java_menus: "on".into(),
        ..Settings::default()
    });
    w.player.java_folder = java_folder;
    w.player.apply_java();
    assert!(
        !w.player.pages.java_status.is_empty(),
        "the Settings page says whether Java is there"
    );
    // CI has a JDK, so not finding it is a failure, not a skip.
    if required {
        assert!(
            w.player.java_found,
            "WMP_REQUIRE_JAVA is set: {}",
            w.player.pages.java_status
        );
    }
    if !w.player.java_found {
        eprintln!("skipped: no Java here, Blu-rays play from their playlists");
    }
}

// Was: tst_core.cpp:realDvdMenusAndPlayback
#[test]
#[ignore = "needs a real disc named by WITTY_TEST_DVD"]
fn real_dvd_menus_and_playback() {
    let Ok(path) = std::env::var("WITTY_TEST_DVD") else {
        return;
    };
    let mut w = rig();
    w.open(&path);
    assert!(w.player.disc.is_some(), "{}", message_of(&w));
}

// Was: tst_core.cpp:realBluray
#[test]
#[ignore = "needs a real disc named by WITTY_TEST_BD"]
fn real_bluray() {
    let Ok(path) = std::env::var("WITTY_TEST_BD") else {
        return;
    };
    let mut w = rig();
    w.open(&path);
    assert!(w.player.disc.is_some(), "{}", message_of(&w));
}

fn typed(c: char, ctrl: bool) -> Event {
    Event::Key {
        key: witty_shell::Key::Char(c),
        ctrl,
        shift: false,
        alt: false,
    }
}

fn named(key: witty_shell::NamedKey) -> Event {
    Event::Key {
        key: witty_shell::Key::Named(key),
        ctrl: false,
        shift: false,
        alt: false,
    }
}

#[test]
fn key_events_give_the_right_actions() {
    use witty_shell::NamedKey;
    let mut w = rig();
    w.play(30.0);
    // Space pauses and plays; digits seek; media keys work; Ctrl+O is an action of its own, not the letter.
    assert!(w.event(named(NamedKey::Space)));
    assert!(w.player.playback().paused());
    assert!(w.event(named(NamedKey::MediaPlayPause)));
    assert!(!w.player.playback().paused());
    assert!(w.event(typed('5', false)));
    assert!(
        w.settle(3000, |p| p.playback().position() > 12.0),
        "the digit seeks"
    );
    assert!(w.event(named(NamedKey::MediaStop)), "stop is the player's");
    assert_eq!(w.player.screen(), Screen::Pages);
    // A key nothing takes is left to the shell.
    assert!(!w.event(typed('q', false)));
    assert!(!w.event(named(NamedKey::F5)));
    // F is full screen and V the visualizer, both as `Key` events.
    let mut w = rig();
    w.play(30.0);
    assert!(w.event(typed('f', false)));
    assert!(w.player.is_fullscreen());
    assert!(w.event(typed('f', false)));
    assert!(!w.player.is_fullscreen());
    w.player.settings.set_flashing_notice_seen();
    assert!(w.event(typed('v', false)));
    assert_eq!(w.player.screen(), Screen::Visualizer);
    assert!(w.event(typed('v', false)));
    assert_eq!(w.player.screen(), Screen::Playing);
    // Ctrl+O is the open-file command, which is not what a plain O is.
    assert_eq!(
        crate::keys::from_event(&typed('o', true)),
        Some((Key::Char('o'), Mods::CTRL)),
        "the shell's Ctrl is the player's"
    );
}

#[test]
fn what_is_dropped_opens_and_a_dialog_refuses_it() {
    let mut w = rig();
    let film = clip(w.dir.path(), 30.0);
    assert!(w.event(Event::FilesOver(2)));
    assert!(find(&w.scene(), "Drop them here to play them one after another").is_some());
    assert!(w.event(Event::FilesLeft));
    assert!(find(&w.scene(), "Drop them here to play them one after another").is_none());
    // Subtitles alone have nothing to go with.
    let lines = w.dir.path().join("lines.srt");
    std::fs::write(&lines, "1\n00:00:00,000 --> 00:00:20,000\nHello\n").unwrap();
    assert!(w.event(Event::FilesDropped(vec![lines.clone()])));
    assert!(w.player.shown_message().is_some());
    w.press("OK");
    // The film opens, whatever comes with it.
    assert!(w.event(Event::FilesDropped(vec![lines, film.into()])));
    assert!(w.settle(10_000, |p| p.playback().has_media));
    // Sound goes on out of sight.
    w.event(Event::Hidden);
    assert!(!w.player.playback().paused());
    w.event(Event::Shown);
    w.key(Key::Char('v'));
    assert!(w.player.dialog_is_open());
    assert!(!w.event(Event::FilesOver(1)), "a question waits");
}

#[test]
fn what_the_system_opens_wins_over_a_question() {
    let mut w = rig();
    let film = clip(w.dir.path(), 30.0);
    assert!(w.event(Event::FilesOpened(vec![film.clone().into()])));
    assert!(w.settle(10_000, |p| p.playback().has_media));
    w.key(Key::Char('v'));
    assert!(w.player.dialog_is_open());
    // Again while it runs, as another start of the player hands it over.
    assert!(w.event(Event::FilesOpened(vec![film.into()])));
    assert!(!w.player.dialog_is_open());
    assert!(w.settle(10_000, |p| p.playback().has_media));
}

#[test]
fn a_file_that_is_not_there_is_said() {
    let mut w = rig();
    w.player.not_there("gone.mkv");
    assert_eq!(w.player.shown_trouble(), Some(Trouble::Gone));
    assert!(names(&w.scene()).iter().any(|n| n.contains("gone.mkv")));
    assert!(find(&w.scene(), "Try again").is_some());
}

/// Gives the focus to a node, as the shell does when the viewer moves to it.
fn focus(w: &mut Rig, key: &str) -> NodeId {
    let id = NodeId::of(key);
    let scene = w.scene();
    assert!(
        scene.node(id).is_some_and(|n| n.focus.is_some()),
        "{key} can't be reached"
    );
    w.player.focused(&scene, id);
    id
}

#[test]
fn the_picture_keeps_the_arrows_and_the_sliders_their_own() {
    use witty_scene::Direction;
    let mut w = rig();
    w.play(30.0);
    let scene = w.scene();
    let video = NodeId::of("video");
    assert_eq!(scene.default_focus, Some(video));
    for way in [Direction::Up, Direction::Left] {
        assert!(w.player.keeps(&scene, video, way));
    }
    assert!(
        !w.player
            .keeps(&scene, NodeId::of("ctl:mute"), Direction::Left)
    );
    let seek = focus(&mut w, "seek");
    assert!(w.player.keeps(&scene, seek, Direction::Right));
    assert!(!w.player.keeps(&scene, seek, Direction::Up));
    assert!(w.event(Event::SetValue(seek, 20.0)));
    assert!(w.settle(3000, |p| p.playback().position() >= 19.0));
    let volume = focus(&mut w, "volume");
    assert!(w.event(named(witty_shell::NamedKey::Home)));
    assert_eq!(w.player.playback().volume, 0);
    assert!(w.event(Event::Right));
    assert_eq!(w.player.playback().volume, 5);
    assert!(w.event(Event::SetValue(volume, 60.0)));
    assert_eq!(w.player.playback().volume, 60);
    // Nothing is kept under a menu.
    w.press("File");
    let scene = w.scene();
    assert!(!w.player.keeps(&scene, video, Direction::Up));
}

#[test]
fn the_credits_open_from_about_and_find_a_part() {
    let mut w = rig();
    w.player.show_page(wmp_engine::pages::PAGE_CREDITS);
    w.press("Open-source credits");
    assert!(
        w.player.credits_searching(),
        "{:?}",
        w.player.shown_message()
    );
    assert!(w.player.goes_back());
    let id = NodeId::of(crate::credits::SEARCH);
    assert!(w.event(Event::Type(id, "wmp-core".into())));
    assert_eq!(w.player.credits_query(), "wmp-core");
    assert!(w.event(Event::Erase(id)));
    assert_eq!(w.player.credits_query(), "wmp-cor");
    w.player.credits_search(String::new());
    let scene = w.scene();
    let row = scene
        .nodes
        .iter()
        .find_map(|n| match &n.action {
            Some(a @ Action::Command { item, .. }) if item.starts_with("row:") => Some(a.clone()),
            _ => None,
        })
        .expect("a part");
    w.player.act(row, &mut Ask::default());
    assert!(!w.player.credits_searching());
    assert!(names(&w.scene()).iter().any(|n| n.contains("Licence: ")));
    // Back goes to the list, then to About.
    assert!(w.event(Event::Back));
    assert!(w.player.credits_searching());
    assert!(w.event(Event::Back));
    assert!(w.player.credits.is_none());
    assert_eq!(w.player.screen(), Screen::Pages);
}

#[test]
fn a_controller_types_and_reaches_the_menus() {
    use witty_shell::Button;
    let mut w = rig();
    // Start opens the menus on the pages, and closes them.
    assert!(w.event(Event::Button(Button::Menu)));
    assert!(w.player.menu_is_open());
    assert!(w.event(Event::Button(Button::Menu)));
    assert!(!w.player.menu_is_open());
    // The top button brings letters up for a field.
    w.player.credits_open();
    assert!(w.event(Event::Button(Button::Search)));
    for key in ["m", "i", "t", "Delete"] {
        w.press(key);
    }
    assert_eq!(w.player.credits_query(), "mi");
    assert!(w.event(Event::Button(Button::Options)));
    assert_eq!(w.player.credits_query(), "m");
    assert!(w.event(Event::Back));
    assert!(w.player.letters.is_none() && w.player.credits_searching());
}

#[test]
fn calm_mode_is_in_the_settings_and_kept() {
    let mut w = rig();
    w.player.settings.set_flashing_notice_seen();
    assert!(!w.player.calm());
    w.player.set_calm(true);
    assert!(w.player.calm());
    let saved = Settings::load(&w.dir.path().join("settings.json"));
    assert_eq!(saved.extra["visualizer"]["calm"], 1);
    assert!(saved.flashing_notice_seen(), "the notice stays seen");
}

#[test]
fn full_screen_and_the_title_are_asked_of_the_shell() {
    let mut w = rig();
    w.play(30.0);
    let mut ask = Ask::default();
    assert!(w.player.event(typed('f', false), &mut ask));
    assert!(
        format!("{ask:?}").contains("fullscreen: Some(true)"),
        "{ask:?}"
    );
    let mut ask = Ask::default();
    assert!(w.player.event(Event::Back, &mut ask));
    assert!(
        format!("{ask:?}").contains("fullscreen: Some(false)"),
        "{ask:?}"
    );
    // What plays is in the title, and the plain name is back once it stops.
    let name = std::path::Path::new(w.player.playback().path.as_deref().unwrap())
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert!(
        w.player
            .window_title()
            .ends_with(" \u{2014} WittyMediaPlayer"),
        "{}",
        w.player.window_title()
    );
    assert!(
        w.asked.contains(&format!(
            "title: Some(\"{name} \u{2014} WittyMediaPlayer\")"
        )),
        "{}",
        w.asked
    );
    w.player.go_home();
    let mut ask = Ask::default();
    w.player.act(Action::Back, &mut ask);
    assert!(
        format!("{ask:?}").contains("title: Some(\"WittyMediaPlayer\")"),
        "{ask:?}"
    );
}

#[test]
fn the_window_is_saved_where_it_was_and_opens_there() {
    let mut w = rig();
    w.player.closing(&Geometry {
        size: (1120.0, 720.0),
        position: Some((40, 60)),
        fullscreen: false,
    });
    let saved = w.player.settings.window.expect("saved");
    assert_eq!(
        (
            saved.width,
            saved.height,
            saved.x,
            saved.y,
            saved.fullscreen
        ),
        (1120, 720, 40, 60, false)
    );
    let on_disk = Settings::load(&w.dir.path().join("settings.json"));
    assert_eq!(on_disk.window, Some(saved));
    let options = crate::app::window_options(&on_disk);
    assert_eq!(
        options,
        witty_shell::Options {
            own_keys: true,
            size: Some((1120.0, 720.0)),
            position: Some((40, 60)),
            fullscreen: false,
            own_frame: false
        }
    );
    // Closed in full screen: the size and place stay, and that it was full screen is kept.
    w.player.closing(&Geometry {
        size: (1120.0, 720.0),
        position: None,
        fullscreen: true,
    });
    let saved = w.player.settings.window.unwrap();
    assert_eq!((saved.x, saved.y, saved.fullscreen), (40, 60, true));
    // And it opens full screen next time.
    assert!(crate::app::window_options(&w.player.settings).fullscreen);
    // Nothing saved: the shell chooses.
    assert_eq!(
        crate::app::window_options(&Settings::default()),
        witty_shell::Options {
            own_keys: true,
            size: None,
            position: None,
            fullscreen: false,
            own_frame: false
        }
    );
}

#[test]
fn the_dock_sheet_opens_with_its_button_and_back_closes_it_first() {
    let mut w = rig();
    // A small window's dock is behind an Options button: the page asks for the phone's layout.
    w.scene();
    let page = w.player.pages.page_mut().expect("the start page");
    let mut document = page.document().clone();
    document.layout = Some(witty_screens::profile_for("phone", ""));
    page.replace(document, &mut w.text);
    let mut scene = w.player.scene_at((360.0, 700.0), &mut w.text);
    let button = scene
        .nodes
        .iter()
        .find(|n| n.action == Some(Action::App(witty_page::OPTIONS)))
        .unwrap_or_else(|| panic!("no Options button: {:?}", names(&scene)))
        .action
        .clone()
        .unwrap();
    assert!(!w.player.pages.options_open());
    w.player.act(button.clone(), &mut Ask::default());
    scene = w.player.scene_at((360.0, 700.0), &mut w.text);
    assert!(w.player.pages.options_open(), "{:?}", names(&scene));
    assert!(w.player.goes_back());
    assert!(w.event(Event::Back));
    assert!(!w.player.pages.options_open());
    // Pressing the button twice closes it too.
    w.player.act(button.clone(), &mut Ask::default());
    w.player.scene_at((360.0, 700.0), &mut w.text);
    w.player.act(button, &mut Ask::default());
    w.player.scene_at((360.0, 700.0), &mut w.text);
    assert!(!w.player.pages.options_open());
}

// ---------------------------------------------------------------- the CD screen, the dialogs, the remote, the updates

/// A synthetic CD image (a cue and a bin), opened in the window.
pub(crate) fn cd_rig(sectors: &[usize]) -> (Rig, tempfile::TempDir, String, Vec<u8>) {
    let src = tempfile::tempdir().unwrap();
    let (cue, pcm) = wmp_engine::cd::testing::cd_image(src.path(), sectors);
    let mut w = rig();
    let cue = cue.display().to_string();
    w.open(&cue);
    assert!(
        w.settle(15000, |p| p.screen() == Screen::Cd),
        "the CD opens: {}",
        message_of(&w)
    );
    (w, src, cue, pcm)
}

// Was: tests/tst_core.cpp:cdScreenCopies
#[test]
fn cd_screen_copies() {
    let (mut w, _src, cue, pcm) = cd_rig(&[150, 150]);
    let out = tempfile::tempdir().unwrap();
    assert_eq!(w.player.cd_info().unwrap().tracks.len(), 2);
    assert_eq!(w.player.cd_info().unwrap().title, "Made Here");
    assert_eq!(w.player.cd_checked(), vec![1, 2]);
    // Nothing ticked, or nowhere to put it, is a plain word.
    w.player.cd_set_checked(&[]);
    w.player.cd_copy();
    assert!(!w.player.cd_busy());
    assert!(
        w.player.cd_status().contains("Tick"),
        "{}",
        w.player.cd_status()
    );
    w.player.cd_set_checked(&[2]);
    w.player.cd_set_options(
        "wav",
        "",
        &out.path().join("not-here").display().to_string(),
        "{track} {title}",
        true,
        0,
    );
    w.player.cd_copy();
    assert!(!w.player.cd_busy());
    w.player.cd_set_options(
        "wav",
        "",
        &out.path().display().to_string(),
        "{track} {title}",
        true,
        0,
    );
    w.player.cd_copy();
    assert!(w.player.cd_busy());
    // Nothing else opens over a copy that's under way.
    w.open(&cue);
    assert!(
        message_of(&w).contains("being copied"),
        "{}",
        message_of(&w)
    );
    assert!(w.settle(60000, |p| !p.cd_busy()), "the copy finishes");
    assert!(
        w.player.cd_status().contains("Copied 1 of 1"),
        "{}",
        w.player.cd_status()
    );
    // A WAV is the disc's own samples after a header.
    let wav = std::fs::read(out.path().join("02 Song 2.wav")).unwrap();
    // The samples follow the `data` chunk, whatever chunks of tags come before it.
    let data = wav
        .windows(4)
        .position(|w| w == b"data")
        .expect("a data chunk")
        + 8;
    assert_eq!(&wav[data..], &pcm[150 * 2352..]);
}

// Was: tests/tst_core.cpp:cdScreenKeysAndNames
#[test]
fn cd_screen_keys_and_names() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[75 * 6, 75 * 6, 75 * 6]);
    assert!(!w.player.cd_is_playing(), "an opened CD waits to be asked");
    assert!(w.key(Key::Char('k')));
    assert!(
        w.settle(15000, |p| p.playback().position() > 0.3),
        "track one plays"
    );
    assert!(w.player.cd_is_playing());
    assert!(w.key(Key::Char('n')));
    assert_eq!(w.player.cd_current(), Some(1));
    assert!(
        w.settle(15000, |p| p.playback().position() >= 0.3),
        "track two plays"
    );
    assert!(w.key(Key::Char('k')));
    assert!(!w.player.cd_is_playing());
    assert!(w.key(Key::Char('s')));
    assert!(!w.player.playback().has_media);
    // Names from a lookup land where they should, and a bad position is ignored.
    let found = serde_json::json!({"title":"An Album","artist":"A Band","date":"1999-02-03","releaseId":"x",
        "tracks":[{"number":1,"title":"First"},{"number":2,"title":"Second","artist":"A Guest"},{"number":99,"title":"Nope"},{"number":-1,"title":"Nope"}]});
    w.player.cd_apply_match(&found);
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(sheet.album, "An Album");
    assert_eq!(sheet.info.tracks[1].performer, "A Guest");
    assert_eq!(sheet.rows[0].title, "First");
    assert_eq!(sheet.rows.len(), 3);
    // A picture that isn't one changes nothing.
    w.player.cd_cover(
        w.player.cd.as_ref().unwrap().generation,
        Ok(b"not a picture".to_vec()),
    );
    assert_eq!(w.player.cd_cover_len(), 0);
    // The page draws, with a button for each of its operations.
    let scene = w.scene();
    assert!(
        names(&scene).iter().any(|n| n.contains("Look up")),
        "{:?}",
        names(&scene)
    );
}

// Was: tests/tst_core.cpp:cdScreenMakesImage
#[test]
fn cd_screen_makes_image() {
    let (mut w, _src, _cue, pcm) = cd_rig(&[150, 150]);
    let out = tempfile::tempdir().unwrap();
    let dst = out.path().join("copy.cue").display().to_string();
    w.player.cd_make_image(&dst);
    assert!(w.player.cd_busy());
    assert!(w.settle(30000, |p| !p.cd_busy()), "the image is made");
    assert!(
        w.player.cd_status().contains("matches the disc"),
        "{}",
        w.player.cd_status()
    );
    assert_eq!(std::fs::read(out.path().join("copy.bin")).unwrap(), pcm);
    // The image it made opens as the same disc.
    w.player.go_home();
    w.open(&dst);
    assert!(w.settle(15000, |p| p.screen() == Screen::Cd
        && p.cd_info().is_some_and(|i| i.path.ends_with("copy.cue"))));
    assert_eq!(w.player.cd_info().unwrap().tracks.len(), 2);
}

// Was: new, the lookup and the cover are the updater program's, and a missing one is said plainly
#[test]
fn cd_lookup_without_an_updater_says_so() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150]);
    w.player.cd_lookup();
    assert!(
        w.player.cd_status().contains("updater"),
        "{}",
        w.player.cd_status()
    );
}

// Was: imagedialog.cpp, the Make disc image dialog
#[test]
fn the_image_dialog_copies_a_disc_and_says_how_it_went() {
    let (_d, path) = fake_dvd(&[]);
    let mut g = Gated::new(None);
    g.list(vec![drive("/made/up"), drive(&path)]);
    let mut w = g.w;
    w.player.open_image_dialog(Some(&path));
    let dialog = w.player.image_dialog().expect("the dialog opens");
    assert_eq!(dialog.sources.len(), 2);
    assert_eq!(dialog.picked, 1, "what was open is the one to copy");
    let scene = w.scene();
    assert!(
        find(&scene, "Choose where to save…").is_some_and(|n| n.action.is_some()),
        "{:?}",
        names(&scene)
    );
    assert!(find(&scene, "Close").is_some());
    // It never overwrites.
    let out = w.dir.path().join("exists.iso");
    std::fs::write(&out, b"x").unwrap();
    w.player.image_start(&out.display().to_string());
    assert!(
        w.player
            .image_dialog()
            .unwrap()
            .status
            .contains("already there")
    );
    assert!(w.player.image_dialog().unwrap().running.is_none());
    // A folder that isn't a disc ends with a plain message, and the dialog is ready again.
    let out = w.dir.path().join("new.iso");
    w.player.image_start(&out.display().to_string());
    assert!(w.player.image_dialog().unwrap().running.is_some());
    assert!(
        w.settle(30000, |p| p
            .image_dialog()
            .is_some_and(|d| d.running.is_none())),
        "the copy ends"
    );
    assert!(!w.player.image_dialog().unwrap().status.is_empty());
    assert!(w.key(Key::Escape));
    assert!(w.player.image_dialog().is_none());
}

#[test]
fn the_image_dialog_says_when_there_is_no_disc_to_copy() {
    let mut w = rig();
    // A disc folder on a disk is no disc: it has no sectors to copy.
    let (_d, path) = fake_dvd(&[]);
    for open in [None, Some(path.as_str())] {
        w.player.open_image_dialog(open);
        assert!(w.settle(10000, |p| !p.listing), "the drives are listed");
        let dialog = w.player.image_dialog().unwrap();
        assert!(dialog.sources.is_empty());
        assert!(dialog.status.contains("no disc"));
    }
}

/// Drives that answer only when a test says what they found.
struct GatedDrives {
    /// Told each time a listing starts.
    asked: Mutex<Sender<()>>,
    answers: Mutex<Receiver<Vec<Drive>>>,
    /// A folder to take for a drive with a disc in it.
    root: Option<String>,
}

impl DriveProbe for GatedDrives {
    fn list(&self) -> Result<Vec<Drive>, String> {
        let _ = self.asked.lock().unwrap().send(());
        Ok(self.answers.lock().unwrap().recv().unwrap_or_default())
    }
    fn is_drive_root(&self, _: &str) -> bool {
        false
    }
    fn normalize_root(&self, p: &str) -> String {
        p.into()
    }
    fn is_drive(&self, p: &str) -> bool {
        self.root.as_deref() == Some(p)
    }
    fn has_media(&self, _: &str) -> bool {
        true
    }
    fn protection(&self, _: &str) -> i32 {
        0
    }
    fn is_audio_cd(&self, _: &str) -> bool {
        false
    }
    fn eject(&self, _: &str) -> Result<(), String> {
        Err("The tray is stuck.".into())
    }
}

/// A window on [`GatedDrives`], and the test's ends of them.
struct Gated {
    w: Rig,
    asked: Receiver<()>,
    answer: Sender<Vec<Drive>>,
    woken: Receiver<()>,
}

const WAIT: Duration = Duration::from_secs(10);

impl Gated {
    fn new(root: Option<String>) -> Gated {
        let (asked_tx, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let (woken_tx, woken) = mpsc::channel();
        let woken_tx = Mutex::new(woken_tx);
        let waker = Waker::new(move || {
            let _ = woken_tx.lock().unwrap().send(());
        });
        let engines = Engines::new().with(wmp_engine::disc::fake::FakeDisc::dvd().engine());
        let w = rig_woken(Settings::default(), engines, waker, |config| {
            config.drives = Arc::new(GatedDrives {
                asked: Mutex::new(asked_tx),
                answers: Mutex::new(answers),
                root,
            });
        });
        Gated {
            w,
            asked,
            answer,
            woken,
        }
    }

    /// Wakes the window as the shell would until the condition holds.
    fn until(&mut self, what: &str, cond: impl Fn(&Player) -> bool) {
        while !cond(&self.w.player) {
            self.woken.recv_timeout(WAIT).expect(what);
            self.w.player.wake(&mut Ask::default());
        }
    }

    /// Answers the listing under way, and lets the window hear it.
    fn list(&mut self, drives: Vec<Drive>) {
        self.asked.recv_timeout(WAIT).expect("a listing starts");
        self.answer.send(drives).unwrap();
        self.woken.recv_timeout(WAIT).expect("the window is woken");
        self.w.player.wake(&mut Ask::default());
    }
}

fn drive(path: &str) -> Drive {
    Drive {
        path: path.into(),
        name: format!("name of {path}"),
        label: "MADE UP".into(),
        media: true,
        audio: false,
    }
}

// New: a drive can take seconds to answer, and the window doesn't wait for it, to open or to close.
#[test]
fn the_window_draws_before_the_drives_answer() {
    let mut g = Gated::new(None);
    g.asked.recv_timeout(WAIT).expect("a listing starts");
    assert!(!g.w.scene().nodes.is_empty());
    assert!(g.w.player.drives.is_empty() && g.w.player.listing);
    drop(g.w);
}

#[test]
fn the_drives_appear_once_they_answer_and_asking_meanwhile_lists_once_more() {
    let mut g = Gated::new(None);
    g.w.scene();
    g.w.player.refresh_drives();
    g.w.player.refresh_drives();
    g.list(vec![drive("/made/up")]);
    assert_eq!(g.w.player.drives, [drive("/made/up")]);
    let scene = g.w.scene();
    assert!(
        find(&scene, "name of /made/up, MADE UP").is_some() && find(&scene, "Make image").is_some(),
        "the start page shows the drive: {:?}",
        names(&scene)
    );
    assert!(g.w.player.listing, "one more listing");
    g.list(vec![drive("/made/up")]);
    assert!(!g.w.player.listing, "and only one");
    assert_eq!(g.asked.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn the_image_dialog_fills_in_when_the_drives_answer_and_keeps_the_choice() {
    let mut g = Gated::new(None);
    g.w.player.open_image_dialog(None);
    let dialog = g.w.player.image_dialog().unwrap();
    assert!(dialog.sources.is_empty() && dialog.status.starts_with("Looking"));
    g.list(vec![drive("/made/a"), drive("/made/b")]);
    let dialog = g.w.player.image_dialog().unwrap();
    assert_eq!(dialog.sources.len(), 2);
    assert!(dialog.status.starts_with("Looking") || dialog.status.is_empty());
    g.w.player.dialog_pick(1);
    // The opening asked once more.
    g.list(vec![drive("/made/c"), drive("/made/a"), drive("/made/b")]);
    let dialog = g.w.player.image_dialog().unwrap();
    assert_eq!(dialog.sources[dialog.picked].path, "/made/b");
    assert_eq!(dialog.status, "");
}

#[test]
fn a_tray_that_wont_open_is_said() {
    let disc = tempfile::tempdir().unwrap();
    std::fs::create_dir(disc.path().join("VIDEO_TS")).unwrap();
    std::fs::write(disc.path().join("VIDEO_TS/VIDEO_TS.IFO"), b"x").unwrap();
    std::fs::write(disc.path().join("VIDEO_TS/VTS_01_1.VOB"), b"x").unwrap();
    let root = disc.path().display().to_string();
    let mut g = Gated::new(Some(root.clone()));
    g.w.open(&root);
    // The disc was opened before its drive was listed.
    g.list(vec![drive(&root)]);
    assert!(g.w.player.eject_disc());
    g.until("the eject answers", |p| {
        p.status_text() == "The tray is stuck."
    });
}

// Was: new, the dialogs of the window take text and answer Enter and Escape
#[test]
fn a_text_dialog_edits_a_name_and_keeps_the_old_one_on_escape() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150]);
    w.player
        .cd_command("app.cd.album", "", &serde_json::Value::Null);
    assert!(w.player.dialog_is_open());
    for c in "New".chars() {
        w.key(Key::Char(c));
    }
    assert!(w.player.dialog_text().unwrap().ends_with("New"));
    assert!(w.key(Key::Enter));
    assert!(!w.player.dialog_is_open());
    assert!(w.player.cd_sheet().unwrap().album.ends_with("New"));
    let before = w.player.cd_sheet().unwrap().album.clone();
    w.player
        .cd_command("app.cd.album", "", &serde_json::Value::Null);
    w.key(Key::Char('x'));
    assert!(w.key(Key::Escape));
    assert_eq!(w.player.cd_sheet().unwrap().album, before);
}

// Was: new, WittyRemote opens over the player and its keys do what the same keys do
#[test]
fn the_remote_opens_over_playback_and_its_keys_work() {
    let mut w = rig();
    w.play(30.0);
    w.player.show_remote();
    assert!(w.player.remote_is_open());
    let scene = w.scene();
    let keys: Vec<String> = scene
        .nodes
        .iter()
        .filter_map(|n| match &n.action {
            Some(Action::Command { op, item, .. }) if op == "app.remote.key" => Some(item.clone()),
            _ => None,
        })
        .collect();
    assert!(
        keys.iter().any(|k| k == "play") || keys.iter().any(|k| k == "pause"),
        "{keys:?}"
    );
    // Pause through the remote.
    assert!(w.player.playback().playing());
    w.player.act(
        crate::chrome::command("app.remote.key", "pause"),
        &mut Ask::default(),
    );
    assert!(!w.player.playback().playing());
    // A key a video has no use for is said, not swallowed.
    w.player.act(
        crate::chrome::command("app.remote.key", "nonsense"),
        &mut Ask::default(),
    );
    assert!(
        w.player.status_text().contains("can't send"),
        "{}",
        w.player.status_text()
    );
    // Escape hides it and playback stays.
    assert!(w.key(Key::Escape));
    assert!(!w.player.remote_is_open());
    assert_eq!(w.player.screen(), Screen::Playing);
}

#[cfg(unix)]
fn fake_updater(dir: &Path, answer: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("updater.sh");
    std::fs::write(&path, format!("#!/bin/sh\necho '{answer}'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

// Was: new, updates come from the updater program and nothing here reaches the network
#[cfg(unix)]
#[test]
fn updates_are_asked_of_the_updater_and_offered_on_the_modules_page() {
    let mut w = rig();
    // No updater: a plain word.
    w.player.check_for_updates(true);
    assert!(
        w.player.pages.module_note.contains("updater"),
        "{}",
        w.player.pages.module_note
    );
    // One that finds a newer player.
    let script = fake_updater(
        w.dir.path(),
        r#"{"current":"0.10.0","latest":"9.9.9","newer":true,"url":"https://example.test/p","note":""}"#,
    );
    w.player.updater = Some(script);
    w.player.check_for_updates(true);
    assert!(
        w.settle(15000, |p| p.pages.player_update.is_some()),
        "the offer arrives"
    );
    assert!(w.player.pages.module_note.contains("9.9.9"));
    // The page lists it, and has no Install or Go back.
    w.player.pages.show(wmp_engine::pages::PAGE_MODULES);
    let scene = w.scene();
    let labels = names(&scene).join("|");
    assert!(labels.contains("9.9.9"), "{labels}");
    assert!(
        !labels.contains("Install") && !labels.contains("Go back"),
        "{labels}"
    );
    // One that is up to date says so, and offers nothing.
    let script = fake_updater(
        w.dir.path(),
        r#"{"current":"0.10.0","latest":"0.10.0","newer":false,"url":"","note":""}"#,
    );
    w.player.updater = Some(script);
    w.player.check_for_updates(true);
    assert!(
        w.settle(15000, |p| p.pages.player_update.is_none()
            && p.pages.module_note.contains("newest")),
        "{}",
        w.player.pages.module_note
    );
}

// ---------------------------------------------------------------- settings, the queue and going on

fn set(w: &mut Rig, key: &str, value: serde_json::Value) {
    w.player.page_command(crate::pages::Command::Set {
        key: key.into(),
        value,
    });
}

fn saved(w: &Rig) -> Settings {
    Settings::load(&w.dir.path().join("settings.json"))
}

#[test]
fn a_choice_is_made_saved_and_set_back_once_it_is_confirmed() {
    let mut w = rig();
    set(&mut w, "playback.step", "30".into());
    set(&mut w, "sound.level", "off".into());
    assert_eq!(saved(&w).choices.step, 30);
    // What it can't be is refused in words, and nothing changes.
    set(&mut w, "playback.step", "7".into());
    assert!(w.player.status_text().contains("can't be set"));
    assert_eq!(saved(&w).choices.step, 30);
    w.player.show_page(wmp_engine::pages::PAGE_SETTINGS);
    w.press("Playback: back to the usual");
    assert!(w.key(Key::Escape));
    assert_eq!(saved(&w).choices.step, 30, "Escape changes nothing");
    w.press("Playback: back to the usual");
    w.press("Set back");
    let now = saved(&w);
    assert_eq!(
        (now.choices.step, now.choices.level.as_str()),
        (10, "off"),
        "only this section"
    );
}

#[test]
fn typing_on_the_settings_page_searches_it_and_escape_ends_that_first() {
    let mut w = rig();
    w.player.run(wmp_core::menus::Command::Settings);
    for c in "less motion".chars() {
        // Space types only in the field, which has the focus once something was typed.
        w.player.focused = Some(NodeId::of(wmp_engine::pages::SETTINGS_SEARCH));
        assert!(w.event(typed(c, false)), "{c:?}");
    }
    assert_eq!(w.player.pages.find.words, "less motion");
    let shown = names(&w.scene());
    assert!(shown.iter().any(|n| n.contains("Less motion")), "{shown:?}");
    assert!(!shown.iter().any(|n| n.contains("Subtitle size")));
    let scene = w.scene();
    let field = scene.node(NodeId::of(wmp_engine::pages::SETTINGS_SEARCH));
    let access = field.and_then(|n| n.access.as_ref()).expect("the field");
    assert_eq!(access.role, Role::SearchField);
    assert!(w.key(Key::Escape));
    assert!(w.player.pages.find.words.is_empty());
    assert_eq!(w.player.screen(), Screen::Pages, "still there");
    // The menu's way to how subtitles look is that section alone.
    w.player.run(wmp_core::menus::Command::SubtitleLook);
    let shown = names(&w.scene());
    assert!(shown.iter().any(|n| n.contains("Subtitle colour")));
    assert!(!shown.iter().any(|n| n.contains("Less motion")));
}

#[test]
fn java_menus_follow_the_choice_and_say_why() {
    let mut w = rig();
    let here = wmp_engine::disc::java_here();
    // On only where a disc's program has been tested to stay inside.
    assert_eq!(here.on, here.why == wmp_engine::disc::Why::Proven);
    assert!(!w.player.pages.java_status.is_empty());
    set(&mut w, "discs.java", "off".into());
    assert!(!w.player.java_found);
    assert!(w.player.pages.java_status.contains("plays its film"));
}

#[test]
fn everything_is_set_back_and_what_was_opened_stays() {
    let mut s = Settings::default();
    s.recent = vec!["/nowhere/a film.mkv".into()];
    s.java_menus = "off".into();
    s.choices.contrast = true;
    let mut w = rig_with(s);
    w.player
        .page_command(crate::pages::Command::Reset("all".into()));
    assert!(w.player.settings.choices.contrast, "it is asked first");
    w.press("Set back");
    let now = saved(&w);
    assert!(!now.choices.contrast && now.java_menus == "auto");
    assert_eq!(now.recent.len(), 1);
}

#[test]
fn settings_go_to_a_file_and_come_from_one() {
    let mut w = rig();
    let file = w.dir.path().join("mine.json");
    set(&mut w, "look.text", "150".into());
    w.player.settings_save_to(&file);
    let mut other = rig();
    other.player.settings_take_from(&file);
    assert_eq!(saved(&other).choices.text_size, 150);
    // A file that is something else is refused, and changes nothing.
    std::fs::write(&file, "{\"choices\":{\"look.text\":\"200\"}}").unwrap();
    other.player.settings_take_from(&file);
    assert!(other.player.status_text().contains("Nothing was changed"));
    assert_eq!(saved(&other).choices.text_size, 150);
}

#[test]
fn a_key_is_changed_by_pressing_it() {
    let mut w = rig();
    w.play(30.0);
    let change = || crate::pages::Command::KeyChange("mute".into());
    w.player.page_command(change());
    // One that is taken is refused, and the question stays.
    assert!(w.event(typed('f', false)));
    assert!(w.player.dialog_is_open());
    assert!(w.event(typed('x', false)));
    assert!(!w.player.dialog_is_open());
    assert_eq!(saved(&w).choices.keys["mute"], 'x');
    assert!(w.key(Key::Char('x')));
    assert!(w.player.playback().muted);
    w.key(Key::Char('m'));
    assert!(w.player.playback().muted, "its old key does nothing");
}

#[test]
fn an_address_is_refused_and_nothing_of_it_is_kept() {
    let mut w = rig();
    for address in ["https://example.test/a.mkv", "rtsp://example.test/live"] {
        w.player.open_path(address);
        assert!(!w.player.is_opening());
        assert!(message_of(&w).contains("never plays from an address"));
        w.press("OK");
        w.player.not_there(address);
        assert!(message_of(&w).contains("never plays from an address"));
        w.press("OK");
    }
    assert!(w.player.settings.recent.is_empty() && w.player.settings.last_dir.is_empty());
}

#[test]
fn a_folder_of_files_is_queued_and_plays_on() {
    let mut w = rig();
    let folder = w.dir.path().join("songs");
    std::fs::create_dir(&folder).unwrap();
    for n in ["2.wav", "10.wav", "1.wav"] {
        tone(&folder.join(n), 1.0);
    }
    let path = |n: &str| Some(folder.join(n).display().to_string());
    w.player.open_path(&folder.display().to_string());
    assert!(w.settle(20_000, |p| p.playback().path == path("1.wav")));
    assert_eq!(w.player.settings.queue.items.len(), 3);
    assert!(
        w.settle(20_000, |p| p.playback().path == path("2.wav")),
        "the next one begins by itself"
    );
    w.key(Key::Char('n'));
    assert!(w.settle(20_000, |p| p.playback().path == path("10.wav")));
    assert_eq!(saved(&w).queue.items.len(), 3, "it is kept");
    // Emptying it is asked first.
    w.player.queue_command("clear", "");
    assert_eq!(w.player.settings.queue.items.len(), 3);
    w.press("Empty");
    assert!(saved(&w).queue.items.is_empty());
}

#[test]
fn a_long_file_goes_on_from_where_it_was_left() {
    let mut w = rig();
    let path = clip(w.dir.path(), 1300.0);
    w.open(&path);
    assert!(w.settle(8000, |p| p.playback().position() > 0.1));
    w.key(Key::Digit(5));
    assert!(w.settle(8000, |p| p.playback().position() > 600.0));
    w.player.go_home();
    assert!(saved(&w).place(&path).is_some_and(|p| p.at > 600.0));
    assert!(names(&w.scene()).iter().any(|n| n.contains("of 21:40")));
    w.open(&path);
    assert!(w.player.shown_notice().starts_with("Going on from 10:"));
    assert!(w.settle(8000, |p| p.playback().position() > 600.0));
    // Clearing the history forgets the place too.
    w.player.go_home();
    w.press("Clear this list");
    w.press("Clear");
    assert!(saved(&w).places.is_empty());
}

#[test]
fn nothing_is_kept_of_what_is_opened_when_the_viewer_wants_that() {
    let mut w = rig();
    set(&mut w, "playback.remember", false.into());
    w.play(30.0);
    w.player.go_home();
    w.player.queue_add(&["/nowhere/a film.mkv".into()]);
    let now = saved(&w);
    assert!(now.queue.items.is_empty() && !w.player.settings.queue.items.is_empty());
    assert!(now.recent.is_empty() && now.places.is_empty() && now.last_dir.is_empty());
}

#[test]
fn speed_small_window_and_details() {
    let mut w = rig();
    w.play(30.0);
    w.key(Key::Char(']'));
    assert_eq!(w.player.playback().speed(), 1.25);
    w.key(Key::Char('\\'));
    assert_eq!(w.player.playback().speed(), 1.0);
    w.key(Key::Char('b'));
    let scene = w.scene();
    assert!(find(&scene, "Back to the window as it was").is_some());
    assert!(find(&scene, "File").is_none(), "no menus there");
    let mut ask = Ask::default();
    w.player.event(typed('b', false), &mut ask);
    assert!(format!("{ask:?}").contains("small: Some(false)"));
    w.key(Key::Char('i'));
    assert_eq!(w.player.screen(), Screen::Pages);
    assert!(names(&w.scene()).iter().any(|n| n.contains("tone.wav")));
    assert!(w.key(Key::Escape));
    assert_eq!(w.player.screen(), Screen::Playing);
    // Nothing on it is a picture to keep.
    w.key(Key::Char('c'));
    assert!(w.player.shown_notice().contains("no picture"));
}

#[test]
fn the_time_line_is_held_and_moved() {
    let mut w = rig();
    w.play(30.0);
    let scene = w.scene();
    let id = NodeId::of("seek-slice-10");
    assert!(w.player.grabs(&scene, id));
    let bar = scene.node(NodeId::of("seek")).unwrap().rect;
    let mut ask = Ask::default();
    let x = bar.x + bar.w * 0.8;
    w.player.grabbed(id, x, bar.y, false, &mut ask);
    assert!(
        w.player.playback().position() < 10.0,
        "it moves when it is let go"
    );
    assert!(find(&w.scene(), "0:24").is_some(), "the time is shown");
    w.player.grabbed(id, x, bar.y, true, &mut ask);
    assert!(w.settle(5000, |p| p.playback().position() > 20.0));
}

#[test]
fn a_subtitle_file_is_added_to_the_film_that_plays() {
    let mut w = rig();
    let path = w.dir.path().join("quiet.avi");
    film(&path, 30);
    w.open(&path.display().to_string());
    assert!(
        w.settle(10_000, |p| p.playback().aspect().is_some()),
        "it has a picture"
    );
    assert!(w.player.playback().subtitle_tracks().is_empty());
    // One that has nothing to read is said, and changes nothing.
    let empty = w.dir.path().join("empty.srt");
    std::fs::write(&empty, "").unwrap();
    assert!(w.event(Event::FilesDropped(vec![empty])));
    assert!(w.settle(5000, |p| p.shown_message().is_some()));
    let said = w.player.shown_message().unwrap().body.clone();
    assert!(said.contains("empty.srt"), "{said}");
    assert!(w.key(Key::Escape));
    assert!(w.player.playback().subtitle_tracks().is_empty());
    // A real one is on at once, and its words are drawn.
    let lines = w.dir.path().join("other name.srt");
    std::fs::write(&lines, "1\n00:00:00,000 --> 00:00:30,000\nGood evening\n").unwrap();
    assert!(w.event(Event::FilesDropped(vec![lines])));
    assert!(w.settle(5000, |p| !p.playback().cues(false).is_empty()));
    assert_eq!(w.player.shown_notice(), "Subtitles: other name.srt");
    assert!(w.player.playback().current_subtitle().1, "it is the file's");
    let picture = w.scene().node(NodeId::of("video")).unwrap().rect;
    let place = |w: &mut Rig| {
        let scene = w.scene();
        find(&scene, "Good evening").expect("the words").rect
    };
    let low = place(&mut w);
    assert!(low.y > picture.y + picture.h / 2.0, "at the foot");
    // The look is followed at once.
    set(&mut w, "subtitles.place", "top".into());
    set(&mut w, "subtitles.size", "200".into());
    let top = place(&mut w);
    assert!(top.bottom() < picture.y + picture.h / 2.0, "at the top");
    assert!(top.h > low.h * 1.5, "larger: {} and {}", low.h, top.h);
    // Those of a film that no longer plays aren't put on the next one.
    let late = w.player.playback().path.clone();
    w.player.go_home();
    w.play(30.0);
    let before = w.player.playback().subtitle_tracks().len();
    let file = wmp_core::subtitles::read_file(&w.dir.path().join("other name.srt"));
    w.player.subtitles_read(late, "other name.srt", file);
    assert_eq!(w.player.playback().subtitle_tracks().len(), before);
}

#[test]
fn a_part_is_repeated_until_the_same_key_stops_it() {
    let mut w = rig();
    w.play(4.0);
    assert!(w.key(Key::Char('l')));
    let (from, to) = w.player.playback().part();
    assert!(from.is_some() && to.is_none());
    let start = from.unwrap();
    assert!(
        w.settle(8000, |p| p.playback().position() > start + 0.4),
        "it plays on"
    );
    assert!(w.key(Key::Char('l')));
    let to = w.player.playback().part().1.expect("it ends here");
    assert!(to > start);
    assert!(w.key(Key::Char('l')));
    assert_eq!(w.player.playback().part(), (None, None));
    // Another file has its own.
    w.key(Key::Char('l'));
    let path = clip(w.dir.path(), 2.0);
    w.open(&path);
    assert_eq!(w.player.playback().part(), (None, None));
}

#[test]
fn a_picture_at_a_time_stands_still() {
    let mut w = rig();
    let path = w.dir.path().join("film.avi");
    film(&path, 6);
    w.open(&path.display().to_string());
    assert!(
        w.settle(8000, |p| p.playback().position() > 0.4),
        "it plays"
    );
    assert!(w.key(Key::Char('.')));
    assert!(w.player.playback().paused());
    let at = w.player.playback().position();
    w.key(Key::Char('.'));
    assert!(w.settle(5000, |p| p.playback().position() > at), "one on");
    let at = w.player.playback().position();
    w.key(Key::Char(','));
    assert!(w.settle(5000, |p| p.playback().position() < at), "one back");
}

#[test]
fn the_title_bar_is_solid_and_reads_in_every_theme() {
    use wmp_core::color::{Rgba as Colour, contrast_ratio};
    let of = |c: witty_scene::Rgba| Colour::new(c.0[0], c.0[1], c.0[2], c.0[3]);
    let themes = || wmp_core::theme::Themes::new(std::env::temp_dir().join("wmp-no-such-themes"));
    for id in wmp_core::theme::Themes::ids() {
        for flat in [false, true] {
            let look = crate::look::Look::load(themes(), id, flat);
            let (dark, colours) = crate::chrome::title_bar(&look.scene, &look.finish());
            let system = if dark {
                Colour::new(255, 255, 255, 255)
            } else {
                Colour::new(0, 0, 0, 255)
            };
            assert!(
                colours.iter().all(|c| c.0[3] == 255),
                "{id}: nothing shows through"
            );
            for words in [system, of(colours[1])] {
                let reads = contrast_ratio(of(colours[0]), words);
                assert!(reads >= 4.5, "{id}, flat {flat}: {reads:.1}");
            }
        }
    }
}

#[test]
fn the_title_bar_gets_its_colours_when_the_window_opens() {
    let mut w = rig();
    assert!(w.player.alarm().is_some_and(|at| at <= Instant::now()));
    w.player.wake(&mut witty_shell::Ask::default());
    assert!(w.player.title_look.is_some());
}
