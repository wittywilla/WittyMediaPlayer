//! A film given to a player that isn't this crate's, as a television has: coded samples in, a clock out.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use wmp_media::renderer::{Film, Given, Heard, Hears, Picture, Renderer, Sample, Sound, Track};
use wmp_media::{MediaSource, NullSink, OpenOptions, Pixels, Player, Status};

#[derive(Debug, Default)]
struct State {
    at: f64,
    /// Until when it has each track, and whether that was all.
    until: [f64; 2],
    over: [bool; 2],
    playing: bool,
    moving: bool,
    /// The times of the pictures it was given since the last seek.
    pictures: Vec<f64>,
    seeks: Vec<f64>,
    volume: f64,
}

struct Shown {
    state: Arc<Mutex<State>>,
    closed: Arc<AtomicBool>,
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shown")
    }
}

impl Film for Shown {
    fn place(&self, _: [f32; 4]) {}
    fn give(&self, track: Track, sample: Sample<'_>) -> Given {
        let mut state = self.state.lock().unwrap();
        let of = usize::from(track == Track::Sound);
        if state.until[of] > state.at + 1.0 {
            return Given::Full;
        }
        assert!(!sample.data.is_empty());
        state.until[of] = state.until[of].max(sample.shown + sample.length);
        if of == 0 {
            assert!(
                !state.pictures.is_empty() || sample.key,
                "the first picture stands by itself"
            );
            state.pictures.push(sample.shown);
        }
        Given::Taken
    }
    fn end(&self, track: Track) {
        self.state.lock().unwrap().over[usize::from(track == Track::Sound)] = true;
    }
    fn seek(&self, sec: f64) {
        let mut state = self.state.lock().unwrap();
        (state.at, state.until, state.over, state.moving) = (sec, [0.0; 2], [false; 2], false);
        state.pictures.clear();
        state.seeks.push(sec);
    }
    fn pause(&self, paused: bool) {
        self.state.lock().unwrap().playing = !paused;
    }
    fn speed(&self, _: f64) {}
    fn volume(&self, volume: f64) {
        self.state.lock().unwrap().volume = volume;
    }
    fn position(&self) -> f64 {
        self.state.lock().unwrap().at
    }
    fn counts(&self) -> Option<(i64, i64)> {
        None
    }
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

#[derive(Debug, Default)]
struct Television {
    opened: AtomicUsize,
    state: Arc<Mutex<State>>,
    closed: Mutex<Vec<Arc<AtomicBool>>>,
    sounds: Mutex<Vec<Option<Sound>>>,
}

impl Renderer for Television {
    fn takes_picture(&self, _: &Picture) -> bool {
        true
    }
    fn takes_sound(&self, sound: &Sound) -> bool {
        sound.codec == "aac"
    }
    fn open(
        &self,
        picture: &Picture,
        sound: Option<&Sound>,
        hears: Hears,
    ) -> Result<Arc<dyn Film>, String> {
        assert!(picture.width > 0 && picture.height > 0);
        self.opened.fetch_add(1, Ordering::AcqRel);
        self.sounds.lock().unwrap().push(sound.cloned());
        let closed = Arc::new(AtomicBool::new(false));
        self.closed.lock().unwrap().push(closed.clone());
        *self.state.lock().unwrap() = State::default();
        let (state, over) = (self.state.clone(), closed.clone());
        std::thread::spawn(move || {
            hears(Heard::Ready);
            let mut last = Instant::now();
            // Five times as fast as a film, so the tests aren't as long as one.
            while !over.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
                let passed = last.elapsed().as_secs_f64() * 5.0;
                last = Instant::now();
                let says = {
                    let mut state = state.lock().unwrap();
                    let all = state.over == [true; 2];
                    let has = state.until[0].min(state.until[1]);
                    if state.playing && (all || has > state.at + passed) {
                        state.at += passed;
                        let first = !std::mem::replace(&mut state.moving, true);
                        if all && state.at >= state.until[0].max(state.until[1]) {
                            state.playing = false;
                            Some(Heard::Ended)
                        } else {
                            first.then_some(Heard::Moving)
                        }
                    } else {
                        None
                    }
                };
                says.into_iter().for_each(|says| hears(says));
            }
        });
        Ok(Arc::new(Shown {
            state: self.state.clone(),
            closed,
        }))
    }
}

fn open(television: &Arc<Television>, seconds: u32, start_sec: f64) -> (Player, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mkv");
    make_clip(&clip, seconds);
    let player = Player::new(NullSink::new());
    let renderer: Arc<dyn Renderer> = television.clone();
    player.open_with(
        MediaSource::File(clip),
        OpenOptions {
            renderer: Some(renderer),
            start_sec,
            ..Default::default()
        },
    );
    (player, dir)
}

#[test]
fn a_film_is_played_by_the_televisions_own_player() {
    let television = Arc::new(Television::default());
    let (player, _dir) = open(&television, 5, 0.0);
    assert!(
        wait_until(|| player.position() > 1.0),
        "it is at {}",
        player.position()
    );
    let frame = player
        .latest_frame()
        .expect("a frame that stands for the film");
    assert!(matches!(frame.pixels, Pixels::Elsewhere(_)));
    assert!(player.stats().hw_decode);

    player.set_volume(0.25);
    assert_eq!(television.state.lock().unwrap().volume, 0.25);
    player.set_paused(true);
    let at = player.position();
    settle();
    assert!((player.position() - at).abs() < 0.05, "paused, it stays");
    player.set_paused(false);

    assert!(
        wait_until(|| player.status() == Status::Ended),
        "{:?} at {}",
        player.status(),
        player.position()
    );
    assert_eq!(television.opened.load(Ordering::Acquire), 1);
    let given = television.state.lock().unwrap().pictures.len();
    assert!(
        given >= 100,
        "all pictures of five seconds were given: {given}"
    );
    // This clip's sound isn't one the television has a decoder for.
    let sounds = television.sounds.lock().unwrap().clone();
    assert!(
        sounds[0]
            .as_ref()
            .is_some_and(|sound| sound.codec == "pcm_s16le" && sound.rate > 0),
        "{sounds:?}"
    );
    drop(player);
    assert!(
        television.closed.lock().unwrap()[0].load(Ordering::Acquire),
        "it is closed with the player"
    );
}

#[test]
fn a_seek_gives_it_the_pictures_from_there() {
    let television = Arc::new(Television::default());
    let (player, _dir) = open(&television, 10, 4.0);
    assert!(
        wait_until(|| player.position() > 4.2),
        "it starts where it was asked to: {}",
        player.position()
    );
    assert_eq!(television.state.lock().unwrap().seeks.first(), Some(&4.0));

    player.seek(8.0);
    assert!(
        wait_until(|| player.position() > 8.3),
        "it goes on from there: {}",
        player.position()
    );
    let state = television.state.lock().unwrap();
    assert_eq!(state.seeks.last(), Some(&8.0));
    assert!(
        state
            .pictures
            .first()
            .is_some_and(|first| *first > 2.0 && *first <= 8.1),
        "{:?}",
        state.pictures.first()
    );
    assert_eq!(
        television.opened.load(Ordering::Acquire),
        1,
        "the same film goes on"
    );
}
