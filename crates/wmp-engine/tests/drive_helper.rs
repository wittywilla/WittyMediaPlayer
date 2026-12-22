//! The player's side of the drive helper, against `fake-cd-drive` (an example program, so `cargo test` builds it).
//! No drive is read and no sound is made.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use wmp_engine::cd::{self, CdError, Options, SECTOR_BYTES};
use wmp_engine::drives::{self, DriveError, Helper, Limits, PROGRAM};
use wmp_engine::imaging::{self, ImagingError, Source};

const DRIVE: &str = if cfg!(windows) { "D:\\" } else { "/dev/sr0" };

struct Fake {
    dir: tempfile::TempDir,
    helper: Helper,
}

fn limits() -> Limits {
    Limits {
        idle: Duration::from_secs(60),
        answer: Duration::from_secs(20),
        quick: Duration::from_secs(20),
    }
}

impl Fake {
    fn new(limits: Limits) -> Fake {
        let dir = tempfile::tempdir().unwrap();
        // Above the test program, wherever cargo puts that: `target/<profile>/examples`.
        let name = format!("fake-cd-drive{}", std::env::consts::EXE_SUFFIX);
        let built = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|d| d.join("examples").join(&name))
            .find(|p| p.is_file())
            .expect("cargo test builds the fake-cd-drive example");
        let program = dir.path().join(PROGRAM);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&built, &program).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&built, &program).unwrap();
        let helper = Helper::at(program, limits);
        Fake { dir, helper }
    }

    fn set(&self, name: &str, value: &str) {
        std::fs::write(self.dir.path().join(name), value).unwrap();
    }

    fn log(&self) -> Vec<(String, String)> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn processes(&self) -> usize {
        let mut ids: Vec<String> = self.log().into_iter().map(|l| l.0).collect();
        ids.dedup();
        ids.len()
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn audio(from: i64, count: usize) -> Vec<u8> {
    (from..from + count as i64)
        .flat_map(|n| {
            (0..SECTOR_BYTES).map(move |i| {
                if n == 200 || !(0..250).contains(&n) {
                    0
                } else {
                    (i as i64 * 7 + n * 13 + 1) as u8
                }
            })
        })
        .collect()
}

#[test]
fn nothing_starts_until_a_drive_is_needed_and_one_helper_serves() {
    let fake = Fake::new(limits());
    assert!(!fake.helper.running());
    let drives = drives::list_with(&fake.helper).unwrap();
    assert_eq!(drives.len(), 1);
    assert!(drives[0].media && drives[0].audio, "{drives:?}");
    assert_eq!(drives[0].path, DRIVE);
    assert!(fake.helper.running());
    drives::list_with(&fake.helper).unwrap();
    assert_eq!(fake.processes(), 1);
}

#[test]
fn contents_and_sectors_for_playing_and_ripping() {
    let fake = Fake::new(limits());
    let mut src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    let info = src.info().clone();
    assert!(info.drive && info.title == "Made Here" && !info.disc_id.is_empty());
    assert_eq!(info.path, DRIVE);
    assert_eq!(info.tracks.len(), 2);
    let mut p = vec![1u8; 100 * SECTOR_BYTES];
    let r = src.read_sectors(160, &mut p);
    assert_eq!((r.bytes, r.error), (p.len(), None));
    assert!(p == audio(160, 100), "past the end is silence");
    let mut got = Vec::new();
    let report = cd::rip_track(
        src.as_mut(),
        &info.tracks[1],
        Options {
            secure: true,
            offset: 6,
        },
        &AtomicBool::new(false),
        None,
        &mut |b| {
            got.extend_from_slice(b);
            Ok(())
        },
    )
    .unwrap();
    assert!(report.verified && report.unreadable == 0, "{report:?}");
    assert_eq!(got.len(), 100 * SECTOR_BYTES);
    assert_eq!(got[..1000], audio(150, 1)[24..1024]);
}

#[test]
fn a_disc_that_is_not_there_or_a_path_that_is_no_drive() {
    let fake = Fake::new(limits());
    fake.set("empty", "");
    let why = cd::open_drive(&fake.helper, DRIVE).err().unwrap();
    assert_eq!(why.to_string(), "there's no disc in the drive");
    let other = if cfg!(windows) { "E:\\" } else { "/dev/sr7" };
    assert!(cd::open_drive(&fake.helper, other).is_err());
}

#[test]
fn a_sector_that_reads_as_silence_because_it_failed_is_found_out() {
    let fake = Fake::new(limits());
    fake.set("unreadable", "10");
    let mut src = cd::open_drive_silently_failing(&fake.helper, DRIVE).unwrap();
    let mut p = vec![0u8; 20 * SECTOR_BYTES];
    let r = src.read_sectors(0, &mut p);
    assert_eq!(r.bytes, 10 * SECTOR_BYTES);
    assert!(r.error.is_some());
    // True silence is only silence.
    let r = src.read_sectors(195, &mut p);
    assert_eq!((r.bytes, r.error), (p.len(), None));
    assert!(p == audio(195, 20));
}

#[test]
fn eject_opens_the_drive_and_the_disc_is_gone() {
    let fake = Fake::new(limits());
    let mut src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    drives::eject_with(&fake.helper, DRIVE).unwrap();
    assert!(fake.log().iter().any(|l| l.1 == format!("eject {DRIVE}")));
    let drives = drives::list_with(&fake.helper).unwrap();
    assert!(!drives[0].media, "{drives:?}");
    let mut p = vec![0u8; SECTOR_BYTES];
    assert_eq!(src.read_sectors(0, &mut p).error, Some(CdError::DiscGone));
    assert!(drives::eject_with(&fake.helper, "nothing").is_err());
}

#[test]
fn a_helper_that_dies_says_so_in_words_and_the_next_read_has_a_new_one() {
    let fake = Fake::new(limits());
    let mut src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    let mut p = vec![0u8; SECTOR_BYTES];
    fake.set("crash", "");
    let r = src.read_sectors(0, &mut p);
    assert_eq!(r.error, Some(CdError::NoAnswer));
    assert_eq!(r.error.unwrap().to_string(), "the drive stopped answering");
    assert!(!fake.helper.running());
    let r = src.read_sectors(0, &mut p);
    assert_eq!(r.error, None);
    assert!(p == audio(0, 1));
    assert_eq!(fake.processes(), 2);
}

#[test]
fn a_copy_stops_when_the_helper_dies_rather_than_filling_with_silence() {
    let fake = Fake::new(limits());
    let mut src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    let track = src.info().tracks[0].clone();
    fake.set("crash", "");
    let why = cd::rip_track(
        src.as_mut(),
        &track,
        Options::default(),
        &AtomicBool::new(false),
        None,
        &mut |_| Ok(()),
    )
    .unwrap_err();
    assert_eq!(why, CdError::NoAnswer);
}

#[test]
fn a_helper_that_hangs_is_given_up_on() {
    let fake = Fake::new(Limits {
        answer: Duration::from_millis(300),
        ..limits()
    });
    let mut src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    fake.set("hang", "");
    let mut p = vec![0u8; SECTOR_BYTES];
    assert_eq!(src.read_sectors(0, &mut p).error, Some(CdError::NoAnswer));
    assert!(!fake.helper.running());
}

#[test]
fn an_idle_helper_is_ended_and_one_in_use_is_kept() {
    let fake = Fake::new(Limits {
        idle: Duration::from_millis(100),
        ..limits()
    });
    let src = cd::open_drive(&fake.helper, DRIVE).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(fake.helper.running(), "a disc is in use");
    drop(src);
    wait_until("the idle helper is ended", || !fake.helper.running());
    drives::list_with(&fake.helper).unwrap();
    assert_eq!(fake.processes(), 2);
}

#[test]
fn closing_ends_it_for_good() {
    let fake = Fake::new(limits());
    drives::list_with(&fake.helper).unwrap();
    fake.helper.close();
    assert!(!fake.helper.running());
    assert_eq!(fake.helper.list(), Err(DriveError::Stopped));
}

#[test]
fn a_missing_helper_is_said_so_and_only_a_whole_path_is_run() {
    let dir = tempfile::tempdir().unwrap();
    for helper in [
        Helper::at(dir.path().join(PROGRAM), limits()),
        Helper::at(PROGRAM, limits()),
        // The test program's folder has none.
        Helper::in_app_folder(),
    ] {
        assert_eq!(helper.list(), Err(DriveError::Missing));
        assert_eq!(
            cd::open_drive(&helper, DRIVE).err().unwrap().to_string(),
            "This copy of the player can't use disc drives: its drive helper is missing"
        );
    }
}

#[test]
fn a_data_disc_is_read_whole_and_a_dead_helper_ends_the_copy() {
    let fake = Fake::new(limits());
    let raw = drives::open_raw_with(&fake.helper, DRIVE).unwrap();
    assert_eq!(raw.size(), 700 * 2048);
    let mut all = vec![0u8; raw.size() as usize];
    assert_eq!(raw.read_at(&mut all, 0).unwrap(), all.len());
    assert!(all.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    fake.set("crash", "");
    let out = tempfile::tempdir().unwrap();
    let path: PathBuf = out.path().join("copy.iso");
    let why = imaging::copy(&raw, imaging::Options::new(&path)).unwrap_err();
    assert!(matches!(why, ImagingError::Io(_)), "{why}");
    assert!(why.to_string().contains("stopped answering"), "{why}");
    assert!(!Path::new(&path).exists());
    // A new helper is not given the old copy to go on with.
    drives::list_with(&fake.helper).unwrap();
    let mut s = [0u8; 2048];
    assert!(raw.read_at(&mut s, 0).is_err());
}

/// The real helper, when a build names one (`WMP_CD_DRIVE_PROGRAM=<scripts/build-cd-drive.sh folder>/witty-cd-drive
/// cargo test -- --ignored`). Its libcdio opens a CD image as if it were a drive, so no drive is needed.
#[cfg(not(windows))]
#[test]
#[ignore = "needs a built witty-cd-drive"]
fn the_built_helper_reads_an_image() {
    let Ok(program) = std::env::var("WMP_CD_DRIVE_PROGRAM") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (cue, pcm) = cd::testing::cd_image(dir.path(), &[300, 450]);
    let helper = Helper::at(program, limits());
    helper.list().unwrap();
    let mut src = cd::open_drive(&helper, &cue.to_string_lossy()).unwrap();
    let info = src.info().clone();
    assert_eq!(info.tracks.len(), 2);
    assert_eq!(info.tracks[1].title, "Song 2");
    let mut p = vec![0u8; 100 * SECTOR_BYTES];
    let r = src.read_sectors(250, &mut p);
    assert_eq!((r.bytes, r.error), (p.len(), None));
    assert!(p == pcm[250 * SECTOR_BYTES..350 * SECTOR_BYTES]);
}
