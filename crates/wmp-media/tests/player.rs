//! Playback tests. Every one runs on the null sink: no audio device is ever opened and nothing is heard.

mod common;

use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use wmp_media::{
    AudioOutput, CdPcmSource, Event, MediaSource, MemoryCd, NullSink, Player, Status, language_name,
};

struct Counts {
    frames: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
    opened: Arc<AtomicUsize>,
    tracks: Arc<AtomicUsize>,
    failed: Arc<std::sync::Mutex<Vec<String>>>,
}

fn player() -> (Player, Counts) {
    player_on(NullSink::new())
}

/// A player on this output (one with a clock of the test's own, for a test of time).
fn player_on(out: Arc<AudioOutput>) -> (Player, Counts) {
    let p = Player::new(out);
    let c = Counts {
        frames: Arc::new(AtomicUsize::new(0)),
        ended: Arc::new(AtomicUsize::new(0)),
        opened: Arc::new(AtomicUsize::new(0)),
        tracks: Arc::new(AtomicUsize::new(0)),
        failed: Arc::new(std::sync::Mutex::new(Vec::new())),
    };
    let (f, e, o, t, x) = (
        c.frames.clone(),
        c.ended.clone(),
        c.opened.clone(),
        c.tracks.clone(),
        c.failed.clone(),
    );
    p.set_event_handler(move |ev| match ev {
        Event::Frame => {
            f.fetch_add(1, Ordering::Relaxed);
        }
        Event::Ended => {
            e.fetch_add(1, Ordering::Relaxed);
        }
        Event::Opened => {
            o.fetch_add(1, Ordering::Relaxed);
        }
        Event::TracksChanged => {
            t.fetch_add(1, Ordering::Relaxed);
        }
        Event::Failed(m) => x.lock().unwrap().push(m),
        Event::FirstFrame | Event::Next(_) => {}
    });
    (p, c)
}

fn clip_in(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let path = dir.path().join("clip.mkv");
    make_clip(&path, 5);
    path
}

// Was: tests/tst_core.cpp:playsAClip
#[test]
fn plays_a_clip() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (p, c) = player();
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| c.opened.load(Ordering::Relaxed) == 1));
    assert!(c.failed.lock().unwrap().is_empty());
    assert!(
        wait_until(|| c.ended.load(Ordering::Relaxed) == 1),
        "never ended: {:?}",
        p.status()
    );
    let shown = c.frames.load(Ordering::Relaxed);
    assert!(shown > 100, "only {shown} pictures");
    let last = p.latest_frame().expect("a picture");
    assert_eq!((last.width, last.height), (320, 240));
    // 8-bit 4:2:0 stays NV12: a plane of Y, then U and V pairs at half size, with no padding.
    let wmp_media::Pixels::Nv12(planes) = &last.pixels else {
        panic!("NV12 expected, got {:?}", last.pixels);
    };
    assert_eq!((planes.y_stride, planes.uv_stride), (320, 320));
    assert_eq!((planes.y.len(), planes.uv.len()), (320 * 240, 320 * 120));
    assert!(last.hdr.is_none() && !last.full_range);
    let rgba = rgba_of(&last);
    assert_eq!(rgba.len(), 320 * 240 * 4);
    assert!(rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    // The bars are really in it: the left bar is white, the right one black.
    assert!(rgba[4 * 10 + 20 * 320 * 4] > 200);
    assert!(rgba[4 * 310 + 20 * 320 * 4] < 40);
    let st = p.stats();
    assert!(
        st.audio_frames > 48000 * 3,
        "{} audio frames",
        st.audio_frames
    );
    assert_eq!(st.video_codec, "mpeg4");
    assert!(
        (p.position() - 5.0).abs() < 0.3,
        "position {}",
        p.position()
    );
    assert!(
        (p.duration() - 5.0).abs() < 0.3,
        "duration {}",
        p.duration()
    );
    assert_eq!(p.status(), Status::Ended);
    assert_eq!(p.title(), "A Test Clip");
}

/// Anamorphic video: stored 320 by 240 with samples 16:11 wide (as a widescreen DVD is), shown at about 16:9.
#[test]
fn an_anamorphic_picture_says_its_shape() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.mkv");
    make_shaped_clip(&path, 2, &[], Some((16, 11)));
    let (p, c) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| c.frames.load(Ordering::Relaxed) > 0));
    let frame = p.latest_frame().expect("a picture");
    assert_eq!((frame.width, frame.height), (320, 240));
    assert_eq!(frame.sar, (16, 11));
    let shown = frame.display_aspect();
    assert!(
        (shown - 320.0 * 16.0 / (240.0 * 11.0)).abs() < 1e-9,
        "{shown}"
    );
    p.stop();

    // Square samples say so, and show at the stored shape.
    let square = dir.path().join("square.mkv");
    make_clip(&square, 1);
    let (p, c) = player();
    p.open(MediaSource::File(square));
    assert!(wait_until(|| c.frames.load(Ordering::Relaxed) > 0));
    let frame = p.latest_frame().expect("a picture");
    assert_eq!(frame.sar, (1, 1));
    assert!((frame.display_aspect() - 4.0 / 3.0).abs() < 1e-9);
}

// Was: tests/tst_core.cpp:pausesAndResumes
#[test]
fn pauses_and_resumes() {
    // Steps on the engine's own events and state, and on a clock the test moves (see `common::run`): how fast
    // this computer plays changes how long it takes to get there, not what is found. The deadline of a wait is
    // only there to end a hung run.
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (out, clock) = manual_sink();
    let (p, c) = player_on(out.clone());
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| p.status() == Status::Playing));
    // Playing: half a second on, a few frames shown and the clock past its start.
    run(&p, &out, &clock, 0.5);
    assert!(wait_until(
        || c.frames.load(Ordering::Relaxed) >= 5 && p.position() > 0.2
    ));
    p.set_paused(true);
    assert!(wait_until(|| p.status() == Status::Paused));
    settle();
    // Paused: neither the clock nor the picture moves, however much time goes by.
    let at = p.position();
    let shown = c.frames.load(Ordering::Relaxed);
    run(&p, &out, &clock, 10.0);
    settle();
    assert_eq!(p.position(), at);
    assert_eq!(c.frames.load(Ordering::Relaxed), shown);
    assert_eq!(p.status(), Status::Paused);
    // Resumed: new frames arrive and the clock moves on from where it stopped.
    p.set_paused(false);
    assert!(wait_until(|| p.status() == Status::Playing));
    run(&p, &out, &clock, 0.5);
    assert!(wait_until(
        || c.frames.load(Ordering::Relaxed) > shown + 3 && p.position() > at
    ));
}

// Was: tests/tst_core.cpp:seeksInAClip
#[test]
fn seeks_in_a_clip() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (p, _c) = player();
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| p.position() > 0.2));
    p.seek(3.0);
    assert!(wait_until(|| p.position() >= 3.0));
    assert!(p.position() < 4.5);
    // And back: nothing from after the seek shows first.
    p.seek(1.0);
    assert!(wait_until(|| p.position() < 2.5));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(p.position() >= 1.0, "{}", p.position());
}

// Was: a frame decoded just before a seek back could still be shown after it and move the clock to where
// the seek came from, so every frame after the seek counted as late and none was shown.
#[test]
fn seeking_back_and_forth_always_lands() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.mkv");
    make_clip(&path, 15);
    let (p, _c) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| p.position() > 0.2));
    for _ in 0..4 {
        p.seek(9.0);
        assert!(
            wait_until(|| (9.0..11.5).contains(&p.position())),
            "{}",
            p.position()
        );
        p.seek(2.0);
        assert!(
            wait_until(|| (2.0..4.5).contains(&p.position())),
            "{}",
            p.position()
        );
    }
}

#[test]
fn skips_back_and_forward_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.mkv");
    make_clip(&path, 15);
    let (p, _c) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| p.position() > 0.2));
    p.skip_forward();
    assert!(wait_until(|| p.position() >= 10.0), "{}", p.position());
    p.skip_back();
    assert!(
        wait_until(|| p.position() < 4.0 && p.position() > 0.1),
        "{}",
        p.position()
    );
}

// Was: tests/tst_core.cpp:listsAndSwitchesTracks
#[test]
fn lists_and_switches_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (p, c) = player();
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| c.tracks.load(Ordering::Relaxed) >= 1));
    let audio = p.audio_tracks();
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0].language, "eng");
    assert_eq!(audio[1].language, "fra");
    assert_eq!(language_name(&audio[1].language), "French");
    assert_eq!(p.subtitle_tracks().len(), 1);
    assert!(wait_until(|| p.position() > 0.3));
    let first = p.current_audio_track();
    p.set_audio_track(audio[1].index);
    assert!(wait_until(|| p.current_audio_track() == audio[1].index));
    assert_ne!(first, audio[1].index);
    let at = p.stats().audio_frames;
    assert!(wait_until(|| p.stats().audio_frames > at + 4800));
}

// Was: tests/tst_core.cpp:showsSubtitles
#[test]
fn shows_subtitles() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (p, c) = player();
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| c.tracks.load(Ordering::Relaxed) >= 1));
    assert!(p.active_cues(false).is_empty());
    p.set_subtitle_track(p.subtitle_tracks()[0].index, false);
    assert!(wait_until(|| !p.active_cues(false).is_empty()));
    assert_eq!(p.active_cues(false)[0].text, "Hello from the file");
    p.set_subtitle_track(-1, false);
    assert!(wait_until(|| p.active_cues(false).is_empty()));
}

// Was: tests/tst_core.cpp:readsSidecarSubtitles
#[test]
fn reads_sidecar_subtitles() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let movie = dir.path().join("movie.mkv");
    std::fs::copy(&clip, &movie).unwrap();
    std::fs::write(
        dir.path().join("movie.en.srt"),
        "1\n00:00:00,500 --> 00:00:04,000\nFrom beside the file\n",
    )
    .unwrap();
    let (p, c) = player();
    p.open(MediaSource::File(movie));
    assert!(wait_until(|| c.tracks.load(Ordering::Relaxed) >= 1));
    let side = p
        .subtitle_tracks()
        .into_iter()
        .find(|t| t.external)
        .expect("a sidecar track");
    assert_eq!(side.language, "en");
    p.set_subtitle_track(side.index, true);
    assert!(wait_until(|| !p.active_cues(false).is_empty()));
    assert_eq!(p.active_cues(false)[0].text, "From beside the file");
}

// Was: tests/tst_core.cpp:refusesWhatIsNotMedia
#[test]
fn refuses_what_is_not_media() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.mkv");
    std::fs::write(&junk, vec![b'x'; 100_000]).unwrap();
    let (p, c) = player();
    p.open(MediaSource::File(junk));
    assert!(wait_until(|| c.failed.lock().unwrap().len() == 1));
    assert!(c.failed.lock().unwrap()[0].contains("can't read"));
    assert!(matches!(p.status(), Status::Failed(_)));
    p.open(MediaSource::File(dir.path().join("missing.mkv")));
    assert!(wait_until(|| c.failed.lock().unwrap().len() == 2));
    assert!(c.failed.lock().unwrap()[1].contains("can't be found"));
}

// Was: tests/tst_core.cpp:refusesPlaylists
// Nothing leaves the computer: a playlist naming a web address isn't followed. The listener below would see a
// connection if anything tried one.
#[test]
fn refuses_playlists() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let lists = [
        (
            "list.m3u8",
            format!("#EXTM3U\n#EXTINF:10,\nhttp://{addr}/never.ts\n"),
        ),
        (
            "list.m3u",
            format!("#EXTM3U\n#EXTINF:10,\nhttp://{addr}/never.mp3\n"),
        ),
        (
            "list.pls",
            format!("[playlist]\nFile1=http://{addr}/never.mp3\nNumberOfEntries=1\n"),
        ),
        // A reference file naming a real local file isn't followed either.
        (
            "list.ffconcat",
            format!("ffconcat version 1.0\nfile '{}'\n", clip.display()),
        ),
        (
            "list.sdp",
            String::from("v=0\nm=audio 5004 RTP/AVP 0\nc=IN IP4 127.0.0.1\na=rtpmap:0 PCMU/8000\n"),
        ),
    ];
    let (p, c) = player();
    for (i, (name, body)) in lists.iter().enumerate() {
        let path = dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        p.open(MediaSource::File(path));
        assert!(
            wait_until(|| c.failed.lock().unwrap().len() == i + 1),
            "{name} wasn't refused"
        );
    }
    // And a bare address isn't a file to open.
    p.open(MediaSource::File(format!("http://{addr}/never.mkv").into()));
    assert!(wait_until(
        || c.failed.lock().unwrap().len() == lists.len() + 1
    ));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        matches!(listener.accept(), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "something connected"
    );
}

// Was: tests/tst_core.cpp:playsAudioOnly
#[test]
fn plays_audio_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tone.flac");
    let pcm = cd_tone(75 * 2);
    let mut enc = wmp_media::AudioEncoder::new();
    enc.open(&path, "flac", "5", &Default::default()).unwrap();
    enc.write(&pcm).unwrap();
    enc.finish().unwrap();
    let (p, c) = player();
    p.open(MediaSource::File(path));
    assert!(wait_until(|| p.position() > 0.3));
    assert!(p.is_audio_only());
    assert!(wait_until(|| c.ended.load(Ordering::Relaxed) == 1));
    assert!(p.latest_frame().is_none());
    assert!(p.position() <= p.duration() + 0.01);
}

// Was: tests/tst_core.cpp:cdPlaysAndSeeks
#[test]
fn cd_plays_and_seeks() {
    let pcm = cd_tone(75 * 16);
    let (p, c) = player();
    p.open(MediaSource::Cd(Box::new(move || {
        Ok(Box::new(MemoryCd(pcm)) as Box<dyn CdPcmSource>)
    })));
    assert!(wait_until(
        || c.opened.load(Ordering::Relaxed) > 0 || !c.failed.lock().unwrap().is_empty()
    ));
    assert!(c.failed.lock().unwrap().is_empty());
    assert!((p.duration() - 16.0).abs() < 0.1, "{}", p.duration());
    assert!(p.is_audio_only());
    assert!(wait_until(|| p.position() > 0.5));
    p.seek(9.0);
    assert!(
        wait_until(|| p.position() >= 9.0 && p.position() < 11.0),
        "{}",
        p.position()
    );
    p.stop();
    // A CD that isn't there is a message, and no hang.
    p.open(MediaSource::Cd(Box::new(|| {
        Err("This CD couldn't be read.".to_string())
    })));
    assert!(wait_until(|| !c.failed.lock().unwrap().is_empty()));
    p.stop();
}

#[test]
fn plays_bytes_from_a_custom_source() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let bytes = std::fs::read(&clip).unwrap();
    let (p, c) = player();
    p.open(MediaSource::Stream {
        io: Box::new(std::io::Cursor::new(bytes)),
        name: "title.mkv".into(),
    });
    assert!(
        wait_until(|| c.opened.load(Ordering::Relaxed) == 1),
        "{:?}",
        c.failed.lock().unwrap()
    );
    assert!(wait_until(|| c.ended.load(Ordering::Relaxed) == 1));
}

#[test]
fn stops_without_waiting_for_time() {
    let dir = tempfile::tempdir().unwrap();
    let clip = clip_in(&dir);
    let (out, clock) = manual_sink();
    let (p, _c) = player_on(out.clone());
    p.open(MediaSource::File(clip));
    assert!(wait_until(|| p.status() == Status::Playing));
    run(&p, &out, &clock, 0.5);
    // Nothing moves the clock from here, so a stop that waited for any time to pass (a sleep, a timeout) never
    // comes back: it is the test that hangs, not a stopwatch that says it was slow.
    let p = Arc::new(p);
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (p2, s2) = (p.clone(), stopped.clone());
    std::thread::spawn(move || {
        p2.stop();
        s2.store(true, Ordering::Release);
    });
    assert!(wait_until(|| stopped.load(Ordering::Acquire)));
    assert_eq!(p.status(), Status::Idle);
}

// A disc title's clock: the position, a seek and the start are on the disc's time, not the stream's.
#[test]
fn disc_time_follows_the_titles_segments() {
    use wmp_media::{OpenOptions, TimeSegment, Timeline};
    let dir = tempfile::tempdir().unwrap();
    let path = clip_in(&dir);
    let (p, c) = player();
    p.set_volume(0.0);
    let timeline = Timeline::new(vec![TimeSegment {
        start_sec: 100.0,
        duration_sec: 5.0,
        base_pts: -1,
    }]);
    p.open_with(
        MediaSource::File(path),
        OpenOptions {
            hardware: false,
            start_sec: 102.0,
            timeline,
            sub_palette: Vec::new(),
            ..OpenOptions::default()
        },
    );
    assert!(wait_until(|| c.frames.load(Ordering::Relaxed) > 3), "plays");
    assert!(
        p.position() >= 102.0,
        "the start is a disc time: {}",
        p.position()
    );
    p.seek(100.5);
    assert!(
        wait_until(|| (p.position() - 100.5).abs() < 0.6),
        "a seek is a disc time: {}",
        p.position()
    );
    p.stop();
}

// Music beside the picture: a second stream on its own thread, mixed into the same (null) output.
#[test]
fn music_plays_beside_the_main_stream() {
    use wmp_media::Music;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("music.mkv");
    make_clip(&path, 1);
    let (audio, clock) = manual_sink();
    let m = Music::play(audio.clone(), MediaSource::File(path), true);
    assert!(
        wait_until(|| audio.music_queued_sec() > 0.1),
        "the music is queued"
    );
    assert!(audio.queued_sec() == 0.0, "the main stream is not touched");
    assert_eq!(audio.frames_written(), 0);
    // It loops: a second and a half of the clock is heard, a quarter second at a time, of a piece that is one
    // second long, and there is more queued after each of them.
    for _ in 0..6 {
        assert!(wait_until(|| audio.music_queued_sec() >= 0.25));
        clock.advance(std::time::Duration::from_millis(250));
    }
    assert!(
        wait_until(|| audio.music_queued_sec() > 0.05),
        "it started over"
    );
    m.stop();
    assert_eq!(
        audio.music_queued_sec(),
        0.0,
        "stopping takes it out of the output"
    );
}

/// Opens a clip on a paused player and returns the first picture.
fn first_picture(clip: std::path::PathBuf) -> std::sync::Arc<wmp_media::VideoFrame> {
    let (p, c) = player();
    p.open(MediaSource::File(clip));
    assert!(
        wait_until(|| p.latest_frame().is_some()),
        "no picture: {:?} {:?}",
        p.status(),
        c.failed.lock().unwrap()
    );
    let f = p.latest_frame().unwrap();
    p.stop();
    f
}

fn tenbit(tags: Tags, full: bool) -> std::sync::Arc<wmp_media::VideoFrame> {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("ten.mkv");
    make_tenbit_clip(&clip, tags, full);
    first_picture(clip)
}

fn p010(f: &wmp_media::VideoFrame) -> &wmp_media::Planes {
    let wmp_media::Pixels::P010(p) = &f.pixels else {
        panic!("P010 expected, got {:?}", f.pixels);
    };
    p
}

#[test]
fn ten_bit_video_is_p010() {
    let f = tenbit(Tags::Sdr, false);
    let p = p010(&f);
    // Two bytes a sample, rows with no padding.
    assert_eq!((p.y_stride, p.uv_stride), (640, 640));
    assert_eq!((p.y.len(), p.uv.len()), (640 * 240, 640 * 120));
    assert!(f.hdr.is_none() && !f.full_range);
    // The codes sit in the top ten bits: the left bar's white is 940 << 6, the right one's black 64 << 6.
    let code =
        |x: usize| u16::from_le_bytes([p.y[20 * 640 + x * 2], p.y[20 * 640 + x * 2 + 1]]) >> 6;
    assert_eq!(code(10), 940);
    assert_eq!(code(310), 64);
    let rgba = rgba_of(&f);
    assert!(rgba[4 * 10 + 20 * 320 * 4] > 200 && rgba[4 * 310 + 20 * 320 * 4] < 40);
}

#[test]
fn hdr10_stream_reports_pq_bt2020_and_its_peak() {
    let f = tenbit(Tags::Hdr10, false);
    p010(&f);
    assert_eq!(
        f.hdr,
        Some(wmp_media::Hdr {
            transfer: wmp_media::Transfer::Pq,
            primaries: wmp_media::Primaries::Bt2020,
            peak_nits: Some(1000.0),
        })
    );
    assert!(!f.full_range);
}

#[test]
fn hlg_stream_reports_hlg_bt2020() {
    let f = tenbit(Tags::Hlg, false);
    p010(&f);
    let hdr = f.hdr.expect("HLG");
    assert_eq!(
        (hdr.transfer, hdr.primaries),
        (wmp_media::Transfer::Hlg, wmp_media::Primaries::Bt2020)
    );
    assert_eq!(hdr.peak_nits, None);
}

#[test]
fn range_follows_the_stream() {
    assert!(!tenbit(Tags::Hdr10, false).full_range);
    let full = tenbit(Tags::Hdr10, true);
    assert!(full.full_range);
    let p = p010(&full);
    // Full range keeps its codes: white is 1023.
    assert_eq!(
        u16::from_le_bytes([p.y[20 * 640 + 20], p.y[20 * 640 + 21]]) >> 6,
        1023
    );
}

#[test]
fn seeking_and_stepping_show_pictures_while_paused() {
    let dir = tempfile::tempdir().unwrap();
    let (p, c) = player();
    p.open(MediaSource::File(clip_in(&dir)));
    assert!(wait_until(|| p.position() > 0.2));
    p.set_paused(true);
    let shown = c.frames.load(Ordering::Relaxed);
    p.seek(2.0);
    assert!(wait_until(
        || c.frames.load(Ordering::Relaxed) > shown && (p.position() - 2.0).abs() < 0.1
    ));
    let at = p.position();
    p.step_frame(true);
    assert!(wait_until(|| p.position() > at));
    let on = p.position();
    assert!(on - at < 0.1, "one picture: {at} to {on}");
    p.step_frame(false);
    assert!(wait_until(|| p.position() < on));
    assert!(on - p.position() < 0.1);
    assert!(p.paused());
}

#[test]
fn a_stretch_repeats() {
    let dir = tempfile::tempdir().unwrap();
    let (p, _c) = player();
    p.open(MediaSource::File(clip_in(&dir)));
    assert!(wait_until(|| p.position() > 0.2));
    p.set_repeat(Some((1.0, 1.05)));
    assert_eq!(p.repeat(), None, "too short to repeat");
    p.set_repeat(Some((0.0, 1.0)));
    assert!(wait_until(|| p.position() > 0.6));
    assert!(wait_until(|| p.position() < 0.4));
    assert_ne!(p.status(), Status::Ended);
}

#[test]
fn broken_files_end_with_words() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.mkv");
    std::fs::write(&empty, b"").unwrap();
    let (p, _c) = player();
    p.open(MediaSource::File(empty));
    assert!(wait_until(
        || p.status() == Status::Failed("This file is empty.".to_string())
    ));
    // Cut in the middle: it plays what there is and ends, or says why not.
    let whole = std::fs::read(clip_in(&dir)).unwrap();
    for keep in [whole.len() / 2, whole.len() / 50, 64] {
        let cut = dir.path().join("cut.mkv");
        std::fs::write(&cut, &whole[..keep]).unwrap();
        let (p, _c) = player();
        p.set_speed(4.0);
        p.open(MediaSource::File(cut));
        assert!(wait_until(|| matches!(
            p.status(),
            Status::Ended | Status::Failed(_)
        )));
    }
}
