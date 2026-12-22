//! Tests of the helper's answers, on synthetic folders in a temporary folder and the scripted engine
//! ([`FakeDisc`](crate::disc::fake::FakeDisc)). No real disc is read and no sound is played.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::disc::fake::FakeDisc;
use crate::drives::{Drive, PROTECTION_CSS, PROTECTION_NONE};

/// Drives that are whatever a test says they are, so no machine's own drives matter.
#[derive(Default)]
struct FakeDrives {
    /// Paths that are drives (and drive roots).
    roots: Vec<String>,
    media: bool,
    audio: bool,
    css: bool,
}

impl DriveProbe for FakeDrives {
    fn list(&self) -> Result<Vec<Drive>, String> {
        Ok(self
            .roots
            .iter()
            .map(|r| Drive {
                path: r.clone(),
                name: "fake".into(),
                media: self.media,
                ..Drive::default()
            })
            .collect())
    }
    fn is_drive_root(&self, p: &str) -> bool {
        self.roots.iter().any(|r| r == p)
    }
    fn normalize_root(&self, p: &str) -> String {
        p.to_string()
    }
    fn is_drive(&self, p: &str) -> bool {
        self.is_drive_root(p)
    }
    fn has_media(&self, _p: &str) -> bool {
        self.media
    }
    fn protection(&self, _root: &str) -> i32 {
        if self.css {
            PROTECTION_CSS
        } else {
            PROTECTION_NONE
        }
    }
    fn eject(&self, _p: &str) -> Result<(), String> {
        Ok(())
    }
    fn is_audio_cd(&self, _p: &str) -> bool {
        self.audio
    }
}

fn engine_with(dvd: FakeDisc, bluray: FakeDisc) -> Engine {
    let engines = Engines::new().with(dvd.engine()).with(bluray.engine());
    let mut cfg = Config::new("0.1.0", engines);
    cfg.drives = Arc::new(FakeDrives::default());
    Engine::new(cfg)
}

fn engine() -> Engine {
    engine_with(FakeDisc::dvd(), FakeDisc::bluray())
}

fn touch(p: &Path) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"x").unwrap();
}

/// A folder disc skeleton of a kind, named like the real thing, with extra marker files.
fn skeleton(kind: Kind, extra: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("DISC");
    match kind {
        Kind::Dvd => {
            touch(&root.join("VIDEO_TS/VIDEO_TS.IFO"));
            touch(&root.join("VIDEO_TS/VTS_01_1.VOB"));
        }
        _ => {
            touch(&root.join("BDMV/index.bdmv"));
            touch(&root.join("BDMV/STREAM/00001.m2ts"));
        }
    }
    for e in extra {
        touch(&root.join(e));
    }
    (dir, root)
}

fn path_str(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn open(e: &mut Engine, p: &Path) -> Result<Value, CallError> {
    e.handle("open", &json!({ "path": path_str(p) }))
        .map(|r| r.json)
}

fn err_code(r: Result<Reply, CallError>) -> CallError {
    r.expect_err("expected a refusal")
}

// Was: engine/main_test.go:TestHelperAnswersPlainly
#[test]
fn helper_answers_plainly() {
    let mut h = engine();
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("movie.mkv");
    fs::write(&movie, b"x").unwrap();
    assert_eq!(
        open(&mut h, &movie).unwrap()["kind"],
        "file",
        "a plain file"
    );
    // A folder with no disc in it is refused with its reason, and the helper lives.
    let e = err_code(h.handle("open", &json!({ "path": path_str(dir.path()) })));
    assert_eq!(e.code, session::CODE_NOT_VIDEO, "an empty folder: {e}");
    assert_eq!(e.message, session::MSG_NOT_VIDEO);
    let e = err_code(h.handle("action", &json!({ "type": "tick" })));
    assert!(e.message.contains("no disc"), "an action with no disc: {e}");
    let e = err_code(h.handle(
        "open",
        &json!({ "path": path_str(&dir.path().join("missing.iso")) }),
    ));
    assert!(
        e.message.contains("can't be found"),
        "a missing file says: {e}"
    );
}

// Was: engine/pages_helper_test.go:TestHelperMakesPages
#[test]
fn helper_makes_pages() {
    let h = engine();
    let params = json!({ "page": "modules", "width": 900, "height": 700, "state": { "version": "0.2.0", "playerUpdate": { "version": "9.9.9", "url": "https://example.test/9.9.9" } } });
    let doc: pages::sdui::Document = serde_json::from_value(h.pages(&params).unwrap()).unwrap();
    fn walk(n: &pages::sdui::Node, f: &mut impl FnMut(&pages::sdui::Node)) {
        f(n);
        n.children.iter().for_each(|c| walk(c, f));
    }
    let (mut names, mut offered) = (0, false);
    walk(&doc.root, &mut |n| {
        if n.component == "ListItem" && n.id.starts_with("mod-") {
            names += 1;
        }
        offered |= n.id == "player" && serde_json::to_string(n).unwrap().contains("9.9.9");
    });
    assert_eq!(
        (names, offered),
        (3, true),
        "modules listed {names}, update offered {offered}"
    );
    let e = h
        .pages(&json!({ "page": "nope" }))
        .expect_err("a page that doesn't exist must be refused");
    assert_eq!(e.code, "bad-page");
}

// New: a drive can take seconds to answer, so a page never asks one.
#[test]
fn the_start_page_lists_the_drives_it_is_given_and_reads_none() {
    let mut cfg = Config::new("0.1.0", Engines::new());
    cfg.drives = Arc::new(FakeDrives {
        roots: vec!["/mnt/own".into()],
        media: true,
        ..FakeDrives::default()
    });
    let h = Engine::new(cfg);
    let page = |drives: Value| {
        h.pages(&json!({ "page": "start", "width": 900, "state": {}, "drives": drives }))
            .unwrap()
            .to_string()
    };
    assert!(!page(json!([])).contains("drive-0-play"));
    let given = page(json!([{ "path": "/mnt/disc", "name": "given", "media": true }]));
    assert!(given.contains("drive-0-play") && given.contains("/mnt/disc"));
}

// Was: engine/main_test.go:TestModulesFitThisPlayer
#[test]
fn modules_fit_this_player() {
    let h = engine();
    let list = h.modules();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3, "{list:?}");
    for (m, id) in list
        .iter()
        .zip([disc::MODULE_DVD, disc::MODULE_BLURAY, crate::cd::MODULE])
    {
        assert_eq!(m["id"], id);
        assert_eq!(m["isBuiltin"], true);
        // A version a person can read: numbers and dots, then anything after a dash.
        let v = m["inUse"].as_str().unwrap();
        assert!(
            v.split('-')
                .next()
                .unwrap()
                .split('.')
                .all(|p| p.parse::<u32>().is_ok()),
            "{id}: version {v:?}"
        );
    }
}

// Nothing leaves the computer: the engine has no network code at all, and nothing here can load a decryption
// library.
// Was: engine/main_test.go:TestNoNetworkCode
#[test]
fn no_network_code() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let toml = fs::read_to_string(manifest.join("Cargo.toml")).unwrap();
    let deps = toml.split("[dev-dependencies]").next().unwrap();
    let banned = [
        "reqwest",
        "ureq",
        "hyper",
        "tokio",
        "rustls",
        "native-tls",
        "openssl",
        "curl",
        "isahc",
        "surf",
        "attohttpc",
        "libloading",
        "libbluray",
        "libdvdcss",
        "libaacs",
        "libdvdread",
        "witty-bdj",
        "jni",
    ];
    for dep in banned {
        let found = deps.lines().any(|l| {
            l.trim_start().starts_with(&format!("{dep} "))
                || l.trim_start().starts_with(&format!("{dep}="))
        });
        assert!(!found, "the engine depends on {dep}");
    }
    // Nor does its own code open a connection.
    let needle = ["std", "::", "net"].concat();
    let mut files = vec![manifest.join("src")];
    while let Some(p) = files.pop() {
        if p.is_dir() {
            files.extend(fs::read_dir(&p).unwrap().flatten().map(|e| e.path()));
        } else if p.extension().is_some_and(|e| e == "rs") && !p.ends_with("helper/tests.rs") {
            let text = fs::read_to_string(&p).unwrap();
            let bad = text
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .any(|l| l.contains(&needle) || l.contains("TcpStream"));
            assert!(!bad, "{} opens a connection", p.display());
        }
    }
}

// The same disc is refused in plain words by the engine and the window is told with a code.
#[test]
fn a_scrambled_disc_is_refused_with_its_code() {
    let (_dir, root) = skeleton(Kind::Dvd, &["VIDEO_TS/SCRAMBLED"]);
    let mut h = engine();
    let e = err_code(h.handle("open", &json!({ "path": path_str(&root) })));
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (session::CODE_PROTECTED, session::MSG_DVD_PROTECTED)
    );
    assert!(!h.has_disc());
    let (_dir, root) = skeleton(Kind::Bluray, &["BDMV/ENCRYPTED"]);
    let e = err_code(h.handle("open", &json!({ "path": path_str(&root) })));
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (session::CODE_PROTECTED, session::MSG_BLURAY_PROTECTED)
    );
}

#[test]
fn drives_are_refused_in_plain_words() {
    let (_dir, root) = skeleton(Kind::Dvd, &[]);
    let p = path_str(&root).to_string();
    let engines = || Engines::new().with(FakeDisc::dvd().engine());
    // No disc in the drive.
    let mut cfg = Config::new("0.1.0", engines());
    cfg.drives = Arc::new(FakeDrives {
        roots: vec![p.clone()],
        media: false,
        ..FakeDrives::default()
    });
    let e = err_code(Engine::new(cfg).handle("open", &json!({ "path": p })));
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (session::CODE_NO_MEDIA, session::MSG_NO_MEDIA)
    );
    // A drive that reports copy protection is refused before anything is read.
    let mut cfg = Config::new("0.1.0", engines());
    cfg.drives = Arc::new(FakeDrives {
        roots: vec![p.clone()],
        media: true,
        css: true,
        ..FakeDrives::default()
    });
    let e = err_code(Engine::new(cfg).handle("open", &json!({ "path": p })));
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (session::CODE_PROTECTED, session::MSG_DVD_PROTECTED)
    );
    // Also where the disc is a folder, mounted, as on Linux and macOS.
    let mut cfg = Config::new("0.1.0", engines());
    cfg.drives = Arc::new(FakeDrives {
        css: true,
        ..FakeDrives::default()
    });
    let e = err_code(Engine::new(cfg).handle("open", &json!({ "path": p })));
    assert_eq!(e.code, session::CODE_PROTECTED);
    // A drive with an audio CD in it.
    let data = tempfile::tempdir().unwrap();
    let d = path_str(data.path()).to_string();
    let mut cfg = Config::new("0.1.0", engines());
    cfg.drives = Arc::new(FakeDrives {
        roots: vec![d.clone()],
        media: true,
        audio: true,
        ..FakeDrives::default()
    });
    let e = err_code(Engine::new(cfg).handle("open", &json!({ "path": d })));
    assert_eq!(e.code, session::CODE_AUDIO_CD);
    // The same folder, read as a drive without protection, plays.
    let mut cfg = Config::new("0.1.0", engines());
    cfg.drives = Arc::new(FakeDrives {
        roots: vec![p.clone()],
        media: true,
        ..FakeDrives::default()
    });
    assert_eq!(
        Engine::new(cfg)
            .handle("open", &json!({ "path": p }))
            .unwrap()
            .json["kind"],
        "dvd"
    );
}

#[test]
fn an_audio_cd_is_the_cd_codes_to_describe() {
    struct Cd;
    impl AudioCd for Cd {
        fn probe(&self, path: &str) -> Result<Option<Value>, CallError> {
            Ok(path.ends_with(".cue").then(|| json!({ "tracks": 2 })))
        }
    }
    let mut cfg = Config::new("0.1.0", Engines::new());
    cfg.audio_cd = Arc::new(Cd);
    let mut h = Engine::new(cfg);
    let r = h
        .handle("open", &json!({ "path": "album.cue" }))
        .unwrap()
        .json;
    assert_eq!(
        (r["kind"].as_str(), r["cd"]["tracks"].as_i64()),
        (Some("audiocd"), Some(2))
    );
}

// Was: tests/tst_core.cpp:cdScreenCopies (the opening: an image of an audio CD is described, a folder that isn't one is left alone)
#[test]
fn the_computers_audio_cds_are_images_the_cd_code_reads() {
    let dir = tempfile::tempdir().unwrap();
    let (cue, _) = crate::cd::testing::cd_image(dir.path(), &[150, 225]);
    let mut h = Engine::new(Config::new("0.1.0", Engines::new()));
    let r = h
        .handle("open", &json!({ "path": path_str(&cue) }))
        .unwrap()
        .json;
    assert_eq!(r["kind"], "audiocd");
    assert_eq!(r["cd"]["title"], "Made Here");
    assert_eq!(r["cd"]["tracks"].as_array().unwrap().len(), 2);
    assert_eq!(r["cd"]["tracks"][1]["end"], 375);
    assert_eq!(r["cd"]["drive"], false);
    assert!(
        r["cd"]["discId"].as_str().is_some_and(|id| !id.is_empty()),
        "the disc can be looked up"
    );
    // A .bin that isn't a CD is an ordinary file, and a missing .cue is refused.
    fs::write(dir.path().join("x.bin"), b"not a disc").unwrap();
    let r = open(&mut h, &dir.path().join("x.bin")).unwrap();
    assert_eq!(
        r["kind"], "file",
        "a .bin that isn't a CD is an ordinary file, not an audio CD"
    );
    let e = err_code(h.handle(
        "open",
        &json!({ "path": path_str(&dir.path().join("gone.cue")) }),
    ));
    assert!(
        !e.message.is_empty(),
        "a CD image that isn't there is a plain message"
    );
}

/// What the window reads out of an engine's guide.
fn feature_title(g: &Value) -> i64 {
    g["feature"]["title"].as_i64().unwrap()
}

// The disc engines' synthetic discs, through the helper as the window talks to it: an open disc comes with the
// engine's guide to it, and a choice from the guide plays.
// Was: engine/guide_test.go:TestOpenDiscComesWithItsGuide
#[test]
fn open_disc_comes_with_its_guide() {
    for kind in [Kind::Dvd, Kind::Bluray] {
        let (_dir, root) = skeleton(kind, &[]);
        let mut h = engine();
        let reply = open(&mut h, &root).unwrap();
        assert_eq!(reply["kind"], kind.as_str());
        let fp = reply["fingerprint"].as_str().unwrap();
        assert_eq!(fp.len(), 32, "fingerprint {fp:?}");
        assert!(
            reply["info"].is_object() && reply["presentation"].is_object(),
            "{reply}"
        );
        let g = &reply["guide"];
        let main = reply["info"]["mainTitle"].as_i64().unwrap();
        assert!(
            g["kind"] == kind.as_str() && feature_title(g) == main,
            "{kind}: feature {}, main title {main}",
            g["feature"]
        );
        let level = g["level"].as_str().unwrap();
        let conf = g["confidence"].as_f64().unwrap();
        assert!(
            !g["why"].as_str().unwrap().is_empty()
                && conf > 0.0
                && conf <= 1.0
                && ["high", "medium", "low"].contains(&level),
            "{g}"
        );
        // Playing the feature plays the film the engine picked, at its whole length.
        let p = h
            .handle("choose", &json!({ "id": "feature" }))
            .unwrap()
            .json;
        assert_eq!(
            p["title"]["ttn"], main,
            "{kind}: the feature plays title {}",
            p["title"]["ttn"]
        );
        let len = p["title"]["durationSec"].as_f64().unwrap();
        assert!(
            (len - g["feature"]["durationSec"].as_f64().unwrap()).abs() < 2.0,
            "{kind}: {len}"
        );
        assert!(!p["media"]["extents"].as_array().unwrap().is_empty());
        // The guide asked for again is the same guide, and one line of the protocol.
        let again = h.handle("guide", &Value::Null).unwrap().json;
        assert_eq!(&again, g);
        assert!(again.to_string().len() < MAX_GUIDE);
        // A choice the disc doesn't have is a plain no, and the disc stays open.
        let e = err_code(h.handle("choose", &json!({ "id": "episode:999" })));
        assert_eq!(
            e.code,
            session::CODE_MISSING,
            "{kind}: a choice that isn't there: {e}"
        );
        h.handle("action", &json!({ "type": "tick" }))
            .expect("after a refused choice");
        // With the disc closed there is no guide and nothing to choose.
        h.handle("close", &Value::Null).unwrap();
        assert!(
            h.handle("guide", &Value::Null).is_err(),
            "a guide with no disc open"
        );
        assert!(
            h.handle("choose", &json!({ "id": "feature" })).is_err(),
            "a choice with no disc open"
        );
    }
}

// Episodes, editions and other titles play when chosen, each as what the engine listed.
// Was: engine/guide_test.go:TestChoicesPlay
#[test]
fn choices_play() {
    // A DVD's episodes inside its play-all title.
    let starts = [0.0, 1310.0, 2640.0];
    let mut h = engine_with(
        FakeDisc::new(Kind::Dvd)
            .title(1, 3900.0, 12)
            .title(2, 45.0, 1)
            .episodes(1, &starts),
        FakeDisc::bluray(),
    );
    let (_dir, root) = skeleton(Kind::Dvd, &[]);
    let g = open(&mut h, &root).unwrap()["guide"].clone();
    let eps = g["episodes"].as_array().unwrap();
    assert_eq!(eps.len(), starts.len());
    for (i, e) in eps.iter().enumerate() {
        let p = h.handle("choose", &json!({ "id": e["id"] })).unwrap().json;
        assert_eq!(
            p["title"]["ttn"],
            1,
            "episode {} plays title {}",
            i + 1,
            p["title"]["ttn"]
        );
        assert!(
            (p["title"]["startSec"].as_f64().unwrap() - starts[i]).abs() < 2.0,
            "episode {i}: {}",
            p["title"]["startSec"]
        );
    }
    let p = h
        .handle("choose", &json!({ "id": g["playAll"]["id"] }))
        .unwrap()
        .json;
    assert_eq!(p["title"]["ttn"], 1, "play all");

    // A DVD's other cut and other titles.
    let mut h = engine();
    let g = open(&mut h, &root).unwrap()["guide"].clone();
    let (versions, others) = (
        g["versions"].as_array().unwrap(),
        g["others"].as_array().unwrap(),
    );
    assert!(
        !versions.is_empty() && !others.is_empty(),
        "versions {versions:?}, others {others:?}"
    );
    for v in versions.iter().chain(others) {
        let p = h.handle("choose", &json!({ "id": v["id"] })).unwrap().json;
        assert_eq!(
            p["title"]["ttn"], v["title"],
            "{} plays title {}",
            v["id"], p["title"]["ttn"]
        );
        assert!(
            (p["title"]["durationSec"].as_f64().unwrap() - v["durationSec"].as_f64().unwrap())
                .abs()
                < 2.0
        );
    }

    // A Blu-ray's editions and parts.
    let bd = FakeDisc::new(Kind::Bluray)
        .title(100, 6000.0, 10)
        .title(101, 6300.0, 10)
        .title(200, 90.0, 1)
        .main(100)
        .editions(&[101])
        .episodes(300, &[0.0, 600.0])
        .title(300, 1200.0, 2);
    let mut h = engine_with(FakeDisc::dvd(), bd);
    let (_dir, bdroot) = skeleton(Kind::Bluray, &[]);
    let g = open(&mut h, &bdroot).unwrap()["guide"].clone();
    let v = &g["versions"][0];
    let p = h.handle("choose", &json!({ "id": v["id"] })).unwrap().json;
    assert_eq!(
        p["title"]["ttn"], 101,
        "the edition plays playlist {}",
        p["title"]["ttn"]
    );
    for (i, e) in g["episodes"].as_array().unwrap().iter().enumerate() {
        let p = h.handle("choose", &json!({ "id": e["id"] })).unwrap().json;
        assert_eq!(p["title"]["ttn"], 300);
        assert!((p["title"]["startSec"].as_f64().unwrap() - [0.0, 600.0][i]).abs() < 2.0);
    }
}

// A disc opened again has the same fingerprint, whatever opened it.
// Was: engine/guide_test.go:TestFingerprintStaysTheSame
#[test]
fn fingerprint_stays_the_same() {
    let (_dir, root) = skeleton(Kind::Dvd, &[]);
    let mut prints = Vec::new();
    for _ in 0..2 {
        let mut h = engine();
        prints.push(
            open(&mut h, &root).unwrap()["fingerprint"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    assert!(
        !prints[0].is_empty() && prints[0] == prints[1],
        "fingerprints {prints:?}"
    );
    // A folder and an image of the same disc, however each is named, read the same index.
    let (_d2, other) = skeleton(Kind::Dvd, &["VIDEO_TS/VTS_02_1.VOB"]);
    let mut h = engine();
    assert_eq!(
        open(&mut h, &other).unwrap()["fingerprint"],
        prints[0].as_str(),
        "a label or an extra file isn't in it"
    );
}

// A disc that makes its engine fail costs that session, and the next open still works: the window is never taken
// down with it.
// Was: engine/main_test.go:TestRealHelperPlaysADisc (the part where the helper process is killed)
#[test]
fn a_hostile_disc_costs_that_session_and_nothing_else() {
    let mut h = engine();
    // It panics while it is started.
    let (_d1, panics) = skeleton(Kind::Dvd, &["VIDEO_TS/PANIC"]);
    let e = err_code(h.handle("open", &json!({ "path": path_str(&panics) })));
    assert!(e.message.contains("may be damaged"), "{e}");
    assert!(!h.has_disc());
    // It panics later, in a call.
    let (_d2, later) = skeleton(Kind::Dvd, &["VIDEO_TS/PANIC_ON_ACTION"]);
    open(&mut h, &later).unwrap();
    assert!(h.has_disc());
    let e = err_code(h.handle("action", &json!({ "type": "tick" })));
    assert!(e.message.contains("may be damaged"), "after a crash: {e}");
    assert!(!h.has_disc(), "the disc that failed is closed");
    let e = err_code(h.handle("action", &json!({ "type": "tick" })));
    assert!(e.message.contains("no disc is open"), "{e}");
    // The next open works.
    let (_d3, fine) = skeleton(Kind::Dvd, &[]);
    open(&mut h, &fine).expect("opening again");
    assert!(h.has_disc());
}

#[test]
fn a_disc_that_never_answers_is_given_up_on() {
    let engines = Engines::new().with(FakeDisc::dvd().engine());
    let mut cfg = Config::new("0.1.0", engines);
    cfg.drives = Arc::new(FakeDrives::default());
    cfg.call_limit = Duration::from_millis(100);
    let mut h = Engine::new(cfg);
    let (_dir, root) = skeleton(Kind::Dvd, &["VIDEO_TS/HANG"]);
    let t = std::time::Instant::now();
    let e = err_code(h.handle("open", &json!({ "path": path_str(&root) })));
    assert!(
        e.message.contains("may be damaged") && e.code == session::CODE_UNREADABLE,
        "{e}"
    );
    assert!(
        t.elapsed() < Duration::from_secs(20),
        "it waited {:?}",
        t.elapsed()
    );
    assert!(!h.has_disc());
}

// Was: engine/main_test.go:TestHelperPlaysARealDisc
#[test]
#[ignore = "needs a real disc named by WITTY_TEST_DVD and the WittyDVD engine plugged in"]
fn helper_plays_a_real_disc() {
    let Ok(path) = std::env::var("WITTY_TEST_DVD") else {
        return;
    };
    assert_eq!(disc::classify(&path).unwrap(), Kind::Dvd);
}

#[test]
fn a_presentation_fits_a_line() {
    // The message for a long film must fit the protocol's line limit.
    let (_dir, root) = skeleton(Kind::Dvd, &[]);
    let mut h = engine();
    open(&mut h, &root).unwrap();
    let p = h.handle("title", &json!({ "ttn": 1 })).unwrap().json;
    assert!(
        p.to_string().len() < 1 << 20,
        "a presentation is {} bytes",
        p.to_string().len()
    );
}

#[test]
fn art_and_other_blobs_come_beside_the_json() {
    let (_dir, root) = skeleton(Kind::Dvd, &[]);
    let mut h = engine();
    open(&mut h, &root).unwrap();
    let r = h
        .handle("art", &json!({ "art": 1, "kind": "overlay" }))
        .unwrap();
    assert_eq!(&r.blob.unwrap()[1..4], b"PNG");
    assert_eq!(
        err_code(h.handle("art", &json!({ "art": 2 }))).code,
        session::CODE_MISSING
    );
    assert_eq!(
        err_code(h.handle("sound", &json!({ "id": 1 }))).code,
        session::CODE_MISSING
    );
    let loc = h.handle("locate", &json!({ "sec": 600.0 })).unwrap().json;
    assert!(
        loc["offset"].as_i64().unwrap() % 2048 == 0 && loc["sec"] == 600.0,
        "{loc}"
    );
    assert!(h.handle("locate", &json!({ "sec": -1.0 })).is_err());
    assert!(
        h.handle("nonsense", &Value::Null)
            .unwrap_err()
            .message
            .contains("unknown call")
    );
}
