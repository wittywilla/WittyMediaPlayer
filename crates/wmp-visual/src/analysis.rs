// SPDX-License-Identifier: GPL-3.0-or-later
//! Listening: what the shader effects are told about the sound. The same numbers as
//! WittyVisualizer's `analysis.ts`, held to `tests/fixtures/analysis-golden.json` by a test.

use std::f64::consts::PI;

pub const FFT_SIZE: usize = 2048;
pub const SPECTRUM_BINS: usize = 512;
pub const WAVE_POINTS: usize = 512;
pub const HISTORY_ROWS: usize = 64;
/// Rows of the audio texture: spectrum, left wave, right wave, peaks, then the history.
pub const AUDIO_ROWS: usize = 4 + HISTORY_ROWS;
/// Rows a second, so the history holds one second on any screen.
pub const HISTORY_RATE: f64 = 64.0;
pub const MIN_BEAT_GAP: f64 = 0.24;
const LOW_HZ: f64 = 40.0;
const HIGH_HZ: f64 = 16000.0;

fn clamp01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}
fn byte_of(v: f64) -> u8 {
    (clamp01(v) * 255.0 + 0.5).floor() as u8
}

/// What one step of listening found.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    /// `SPECTRUM_BINS` wide, `AUDIO_ROWS` high, one byte each.
    pub texture: Vec<u8>,
    pub history_row: usize,
    /// How many history rows this step moved on.
    pub history_moved: usize,
    pub bass: f64,
    pub mid: f64,
    pub treble: f64,
    pub level: f64,
    pub beat: f64,
    pub beat_count: u32,
    pub beat_ages: [f64; 4],
    pub is_silent: bool,
}

impl Default for AudioFrame {
    fn default() -> Self {
        AudioFrame {
            texture: vec![0; SPECTRUM_BINS * AUDIO_ROWS],
            history_row: 0,
            history_moved: 0,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            level: 0.0,
            beat: 0.0,
            beat_count: 0,
            beat_ages: [60.0; 4],
            is_silent: true,
        }
    }
}

#[derive(Debug, Clone)]
struct Band {
    value: f64,
    peak: f64,
}

impl Band {
    fn new() -> Self {
        Band {
            value: 0.0,
            peak: 1e-4,
        }
    }
    fn update(&mut self, power: f64, dt: f64, sensitivity: f64) {
        let amp = power.sqrt();
        self.peak = amp.max(self.peak * (-dt / 6.0).exp()).max(0.0015);
        let target = clamp01((amp / self.peak) * sensitivity);
        let tau = if target > self.value { 0.02 } else { 0.2 };
        self.value += (target - self.value) * (1.0 - (-dt / tau).exp());
    }
}

#[derive(Debug, Clone)]
pub struct Analyzer {
    frame: AudioFrame,
    cos: Vec<f64>,
    sin: Vec<f64>,
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    mono: Vec<f64>,
    mags: Vec<f64>,
    smooth: Vec<f64>,
    peaks: Vec<f64>,
    bin_lo: Vec<f64>,
    bin_hi: Vec<f64>,
    rev: Vec<usize>,
    bass: Band,
    mid: Band,
    treble: Band,
    level: Band,
    lows: Vec<f64>,
    lows_at: Vec<f64>,
    lows_head: usize,
    history_due: f64,
    last_low: f64,
    last_low_input: f64,
    clock: f64,
    last_beat: f64,
    spec_peak: f64,
    rate: u32,
    beats: [f64; 4],
    /// How easily it hears the music, 0.25 to 2.
    pub sensitivity: f64,
    /// The least time between two beats.
    pub min_beat_gap: f64,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let n = FFT_SIZE;
        let bits = n.trailing_zeros() as usize;
        Analyzer {
            frame: AudioFrame::default(),
            cos: (0..n / 2)
                .map(|i| (2.0 * PI * i as f64 / n as f64).cos())
                .collect(),
            sin: (0..n / 2)
                .map(|i| (2.0 * PI * i as f64 / n as f64).sin())
                .collect(),
            window: (0..n)
                .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos())
                .collect(),
            re: vec![0.0; n],
            im: vec![0.0; n],
            mono: vec![0.0; n],
            mags: vec![0.0; n / 2],
            smooth: vec![0.0; SPECTRUM_BINS],
            peaks: vec![0.0; SPECTRUM_BINS],
            bin_lo: vec![0.0; SPECTRUM_BINS],
            bin_hi: vec![0.0; SPECTRUM_BINS],
            rev: (0..n)
                .map(|i| i.reverse_bits() >> (usize::BITS as usize - bits))
                .collect(),
            bass: Band::new(),
            mid: Band::new(),
            treble: Band::new(),
            level: Band::new(),
            lows: vec![0.0; 128],
            lows_at: vec![-100.0; 128],
            lows_head: 0,
            history_due: 0.0,
            last_low: 0.0,
            last_low_input: 0.0,
            clock: 0.0,
            last_beat: -10.0,
            spec_peak: 1e-3,
            rate: 0,
            beats: [60.0; 4],
            sensitivity: 1.0,
            min_beat_gap: MIN_BEAT_GAP,
        }
    }

    pub fn frame(&self) -> &AudioFrame {
        &self.frame
    }

    fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
        let hz_per_bin = rate as f64 / FFT_SIZE as f64;
        let top = HIGH_HZ.min(rate as f64 * 0.48);
        for i in 0..SPECTRUM_BINS {
            self.bin_lo[i] =
                (LOW_HZ * (top / LOW_HZ).powf(i as f64 / SPECTRUM_BINS as f64)) / hz_per_bin;
            self.bin_hi[i] =
                (LOW_HZ * (top / LOW_HZ).powf((i + 1) as f64 / SPECTRUM_BINS as f64)) / hz_per_bin;
        }
    }

    fn fft(&mut self) {
        let n = FFT_SIZE;
        for i in 0..n {
            let j = self.rev[i];
            if j > i {
                self.re.swap(i, j);
                self.im.swap(i, j);
            }
        }
        let mut size = 2;
        while size <= n {
            let (half, step) = (size / 2, n / size);
            let mut start = 0;
            while start < n {
                for k in 0..half {
                    let w = k * step;
                    let (a, b) = (start + k, start + k + half);
                    let tr = self.re[b] * self.cos[w] + self.im[b] * self.sin[w];
                    let ti = self.im[b] * self.cos[w] - self.re[b] * self.sin[w];
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
                start += size;
            }
            size *= 2;
        }
    }

    /// `left` and `right` hold `FFT_SIZE` samples, the newest last.
    pub fn process(&mut self, left: &[f32], right: &[f32], rate: u32, dt_sec: f64) {
        if rate != self.rate {
            self.set_rate(rate);
        }
        let dt = dt_sec.clamp(0.001, 0.25);
        self.clock += dt;
        let mut energy = 0.0;
        for i in 0..FFT_SIZE {
            let m = 0.5 * (left[i] as f64 + right[i] as f64);
            self.mono[i] = m;
            energy += m * m;
            self.re[i] = m * self.window[i];
            self.im[i] = 0.0;
        }
        self.fft();
        let norm = 4.0 / FFT_SIZE as f64;
        for i in 0..FFT_SIZE / 2 {
            self.mags[i] = self.re[i].hypot(self.im[i]) * norm;
        }
        self.frame.is_silent = energy / (FFT_SIZE as f64) < 1e-8;

        self.bands(dt);
        let silent = self.frame.is_silent;
        self.spectrum_row(dt, silent);
        self.waves(left, right);
        self.detect_beat(dt);

        self.frame.bass = self.bass.value;
        self.frame.mid = self.mid.value;
        self.frame.treble = self.treble.value;
        self.frame.level = self.level.value;
        self.frame.beat *= (-dt / 0.16).exp();
        for i in 0..4 {
            self.beats[i] += dt;
            self.frame.beat_ages[i] = self.beats[i];
        }
    }

    fn band_power(&self, from_hz: f64, to_hz: f64) -> f64 {
        let per = self.rate as f64 / FFT_SIZE as f64;
        let a = ((from_hz / per + 0.5).floor() as usize).max(1);
        let b = ((to_hz / per + 0.5).floor() as usize).min(FFT_SIZE / 2 - 1);
        (a..=b).map(|i| self.mags[i] * self.mags[i]).sum()
    }

    fn bands(&mut self, dt: f64) {
        let bass = self.band_power(20.0, 180.0);
        let mid = self.band_power(180.0, 2000.0);
        let treble = self.band_power(2000.0, 16000.0);
        let s = self.sensitivity;
        self.bass.update(bass, dt, s);
        self.mid.update(mid, dt, s);
        self.treble.update(treble, dt, s);
        self.level.update(bass + mid + treble, dt, s);
        self.last_low_input = bass;
    }

    fn spectrum_row(&mut self, dt: f64, silent: bool) {
        let w = SPECTRUM_BINS;
        let fall = 1.0 - (-dt / 0.14).exp();
        let mut top = 0.0f64;
        for i in 0..w {
            let (lo, hi) = (self.bin_lo[i], self.bin_hi[i]);
            let mut v = 0.0;
            if hi - lo < 1.0 {
                let c = (lo + hi) * 0.5;
                let i0 = c.floor() as usize;
                let t = c - i0 as f64;
                v = self.mags[i0] * (1.0 - t) + self.mags[(i0 + 1).min(FFT_SIZE / 2 - 1)] * t;
            } else {
                for k in (lo.floor() as usize)..(hi.ceil() as usize).min(FFT_SIZE / 2) {
                    v = v.max(self.mags[k]);
                }
            }
            let octave = i as f64 / w as f64 * (HIGH_HZ / LOW_HZ).log2();
            v *= 2f64.powf(octave * 0.5);
            top = top.max(v);
            self.re[i] = v;
        }
        self.spec_peak = top.max(self.spec_peak * (-dt / 8.0).exp()).max(0.002);
        let range_db = 52.0;
        self.history_due += dt * HISTORY_RATE;
        let moved = (self.history_due.floor() as usize).min(HISTORY_ROWS);
        self.history_due -= self.history_due.floor();
        self.frame.history_moved = moved;
        for i in 0..w {
            let db = if silent {
                -120.0
            } else {
                20.0 * (self.re[i].max(1e-9) / self.spec_peak).log10()
            };
            let target = clamp01(1.0 + db / range_db) * self.sensitivity.min(1.15);
            let mut s = self.smooth[i];
            s = if target > s {
                target
            } else {
                s + (target - s) * fall
            };
            self.smooth[i] = s;
            self.peaks[i] = s.max(self.peaks[i] - 0.35 * dt);
            self.frame.texture[i] = byte_of(s);
            self.frame.texture[3 * w + i] = byte_of(self.peaks[i]);
        }
        for _ in 0..moved {
            self.frame.history_row = (self.frame.history_row + 1) % HISTORY_ROWS;
            let to = (4 + self.frame.history_row) * w;
            self.frame.texture.copy_within(0..w, to);
        }
    }

    fn waves(&mut self, left: &[f32], right: &[f32]) {
        let w = SPECTRUM_BINS;
        let span = WAVE_POINTS * 2;
        let mut start = FFT_SIZE - span;
        let mut i = FFT_SIZE - span;
        while i > 1 && i > FFT_SIZE - span - 600 {
            if self.mono[i - 1] <= 0.0 && self.mono[i] > 0.0 {
                start = i;
                break;
            }
            i -= 1;
        }
        for i in 0..WAVE_POINTS {
            let at = start + i * 2;
            self.frame.texture[w + i] = byte_of(left[at] as f64 * 0.5 + 0.5);
            self.frame.texture[2 * w + i] = byte_of(right[at] as f64 * 0.5 + 0.5);
        }
    }

    fn detect_beat(&mut self, dt: f64) {
        let low = (self.last_low_input + 1e-6).log10() * 10.0;
        let jump = (low - self.last_low).max(0.0);
        self.last_low += (low - self.last_low) * (1.0 - (-dt / 0.03).exp());
        let (mut n, mut sum, mut sq) = (0usize, 0.0, 0.0);
        for i in 0..self.lows.len() {
            if self.clock - self.lows_at[i] > 1.5 {
                continue;
            }
            n += 1;
            sum += self.lows[i];
            sq += self.lows[i] * self.lows[i];
        }
        let mean = if n > 0 { sum / n as f64 } else { 0.0 };
        let spread = if n > 0 {
            (sq / n as f64 - mean * mean).max(0.0).sqrt()
        } else {
            0.0
        };
        self.lows[self.lows_head] = jump;
        self.lows_at[self.lows_head] = self.clock;
        self.lows_head = (self.lows_head + 1) % self.lows.len();
        let threshold = mean + (1.8 / self.sensitivity) * spread + 1.5 / self.sensitivity;
        if jump > threshold
            && low > -48.0
            && n > 6
            && self.clock - self.last_beat >= self.min_beat_gap
        {
            self.last_beat = self.clock;
            self.frame.beat = 1.0;
            self.frame.beat_count += 1;
            self.beats = [0.0, self.beats[0], self.beats[1], self.beats[2]];
        }
    }
}

#[cfg(test)]
pub(crate) mod synth {
    //! Generated music for tests (tests/synth.mjs): nothing here comes from a recording.
    use std::f64::consts::PI;

    pub fn song(t: f64, bpm: f64) -> (f64, f64) {
        let two = 2.0 * PI;
        let period = 60.0 / bpm;
        let beat = t / period;
        let since = t.max(0.0) % period;
        let kick = (two * (48.0 * since + (110.0 / 28.0) * (1.0 - (-since * 28.0).exp()))).sin()
            * (-since * 11.0).exp()
            * 0.9;
        let bar = ((beat / 4.0).floor() as i64).rem_euclid(4) as usize;
        let root = [55.0, 65.4, 49.0, 73.4][bar];
        let half = (beat * 2.0) % 1.0;
        let bass = (two * root * t).sin() * 0.2 * (0.6 + 0.4 * (-half * 3.0).exp());
        let chord = ((two * root * 4.0 * t).sin()
            + (two * root * 5.0 * t + 1.0).sin()
            + (two * root * 6.0 * t + 2.0).sin())
            * 0.07;
        let lead = (two * root * 12.0 * t + 3.0 * (two * 3.0 * t).sin()).sin()
            * 0.05
            * (0.5 + 0.5 * (two * beat / 8.0).sin());
        let hat = ((t * 91345.7).sin() * (t * 73123.3).sin() + (t * 40123.9).sin() * 0.5)
            * (-half * 18.0).exp()
            * 0.13;
        let (mut wash, mut wash_r) = (0.0, 0.0);
        for i in 0..18 {
            let hz = 90.0 * 1.3f64.powi(i);
            let swell = 0.5 + 0.5 * (t * (0.9 + i as f64 * 0.37) + i as f64 * 2.1).sin();
            let v =
                (two * hz * t + i as f64).sin() * swell * swell * 0.11 / (1.0 + i as f64 * 0.22);
            wash += v;
            wash_r += if i % 2 == 1 { v } else { -v * 0.6 };
        }
        let hiss = |x: f64| {
            let v = (x * 12345.678).sin() * 43758.5453;
            (v - v.floor() - 0.5) * 0.05
        };
        (
            kick + bass + chord + lead + hat * 0.7 + wash + hiss(t),
            kick + bass + chord * 0.8 - lead + hat + wash_r + hiss(t + 7.0),
        )
    }

    pub fn tone(hz: f64) -> impl Fn(f64) -> (f64, f64) {
        move |t| {
            let v = (2.0 * PI * hz * t).sin() * 0.5;
            (v, v)
        }
    }

    pub fn fill(
        source: &dyn Fn(f64) -> (f64, f64),
        t: f64,
        rate: u32,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let n = left.len();
        for i in 0..n {
            let (l, r) = source(t - (n - i) as f64 / rate as f64);
            left[i] = l as f32;
            right[i] = r as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    const RATE: u32 = 44100;

    struct Run {
        a: Analyzer,
        beats: Vec<f64>,
        bands: Vec<[f64; 4]>,
    }

    fn run(
        source: &dyn Fn(f64) -> (f64, f64),
        seconds: f64,
        fps: f64,
        rate: u32,
        setup: impl Fn(&mut Analyzer),
    ) -> Run {
        let mut a = Analyzer::new();
        setup(&mut a);
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        let (mut beats, mut bands, mut was) = (vec![], vec![], 0);
        let dt = 1.0 / fps;
        let mut t = 0.0;
        while t < seconds {
            fill(source, t, rate, &mut l, &mut r);
            a.process(&l, &r, rate, dt);
            if a.frame.beat_count != was {
                was = a.frame.beat_count;
                beats.push(t);
            }
            bands.push([a.frame.bass, a.frame.mid, a.frame.treble, a.frame.level]);
            t += dt;
        }
        Run { a, beats, bands }
    }

    fn quick(source: &dyn Fn(f64) -> (f64, f64), seconds: f64) -> Run {
        run(source, seconds, 60.0, RATE, |_| {})
    }

    fn mean(rows: &[[f64; 4]], key: usize, from: usize) -> f64 {
        let r = &rows[from..];
        r.iter().map(|x| x[key]).sum::<f64>() / r.len() as f64
    }

    fn strongest(row: &[u8]) -> (usize, u8) {
        row.iter()
            .enumerate()
            .fold((0, 0), |m, (i, &v)| if v > m.1 { (i, v) } else { m })
    }

    // Was: WittyVisualizer qt/tests/tst_visualizer.cpp:analysisMatchesTheWebVersion
    #[test]
    fn analysis_matches_the_web_version() {
        let golden: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/fixtures/analysis-golden.json")).unwrap();
        assert!(golden.len() > 4);
        let mut a = Analyzer::new();
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        let mut at = 0;
        let song120 = |t: f64| song(t, 120.0);
        for frame in 0..240 {
            fill(&song120, frame as f64 / 60.0, 48000, &mut l, &mut r);
            a.process(&l, &r, 48000, 1.0 / 60.0);
            if frame % 30 != 29 {
                continue;
            }
            let g = &golden[at];
            at += 1;
            let af = a.frame();
            let near = |x: f64, key: &str| {
                assert!(
                    (x - g[key].as_f64().unwrap()).abs() <= 0.01,
                    "{key} at frame {frame}: {x}"
                )
            };
            near(af.bass, "bass");
            near(af.mid, "mid");
            near(af.treble, "treble");
            near(af.level, "level");
            near(af.beat, "beat");
            assert_eq!(
                af.beat_count as i64,
                g["beatCount"].as_i64().unwrap(),
                "frame {frame}"
            );
            assert_eq!(
                af.history_row as i64,
                g["historyRow"].as_i64().unwrap(),
                "frame {frame}"
            );
            let check = |key: &str, row: usize, xs: &[usize]| {
                let want = g[key].as_array().unwrap();
                for (i, x) in xs.iter().enumerate() {
                    let got = af.texture[row * SPECTRUM_BINS + x] as i64;
                    assert!(
                        (got - want[i].as_i64().unwrap()).abs() <= 2,
                        "{key} at frame {frame}: {got}"
                    );
                }
            };
            check("spectrum", 0, &[8, 64, 128, 256, 384, 500]);
            check("left", 1, &[0, 100, 300, 500]);
            check("right", 2, &[0, 100, 300, 500]);
            check("peaks", 3, &[64, 256]);
        }
        assert_eq!(at, golden.len());
    }

    // Was: WittyVisualizer tests/analysis.test.mjs: bass, mids and treble each answer to their own part of the sound
    #[test]
    fn bass_mids_and_treble_each_answer_to_their_own_part_of_the_sound() {
        let (low, middle, high) = (
            quick(&tone(80.0), 1.5).bands,
            quick(&tone(800.0), 1.5).bands,
            quick(&tone(6000.0), 1.5).bands,
        );
        assert!(mean(&low, 0, 45) > 0.8);
        assert!(mean(&low, 2, 45) < mean(&low, 0, 45));
        assert!(mean(&middle, 1, 45) > 0.8);
        assert!(mean(&high, 2, 45) > 0.8);
    }

    // Was: tests/analysis.test.mjs: the spectrum puts a tone where it belongs, and nothing much elsewhere
    #[test]
    fn the_spectrum_puts_a_tone_where_it_belongs_and_nothing_much_elsewhere() {
        for hz in [100.0, 440.0, 2000.0, 8000.0] {
            let run = quick(&tone(hz), 0.8);
            let row = &run.a.frame.texture[..SPECTRUM_BINS];
            let place = (hz / 40.0f64).ln() / (16000.0f64 / 40.0).ln() * SPECTRUM_BINS as f64;
            let (at, best) = strongest(row);
            assert!(
                (at as f64 - place).abs() < 18.0,
                "{hz} Hz should be near bin {place}, is at {at}"
            );
            assert!(best > 200);
            let far = row[(at + SPECTRUM_BINS / 2) % SPECTRUM_BINS];
            assert!((far as f64) < best as f64 * 0.4);
        }
    }

    // Was: tests/analysis.test.mjs: beats land on the kicks, at the tempos music uses
    #[test]
    fn beats_land_on_the_kicks_at_the_tempos_music_uses() {
        for bpm in [80.0, 100.0, 120.0, 128.0, 140.0, 174.0] {
            let run = quick(&|t| song(t, bpm), 16.0);
            let period = 60.0 / bpm;
            let steady: Vec<f64> = run.beats.iter().cloned().filter(|t| *t > 2.0).collect();
            let expected = (16.0 - 2.0) / period;
            let fraction = steady.len() as f64 / expected;
            assert!(
                fraction > 0.8 && fraction < 1.2,
                "{bpm} BPM: {} beats, expected about {}",
                steady.len(),
                expected as i32
            );
            let near = steady
                .iter()
                .filter(|t| {
                    let off = ((**t % period) + period) % period;
                    off < 0.09 || off > period - 0.02
                })
                .count();
            assert!(
                near as f64 / steady.len() as f64 > 0.85,
                "{bpm} BPM: only {near} of {} on the kick",
                steady.len()
            );
        }
    }

    // Was: tests/analysis.test.mjs: beats hold up at a low frame rate
    #[test]
    fn beats_hold_up_at_a_low_frame_rate() {
        let run = run(&|t| song(t, 120.0), 16.0, 24.0, RATE, |_| {});
        let steady = run.beats.iter().filter(|t| **t > 2.0).count();
        assert!(
            steady > 22 && steady < 34,
            "{steady} beats in 14 seconds at 120 BPM"
        );
    }

    // Was: tests/analysis.test.mjs: silence and steady tones have no beats, and silence is still
    #[test]
    fn silence_and_steady_tones_have_no_beats_and_silence_is_still() {
        let quiet = quick(&|_| (0.0, 0.0), 4.0);
        assert!(quiet.beats.is_empty());
        assert!(quiet.a.frame.is_silent);
        assert!(quiet.bands.last().unwrap()[3] < 0.01);
        assert!(
            quiet.a.frame.texture[..SPECTRUM_BINS]
                .iter()
                .all(|v| *v == 0)
        );
        assert_eq!(
            quick(&tone(200.0), 4.0)
                .beats
                .iter()
                .filter(|t| **t > 1.0)
                .count(),
            0
        );
    }

    // Was: tests/analysis.test.mjs: a beat can never come faster than the limit, however hard the music tries
    #[test]
    fn a_beat_can_never_come_faster_than_the_limit_however_hard_the_music_tries() {
        let clicks = |t: f64| {
            let v = (-((t * 10.0) % 1.0) * 12.0).exp() * (2.0 * PI * 60.0 * t).sin() * 0.9;
            (v, v)
        };
        let fast = quick(&clicks, 6.0).beats;
        for w in fast.windows(2) {
            assert!(w[1] - w[0] >= MIN_BEAT_GAP - 1e-6);
        }
        let slow = run(&clicks, 6.0, 60.0, RATE, |a| a.min_beat_gap = 0.5).beats;
        for w in slow.windows(2) {
            assert!(w[1] - w[0] >= 0.5 - 1e-6);
        }
    }

    // Was: tests/analysis.test.mjs: a quiet recording moves things as much as a loud one
    #[test]
    fn a_quiet_recording_moves_things_as_much_as_a_loud_one() {
        let loud = quick(&|t| song(t, 120.0), 8.0).bands;
        let soft = quick(
            &|t| {
                let (l, r) = song(t, 120.0);
                (l * 0.03, r * 0.03)
            },
            8.0,
        )
        .bands;
        assert!((mean(&loud, 3, 240) - mean(&soft, 3, 240)).abs() < 0.1);
    }

    // Was: tests/analysis.test.mjs: the waves hold the stereo signal, lined up on a rising edge
    #[test]
    fn the_waves_hold_the_stereo_signal_lined_up_on_a_rising_edge() {
        let stereo = |t: f64| {
            (
                (2.0 * PI * 220.0 * t).sin() * 0.8,
                (2.0 * PI * 220.0 * t).sin() * 0.4,
            )
        };
        let run = quick(&stereo, 0.3);
        let tex = &run.a.frame.texture;
        let at = |row: usize, i: usize| tex[row * SPECTRUM_BINS + i] as f64 / 255.0 * 2.0 - 1.0;
        assert!(at(1, 0).abs() < 0.25);
        assert!(at(1, 8) > at(1, 0));
        for i in (0..WAVE_POINTS).step_by(37) {
            assert!((at(1, i) - at(2, i) * 2.0).abs() < 0.05);
        }
    }

    // Was: tests/analysis.test.mjs: a mono-sized or unusual sample rate still places notes correctly
    #[test]
    fn a_mono_sized_or_unusual_sample_rate_still_places_notes_correctly() {
        for rate in [22050u32, 48000, 96000] {
            let run = run(&tone(1000.0), 0.8, 60.0, rate, |_| {});
            let (at, _) = strongest(&run.a.frame.texture[..SPECTRUM_BINS]);
            let top = 16000f64.min(rate as f64 * 0.48);
            let want = (1000.0f64 / 40.0).ln() / (top / 40.0).ln() * SPECTRUM_BINS as f64;
            assert!(
                (at as f64 - want).abs() < 18.0,
                "{rate} Hz: at {at}, want {want}"
            );
        }
    }

    // Was: tests/analysis.test.mjs: history covers one second on any screen, slow or fast
    #[test]
    fn history_covers_one_second_on_any_screen_slow_or_fast() {
        for fps in [15.0, 24.0, 60.0, 144.0, 240.0] {
            let mut a = Analyzer::new();
            let (l, r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
            let mut rows = 0;
            for _ in 0..(fps * 2.0) as usize {
                a.process(&l, &r, RATE, 1.0 / fps);
                rows += a.frame.history_moved;
                assert!(a.frame.history_row < HISTORY_ROWS);
            }
            assert!(
                (rows as i64 - HISTORY_ROWS as i64 * 2).abs() <= 1,
                "{fps} fps: {rows} rows in two seconds"
            );
        }
    }

    // Was: tests/analysis.test.mjs: every new history row holds this moment
    #[test]
    fn every_new_history_row_holds_this_moment() {
        let mut a = Analyzer::new();
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        fill(&tone(440.0), 1.0, RATE, &mut l, &mut r);
        for _ in 0..12 {
            a.process(&l, &r, RATE, 1.0 / 15.0);
        }
        let t = &a.frame.texture;
        let at = (4 + a.frame.history_row) * SPECTRUM_BINS;
        for i in (0..SPECTRUM_BINS).step_by(41) {
            assert_eq!(t[at + i], t[i]);
        }
    }

    // Was: tests/tst_core.cpp:visualizerHearsTheMusicAndLeavesItAlone (the listening half: a
    // low pulse written to the tap as the audio thread would, and the analysis hears it)
    #[test]
    fn visualizer_hears_the_music_and_leaves_it_alone() {
        use crate::tap::{SampleTap, TapReader};
        let rate = 48000usize;
        let tap = SampleTap::new();
        tap.set_rate(rate as u32);
        // It costs nothing until it is turned on.
        tap.write(&[100; 64]);
        assert_eq!(tap.written(), 0);
        tap.set_enabled(true);
        let pulse = |i: usize| {
            let t = i as f64 / rate as f64;
            let since = t % 0.5;
            ((2.0 * PI * 70.0 * t).sin() * (-since * 9.0).exp() * 26000.0) as i16
        };
        let mut analyzer = Analyzer::new();
        let mut reader = TapReader::default();
        let (mut l, mut r) = (vec![0.0f32; FFT_SIZE], vec![0.0f32; FFT_SIZE]);
        let (mut at, mut loudest) = (0usize, 0.0f64);
        // Three seconds, in the steps of a 60 Hz picture, the sound arriving in device-sized chunks.
        for _ in 0..180 {
            let chunk: Vec<i16> = (at..at + 800).flat_map(|i| [pulse(i), pulse(i)]).collect();
            at += 800;
            tap.write(&chunk);
            assert!(tap.read(&mut reader, &mut l, &mut r));
            analyzer.process(&l, &r, tap.rate(), 0.016);
            loudest = loudest.max(analyzer.frame().bass);
        }
        assert!(loudest > 0.5, "the bass comes through: {loudest}");
        assert!(
            analyzer.frame().beat_count >= 3,
            "{} beats in 3 seconds",
            analyzer.frame().beat_count
        );
        // Turned off, the audio thread stops copying.
        tap.set_enabled(false);
        let before = tap.written();
        tap.write(&[5; 4000]);
        assert_eq!(tap.written(), before);
    }
}
