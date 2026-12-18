//! Tests of classification, refusals and the fingerprint, on synthetic folders and images built in a temporary
//! folder. No real disc is ever read.

use std::fs;
use std::path::Path;

use super::fake::FakeDisc;
use super::*;

fn touch(p: &Path) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"x").unwrap();
}

/// A DVD skeleton: the folders and the tables' file names, with nothing real in them.
fn dvd_skeleton(root: &Path) {
    touch(&root.join("VIDEO_TS/VIDEO_TS.IFO"));
    touch(&root.join("VIDEO_TS/VTS_01_1.VOB"));
}

fn bluray_skeleton(root: &Path) {
    touch(&root.join("BDMV/index.bdmv"));
    touch(&root.join("BDMV/STREAM/00001.m2ts"));
}

fn both_endian32(v: u32) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&v.to_le_bytes());
    b[4..].copy_from_slice(&v.to_be_bytes());
    b
}

fn record(name: &[u8], lba: u32, len: u32, dir: bool) -> Vec<u8> {
    let mut r = vec![0u8; 33 + name.len() + usize::from(name.len().is_multiple_of(2))];
    r[0] = r.len() as u8;
    r[2..10].copy_from_slice(&both_endian32(lba));
    r[10..18].copy_from_slice(&both_endian32(len));
    r[18..25].copy_from_slice(&[126, 1, 1, 0, 0, 0, 0]);
    r[25] = if dir { 2 } else { 0 };
    r[28..32].copy_from_slice(&[1, 0, 0, 1]);
    r[32] = name.len() as u8;
    r[33..33 + name.len()].copy_from_slice(name);
    r
}

fn sector(records: &[Vec<u8>]) -> Vec<u8> {
    let mut s: Vec<u8> = records.concat();
    s.resize(2048, 0);
    s
}

/// A minimal ISO 9660 image holding one file at `dir/file`: a volume descriptor, a root folder, `dir` and the file.
fn iso_with(dir: &str, file: &str) -> Vec<u8> {
    let mut img = vec![0u8; 16 * 2048];
    let mut pvd = vec![0u8; 2048];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[40..72].copy_from_slice(b"SYNTH                           ");
    pvd[80..88].copy_from_slice(&both_endian32(21));
    pvd[120..124].copy_from_slice(&[1, 0, 0, 1]);
    pvd[128..132].copy_from_slice(&[0, 8, 8, 0]);
    pvd[156..156 + 34].copy_from_slice(&record(&[0], 18, 2048, true)[..34]);
    let mut term = vec![0u8; 2048];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    img.extend(pvd);
    img.extend(term);
    img.extend(sector(&[
        record(&[0], 18, 2048, true),
        record(&[1], 18, 2048, true),
        record(dir.as_bytes(), 19, 2048, true),
    ]));
    img.extend(sector(&[
        record(&[0], 19, 2048, true),
        record(&[1], 18, 2048, true),
        record(format!("{file};1").as_bytes(), 20, 4, false),
    ]));
    let mut data = vec![0u8; 2048];
    data[..4].copy_from_slice(b"data");
    img.extend(data);
    img
}

// Was: engine/internal/disc/disc_test.go:TestClassifyPlainFiles
#[test]
fn classify_plain_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.mkv");
    fs::write(&file, b"x").unwrap();
    assert_eq!(classify(&file).unwrap(), Kind::File, "a plain file");
    assert_eq!(classify(dir.path()).unwrap(), Kind::Data, "an empty folder");
    fs::create_dir(dir.path().join("VIDEO_TS")).unwrap();
    assert_eq!(
        classify(dir.path()).unwrap(),
        Kind::Dvd,
        "a folder with VIDEO_TS"
    );
    assert_eq!(
        classify(dir.path().join("VIDEO_TS")).unwrap(),
        Kind::Dvd,
        "VIDEO_TS itself"
    );
    // A junk file named like an image isn't a crash, just not a video disc.
    let junk = dir.path().join("junk.iso");
    fs::write(&junk, vec![0u8; 4096]).unwrap();
    assert_eq!(classify(&junk).unwrap(), Kind::Data, "a junk image");
    let engines = Engines::new().with(FakeDisc::dvd().engine());
    let err = engines
        .open(&junk, Kind::Data, false, Prefs::default())
        .err()
        .expect("a junk image doesn't open");
    assert!(
        err.to_string().contains("isn't a DVD or Blu-ray"),
        "opening a junk image says {err}"
    );
    assert!(
        classify(dir.path().join("missing.iso")).is_err(),
        "nothing there is an error the caller words"
    );
}

#[test]
fn classify_finds_blu_ray_folders_in_each_spelling() {
    for sub in ["BDMV", "bdmv", "BDAV", "AVCHD", "PRIVATE/AVCHD"] {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(sub)).unwrap();
        assert_eq!(classify(dir.path()).unwrap(), Kind::Bluray, "{sub}");
    }
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("video_ts")).unwrap();
    assert_eq!(classify(dir.path()).unwrap(), Kind::Dvd, "lower case");
    let bdmv = tempfile::tempdir().unwrap();
    fs::create_dir_all(bdmv.path().join("BDMV")).unwrap();
    assert_eq!(
        classify(bdmv.path().join("BDMV")).unwrap(),
        Kind::Bluray,
        "BDMV itself"
    );
}

#[test]
fn classify_reads_an_image_by_its_file_structure() {
    let dir = tempfile::tempdir().unwrap();
    let dvd = dir.path().join("film.iso");
    fs::write(&dvd, iso_with("VIDEO_TS", "VIDEO_TS.IFO")).unwrap();
    assert_eq!(
        classify(&dvd).unwrap(),
        Kind::Dvd,
        "an image holding VIDEO_TS"
    );
    let bd = dir.path().join("film.ISO");
    fs::write(&bd, iso_with("BDMV", "index.bdmv")).unwrap();
    assert_eq!(
        classify(&bd).unwrap(),
        Kind::Bluray,
        "an image holding BDMV"
    );
    let data = dir.path().join("files.img");
    fs::write(&data, iso_with("DOCS", "README.TXT")).unwrap();
    assert_eq!(
        classify(&data).unwrap(),
        Kind::Data,
        "an image with no video structure"
    );
}

// Was: engine/internal/disc/disc_test.go:TestRealDVD
#[test]
#[ignore = "needs a real disc named by WITTY_TEST_DVD and the WittyDVD engine, which is plugged in by the player"]
fn real_dvd() {
    let Ok(path) = std::env::var("WITTY_TEST_DVD") else {
        return;
    };
    assert_eq!(classify(&path).unwrap(), Kind::Dvd);
}

// Was: engine/internal/disc/disc_test.go:TestRealBluray
#[test]
#[ignore = "needs a real disc named by WITTY_TEST_BD and the WittyBluray engine, which is plugged in by the player"]
fn real_bluray() {
    let Ok(path) = std::env::var("WITTY_TEST_BD") else {
        return;
    };
    assert_eq!(classify(&path).unwrap(), Kind::Bluray);
}

// A DVD whose film is scrambled is refused, in plain words, even though its structure is fine.
// Was: engine/internal/disc/disc_test.go:TestScrambledDVDRefused
#[test]
fn scrambled_dvd_refused() {
    let dir = tempfile::tempdir().unwrap();
    dvd_skeleton(dir.path());
    let engines = Engines::new().with(FakeDisc::dvd().engine());
    assert!(
        engines
            .open(dir.path(), Kind::Dvd, false, Prefs::default())
            .is_ok(),
        "the skeleton alone plays"
    );
    touch(&dir.path().join("VIDEO_TS/SCRAMBLED"));
    let err = engines
        .open(dir.path(), Kind::Dvd, false, Prefs::default())
        .err()
        .expect("a scrambled disc opened");
    assert!(
        err.is_protected() && err.to_string() == session::MSG_DVD_PROTECTED,
        "a scrambled disc opened with: {err}"
    );
    let err = engines
        .check_protected(dir.path(), Kind::Dvd, false)
        .expect_err("the imaging check said nothing");
    assert!(err.is_protected(), "the imaging check said: {err}");
}

// A Blu-ray whose streams are AACS-encrypted is refused likewise.
// Was: engine/internal/disc/disc_test.go:TestEncryptedBlurayRefused
#[test]
fn encrypted_bluray_refused() {
    let dir = tempfile::tempdir().unwrap();
    bluray_skeleton(dir.path());
    touch(&dir.path().join("BDMV/ENCRYPTED"));
    let engines = Engines::new().with(FakeDisc::bluray().engine());
    let err = engines
        .open(dir.path(), Kind::Bluray, false, Prefs::default())
        .err()
        .expect("an encrypted disc opened");
    assert!(
        err.is_protected() && err.to_string() == session::MSG_BLURAY_PROTECTED,
        "an encrypted disc opened with: {err}"
    );
    assert!(
        engines
            .check_protected(dir.path(), Kind::Bluray, false)
            .unwrap_err()
            .is_protected()
    );
}

#[test]
fn nothing_here_ever_unlocks_a_disc() {
    // The refusal says so in plain words, and no engine call or option exists that would skip it.
    for m in [session::MSG_DVD_PROTECTED, session::MSG_BLURAY_PROTECTED] {
        assert!(
            m.contains("copy-protected") && m.contains("unlocks copy protection"),
            "{m}"
        );
    }
}

// A fingerprint follows what the disc's index says and nothing else: not the engine's pick, not a length's fraction
// of a second, not the label (a folder's is its name).
// Was: engine/internal/disc/disc_test.go:TestFingerprint
#[test]
fn fingerprint_follows_the_index() {
    let t = |n, duration, chapters, main| TitleInfo {
        n,
        duration,
        chapters,
        main,
    };
    let info = Info {
        kind: "dvd".into(),
        label: "DISC".into(),
        main: 1,
        titles: vec![t(1, 5400.2, 20, true), t(2, 60.0, 1, false)],
        ..Info::default()
    };
    let fp = fingerprint(&info);
    assert_eq!(fp.len(), 32, "fingerprint {fp:?}");
    let same = Info {
        main: 2,
        label: "disc-folder".into(),
        titles: vec![t(1, 5399.9, 20, false), t(2, 60.0, 1, true)],
        ..info.clone()
    };
    assert_eq!(
        fingerprint(&same),
        fp,
        "the engine's pick changed the fingerprint"
    );
    let others = [
        (
            "length",
            Info {
                titles: vec![t(1, 5402.0, 20, false), t(2, 60.0, 1, false)],
                ..info.clone()
            },
        ),
        (
            "kind",
            Info {
                kind: "bluray".into(),
                ..info.clone()
            },
        ),
        (
            "chapters",
            Info {
                titles: vec![t(1, 5400.0, 21, false), t(2, 60.0, 1, false)],
                ..info.clone()
            },
        ),
        (
            "titles",
            Info {
                titles: info.titles[..1].to_vec(),
                ..info.clone()
            },
        ),
    ];
    for (name, other) in &others {
        assert_ne!(
            &fingerprint(other),
            &fp,
            "a different {name} has the same fingerprint"
        );
    }
    assert_eq!(
        fingerprint(&Info {
            kind: "dvd".into(),
            ..Info::default()
        }),
        "",
        "a disc with no titles has a fingerprint"
    );
}

#[test]
fn fingerprint_ignores_lengths_that_are_not_numbers() {
    let t = |d| TitleInfo {
        n: 1,
        duration: d,
        chapters: 1,
        main: false,
    };
    let a = Info {
        kind: "dvd".into(),
        titles: vec![t(f64::NAN)],
        ..Info::default()
    };
    let b = Info {
        kind: "dvd".into(),
        titles: vec![t(-4.0)],
        ..Info::default()
    };
    let c = Info {
        kind: "dvd".into(),
        titles: vec![t(0.0)],
        ..Info::default()
    };
    assert_eq!(fingerprint(&a), fingerprint(&c));
    assert_eq!(fingerprint(&b), fingerprint(&c));
}

#[test]
fn an_engine_error_keeps_its_refusal() {
    let boxed: session::BoxError = Box::new(RefusalError::new(
        session::CODE_PROTECTED,
        session::MSG_DVD_PROTECTED,
    ));
    assert!(DiscError::from(boxed).is_protected());
    let boxed: session::BoxError = "disk on fire".into();
    let e = DiscError::from(boxed);
    assert_eq!(
        e.plain(),
        "This part of the disc could not be read: disk on fire"
    );
}

#[test]
fn a_fake_session_gives_its_guide() {
    let engines = Engines::new().with(FakeDisc::dvd().engine());
    let dir = tempfile::tempdir().unwrap();
    dvd_skeleton(dir.path());
    let mut s = engines
        .open(dir.path(), Kind::Dvd, false, Prefs::default())
        .unwrap();
    let g = s.guide().unwrap();
    assert_eq!(g.feature.unwrap().title, 1);
}

// New: the built-in WittyDVD opens a synthetic disc through the player's engine list, and gives its guide.
#[test]
fn built_in_dvd_opens_a_synthetic_disc() {
    let disc = witty_dvd::testkit::discs::simple_movie();
    let dir = disc.write_folder().expect("synthetic disc");
    let engines = Engines::builtin();
    assert_eq!(engines.modules()[0].name, "WittyDVD");
    assert_eq!(classify(dir.path()).unwrap(), Kind::Dvd);
    engines
        .check_protected(dir.path(), Kind::Dvd, false)
        .expect("a plain synthetic disc isn't protected");
    let mut open = engines
        .open(dir.path(), Kind::Dvd, false, Prefs::default())
        .expect("opens");
    let guide = open.guide().expect("guide");
    assert_eq!(guide.kind, "dvd");
    assert!(
        guide.feature.is_some(),
        "the synthetic film is found: {guide:?}"
    );
}

// New: the built-in WittyBluray refuses an AACS disc before reading it, and both engines are listed.
#[test]
fn built_in_bluray_refuses_aacs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("BDMV/PLAYLIST")).unwrap();
    std::fs::create_dir_all(dir.path().join("BDMV/STREAM")).unwrap();
    std::fs::create_dir_all(dir.path().join("AACS")).unwrap();
    std::fs::write(dir.path().join("AACS/Unit_Key_RO.inf"), b"x").unwrap();
    std::fs::write(dir.path().join("BDMV/index.bdmv"), b"INDX0200").unwrap();
    let engines = Engines::builtin();
    let names: Vec<String> = engines.modules().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["WittyDVD", "WittyBluray"]);
    assert_eq!(classify(dir.path()).unwrap(), Kind::Bluray);
    let err = engines
        .check_protected(dir.path(), Kind::Bluray, false)
        .unwrap_err();
    assert!(err.is_protected(), "{err:?}");
    let err = engines
        .open(dir.path(), Kind::Bluray, false, Prefs::default())
        .err()
        .expect("refused");
    assert!(err.is_protected(), "{err:?}");
}
