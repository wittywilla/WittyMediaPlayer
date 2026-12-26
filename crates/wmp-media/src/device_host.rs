//! The sound of a device whose speakers only the app's own program can reach, as on Vega OS (the Fire TVs that aren't
//! Android): the program says once how to play, and is asked for as long as there is something to hear.

use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use crate::audiooutput::{AudioOutput, PullHandle};

/// How long the sound handed over at a time is.
const PIECE: Duration = Duration::from_millis(20);

/// The way to the speakers.
pub trait Pulls: Send + Sync {
    /// Samples a second, and channels.
    fn shape(&self) -> (u32, usize) {
        (48_000, 2)
    }
    /// Plays frames of 16-bit samples, waiting until there is room for them. `false` when it can't for now.
    fn play(&self, samples: &[i16]) -> bool;
    /// How long it is until what is given now is heard.
    fn latency(&self) -> Duration;
    /// There is nothing to play for now, or there is again.
    fn rest(&self, resting: bool);
}

static SPEAKERS: OnceLock<Box<dyn Pulls>> = OnceLock::new();

/// Said before anything plays.
pub fn set_speakers(speakers: Box<dyn Pulls>) {
    let _ = SPEAKERS.set(speakers);
}

pub(crate) fn open() -> Result<Arc<AudioOutput>, String> {
    let speakers = SPEAKERS
        .get()
        .ok_or("This device has no speakers for the app.")?;
    let (rate, channels) = speakers.shape();
    let out = AudioOutput::new_device_output(rate, channels);
    let pull = out.pull_handle();
    let (stop, told) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("wmp-speakers".into())
        .spawn(move || {
            play(
                speakers.as_ref(),
                &pull,
                rate,
                out_channels(channels),
                &told,
            )
        })
        .map_err(|error| error.to_string())?;
    out.attach(stop, thread);
    Ok(out)
}

fn out_channels(channels: usize) -> usize {
    channels.clamp(2, crate::audiooutput::MAX_CHANNELS)
}

fn play(
    speakers: &dyn Pulls,
    pull: &PullHandle,
    rate: u32,
    channels: usize,
    told: &mpsc::Receiver<()>,
) {
    let frames = (f64::from(rate) * PIECE.as_secs_f64()) as usize;
    let mut piece = vec![0i16; frames * channels];
    while !pull.stopped() {
        if pull.resting() {
            speakers.rest(true);
            // Told when there is something to play, and when it ends.
            if told.recv().is_err() {
                break;
            }
            if pull.resting() {
                continue;
            }
            speakers.rest(false);
        }
        pull.pull(&mut piece, speakers.latency());
        if !speakers.play(&piece) {
            // Time goes on without speakers, as it does for the picture.
            std::thread::sleep(PIECE);
        }
    }
    speakers.rest(true);
}
