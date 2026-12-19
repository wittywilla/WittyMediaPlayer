//! The real sound device, through cpal. The stream lives on a thread of its own (some systems' streams can't move
//! between threads). Tests never come here: they use [`crate::NullSink`].

use crate::audiooutput::{AudioOutput, PullHandle};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

fn build<T: SizedSample + FromSample<i16> + Send + 'static>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    pull: PullHandle,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    // The ring has at least a stereo pair, so a mono device gets the two mixed.
    let ring = channels.clamp(2, 8);
    let mut scratch: Vec<i16> = Vec::new();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let frames = data.len() / channels.max(1);
                scratch.resize(frames * ring, 0);
                let ts = info.timestamp();
                let latency = ts
                    .playback
                    .duration_since(&ts.callback)
                    .unwrap_or(Duration::ZERO);
                pull.pull(&mut scratch, latency);
                for (i, out) in data.chunks_exact_mut(channels).enumerate() {
                    let frame = &scratch[i * ring..(i + 1) * ring];
                    if channels == 1 {
                        out[0] = T::from_sample(((frame[0] as i32 + frame[1] as i32) / 2) as i16);
                    } else {
                        for (o, s) in out.iter_mut().zip(frame) {
                            *o = T::from_sample(*s);
                        }
                    }
                }
            },
            |e| log::warn!("audio device: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

pub(crate) fn open() -> Result<Arc<AudioOutput>, String> {
    let (rate_tx, rate_rx) = mpsc::channel::<Result<(u32, usize), String>>();
    let (pull_tx, pull_rx) = mpsc::channel::<PullHandle>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("wmp-audio-device".into())
        .spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = rate_tx.send(Err("There is no sound output on this computer.".into()));
                return;
            };
            let default = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = rate_tx.send(Err(e.to_string()));
                    return;
                }
            };
            // The widest layout the device offers at its usual rate (up to 8 speakers), else its default.
            let rate = default.sample_rate();
            let widest = device.supported_output_configs().ok().and_then(|configs| {
                configs
                    .filter(|c| {
                        c.channels() <= 8
                            && c.channels() > default.channels()
                            && c.min_sample_rate() <= rate
                            && rate <= c.max_sample_rate()
                    })
                    .max_by_key(|c| c.channels())
                    .map(|c| c.with_sample_rate(rate))
            });
            let cfg = widest.unwrap_or(default);
            let format = cfg.sample_format();
            let config: cpal::StreamConfig = cfg.into();
            let _ = rate_tx.send(Ok((config.sample_rate.0, config.channels as usize)));
            let Ok(pull) = pull_rx.recv() else { return };
            let stream = match format {
                cpal::SampleFormat::F32 => build::<f32>(&device, &config, pull),
                cpal::SampleFormat::I16 => build::<i16>(&device, &config, pull),
                cpal::SampleFormat::U16 => build::<u16>(&device, &config, pull),
                other => Err(format!("Unsupported sample format {other:?}")),
            };
            match stream {
                Ok(s) => {
                    if let Err(e) = s.play() {
                        log::warn!("audio device: {e}");
                    }
                    // Hold the stream until told to stop.
                    let _ = stop_rx.recv();
                    drop(s);
                }
                Err(e) => log::warn!("audio device: {e}"),
            }
        })
        .map_err(|e| e.to_string())?;
    let (rate, channels) = rate_rx
        .recv()
        .map_err(|_| "The sound device didn't answer.".to_string())??;
    let out = AudioOutput::new_device_output(rate, channels);
    let _ = pull_tx.send(out.pull_handle());
    out.attach(stop_tx, thread);
    Ok(out)
}
