//! A disc's stream through the built-in player: bytes from extents (two of a file, then a stretch that won't read),
//! with the time kept on the title's segments and the bad blocks counted by the reader. Muted, on the null sink.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_core::extent_reader::{Extent, ExtentReader};
use wmp_media::{Event, MediaSource, NullSink, OpenOptions, Player, TimeSegment, Timeline};

// Was: wmp-media/tests/vlc.rs:vlc_plays_a_disc_stream_from_extents (the same stream, now on the built-in engine)
#[test]
fn a_disc_stream_from_extents_plays_on_the_titles_time_and_counts_bad_blocks() {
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
    let reader = ExtentReader::new(vec![ts], extents);
    let bad = reader.bad_handle();
    let p = Player::new(NullSink::new());
    p.set_volume(0.0);
    let frames = Arc::new(AtomicUsize::new(0));
    let f = frames.clone();
    p.set_event_handler(move |ev| {
        if ev == Event::Frame {
            f.fetch_add(1, Ordering::Relaxed);
        }
    });
    p.open_with(
        MediaSource::Stream {
            io: Box::new(reader),
            name: "title.m2ts".into(),
        },
        OpenOptions {
            hardware: false,
            start_sec: 101.0,
            timeline: Timeline::new(vec![TimeSegment {
                start_sec: 100.0,
                duration_sec: 6.0,
                base_pts: -1,
            }]),
            ..OpenOptions::default()
        },
    );
    assert!(
        wait_until(|| frames.load(Ordering::Relaxed) > 5),
        "pictures arrive"
    );
    assert!(
        p.position() >= 101.0,
        "the time is on the title's timeline: {}",
        p.position()
    );
    p.seek(100.5);
    assert!(
        wait_until(|| (p.position() - 100.5).abs() < 0.8),
        "a seek is a disc time: {}",
        p.position()
    );
    assert!(
        wait_until(|| bad.load(Ordering::Relaxed) > 0),
        "the stretch that won't read is counted"
    );
    p.stop();
}
