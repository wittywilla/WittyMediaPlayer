//! Making music as loud as the rest of it, from what its tags say about how loud it is. Nothing is measured here: a
//! file that says nothing plays as it is.

/// Which of a file's own numbers is followed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    /// Files play as they are.
    #[default]
    Off,
    /// Every file is as loud as the others.
    Track,
    /// Every album is as loud as the others, and its quiet pieces stay quiet.
    Album,
}

impl Level {
    pub(crate) fn number(self) -> u8 {
        self as u8
    }

    pub(crate) fn of(number: u8) -> Level {
        match number {
            1 => Level::Track,
            2 => Level::Album,
            _ => Level::Off,
        }
    }
}

/// One measure: how many decibels it should be louder, and its loudest sample, when that is said (1 is full scale).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gain {
    db: f64,
    peak: Option<f64>,
}

impl Gain {
    /// What samples are multiplied by. Never so much that the loudest of them would be cut off.
    fn factor(self) -> f32 {
        let wanted = 10f64.powf(self.db.clamp(-40.0, 40.0) / 20.0);
        let most = match self.peak {
            Some(peak) if peak > 0.0 => (1.0 / peak).max(1.0),
            _ => 1.0,
        };
        wanted.min(most) as f32
    }
}

/// What a file says about how loud it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loudness {
    track: Option<Gain>,
    album: Option<Gain>,
}

/// A number at the start of a tag: `-6.48 dB` is -6.48.
fn number(words: &str) -> Option<f64> {
    let words = words.trim();
    let end = words
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(words.len());
    words[..end].parse().ok().filter(|n: &f64| n.is_finite())
}

impl Loudness {
    /// Reads the tags `get` finds by name, whatever their case.
    pub fn of(get: impl Fn(&str) -> Option<String>) -> Loudness {
        let gain = |which: &str| {
            let db = get(&format!("replaygain_{which}_gain")).and_then(|w| number(&w));
            let peak = get(&format!("replaygain_{which}_peak")).and_then(|w| number(&w));
            // Opus counts in 256ths of a decibel, to a level 5 dB lower.
            let r128 = || {
                let q = number(&get(&format!("r128_{which}_gain"))?)?;
                Some(q / 256.0 + 5.0)
            };
            db.or_else(r128).map(|db| Gain { db, peak })
        };
        Loudness {
            track: gain("track"),
            album: gain("album"),
        }
    }

    /// What the file's samples are multiplied by. 1 when it says nothing.
    pub fn factor(&self, level: Level) -> f32 {
        let gain = match level {
            Level::Off => None,
            Level::Track => self.track.or(self.album),
            Level::Album => self.album.or(self.track),
        };
        gain.map_or(1.0, Gain::factor)
    }
}

/// Makes samples louder or quieter.
pub(crate) fn apply(samples: &mut [i16], factor: f32) {
    if (factor - 1.0).abs() < 1e-3 {
        return;
    }
    for s in samples {
        // A cast stops at the largest and smallest there is.
        *s = (f32::from(*s) * factor).round() as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(tags: &[(&str, &str)]) -> Loudness {
        Loudness::of(|name| {
            tags.iter()
                .find(|t| t.0.eq_ignore_ascii_case(name))
                .map(|t| t.1.to_string())
        })
    }

    #[test]
    fn the_tags_are_read_and_a_file_without_any_plays_as_it_is() {
        let said = of(&[
            ("REPLAYGAIN_TRACK_GAIN", "-6.02 dB"),
            ("REPLAYGAIN_ALBUM_GAIN", "-12.04 dB"),
        ]);
        assert!((said.factor(Level::Track) - 0.5).abs() < 0.001);
        assert!((said.factor(Level::Album) - 0.25).abs() < 0.001);
        assert_eq!(said.factor(Level::Off), 1.0);
        assert_eq!(of(&[]).factor(Level::Track), 1.0);
        let odd = of(&[("replaygain_track_gain", "loud")]);
        assert_eq!(odd.factor(Level::Track), 1.0);
    }

    #[test]
    fn one_number_stands_in_for_the_other() {
        let said = of(&[("replaygain_track_gain", "-6.02 dB")]);
        assert!((said.factor(Level::Album) - 0.5).abs() < 0.001);
    }

    #[test]
    fn louder_goes_only_as_far_as_the_loudest_sample_lets_it() {
        let room = of(&[
            ("replaygain_track_gain", "+12.04 dB"),
            ("replaygain_track_peak", "0.5"),
        ]);
        assert!((room.factor(Level::Track) - 2.0).abs() < 0.001);
        let unknown = of(&[("replaygain_track_gain", "+6 dB")]);
        assert_eq!(unknown.factor(Level::Track), 1.0);
        // Its peak is past full scale already: it may still be made quieter.
        let hot = of(&[
            ("replaygain_track_gain", "-6.02 dB"),
            ("replaygain_track_peak", "1.2"),
        ]);
        assert!((hot.factor(Level::Track) - 0.5).abs() < 0.001);
    }

    #[test]
    fn opus_counts_in_its_own_way() {
        let said = of(&[("R128_TRACK_GAIN", "-2816")]); // -11 dB, and 5 back
        assert!((said.factor(Level::Track) - 10f32.powf(-6.0 / 20.0)).abs() < 0.001);
    }

    #[test]
    fn samples_are_never_wrapped_round() {
        let mut s = [20000i16, -20000, 100];
        apply(&mut s, 2.0);
        assert_eq!(s, [i16::MAX, i16::MIN, 200]);
    }
}
