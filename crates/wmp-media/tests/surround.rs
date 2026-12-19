//! Surround sound: the player gives each speaker of the output its own channel, mixes down only when the output has
//! fewer speakers, and never makes up channels a source doesn't have. Every output here is a [`NullSink::manual`] one,
//! read by the test: nothing is ever heard.

mod common;

use common::*;
use ffm::format::{self, Sample, sample::Type as SampleType};
use ffm::{ChannelLayout, Rational, codec, encoder, frame};
use ffmpeg_next as ffm;
use std::path::Path;
use std::sync::Arc;
use wmp_media::{AudioOutput, MediaSource, NullSink, Player};

const RATE: usize = 48_000;
/// What each channel of a 5.1 clip plays: front left, front right, centre, low frequencies, then the two rear ones.
const TONES: [f64; 6] = [330.0, 523.0, 784.0, 80.0, 1175.0, 1568.0];

/// Three seconds of AC-3 in Matroska with a different tone on each of the six channels.
fn make_surround(path: &Path) {
    init();
    let mut out = format::output(path).expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let codec = encoder::find(codec::Id::AC3).expect("the ac3 encoder");
    let mut enc = codec::context::Context::new_with_codec(codec)
        .encoder()
        .audio()
        .unwrap();
    enc.set_rate(RATE as i32);
    enc.set_format(Sample::F32(SampleType::Planar));
    enc.set_channel_layout(ChannelLayout::_5POINT1);
    enc.set_bit_rate(448_000);
    enc.set_time_base(Rational(1, RATE as i32));
    if global {
        enc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut enc = enc.open_as(codec).expect("open ac3");
    let idx = {
        let mut st = out.add_stream(codec).unwrap();
        st.set_parameters(&enc);
        st.index()
    };
    out.write_header().expect("header");
    let tb = out.stream(idx).unwrap().time_base();
    let mut packet = codec::packet::Packet::empty();
    let size = 1536;
    for n in 0..(3 * RATE / size) {
        let mut a = frame::Audio::new(
            Sample::F32(SampleType::Planar),
            size,
            ChannelLayout::_5POINT1,
        );
        a.set_rate(RATE as u32);
        a.set_pts(Some((n * size) as i64));
        for (c, freq) in TONES.iter().enumerate() {
            for (i, v) in a.plane_mut::<f32>(c).iter_mut().enumerate() {
                let t = (n * size + i) as f64 / RATE as f64;
                *v = (0.4 * (2.0 * std::f64::consts::PI * freq * t).sin()) as f32;
            }
        }
        enc.send_frame(&a).unwrap();
        while enc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(idx);
            packet.rescale_ts(Rational(1, RATE as i32), tb);
            packet.write_interleaved(&mut out).unwrap();
        }
    }
    enc.send_eof().unwrap();
    while enc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(idx);
        packet.rescale_ts(Rational(1, RATE as i32), tb);
        packet.write_interleaved(&mut out).unwrap();
    }
    out.write_trailer().unwrap();
}

/// What an output of `channels` receives while `path` plays: about a second of its frames, interleaved.
fn heard(path: &Path, channels: usize) -> Vec<i16> {
    heard_at(path, channels, 1.0)
}

fn heard_at(path: &Path, channels: usize, speed: f64) -> Vec<i16> {
    let out: Arc<AudioOutput> = NullSink::manual(channels);
    let p = Player::new(out.clone());
    p.set_volume(1.0);
    p.open(MediaSource::File(path.to_path_buf()));
    p.set_speed(speed);
    let want = RATE * channels; // one second
    let mut got: Vec<i16> = Vec::new();
    let mut at = None;
    let ok = wait_until(|| {
        // Takes what is queued, as a device would, and keeps the sound from its first non-silent frame on.
        let queued = (out.queued_sec() * RATE as f64) as usize;
        if queued == 0 {
            return false;
        }
        let mut buf = vec![0i16; queued * channels];
        out.pull_for_test(&mut buf);
        if at.is_none() {
            at = buf
                .iter()
                .position(|s| *s != 0)
                .map(|i| i / channels * channels);
        }
        if let Some(from) = at {
            got.extend_from_slice(&buf[from..]);
            at = Some(0);
        }
        got.len() >= want + RATE * channels / 2
    });
    p.stop();
    assert!(ok, "sound arrives: {} samples", got.len());
    // Skips the first half second, where an encoder and a decoder are still settling.
    got[RATE * channels / 2..RATE * channels / 2 + want].to_vec()
}

fn channel(frames: &[i16], channels: usize, c: usize) -> Vec<f64> {
    frames
        .chunks_exact(channels)
        .map(|f| f64::from(f[c]))
        .collect()
}

/// How much of `freq` there is in `x` (the Goertzel measure, in the units of a squared amplitude).
fn power_at(x: &[f64], freq: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * freq / RATE as f64;
    let k = 2.0 * w.cos();
    let (mut a, mut b) = (0.0, 0.0);
    for v in x {
        let n = v + k * a - b;
        b = a;
        a = n;
    }
    (a * a + b * b - k * a * b) / x.len() as f64
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64).sqrt()
}

#[test]
fn a_surround_clip_gives_each_of_six_speakers_its_own_channel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("surround.mkv");
    make_surround(&path);
    assert_each_speaker_has_its_own_tone(&heard(&path, 6));
}

fn assert_each_speaker_has_its_own_tone(frames: &[i16]) {
    for (c, own) in TONES.iter().enumerate() {
        let x = channel(frames, 6, c);
        let mine = power_at(&x, *own);
        assert!(rms(&x) > 300.0, "channel {c} has sound");
        for (other, freq) in TONES.iter().enumerate().filter(|(o, _)| *o != c) {
            assert!(
                mine > 4.0 * power_at(&x, *freq),
                "channel {c} carries its own tone and not channel {other}'s"
            );
        }
    }
}

#[test]
fn a_surround_clip_on_two_speakers_is_mixed_down_to_both() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("surround.mkv");
    make_surround(&path);
    let frames = heard(&path, 2);
    for c in 0..2 {
        let x = channel(&frames, 2, c);
        assert!(rms(&x) > 300.0, "the {c} speaker has sound");
    }
    // The centre is in both fronts, and the front left is mostly in the left.
    let (l, r) = (channel(&frames, 2, 0), channel(&frames, 2, 1));
    assert!(power_at(&l, TONES[2]) > 0.0 && power_at(&r, TONES[2]) > 0.0);
    assert!(power_at(&l, TONES[0]) > 2.0 * power_at(&r, TONES[0]));
}

#[test]
fn a_stereo_clip_on_six_speakers_stays_on_the_front_pair() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mkv");
    make_clip(&clip, 3);
    let frames = heard(&clip, 6);
    for c in 0..2 {
        assert!(rms(&channel(&frames, 6, c)) > 300.0, "front {c} has sound");
    }
    for c in 2..6 {
        assert_eq!(
            rms(&channel(&frames, 6, c)),
            0.0,
            "channel {c} is not made up from a stereo source"
        );
    }
}

// Faster sound keeps its pitch and its six channels (the speed filter works on every channel of the output).
#[test]
fn surround_at_another_speed_keeps_every_channel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("surround.mkv");
    make_surround(&path);
    assert_each_speaker_has_its_own_tone(&heard_at(&path, 6, 1.5));
}
