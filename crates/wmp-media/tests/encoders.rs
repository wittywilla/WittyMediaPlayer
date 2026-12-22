//! Encoder and ripper tests. Clips are made here from a synthetic tone; nothing is played.

mod common;

use common::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wmp_media::{
    AudioEncoder, CdRipper, MemoryCd, PcmRipSource, RipEvent, RipJob, RipNotice, RipSource,
    RipTrackJob, TrackTags, encoder_available, rip_format, rip_formats,
};

// Was: tests/tst_core.cpp:everyFormatEncodes
#[test]
fn every_format_encodes() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let pcm = cd_tone(75 * 4);
    let tags = TrackTags {
        title: "Sång of Tests".into(),
        artist: "The Testers".into(),
        album: "Made Here".into(),
        album_artist: "Various".into(),
        date: "2001".into(),
        track: 3,
        track_total: 9,
        cover: small_png(),
        ..Default::default()
    };
    for f in rip_formats() {
        if !encoder_available(f.id) {
            assert!(
                !encoder_required(f.id),
                "WMP_REQUIRE_ENCODERS names {}, but this FFmpeg has no encoder for it",
                f.id
            );
            println!(
                "note: this FFmpeg has no {} encoder, so that format is skipped",
                f.name
            );
            continue;
        }
        for q in &f.qualities {
            let path = dir.path().join(format!(
                "{}-{}.{}",
                f.id,
                if q.id.is_empty() { "x" } else { q.id },
                f.extension
            ));
            let mut enc = AudioEncoder::new();
            enc.open(&path, f.id, q.id, &tags)
                .unwrap_or_else(|e| panic!("{} {e}", f.id));
            for chunk in pcm.chunks(40000) {
                enc.write(chunk).unwrap_or_else(|e| panic!("{e}"));
            }
            enc.finish().unwrap_or_else(|e| panic!("{} {e}", f.id));
            let back = decode_pcm(&path);
            // Encoders pad the ends a little.
            assert!(
                (back.len() as i64 - pcm.len() as i64).abs() < 44100,
                "{}: {} of {} bytes",
                path.display(),
                back.len(),
                pcm.len()
            );
            // A tone comes through a lossy encoder as the same tone, once its delay's found.
            let mut best = 0.0f64;
            let mut shift = 0;
            while shift < 8192 && best < 0.9 {
                if back.len() >= 4000 + shift * 4 + 100_000 {
                    best = best.max(likeness(
                        &pcm[4000..104_000],
                        &back[4000 + shift..4000 + shift + 100_000],
                    ));
                }
                shift += 4;
            }
            assert!(best > 0.9, "{}: likeness {best}", path.display());
            let info = describe(&path);
            if f.id != "wav" {
                assert!(
                    info.tags.contains("Sång of Tests")
                        && info.tags.contains("Made Here")
                        && info.tags.contains("The Testers"),
                    "{}",
                    info.tags
                );
                assert!(
                    info.has_picture
                        || info.tags.to_lowercase().contains("picture")
                        || info.tags.contains("cover"),
                    "{}: no cover in {}",
                    f.id,
                    info.tags
                );
            }
        }
    }
    // A format it doesn't have, and a place it can't write, are plain answers.
    let mut enc = AudioEncoder::new();
    assert!(
        enc.open(&dir.path().join("x"), "nonsense", "", &Default::default())
            .is_err()
    );
    assert!(!enc.error().is_empty());
    assert!(
        enc.open(
            &dir.path().join("no/such/folder/x.flac"),
            "flac",
            "",
            &Default::default()
        )
        .is_err()
    );
}

// Was: tests/tst_core.cpp:oneEncoderRestartsEachTrack
// A disc is ripped with one encoder. The tracks after the first start at zero too, or their files open on minutes of
// silence.
#[test]
fn one_encoder_restarts_each_track() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let pcm = cd_tone(75 * 3);
    for id in ["alac", "flac"] {
        let mut enc = AudioEncoder::new();
        let mut second = PathBuf::new();
        for n in 1..=2 {
            second = dir
                .path()
                .join(format!("{id}-{n}.{}", rip_format(id).unwrap().extension));
            enc.open(&second, id, "", &Default::default()).unwrap();
            enc.write(&pcm).unwrap();
            enc.finish().unwrap_or_else(|e| panic!("{e}"));
        }
        let info = describe(&second);
        assert!(
            (info.duration - 3.0).abs() < 0.2,
            "{id}: duration {}",
            info.duration
        );
        assert!(info.start.abs() < 0.0001, "{id}: start {}", info.start);
    }
}

// Was: tests/tst_core.cpp:losslessIsExact
#[test]
fn lossless_is_exact() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let pcm = cd_tone(75 * 3 + 17);
    for id in ["flac", "alac", "wav"] {
        let path = dir
            .path()
            .join(format!("x.{}", rip_format(id).unwrap().extension));
        let _ = std::fs::remove_file(&path);
        let mut enc = AudioEncoder::new();
        enc.open(&path, id, "", &Default::default()).unwrap();
        enc.write(&pcm).unwrap();
        enc.finish().unwrap_or_else(|e| panic!("{e}"));
        assert!(decode_pcm(&path) == pcm, "{id} was not exact");
    }
}

/// Sectors of tone for a few tracks, back to back, as a disc image would be.
// Two tracks of one unbroken tone, copied one after the other, are the same tone when their copies are put end to end:
// each decodes to exactly its own length, in every format, with nothing audible where they join.
#[test]
fn copies_join_without_a_gap() {
    init();
    let dir = tempfile::tempdir().unwrap();
    let pcm = cd_tone(75 * 4);
    let (one, two) = pcm.split_at(2352 * 151);
    let edge = 2352 * 2;
    for f in rip_formats() {
        if !encoder_available(f.id) {
            continue;
        }
        let mut whole = Vec::new();
        for (n, part, before, after) in [
            (1, one, &[][..], &two[..edge]),
            (2, two, &one[one.len() - edge..], &[][..]),
        ] {
            let path = dir.path().join(format!("{}-{n}.{}", f.id, f.extension));
            let mut enc = AudioEncoder::new();
            enc.open(&path, f.id, "", &Default::default()).unwrap();
            enc.lead_in(before).unwrap();
            for chunk in part.chunks(40000) {
                enc.write(chunk).unwrap();
            }
            enc.finish_before(after)
                .unwrap_or_else(|e| panic!("{} {e}", f.id));
            let back = decode_pcm(&path);
            // The reader here lets go of the last few samples of a rate it converts.
            let short = part.len() as i64 - back.len() as i64;
            let fine = if f.id == "opus" { 0..1024 } else { 0..1 };
            assert!(fine.contains(&short), "{} track {n}: {short}", f.id);
            whole.extend_from_slice(&back);
            if f.id == "aac" {
                let bytes = std::fs::read(&path).unwrap();
                assert!(bytes.windows(8).any(|w| w == b"iTunSMPB"));
            }
        }
        if f.lossless {
            assert_eq!(whole, pcm, "{}", f.id);
            continue;
        }
        // Around the join, away from the ends of the disc.
        if whole.len() < pcm.len() {
            continue;
        }
        let (a, b) = (one.len() - 40_000, one.len() + 40_000);
        let same = likeness(&pcm[a..b], &whole[a..b]);
        assert!(same > 0.95, "{}: likeness {same} at the join", f.id);
    }
}

fn disc(tracks: &[u64]) -> (Vec<u8>, Vec<(u32, u64, u64)>) {
    let total: u64 = tracks.iter().sum();
    let pcm = cd_tone(total as usize);
    let mut at = 0;
    let ranges = tracks
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let r = (i as u32 + 1, at, at + n);
            at += n;
            r
        })
        .collect();
    (pcm, ranges)
}

// Was: tests/tst_core.cpp:ripperCopiesTracks
#[test]
fn ripper_copies_tracks() {
    init();
    let out = tempfile::tempdir().unwrap();
    let (pcm, ranges) = disc(&[150, 225, 100]);
    let folder = out.path().join("The Testers").join("Made Here");
    let make_job = || RipJob {
        tracks: [3u32, 1]
            .iter()
            .map(|&n| RipTrackJob {
                number: n,
                path: folder.join(format!("{n:02} Song {n}.flac")),
                tags: TrackTags {
                    title: format!("Song {n}"),
                    track: n,
                    ..Default::default()
                },
            })
            .collect(),
        format: "flac".into(),
        quality: "5".into(),
        secure: true,
        offset: 0,
        album: "Made Here".into(),
    };
    let notices = Arc::new(Mutex::new(Vec::new()));
    let run = |notices: &Arc<Mutex<Vec<RipNotice>>>| {
        let mut r = CdRipper::new();
        let n = notices.clone();
        // The tracks are copied in the order the job asks for: 3, then 1.
        let wanted: Vec<(u32, u64, u64)> = [3u32, 1]
            .iter()
            .map(|n| *ranges.iter().find(|r| r.0 == *n).unwrap())
            .collect();
        r.start(
            make_job(),
            Box::new(PcmRipSource::new(Box::new(MemoryCd(pcm.clone())), wanted)),
            move |x| n.lock().unwrap().push(x),
        );
        r.join();
        assert!(!r.running());
    };
    run(&notices);
    {
        let n = notices.lock().unwrap();
        let fin = n
            .iter()
            .find_map(|x| {
                if let RipNotice::Finished {
                    stopped,
                    message,
                    report_path,
                } = x
                {
                    Some((stopped, message.clone(), report_path.clone()))
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!fin.0);
        assert_eq!(fin.1, "");
        let done: Vec<_> = n
            .iter()
            .filter_map(|x| {
                if let RipNotice::TrackFinished(r) = x {
                    Some(r.clone())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(done.len(), 2);
        assert!(done[1].ok && !done[1].crc.is_empty() && done[1].unreadable == 0);
        let report = std::fs::read_to_string(fin.2.clone().expect("a report")).unwrap();
        assert!(
            report.contains("Track 01") && report.contains(&done[1].crc),
            "{report}"
        );
        // The text is wmp-core's: the same lines the 0.9 report had.
        for line in [
            "Format: ",
            "Reading: checked twice, drive offset 0 samples",
            "Track 01: ",
            "Track 03: ",
        ] {
            assert!(report.contains(line), "{line}: {report}");
        }
        let path = fin.2.unwrap();
        assert_eq!(path.parent().unwrap(), folder);
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            wmp_core::cd::report_file_name("Made Here")
        );
    }
    let one = folder.join("01 Song 1.flac");
    let three = folder.join("03 Song 3.flac");
    assert!(decode_pcm(&one) == pcm[..150 * 2352], "track 1 isn't exact");
    assert!(
        decode_pcm(&three) == pcm[375 * 2352..],
        "track 3 isn't exact"
    );
    assert!(!folder.join("01 Song 1.flac.part").exists());
    // A second copy keeps the first.
    notices.lock().unwrap().clear();
    run(&notices);
    assert!(folder.join("01 Song 1 (2).flac").exists());
    assert!(one.exists());
}

/// A source that sends a track forever (until stopped), the way a long disc would.
struct Endless {
    sent: u32,
    pending: std::collections::VecDeque<RipEvent>,
}
impl RipSource for Endless {
    fn next_event(&mut self, stop: &AtomicBool) -> Option<RipEvent> {
        if let Some(e) = self.pending.pop_front() {
            return Some(e);
        }
        if self.sent == 0 {
            self.sent = 1;
            return Some(RipEvent::Track(1));
        }
        if stop.load(Ordering::Acquire) {
            return None;
        }
        // The pacing of a real drive: a moment per piece.
        std::thread::sleep(std::time::Duration::from_millis(2));
        self.sent += 1;
        self.pending.push_back(RipEvent::Progress {
            number: 1,
            percent: (self.sent / 10).min(99),
        });
        Some(RipEvent::Pcm(vec![0u8; 64 * 1024]))
    }
}

// Was: tests/tst_core.cpp:ripperStopLeavesNothing
#[test]
fn ripper_stop_leaves_nothing() {
    init();
    let out = tempfile::tempdir().unwrap();
    let job = RipJob {
        tracks: vec![RipTrackJob {
            number: 1,
            path: out.path().join("01.flac"),
            tags: Default::default(),
        }],
        format: "flac".into(),
        quality: "8".into(),
        secure: true,
        offset: 0,
        album: String::new(),
    };
    let notices = Arc::new(Mutex::new(Vec::new()));
    let mut r = CdRipper::new();
    let n = notices.clone();
    r.start(
        job,
        Box::new(Endless {
            sent: 0,
            pending: Default::default(),
        }),
        move |x| n.lock().unwrap().push(x),
    );
    assert!(wait_until(|| notices
        .lock()
        .unwrap()
        .iter()
        .any(|x| matches!(x, RipNotice::TrackProgress { .. }))));
    r.stop();
    assert!(wait_until(|| notices
        .lock()
        .unwrap()
        .iter()
        .any(|x| matches!(x, RipNotice::Finished { .. }))));
    r.join();
    let n = notices.lock().unwrap();
    assert!(
        n.iter()
            .any(|x| matches!(x, RipNotice::Finished { stopped: true, .. }))
    );
    let left: Vec<_> = std::fs::read_dir(out.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}
