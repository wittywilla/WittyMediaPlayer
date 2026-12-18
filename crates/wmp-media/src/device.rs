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
    let mut scratch: Vec<i16> = Vec::new();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let frames = data.len() / channels.max(1);
                scratch.resize(frames * 2, 0);
                let ts = info.timestamp();
                let latency = ts
                    .playback
                    .duration_since(&ts.callback)
                    .unwrap_or(Duration::ZERO);
                pull.pull(&mut scratch, latency);
                for (i, out) in data.chunks_exact_mut(channels).enumerate() {
                    let (l, r) = (scratch[i * 2], scratch[i * 2 + 1]);
                    match channels {
                        1 => out[0] = T::from_sample(((l as i32 + r as i32) / 2) as i16),
                        _ => {
                            out[0] = T::from_sample(l);
                            out[1] = T::from_sample(r);
                            for o in &mut out[2..] {
                                *o = T::from_sample(0i16);
                            }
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
    let (rate_tx, rate_rx) = mpsc::channel::<Result<u32, String>>();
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
            let cfg = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = rate_tx.send(Err(e.to_string()));
                    return;
                }
            };
            let format = cfg.sample_format();
            let config: cpal::StreamConfig = cfg.into();
            let _ = rate_tx.send(Ok(config.sample_rate.0));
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
    let rate = rate_rx
        .recv()
        .map_err(|_| "The sound device didn't answer.".to_string())??;
    let out = AudioOutput::new_device_output(rate);
    let _ = pull_tx.send(out.pull_handle());
    out.attach(stop_tx, thread);
    Ok(out)
}
