//! The equaliser for a film's sound: the web app's ten bands and presets, and a limiter at -1 dB while something is
//! boosted. It works as the sound leaves for the speakers, so a change is heard at once.

use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type};

use crate::audiooutput::MAX_CHANNELS;

/// The middle of each of the ten bands, in hertz. The first and the last are shelves.
pub const EQ_BANDS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
/// The most a band or the preamp turns up or down, in decibels.
pub const EQ_MAX_DB: f32 = 12.0;
/// The presets: what each is kept as, its name (to be translated), and its bands' decibels.
pub const EQ_PRESETS: [(&str, &str, [f32; 10]); 10] = [
    ("flat", "Flat", [0.0; 10]),
    (
        "bass",
        "More bass",
        [6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ),
    (
        "treble",
        "More treble",
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0],
    ),
    (
        "vocal",
        "Clear voices",
        [-2.0, -2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0],
    ),
    (
        "rock",
        "Rock",
        [4.0, 3.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0, 4.0],
    ),
    (
        "pop",
        "Pop",
        [-1.0, 0.0, 2.0, 3.0, 3.0, 1.0, 0.0, 0.0, 1.0, 1.0],
    ),
    (
        "classical",
        "Classical",
        [3.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
    ),
    (
        "jazz",
        "Jazz",
        [3.0, 2.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0],
    ),
    (
        "night",
        "Quiet room",
        [-4.0, -3.0, -1.0, 0.0, 1.0, 2.0, 1.0, 0.0, -2.0, -3.0],
    ),
    (
        "speech",
        "Speech",
        [-6.0, -4.0, -2.0, 1.0, 3.0, 4.0, 3.0, 2.0, 0.0, -3.0],
    ),
];

/// Decibels for each band, and for all of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Equalizer {
    pub gains: [f32; 10],
    pub preamp: f32,
}

impl Equalizer {
    /// Held to what the sliders can do; what isn't a number is nothing.
    pub(crate) fn sane(mut self) -> Self {
        let held = |v: f32| {
            if v.is_finite() {
                v.clamp(-EQ_MAX_DB, EQ_MAX_DB)
            } else {
                0.0
            }
        };
        self.gains = self.gains.map(held);
        self.preamp = held(self.preamp);
        self
    }
}

type Filter = DirectForm2Transposed<f32>;

/// The filters for one output.
pub(crate) struct Chain {
    pub set: Equalizer,
    bands: Vec<[Filter; MAX_CHANNELS]>,
    preamp: f32,
    boosted: bool,
    /// The limiter's gain, and how much of the way back to 1 it goes with each frame.
    held: f32,
    release: f32,
}

impl Chain {
    pub fn new(set: Equalizer, rate: u32) -> Chain {
        let bands = EQ_BANDS
            .iter()
            .zip(set.gains)
            .enumerate()
            .filter(|(_, (_, db))| db.abs() >= 0.05)
            .filter_map(|(i, (hertz, db))| {
                // The Q of a shelf with no bump; the peaks are as the web app's.
                let shelf = std::f32::consts::FRAC_1_SQRT_2;
                let (kind, q) = match i {
                    0 => (Type::LowShelf(db), shelf),
                    9 => (Type::HighShelf(db), shelf),
                    _ => (Type::PeakingEQ(db), 1.1),
                };
                let hertz = hertz.min(rate as f32 * 0.45);
                let made =
                    Coefficients::<f32>::from_params(kind, (rate as f32).hz(), hertz.hz(), q)
                        .ok()?;
                Some(std::array::from_fn(|_| Filter::new(made)))
            })
            .collect();
        Chain {
            set,
            bands,
            preamp: 10f32.powf(set.preamp / 20.0),
            boosted: set.preamp > 0.0 || set.gains.iter().any(|db| *db > 0.0),
            held: 1.0,
            release: 1.0 / (0.1 * rate as f32),
        }
    }

    /// Changes interleaved sound of this many channels, at this volume.
    pub fn run(&mut self, sound: &mut [i16], channels: usize, volume: f32) {
        const MOST: f32 = 0.891;
        let channels = channels.clamp(1, MAX_CHANNELS);
        for frame in sound.chunks_exact_mut(channels) {
            let mut now = [0.0f32; MAX_CHANNELS];
            let mut peak = 0.0f32;
            for (c, sample) in frame.iter().enumerate() {
                let mut v = f32::from(*sample) / 32768.0 * self.preamp;
                for band in &mut self.bands {
                    v = band[c].run(v);
                }
                now[c] = v;
                peak = peak.max(v.abs());
            }
            if self.boosted {
                self.held += (1.0 - self.held) * self.release;
                if peak * self.held > MOST {
                    self.held = MOST / peak;
                }
            }
            for (sample, v) in frame.iter_mut().zip(now) {
                *sample = (v * self.held * volume * 32768.0) as i16;
            }
        }
    }
}
