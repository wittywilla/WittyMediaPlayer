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

/// The helper of a package starts the package's Java for a disc whose menu is a program, where that is safe, and nowhere
/// else: then the disc's film plays. `JAVA_HOME` names what `scripts/java-runtime.sh` made; `WMP_REQUIRE_JAVA` wants it.
#[test]
fn the_packages_java_starts_in_the_helper_only_where_it_may() {
    use wmp_engine::disc::{JavaPlace, java_here};
    use wmp_engine::remote::Helper;
    let required = std::env::var("WMP_REQUIRE_JAVA").is_ok_and(|v| !v.is_empty() && v != "0");
    let Some(made) = std::env::var_os("JAVA_HOME").filter(|_| required) else {
        assert!(!required, "WMP_REQUIRE_JAVA is set and JAVA_HOME isn't");
        eprintln!("skipped: no Java of the package's here");
        return;
    };
    let package = tempfile::tempdir().unwrap();
    // As on this system: the helper, and the Java beside it.
    let (program, java) = if cfg!(windows) {
        ("bin/helper.exe", "java")
    } else if cfg!(target_os = "macos") {
        ("Contents/Helpers/helper", "Contents/Resources/java")
    } else {
        ("usr/bin/bin/helper", "usr/lib/wittymediaplayer/java")
    };
    let program = package.path().join(program);
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_wmp-disc-helper"), &program).unwrap();
    copy_all(made.as_ref(), &package.path().join(java));
    // On macOS the window starts Java for the helper, and this test is the window.
    if cfg!(target_os = "macos") {
        witty_bluray::bdj::set_bundled_java(package.path().join(java).join("bin/java"));
    }

    // A film, and a title that is a program: one that isn't there, so all it does is have Java started.
    use witty_bluray::synth::{
        bdj_disc_files, bdjo, build_mpls, jump_title, one_item, play, simple_disc,
    };
    use witty_bluray::{IndexObject, MovieObject, ObjectKind};
    let object = |commands| MovieObject {
        commands,
        ..Default::default()
    };
    let objects = [
        object(vec![jump_title(1)]),
        object(vec![play(1), jump_title(0)]),
    ];
    let films = [("00001".to_string(), build_mpls(1, 0, &one_item(), &[]))].into();
    let program_title = IndexObject {
        kind: ObjectKind::Bdj,
        bdj_name: "00000".into(),
        interactive: true,
        ..Default::default()
    };
    let disc = simple_disc(&objects, &films, &[program_title]);
    for (name, bytes) in bdj_disc_files(b"no program".to_vec(), bdjo("none.Here", &[])) {
        if name.ends_with(".bdjo") || name.ends_with(".jar") {
            let to = disc.dir.path().join(name);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, bytes).unwrap();
        }
    }
    let data = tempfile::tempdir().unwrap();
    let place = JavaPlace {
        data_dir: data.path().into(),
    };
    let helper = Helper::start(&program, Some(&place)).unwrap();
    let prefs = Prefs {
        bdj: true,
        ..Prefs::default()
    };
    let path = disc.dir.path().to_str().unwrap();
    let opened = helper
        .open(path, Kind::Bluray, false, &prefs, Duration::from_secs(60))
        .unwrap()
        .json;
    // The program's own menu, or else the film and the reason.
    let on = java_here().on;
    let shown = &opened["presentation"];
    assert_eq!(shown["bdj"].is_object(), on, "{opened}");
    assert_eq!(shown["kind"] == "menu", on, "{opened}");
    let refused = shown.to_string().contains("Java could not start");
    assert_eq!(refused, !on, "{opened}");
    helper.close();
}

fn copy_all(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_all(&e.path(), &to);
        } else {
            fs::copy(e.path(), &to).unwrap();
        }
    }
}
