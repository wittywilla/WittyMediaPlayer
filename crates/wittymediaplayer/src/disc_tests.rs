//! Disc behaviour at the window's level, on scripted and synthetic discs: skipping a clip, camera angles, menus
//! (their pictures, moving, pressing, timers and a forced action), a Blu-ray with Java menus and no Java, and a disc
//! engine that panics or never answers. Nothing here plays aloud: the sink is the null one, and the only media are
//! tones made in a temporary folder.
//!
//! The engine-level counterparts, on WittyDVD's own synthetic discs, are in `wmp-engine` (`disc/tests.rs`).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use witty_scene::{Paint, Role, Scene};
use wmp_core::keys::Key;
use wmp_core::menus::{self, Command as Menu};
use wmp_core::settings::Settings;
use wmp_engine::disc::Engines;
use wmp_engine::disc::fake::{ActionLog, FakeDisc, FakeMenu};

use crate::app::Screen;
use crate::disc::Disc;
use crate::tests::{Rig, clip, fake_dvd, find, message_of, names, rig_configured, rig_engines};

/// A window on a scripted DVD, opened. The folder it was opened from lives as long as the second value.
fn open(fake: FakeDisc) -> (Rig, tempfile::TempDir) {
    let mut w = rig_engines(Settings::default(), Engines::new().with(fake.engine()));
    let (dir, path) = fake_dvd(&[]);
    w.open(&path);
    assert!(
        w.player.disc.is_some(),
        "the scripted disc opens: {}",
        message_of(&w)
    );
    (w, dir)
}

fn disc(w: &Rig) -> &Disc {
    w.player.disc.as_ref().expect("a disc is open")
}

/// What the player sent the disc: the kind of each action and the button or stream it named.
fn sent(log: &ActionLog) -> Vec<(String, i64, i64)> {
    log.lock()
        .unwrap()
        .iter()
        .map(|a| (a.kind.clone(), a.button, a.stream))
        .collect()
}

/// The addresses of the pictures the scene draws.
fn pictures(scene: &Scene) -> Vec<String> {
    scene
        .nodes
        .iter()
        .filter_map(|n| match &n.paint {
            Paint::Image { url, .. } => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn has_picture(w: &mut Rig, url: &str) -> bool {
    pictures(&w.scene()).iter().any(|u| u == url)
}

/// A tone to play behind a scripted menu: its path and length in bytes.
fn menu_clip(dir: &std::path::Path) -> (String, i64) {
    let wav = clip(dir, 3.0);
    let len = std::fs::metadata(&wav).unwrap().len() as i64;
    (wav, len)
}

// ---------------------------------------------------------------- MPL-018: Skip this clip

// New: the Disc menu's "Skip this clip" ends the clip that plays, so the disc goes on to the next one, or ends.
#[test]
fn skip_this_clip_goes_to_the_next_clip_and_then_ends() {
    let log = ActionLog::default();
    let (mut w, _dir) = open(FakeDisc::dvd().then(1, 2).log(log.clone()));
    w.player.disc_play_title(1, 0);
    assert!(disc(&w).in_title());
    assert_eq!(disc(&w).ttn(), 1);

    w.press("Disc");
    w.press("Skip this clip");
    assert!(disc(&w).in_title(), "the next clip plays");
    assert_eq!(
        disc(&w).ttn(),
        2,
        "it is the one the disc names after the first"
    );
    assert_eq!(
        sent(&log).last().map(|a| a.0.as_str()),
        Some("ended"),
        "the player told the disc the clip was over: {:?}",
        sent(&log)
    );

    // Nothing follows the second clip: the disc ends, and the start page is back with the disc's words.
    w.press("Disc");
    w.press("Skip this clip");
    assert!(w.player.disc.is_none(), "the disc is closed at its end");
    assert_eq!(w.player.screen(), Screen::Pages);
    assert!(
        message_of(&w).contains("The disc ended."),
        "{}",
        message_of(&w)
    );
}

// ---------------------------------------------------------------- MPL-015: camera angles

// New: switching the angle sends the disc the angle, and the disc plays that angle's stream from where it was.
#[test]
fn switching_the_angle_changes_the_angle_the_engine_plays() {
    let log = ActionLog::default();
    let (mut w, _dir) = open(FakeDisc::dvd().angles(3).log(log.clone()));
    w.player.disc_play_title(1, 0);
    let first = disc(&w).token.clone();
    let state = w.player.disc_menu_state().expect("a disc is open");
    assert_eq!(
        (state.angles, state.angle),
        (3, 1),
        "three angles, the first plays"
    );

    w.player.run(Menu::SwitchAngle(2));
    assert_eq!(
        disc(&w).title.as_ref().map(|t| t.angle),
        Some(2),
        "angle 2 plays"
    );
    assert_ne!(disc(&w).token, first, "a different stream is played");
    assert!(
        sent(&log).contains(&("angle".to_string(), 0, 2)),
        "the disc was asked for angle 2: {:?}",
        sent(&log)
    );
    let state = w.player.disc_menu_state().expect("a disc is open");
    assert_eq!(state.angle, 2, "the menu's check mark follows");

    // Back to the first: its own stream again.
    w.player.run(Menu::SwitchAngle(1));
    assert_eq!(disc(&w).title.as_ref().map(|t| t.angle), Some(1));
    assert_eq!(disc(&w).token, first);
}

// ---------------------------------------------------------------- MPL-087: disc menus

// New: a menu is drawn with its overlay and the picture of the button that is lit, and the buttons can be reached.
#[test]
fn a_menu_shows_its_button_pictures() {
    let (mut w, _dir) = open(FakeDisc::dvd().menu(FakeMenu::column(&[1, 2])));
    assert!(disc(&w).in_menu(), "the menu's buttons work");
    assert_eq!(disc(&w).selected, 1);
    assert!(
        has_picture(&mut w, "disc:art:1:overlay:0:0"),
        "the overlay is drawn"
    );
    assert!(
        has_picture(&mut w, "disc:art:1:highlight:1:0"),
        "the lit button's picture is drawn"
    );
    assert!(
        !has_picture(&mut w, "disc:art:1:highlight:2:0"),
        "only the lit button's picture is"
    );
    let scene = w.scene();
    for i in 1..=2 {
        let name = menus::say::menu_option(i, 2);
        let node = find(&scene, &name).unwrap_or_else(|| panic!("{name}: {:?}", names(&scene)));
        assert!(
            node.action.is_some() && node.focus.is_some(),
            "{name} can be pressed"
        );
    }
}

// New: the arrows move the highlight (the picture and the disc both follow), and Enter runs the button's command.
#[test]
fn moving_and_pressing_changes_the_highlight_and_runs_the_buttons_command() {
    let log = ActionLog::default();
    let (mut w, _dir) = open(
        FakeDisc::dvd()
            .menu(FakeMenu::column(&[1, 2]))
            .log(log.clone()),
    );
    assert!(w.key(Key::Down), "Down is the menu's");
    assert_eq!(disc(&w).selected, 2, "the second button is selected");
    assert!(has_picture(&mut w, "disc:art:1:highlight:2:0"));
    assert!(
        !has_picture(&mut w, "disc:art:1:highlight:1:0"),
        "the first is no longer lit"
    );
    assert!(
        sent(&log).contains(&("select".to_string(), 2, 0)),
        "the disc was told: {:?}",
        sent(&log)
    );
    assert!(w.key(Key::Up));
    assert_eq!(disc(&w).selected, 1);
    assert!(has_picture(&mut w, "disc:art:1:highlight:1:0"));

    // Enter on the second button runs its command: it plays title 2.
    assert!(w.key(Key::Down));
    assert!(w.key(Key::Enter));
    assert!(
        sent(&log).contains(&("press".to_string(), 2, 0)),
        "{:?}",
        sent(&log)
    );
    assert!(disc(&w).in_title(), "the menu gave way to the title");
    assert_eq!(disc(&w).ttn(), 2, "the button's own title");
}

// New: a button the disc presses by itself, a given time into the menu's clip, is pressed without the viewer.
#[test]
fn a_forced_action_presses_its_button_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let log = ActionLog::default();
    let menu = FakeMenu {
        clip: Some(menu_clip(dir.path())),
        forced_action: 2,
        action_at_sec: 0.3,
        ..FakeMenu::column(&[1, 2])
    };
    let (mut w, _d) = open(FakeDisc::dvd().menu(menu).log(log.clone()));
    assert_eq!(disc(&w).now, "menu");
    assert!(
        w.settle(15000, |p| p.disc.as_ref().is_some_and(Disc::in_title)),
        "the disc pressed its button: {:?}",
        sent(&log)
    );
    assert_eq!(disc(&w).ttn(), 2, "the forced button's command ran");
    assert!(sent(&log).contains(&("press".to_string(), 2, 0)));
}

// New: a menu whose buttons only work from a time on shows no working buttons first, and gives them when it is time.
#[test]
fn a_timed_menu_gives_its_buttons_when_it_is_time() {
    let dir = tempfile::tempdir().unwrap();
    let menu = FakeMenu {
        clip: Some(menu_clip(dir.path())),
        buttons_from_sec: 0.5,
        ..FakeMenu::column(&[1, 2])
    };
    let (mut w, _d) = open(FakeDisc::dvd().menu(menu));
    assert!(!disc(&w).in_menu(), "not yet");
    let scene = w.scene();
    assert!(
        find(&scene, &menus::say::menu_option(1, 2)).is_none(),
        "no button can be pressed yet: {:?}",
        names(&scene)
    );
    assert!(
        w.settle(15000, |p| p.disc.as_ref().is_some_and(Disc::in_menu)),
        "the buttons come"
    );
    let scene = w.scene();
    assert!(find(&scene, &menus::say::menu_option(1, 2)).is_some());
}

// New: the disc's own navigation timer runs out with nobody pressing anything, and the disc goes on by itself.
#[test]
fn a_menu_timer_goes_on_by_itself() {
    let log = ActionLog::default();
    let menu = FakeMenu {
        timer_sec: 0.2,
        timer_plays: 2,
        ..FakeMenu::column(&[1, 2])
    };
    let (mut w, _d) = open(FakeDisc::dvd().menu(menu).log(log.clone()));
    assert_eq!(disc(&w).now, "menu");
    assert!(
        w.settle(15000, |p| p.disc.as_ref().is_some_and(Disc::in_title)),
        "the timer ran out: {:?}",
        sent(&log)
    );
    assert_eq!(disc(&w).ttn(), 2, "the disc went where its timer says");
    assert!(sent(&log).iter().any(|a| a.0 == "tick"));
}

// ---------------------------------------------------------------- MPL-088: Java menus without Java

// New: a Blu-ray whose menus are Java programs, opened where no Java is found: the window says the titles play
// instead, and a title plays.
#[test]
fn a_java_menu_disc_without_java_says_so_and_plays_a_title() {
    use witty_bluray::synth::{build_mpls, jump_title, one_item, play, simple_disc};
    use witty_bluray::{IndexObject, MovieObject, ObjectKind};

    let mut pls = BTreeMap::new();
    pls.insert("00001".to_string(), build_mpls(1, 0, &one_item(), &[]));
    let obj = |commands| MovieObject {
        commands,
        ..Default::default()
    };
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![play(1), jump_title(0)])];
    let java = IndexObject {
        kind: ObjectKind::Bdj,
        bdj_name: "00000".into(),
        interactive: true,
        ..Default::default()
    };
    let disc_dir = simple_disc(&objs, &pls, &[java]);

    // A Java folder that isn't there: no Java is found, whatever this computer has installed.
    let nowhere = tempfile::tempdir().unwrap();
    let settings = Settings {
        java_folder: nowhere.path().join("no-java-here").display().to_string(),
        ..Settings::default()
    };
    let mut w = rig_engines(settings, Engines::builtin());
    assert!(!w.player.java_found, "no Java");
    assert!(
        w.player
            .pages
            .java_status
            .contains("play from their playlists"),
        "the Settings page says so too: {}",
        w.player.pages.java_status
    );
    w.open(&disc_dir.dir.path().display().to_string());
    assert!(
        w.player.disc.is_some(),
        "the disc opens: {}",
        message_of(&w)
    );
    let notice = w.player.shown_notice().to_string();
    assert!(
        notice.contains("Java") && notice.contains("plays the disc's titles instead"),
        "the window says so: {notice:?}"
    );
    assert!(disc(&w).in_title(), "a title plays, not a menu");
    assert_eq!(w.player.screen(), Screen::Playing);
}

// ---------------------------------------------------------------- MPL-089: a disc engine that fails

// Was: tst_engineclient.cpp:SurvivesItsHelperCrashing (the window's side: the engine call itself is guard.rs's)
// A call into the disc engine that panics, or that never returns, is said plainly. The window stays alive: keys are
// handled, the screen is drawn, the start page is back, and the next thing opens.
#[test]
fn a_disc_that_panics_or_never_answers_leaves_the_window_working() {
    for marker in ["VIDEO_TS/PANIC_ON_ACTION", "VIDEO_TS/HANG_ON_ACTION"] {
        let started = Instant::now();
        let mut w = rig_configured(
            Settings::default(),
            Engines::new().with(FakeDisc::dvd().engine()),
            |config| config.call_limit = Duration::from_millis(300),
        );
        let (_bad, bad) = fake_dvd(&[marker]);
        w.open(&bad);
        assert!(
            w.player.disc.is_some(),
            "{marker}: it opens: {}",
            message_of(&w)
        );

        w.player.disc_skip(); // the first call after opening is the one that goes wrong
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{marker}: the window gave up on the disc in {:?}",
            started.elapsed()
        );
        assert!(
            w.player.disc.is_none(),
            "{marker}: the failed disc is let go"
        );
        assert!(
            message_of(&w).contains("This disc may be damaged"),
            "{marker}: {}",
            message_of(&w)
        );
        assert_eq!(
            w.player.screen(),
            Screen::Pages,
            "{marker}: the start page is back"
        );

        // The window still answers: the message takes Escape, and the screen is drawn.
        let scene = w.scene();
        assert!(
            scene
                .nodes
                .iter()
                .any(|n| n.access.as_ref().is_some_and(|a| a.role == Role::Alert)),
            "{marker}: the message is drawn: {:?}",
            names(&scene)
        );
        assert!(w.key(Key::Escape), "{marker}: Escape is handled");
        assert!(w.player.shown_message().is_none());
        let scene = w.scene();
        assert!(
            find(&scene, "Open a file").is_some(),
            "{marker}: the start page is drawn: {:?}",
            names(&scene)
        );

        // And the next thing opens: another disc, then a clip.
        let (_fine, fine) = fake_dvd(&[]);
        w.open(&fine);
        assert!(
            w.player.disc.is_some(),
            "{marker}: the next disc opens: {}",
            message_of(&w)
        );
        w.player.go_home();
        assert!(w.player.disc.is_none());
        let tone = clip(w.dir.path(), 3.0);
        w.open(&tone);
        assert!(
            w.settle(15000, |p| p.playback().position() > 0.2),
            "{marker}: a clip plays afterwards"
        );
    }
}

/// A disc that never finishes opening, in a window that is asked to open it.
fn hanging() -> (Rig, tempfile::TempDir) {
    let mut w = rig_engines(
        Settings::default(),
        Engines::new().with(FakeDisc::dvd().engine()),
    );
    let (dir, path) = fake_dvd(&["VIDEO_TS/HANG"]);
    let started = Instant::now();
    w.player.open_path(&path);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the window doesn't wait for the disc"
    );
    assert!(w.player.is_opening());
    (w, dir)
}

#[test]
fn a_slow_disc_says_so_and_can_be_given_up() {
    let (mut w, _dir) = hanging();
    // A quick one shows nothing but its line of status.
    assert!(find(&w.scene(), "Cancel").is_none());
    assert!(w.settle(5000, |p| p.opening_shown()), "it is said in time");
    let scene = w.scene();
    let cancel = find(&scene, "Cancel").expect("a way out");
    assert_eq!(scene.default_focus, Some(cancel.id));
    let said = names(&scene);
    assert!(
        said.iter().any(|n| n == "Opening…. DISC"),
        "what is being opened is named: {said:?}"
    );
    w.press("Cancel");
    assert!(!w.player.is_opening());
    assert_eq!(w.player.screen(), Screen::Pages);
    assert!(w.player.shown_message().is_none(), "{}", message_of(&w));
    // The window opens the next thing while the first still hangs.
    let (_fine, fine) = fake_dvd(&[]);
    w.open(&fine);
    assert!(w.player.disc.is_some(), "{}", message_of(&w));
}

#[test]
fn escape_gives_up_and_a_second_choice_replaces_the_first() {
    let (mut w, _dir) = hanging();
    assert!(w.event(witty_shell::Event::Back), "before the box is up");
    assert!(!w.player.is_opening());

    let (mut w, _dir) = hanging();
    assert!(w.settle(5000, |p| p.opening_shown()));
    assert!(w.key(Key::Escape), "and with it up");
    assert!(!w.player.is_opening());

    let (mut w, _dir) = hanging();
    let tone = clip(w.dir.path(), 3.0);
    w.open(&tone);
    assert!(w.settle(15000, |p| p.playback().position() > 0.2));
    assert!(w.player.disc.is_none());
}

#[test]
fn a_disc_that_opens_after_it_was_given_up_stays_closed() {
    let (mut w, _dir) = open(FakeDisc::dvd());
    w.player.go_home();
    let (_other, other) = fake_dvd(&[]);
    w.player.open_path(&other);
    w.player.go_home();
    // Its answer comes to nobody.
    w.settle(500, |_| false);
    assert!(w.player.disc.is_none());
    assert_eq!(w.player.screen(), Screen::Pages);
}
