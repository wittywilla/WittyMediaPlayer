//! Music beside the picture: a second, hidden audio stream (a slideshow's sound, a still's score) decoded on a thread
//! of its own and mixed into the same output as the main stream. It has no picture and no clock the picture follows:
//! it just plays, and starts over when it ends if asked.

use crate::audiooutput::AudioOutput;
use crate::formats::media_formats;
use crate::player::{ALLOWED_PROTOCOLS, MediaSource, open_options};
use ffm::format::context::StreamIo;
use ffm::software::resampling;
use ffm::{ChannelLayout, codec, format, frame, media};
use ffmpeg_next as ffm;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Generations for the output's music, so a new piece refuses what the old one still writes.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// One piece of music playing into an output.
pub struct Music {
    audio: Arc<AudioOutput>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Music {
    /// Starts playing `source` into `audio`, over and over when `looping`. Anything that can't be read is silent.
    pub fn play(audio: Arc<AudioOutput>, source: MediaSource, looping: bool) -> Music {
        crate::init();
        let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        audio.clear_music(generation);
        let stop = Arc::new(AtomicBool::new(false));
        let (a, s) = (audio.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("wmp-music".into())
            .spawn(move || run(&a, source, looping, generation, &s))
            .ok();
        Music {
            audio,
            stop,
            thread: Mutex::new(thread),
        }
    }

    /// Stops it and takes what it queued out of the output.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.audio
            .clear_music(GENERATION.fetch_add(1, Ordering::AcqRel) + 1);
        self.audio.wake();
        if let Some(t) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = t.join();
        }
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(
    audio: &Arc<AudioOutput>,
    source: MediaSource,
    looping: bool,
    generation: u64,
    stop: &Arc<AtomicBool>,
) {
    decode(source, looping, audio.sample_rate(), stop, |samples| {
        audio.write_music(samples, generation, stop)
    });
}

/// The most of a short sound that is kept, in seconds.
const SHORT: usize = 10;

/// A short sound out of the bytes of a file, as [`AudioOutput::chime`] takes it. Empty when it can't be read.
pub fn short_sound(audio: &AudioOutput, bytes: Vec<u8>) -> Vec<i16> {
    crate::init();
    let source = MediaSource::Stream {
        io: Box::new(std::io::Cursor::new(bytes)),
        name: "sound.wav".into(),
    };
    let rate = audio.sample_rate();
    let most = rate as usize * 2 * SHORT;
    let mut all = Vec::new();
    decode(source, false, rate, &Arc::default(), |samples| {
        all.extend_from_slice(samples);
        all.len() < most
    });
    all.truncate(most);
    all
}

/// Decodes sound to stereo at this rate, and hands it on until `write` has had enough.
fn decode(
    source: MediaSource,
    looping: bool,
    out_rate: u32,
    stop: &Arc<AtomicBool>,
    mut write: impl FnMut(&[i16]) -> bool,
) {
    let flag = stop.clone();
    let interrupt = move || flag.load(Ordering::Acquire);
    let input = match source {
        MediaSource::File(path) => format::input_with_interrupt_and_dictionary(
            &path,
            interrupt,
            open_options(media_formats(), ALLOWED_PROTOCOLS),
        )
        .ok(),
        MediaSource::Stream { io, name } => StreamIo::from_read_seek(io).ok().and_then(|io| {
            format::input_from_stream_with_interrupt(
                io,
                Some(&name),
                Some(open_options(media_formats(), "none")),
                interrupt,
            )
            .ok()
        }),
        MediaSource::Cd(_) => None,
    };
    let Some(mut input) = input else {
        log::debug!("the music could not be opened");
        return;
    };
    let Some(index) = input.streams().best(media::Type::Audio).map(|s| s.index()) else {
        return;
    };
    let Some(mut dec) = input
        .stream(index)
        .and_then(|s| codec::Context::from_parameters(s.parameters()).ok())
        .and_then(|c| c.decoder().audio().ok())
    else {
        return;
    };
    let mut swr: Option<(resampling::Context, format::Sample, u32, u16)> = None;
    let mut samples: Vec<i16> = Vec::new();
    let mut played_any = false;
    loop {
        let mut f = frame::Audio::empty();
        for (st, pkt) in input.packets() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            if st.index() != index || dec.send_packet(&pkt).is_err() {
                continue;
            }
            while dec.receive_frame(&mut f).is_ok() {
                if f.channel_layout().is_empty() {
                    f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
                }
                if swr.as_ref().is_none_or(|(_, fmt, rate, ch)| {
                    *fmt != f.format() || *rate != f.rate() || *ch != f.channels()
                }) {
                    match resampling::Context::get(
                        f.format(),
                        f.channel_layout(),
                        f.rate(),
                        format::Sample::I16(format::sample::Type::Packed),
                        ChannelLayout::STEREO,
                        out_rate,
                    ) {
                        Ok(ctx) => swr = Some((ctx, f.format(), f.rate(), f.channels())),
                        Err(_) => continue,
                    }
                }
                let Some((ctx, ..)) = swr.as_mut() else {
                    continue;
                };
                let mut out = crate::ff::room_for(ctx, &f);
                if ctx.run(&f, &mut out).is_err() || out.samples() == 0 {
                    continue;
                }
                samples.clear();
                samples.extend(
                    out.data(0)[..out.samples() * 4]
                        .chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]])),
                );
                played_any = true;
                if !write(&samples) {
                    return;
                }
            }
        }
        dec.flush();
        // Over again from the start, or done.
        if !looping || !played_any || stop.load(Ordering::Acquire) || input.seek(0, ..1).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_sound_is_read_and_what_is_none_is_silent() {
        let out = crate::NullSink::manual(2);
        assert!(short_sound(&out, b"no sound".to_vec()).is_empty());
        // A tenth of a second, 16-bit stereo at the output's rate.
        let (rate, frames) = (out.sample_rate(), out.sample_rate() / 10);
        let mut wav = b"RIFF".to_vec();
        wav.extend((frames * 4 + 36).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 2, 0]);
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 4).to_le_bytes());
        wav.extend([4, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend((frames * 4).to_le_bytes());
        wav.extend([5, 0].repeat(frames as usize * 2));
        let sound = short_sound(&out, wav);
        assert_eq!(sound.len(), frames as usize * 2);
        assert!(sound.iter().all(|s| *s == 5));
    }
}
