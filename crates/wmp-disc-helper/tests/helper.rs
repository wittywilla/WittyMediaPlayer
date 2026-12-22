//! The window's Engine with a real helper process, on folders shaped like discs and engines that crash on purpose.
//! What each test shows is that this process, standing in for the window, goes on.
#![cfg(feature = "test-engines")]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wmp_engine::disc::{Engines, Kind, Prefs};
use wmp_engine::helper::{CallError, Config, Engine};

fn window() -> Engine {
    let mut cfg = Config::new("test", Engines::new());
    cfg.helper = Some(env!("CARGO_BIN_EXE_wmp-disc-helper-test").into());
    Engine::new(cfg)
}

struct Discs(tempfile::TempDir);

impl Discs {
    fn new() -> Discs {
        Discs(tempfile::tempdir().unwrap())
    }
    /// A folder shaped like a DVD, with a name the test's engine acts on.
    fn dvd(&self, name: &str) -> String {
        let root: PathBuf = self.0.path().join(name);
        fs::create_dir_all(root.join("VIDEO_TS")).unwrap();
        fs::write(root.join("VIDEO_TS/VIDEO_TS.IFO"), b"x").unwrap();
        fs::write(root.join("VIDEO_TS/VTS_01_1.VOB"), b"x").unwrap();
        root.to_str().unwrap().to_string()
    }
}

fn open(e: &mut Engine, path: &str) -> Result<Value, CallError> {
    e.open(path, &Value::Null).map(|r| r.json)
}

#[test]
fn a_disc_opens_and_answers_from_another_process() {
    let discs = Discs::new();
    let mut e = window();
    let disc = open(&mut e, &discs.dvd("good")).unwrap();
    assert_eq!(disc["kind"], "dvd");
    assert!(e.has_disc());
    assert!(disc["presentation"].is_object());
    let title = e.call("title", &json!({ "ttn": 1, "chapter": 1 })).unwrap();
    assert!(title.json["media"].is_object(), "{:?}", title.json);
    let at = e.call("locate", &json!({ "sec": 12.0 })).unwrap();
    assert_eq!(at.json["sec"], 12.0);
    // A refusal is only that: the disc stays open.
    let no = e
        .call("art", &json!({ "art": 99, "kind": "overlay" }))
        .unwrap_err();
    assert_eq!(no.code, "missing");
    assert!(e.has_disc());
    // A look at a chapter doesn't touch the disc that plays.
    let path = discs.dvd("good");
    let media = e
        .peeker()
        .media(&path, Kind::Dvd, false, &Prefs::default(), (1, 2));
    assert!(media.is_some());
    assert!(e.call("guide", &Value::Null).is_ok());
    e.close();
    assert!(!e.has_disc());
    assert!(
        e.call("guide", &Value::Null)
            .unwrap_err()
            .message
            .contains("no disc")
    );
}

/// Opens a disc that breaks the helper, and then a good one.
fn breaks(name: &str) {
    let discs = Discs::new();
    let mut e = window();
    let why = open(&mut e, &discs.dvd(name)).unwrap_err();
    assert_eq!(why.code, "unreadable", "{why}");
    assert!(why.message.contains("may be damaged"), "{why}");
    assert!(!e.has_disc());
    assert_eq!(open(&mut e, &discs.dvd("good")).unwrap()["kind"], "dvd");
    assert!(e.has_disc());
}

#[test]
fn an_abort_is_a_damaged_disc() {
    breaks("abort");
}

#[test]
fn a_stack_overflow_is_a_damaged_disc() {
    breaks("overflow");
}

#[test]
fn a_disc_that_eats_memory_is_a_damaged_disc() {
    breaks("memory");
}

#[test]
fn a_panic_is_a_damaged_disc() {
    breaks("panic");
}

#[test]
fn a_helper_that_ends_later_is_noticed_at_the_next_question() {
    let discs = Discs::new();
    let mut e = window();
    open(&mut e, &discs.dvd("later")).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while e.has_disc() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let why = e.call("guide", &Value::Null).unwrap_err();
    assert!(why.message.contains("may be damaged"), "{why}");
    assert!(open(&mut e, &discs.dvd("good")).is_ok());
}

#[test]
fn a_disc_has_no_network_and_on_windows_writes_nothing() {
    let discs = Discs::new();
    let mut e = window();
    // Their engines end the helper when they could.
    open(&mut e, &discs.dvd("network")).unwrap();
    open(&mut e, &discs.dvd("write")).unwrap();
}

#[test]
fn a_plain_file_and_a_folder_with_no_disc_are_told_apart() {
    let discs = Discs::new();
    let mut e = window();
    let film = discs.0.path().join("film.mkv");
    fs::write(&film, b"x").unwrap();
    assert_eq!(
        open(&mut e, film.to_str().unwrap()).unwrap()["kind"],
        "file"
    );
    let empty = discs.0.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(
        open(&mut e, empty.to_str().unwrap()).unwrap_err().code,
        "not-video"
    );
    assert!(!e.has_disc());
}

#[test]
fn a_copy_asks_the_helper_about_the_disc() {
    let discs = Discs::new();
    let checks = window().checks();
    let good = PathBuf::from(discs.dvd("good"));
    assert_eq!(checks.classify(&good).unwrap(), "dvd");
    assert!(checks.check_protected(&good, "dvd", false).is_ok());
    let gone = checks.classify(&good.join("not-here")).unwrap_err();
    assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
    // One that breaks the helper is refused, and nothing is copied.
    let bad = PathBuf::from(discs.dvd("abort-check"));
    let why = checks.check_protected(&bad, "dvd", false).unwrap_err();
    assert!(why.message.contains("may be damaged"), "{}", why.message);
}

#[test]
fn a_missing_helper_says_to_install_again() {
    let discs = Discs::new();
    let mut cfg = Config::new("test", Engines::new());
    cfg.helper = Some(discs.0.path().join("nothing-here"));
    let why = open(&mut Engine::new(cfg), &discs.dvd("good")).unwrap_err();
    assert!(
        why.message.contains("Install WittyMediaPlayer again"),
        "{why}"
    );
}

#[test]
fn opening_a_slow_disc_can_be_stopped_from_another_thread() {
    let discs = Discs::new();
    let mut e = window();
    let (stopper, slow) = (e.stopper(), discs.dvd("slow"));
    let started = Instant::now();
    let opening = std::thread::spawn(move || {
        let answer = open(&mut e, &slow);
        (e, answer)
    });
    std::thread::sleep(Duration::from_secs(2));
    stopper.stop();
    let (e, answer) = opening.join().unwrap();
    assert!(answer.is_err());
    assert!(!e.has_disc());
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "it waited {:?}",
        started.elapsed()
    );
    // An engine made from it opens the next disc.
    let mut next = e.spare();
    assert!(open(&mut next, &discs.dvd("good")).is_ok());
}
