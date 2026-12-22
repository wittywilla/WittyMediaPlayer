//! The real sound device, through cpal. The stream lives on a thread of its own (some systems' streams can't move
//! between threads), which sleeps while the sound plays. Tests never come here: they use [`crate::NullSink`].
//!
//! The sound follows the system's usual output. When the one it plays on goes away (a headset unplugged, a screen
//! turned off), the stream is opened again on the next, in the layout the player already mixes to: every system
//! converts that for its device. With nothing to play for a while the stream is paused, and the device sleeps. On Linux
//! the sound server (PulseAudio, or PipeWire by the same protocol) is asked over its socket, with no library, and says
//! what speakers there are; ALSA is for computers without one. FreeBSD has OSS, Windows WASAPI, Apple's systems Core
//! Audio and Android AAudio.

use crate::audiooutput::{AudioOutput, PullHandle};
use crate::ff;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;
use wmp_core::say;
use wmp_core::words::tr;

/// The most speakers the player mixes for (7.1).
const MOST: u16 = 8;
/// How often a device is looked for while there is none.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// How often the usual device is looked at while playing.
const FOLLOW: Duration = Duration::from_secs(3);
/// How often sound is thrown away while there is no device.
const DRAIN: Duration = Duration::from_millis(50);

/// Tells the device thread that its stream is gone.
#[derive(Clone)]
struct Lost {
    flag: Arc<AtomicBool>,
    wake: mpsc::Sender<()>,
}

impl Lost {
    fn heard(&self, e: &cpal::Error) {
        match e.kind() {
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                if !self.flag.swap(true, Ordering::AcqRel) {
                    log::info!("the sound device is gone: {e}");
                    let _ = self.wake.send(());
                }
            }
            // Such as the system having moved the stream by itself.
            _ => log::debug!("audio device: {e}"),
        }
    }
}

/// Puts what the player mixed, `ring` samples a frame, in a device's buffer of `channels` a frame.
fn lay<T: SizedSample + FromSample<i16>>(
    mixed: &[i16],
    ring: usize,
    out: &mut [T],
    channels: usize,
) {
    for (frame, out) in mixed.chunks_exact(ring).zip(out.chunks_exact_mut(channels)) {
        if channels == 1 && ring > 1 {
            // Mixed to a pair at least, where FFmpeg's resampler didn't fold it to one.
            let both = i32::from(frame[0]) + i32::from(frame[1]);
            out[0] = T::from_sample((both / 2) as i16);
            continue;
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = T::from_sample(frame.get(i).copied().unwrap_or(0));
        }
    }
}

/// What is mixed, made into what a device takes when it won't have it as it is: another rate, or fewer speakers
/// (the device it took over from had them).
struct Fitted {
    remix: ff::Remix,
    ready: VecDeque<i16>,
    mixed: Vec<i16>,
    from: usize,
    /// Frames of the player's sound for each frame of the device's.
    step: f64,
}

impl Fitted {
    fn new(from_rate: u32, from: usize, to_rate: u32, to: usize) -> Option<Fitted> {
        Some(Fitted {
            remix: ff::Remix::new(from_rate, from, to_rate, to)?,
            ready: VecDeque::new(),
            mixed: Vec::new(),
            from,
            step: f64::from(from_rate) / f64::from(to_rate.max(1)),
        })
    }

    /// Fills `out`, `width` samples to a frame, taking mixed frames from `take` as they are needed.
    fn fill(&mut self, out: &mut [i16], width: usize, mut take: impl FnMut(&mut [i16])) {
        // The resampler holds a little back at first: a few goes are enough.
        for _ in 0..4 {
            let missing = out.len().saturating_sub(self.ready.len()) / width;
            if missing == 0 {
                break;
            }
            let need = (missing as f64 * self.step).ceil() as usize;
            self.mixed.resize(need * self.from, 0);
            take(&mut self.mixed);
            self.remix.push(&self.mixed, &mut self.ready);
        }
        for o in out.iter_mut() {
            *o = self.ready.pop_front().unwrap_or(0);
        }
    }
}

/// How many samples a frame the player mixes for a device of `channels`.
fn ring_of(channels: u16) -> usize {
    usize::from(channels.clamp(2, MOST))
}

fn build<T: SizedSample + FromSample<i16> + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    pull: PullHandle,
    lost: Lost,
    mix: Mix,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels.max(1));
    let mut scratch: Vec<i16> = Vec::new();
    // Samples to a frame as they are laid on the device.
    let width = mix.channels.min(channels.max(1));
    let mut fitted = (mix.rate != config.sample_rate || width != mix.channels)
        .then(|| Fitted::new(mix.rate, mix.channels, config.sample_rate, width))
        .flatten();
    let ring = if fitted.is_some() {
        width
    } else {
        mix.channels
    };
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::CallbackInfo| {
            scratch.resize(data.len() / channels * ring, 0);
            let ts = info.timestamp();
            let latency = ts.device.duration_since(ts.callback);
            match fitted.as_mut() {
                None => pull.pull(&mut scratch, latency),
                Some(f) => f.fill(&mut scratch, ring, |mixed| pull.pull(mixed, latency)),
            }
            lay(&scratch, ring, data, channels);
        },
        move |e| lost.heard(&e),
        None,
    )
}

/// What the player mixes: its rate, and samples to a frame. They stay as the first device had them.
#[derive(Clone, Copy)]
struct Mix {
    rate: u32,
    channels: usize,
}

/// Opens a stream, not yet started.
fn start(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    format: SampleFormat,
    pull: &PullHandle,
    lost: &Lost,
    mix: Mix,
) -> Result<cpal::Stream, String> {
    let (pull, lost) = (pull.clone(), lost.clone());
    let stream = match format {
        SampleFormat::I8 => build::<i8>(device, config, pull, lost, mix),
        SampleFormat::I16 => build::<i16>(device, config, pull, lost, mix),
        SampleFormat::I24 => build::<cpal::I24>(device, config, pull, lost, mix),
        SampleFormat::I32 => build::<i32>(device, config, pull, lost, mix),
        SampleFormat::U8 => build::<u8>(device, config, pull, lost, mix),
        SampleFormat::U16 => build::<u16>(device, config, pull, lost, mix),
        SampleFormat::U32 => build::<u32>(device, config, pull, lost, mix),
        SampleFormat::F32 => build::<f32>(device, config, pull, lost, mix),
        SampleFormat::F64 => build::<f64>(device, config, pull, lost, mix),
        other => {
            return Err(say!(
                "Unsupported sample format {other}",
                other = format_args!("{:?}", other)
            ));
        }
    }
    .map_err(|e| e.to_string())?;
    Ok(stream)
}

/// How many speakers to ask for, best first, where a device's usual layout is `usual` and it `offers` others.
///
/// The usual one is what the speakers are on every system but bare ALSA, whose usual is a pair whatever is plugged
/// in: there the widest is tried first. A device that offers more than eight takes anything and says nothing by it.
fn layouts(usual: u16, offers: &[u16], bare_alsa: bool) -> Vec<u16> {
    let usual = usual.min(MOST);
    let widest = offers.iter().copied().max().unwrap_or(usual);
    if bare_alsa && widest > usual && widest <= MOST {
        vec![widest, usual]
    } else {
        vec![usual]
    }
}

fn is_bare_alsa(host: &cpal::Host) -> bool {
    host.id().name().eq_ignore_ascii_case("alsa")
}

/// The first of the device's layouts that opens.
fn choose(
    host: &cpal::Host,
    device: &cpal::Device,
) -> Result<(cpal::StreamConfig, SampleFormat), String> {
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    let (rate, format) = (default.sample_rate(), default.sample_format());
    let offers: Vec<u16> = device
        .supported_output_configs()
        .map(|c| {
            c.filter(|c| c.sample_format() == format)
                .filter(|c| c.min_sample_rate() <= rate && rate <= c.max_sample_rate())
                .map(|c| c.channels())
                .collect()
        })
        .unwrap_or_default();
    let mut config = default.config();
    let layouts = layouts(default.channels(), &offers, is_bare_alsa(host));
    for (i, channels) in layouts.iter().enumerate() {
        config.channels = *channels;
        // The last is the device's own; whether that opens is found out by playing on it.
        let last = i + 1 == layouts.len();
        let opens = || {
            device
                .build_output_stream_raw(config, format, |_, _| {}, |_| {}, None)
                .is_ok()
        };
        if last || opens() {
            break;
        }
        log::info!("the sound device offers {channels} speakers and doesn't open with them");
    }
    Ok((config, format))
}

/// A stream on another device: as before if it will; else with its own speakers, and then its own rate too.
fn take_over(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    format: &mut SampleFormat,
    pull: &PullHandle,
    lost: &Lost,
    mix: Mix,
) -> Option<cpal::Stream> {
    let usual = device.default_output_config().ok()?;
    *format = usual.sample_format();
    let mut own_speakers = config;
    own_speakers.channels = usual.channels();
    [config, own_speakers, usual.config()]
        .into_iter()
        .find_map(|next| {
            start(device, next, *format, pull, lost, mix)
                .map_err(|e| log::debug!("the sound device doesn't open: {e}"))
                .ok()
        })
}

pub(crate) fn open() -> Result<Arc<AudioOutput>, String> {
    let (rate_tx, rate_rx) = mpsc::channel::<Result<(u32, usize), String>>();
    let (pull_tx, pull_rx) = mpsc::channel::<PullHandle>();
    let (started_tx, started_rx) = mpsc::channel::<Result<(), String>>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let lost = Lost {
        flag: Arc::default(),
        wake: stop_tx.clone(),
    };
    let thread = std::thread::Builder::new()
        .name("wmp-audio-device".into())
        .spawn(move || {
            let host = cpal::default_host();
            let chosen = host
                .default_output_device()
                .ok_or_else(|| tr("There is no sound output on this computer.").to_string())
                .and_then(|device| choose(&host, &device).map(|(c, f)| (device, c, f)));
            let (device, config, mut format) = match chosen {
                Ok(c) => c,
                Err(e) => {
                    let _ = rate_tx.send(Err(e));
                    return;
                }
            };
            let mix = Mix {
                rate: config.sample_rate,
                channels: ring_of(config.channels),
            };
            let _ = rate_tx.send(Ok((mix.rate, mix.channels)));
            let Ok(pull) = pull_rx.recv() else { return };
            let first = start(&device, config, format, &pull, &lost, mix)
                .and_then(|s| s.start().map_err(|e| e.to_string()).map(|()| s));
            // The device the stream is on.
            let mut on = device.id().ok();
            let mut stream = match first {
                Ok(s) => Some(s),
                Err(e) => {
                    let _ = started_tx.send(Err(e));
                    return;
                }
            };
            let _ = started_tx.send(Ok(()));
            let mut playing = true;
            // While there is no device, the sound is taken at its own pace all the same, so the picture goes on.
            let mut drained = std::time::Instant::now();
            let mut looked = std::time::Instant::now();
            loop {
                let resting = pull.resting();
                // Asleep while nothing plays; with a stream, a slow look at which device is the usual one; without,
                // a look for a device.
                let word = if resting {
                    stop_rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    stop_rx.recv_timeout(if stream.is_some() { FOLLOW } else { DRAIN })
                };
                if pull.stopped() || word == Err(RecvTimeoutError::Disconnected) {
                    return;
                }
                if lost.flag.swap(false, Ordering::AcqRel) {
                    stream = None;
                    drained = std::time::Instant::now();
                    looked = drained;
                }
                // What it is to do now, whatever the word was about.
                let play = !pull.resting();
                if let Some(open) = &stream
                    && play != playing
                {
                    let done = if play { open.start() } else { open.pause() };
                    if let Err(e) = done {
                        // Not every device can be paused. It is closed, and opened again when there is sound.
                        log::debug!("the sound device doesn't pause or go on: {e}");
                        stream = None;
                    }
                }
                playing = play;
                if !play {
                    continue;
                }
                if stream.is_some() {
                    // The usual device may change while the one in use stays plugged in: move over to it.
                    if looked.elapsed() < FOLLOW {
                        continue;
                    }
                    looked = std::time::Instant::now();
                    let Some(device) = host.default_output_device() else {
                        continue;
                    };
                    let id = device.id().ok();
                    if id.is_none() || id == on {
                        continue;
                    }
                    // Opened while the old one still plays, so there is next to no gap.
                    if let Some(next) = take_over(&device, config, &mut format, &pull, &lost, mix) {
                        stream = None;
                        match next.start() {
                            Ok(()) => (stream, on) = (Some(next), id),
                            Err(e) => log::debug!("the new sound device doesn't start: {e}"),
                        }
                    }
                    continue;
                }
                let due = drained.elapsed().min(LOOK_AGAIN);
                drained = std::time::Instant::now();
                let frames = (due.as_secs_f64() * f64::from(mix.rate)) as usize;
                let mut unheard = vec![0i16; frames * mix.channels];
                pull.pull(&mut unheard, Duration::ZERO);
                if looked.elapsed() < LOOK_AGAIN {
                    continue;
                }
                looked = drained;
                let Some(device) = host.default_output_device() else {
                    continue;
                };
                if let Some(next) = take_over(&device, config, &mut format, &pull, &lost, mix) {
                    match next.start() {
                        Ok(()) => (stream, on) = (Some(next), device.id().ok()),
                        Err(e) => log::debug!("the next sound device doesn't start: {e}"),
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let silent = |_| tr("The sound device didn't answer.").to_string();
    let (rate, channels) = rate_rx.recv().map_err(silent)??;
    let out = AudioOutput::new_device_output(rate, channels);
    let _ = pull_tx.send(out.pull_handle());
    out.attach(stop_tx, thread);
    started_rx.recv().map_err(silent)??;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_the_speakers_and_not_what_a_sound_server_would_take() {
        // A sound server or Windows says what the speakers are.
        assert_eq!(layouts(6, &[1, 2, 6, 8, 32], false), [6]);
        assert_eq!(layouts(2, &(1..=32).collect::<Vec<_>>(), false), [2]);
        // Bare ALSA: a surround card says two, and offers more.
        assert_eq!(layouts(2, &[2, 4, 6, 8], true), [8, 2]);
        assert_eq!(layouts(2, &(1..=64).collect::<Vec<_>>(), true), [2]);
        assert_eq!(layouts(2, &[], true), [2]);
        // More speakers than the player mixes for.
        assert_eq!(layouts(18, &[18], false), [8]);
    }

    #[test]
    fn frames_are_laid_on_any_number_of_speakers() {
        let mixed = [100i16, 300, -100, -300];
        let mut mono = [9i16; 2];
        lay(&mixed, 2, &mut mono, 1);
        assert_eq!(mono, [200, -200]);
        let mut pair = [9i16; 4];
        lay(&mixed, 2, &mut pair, 2);
        assert_eq!(pair, mixed);
        // Speakers the player has nothing for are silent, not whatever was in the buffer.
        let mut four = [9i16; 8];
        lay(&mixed, 2, &mut four, 4);
        assert_eq!(four, [100, 300, 0, 0, -100, -300, 0, 0]);
        assert_eq!((ring_of(1), ring_of(6), ring_of(12)), (2, 6, 8));
    }

    #[test]
    fn surround_folds_into_a_pair_and_another_rate_keeps_time() {
        crate::init();
        let play = |frame: &[i16]| {
            let mut fitted = Fitted::new(48000, frame.len(), 48000, 2).expect("swresample");
            let mut pair = [0i16; 512];
            fitted.fill(&mut pair, 2, |mixed| {
                for one in mixed.chunks_exact_mut(frame.len()) {
                    one.copy_from_slice(frame);
                }
            });
            [pair[510], pair[511]]
        };
        // The centre reaches both sides alike, the bass effects channel neither, and full scale stays in range.
        let [l, r] = play(&[0, 0, 10000, 0, 0, 0]);
        assert!(l > 0 && l == r);
        assert_eq!(play(&[0, 0, 0, 20000, 0, 0]), [0, 0]);
        assert!(play(&[i16::MAX; 6])[0] > 30000);
        let mut half = Fitted::new(48000, 2, 24000, 2).expect("swresample");
        let mut taken = 0;
        let mut out = vec![0i16; 2000];
        half.fill(&mut out, 2, |mixed| {
            taken += mixed.len() / 2;
            mixed.fill(100);
        });
        assert!((2000..=2100).contains(&taken), "{taken}");
    }

    #[test]
    fn a_lost_device_is_told_once_and_one_the_system_changed_not_at_all() {
        let (wake, woken) = mpsc::channel();
        let lost = Lost {
            flag: Arc::default(),
            wake,
        };
        lost.heard(&ErrorKind::DeviceChanged.into());
        assert!(woken.try_recv().is_err());
        lost.heard(&ErrorKind::DeviceNotAvailable.into());
        lost.heard(&ErrorKind::StreamInvalidated.into());
        assert!(woken.try_recv().is_ok());
        assert!(woken.try_recv().is_err());
        assert!(lost.flag.load(Ordering::Acquire));
    }
}
