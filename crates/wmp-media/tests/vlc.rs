//! The libVLC backend. Needs a VLC 3 on the computer (the tests skip with a note when there is none), and is always
//! muted: sound is never played.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::Event;
use wmp_media::vlc::{self, Segment, VlcInput, VlcOptions, VlcPlayback};

// Was: tests/tst_core.cpp:vlcFolderIsChecked
// A wrong VLC folder says so, and nothing loads.
#[test]
fn vlc_folder_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let why = VlcPlayback::load(dir.path(), &VlcOptions { muted: true })
        .err()
        .expect("must refuse");
    assert!(why.contains("aren't in that folder"), "{why}");
    assert!(vlc::check_folder(std::path::Path::new("")).is_err());
}

// Was: tests/tst_core.cpp:vlcIdsAndTimes
#[test]
fn vlc_ids_and_times() {
    assert_eq!(vlc::disc_stream_id("mpeg", 0x1e0), 0xe0);
    assert_eq!(vlc::disc_stream_id("mpeg", 0x1c0), 0xc0);
    assert_eq!(vlc::disc_stream_id("mpeg", 0x80), 0xbd80);
    assert_eq!(vlc::disc_stream_id("mpeg", 0x21), 0xbd21);
    assert_eq!(vlc::disc_stream_id("mpegts", 0x1100), 0x1100);
    let segs = [
        Segment {
            bytes: 100,
            start_sec: 0.0,
            duration_sec: 10.0,
            base_pts: -1,
        },
        Segment {
            bytes: 300,
            start_sec: 10.0,
            duration_sec: 20.0,
            base_pts: -1,
        },
    ];
    assert_eq!(vlc::time_at(&segs, 0.0), 0.0);
    assert_eq!(vlc::time_at(&segs, 0.125), 5.0);
    assert_eq!(vlc::time_at(&segs, 0.25), 10.0);
    assert_eq!(vlc::time_at(&segs, 1.0), 30.0);
}

// Was: tests/tst_core.cpp:vlcPlaysAClip
#[test]
fn vlc_plays_a_clip() {
    let Some(folder) = vlc::detect_folder() else {
        println!("skipped: no VLC on this computer");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mkv");
    make_clip(&clip, 5);
    let v =
        VlcPlayback::load(&folder, &VlcOptions { muted: true }).unwrap_or_else(|e| panic!("{e}"));
    assert!(v.version().starts_with("3."), "{}", v.version());
    v.set_volume(0.0);
    let frames = Arc::new(AtomicUsize::new(0));
    let ended = Arc::new(AtomicUsize::new(0));
    let (f, e) = (frames.clone(), ended.clone());
    v.set_event_handler(move |ev| match ev {
        Event::Frame => {
            f.fetch_add(1, Ordering::Relaxed);
        }
        Event::Ended => {
            e.fetch_add(1, Ordering::Relaxed);
        }
        _ => {}
    });
    v.open(VlcInput::File(clip.clone()), None).unwrap();
    assert!(wait_until(8000, || frames.load(Ordering::Relaxed) > 10));
    let last = v.latest_frame().unwrap();
    assert_eq!(last.width, 320);
    assert_eq!(last.pixels.len(), 320 * 240 * 4);
    assert!(wait_until(5000, || v.position() > 0.5));
    assert!((v.duration() - 5.0).abs() < 0.5, "{}", v.duration());
    assert!(
        wait_until(3000, || v.audio_tracks().len() == 2),
        "{:?}",
        v.audio_tracks()
    );
    v.seek(4.0);
    assert!(wait_until(8000, || ended.load(Ordering::Relaxed) >= 1));
    // Back to the built-in playback for the next thing opened: the window opens the other player; this one lets go.
    v.stop();
    assert!(!v.has_media());
}

// Was: tests/tst_core.cpp:vlcCantReadADiscModule
// A disc image with an innocent name can't reach VLC's disc modules.
#[test]
fn vlc_cant_read_a_disc_module() {
    assert!(
        !vlc::FILE_DEMUXERS.contains("dvd")
            && !vlc::FILE_DEMUXERS.contains("bluray")
            && !vlc::FILE_DEMUXERS.contains("access")
    );
    let (Some(folder), Ok(iso)) = (vlc::detect_folder(), std::env::var("WITTY_TEST_DVD")) else {
        println!("skipped: needs a VLC on this computer and WITTY_TEST_DVD");
        return;
    };
    // The start of a disc image under another name, in a folder of its own.
    let dir = tempfile::tempdir().unwrap();
    let disguised = dir.path().join("film.mkv");
    {
        use std::io::Read;
        let mut buf = vec![0u8; 8 * 1024 * 1024];
        let n = std::fs::File::open(iso).unwrap().read(&mut buf).unwrap();
        std::fs::write(&disguised, &buf[..n]).unwrap();
    }
    let v = VlcPlayback::load(&folder, &VlcOptions { muted: true }).unwrap();
    v.open(VlcInput::File(disguised), None).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(3));
    #[cfg(target_os = "linux")]
    {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
        for m in vlc::FORBIDDEN_MODULES {
            assert!(!maps.contains(m), "{m} was loaded");
        }
    }
    v.stop();
}

// A disc's stream: bytes from extents (two of the file, then a stretch that won't read), played muted through VLC,
// started at a byte place, with the time kept on the title's segments and the bad blocks counted by the reader.
#[test]
fn vlc_plays_a_disc_stream_from_extents() {
    use wmp_core::extent_reader::{ByteSource, Extent, ExtentReader};
    let Some(folder) = vlc::detect_folder() else {
        println!("skipped: no VLC on this computer");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let ts = dir.path().join("title.m2ts");
    make_ts(&ts, 6);
    let len = std::fs::metadata(&ts).unwrap().len();
    let half = len / 2 / 188 * 188;
    let extents = vec![
        Extent {
            file: 0,
            offset: 0,
            length: half,
        },
        Extent {
            file: 0,
            offset: half,
            length: len - half,
        },
        Extent {
            file: 0,
            offset: len + 100_000,
            length: 40_000,
        },
    ];
    let reader = ExtentReader::new(vec![ts.clone()], extents);
    let bad = reader.bad_handle();
    let size = reader.size();
    let segments = [Segment {
        bytes: size as i64,
        start_sec: 0.0,
        duration_sec: 6.0,
        base_pts: -1,
    }];
    let v =
        VlcPlayback::load(&folder, &VlcOptions { muted: true }).unwrap_or_else(|e| panic!("{e}"));
    v.set_volume(0.0);
    let frames = Arc::new(AtomicUsize::new(0));
    let f = frames.clone();
    v.set_event_handler(move |ev| {
        if ev == Event::Frame {
            f.fetch_add(1, Ordering::Relaxed);
        }
    });
    v.open_at(
        VlcInput::Stream {
            io: Box::new(reader),
            size,
            container: Some("mpegts".into()),
        },
        None,
        0.3,
    )
    .unwrap();
    assert!(
        wait_until(10000, || frames.load(Ordering::Relaxed) > 5),
        "pictures arrive"
    );
    let at = v.position_on(&segments);
    assert!(
        at > 1.0,
        "it began a good way in, on the segment's own timeline: {at}"
    );
    v.seek_fraction(0.0);
    assert!(
        wait_until(5000, || v.position_on(&segments) < at),
        "seeking by byte place moves the disc time"
    );
    assert!(
        wait_until(15000, || bad.load(Ordering::Relaxed) > 0),
        "the stretch that won't read is counted"
    );
    v.stop();
}

#[test]
fn vlc_times_have_byte_places() {
    let segs = [
        Segment {
            bytes: 100,
            start_sec: 0.0,
            duration_sec: 10.0,
            base_pts: -1,
        },
        Segment {
            bytes: 300,
            start_sec: 10.0,
            duration_sec: 20.0,
            base_pts: -1,
        },
    ];
    for f in [0.0, 0.125, 0.25, 0.6, 1.0] {
        let back = vlc::fraction_at(&segs, vlc::time_at(&segs, f));
        assert!((back - f).abs() < 1e-9, "{f} -> {back}");
    }
    assert_eq!(vlc::fraction_at(&[], 3.0), 0.0);
}
