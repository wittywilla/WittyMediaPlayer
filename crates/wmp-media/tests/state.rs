//! The player's state for a window, and its speed. Every test runs on the null sink: nothing is ever heard.
//!
//! Time here is the test's own: the sink follows a [`ManualClock`](wmp_media::ManualClock) that moves only when
//! the test moves it (see `common::run`), so "two seconds of play", "a pause of ten seconds" and "twice the speed"
//! are exact however busy the computer is. What takes real time (decoding) is waited for by what it does, never by
//! how long it takes. The same things against the real clock are in `strict_timing.rs`.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::{AudioOutput, Clock, Event, ManualClock, MediaSource, Player, Status};

/// A player on a sink with a clock of its own.
struct Rig {
    p: Player,
    out: Arc<AudioOutput>,
    clock: Arc<ManualClock>,
    ended: Arc<AtomicUsize>,
}

impl Rig {
    fn new() -> Rig {
        let (out, clock) = manual_sink();
        let p = Player::new(out.clone());
        let ended = Arc::new(AtomicUsize::new(0));
        let e = ended.clone();
        p.set_event_handler(move |ev| {
            if ev == Event::Ended {
                e.fetch_add(1, Ordering::Relaxed);
            }
        });
        Rig {
            p,
            out,
            clock,
            ended,
        }
    }

    /// Lets `secs` of time pass.
    fn run(&self, secs: f64) {
        run(&self.p, &self.out, &self.clock, secs);
    }

    /// Seeks, and waits until the player is there. A seek is carried out on the player's own thread, so time
    /// moved on before that would pass in the place it is leaving.
    #[track_caller]
    fn seek(&self, to: f64) {
        self.p.seek(to);
        assert!(
            wait_until(|| (self.p.state().position - to).abs() < 0.05),
            "never got to {to}: at {}",
            self.p.state().position
        );
    }

    fn ended(&self) -> usize {
        self.ended.load(Ordering::Relaxed)
    }
}

fn clip(dir: &tempfile::TempDir, seconds: u32) -> std::path::PathBuf {
    let path = dir.path().join("clip.mkv");
    make_clip(&path, seconds);
    path
}

#[test]
fn state_reflects_open_pause_seek_and_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let r = Rig::new();
    let p = &r.p;
    let idle = p.state();
    assert_eq!(idle.status, Status::Idle);
    assert!(!idle.paused && !idle.stalled && idle.error.is_none());
    assert_eq!((idle.speed, idle.volume), (1.0, 1.0));
    assert!(idle.audio_tracks.is_empty() && idle.chapters.is_empty());

    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| p.state().status == Status::Playing));
    r.run(0.5);
    // The picture follows the clock: never ahead of it, and at most a few frames behind.
    assert!(wait_until(|| p.state().position >= 0.4));
    let s = p.state();
    assert!(s.position <= 0.5 + 1e-3, "{}", s.position);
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
    // Paused, the time that passes is nothing to it: ten seconds, and the position is where it was.
    settle();
    let at = p.state().position;
    r.run(10.0);
    assert_eq!(p.state().position, at);
    p.set_paused(false);
    assert!(wait_until(|| p.state().status == Status::Playing));

    r.seek(3.0);
    r.run(0.25);
    assert!(wait_until(|| p.state().position >= 3.1));
    let at = p.state().position;
    assert!(at <= 3.3, "{at}");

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
    let r = Rig::new();
    let p = &r.p;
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
    let r = Rig::new();
    let p = &r.p;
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
    // A clip of 4 s of media at a speed: it does not end in the time before it is due, it does in the time after,
    // and how much sound was played is counted. All in the clock's time, which is the test's.
    let play = |speed: f64| {
        let r = Rig::new();
        r.p.set_speed(speed);
        assert_eq!(r.p.state().speed, speed);
        r.p.open(MediaSource::File(path.clone()));
        assert!(wait_until(|| r.p.state().status == Status::Playing));
        let due = 4.0 / speed;
        r.run(due - 0.3);
        assert_eq!(
            r.ended(),
            0,
            "ended before {due:.1} s of the clock at {speed}x"
        );
        assert_ne!(r.p.state().status, Status::Ended);
        r.run(0.6);
        assert!(
            wait_until(|| r.ended() == 1),
            "not ended {:.1} s after the time it was due at {speed}x",
            0.3
        );
        assert_eq!(r.p.state().status, Status::Ended);
        assert!((r.clock.now().as_secs_f64() - (due + 0.3)).abs() < 1e-6);
        r.p.stats().audio_frames
    };
    let normal = play(1.0);
    assert!(
        (180_000..200_000).contains(&normal),
        "{normal} audio frames for 4 s at 1x"
    );
    // Half the sound is played in half the time: the pitch is kept, not the length.
    let fast = play(2.0);
    assert!(
        (80_000..130_000).contains(&fast),
        "{fast} audio frames for 4 s at 2x"
    );
}

#[test]
fn the_position_follows_the_speed_when_it_changes_during_play() {
    let dir = tempfile::tempdir().unwrap();
    let r = Rig::new();
    let p = &r.p;
    p.open(MediaSource::File(clip(&dir, 16)));
    assert!(wait_until(|| p.state().status == Status::Playing));
    // How fast the media goes by in two seconds of the clock, once things have settled after a seek: the
    // sound's own time, which the picture follows (so it is never more than a few frames from it).
    let rate = || {
        r.seek(0.5);
        r.run(1.2);
        let at = r.out.position_sec();
        r.run(2.0);
        let now = r.out.position_sec();
        assert!(
            wait_until(|| (p.position() - now).abs() < 0.2),
            "the picture is at {}, the sound at {now}",
            p.position()
        );
        (now - at) / 2.0
    };
    let normal = rate();
    assert!((normal - 1.0).abs() < 0.05, "{normal}x at 1x");
    p.set_speed(2.0);
    assert_eq!(p.state().speed, 2.0);
    let fast = rate();
    assert!((fast - 2.0).abs() < 0.1, "{fast}x at 2x");
    p.set_speed(0.5);
    let slow = rate();
    assert!((slow - 0.5).abs() < 0.03, "{slow}x at 0.5x");
    // Out of range is moved to the nearest speed.
    p.set_speed(100.0);
    assert_eq!(p.state().speed, wmp_media::MAX_SPEED);
    p.set_speed(0.0);
    assert_eq!(p.state().speed, wmp_media::MIN_SPEED);
}

#[test]
fn an_idle_player_bumps_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = Rig::new();
    let p = &r.p;
    let c = p.changed();
    r.clock.advance(std::time::Duration::from_secs(60));
    settle();
    assert_eq!(p.changed(), c, "nothing is open");

    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| p.state().status == Status::Playing));
    r.run(0.5);
    p.set_paused(true);
    assert!(wait_until(|| p.state().status == Status::Paused));
    settle();
    let c = p.changed();
    r.clock.advance(std::time::Duration::from_secs(60));
    settle();
    assert_eq!(p.changed(), c, "paused for a minute");

    // The end is as quiet as a pause.
    p.set_paused(false);
    r.seek(4.0);
    r.run(1.5);
    assert!(wait_until(|| r.ended() == 1));
    settle();
    let c = p.changed();
    r.clock.advance(std::time::Duration::from_secs(60));
    settle();
    assert_eq!(p.changed(), c, "ended for a minute");
}

#[test]
fn the_waker_follows_every_bump() {
    let dir = tempfile::tempdir().unwrap();
    let r = Rig::new();
    let p = &r.p;
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    p.set_waker(move || {
        w.fetch_add(1, Ordering::Relaxed);
    });
    p.open(MediaSource::File(clip(&dir, 5)));
    assert!(wait_until(|| p.state().status == Status::Playing));
    r.run(0.5);
    p.set_paused(true);
    assert!(wait_until(|| p.state().status == Status::Paused));
    assert!(wait_until(
        || woken.load(Ordering::Relaxed) as u64 == p.changed()
    ));

    let n = woken.load(Ordering::Relaxed);
    p.set_paused(false);
    assert!(woken.load(Ordering::Relaxed) > n, "resuming");
    let n = woken.load(Ordering::Relaxed);
    p.set_paused(true);
    assert!(woken.load(Ordering::Relaxed) > n, "pausing");
    // Asking for what already is changes nothing.
    assert!(wait_until(
        || woken.load(Ordering::Relaxed) as u64 == p.changed()
    ));
    settle();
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
    let r = Rig::new();
    let p = &r.p;
    p.open(MediaSource::File(clip(&dir, 8)));
    assert!(wait_until(|| p.state().status == Status::Playing));
    r.run(0.5);
    let first = p.changed();
    // Five seconds of the clock in 50 ms steps. The ticker looks once every 250 ms of it, so a bump (the
    // position moves in every step) can come four times a second at most, however the steps fall: that is exact.
    // It also has to come at all: the ticker is a thread, and it may be a step late, but not many.
    for _ in 0..100 {
        r.run(0.05);
        let s = p.state();
        assert!(!s.stalled, "stalled at {:.2} s", s.position);
    }
    settle();
    let bumps = p.changed() - first;
    assert!((4..=22).contains(&bumps), "{bumps} bumps in 5 s");
    assert!(wait_until(|| p.state().position > 5.0));
}

/// Sound of this many seconds in a file of its own.
fn song(dir: &tempfile::TempDir, name: &str, seconds: usize) -> std::path::PathBuf {
    let pcm = cd_tone(seconds * 75);
    let mut wav = Vec::with_capacity(44 + pcm.len());
    let size = pcm.len() as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(size + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&[1, 0, 2, 0]);
    wav.extend_from_slice(&44_100u32.to_le_bytes());
    wav.extend_from_slice(&176_400u32.to_le_bytes());
    wav.extend_from_slice(&[4, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    wav.extend_from_slice(&pcm);
    let path = dir.path().join(name);
    std::fs::write(&path, wav).unwrap();
    path
}

#[test]
fn music_goes_on_into_the_next_song_without_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (song(&dir, "1.wav", 2), song(&dir, "2.wav", 3));
    let r = Rig::new();
    let went: Arc<std::sync::Mutex<Vec<std::path::PathBuf>>> = Arc::default();
    let (w, e) = (went.clone(), r.ended.clone());
    r.p.set_event_handler(move |ev| match ev {
        Event::Next(path) => w.lock().unwrap().push(path),
        Event::Ended => {
            e.fetch_add(1, Ordering::Relaxed);
        }
        _ => {}
    });
    r.p.set_next(Some(second.clone()));
    r.p.open(MediaSource::File(first));
    assert!(wait_until(|| r.p.state().status == Status::Playing));
    r.run(1.5);
    assert!(went.lock().unwrap().is_empty(), "the first still plays");
    // Two seconds of the first and one of the second: no time was lost between them.
    r.run(1.5);
    assert!(wait_until(|| went.lock().unwrap().len() == 1));
    assert_eq!(went.lock().unwrap()[0], second);
    assert_eq!(r.ended(), 0);
    let s = r.p.state();
    assert!((s.duration - 3.0).abs() < 0.1, "{}", s.duration);
    assert!((s.position - 1.0).abs() < 0.1, "{}", s.position);
    // Nothing is said to come after it, so it ends.
    r.p.set_next(None);
    r.run(2.5);
    assert!(wait_until(|| r.ended() == 1));
}

#[test]
fn a_song_that_was_next_and_is_not_any_more_is_not_played() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (song(&dir, "1.wav", 2), song(&dir, "2.wav", 2));
    let r = Rig::new();
    r.p.set_next(Some(second));
    r.p.open(MediaSource::File(first));
    assert!(wait_until(|| r.p.state().status == Status::Playing));
    r.p.set_next(None);
    r.run(2.5);
    assert!(wait_until(|| r.ended() == 1));
}

#[test]
fn the_time_of_sound_at_another_rate_does_not_run_fast() {
    let dir = tempfile::tempdir().unwrap();
    // 44.1 kHz into an output at 48 kHz.
    let first = song(&dir, "1.wav", 4);
    let r = Rig::new();
    r.p.open(MediaSource::File(first));
    assert!(wait_until(|| r.p.state().status == Status::Playing));
    r.run(1.5);
    let s = r.p.state();
    assert!((s.position - 1.5).abs() < 0.05, "{}", s.position);
}
