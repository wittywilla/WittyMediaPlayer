//! The player's state for a window, and its speed. Every test runs on the null sink: nothing is ever heard.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use wmp_media::{Event, MediaSource, NullSink, Player, Status};

fn player() -> (Player, Arc<AtomicUsize>) {
    let p = Player::new(NullSink::new());
    let ended = Arc::new(AtomicUsize::new(0));
    let e = ended.clone();
    p.set_event_handler(move |ev| {
        if ev == Event::Ended {
            e.fetch_add(1, Ordering::Relaxed);
        }
    });
    (p, ended)
}

fn clip(dir: &tempfile::TempDir, seconds: u32) -> std::path::PathBuf {
    let path = dir.path().join("clip.mkv");
    make_clip(&path, seconds);
    path
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn state_reflects_open_pause_seek_and_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = player();
    let idle = p.state();
    assert_eq!(idle.status, Status::Idle);
    assert!(!idle.paused && !idle.stalled && idle.error.is_none());
    assert_eq!((idle.speed, idle.volume), (1.0, 1.0));
    assert!(idle.audio_tracks.is_empty() && idle.chapters.is_empty());

    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| {
        let s = p.state();
        s.status == Status::Playing && s.position > 0.2
    }));
    let s = p.state();
    assert!((s.duration - 5.0).abs() < 0.2, "{}", s.duration);
    assert_eq!(s.title, "A Test Clip");
    assert!(!s.is_audio_only && s.error.is_none() && !s.paused);
    assert_eq!(s.audio_tracks.len(), 2);
    assert_eq!(s.subtitle_tracks.len(), 1);
    assert!(s.chapters.is_empty());
    // The file is read ahead of the picture, but never past its end.
    assert!(wait_until(|| p.state().buffered > 0.5));
    let s = p.state();
    assert!(s.buffered <= s.duration - s.position + 1e-6, "{s:?}");

    p.set_volume(0.5);
    assert_eq!(p.state().volume, 0.5);

    p.set_paused(true);
    let s = p.state();
    assert!(s.paused && s.status == Status::Paused);
    sleep(300);
    let at = p.state().position;
    sleep(300);
    assert!((p.state().position - at).abs() < 0.02);
    p.set_paused(false);
    assert!(wait_until(|| p.state().status == Status::Playing));

    p.seek(3.0);
    assert!(wait_until(|| p.state().position >= 3.0), "{}", p.position());

    let other = s.audio_tracks[1].index;
    p.set_audio_track(other);
    assert!(wait_until(|| p.state().current_audio_track == other));
    let sub = s.subtitle_tracks[0].index;
    p.set_subtitle_track(sub, false);
    assert!(wait_until(|| p.state().current_subtitle_track == sub));

    p.stop();
    assert_eq!(p.state().status, Status::Idle);
}

#[test]
fn state_says_why_it_failed() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = player();
    p.open(MediaSource::File(dir.path().join("nothing.mkv")));
    assert!(wait_until(|| matches!(p.state().status, Status::Failed(_))));
    let s = p.state();
    assert!(s.error.is_some_and(|m| !m.is_empty()));
    assert!(!s.stalled);
}

#[test]
fn chapters_come_from_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chapters.mkv");
    make_clip_with_chapters(
        &path,
        4,
        &[(0.0, 1.5, "One"), (1.5, 3.0, "Two"), (3.0, 4.0, "Three")],
    );
    let (p, _) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| !p.state().chapters.is_empty()));
    let ch = p.state().chapters;
    assert_eq!(ch.len(), 3, "{ch:?}");
    let titles: Vec<&str> = ch.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two", "Three"]);
    for (c, (start, end)) in ch.iter().zip([(0.0, 1.5), (1.5, 3.0), (3.0, 4.0)]) {
        assert!((c.start - start).abs() < 0.02, "{c:?}");
        assert!((c.end - end).abs() < 0.02, "{c:?}");
    }
}

#[test]
fn double_speed_ends_a_clip_in_half_the_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = clip(&dir, 4);
    // How long the clip takes at a speed, from open to its end, and how much sound was played.
    let play = |speed: f64| {
        let (p, ended) = player();
        let started = Instant::now();
        p.set_speed(speed);
        assert_eq!(p.state().speed, speed);
        p.open(MediaSource::File(path.clone()));
        assert!(wait_until(|| ended.load(Ordering::Relaxed) == 1));
        assert_eq!(p.state().status, Status::Ended);
        (started.elapsed().as_secs_f64(), p.stats().audio_frames)
    };
    // Real time on a busy computer can be slow, so the fast run is judged against a normal run beside it, and gets
    // five tries. What was played is exact either way.
    let mut seen = Vec::new();
    for _ in 0..5 {
        let (normal, normal_frames) = play(1.0);
        let (fast, frames) = play(2.0);
        assert!(
            (180_000..200_000).contains(&normal_frames),
            "{normal_frames} audio frames for 4 s at 1x"
        );
        // Half the sound is played in half the time: the pitch is kept, not the length.
        assert!(
            (80_000..130_000).contains(&frames),
            "{frames} audio frames for 4 s at 2x (took {fast:.2} s)"
        );
        if fast < normal * 0.75 && fast > normal * 0.3 {
            return;
        }
        seen.push((normal, fast));
    }
    panic!("a 4 s clip at 1x and at 2x took {seen:.2?} s");
}

#[test]
fn the_position_follows_the_speed_when_it_changes_during_play() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = player();
    p.open(MediaSource::File(clip(&dir, 12)));
    assert!(wait_until(|| p.position() > 0.5));
    // How fast the position moves, once things have settled. A busy computer can be late for a moment and catch
    // up, so a measure outside the bounds gets two more tries.
    let rate_within = |lo: f64, hi: f64| {
        p.seek(0.5);
        sleep(1200);
        let mut last = 0.0;
        for _ in 0..3 {
            let (a, t) = (p.position(), Instant::now());
            sleep(800);
            last = (p.position() - a) / t.elapsed().as_secs_f64();
            if (lo..hi).contains(&last) {
                return;
            }
        }
        panic!("the position moved at {last:.2}x, not between {lo} and {hi}");
    };
    rate_within(0.7, 1.3);
    p.set_speed(2.0);
    assert_eq!(p.state().speed, 2.0);
    rate_within(1.5, 2.6);
    p.set_speed(0.5);
    rate_within(0.3, 0.75);
    // Out of range is moved to the nearest speed.
    p.set_speed(100.0);
    assert_eq!(p.state().speed, wmp_media::MAX_SPEED);
    p.set_speed(0.0);
    assert_eq!(p.state().speed, wmp_media::MIN_SPEED);
}

#[test]
fn an_idle_player_bumps_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (p, ended) = player();
    let c = p.changed();
    sleep(500);
    assert_eq!(p.changed(), c, "nothing is open");

    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| p.position() > 0.3));
    p.set_paused(true);
    assert!(wait_until(|| p.state().status == Status::Paused));
    sleep(700);
    let c = p.changed();
    sleep(1000);
    assert_eq!(p.changed(), c, "paused for a second");

    // The end is as quiet as a pause.
    p.set_paused(false);
    p.seek(4.0);
    assert!(wait_until(|| ended.load(Ordering::Relaxed) == 1));
    sleep(700);
    let c = p.changed();
    sleep(1000);
    assert_eq!(p.changed(), c, "ended for a second");
}

#[test]
fn the_waker_follows_every_bump() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = player();
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    p.set_waker(move || {
        w.fetch_add(1, Ordering::Relaxed);
    });
    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| p.position() > 0.3));
    p.set_paused(true);
    assert!(wait_until(|| p.state().status == Status::Paused));
    sleep(700);
    assert_eq!(woken.load(Ordering::Relaxed) as u64, p.changed());

    let n = woken.load(Ordering::Relaxed);
    p.set_paused(false);
    assert!(woken.load(Ordering::Relaxed) > n, "resuming");
    let n = woken.load(Ordering::Relaxed);
    p.set_paused(true);
    assert!(woken.load(Ordering::Relaxed) > n, "pausing");
    // Asking for what already is changes nothing.
    sleep(700);
    let n = woken.load(Ordering::Relaxed);
    p.set_paused(true);
    p.set_volume(1.0);
    p.set_speed(1.0);
    assert_eq!(woken.load(Ordering::Relaxed), n);
    p.set_volume(0.3);
    assert!(woken.load(Ordering::Relaxed) > n);
    let n = woken.load(Ordering::Relaxed);
    p.set_speed(1.5);
    assert!(woken.load(Ordering::Relaxed) > n);
}

#[test]
fn normal_play_never_stalls_and_ticks_slowly() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _) = player();
    p.open(MediaSource::File(clip(&dir, 6)));
    assert!(wait_until(|| p.position() > 0.5));
    let first = p.changed();
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(2500) {
        let s = p.state();
        assert!(!s.stalled, "stalled at {:.2} s", s.position);
        sleep(40);
    }
    let bumps = p.changed() - first;
    // The position moves on four times a second at most, not with every picture (25 a second here).
    assert!((3..=16).contains(&bumps), "{bumps} bumps in 2.5 s");
}
