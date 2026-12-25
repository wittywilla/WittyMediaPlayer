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
        ..HwTest::default()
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
        ..HwTest::default()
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
        ..HwTest::default()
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

/// What a clip of each kind does with hardware decoding asked for: hardware where this machine has a decoder that
/// takes it, software otherwise, never a failure. Says which, so a log shows what really ran.
fn check_codec(
    label: &str,
    codec_name: &str,
    may_use_hw: bool,
    p: Player,
    frames: Arc<AtomicUsize>,
) {
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 3 && p.position() > 0.2),
        "{label}: the clip plays"
    );
    assert!(
        !matches!(p.status(), Status::Failed(_)),
        "{label}: {:?}",
        p.status()
    );
    let stats = p.stats();
    assert_eq!(stats.video_codec, codec_name, "{label}: {stats:?}");
    assert!(stats.frames_decoded > 0, "{label}: {stats:?}");
    if stats.hw_decode {
        assert!(
            may_use_hw,
            "{label}: hardware was offered a codec it can't take: {stats:?}"
        );
        assert!(
            wmp_media::hardware_decoding_available(),
            "{label}: {stats:?}"
        );
        assert!(stats.hw_note.is_empty(), "{label}: {stats:?}");
        println!("hardware decoding: {label}: real hardware decoded it");
    } else {
        println!(
            "hardware decoding: {label}: software decoded it ({})",
            if stats.hw_note.is_empty() {
                "not offered"
            } else {
                &stats.hw_note
            }
        );
    }
    p.stop();
}

// New: FFV1 is software only. Even with the device offered to every codec it is never reported as hardware, and
// the clip plays.
#[test]
fn a_codec_no_hardware_decodes_is_never_offered_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_ffv1_mkv(&path, 3);
    let (p, frames, _dir) = play_file(path, dir, HwTest::default());
    check_codec("FFV1", "ffv1", false, p, frames);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_ffv1_mkv(&path, 3);
    let (p, frames, _dir) = play_file(
        path,
        dir,
        HwTest {
            every_codec: true,
            ..HwTest::default()
        },
    );
    // Offered to it anyway (a test), FFmpeg has no hardware decoder for it: software, and the note says so.
    check_codec("FFV1 forced", "ffv1", false, p, frames);
}

// New: MPEG-2 at this size is standard definition: left to software by default, hardware only when forced.
#[test]
fn small_mpeg2_stays_in_software_by_default() {
    let (p, frames, _dir) = play_ts(HwTest::default());
    check_codec("MPEG-2 default", "mpeg2video", false, p, frames);
}

#[test]
fn mpeg2_on_the_platform_decoder_or_software() {
    let (p, frames, _dir) = play_ts(HwTest {
        every_codec: true,
        ..HwTest::default()
    });
    check_codec("MPEG-2 forced", "mpeg2video", true, p, frames);
}

#[test]
fn h264_on_the_platform_decoder_or_software() {
    let Some((p, frames, _dir)) = play_h264(HwTest::default()) else {
        return;
    };
    check_codec("H.264", "h264", true, p, frames);
}

/// Plays `clip` with the hardware path made to fail after `after` pictures, and checks playback goes on in software
/// with the position only ever moving forward.
fn fails_midway_and_plays_on(
    path: std::path::PathBuf,
    dir: tempfile::TempDir,
    after: u32,
    codec_name: &str,
) {
    let (p, frames, _dir) = play_file(
        path,
        dir,
        HwTest {
            every_codec: true,
            fail_after_frames: Some(after),
            ..HwTest::default()
        },
    );
    let mut last = -1.0f64;
    let mut at_stop = None;
    let ok = wait_until(|| {
        let pos = p.position();
        assert!(
            pos + 1e-9 >= last,
            "the position went back: {last} then {pos}"
        );
        last = pos;
        let note = p.stats().hw_note;
        if at_stop.is_none() && note.contains("stopped") {
            at_stop = Some(frames.load(Ordering::Relaxed));
        }
        at_stop.is_some() && pos > 1.5 && frames.load(Ordering::Relaxed) > at_stop.unwrap() + 10
    });
    let stats = p.stats();
    assert!(
        ok,
        "playback went on after the hardware decoder stopped: {stats:?} at {last}"
    );
    assert!(!matches!(p.status(), Status::Failed(_)), "{:?}", p.status());
    assert!(!stats.hw_decode, "{stats:?}");
    assert!(
        stats.hw_note.contains("the hardware decoder stopped")
            && stats.hw_note.contains("software"),
        "{stats:?}"
    );
    assert_eq!(stats.video_codec, codec_name, "{stats:?}");
    p.stop();
}

// New: the hardware decoder stops delivering partway through a stream: the same stream goes on in software from the
// same place, the position never goes back, and the note says what happened.
#[test]
fn a_hardware_decoder_that_fails_midstream_hands_over_to_software() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.ts");
    make_ts(&path, 4);
    fails_midway_and_plays_on(path, dir, 20, "mpeg2video");
}

// New: and when it fails at the very first picture.
#[test]
fn a_hardware_decoder_that_fails_at_the_first_picture_hands_over_to_software() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.ts");
    make_ts(&path, 4);
    fails_midway_and_plays_on(path, dir, 0, "mpeg2video");
}

// New: on H.264, where there is an encoder.
#[test]
fn a_hardware_h264_decoder_that_fails_midstream_hands_over_to_software() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip264.ts");
    if !make_h264_ts(&path, 4) {
        println!("skipped: this FFmpeg has no H.264 encoder to make a clip with");
        return;
    }
    fails_midway_and_plays_on(path, dir, 30, "h264");
}

// New: the FFmpeg a Linux release is built with has the hardware decoders (VA-API, and NVIDIA's) for the codecs graphics chips take (the
// toolchain links its own libva for it), whether or not this computer has a driver to run them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn the_release_ffmpeg_has_the_vaapi_hardware_decoders() {
    wmp_media::init();
    let have = wmp_media::build_info::hardware_decoders();
    for codec in ["h264", "hevc", "vp9", "av1", "mpeg2video", "vc1"] {
        assert!(
            have.iter().any(|n| n == codec),
            "no hardware decoder for {codec} in this FFmpeg; it has them for: {have:?}"
        );
    }
}

/// Every picture of `path` as the player hands it to the window, stepped through one at a time: its time and a
/// checksum of its bytes. Also whether the hardware decoded it at the end, and what the player says of that.
#[cfg(all(unix, not(target_os = "macos")))]
fn every_picture(path: &std::path::Path, hardware: bool) -> (Vec<(u64, u64)>, bool, String) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::{Duration, Instant};
    use wmp_media::Pixels;

    let p = Player::new(NullSink::new());
    p.set_volume(0.0);
    p.set_paused(true);
    p.open_with(
        MediaSource::File(path.into()),
        OpenOptions {
            hardware,
            ..OpenOptions::default()
        },
    );
    let mut all = Vec::new();
    let mut seen = None;
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_secs(3) {
        let Some(frame) = p.latest_frame() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        if seen.as_ref().is_some_and(|s| Arc::ptr_eq(s, &frame)) {
            if p.status() == Status::Ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let (planes, sample) = match &frame.pixels {
            Pixels::Nv12(planes) => (planes, 1),
            Pixels::P010(planes) => (planes, 2),
            other => panic!("{other:?}"),
        };
        let (w, h) = (frame.width as usize, frame.height as usize);
        let mut sum = DefaultHasher::new();
        for (plane, stride, rows, len) in [
            (&planes.y, planes.y_stride, h, w * sample),
            (
                &planes.uv,
                planes.uv_stride,
                h.div_ceil(2),
                w.div_ceil(2) * 2 * sample,
            ),
        ] {
            for row in 0..rows {
                plane[row * stride..][..len].hash(&mut sum);
            }
        }
        all.push((frame.pts.to_bits(), sum.finish()));
        seen = Some(frame);
        since = Instant::now();
        p.step_frame(true);
    }
    let stats = p.stats();
    p.stop();
    (all, stats.hw_decode, stats.hw_note)
}

// For a machine with a graphics card: every picture of every file in the folder `WMP_COMPARE_CLIPS` names, decoded on
// the hardware, has the bytes the software decoder makes. Without the folder there is nothing to do.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn hardware_pictures_match_software_on_the_clips_given() {
    let Some(dir) = std::env::var_os("WMP_COMPARE_CLIPS") else {
        return;
    };
    let mut clips: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    clips.sort();
    let mut wrong = 0;
    for clip in &clips {
        let (soft, _, _) = every_picture(clip, false);
        let (hard, on_chip, note) = every_picture(clip, true);
        let differ = soft.iter().zip(&hard).filter(|(a, b)| a != b).count();
        println!(
            "{}: software {} pictures, hardware {} ({}), {differ} differ",
            clip.file_name().unwrap().to_string_lossy(),
            soft.len(),
            hard.len(),
            if on_chip {
                "on the chip"
            } else if note.is_empty() {
                "not offered to the chip"
            } else {
                &note
            },
        );
        wrong += usize::from(soft.is_empty() || soft.len() != hard.len() || differ > 0);
    }
    assert_eq!(wrong, 0, "of {} clips", clips.len());
}
