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

/// The same image as raw 2352-byte Mode 1 sectors, as a `.bin` keeps it.
fn raw_sectors(iso: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for sector in iso.chunks(2048) {
        out.push(0);
        out.extend([0xff; 10]);
        out.extend([0, 0, 0, 0, 1]);
        out.extend(sector);
        out.resize(out.len().next_multiple_of(2352), 0);
    }
    out
}

#[test]
fn a_film_is_found_inside_an_image_of_raw_sectors() {
    let dir = tempfile::tempdir().unwrap();
    let raw = raw_sectors(&iso_with("VIDEO_TS", "VIDEO_TS.IFO"));
    fs::write(dir.path().join("film.bin"), &raw).unwrap();
    let cue = dir.path().join("film.cue");
    fs::write(
        &cue,
        "FILE \"film.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    for path in [&cue, &dir.path().join("film.bin")] {
        assert!(may_be_disc(path), "{path:?}");
        assert_eq!(classify(path).unwrap(), Kind::Dvd, "{path:?}");
        let disc = open_fs(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        assert!(disc.find("VIDEO_TS/VIDEO_TS.IFO").is_some(), "{path:?}");
    }
    assert!(
        matches!(
            crate::cd::open(&cue.to_string_lossy()),
            Err(crate::cd::CdError::NoAudio)
        ),
        "it holds no music"
    );
    let other = dir.path().join("firmware.bin");
    fs::write(&other, [7u8; 5000]).unwrap();
    assert_eq!(classify(&other).unwrap(), Kind::File, "not a disc at all");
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
        ..TitleInfo::default()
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
        ..TitleInfo::default()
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

// ---------------------------------------------------------------- real engine, synthetic DVDs: angles and menus

use std::io::{Seek, SeekFrom, Write};

use super::session::{Action as SessionAction, Start as SessionStart};

fn key_action(k: &str) -> SessionAction {
    SessionAction {
        kind: "key".into(),
        key: k.into(),
        ..SessionAction::default()
    }
}

// New: on a film with a three-angle block, asking for angle 2 makes the engine play angle 2's stream (a longer cut
// here), from the place the film was at; angles the title doesn't have fall back to the first.
#[test]
fn built_in_dvd_plays_the_angle_asked_for() {
    let disc = witty_dvd::testkit::discs::multi_angle();
    let dir = disc.write_folder().expect("synthetic disc");
    let engines = Engines::builtin();
    let mut open = engines
        .open(dir.path(), Kind::Dvd, false, Prefs::default())
        .expect("opens");
    let s = open.contract();
    let p = s.start(&SessionStart::Title { ttn: 1, chapter: 1 });
    let t = p.title.clone().expect("a title");
    assert_eq!((p.kind.as_str(), t.angle, t.angles), ("title", 1, 3));
    let first = p.media.clone().expect("a stream").token;

    // Three minutes into the block's first cell.
    let at = 8.0 * 300.0 + 120.0;
    let q = s.do_action(SessionAction {
        kind: "angle".into(),
        stream: 2,
        position_sec: at,
        ..SessionAction::default()
    });
    let qt = q.title.clone().expect("a title");
    assert_eq!((q.kind.as_str(), qt.angle), ("title", 2), "angle 2 plays");
    assert!(
        (qt.start_sec - at).abs() < 1.0,
        "the film goes on from {at}, not {}",
        qt.start_sec
    );
    assert!(
        (qt.duration - (t.duration + 60.0)).abs() < 1.0,
        "angle 2 is a minute longer: {} against {}",
        qt.duration,
        t.duration
    );
    assert_ne!(q.media.expect("a stream").token, first, "another stream");

    let r = s.do_action(SessionAction {
        kind: "angle".into(),
        stream: 9,
        position_sec: at,
        ..SessionAction::default()
    });
    assert_eq!(
        r.title.expect("a title").angle,
        1,
        "an angle the title doesn't have plays the first"
    );
}

const PCI_START_PTM: usize = 0x0c;
const PCI_HLISS: usize = 0x60;
const PCI_HLISPTM: usize = 0x62;
const PCI_BTNSEPTM: usize = 0x6a;
const PCI_FOACBTNN: usize = 0x75;
const PCI_BTNCOLIT: usize = 0x76;
const PCI_BTNIT: usize = 0x8e;
const BTN_SIZE: usize = 18;

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

/// A button's rectangle in a PCI packet.
fn put_rect(pci: &mut [u8], i: usize, x0: usize, x1: usize, y0: usize, y1: usize) {
    let b = PCI_BTNIT + i * BTN_SIZE;
    pci[b] = pci[b] & 0xc0 | (x0 >> 4) as u8;
    pci[b + 1] = ((x0 & 0x0f) as u8) << 4 | (x1 >> 8) as u8;
    pci[b + 2] = (x1 & 0xff) as u8;
    pci[b + 3] = pci[b + 3] & 0xc0 | (y0 >> 4) as u8;
    pci[b + 4] = ((y0 & 0x0f) as u8) << 4 | (y1 >> 8) as u8;
    pci[b + 5] = (y1 & 0xff) as u8;
}

fn write_at(path: &Path, at: u64, bytes: &[u8]) {
    let mut f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(bytes).unwrap();
}

/// A sector holding one sub-picture unit: a 4 by 2 picture of one opaque colour at (10, 20), shown at once.
fn spu_sector() -> Vec<u8> {
    // The pixel data (run-length coded rows), then one display control sequence: colour, contrast, area, pixel
    // addresses, start display, end.
    let pix = [0x11u8, 0x11];
    let seq = [
        0x03, 0x00, 0x10, // SET_COLOR: code 1 -> palette 1
        0x04, 0x00, 0xf0, // SET_CONTR: code 1 opaque
        0x05, 0x00, 0xa0, 0x0d, 0x01, 0x40, 0x15, // SET_DAREA x 10..13, y 20..21
        0x06, 0x00, 0x04, 0x00, 0x05, // SET_DSPXA
        0x01, 0xff, // start display, end of sequence
    ];
    let mut unit = vec![0u8, 0, 0, 0];
    unit.extend_from_slice(&pix);
    let table = unit.len();
    unit.extend_from_slice(&[0, 0, (table >> 8) as u8, table as u8]);
    unit.extend_from_slice(&seq);
    let len = unit.len() as u16;
    unit[..2].copy_from_slice(&len.to_be_bytes());
    unit[2..4].copy_from_slice(&(table as u16).to_be_bytes());
    let mut b = vec![0u8; 2048];
    b[..5].copy_from_slice(&[0, 0, 1, 0xba, 0x44]);
    let pes = 3 + 5 + 1 + unit.len();
    b[14..18].copy_from_slice(&[0, 0, 1, 0xbd]);
    b[18..20].copy_from_slice(&(pes as u16).to_be_bytes());
    b[20..23].copy_from_slice(&[0x81, 0x80, 5]);
    b[23] = 0x21; // a time stamp of 0
    b[24..26].copy_from_slice(&1u16.to_be_bytes());
    b[26..28].copy_from_slice(&1u16.to_be_bytes());
    b[28] = 0x20; // sub-picture stream 0
    b[29..29 + unit.len()].copy_from_slice(&unit);
    b
}

/// A disc whose first play is a title menu of two buttons: button 1 (down: 2) lies where the menu's sub-picture
/// draws and plays title 2, button 2 (up: 1) plays title 1. With `timed`, its buttons work from half a second in
/// and the disc presses button 2 by itself eight seconds in.
fn menu_disc(timed: bool) -> witty_dvd::testkit::TempDir {
    use witty_dvd::testkit::{button_pci, jump_tt, nav_sector};
    let t = witty_dvd::testkit::discs::guarded_feature()
        .write_folder()
        .unwrap();
    let mut pci = button_pci(&[jump_tt(2), jump_tt(1)]);
    pci[PCI_HLISS + 1] = 1;
    put_rect(&mut pci, 0, 8, 16, 18, 24);
    put_rect(&mut pci, 1, 8, 16, 40, 46);
    pci[PCI_BTNIT + 7] = 2; // button 1: down is 2
    pci[PCI_BTNIT + BTN_SIZE + 6] = 1; // button 2: up is 1
    pci[PCI_BTNCOLIT..PCI_BTNCOLIT + 4].copy_from_slice(&[0x00, 0x11, 0x00, 0xf0]);
    pci[PCI_BTNCOLIT + 4..PCI_BTNCOLIT + 8].copy_from_slice(&[0x00, 0x11, 0x00, 0xf0]);
    if timed {
        const START: u32 = 90_000;
        put32(&mut pci, PCI_START_PTM, START);
        put32(&mut pci, PCI_HLISPTM, START + 45_000);
        put32(&mut pci, PCI_BTNSEPTM, START + 8 * 90_000);
        pci[PCI_FOACBTNN] = 2;
    }
    let mut dsi = vec![0u8; 0x3fa];
    dsi[8..12].copy_from_slice(&3u32.to_be_bytes()); // the VOBU is the cell: four sectors
    let vob = t.path().join("VIDEO_TS/VIDEO_TS.VOB");
    write_at(&vob, 0, &nav_sector(&pci, &dsi));
    write_at(&vob, 2048, &spu_sector());
    t
}

fn open_menu(dir: &Path) -> Box<dyn DiscSession> {
    Engines::builtin()
        .open(dir, Kind::Dvd, false, Prefs::default())
        .expect("opens")
}

// New: the built-in WittyDVD draws a menu's buttons with their pictures: an overlay the size of the menu, and a
// highlight for the button that has one.
#[test]
fn built_in_dvd_menu_has_buttons_with_pictures() {
    let t = menu_disc(false);
    let mut open = open_menu(t.path());
    let s = open.contract();
    let p = s.start(&SessionStart::Disc);
    let m = p.menu.clone().expect("a menu");
    assert!(
        p.kind == "menu" && m.buttons.len() == 2 && m.selected == 1,
        "{p:?}"
    );
    assert!(m.has_overlay && m.has_highlights, "{m:?}");
    assert!(m.buttons[0].lit && !m.buttons[1].lit, "{:?}", m.buttons);
    let size = |png: &[u8]| {
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        (
            i64::from(u32::from_be_bytes(png[16..20].try_into().unwrap())),
            i64::from(u32::from_be_bytes(png[20..24].try_into().unwrap())),
        )
    };
    let overlay = s
        .art(m.art, "overlay", 0, 0, None)
        .expect("an overlay picture");
    assert_eq!(
        size(&overlay),
        (640, 480),
        "the menu as a 4:3 screen shows it"
    );
    let lit = s
        .art(m.art, "highlight", 1, 0, None)
        .expect("button 1's highlight picture");
    assert_eq!(size(&lit), (640, 480));
    let sharp = s
        .art(m.art, "overlay", 0, 0, Some((1440, 1080)))
        .expect("a large overlay");
    assert_eq!(size(&sharp), (1440, 1080));
    assert!(
        s.art(m.art, "highlight", 9, 0, None).is_none(),
        "no such button"
    );
}

// New: moving among the buttons changes the one that is selected, and pressing one runs its command (a jump to a
// title): the disc goes on from the menu to that title.
#[test]
fn built_in_dvd_menu_moves_and_runs_a_buttons_command() {
    let t = menu_disc(false);
    let mut open = open_menu(t.path());
    let s = open.contract();
    let selected = |p: &Presentation| p.menu.as_ref().map_or(0, |m| m.selected);
    s.start(&SessionStart::Disc);
    assert_eq!(selected(&s.do_action(key_action("down"))), 2);
    assert_eq!(selected(&s.do_action(key_action("up"))), 1);
    assert_eq!(
        selected(&s.do_action(key_action("left"))),
        1,
        "no link: it stays"
    );
    // Button 2's command plays title 1.
    s.do_action(key_action("down"));
    let p = s.do_action(SessionAction {
        kind: "press".into(),
        button: 2,
        ..SessionAction::default()
    });
    assert!(
        p.kind == "title" && p.title.as_ref().is_some_and(|t| t.ttn == 1),
        "{p:?}"
    );
    // Button 1's command plays title 2, from a fresh menu.
    let mut open = open_menu(t.path());
    let s = open.contract();
    s.start(&SessionStart::Disc);
    let p = s.do_action(SessionAction {
        kind: "press".into(),
        button: 1,
        ..SessionAction::default()
    });
    assert!(
        p.kind == "title" && p.title.as_ref().is_some_and(|t| t.ttn == 2),
        "{p:?}"
    );
}

// New: a menu that is timed says so: its buttons work from a moment on, and the button the disc presses by itself is
// named with when; pressing it, as the window does when the time comes, runs its command.
#[test]
fn built_in_dvd_menu_is_timed_and_forces_an_action() {
    let t = menu_disc(true);
    let mut open = open_menu(t.path());
    let s = open.contract();
    let p = s.start(&SessionStart::Disc);
    let m = p.menu.clone().expect("a menu");
    assert_eq!(
        m.buttons_from_sec, 0.5,
        "the buttons work from half a second"
    );
    assert_eq!(m.forced_action, 2, "the disc presses button 2 itself");
    assert_eq!(m.action_at_sec, 8.0, "eight seconds in");
    let p = s.do_action(SessionAction {
        kind: "press".into(),
        button: m.forced_action,
        ..SessionAction::default()
    });
    assert!(
        p.kind == "title" && p.title.as_ref().is_some_and(|t| t.ttn == 1),
        "the forced button's command ran: {p:?}"
    );
}

/// The package's Java is found from the window's program and from the disc helper's, where each package has them.
#[test]
fn the_packages_java_is_found_from_both_programs() {
    use super::bluray::bundled_beside;
    let dir = tempfile::tempdir().unwrap();
    // As on this system: the window, the helper, and the Java.
    let (window, helper, java) = if cfg!(windows) {
        ("app.exe", "bin/helper.exe", "java/bin/java.exe")
    } else if cfg!(target_os = "macos") {
        (
            "Contents/MacOS/app",
            "Contents/Helpers/helper",
            "Contents/Resources/java/bin/java",
        )
    } else {
        (
            "usr/bin/app",
            "usr/bin/bin/helper",
            "usr/lib/wittymediaplayer/java/bin/java",
        )
    };
    let (window, helper, java) = (
        dir.path().join(window),
        dir.path().join(helper),
        dir.path().join(java),
    );
    touch(&window);
    touch(&helper);
    assert_eq!(bundled_beside(&window), None, "a copy without one");
    touch(&java);
    for program in [&window, &helper] {
        let found = bundled_beside(program).unwrap();
        assert_eq!(
            found.canonicalize().unwrap(),
            java.canonicalize().unwrap(),
            "{}",
            program.display()
        );
    }
}

/// The Java of a package is the one that runs. `JAVA_HOME` names what `scripts/java-runtime.sh` made, as CI does; with
/// `WMP_REQUIRE_JAVA` this must run. Where a disc's program can't be shut in, that Java isn't started either.
#[test]
fn the_packages_java_starts() {
    use super::bluray::{bundled_beside, java_here};
    use witty_bluray::bdj::{LocalJava, set_bundled_java};
    let required = std::env::var("WMP_REQUIRE_JAVA").is_ok_and(|v| !v.is_empty() && v != "0");
    let Some(made) = std::env::var_os("JAVA_HOME").filter(|_| required) else {
        assert!(!required, "WMP_REQUIRE_JAVA is set and JAVA_HOME isn't");
        eprintln!("skipped: no Java of the package's here");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (window, java) = if cfg!(windows) {
        ("app.exe", "java")
    } else if cfg!(target_os = "macos") {
        ("Contents/MacOS/app", "Contents/Resources/java")
    } else {
        ("usr/bin/app", "usr/lib/wittymediaplayer/java")
    };
    let window = dir.path().join(window);
    touch(&window);
    copy_all(std::path::Path::new(&made), &dir.path().join(java));
    set_bundled_java(bundled_beside(&window).expect("the package's Java"));
    let data = tempfile::tempdir().unwrap();
    let answer = LocalJava::new(data.path()).probe();
    if java_here().on {
        let answer = answer.expect("the package's Java starts");
        assert!(
            answer.cant_run.is_empty() && answer.version.starts_with('2'),
            "{answer:?}"
        );
    } else {
        assert!(
            answer.is_err() || !answer.as_ref().unwrap().cant_run.is_empty(),
            "it isn't started here: {answer:?}"
        );
    }
}

fn copy_all(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (e, to) = {
            let e = e.unwrap();
            let to = to.join(e.file_name());
            (e, to)
        };
        if e.file_type().unwrap().is_dir() {
            copy_all(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}
