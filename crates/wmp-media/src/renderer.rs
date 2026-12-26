//! What shows a film by itself: a television's own player, which takes the coded picture and sound, decodes both on its
//! chip and keeps them together. The app hands one over in [`OpenOptions`](crate::OpenOptions); reading the file, its
//! tracks, subtitles, chapters and seeking stay this crate's. Whatever the renderer doesn't take is decoded here as
//! always, and so is everything without a picture.

use std::fmt::Debug;
use std::sync::{Arc, OnceLock};

/// The coded picture of a film.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// FFmpeg's name of the codec: `h264`, `hevc`, `av1`, `vp9`, `vp8`, `mpeg2video`, `mpeg4` and so on.
    pub codec: String,
    /// The codec's own number for its profile, below 0 when the file doesn't say, and the bits of each colour (0: not
    /// known).
    pub profile: i32,
    pub depth: u32,
    pub width: u32,
    pub height: u32,
    /// Pictures a second, or 0.
    pub rate: f64,
    /// The codec's set-up data in the form the samples have ([`Form`]).
    pub config: Vec<u8>,
    pub form: Form,
    pub hdr: Option<crate::Hdr>,
    /// BT.2020 colours.
    pub wide_colour: bool,
    pub full_range: bool,
    /// The brightest pixel and the brightest picture in cd/m2, 0 when the file doesn't say.
    pub light: (u32, u32),
    /// The screen it was made on: red, green, blue and white as x and y, then the darkest and the brightest in cd/m2.
    pub mastering: Option<[f64; 10]>,
}

/// How H.264 and HEVC samples are written. Other codecs have one form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Each part after a start code, as broadcasts have it, and the parameter sets before every key picture.
    StartCodes,
    /// As the file has it.
    AsStored,
}

/// The sound given with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// FFmpeg's name of the codec, or `pcm_s16le` for sound that was decoded here.
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    pub config: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Picture,
    Sound,
}

/// One coded picture, or a piece of sound.
#[derive(Clone, Copy, Debug)]
pub struct Sample<'a> {
    pub data: &'a [u8],
    /// Seconds of the film; when it is decoded can be unknown.
    pub shown: f64,
    pub decoded: Option<f64>,
    pub length: f64,
    pub key: bool,
}

/// What came of giving a sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Given {
    Taken,
    /// There is no room: [`Heard::Wants`] says when there is.
    Full,
    /// It can't be used, and is left out.
    Refused,
}

/// What a film says of itself, from any thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// Samples are taken from now on.
    Ready,
    Wants,
    /// It is at the place asked for last.
    There,
    /// It plays, or plays on after waiting.
    Moving,
    /// All it was given is played.
    Ended,
    Failed(String),
}

pub type Hears = Arc<dyn Fn(Heard) + Send + Sync>;

static SYSTEM: OnceLock<Arc<dyn Renderer>> = OnceLock::new();

/// Says once, before anything plays, that this device has a renderer: every film goes to it that
/// [`OpenOptions`](crate::OpenOptions) says nothing else about.
pub fn set_system(renderer: Arc<dyn Renderer>) {
    let _ = SYSTEM.set(renderer);
}

pub(crate) fn system() -> Option<Arc<dyn Renderer>> {
    SYSTEM.get().cloned()
}

pub trait Renderer: Send + Sync + Debug {
    fn takes_picture(&self, picture: &Picture) -> bool;
    /// Whether it decodes this sound itself. It is given as 16-bit PCM otherwise.
    fn takes_sound(&self, sound: &Sound) -> bool;
    /// The most channels of PCM it plays.
    fn channels(&self) -> usize {
        2
    }
    /// A film at its start, paused.
    fn open(
        &self,
        picture: &Picture,
        sound: Option<&Sound>,
        hears: Hears,
    ) -> Result<Arc<dyn Film>, String>;
}

/// A film a renderer shows. Nothing here waits but [`Film::close`].
pub trait Film: Send + Sync + Debug {
    /// Where the whole picture goes, in pixels of the window: left, top, right and bottom. It may reach past the edges.
    fn place(&self, frame: [f32; 4]);
    fn give(&self, track: Track, sample: Sample<'_>) -> Given;
    /// That was all of a track, until a seek.
    fn end(&self, track: Track);
    /// Forgets what it was given and goes to a time in seconds. The samples from the key picture before it on follow.
    fn seek(&self, sec: f64);
    fn pause(&self, paused: bool);
    fn speed(&self, speed: f64);
    /// 0 to 1.
    fn volume(&self, volume: f64);
    /// In seconds, below 0 while it isn't known.
    fn position(&self) -> f64;
    /// How many pictures were shown and left out, if it says.
    fn counts(&self) -> Option<(i64, i64)>;
    /// Ends it, and lets go of what it has. Nothing is heard of it after this, and all else does nothing.
    fn close(&self);
}

/// The parameter sets of a file's set-up data with start codes before them, and how many bytes each part's length has in
/// the samples. `None` when it is no such data (`avcC` and `hvcC`), as with samples that have start codes already.
pub(crate) fn start_codes(codec: &str, config: &[u8]) -> Option<(usize, Vec<u8>)> {
    let mut sets = Vec::new();
    // Reads `count` sets at `at`, and says where they end.
    let mut take = |mut at: usize, count: usize| -> Option<usize> {
        for _ in 0..count {
            let size = usize::from(u16::from_be_bytes([*config.get(at)?, *config.get(at + 1)?]));
            sets.extend_from_slice(&[0, 0, 0, 1]);
            sets.extend_from_slice(config.get(at + 2..at + 2 + size)?);
            at += 2 + size;
        }
        Some(at)
    };
    if *config.first()? != 1 {
        return None;
    }
    let length = match codec {
        "h264" => {
            let length = usize::from(*config.get(4)? & 3) + 1;
            let at = take(6, usize::from(*config.get(5)? & 31))?;
            take(at + 1, usize::from(*config.get(at)?))?;
            length
        }
        "hevc" => {
            let mut at = 23;
            for _ in 0..*config.get(22)? {
                let count = u16::from_be_bytes([*config.get(at + 1)?, *config.get(at + 2)?]);
                at = take(at + 3, usize::from(count))?;
            }
            usize::from(*config.get(21)? & 3) + 1
        }
        _ => return None,
    };
    Some((length, sets))
}

/// A sample whose parts have their lengths before them, with start codes in their place. `false` when it is damaged.
pub(crate) fn with_start_codes(sample: &[u8], length: usize, out: &mut Vec<u8>) -> bool {
    let mut rest = sample;
    while !rest.is_empty() {
        let Some((size, after)) = rest.split_at_checked(length) else {
            return false;
        };
        let size = size
            .iter()
            .fold(0usize, |all, byte| all << 8 | usize::from(*byte));
        let Some((part, after)) = after.split_at_checked(size) else {
            return false;
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(part);
        rest = after;
    }
    true
}

/// How much of a piece of AAC only says what it is, as broadcasts have it before every piece. The set-up data says the
/// same once.
pub(crate) fn adts(sample: &[u8]) -> usize {
    match sample {
        [0xff, second, ..] if second & 0xf6 == 0xf0 => {
            let long = if second & 1 == 1 { 7 } else { 9 };
            if sample.len() > long { long } else { 0 }
        }
        _ => 0,
    }
}

/// AAC's set-up data, for a sound whose file has none. `profile` is FFmpeg's.
pub(crate) fn aac_config(profile: i32, rate: u32, channels: u32) -> Option<Vec<u8>> {
    const RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    // The sound the high-efficiency kinds are built on has half the rate, and their second kind one channel.
    let (kind, rate, channels) = match profile {
        4 => (2, rate / 2, channels),
        28 => (2, rate / 2, 1),
        0..=3 => (profile as u8 + 1, rate, channels),
        _ => (2, rate, channels),
    };
    let rate = RATES.iter().position(|known| *known == rate)? as u8;
    let channels = match channels {
        1..=6 => channels as u8,
        8 => 7,
        _ => return None,
    };
    Some(vec![kind << 3 | rate >> 1, (rate & 1) << 7 | channels << 3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_up_data_becomes_parameter_sets_with_start_codes() {
        let avcc = [
            1, 100, 0, 40, 0xff, 0xe1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 3,
        ];
        let (length, sets) = start_codes("h264", &avcc).unwrap();
        assert_eq!(length, 4);
        assert_eq!(sets, [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3]);
        let mut hvcc = vec![1; 21];
        hvcc.extend([0xff, 1, 0x20, 0, 1, 0, 2, 0x40, 7]);
        assert_eq!(
            start_codes("hevc", &hvcc),
            Some((4, vec![0, 0, 0, 1, 0x40, 7]))
        );
        // Start codes already, and cut short.
        assert_eq!(start_codes("h264", &[0, 0, 0, 1, 0x67]), None);
        assert_eq!(start_codes("h264", &avcc[..9]), None);
    }

    #[test]
    fn a_sample_gets_start_codes_and_a_damaged_one_is_told() {
        let mut out = Vec::new();
        assert!(with_start_codes(
            &[0, 0, 0, 2, 9, 9, 0, 0, 0, 1, 8],
            4,
            &mut out
        ));
        assert_eq!(out, [0, 0, 0, 1, 9, 9, 0, 0, 0, 1, 8]);
        assert!(!with_start_codes(&[0, 0, 0, 5, 9], 4, &mut out));
    }

    #[test]
    fn aac_from_a_broadcast_is_said_once() {
        assert_eq!(adts(&[0xff, 0xf1, 0x4c, 0x80, 1, 0x1f, 0xfc, 5, 5]), 7);
        assert_eq!(adts(&[0x21, 0, 0, 0, 0, 0, 0, 0]), 0);
        // Low complexity, 48 kHz, stereo; and the kind that is built on half the rate.
        assert_eq!(aac_config(1, 48_000, 2), Some(vec![0x11, 0x90]));
        assert_eq!(aac_config(4, 48_000, 2), Some(vec![0x13, 0x10]));
        assert_eq!(aac_config(1, 12_345, 2), None);
    }
}
