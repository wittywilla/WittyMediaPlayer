// SPDX-License-Identifier: GPL-3.0-or-later
//! The loudness of each of a number of bands, spaced as ears hear them: the processor-drawn
//! pictures' spectrum, from the sample tap (`spectrumBands` in the old visualizer.cpp).

use std::f64::consts::PI;

/// An in-place radix-2 FFT. `re.len()` must be a power of two.
pub(crate) fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (sr, si) = (ang.cos() as f32, ang.sin() as f32);
        let mut i = 0;
        while i < n {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let (vr, vi) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                let (ur, ui) = (re[a], im[a]);
                re[a] = ur + vr;
                im[a] = ui + vi;
                re[b] = ur - vr;
                im[b] = ui - vi;
                let nr = wr * sr - wi * si;
                wi = wr * si + wi * sr;
                wr = nr;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// The loudness of each of `bands.len()` bands from 40 Hz to 16 kHz, each the same step up in
/// pitch, 0 to 1. `stereo` is interleaved 16-bit frames; `frames` should be a power of two.
pub fn spectrum_bands(stereo: &[i16], frames: usize, rate: u32, bands: &mut [f32]) {
    let frames = frames.min(stereo.len() / 2);
    if frames < 4 || !frames.is_power_of_two() {
        bands.fill(0.0);
        return;
    }
    let mut re = vec![0.0f32; frames];
    let mut im = vec![0.0f32; frames];
    for i in 0..frames {
        let mono = (stereo[i * 2] as f32 + stereo[i * 2 + 1] as f32) / 65536.0;
        let hann = 0.5 - 0.5 * (2.0 * PI * i as f64 / (frames - 1) as f64).cos() as f32;
        re[i] = mono * hann;
    }
    fft(&mut re, &mut im);
    let count = bands.len();
    let (low_hz, high_hz) = (40.0f64, 16000.0f64);
    let bin_hz = rate as f64 / frames as f64;
    for (b, out) in bands.iter_mut().enumerate() {
        let f0 = low_hz * (high_hz / low_hz).powf(b as f64 / count as f64);
        let f1 = low_hz * (high_hz / low_hz).powf((b + 1) as f64 / count as f64);
        let k0 = ((f0 / bin_hz).floor() as usize).clamp(1, frames / 2 - 1);
        let k1 = ((f1 / bin_hz).ceil() as usize).clamp(k0 + 1, frames / 2);
        let mut top = 0.0f32;
        for k in k0..k1 {
            top = top.max(re[k].hypot(im[k]));
        }
        // A full-scale tone reads about a quarter of the frame size here.
        let db = 20.0 * (top / (frames as f32 * 0.25)).max(1e-5).log10();
        *out = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: tests/tst_core.cpp:spectrumFindsTheTone
    #[test]
    fn spectrum_finds_the_tone() {
        let (frames, rate) = (1024usize, 44100.0f64);
        let mut s = vec![0i16; frames * 2];
        let mut strongest = |hz: f64| {
            for i in 0..frames {
                let v = (16000.0 * (2.0 * PI * hz * i as f64 / rate).sin()) as i16;
                s[i * 2] = v;
                s[i * 2 + 1] = v;
            }
            let mut bands = [0.0f32; 28];
            spectrum_bands(&s, frames, 44100, &mut bands);
            bands
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |m, (i, &b)| if b > m.1 { (i, b) } else { m })
                .0
        };
        let (low, mid, high) = (strongest(200.0), strongest(1000.0), strongest(8000.0));
        assert!(low < mid && mid < high, "{low} {mid} {high}");
        s.fill(0);
        let mut bands = [1.0f32; 28];
        spectrum_bands(&s, frames, 44100, &mut bands);
        assert!(bands.iter().all(|&b| b == 0.0));
    }

    #[test]
    fn the_transform_finds_a_tone_in_the_right_bin() {
        let n = 1024;
        let mut re: Vec<f32> = (0..n)
            .map(|i| (2.0 * PI * 37.0 * i as f64 / n as f64).sin() as f32)
            .collect();
        let mut im = vec![0.0f32; n];
        fft(&mut re, &mut im);
        let (at, best) = (0..n / 2)
            .map(|i| (i, re[i].hypot(im[i])))
            .fold((0, 0.0), |m, x| if x.1 > m.1 { x } else { m });
        assert_eq!(at, 37);
        assert!((best - 512.0).abs() < 1.0);
    }

    #[test]
    fn short_or_odd_input_reads_as_silence() {
        let mut bands = [1.0f32; 4];
        spectrum_bands(&[0; 6], 3, 48000, &mut bands);
        assert_eq!(bands, [0.0; 4]);
    }
}
