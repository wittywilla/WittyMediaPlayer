//! Hardware decoding: asking for it where it can't be had still plays, in software, and the player says which it
//! used. Every test runs on the null sink: no audio device is opened and nothing is heard.
//!
//! What these can't reach: a picture the graphics hardware is worth using for (H.264, HEVC and the like) needs a
//! sample of one, and the test media here is made with the encoders the player's own FFmpeg has, which don't include
//! those. So the clip below is MPEG-4, which is always decoded in software ([`wmp_media`] only offers newer codecs to
//! the hardware); the fall-back after a hardware decoder that won't start is the same software path.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::{Event, MediaSource, NullSink, OpenOptions, Player, Status};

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
