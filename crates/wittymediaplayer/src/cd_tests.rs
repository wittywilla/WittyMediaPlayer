//! Tests of the audio CD screen at player level: playing, copying, making an image, looking a disc up, and the
//! reading that feeds a copy. Every disc here is the synthetic one the engine's testing module writes (or a made-up
//! source in this file); nothing plays aloud, nothing touches a drive or the network.
//!
//! Each test names the checklist items it covers (`C<n>`) in a comment above it.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use wmp_core::cd::say;
use wmp_core::keys::Key;
use wmp_engine::cd::{
    self as disc_cd, CdError, CdSource, Info, ReadResult, SECTOR_BYTES, Track, ripsum,
};
use wmp_engine::pages::CD;
use wmp_media::{
    CdRipper, RipEvent, RipJob, RipNotice, RipResult, RipSource, RipTrackJob, TrackTags,
};

use crate::app::Screen;
use crate::cd::{EngineRip, known_from};
use crate::sheets::{Dialog, TextFor};
use crate::tests::{Rig, cd_rig, find, message_of, names, rig};

// ---------------------------------------------------------------- helpers

fn page(w: &Rig) -> CD {
    w.player.cd_page_state().expect("a CD is open")
}

fn has_action(w: &mut Rig, label: &str) -> bool {
    let scene = w.scene();
    find(&scene, label).is_some_and(|n| n.action.is_some())
}

/// Waits until the copy or the image has ended and its last word has been taken in.
fn wait_idle(w: &mut Rig) {
    assert!(
        w.settle(60000, |p| p
            .cd
            .as_ref()
            .is_none_or(|c| !c.busy() && !c.show_overall)),
        "the work ends: {}",
        w.player.cd_status()
    );
}

/// As `wait_idle`, noting the overall percent each time the player looked.
fn wait_idle_noting(w: &mut Rig, seen: &RefCell<Vec<i64>>) {
    let ended = w.settle(60000, |p| {
        if let Some(c) = p.cd.as_ref()
            && c.show_overall
        {
            seen.borrow_mut().push(c.overall);
        }
        p.cd.as_ref().is_none_or(|c| !c.busy() && !c.show_overall)
    });
    assert!(ended, "the work ends: {}", w.player.cd_status());
}

/// Lets the player's threads work for a moment.
fn let_it_work(w: &mut Rig, ms: u64) {
    let _ = w.settle(ms, |_| false);
}

fn set_wav_copy(w: &mut Rig, out: &Path) {
    w.player.cd_set_options(
        "wav",
        "",
        &out.display().to_string(),
        "{track} {title}",
        true,
        0,
    );
}

fn walk(dir: &Path, base: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, base, found);
        } else {
            found.push(
                path.strip_prefix(base)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            );
        }
    }
}

/// Every file under a folder, by its path from there, sorted.
fn files_in(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

fn part_files_in(dir: &Path) -> Vec<String> {
    files_in(dir)
        .into_iter()
        .filter(|f| f.ends_with(".part"))
        .collect()
}

fn dialog_value(w: &mut Rig, text: &str) {
    if let Some(Dialog::Text { value, .. }) = &mut w.player.dialog {
        *value = text.to_string();
    }
}

fn dialog_note(w: &Rig) -> String {
    match &w.player.dialog {
        Some(Dialog::Text { note, .. }) => note.clone(),
        _ => String::new(),
    }
}

/// A real picture: the app's own icon, a PNG the screen can decode.
fn png() -> Vec<u8> {
    crate::app::ICON_PNG.to_vec()
}

/// A made-up disc: these tracks (start, end), numbered from 1, all audio.
fn fake_info(tracks: &[(i64, i64)]) -> Info {
    let mut info = Info::new();
    info.path = "made-up.cue".into();
    info.tracks = tracks
        .iter()
        .enumerate()
        .map(|(i, (start, end))| Track {
            number: i as i32 + 1,
            audio: true,
            pregap: *start,
            start: *start,
            end: *end,
            ..Track::default()
        })
        .collect();
    info
}

/// A source that reads a made-up pattern, except where it is told to fail.
struct Fake {
    info: Info,
    bad: std::ops::Range<i64>,
    /// A failure is the disc being taken out, not a scratch.
    gone: bool,
    exact: bool,
}

impl Fake {
    fn new(tracks: &[(i64, i64)]) -> Fake {
        Fake {
            info: fake_info(tracks),
            bad: 0..0,
            gone: false,
            exact: true,
        }
    }
}

impl CdSource for Fake {
    fn info(&self) -> &Info {
        &self.info
    }

    fn exact(&self) -> bool {
        self.exact
    }

    fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
        let sectors = (p.len() / SECTOR_BYTES) as i64;
        if (0..sectors).any(|i| self.bad.contains(&(lba + i))) {
            let why = if self.gone {
                CdError::DiscGone
            } else {
                CdError::Other("a scratch".into())
            };
            return ReadResult::failed(0, why);
        }
        for (i, b) in p.iter_mut().enumerate() {
            *b = ((lba as usize * SECTOR_BYTES + i) % 251) as u8;
        }
        ReadResult::ok(p.len())
    }
}

/// Everything an `EngineRip` says, until it has nothing more.
fn events_of(mut rip: EngineRip) -> Vec<RipEvent> {
    let stop = AtomicBool::new(false);
    let mut all = Vec::new();
    while let Some(event) = rip.next_event(&stop) {
        all.push(event);
    }
    all
}

/// The order things happened in, leaving out the many progress and sample events.
fn shape(events: &[RipEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            RipEvent::Track(n) => Some(format!("track {n}")),
            RipEvent::Progress { .. } | RipEvent::Pcm(_) | RipEvent::Edges { .. } => None,
            RipEvent::Copies { .. } => Some("copies".to_string()),
            RipEvent::Done { .. } => Some("done".to_string()),
            RipEvent::Error { number, code, .. } => Some(format!("error {number} {code}")),
            RipEvent::Finished => Some("finished".to_string()),
        })
        .collect()
}

fn pcm_bytes(events: &[RipEvent]) -> usize {
    events
        .iter()
        .map(|e| if let RipEvent::Pcm(b) = e { b.len() } else { 0 })
        .sum()
}

fn percents(events: &[RipEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| {
            if let RipEvent::Progress { percent, .. } = e {
                Some(*percent)
            } else {
                None
            }
        })
        .collect()
}

/// Runs the copier on a source and returns what it told the window, up to its end.
fn run_ripper(job: RipJob, source: Box<dyn RipSource>) -> Vec<RipNotice> {
    let (tx, rx) = mpsc::channel();
    let mut ripper = CdRipper::new();
    ripper.start(job, source, move |notice| {
        let _ = tx.send(notice);
    });
    let mut all = Vec::new();
    loop {
        let notice = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the copier ends");
        let end = matches!(notice, RipNotice::Finished { .. });
        all.push(notice);
        if end {
            break;
        }
    }
    ripper.join();
    all
}

fn wav_job(out: &Path, numbers: &[u32]) -> RipJob {
    RipJob {
        tracks: numbers
            .iter()
            .map(|n| RipTrackJob {
                number: *n,
                path: out.join(format!("{n:02}.wav")),
                tags: TrackTags::default(),
            })
            .collect(),
        format: "wav".into(),
        quality: String::new(),
        secure: false,
        offset: 0,
        album: "Made Here".into(),
    }
}

/// A source that answers with these events and then has nothing more.
struct Script(VecDeque<RipEvent>);

impl RipSource for Script {
    fn next_event(&mut self, _: &AtomicBool) -> Option<RipEvent> {
        self.0.pop_front()
    }
}

fn script(out: &Path, numbers: &[u32], events: Vec<RipEvent>) -> Vec<RipNotice> {
    run_ripper(wav_job(out, numbers), Box::new(Script(events.into())))
}

fn some_pcm() -> RipEvent {
    RipEvent::Pcm(vec![0; SECTOR_BYTES * 4])
}

fn done() -> RipEvent {
    RipEvent::Done {
        crc: "00000000".into(),
        verified: false,
        retries: 0,
        unreadable: 0,
        quality: "Read correctly".into(),
    }
}

fn error(number: u32, code: &str, message: &str) -> RipEvent {
    RipEvent::Error {
        number,
        code: code.into(),
        message: message.into(),
    }
}

fn finished_message(notices: &[RipNotice]) -> Option<(bool, String, bool)> {
    notices.iter().find_map(|n| {
        if let RipNotice::Finished {
            stopped,
            message,
            report_path,
        } = n
        {
            Some((*stopped, message.clone(), report_path.is_some()))
        } else {
            None
        }
    })
}

fn finished_tracks(notices: &[RipNotice]) -> Vec<RipResult> {
    notices
        .iter()
        .filter_map(|n| {
            if let RipNotice::TrackFinished(r) = n {
                Some(r.clone())
            } else {
                None
            }
        })
        .collect()
}

fn result(number: u32, ok: bool, unreadable: u32, verified: bool) -> RipResult {
    RipResult {
        number,
        ok,
        unreadable,
        verified,
        error: if ok { String::new() } else { "It broke".into() },
        ..RipResult::default()
    }
}

fn release(artist: &str, title: &str, date: &str, country: &str) -> Value {
    json!({"releaseId": "x", "artist": artist, "title": title, "date": date, "country": country, "tracks": []})
}

/// A stand-in for the updater program: logs how it was called, waits, and answers with one line.
#[cfg(unix)]
fn fake_updater(dir: &Path, log: &Path, delay: &str, answer: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake-updater.sh");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\n{delay}echo '{answer}'\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A window with an updater to ask, and a synthetic CD opened in it.
#[cfg(unix)]
fn cd_rig_with_updater(sectors: &[usize], updater: PathBuf) -> (Rig, tempfile::TempDir) {
    let src = tempfile::tempdir().unwrap();
    let (cue, _) = wmp_engine::cd::testing::cd_image(src.path(), sectors);
    let mut w = rig();
    w.player.updater = Some(updater);
    w.open(&cue.display().to_string());
    assert!(
        w.settle(15000, |p| p.screen() == Screen::Cd),
        "the CD opens: {}",
        message_of(&w)
    );
    (w, src)
}

// ---------------------------------------------------------------- opening

// C2, C57: a disc that was just opened waits to be asked, and plays through the built-in decoder.
#[test]
fn a_disc_waits_to_be_asked_and_plays_through_the_built_in_decoder() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450]);
    let_it_work(&mut w, 300);
    assert!(!w.player.cd_is_playing());
    assert!(
        !w.player.playback().has_media,
        "nothing is open in the player"
    );
    assert_eq!(w.player.cd_current(), Some(0));
    assert_eq!(w.player.cd_status(), say::tracks(2));
    assert!(!w.player.cd.as_ref().unwrap().streaming);
    w.player.cd_play_track(0);
    assert!(
        w.settle(15000, |p| p.playback().position() > 0.2),
        "track one plays"
    );
}

// C13: an image with no music on it is refused in words.
#[test]
fn an_image_with_no_audio_tracks_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("data.bin"), vec![0u8; 100 * 2352]).unwrap();
    std::fs::write(
        dir.path().join("data.cue"),
        "FILE \"data.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let why = disc_cd::open(&dir.path().join("data.cue").display().to_string())
        .err()
        .expect("no music, no disc");
    assert!(why.to_string().contains("only data"), "{why}");
}

// Was: tests/tst_core.cpp:cdScreenKeysAndNames (the names), C35, C160: a disc opened again starts with a clean sheet,
// and nothing typed or found for it is kept for the next.
#[test]
fn opening_a_disc_again_starts_clean_and_remembers_no_names() {
    let (mut w, _src, cue, _pcm) = cd_rig(&[450, 450, 450]);
    let first = w.player.cd.as_ref().unwrap().generation;
    let found = json!({"title": "An Album", "artist": "A Band", "date": "1999-02-03", "releaseId": "x", "tracks": [{"number": 1, "title": "First"}]});
    w.player.cd_apply_match(&found);
    w.player.cd_text(TextFor::Track(1), "Renamed Song").unwrap();
    w.player.cd_set_checked(&[3]);
    w.player.cd_cover(first, Ok(png()));
    assert!(w.player.cd_cover_len() > 0);
    assert_eq!(page(&w).lookup, "Names and cover from MusicBrainz.");
    w.player.cd.as_mut().unwrap().report = true;
    w.player.cd_next();
    w.player.cd_play_track(2);
    assert!(w.settle(15000, |p| p.cd_is_playing()), "track three plays");
    // Opened again over what plays: playback stops first and the sheet is the disc's own.
    w.open(&cue);
    assert!(
        w.settle(15000, |p| p
            .cd
            .as_ref()
            .is_some_and(|c| c.generation > first)),
        "the CD opens again: {}",
        message_of(&w)
    );
    assert!(!w.player.cd_is_playing());
    assert!(!w.player.playback().has_media, "playback stopped first");
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(
        (sheet.album.as_str(), sheet.artist.as_str()),
        ("Made Here", "The Testers")
    );
    assert_eq!(sheet.rows[0].title, "Song 1");
    assert_eq!(w.player.cd_checked(), vec![1, 2, 3]);
    assert_eq!(w.player.cd_cover_len(), 0);
    let cd = w.player.cd.as_ref().unwrap();
    assert_eq!(
        (cd.lookup_note.as_str(), cd.report, cd.current, cd.streaming),
        ("", false, 0, false)
    );
    assert_eq!(
        cd.rows
            .iter()
            .filter(|r| !r.result.is_empty() || r.percent.is_some())
            .count(),
        0
    );
    assert_eq!(w.player.cd_status(), say::tracks(3));
    // Names, ticks and the cover are not among what the settings keep.
    let saved = std::fs::read_to_string(w.dir.path().join("settings.json")).unwrap_or_default();
    assert!(
        !saved.contains("Renamed Song") && !saved.contains("An Album") && !saved.contains("A Band"),
        "{saved}"
    );
}

// C161: with no CD open the page says so, and the window has no state for it.
#[test]
fn the_cd_page_with_no_disc_says_none_is_open() {
    let req = wmp_engine::pages::Request {
        page: wmp_engine::pages::PAGE_CD.into(),
        width: 1000,
        height: 700,
        ..Default::default()
    };
    let doc = wmp_engine::pages::render_json(&req).unwrap().to_string();
    assert!(
        doc.contains("No audio CD is open. Put one in a drive and open it from the start page."),
        "{doc}"
    );
    let w = rig();
    assert!(w.player.cd_page_state().is_none());
}

// ---------------------------------------------------------------- playing

// C26: the screen follows the music into the next track, and back when it is moved back.
#[test]
fn the_track_on_screen_follows_the_position() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450, 450]);
    w.player.cd_play_track(0);
    assert!(
        w.settle(15000, |p| p.playback().position() > 0.2
            && p.cd_seek_held().is_none()),
        "track one plays and the hold lets go"
    );
    assert_eq!(w.player.cd_current(), Some(0));
    w.player.pb.seek(13.0);
    assert!(
        w.settle(15000, |p| p.cd_current() == Some(2)),
        "the screen moves to track three"
    );
    assert!(w.player.playback().position() >= 12.0);
    w.player.pb.seek(7.0);
    assert!(
        w.settle(15000, |p| p.cd_current() == Some(1)),
        "and back to track two"
    );
    // Stopped, nothing follows anything.
    w.player.cd_stop_playing();
    assert!(!w.player.cd_tick());
    assert_eq!(w.player.cd_current(), Some(1));
}

// C27: a seek holds the display on the chosen track until the position arrives, or 25 ticks have passed.
#[test]
fn a_seek_holds_the_display_until_it_arrives_or_25_ticks_pass() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450, 450]);
    w.player.cd_play_track(0);
    assert!(w.settle(15000, |p| p.playback().position() > 0.2
        && p.cd_seek_held().is_none()));
    w.player.pb.seek(8.0);
    assert!(
        w.settle(15000, |p| p.playback().position() >= 7.9),
        "the music is in track two"
    );
    // Paused, so the position holds still while the ticks are counted by hand.
    w.player.pb.set_paused(true);
    w.player.cd.as_mut().unwrap().current = 0;
    w.player.cd_hold_seek(100.0);
    for waited in 1..=25 {
        assert!(!w.player.cd_tick(), "tick {waited} still holds the display");
        assert_eq!(w.player.cd_current(), Some(0));
        assert_eq!(w.player.cd_seek_held(), Some((100.0, waited)));
    }
    assert!(
        w.player.cd_tick(),
        "the next tick lets go, and the screen catches up"
    );
    assert_eq!(w.player.cd_seek_held(), None);
    assert_eq!(w.player.cd_current(), Some(1));
    // A position within 1.5 s of where the seek went lets go at once.
    w.player.cd.as_mut().unwrap().current = 0;
    let at = w.player.playback().position();
    w.player.cd_hold_seek(at + 1.0);
    assert!(w.player.cd_tick());
    assert_eq!(w.player.cd_seek_held(), None);
    assert_eq!(w.player.cd_current(), Some(1));
}

// Was: tests/tst_core.cpp:cdScreenKeysAndNames (N and P), C41, C42, C37: next and previous at the ends, with
// and without a stream open.
#[test]
fn next_and_previous_move_the_selection_and_stop_at_the_ends() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450, 450]);
    // Nothing plays: the selection moves and nothing starts.
    w.player.cd_previous();
    assert_eq!(w.player.cd_current(), Some(0));
    w.player.cd_next();
    w.player.cd_next();
    assert_eq!(w.player.cd_current(), Some(2));
    let status = w.player.cd_status().to_string();
    w.player.cd_next();
    assert_eq!(w.player.cd_current(), Some(2), "the last track has no next");
    assert_eq!(w.player.cd_status(), status);
    w.player.cd_previous();
    w.player.cd_previous();
    w.player.cd_previous();
    assert_eq!(w.player.cd_current(), Some(0));
    assert!(!w.player.playback().has_media);
    // A track that isn't there can't be played.
    w.player.cd_play_track(7);
    assert!(!w.player.cd.as_ref().unwrap().streaming);
    assert_eq!(w.player.cd_status(), status);

    // Playing: next plays the next track and says which.
    w.player.cd_play_track(1);
    assert_eq!(w.player.cd_status(), "Track 2: Song 2");
    assert!(
        w.settle(15000, |p| p.playback().position() >= 5.9),
        "track two plays"
    );
    w.player.cd_next();
    assert_eq!(w.player.cd_current(), Some(2));
    assert_eq!(w.player.cd_status(), "Track 3: Song 3");
    assert!(
        w.settle(15000, |p| p.playback().position() >= 11.9),
        "track three plays"
    );
    w.player.cd_next();
    assert_eq!(
        w.player.cd_current(),
        Some(2),
        "nothing after the last track"
    );
    assert_eq!(w.player.cd_status(), "Track 3: Song 3");
    // Previous, early in a track, goes to the one before; at the first track it plays that again.
    w.player.cd_previous();
    assert_eq!(w.player.cd_current(), Some(1));
    assert_eq!(w.player.cd_status(), "Track 2: Song 2");
    assert!(
        w.settle(15000, |p| (5.9..9.0).contains(&p.playback().position())),
        "track two plays"
    );
    w.player.cd_previous();
    assert_eq!(w.player.cd_current(), Some(0));
    assert!(
        w.settle(15000, |p| p.playback().position() < 3.0),
        "track one plays"
    );
    w.player.cd_previous();
    assert_eq!(w.player.cd_current(), Some(0));
    assert_eq!(w.player.cd_status(), "Track 1: Song 1");
    assert!(w.player.cd_is_playing());
}

// C41: previous, more than 3 s into a track, plays that track again from its start.
#[test]
fn previous_well_into_a_track_plays_it_again() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450, 450]);
    w.player.cd_play_track(1);
    assert!(
        w.settle(15000, |p| p.playback().position() >= 5.9),
        "track two plays"
    );
    w.player.pb.seek(10.0);
    assert!(
        w.settle(15000, |p| p.playback().position() >= 9.9),
        "four seconds in"
    );
    w.player.cd_previous();
    assert_eq!(
        w.player.cd_current(),
        Some(1),
        "the same track, from its start"
    );
    assert!(
        w.settle(15000, |p| (5.9..9.0).contains(&p.playback().position())),
        "back at its start"
    );
    assert_eq!(w.player.cd_current(), Some(1));
}

// C43: the disc played to its end stops and says so; with nothing playing, nothing is said.
#[test]
fn the_end_of_the_disc_stops_playing_and_says_so() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[75, 75]);
    let status = w.player.cd_status().to_string();
    assert!(!w.player.cd_ended(), "nothing played, nothing ended");
    assert_eq!(w.player.cd_status(), status);
    w.player.cd_play_track(1);
    assert!(
        w.settle(20000, |p| p.cd_status() == say::END_OF_DISC),
        "the end of the disc is said: {}",
        w.player.cd_status()
    );
    assert!(!w.player.cd_is_playing());
    assert!(!w.player.cd.as_ref().unwrap().streaming);
    assert!(!w.player.playback().has_media);
    // Called by hand while something plays, it stops it.
    w.player.cd_play_track(0);
    assert!(w.player.cd_ended());
    assert!(!w.player.cd.as_ref().unwrap().streaming);
    assert_eq!(w.player.cd_status(), say::END_OF_DISC);
}

// C101: only a drive can't copy and play at once; an image plays while it is copied.
#[test]
fn an_image_plays_while_it_is_copied() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    w.player.cd_copy();
    w.player.cd_play_track(0);
    assert!(
        !w.player.cd_status().contains("can't copy and play"),
        "{}",
        w.player.cd_status()
    );
    assert!(w.player.cd.as_ref().unwrap().streaming);
    w.player.cd_stop_playing();
    wait_idle(&mut w);
}

// ---------------------------------------------------------------- the busy screen

// Was: tests/tst_core.cpp:cdScreenCopies (nothing opens over it), C32, C175: a copy and an image share one busy
// state, and nothing else opens or starts over either.
#[test]
fn nothing_opens_or_starts_over_a_copy_or_an_image_being_made() {
    let (mut w, _src, cue, pcm) = cd_rig(&[1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    w.player.cd_copy();
    assert!(w.player.cd_busy());
    assert!(page(&w).busy);
    w.open(&cue);
    assert_eq!(message_of(&w), say::busy_opening());
    w.player.go_home();
    assert_eq!(w.player.shown_notice(), say::busy_opening());
    assert_eq!(w.player.screen(), Screen::Cd);
    // An image can't be started over the copy.
    w.player.cd_say("marker");
    w.player
        .cd_make_image(&out.path().join("other.cue").display().to_string());
    assert_eq!(w.player.cd_status(), "marker");
    wait_idle(&mut w);
    assert!(
        w.player.cd_status().starts_with("Copied 2 of 2"),
        "{}",
        w.player.cd_status()
    );
    assert!(!files_in(out.path()).iter().any(|f| f.contains("other")));

    // And a copy can't be started over an image.
    let images = tempfile::tempdir().unwrap();
    let dst = images.path().join("copy.cue").display().to_string();
    w.player.cd_make_image(&dst);
    assert!(w.player.cd_busy());
    assert!(page(&w).busy);
    w.open(&cue);
    assert_eq!(w.player.screen(), Screen::Cd);
    w.player.cd_say("marker");
    w.player.cd_copy();
    assert_eq!(w.player.cd_status(), "marker");
    assert!(
        w.player
            .cd
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .all(|r| r.result != "Waiting"),
        "no row was marked Waiting"
    );
    wait_idle(&mut w);
    assert!(
        w.player.cd_status().contains("matches the disc"),
        "{}",
        w.player.cd_status()
    );
    assert_eq!(std::fs::read(images.path().join("copy.bin")).unwrap(), pcm);
    // Both are over: the screen opens things again.
    w.player.go_home();
    assert_eq!(w.player.screen(), Screen::Pages);
}

// ---------------------------------------------------------------- copying

// Was: tests/tst_core.cpp:cdScreenCopies, C99, C167: a copy that can't start says why, in the order the checks run,
// and a copy already running is left alone without a word.
#[test]
fn a_copy_that_cant_start_says_why_and_a_running_one_is_left_alone() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    let nowhere = out.path().join("not-here").display().to_string();
    // Nothing ticked comes before a folder that isn't there.
    w.player
        .cd_set_options("wav", "", &nowhere, "{track} {title}", true, 0);
    w.player.cd_set_checked(&[]);
    w.player.cd_copy();
    assert_eq!(w.player.cd_status(), say::TICK_FIRST);
    w.player.cd_set_checked(&[1]);
    for folder in [nowhere.as_str(), "", "   "] {
        w.player
            .cd_set_options("wav", "", folder, "{track} {title}", true, 0);
        w.player.cd_say("");
        w.player.cd_copy();
        assert_eq!(
            w.player.cd_status(),
            say::CHOOSE_FOLDER,
            "folder {folder:?}"
        );
        assert!(!w.player.cd_busy());
    }
    // A file is not a folder.
    let file = out.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    w.player.cd_set_options(
        "wav",
        "",
        &file.display().to_string(),
        "{track} {title}",
        true,
        0,
    );
    w.player.cd_copy();
    assert_eq!(w.player.cd_status(), say::CHOOSE_FOLDER);
    let cd = w.player.cd.as_ref().unwrap();
    assert!(
        cd.rows
            .iter()
            .all(|r| r.result.is_empty() && r.percent.is_none()),
        "no refusal marks a row"
    );
    assert!(!cd.show_overall && cd.overall == 0);
    assert!(w.player.cd_results().is_empty());

    // Started, it is busy; asked again, nothing happens, not even a word about the ticks.
    set_wav_copy(&mut w, out.path());
    w.player.cd_set_checked(&[1, 2]);
    w.player.cd_copy();
    assert!(w.player.cd_busy());
    assert_eq!(w.player.cd_status(), say::copying(2));
    w.player.cd_say("marker");
    w.player.cd_set_checked(&[]);
    w.player.cd_copy();
    assert_eq!(w.player.cd_status(), "marker");
    wait_idle(&mut w);
}

// Was: tests/tst_core.cpp:cdScreenCopies, C115, C142, C144, C173: a copy marks each track, counts the whole, and leaves
// a report and no unfinished file.
#[test]
fn a_copy_marks_the_tracks_counts_the_whole_and_writes_a_report() {
    let (mut w, _src, _cue, pcm) = cd_rig(&[1500, 1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    w.player.cd_set_checked(&[1, 3]);
    w.player.cd_copy();
    assert_eq!(w.player.cd_status(), say::copying(2));
    // At once the ticked tracks wait and the others say nothing.
    let results: Vec<String> = w
        .player
        .cd
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.result.clone())
        .collect();
    assert_eq!(results, ["Waiting", "", "Waiting"]);
    assert!(page(&w).busy);
    let seen = RefCell::new(Vec::new());
    wait_idle_noting(&mut w, &seen);
    let seen = seen.into_inner();
    assert!(
        seen.iter().all(|p| (0..=100).contains(p)) && seen.windows(2).all(|p| p[0] <= p[1]),
        "the whole only grows: {seen:?}"
    );
    let folder = out.path().display().to_string();
    assert_eq!(w.player.cd_status(), say::copied(2, 2, &folder));
    let cd = w.player.cd.as_ref().unwrap();
    assert_eq!(cd.overall, 100);
    let results: Vec<String> = cd.rows.iter().map(|r| r.result.clone()).collect();
    assert_eq!(results, ["Done", "", "Done"]);
    assert!(cd.rows.iter().all(|r| r.percent.is_none()));
    assert_eq!(
        page(&w).percent,
        0,
        "the whole isn't shown when no copy runs"
    );
    // What each track came to, in order.
    let numbers: Vec<u32> = w.player.cd_results().iter().map(|r| r.number).collect();
    assert_eq!(numbers, [1, 3]);
    for r in w.player.cd_results() {
        assert!(
            r.ok && r.path.exists() && r.crc.len() == 8 && r.error.is_empty(),
            "{r:?}"
        );
    }
    // The files, the report, and nothing half-written.
    assert_eq!(
        files_in(out.path()),
        [
            "01 Song 1.wav",
            "03 Song 3.wav",
            "Made Here - copy report.txt"
        ]
    );
    let wav = std::fs::read(out.path().join("03 Song 3.wav")).unwrap();
    assert!(
        wav.ends_with(&pcm[3000 * 2352..]),
        "the file holds the disc's own samples"
    );
    assert_eq!(page(&w).report, "A report of this copy is in the folder.");
    assert!(w.player.cd.as_ref().unwrap().report);
    let report = std::fs::read_to_string(out.path().join("Made Here - copy report.txt")).unwrap();
    assert!(
        report.contains("Track 01") && report.contains("Track 03") && !report.contains("Track 02"),
        "{report}"
    );
    // The settings remember how it was copied.
    assert_eq!(
        w.player.settings.cd.folder.as_deref(),
        Some(folder.as_str())
    );
}

// C112, C113, C173, C144: stopping a copy says so, leaves no unfinished file, and the buttons follow the busy state.
#[test]
fn stopping_a_copy_removes_the_unfinished_file() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    // Idle: Stop does nothing, says nothing, and only Copy and Make image have a button that works.
    w.player.cd_say("marker");
    w.player.cd_stop_copy();
    assert_eq!(w.player.cd_status(), "marker");
    assert!(has_action(&mut w, "Copy ticked tracks") && has_action(&mut w, "Make image"));
    assert!(!has_action(&mut w, "Stop copying"));
    // Busy: the reverse, and the Stop button is the one that stops.
    w.player.cd_copy();
    assert!(w.player.cd_busy());
    assert!(has_action(&mut w, "Stop copying"));
    assert!(!has_action(&mut w, "Copy ticked tracks") && !has_action(&mut w, "Make image"));
    w.player.cd_command("app.cd.stop", "", &Value::Null);
    assert_eq!(w.player.cd_status(), say::STOPPING);
    wait_idle(&mut w);
    let good = w.player.cd_results().iter().filter(|r| r.ok).count();
    assert_eq!(w.player.cd_status(), say::stopped(good, 3));
    assert!(w.player.cd_status().starts_with("Stopped."));
    assert!(
        part_files_in(out.path()).is_empty(),
        "{:?}",
        files_in(out.path())
    );
    let cd = w.player.cd.as_ref().unwrap();
    assert!(
        cd.rows
            .iter()
            .all(|r| r.result != "Waiting" && r.percent.is_none()),
        "nothing is left waiting"
    );
    assert!(!page(&w).busy);
    assert!(has_action(&mut w, "Copy ticked tracks") && !has_action(&mut w, "Stop copying"));
    // A stop before any track was finished leaves no report to point at.
    if good == 0 {
        assert!(
            files_in(out.path()).is_empty(),
            "{:?}",
            files_in(out.path())
        );
        assert!(page(&w).report.is_empty());
    }
}

// C113: closing the screen stops a copy and waits for it, so it leaves nothing unfinished behind.
#[test]
fn closing_the_screen_stops_a_copy_and_waits_for_it() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    w.player.cd_copy();
    assert!(w.player.cd_busy());
    w.player.cd_close();
    assert!(w.player.cd.is_none());
    assert!(!w.player.cd_busy());
    assert!(
        part_files_in(out.path()).is_empty(),
        "{:?}",
        files_in(out.path())
    );
    // What the copy said as it ended is for a screen that is gone, and changes nothing.
    let_it_work(&mut w, 200);
    assert!(w.player.cd.is_none());
}

// C114, C115: the ripper's news sets each row's words and the whole's percent.
#[test]
fn the_rippers_news_sets_the_rows_and_the_overall_percent() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    w.player.cd_expect_copy(2);
    let row = |w: &Rig, i: usize| {
        let r = &w.player.cd.as_ref().unwrap().rows[i];
        (r.percent, r.result.clone())
    };
    let overall = |w: &Rig| w.player.cd.as_ref().unwrap().overall;
    w.player.cd_rip_notice(RipNotice::TrackStarted(1));
    assert_eq!(row(&w, 0), (Some(0), "Reading…".to_string()));
    w.player.cd_rip_notice(RipNotice::TrackProgress {
        number: 1,
        percent: 50,
    });
    assert_eq!(row(&w, 0), (Some(50), "50%".to_string()));
    assert_eq!(overall(&w), 25);
    w.player
        .cd_rip_notice(RipNotice::TrackFinished(result(1, true, 0, true)));
    assert_eq!(row(&w, 0), (None, "Done, checked".to_string()));
    assert_eq!(overall(&w), 50);
    w.player.cd_rip_notice(RipNotice::TrackProgress {
        number: 2,
        percent: 50,
    });
    assert_eq!(overall(&w), 75);
    assert_eq!(page(&w).percent, 75);
    w.player
        .cd_rip_notice(RipNotice::TrackFinished(result(2, true, 3, false)));
    assert_eq!(row(&w, 1), (None, "3 bad sectors".to_string()));
    assert_eq!(overall(&w), 100);
    // A track that wasn't copied, and one copied but not checked.
    w.player.cd_expect_copy(2);
    w.player
        .cd_rip_notice(RipNotice::TrackFinished(result(1, false, 0, false)));
    w.player
        .cd_rip_notice(RipNotice::TrackFinished(result(2, true, 0, false)));
    assert_eq!(row(&w, 0), (None, "Not copied".to_string()));
    assert_eq!(row(&w, 1), (None, "Done".to_string()));
    let kept: Vec<(u32, bool)> = w
        .player
        .cd_results()
        .iter()
        .map(|r| (r.number, r.ok))
        .collect();
    assert_eq!(kept, [(1, false), (2, true)]);
    assert_eq!(w.player.cd_results()[0].error, "It broke");
    // A track the disc doesn't have changes no row.
    w.player.cd_rip_notice(RipNotice::TrackStarted(9));
    w.player.cd_rip_notice(RipNotice::TrackProgress {
        number: 9,
        percent: 10,
    });
    assert_eq!(row(&w, 1), (None, "Done".to_string()));
    // How it ends: copied, a message, stopped.
    let folder = w.player.cd.as_ref().unwrap().opts.folder.clone();
    w.player.cd_rip_notice(RipNotice::Finished {
        stopped: false,
        message: String::new(),
        report_path: Some(PathBuf::from("r.txt")),
    });
    assert_eq!(w.player.cd_status(), say::copied(1, 2, &folder));
    assert!(w.player.cd.as_ref().unwrap().report && !w.player.cd.as_ref().unwrap().show_overall);
    w.player.cd_rip_notice(RipNotice::Finished {
        stopped: false,
        message: "It went wrong.".into(),
        report_path: None,
    });
    assert_eq!(w.player.cd_status(), "It went wrong.");
    assert!(!w.player.cd.as_ref().unwrap().report);
    w.player.cd_expect_copy(2);
    w.player.cd_rip_notice(RipNotice::TrackStarted(1));
    w.player.cd.as_mut().unwrap().rows[1].result = "Waiting".into();
    w.player.cd_rip_notice(RipNotice::Finished {
        stopped: true,
        message: String::new(),
        report_path: None,
    });
    assert_eq!(w.player.cd_status(), say::stopped(0, 2));
    assert_eq!(
        (row(&w, 0), row(&w, 1)),
        ((None, "Stopped".to_string()), (None, "Stopped".to_string()))
    );
    // With no disc open, the news goes nowhere.
    w.player.cd_close();
    w.player.cd_rip_notice(RipNotice::TrackStarted(1));
}

// C171, C172, C109: a track that can't be read, or a disc taken out, ends in the words the screen shows.
#[test]
fn an_unreadable_track_or_a_disc_taken_out_is_said_in_the_status_and_the_rows() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    let out = tempfile::tempdir().unwrap();
    // Track one never reads; track two is fine and is copied.
    let mut bad = Fake::new(&[(0, 3000), (3000, 3100)]);
    bad.bad = 0..3000;
    w.player.cd_expect_copy(2);
    let notices = run_ripper(
        wav_job(out.path(), &[1, 2]),
        Box::new(EngineRip::start_source(
            Box::new(bad),
            vec![1, 2],
            false,
            0,
            None,
        )),
    );
    for n in notices {
        w.player.cd_rip_notice(n);
    }
    let rows: Vec<String> = w
        .player
        .cd
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.result.clone())
        .collect();
    assert_eq!(rows, ["Not copied", "Done"]);
    assert_eq!(
        w.player.cd_status(),
        "Some tracks couldn't be read. The rest were copied."
    );
    assert!(
        w.player.cd_results()[0]
            .error
            .contains("can't be read normally"),
        "{:?}",
        w.player.cd_results()[0]
    );
    assert!(
        w.player.cd.as_ref().unwrap().report,
        "the track that was copied has its report"
    );
    assert!(out.path().join("02.wav").exists() && !out.path().join("01.wav").exists());
    assert!(part_files_in(out.path()).is_empty());

    // A disc taken out ends the copy with that said.
    let gone_out = tempfile::tempdir().unwrap();
    let mut gone = Fake::new(&[(0, 100), (100, 200)]);
    gone.bad = 0..200;
    gone.gone = true;
    w.player.cd_expect_copy(2);
    let notices = run_ripper(
        wav_job(gone_out.path(), &[1, 2]),
        Box::new(EngineRip::start_source(
            Box::new(gone),
            vec![1, 2],
            false,
            0,
            None,
        )),
    );
    for n in notices {
        w.player.cd_rip_notice(n);
    }
    assert_eq!(w.player.cd_status(), "The disc was taken out of the drive.");
    assert_eq!(w.player.cd.as_ref().unwrap().rows[0].result, "Not copied");
    assert!(
        files_in(gone_out.path()).is_empty(),
        "{:?}",
        files_in(gone_out.path())
    );
}

// ---------------------------------------------------------------- images

// Was: tests/tst_core.cpp:cdScreenMakesImage, C146, C147: an image is made with progress, and the words say how it went.
#[test]
fn an_image_is_made_with_progress_and_says_how_it_went() {
    let (mut w, _src, _cue, pcm) = cd_rig(&[1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    let dst = out.path().join("copy.cue").display().to_string();
    w.player.cd_make_image(&dst);
    assert_eq!(w.player.cd_status(), say::MAKING_IMAGE);
    assert!(w.player.cd_busy() && page(&w).busy);
    assert!(w.player.cd.as_ref().unwrap().show_overall);
    // Nothing can look the disc up while it is busy.
    assert!(!page(&w).can_look_up);
    let seen = RefCell::new(Vec::new());
    wait_idle_noting(&mut w, &seen);
    let seen = seen.into_inner();
    assert!(
        seen.iter().all(|p| (0..=100).contains(p)) && seen.windows(2).all(|p| p[0] <= p[1]),
        "{seen:?}"
    );
    assert_eq!(
        w.player.cd_status(),
        format!("Image made: {dst}. It opens and matches the disc.")
    );
    assert!(!w.player.cd_busy());
    assert_eq!(page(&w).percent, 0);
    assert_eq!(files_in(out.path()), ["copy.bin", "copy.cue"]);
    assert_eq!(std::fs::read(out.path().join("copy.bin")).unwrap(), pcm);
    // It never overwrites what is there.
    w.player.cd_make_image(&dst);
    wait_idle(&mut w);
    assert!(
        w.player.cd_status().contains("already there"),
        "{}",
        w.player.cd_status()
    );
    assert_eq!(std::fs::read(out.path().join("copy.bin")).unwrap(), pcm);
    // A name that isn't a cue is said, and the screen is free again.
    w.player
        .cd_make_image(&out.path().join("copy.bin").display().to_string());
    wait_idle(&mut w);
    assert!(
        w.player.cd_status().contains("has to end in .cue"),
        "{}",
        w.player.cd_status()
    );
    assert!(!w.player.cd_busy());
}

// C146, C147: each line of an image's progress sets what the screen shows.
#[test]
fn the_images_lines_set_the_percent_and_the_words() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150]);
    w.player.cd_expect_copy(1);
    w.player
        .cd_image_line(&json!({"event": "progress", "percent": 42}));
    assert_eq!(w.player.cd.as_ref().unwrap().overall, 42);
    assert_eq!(page(&w).percent, 42);
    w.player.cd_image_line(&json!({"event": "progress"}));
    assert_eq!(w.player.cd.as_ref().unwrap().overall, 0);
    w.player
        .cd_image_line(&json!({"event": "done", "path": "/x/a.cue", "verified": true}));
    assert_eq!(
        w.player.cd_status(),
        "Image made: /x/a.cue. It opens and matches the disc."
    );
    w.player
        .cd_image_line(&json!({"event": "done", "path": "/x/a.cue", "verified": false}));
    assert_eq!(
        w.player.cd_status(),
        "Image made: /x/a.cue. It didn't match the disc when opened, so check it before relying on it."
    );
    w.player
        .cd_image_line(&json!({"event": "error", "message": "The copy was stopped."}));
    assert_eq!(w.player.cd_status(), "The copy was stopped.");
    w.player.cd_image_line(&json!({"event": "error"}));
    assert_eq!(w.player.cd_status(), "The image couldn't be made.");
    w.player.cd_image_line(&json!({"event": "something else"}));
    assert_eq!(w.player.cd_status(), "The image couldn't be made.");
    w.player.cd_image_line(&json!({"event": "end"}));
    assert!(!w.player.cd.as_ref().unwrap().show_overall);
    assert!(!w.player.cd_busy());
}

// C112, C148, C153: an image being made can be stopped, the same as a copy, and leaves nothing behind.
#[test]
fn an_image_being_made_can_be_stopped_and_leaves_nothing() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500, 1500]);
    let out = tempfile::tempdir().unwrap();
    let dst = out.path().join("copy.cue").display().to_string();
    w.player.cd_make_image(&dst);
    assert!(w.player.cd_busy());
    assert!(has_action(&mut w, "Stop copying"));
    assert!(!has_action(&mut w, "Copy ticked tracks") && !has_action(&mut w, "Make image"));
    w.player.cd_command("app.cd.stop", "", &Value::Null);
    assert_eq!(w.player.cd_status(), say::STOPPING);
    wait_idle(&mut w);
    assert_eq!(
        w.player.cd_status(),
        "The copy was stopped, and the partial file removed."
    );
    assert!(
        files_in(out.path()).is_empty(),
        "{:?}",
        files_in(out.path())
    );
    assert!(!w.player.cd_busy());
}

// C154: the engine's runners answer with a code and a sentence for each way a copy can end.
#[test]
fn the_engines_runners_give_each_failure_a_code_and_a_sentence() {
    fn lines(bytes: &[u8]) -> Vec<Value> {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
    let src = tempfile::tempdir().unwrap();
    let (cue, _) = wmp_engine::cd::testing::cd_image(src.path(), &[150, 150]);
    let cue = cue.display().to_string();
    let out = tempfile::tempdir().unwrap();
    let go = AtomicBool::new(false);
    let last = |bytes: &[u8]| lines(bytes).pop().unwrap_or_default();

    // A disc that can't be opened.
    let mut said = Vec::new();
    let missing = src.path().join("none.cue").display().to_string();
    assert_eq!(
        disc_cd::run_cd_image_with(
            &missing,
            &out.path().join("a.cue").display().to_string(),
            false,
            0,
            &go,
            &mut said
        ),
        1
    );
    let line = last(&said);
    assert_eq!(
        (line["event"].as_str(), line["code"].as_str()),
        (Some("error"), Some("unreadable"))
    );
    assert!(
        line["message"]
            .as_str()
            .is_some_and(|m| m.ends_with('.') && m.starts_with(char::is_uppercase)),
        "{line}"
    );
    // A name that isn't a cue.
    let mut said = Vec::new();
    assert_eq!(
        disc_cd::run_cd_image_with(
            &cue,
            &out.path().join("a.bin").display().to_string(),
            false,
            0,
            &go,
            &mut said
        ),
        1
    );
    let line = last(&said);
    assert_eq!(
        (line["code"].as_str(), line["message"].as_str()),
        (Some("failed"), Some("The image's name has to end in .cue."))
    );
    // Stopped.
    let mut said = Vec::new();
    let stop = AtomicBool::new(true);
    assert_eq!(
        disc_cd::run_cd_image_with(
            &cue,
            &out.path().join("a.cue").display().to_string(),
            false,
            0,
            &stop,
            &mut said
        ),
        1
    );
    let line = last(&said);
    assert_eq!(
        (line["code"].as_str(), line["message"].as_str()),
        (
            Some("cancelled"),
            Some("The copy was stopped, and the partial file removed.")
        )
    );
    assert!(files_in(out.path()).is_empty());
    // Made.
    let mut said = Vec::new();
    assert_eq!(
        disc_cd::run_cd_image_with(
            &cue,
            &out.path().join("a.cue").display().to_string(),
            false,
            0,
            &go,
            &mut said
        ),
        0
    );
    let line = last(&said);
    assert_eq!(
        (line["event"].as_str(), line["verified"].as_bool()),
        (Some("done"), Some(true))
    );
}

// ---------------------------------------------------------------- looking a disc up

// C72, C73: a lookup starts only when asked, once, and sends the updater only the disc's numbers.
#[cfg(unix)]
#[test]
fn a_lookup_starts_only_when_asked_once_and_sends_only_the_disc_numbers() {
    let tools = tempfile::tempdir().unwrap();
    let log = tools.path().join("calls.txt");
    let updater = fake_updater(tools.path(), &log, "sleep 0.4\n", r#"{"matches":[]}"#);
    let (mut w, _src) = cd_rig_with_updater(&[150, 150], updater);
    let_it_work(&mut w, 300);
    assert!(!log.exists(), "opening a disc never looks it up");
    assert!(page(&w).can_look_up);
    w.player.cd_command("app.cd.lookup", "", &Value::Null);
    assert!(w.player.cd.as_ref().unwrap().looking);
    assert_eq!(w.player.cd_status(), say::LOOKING_UP);
    assert!(!page(&w).can_look_up);
    // Asked again while it runs, nothing more starts.
    w.player.cd_command("app.cd.lookup", "", &Value::Null);
    assert!(
        w.settle(30000, |p| !p.cd.as_ref().unwrap().looking),
        "the answer comes"
    );
    assert_eq!(w.player.cd_status(), say::LOOKUP_UNKNOWN);
    assert!(page(&w).can_look_up);
    let info = w.player.cd_info().unwrap().clone();
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [format!("--cd-lookup {} {} 2", info.disc_id, info.toc)]
    );
    // Nothing but the id, the table of contents and the count: no names, no paths.
    assert!(
        !calls.contains(&info.path) && !calls.contains("Song"),
        "{calls}"
    );
}

// C72, C79, C84: with no updater, or a disc with no id, a lookup says why or does nothing.
#[test]
fn a_lookup_with_no_updater_says_so_and_one_for_a_disc_with_no_id_does_nothing() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    w.player.cd_lookup();
    assert_eq!(w.player.cd_status(), crate::updates::MISSING_FOR_NAMES);
    assert!(!w.player.cd.as_ref().unwrap().looking);
    assert!(
        page(&w).can_look_up,
        "it can be asked again once the updater is there"
    );
    // A disc that has no id has nothing to ask about.
    w.player.cd.as_mut().unwrap().sheet.info.disc_id.clear();
    w.player.pages.changed();
    w.player.cd_say("marker");
    w.player.cd_lookup();
    assert_eq!(w.player.cd_status(), "marker");
    assert!(!w.player.cd.as_ref().unwrap().looking);
    assert!(!page(&w).can_look_up);
    assert!(!has_action(&mut w, "Look up names"));
}

// C84: the lookup button works only when no lookup runs, nothing is busy, and the disc has an id.
#[test]
fn the_lookup_button_follows_what_the_screen_is_doing() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[1500, 1500]);
    assert!(page(&w).can_look_up && has_action(&mut w, "Look up names"));
    w.player.cd.as_mut().unwrap().looking = true;
    w.player.pages.changed();
    assert!(!page(&w).can_look_up && !has_action(&mut w, "Look up names"));
    w.player.cd.as_mut().unwrap().looking = false;
    w.player.pages.changed();
    let out = tempfile::tempdir().unwrap();
    set_wav_copy(&mut w, out.path());
    w.player.cd_copy();
    assert!(!page(&w).can_look_up && !has_action(&mut w, "Look up names"));
    wait_idle(&mut w);
    assert!(page(&w).can_look_up && has_action(&mut w, "Look up names"));
}

// C79, C83: the updater's answers, in words; a stale one changes nothing; the note under the button says what came.
#[test]
fn a_lookups_answers_are_said_and_a_stale_one_is_ignored() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    let g = w.player.cd.as_ref().unwrap().generation;
    let ask = |w: &mut Rig, answer: Result<Value, String>| {
        w.player.cd.as_mut().unwrap().looking = true;
        w.player.cd_lookup_answer(g, answer);
        assert!(!w.player.cd.as_ref().unwrap().looking);
    };
    ask(&mut w, Ok(json!({"matches": []})));
    assert_eq!(w.player.cd_status(), say::LOOKUP_UNKNOWN);
    ask(&mut w, Err("no network".into()));
    assert_eq!(w.player.cd_status(), say::LOOKUP_UNREACHABLE);
    ask(&mut w, Ok(json!({"something": 1})));
    assert_eq!(w.player.cd_status(), say::LOOKUP_UNREACHABLE);
    ask(&mut w, Ok(json!({"matches": "none"})));
    assert_eq!(w.player.cd_status(), say::LOOKUP_UNREACHABLE);
    assert_eq!(page(&w).lookup, "");
    // An answer for an earlier disc changes nothing, and doesn't end this disc's lookup.
    w.player.cd.as_mut().unwrap().looking = true;
    w.player.cd_say("marker");
    w.player.cd_lookup_answer(
        g + 1,
        Ok(json!({"matches": [release("A Band", "An Album", "1999-02-03", "NL")]})),
    );
    assert_eq!(w.player.cd_status(), "marker");
    assert!(w.player.cd.as_ref().unwrap().looking);
    assert_eq!(w.player.cd_sheet().unwrap().album, "Made Here");
    // One match is applied at once, and the note says where the names came from.
    w.player.cd_lookup_answer(
        g,
        Ok(json!({"matches": [release("A Band", "An Album", "1999-02-03", "NL")]})),
    );
    assert!(!w.player.cd.as_ref().unwrap().looking);
    assert!(!w.player.dialog_is_open());
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(
        (
            sheet.album.as_str(),
            sheet.artist.as_str(),
            sheet.year.as_str()
        ),
        ("An Album", "A Band", "1999")
    );
    assert_eq!(w.player.cd_status(), say::NAMES_APPLIED);
    assert_eq!(page(&w).lookup, "Names from MusicBrainz.");
    // A picture that comes after adds to the note; one that isn't a picture, or is for another disc, doesn't.
    w.player.cd_cover(g + 1, Ok(png()));
    w.player.cd_cover(g, Err("There was no cover.".into()));
    assert_eq!(w.player.cd_cover_len(), 0);
    w.player.cd_cover(g, Ok(png()));
    assert!(w.player.cd_cover_len() > 0);
    assert_eq!(page(&w).lookup, "Names and cover from MusicBrainz.");
}

// C80: several matches are offered by who and when, cancelling applies nothing, and choosing applies that one.
#[test]
fn several_matches_are_offered_and_one_is_chosen() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    let g = w.player.cd.as_ref().unwrap().generation;
    let answer = || {
        Ok(
            json!({"matches": [release("A Band", "An Album", "1999-02-03", "NL"), release("B Band", "Other Album", "2004", "")]}),
        )
    };
    w.player.cd.as_mut().unwrap().looking = true;
    w.player.cd_say("before");
    w.player.cd_lookup_answer(g, answer());
    match &w.player.dialog {
        Some(Dialog::Release { options, matches }) => {
            assert_eq!(
                options,
                &["A Band, An Album (1999, NL)", "B Band, Other Album (2004)"]
            );
            assert_eq!(matches.len(), 2);
        }
        _ => panic!("the choice is asked"),
    }
    assert_eq!(w.player.cd_status(), "");
    assert_eq!(w.player.cd_sheet().unwrap().album, "Made Here");
    // Cancel: nothing is applied and the status stays clear.
    assert!(w.key(Key::Escape));
    assert!(!w.player.dialog_is_open());
    assert_eq!(w.player.cd_sheet().unwrap().album, "Made Here");
    assert_eq!(w.player.cd_status(), "");
    // Ask again and take the second.
    w.player.cd_lookup_answer(g, answer());
    w.player.dialog_pick(1);
    assert!(!w.player.dialog_is_open());
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(
        (
            sheet.album.as_str(),
            sheet.artist.as_str(),
            sheet.year.as_str()
        ),
        ("Other Album", "B Band", "2004")
    );
    assert_eq!(w.player.cd_status(), say::NAMES_APPLIED);
}

// C72, C73, C79, C80: the whole way, with an updater that answers.
#[cfg(unix)]
#[test]
fn an_updaters_answer_names_the_disc() {
    let tools = tempfile::tempdir().unwrap();
    let log = tools.path().join("calls.txt");
    let answer = r#"{"matches":[{"releaseId":"x","artist":"A Band","title":"An Album","date":"1999-02-03","country":"","tracks":[{"number":1,"title":"First"},{"number":2,"title":"Second"}]}]}"#;
    let updater = fake_updater(tools.path(), &log, "", answer);
    let (mut w, _src) = cd_rig_with_updater(&[150, 150], updater);
    w.player.cd_lookup();
    assert!(
        w.settle(30000, |p| p.cd_status() == say::NAMES_APPLIED),
        "{}",
        w.player.cd_status()
    );
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(
        (
            sheet.album.as_str(),
            sheet.rows[0].title.as_str(),
            sheet.rows[1].title.as_str()
        ),
        ("An Album", "First", "Second")
    );
    assert_eq!(page(&w).tracks[1].title, "Second");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().lines().count(),
        1,
        "no cover was asked for"
    );
}

// ---------------------------------------------------------------- the names and options

// Was: tests/tst_core.cpp:cdScreenKeysAndNames (naming), C86: a name typed in is trimmed, an empty track name is
// ignored, an offset that no drive has is refused, and every one of them is saved.
#[test]
fn typed_names_and_offsets_are_checked() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    let title = |w: &Rig, i: usize| w.player.cd_sheet().unwrap().rows[i].title.clone();
    // A track's name: empty (or spaces) changes nothing; a track the disc hasn't changes nothing.
    assert_eq!(w.player.cd_text(TextFor::Track(1), "   "), Ok(()));
    assert_eq!(title(&w, 0), "Song 1");
    assert_eq!(w.player.cd_text(TextFor::Track(2), "  New name  "), Ok(()));
    assert_eq!(title(&w, 1), "New name");
    assert_eq!(w.player.cd_text(TextFor::Track(99), "Nobody"), Ok(()));
    assert_eq!(
        (title(&w, 0), title(&w, 1)),
        ("Song 1".to_string(), "New name".to_string())
    );
    assert_eq!(page(&w).tracks[1].title, "New name");
    // The album's fields are trimmed, and may be emptied.
    assert_eq!(
        w.player.cd_text(TextFor::Field("artist"), " A Band "),
        Ok(())
    );
    assert_eq!(w.player.cd_text(TextFor::Field("year"), "2001"), Ok(()));
    assert_eq!(w.player.cd_text(TextFor::Field("album"), ""), Ok(()));
    let sheet = w.player.cd_sheet().unwrap();
    assert_eq!(
        (
            sheet.artist.as_str(),
            sheet.year.as_str(),
            sheet.album.as_str()
        ),
        ("A Band", "2001", "")
    );
    // The file naming keeps what it had when nothing is given.
    let template = w.player.cd.as_ref().unwrap().opts.template.clone();
    assert_eq!(w.player.cd_text(TextFor::Template, "  "), Ok(()));
    assert_eq!(w.player.cd.as_ref().unwrap().opts.template, template);
    assert_eq!(w.player.cd_text(TextFor::Template, " {title} "), Ok(()));
    assert_eq!(w.player.cd.as_ref().unwrap().opts.template, "{title}");
    // An offset no drive has is refused in words, and nothing changes.
    for bad in ["", "abc", "1.5", "5001", "-5001", "99999999999", "12 34"] {
        assert_eq!(
            w.player.cd_text(TextFor::Offset, bad),
            Err("Type a whole number between -5000 and 5000.".to_string()),
            "{bad:?}"
        );
        assert_eq!(w.player.cd.as_ref().unwrap().opts.offset, 0);
    }
    for (good, n) in [("-5000", -5000), ("5000", 5000), (" 12 ", 12), ("0", 0)] {
        assert_eq!(w.player.cd_text(TextFor::Offset, good), Ok(()), "{good:?}");
        assert_eq!(w.player.cd.as_ref().unwrap().opts.offset, n);
    }
    // Every accepted text was saved with the other options.
    assert_eq!(w.player.settings.cd.template.as_deref(), Some("{title}"));
    // With no disc open they are the settings page's, and are checked the same.
    w.player.cd_close();
    assert!(w.player.cd_text(TextFor::Offset, "abc").is_err());
    assert_eq!(w.player.cd_text(TextFor::Offset, "30"), Ok(()));
    assert_eq!(w.player.settings.cd.offset, 30);
}

// C92, C93, C94: the folder, the file naming, the careful read and the drive offset are chosen on the page, kept in the
// settings, and for an image the last two mean nothing.
#[test]
fn the_copy_options_are_chosen_and_kept_and_an_image_ignores_the_drive_ones() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[150, 150]);
    // The folder: kept, shown, and "Not chosen" when empty.
    w.player.cd_set_folder("/music/place");
    assert_eq!(page(&w).folder, "/music/place");
    assert_eq!(w.player.settings.cd.folder.as_deref(), Some("/music/place"));
    w.player.cd_set_folder("");
    assert_eq!(page(&w).folder, "");
    assert!(
        names(&w.scene()).iter().any(|n| n.contains("Not chosen")),
        "{:?}",
        names(&w.scene())
    );
    // The naming dialog: its words, an empty answer that keeps the old, and one that changes it.
    w.player.cd_command("app.cd.template", "", &Value::Null);
    match &w.player.dialog {
        Some(Dialog::Text {
            title,
            label,
            value,
            then,
            ..
        }) => {
            assert_eq!(title, "How files are named");
            assert_eq!(
                label,
                "You can use {albumartist} {artist} {album} {title} {track} {tracks} {disc} {year}. A slash makes a folder."
            );
            assert_eq!(value, "{albumartist}/{album}/{track} {title}");
            assert_eq!(*then, TextFor::Template);
        }
        _ => panic!("the naming dialog opens"),
    }
    dialog_value(&mut w, "  ");
    assert!(w.key(Key::Enter));
    assert!(!w.player.dialog_is_open());
    assert_eq!(
        w.player.cd.as_ref().unwrap().opts.template,
        "{albumartist}/{album}/{track} {title}"
    );
    w.player.cd_command("app.cd.template", "", &Value::Null);
    dialog_value(&mut w, "{track} {title}");
    assert!(w.key(Key::Enter));
    assert_eq!(
        w.player.cd.as_ref().unwrap().opts.template,
        "{track} {title}"
    );
    assert_eq!(
        w.player.settings.cd.template.as_deref(),
        Some("{track} {title}")
    );
    assert_eq!(page(&w).template, "{track} {title}");
    // The careful read: kept, but an image is read once whatever it says.
    for (given, kept) in [
        (json!({"on": false}), false),
        (json!({"on": true}), true),
        (Value::Null, false),
    ] {
        w.player.cd_command("app.cd.secure", "", &given);
        assert_eq!(w.player.settings.cd.secure, kept);
        assert_eq!(w.player.cd.as_ref().unwrap().opts.secure, kept);
        assert!(!page(&w).secure, "an image has nothing to check twice");
    }
    // Comparing with other people's copies: off until it is turned on, for an image too.
    assert!(!page(&w).compare);
    w.player
        .cd_command("app.cd.compare", "", &json!({"on": true}));
    assert!(page(&w).compare && w.player.settings.cd.compare);
    w.player
        .cd_command("app.cd.compare", "", &json!({"on": false}));
    assert!(!w.player.settings.cd.compare);
    // The offset: asked for in words, refused when no drive has it, kept when it is fine, and 0 for an image.
    w.player.cd_command("app.cd.offset", "", &Value::Null);
    match &w.player.dialog {
        Some(Dialog::Text {
            title,
            label,
            value,
            then,
            ..
        }) => {
            assert_eq!(
                (title.as_str(), label.as_str(), value.as_str()),
                ("Drive offset", "Samples (most drives: 0)", "0")
            );
            assert_eq!(*then, TextFor::Offset);
        }
        _ => panic!("the offset dialog opens"),
    }
    dialog_value(&mut w, "abc");
    assert!(w.key(Key::Enter));
    assert!(
        w.player.dialog_is_open(),
        "the dialog stays for another try"
    );
    assert_eq!(
        dialog_note(&w),
        "Type a whole number between -5000 and 5000."
    );
    dialog_value(&mut w, "250");
    assert!(w.key(Key::Enter));
    assert!(!w.player.dialog_is_open());
    assert_eq!(w.player.settings.cd.offset, 250);
    assert_eq!(page(&w).offset, 0, "an image has no drive to correct");
}

// ---------------------------------------------------------------- what the copier reads

// C103, C104, C116: the engine's reading of an image, track by track in the order asked, with the disc's own samples and
// progress that only grows to 100.
#[test]
fn the_engine_reads_an_image_in_the_order_asked_and_hands_over_the_discs_samples() {
    let src = tempfile::tempdir().unwrap();
    let (cue, pcm) = wmp_engine::cd::testing::cd_image(src.path(), &[150, 100]);
    let events = events_of(EngineRip::start(
        cue.display().to_string(),
        vec![2, 1],
        true,
        0,
        |_| None,
    ));
    assert_eq!(
        shape(&events),
        ["track 2", "done", "track 1", "done", "finished"]
    );
    let mut tracks: Vec<(u32, Vec<u8>)> = Vec::new();
    for e in &events {
        match e {
            RipEvent::Track(n) => tracks.push((*n, Vec::new())),
            RipEvent::Pcm(b) => tracks.last_mut().unwrap().1.extend_from_slice(b),
            RipEvent::Done { verified, .. } => assert!(!verified, "an image is read once"),
            _ => {}
        }
    }
    assert_eq!(tracks[0], (2, pcm[150 * 2352..].to_vec()));
    assert_eq!(tracks[1], (1, pcm[..150 * 2352].to_vec()));
    // Progress for each track only grows, and ends at 100.
    let per_track: Vec<Vec<u32>> = events
        .split(|e| matches!(e, RipEvent::Done { .. }))
        .map(percents)
        .filter(|p| !p.is_empty())
        .collect();
    assert_eq!(per_track.len(), 2);
    for p in per_track {
        assert!(
            p.windows(2).all(|w| w[0] < w[1]) && p.last() == Some(&100),
            "{p:?}"
        );
    }
}

/// The databases' answers for a disc whose AccurateRip checksums are these, as the updater gives them.
fn copies_known(path: String, sums: &[u32]) -> Value {
    let mut b = vec![sums.len() as u8];
    let ids = path.trim_end_matches(".bin").split('-').skip(2);
    for id in ids {
        b.extend(u32::from_str_radix(id, 16).unwrap().to_le_bytes());
    }
    for s in sums {
        b.push(4);
        b.extend(s.to_le_bytes());
        b.extend([0; 4]);
    }
    // Base64, whole groups of three bytes at a time.
    b.resize(b.len().next_multiple_of(3), 0);
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let body: String = b
        .chunks(3)
        .flat_map(|c| {
            let n = c.iter().fold(0, |n, &v| n << 8 | usize::from(v));
            [18, 12, 6, 0].map(|s| char::from(T[n >> s & 63]))
        })
        .collect();
    json!({"answers": [{"body": body}, {}]})
}

// A copy is compared only when that was asked for; then each track says how it compares, before it says it is done.
#[test]
fn copies_are_compared_with_other_peoples() {
    let src = tempfile::tempdir().unwrap();
    let (cue, pcm) = wmp_engine::cd::testing::cd_image(src.path(), &[150, 200]);
    let path = cue.display().to_string();
    let toc = disc_cd::open(&path).unwrap().rip_toc().unwrap();
    let spans = toc.spans();
    let mut sums: Vec<u32> = Vec::new();
    for s in &spans {
        let mut t = ripsum::TrackSummer::new(*s);
        t.feed(&pcm[s.start as usize * 2352..s.end as usize * 2352]);
        sums.push(t.finish().unwrap().accurate_rip_2);
    }
    sums[1] ^= 1;
    let events = events_of(EngineRip::start(path.clone(), vec![1, 2], false, 0, |_| {
        Some(Box::new(move |toc: &ripsum::RipToc| {
            known_from(toc, &copies_known(toc.accurate_rip_path(), &sums))
        }))
    }));
    assert_eq!(
        shape(&events),
        [
            "track 1", "copies", "done", "track 2", "copies", "done", "finished"
        ]
    );
    let same: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            RipEvent::Copies { same, .. } => Some(*same),
            _ => None,
        })
        .collect();
    assert_eq!(same, [Some(true), Some(false)]);
    // Databases that can't be reached don't spoil the copy.
    let events = events_of(EngineRip::start(path, vec![1], false, 0, |_| {
        Some(Box::new(|_: &ripsum::RipToc| Err("no network".to_string())))
    }));
    assert_eq!(shape(&events), ["track 1", "copies", "done", "finished"]);
}

// C103, C127: a disc that can't be opened, a track it hasn't, a data track, and a track with no audio each end the copy with a
// reason, in words.
#[test]
fn the_engine_says_why_it_cant_read_what_was_asked() {
    let src = tempfile::tempdir().unwrap();
    let (cue, _) = wmp_engine::cd::testing::cd_image(src.path(), &[150, 150]);
    // A disc that isn't there.
    let events = events_of(EngineRip::start(
        src.path().join("none.cue").display().to_string(),
        vec![1],
        false,
        0,
        |_| None,
    ));
    assert_eq!(shape(&events), ["error 0 failed"]);
    // The first track is read, the second isn't there: the copy ends with a word about it.
    let events = events_of(EngineRip::start(
        cue.display().to_string(),
        vec![1, 9],
        false,
        0,
        |_| None,
    ));
    assert_eq!(shape(&events), ["track 1", "done", "error 9 failed"]);
    match events.last() {
        Some(RipEvent::Error { message, .. }) => {
            assert_eq!(message, "This disc has no audio track 9.")
        }
        other => panic!("{other:?}"),
    }
    // A data track isn't copied either.
    let mut info_disc = Fake::new(&[(0, 100), (100, 200)]);
    info_disc.info.tracks[1].audio = false;
    let events = events_of(EngineRip::start_source(
        Box::new(info_disc),
        vec![2],
        false,
        0,
        None,
    ));
    assert_eq!(shape(&events), ["error 2 failed"]);
    // A track that ends where it starts has no audio.
    let events = events_of(EngineRip::start_source(
        Box::new(Fake::new(&[(100, 100)])),
        vec![1],
        false,
        0,
        None,
    ));
    assert_eq!(shape(&events), ["track 1", "error 1 failed"]);
    match events.last() {
        Some(RipEvent::Error { message, .. }) => assert_eq!(message, "Track 1 has no audio."),
        other => panic!("{other:?}"),
    }
    let mut disc = Fake::new(&[(100, 100)]);
    let track = disc.info.tracks[0].clone();
    let why = disc_cd::rip_track(
        &mut disc,
        &track,
        disc_cd::Options::default(),
        &AtomicBool::new(false),
        None,
        &mut |_: &[u8]| Ok(()),
    )
    .unwrap_err();
    assert_eq!(why, CdError::Other("track 1 has no audio".into()));
}

// C109, C122, C171: a track that can't be read is reported and the next is read; a disc taken out ends the copy.
#[test]
fn an_unreadable_track_carries_on_and_a_missing_disc_ends_the_copy() {
    let mut bad = Fake::new(&[(0, 3000), (3000, 3100)]);
    bad.bad = 0..3000;
    let events = events_of(EngineRip::start_source(
        Box::new(bad),
        vec![1, 2],
        false,
        0,
        None,
    ));
    assert_eq!(
        shape(&events),
        [
            "track 1",
            "error 1 unreadable",
            "track 2",
            "done",
            "finished"
        ]
    );
    let message = events
        .iter()
        .find_map(|e| {
            if let RipEvent::Error { message, .. } = e {
                Some(message.clone())
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        message.contains("can't be read normally") && message.ends_with('.'),
        "{message}"
    );
    // The disc taken out: that track fails, and the rest aren't tried.
    let mut gone = Fake::new(&[(0, 100), (100, 200)]);
    gone.bad = 0..200;
    gone.gone = true;
    let events = events_of(EngineRip::start_source(
        Box::new(gone),
        vec![1, 2],
        false,
        0,
        None,
    ));
    assert_eq!(shape(&events), ["track 1", "error 1 failed"]);
    match events.last() {
        Some(RipEvent::Error { message, .. }) => {
            assert_eq!(message, "The disc was taken out of the drive.")
        }
        other => panic!("{other:?}"),
    }
}

// C110, C123: stopping ends the reading between reads, with a cancel and nothing more, long before the track is done.
#[test]
fn cancelling_stops_the_reading_with_a_cancel_and_nothing_after_it() {
    let rip = EngineRip::start_source(Box::new(Fake::new(&[(0, 40000)])), vec![1], false, 0, None);
    let stop = AtomicBool::new(true);
    let mut rip = rip;
    let mut seen = Vec::new();
    while let Some(e) = rip.next_event(&stop) {
        seen.push(e);
    }
    // 40000 sectors would be a thousand chunks; a stop comes long before.
    assert!(seen.len() < 100, "{} events", seen.len());
    match seen.last() {
        Some(RipEvent::Error {
            number,
            code,
            message,
        }) => assert_eq!(
            (*number, code.as_str(), message.as_str()),
            (1, "cancelled", "")
        ),
        other => panic!("{other:?}"),
    }
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, RipEvent::Done { .. } | RipEvent::Finished))
    );
    // Once it has ended, it has nothing more to say.
    assert!(rip.next_event(&stop).is_none());
}

// C116: the progress of a track counts both passes of a careful read, and one of an ordinary read.
#[test]
fn progress_counts_two_passes_for_a_careful_read_and_one_for_an_ordinary_one() {
    let source = |exact: bool| {
        let mut f = Fake::new(&[(0, 400)]);
        f.exact = exact;
        Box::new(f)
    };
    // A drive (not exact), read carefully: twenty steps, a pass is half, and the samples arrive once.
    let events = events_of(EngineRip::start_source(
        source(false),
        vec![1],
        true,
        0,
        None,
    ));
    assert_eq!(
        percents(&events),
        (1..=20).map(|i| i * 5).collect::<Vec<u32>>()
    );
    assert_eq!(pcm_bytes(&events), 400 * SECTOR_BYTES);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, RipEvent::Done { verified: true, .. }))
    );
    // The same drive read once, and an image whatever is asked: ten steps.
    for (exact, secure) in [(false, false), (true, true)] {
        let events = events_of(EngineRip::start_source(
            source(exact),
            vec![1],
            secure,
            0,
            None,
        ));
        assert_eq!(
            percents(&events),
            (1..=10).map(|i| i * 10).collect::<Vec<u32>>(),
            "exact {exact}, secure {secure}"
        );
        assert_eq!(pcm_bytes(&events), 400 * SECTOR_BYTES);
        assert!(events.iter().any(|e| matches!(
            e,
            RipEvent::Done {
                verified: false,
                ..
            }
        )));
    }
}

// ---------------------------------------------------------------- what the copier does with it

// C107: sample data that can't be a track's audio stops the copy with a word, and leaves no unfinished file.
#[test]
fn bad_sample_data_stops_the_copy_with_a_word_and_leaves_nothing() {
    let stopped_sending = "The helper program stopped sending this track.";
    let out = tempfile::tempdir().unwrap();
    // Samples before any track began, empty ones, and ones over a megabyte.
    for events in [
        vec![some_pcm()],
        vec![RipEvent::Track(1), RipEvent::Pcm(Vec::new())],
        vec![RipEvent::Track(1), RipEvent::Pcm(vec![0; (1 << 20) + 4])],
    ] {
        let notices = script(out.path(), &[1], events);
        assert_eq!(
            finished_message(&notices),
            Some((false, stopped_sending.to_string(), false)),
            "{notices:?}"
        );
        assert!(finished_tracks(&notices).is_empty());
        assert!(
            files_in(out.path()).is_empty(),
            "{:?}",
            files_in(out.path())
        );
    }
    // A megabyte is the most a piece may be, and is fine.
    let notices = script(
        out.path(),
        &[1],
        vec![
            RipEvent::Track(1),
            RipEvent::Pcm(vec![0; 1 << 20]),
            done(),
            RipEvent::Finished,
        ],
    );
    assert_eq!(
        finished_message(&notices).map(|f| f.1),
        Some(String::new()),
        "{notices:?}"
    );
    assert_eq!(finished_tracks(&notices).len(), 1);
    // Done with no track open is a word too.
    let other = tempfile::tempdir().unwrap();
    let notices = script(other.path(), &[1], vec![done()]);
    assert_eq!(
        finished_message(&notices).map(|f| f.1),
        Some("Track 0: Nothing is open.".to_string())
    );
}

// C109: how the copier takes a track's error: unreadable carries on and is said at the end, another failure is said but
// the rest are still taken, and a cancel ends it without a word.
#[test]
fn the_copier_takes_each_kind_of_track_error_as_it_should() {
    let out = tempfile::tempdir().unwrap();
    // Unreadable: this track isn't copied, the next is.
    let notices = script(
        out.path(),
        &[1, 2],
        vec![
            RipEvent::Track(1),
            some_pcm(),
            error(1, "unreadable", "It can't be read."),
            RipEvent::Track(2),
            some_pcm(),
            done(),
            RipEvent::Finished,
        ],
    );
    let tracks = finished_tracks(&notices);
    assert_eq!(
        tracks.iter().map(|r| (r.number, r.ok)).collect::<Vec<_>>(),
        [(1, false), (2, true)]
    );
    assert_eq!(tracks[0].error, "It can't be read.");
    assert_eq!(
        finished_message(&notices),
        Some((
            false,
            "Some tracks couldn't be read. The rest were copied.".to_string(),
            true
        ))
    );
    assert_eq!(
        files_in(out.path()),
        ["02.wav", "Made Here - copy report.txt"]
    );

    // Any other failure is the message, and the copy still goes on to the next track.
    let again = tempfile::tempdir().unwrap();
    let notices = script(
        again.path(),
        &[1, 2],
        vec![
            RipEvent::Track(1),
            some_pcm(),
            error(1, "failed", "The disc broke."),
            RipEvent::Track(2),
            some_pcm(),
            done(),
            RipEvent::Finished,
        ],
    );
    assert_eq!(
        finished_tracks(&notices)
            .iter()
            .map(|r| r.ok)
            .collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(
        finished_message(&notices).map(|f| f.1),
        Some("The disc broke.".to_string())
    );
    assert!(again.path().join("02.wav").exists() && !again.path().join("01.wav").exists());
    assert!(part_files_in(again.path()).is_empty());

    // A cancel ends it quietly: no result for the track, nothing after it is taken, nothing is left.
    let cancelled = tempfile::tempdir().unwrap();
    let notices = script(
        cancelled.path(),
        &[1, 2],
        vec![
            RipEvent::Track(1),
            some_pcm(),
            error(1, "cancelled", ""),
            RipEvent::Track(2),
            some_pcm(),
            done(),
            RipEvent::Finished,
        ],
    );
    assert!(finished_tracks(&notices).is_empty());
    assert_eq!(
        finished_message(&notices),
        Some((false, String::new(), false))
    );
    assert!(
        files_in(cancelled.path()).is_empty(),
        "{:?}",
        files_in(cancelled.path())
    );

    // A failure of the whole job (track 0) is said, with no track blamed.
    let whole = tempfile::tempdir().unwrap();
    let notices = script(
        whole.path(),
        &[1],
        vec![error(0, "failed", "Nothing would open.")],
    );
    assert!(finished_tracks(&notices).is_empty());
    assert_eq!(
        finished_message(&notices).map(|f| f.1),
        Some("Nothing would open.".to_string())
    );
}

// Was: new, a track's tick box is a stop of its own: pressing it ticks the track, and F2 there renames the track.
#[test]
fn a_tracks_tick_box_ticks_it_and_f2_there_renames_it() {
    let (mut w, _src, _cue, _pcm) = cd_rig(&[450, 450, 450]);
    let scene = w.scene();
    let tick = scene
        .nodes
        .iter()
        .find(|n| {
            matches!(&n.action, Some(witty_scene::Action::Command { op, item, .. })
                if op == "app.cd.toggle" && item == "2")
        })
        .unwrap_or_else(|| panic!("track 2's tick box: {:?}", names(&scene)));
    let before = w.player.cd_sheet().unwrap().rows[1].checked;
    witty_shell::App::act(
        &mut w.player,
        tick.action.clone().unwrap(),
        &mut witty_shell::Ask::default(),
    );
    assert_ne!(w.player.cd_sheet().unwrap().rows[1].checked, before);
    assert_eq!(
        crate::cd::focus_of(&scene, tick.id),
        (wmp_core::keys::Focus::TrackList, Some("2".to_string()))
    );
}
