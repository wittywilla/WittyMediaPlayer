//! Real time, strictly: a clip plays as long as it is long, at any speed, and the window is told four times a
//! second. These are the few tests that need the clock of the system, and they are strict: a 5 s clip that takes
//! 16 s (as one once did on Windows) is a failure here, not a slow computer.
//!
//! Everything else about time is checked exactly, without waiting, against a clock the test moves (state.rs).
//! These only run with `WMP_STRICT_TIMING=1`, one at a time on a machine with nothing else to do
//! (`cargo test -p wmp-media --test strict_timing -- --test-threads=1`, as the last step of every CI job), so a
//! busy parallel suite doesn't make them fail. Without it each says it was skipped. Muted: the null sink.

mod common;

use common::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wmp_media::{Event, MediaSource, NullSink, Player, Status};

fn strict() -> bool {
    std::env::var_os("WMP_STRICT_TIMING").is_some_and(|v| v == "1")
}

/// Ends the test where it is when the strict tests are not asked for.
macro_rules! only_when_strict {
    () => {
        if !strict() {
            eprintln!("skipped: set WMP_STRICT_TIMING=1 (and run one test at a time) for the strict timing tests");
            return;
        }
    };
}

/// A player on the real clock that notes the moment it ends.
fn player() -> (Player, Arc<Mutex<Option<Instant>>>) {
    let p = Player::new(NullSink::new());
    let ended = Arc::new(Mutex::new(None));
    let e = ended.clone();
    p.set_event_handler(move |ev| {
        if ev == Event::Ended {
            *e.lock().unwrap() = Some(Instant::now());
        }
    });
    (p, ended)
}

/// Seconds from open to the end of a clip of `seconds` at `speed`.
fn takes(seconds: u32, speed: f64) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_clip(&path, seconds);
    let (p, ended) = player();
    p.set_speed(speed);
    let started = Instant::now();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| ended.lock().unwrap().is_some()));
    assert_eq!(p.state().status, Status::Ended);
    let at = ended.lock().unwrap().unwrap();
    at.duration_since(started).as_secs_f64()
}

#[test]
fn a_five_second_clip_takes_five_seconds() {
    only_when_strict!();
    let took = takes(5, 1.0);
    assert!((4.9..5.3).contains(&took), "5 s at 1x took {took:.2} s");
}

#[test]
fn at_twice_the_speed_it_takes_half_as_long() {
    only_when_strict!();
    let took = takes(5, 2.0);
    assert!((2.4..2.7).contains(&took), "5 s at 2x took {took:.2} s");
}

#[test]
fn at_half_the_speed_it_takes_twice_as_long() {
    only_when_strict!();
    let took = takes(3, 0.5);
    assert!((5.9..6.3).contains(&took), "3 s at 0.5x took {took:.2} s");
}

#[test]
fn the_window_is_told_four_times_a_second_and_never_stalls() {
    only_when_strict!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_clip(&path, 8);
    let (p, _) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| p.position() > 0.5));
    let (first, started) = (p.changed(), Instant::now());
    while started.elapsed() < Duration::from_secs(4) {
        assert!(!p.state().stalled, "stalled at {:.2} s", p.position());
        std::thread::sleep(Duration::from_millis(20));
    }
    // The count and the time are read together, against the same monotonic clock.
    let (bumps, secs) = (p.changed() - first, started.elapsed().as_secs_f64());
    let want = secs * 4.0;
    assert!(
        (want - 2.0..=want + 1.0).contains(&(bumps as f64)),
        "{bumps} updates in {secs:.2} s, four a second is {want:.1}"
    );
}

#[test]
fn the_position_keeps_up_with_the_clock() {
    only_when_strict!();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mkv");
    make_clip(&path, 8);
    let (p, _) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| p.position() > 0.5));
    let (at, started) = (p.position(), Instant::now());
    std::thread::sleep(Duration::from_secs(3));
    let (moved, secs) = (p.position() - at, started.elapsed().as_secs_f64());
    assert!(
        (moved - secs).abs() < 0.15,
        "the position moved {moved:.2} s in {secs:.2} s"
    );
}
