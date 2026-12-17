//! The libVLC backend. Needs a VLC 3 on the computer (the tests skip with a note when there is none), and is always
//! muted: sound is never played.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::vlc::{self, Segment, VlcInput, VlcOptions, VlcPlayback};
use wmp_media::Event;

// Was: tests/tst_core.cpp:vlcFolderIsChecked
// A wrong VLC folder says so, and nothing loads.
#[test]
fn vlc_folder_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let why = VlcPlayback::load(dir.path(), &VlcOptions { muted: true }).err().expect("must refuse");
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
        Segment { bytes: 100, start_sec: 0.0, duration_sec: 10.0, base_pts: -1 },
        Segment { bytes: 300, start_sec: 10.0, duration_sec: 20.0, base_pts: -1 },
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
    let v = VlcPlayback::load(&folder, &VlcOptions { muted: true }).unwrap_or_else(|e| panic!("{e}"));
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
    assert!(wait_until(3000, || v.audio_tracks().len() == 2), "{:?}", v.audio_tracks());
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
    assert!(!vlc::FILE_DEMUXERS.contains("dvd") && !vlc::FILE_DEMUXERS.contains("bluray") && !vlc::FILE_DEMUXERS.contains("access"));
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
