//! Hardware decoding: asking for it where it can't be had still plays, in software, and the player says which it
//! used. Every test runs on the null sink: no audio device is opened and nothing is heard.
//!
//! H.264 and MPEG-2 clips are made here (H.264 with libopenh264 where the test FFmpeg has it, and the tests say so
//! when it hasn't); the first test below uses MPEG-4, which is always decoded in software ([`wmp_media`] only offers
//! newer codecs to the hardware). The fall-back after a hardware decoder that won't start is the same software path.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::{Event, HwTest, MediaSource, NullSink, OpenOptions, Player, Status};

fn play_with(hardware: bool) -> (Player, Arc<AtomicUsize>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_clip(&path, 3);
    let p = Player::new(NullSink::new());
    let frames = Arc::new(AtomicUsize::new(0));
    let f = frames.clone();
    p.set_event_handler(move |ev| {
        if ev == Event::Frame {
            f.fetch_add(1, Ordering::Relaxed);
        }
    });
    p.set_volume(0.0);
    p.open_with(
        MediaSource::File(path),
        OpenOptions {
            hardware,
            ..OpenOptions::default()
        },
    );
    (p, frames, dir)
}

// New: hardware decoding is asked for on a picture the hardware isn't offered (or on a computer with none): the clip
// plays all the same, from the software decoder, and the stats say so.
#[test]
fn asking_for_hardware_decoding_falls_back_to_software_and_still_plays() {
    let (p, frames, _dir) = play_with(true);
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "the clip plays"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    let stats = p.stats();
    assert!(
        !stats.hw_decode,
        "software decoded it, and the player says so: {stats:?}"
    );
    assert_eq!(
        stats.video_codec, "mpeg4",
        "the choice is reported with the codec"
    );
    assert!(stats.frames_decoded > 0, "{stats:?}");
    p.stop();
}

// New: turning hardware decoding off is reported the same way, and plays the same.
#[test]
fn software_only_decoding_is_reported_and_plays() {
    let (p, frames, _dir) = play_with(false);
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3),
        "the clip plays"
    );
    assert!(!p.stats().hw_decode);
    p.stop();
}

fn play_ts(hw_test: HwTest) -> (Player, Arc<AtomicUsize>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.ts");
    make_ts(&path, 3);
    play_file(path, dir, hw_test)
}

fn play_file(
    path: std::path::PathBuf,
    dir: tempfile::TempDir,
    hw_test: HwTest,
) -> (Player, Arc<AtomicUsize>, tempfile::TempDir) {
    let p = Player::new(NullSink::new());
    let frames = Arc::new(AtomicUsize::new(0));
    let f = frames.clone();
    p.set_event_handler(move |ev| {
        if ev == Event::Frame {
            f.fetch_add(1, Ordering::Relaxed);
        }
    });
    p.set_volume(0.0);
    p.open_with(
        MediaSource::File(path),
        OpenOptions {
            hardware: true,
            hw_test,
            ..OpenOptions::default()
        },
    );
    (p, frames, dir)
}

// New: the hardware decoder is asked for on a codec the hardware takes (MPEG-2), with a device type this computer
// can't create: playback goes on in software, and the stats say why.
#[test]
fn a_hardware_device_that_cannot_be_created_falls_back_to_software_and_plays() {
    let (p, frames, _dir) = play_ts(HwTest {
        wrong_device: true,
        every_codec: true,
    });
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "the clip plays"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    let stats = p.stats();
    assert!(!stats.hw_decode, "{stats:?}");
    assert_eq!(stats.video_codec, "mpeg2video", "{stats:?}");
    assert!(
        stats.hw_note.contains("software"),
        "the fall-back is reported: {stats:?}"
    );
    p.stop();
}

// New: the same clip on the platform's own decoder. Where this computer has a working one, it decodes (and the
// frames arrive); where it doesn't, or its chip can't take this MPEG-2, it plays in software and says so. Neither
// fails; the test says which it was.
#[test]
fn the_platforms_hardware_decoder_decodes_mpeg2_when_there_is_one() {
    let have = wmp_media::hardware_decoding_available();
    let (p, frames, _dir) = play_ts(HwTest {
        wrong_device: false,
        every_codec: true,
    });
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "the clip plays"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    let stats = p.stats();
    assert!(stats.frames_decoded > 0, "{stats:?}");
    if stats.hw_decode {
        assert!(have, "hardware decoded without a device? {stats:?}");
        assert!(stats.hw_note.is_empty(), "{stats:?}");
        println!("hardware decoding: real hardware decoded MPEG-2");
    } else {
        assert!(
            stats.hw_note.contains("software"),
            "software decoding says why: {stats:?}"
        );
        println!(
            "hardware decoding: no working hardware MPEG-2 decoder here (device present: {have}); software played it"
        );
    }
    p.stop();
}

/// An H.264 transport stream, made with the libopenh264 encoder; `None` where this FFmpeg lacks it.
fn play_h264(hw_test: HwTest) -> Option<(Player, Arc<AtomicUsize>, tempfile::TempDir)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip264.ts");
    if !make_h264_ts(&path, 3) {
        println!("skipped: this FFmpeg has no H.264 encoder to make a clip with");
        return None;
    }
    Some(play_file(path, dir, hw_test))
}

// New: H.264, the codec graphics hardware is really for. Where this computer has a working decoder it decodes
// (real hardware); where it doesn't, or the chip can't take the clip, it plays in software and says so.
#[test]
fn the_platforms_hardware_decoder_decodes_h264_when_there_is_one() {
    let Some((p, frames, _dir)) = play_h264(HwTest::default()) else {
        return;
    };
    let have = wmp_media::hardware_decoding_available();
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "the clip plays"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    let stats = p.stats();
    assert_eq!(stats.video_codec, "h264", "{stats:?}");
    assert!(stats.frames_decoded > 0, "{stats:?}");
    if stats.hw_decode {
        assert!(have, "hardware decoded without a device? {stats:?}");
        println!("hardware decoding: real hardware decoded H.264");
    } else {
        assert!(
            stats.hw_note.contains("software") || !have,
            "software decoding says why: {stats:?}"
        );
        println!(
            "hardware decoding: no working H.264 hardware decoder here (device present: {have})"
        );
    }
    p.stop();
}

// New: a hardware device that can't be created, on H.264: playback goes on in software and the stats say why.
#[test]
fn a_failed_hardware_device_falls_back_to_software_on_h264() {
    let Some((p, frames, _dir)) = play_h264(HwTest {
        wrong_device: true,
        every_codec: true,
    }) else {
        return;
    };
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "the clip plays"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    let stats = p.stats();
    assert!(!stats.hw_decode, "{stats:?}");
    assert_eq!(stats.video_codec, "h264", "{stats:?}");
    assert!(stats.hw_note.contains("software"), "{stats:?}");
    p.stop();
}
