// SPDX-License-Identifier: GPL-3.0-or-later
//! The flash guard. Flashing can harm people with photosensitive epilepsy, so every picture goes
//! through this, and nothing can get around it.
//!
//! WCAG 2.3.1 calls a change a flash only if it is a pair of opposing swings of at least 10% of
//! the maximum relative luminance (or the equivalent in saturated red), and allows three a
//! second. Each tile of the picture remembers how dark it has lately been, may show at most that
//! plus a small dead band, and the memory rises slowly while falling is free. So a swing within
//! any third of a second is at most `dead_band + rise / 3`, which is under 0.1.
//!
//! The same rule as WittyVisualizer's `safety.ts`. The shader effects run it on the graphics
//! card (the "guard" pass in `shaders/passes.glsl`); [`FlashLimiter`] runs it on the processor
//! for the fallback pictures.

/// The two numbers of the rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuardLimits {
    /// How far above its memory a tile may show.
    pub dead_band: f32,
    /// How fast the memory may climb, in light per second.
    pub rise: f32,
}

/// The usual limits.
pub const GUARD: GuardLimits = GuardLimits {
    dead_band: 0.04,
    rise: 0.15,
};
/// Calm mode's, tighter.
pub const GUARD_CALM: GuardLimits = GuardLimits {
    dead_band: 0.02,
    rise: 0.05,
};

/// A colour's light as the rule counts it, from screen values 0 to 1, with saturated red
/// counted the way the guideline counts it.
pub fn flash_metric(r: f32, g: f32, b: f32) -> f32 {
    let lr = r.max(0.0).powf(2.2);
    let lg = g.max(0.0).powf(2.2);
    let lb = b.max(0.0).powf(2.2);
    let lum = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
    let sum = lr + lg + lb;
    let red = if sum > 0.0 && lr / sum >= 0.8 {
        (lr - lg - lb) * 1.6
    } else {
        0.0
    };
    lum.max(red)
}

/// One tile's guard, as a pure function (`FlashGuard` in safety.ts).
#[derive(Debug, Clone)]
pub struct FlashGuard {
    memory: f32,
    pub limits: GuardLimits,
}

impl FlashGuard {
    pub fn new(limits: GuardLimits) -> Self {
        FlashGuard {
            memory: 0.0,
            limits,
        }
    }

    /// Takes this frame's brightness and gives what to multiply its light by.
    pub fn step(&mut self, metric: f32, dt: f32) -> f32 {
        self.memory = metric.min(self.memory + self.limits.rise * dt);
        let allowed = self.memory + self.limits.dead_band;
        if metric > allowed {
            allowed / metric
        } else {
            1.0
        }
    }
}

/// WCAG's definition, for checking a recording of the screen: how many flashes (pairs of
/// opposing swings of at least 0.1, where the darker side is under 0.8) there are in the worst
/// second. One brightness per frame, with the frame times in seconds.
pub fn worst_flashes_per_second(values: &[f64], times: &[f64]) -> u32 {
    if values.is_empty() {
        return 0;
    }
    let big = |a: f64, b: f64| (a - b).abs() >= 0.1 && a.min(b) < 0.8;
    let mut swings: Vec<f64> = Vec::new();
    let (mut low, mut high, mut dir) = (values[0], values[0], 0i32);
    for i in 1..values.len() {
        let v = values[i];
        if dir >= 0 && v > high {
            high = v;
        }
        if dir <= 0 && v < low {
            low = v;
        }
        if dir >= 0 && big(high, v) && v < high {
            swings.push(times[i]);
            dir = -1;
            low = v;
        } else if dir <= 0 && big(low, v) && v > low {
            swings.push(times[i]);
            dir = 1;
            high = v;
        }
    }
    let mut worst = 0;
    for i in 0..swings.len() {
        let mut n = 0;
        let mut j = i;
        while j < swings.len() && swings[j] - swings[i] < 1.0 {
            n += 1;
            j += 1;
        }
        worst = worst.max(n / 2);
    }
    worst
}

const TILES_X: usize = 16;
const TILES_Y: usize = 9;

/// The rule on the processor. Each tile of the picture remembers how dark it has lately been.
#[derive(Debug, Clone)]
pub struct FlashLimiter {
    dead_band: f32,
    rise: f32,
    memory: Vec<f32>,
}

impl FlashLimiter {
    pub fn new(dead_band: f32, rise: f32) -> Self {
        FlashLimiter {
            dead_band,
            rise,
            memory: vec![0.0; TILES_X * TILES_Y],
        }
    }

    pub fn with_limits(limits: GuardLimits) -> Self {
        Self::new(limits.dead_band, limits.rise)
    }

    pub fn set_limits(&mut self, dead_band: f32, rise: f32) {
        self.dead_band = dead_band;
        self.rise = rise;
    }

    pub fn reset(&mut self) {
        self.memory.fill(0.0);
    }

    /// A colour's light as the rule counts it, from 0 to 255 values.
    pub fn light_of(r: u8, g: u8, b: u8) -> f32 {
        let t = linear_table();
        let (lr, lg, lb) = (t[r as usize], t[g as usize], t[b as usize]);
        let light = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
        let sum = lr + lg + lb;
        let red = if sum > 0.0 && lr / sum >= 0.8 {
            (lr - lg - lb) * 1.6
        } else {
            0.0
        };
        light.max(red)
    }

    /// Takes an RGBA picture (`width * height * 4` bytes) and dims the tiles that would flash.
    /// Alpha is left alone. Pictures smaller than the tile grid are left as they are.
    pub fn apply(&mut self, pixels: &mut [u8], width: usize, height: usize, dt: f64) {
        if width < TILES_X || height < TILES_Y || pixels.len() < width * height * 4 {
            return;
        }
        let mut scales = [[256i32; TILES_X]; TILES_Y];
        let mut any = false;
        for ty in 0..TILES_Y {
            let (y0, y1) = (ty * height / TILES_Y, (ty + 1) * height / TILES_Y);
            for tx in 0..TILES_X {
                let (x0, x1) = (tx * width / TILES_X, (tx + 1) * width / TILES_X);
                // A sample every few pixels is plenty to know how bright a tile is.
                let mut sum = 0.0f32;
                let mut count = 0u32;
                let mut y = y0;
                while y < y1 {
                    let mut x = x0;
                    while x < x1 {
                        let at = (y * width + x) * 4;
                        sum += Self::light_of(pixels[at], pixels[at + 1], pixels[at + 2]);
                        count += 1;
                        x += 3;
                    }
                    y += 3;
                }
                let light = if count > 0 { sum / count as f32 } else { 0.0 };
                let memory = &mut self.memory[ty * TILES_X + tx];
                *memory = light.min(*memory + self.rise * dt as f32);
                let allowed = *memory + self.dead_band;
                // The sum was of light, the picture is in screen values.
                scales[ty][tx] = if light <= allowed {
                    256
                } else {
                    (((allowed / light) as f64).powf(1.0 / 2.2) * 256.0) as i32
                };
                any = any || scales[ty][tx] < 256;
            }
        }
        if !any {
            return;
        }
        // Each corner takes the darkest of the tiles that meet there, and a tile blends between
        // its corners: no visible edges, and no tile brighter than it is allowed.
        let mut corners = [[256i32; TILES_X + 1]; TILES_Y + 1];
        for (cy, row) in corners.iter_mut().enumerate() {
            for (cx, corner) in row.iter_mut().enumerate() {
                let mut least = 256;
                for ty in cy.saturating_sub(1)..=cy.min(TILES_Y - 1) {
                    for tx in cx.saturating_sub(1)..=cx.min(TILES_X - 1) {
                        least = least.min(scales[ty][tx]);
                    }
                }
                *corner = least;
            }
        }
        for ty in 0..TILES_Y {
            let (y0, y1) = (ty * height / TILES_Y, (ty + 1) * height / TILES_Y);
            for tx in 0..TILES_X {
                let (a, b, c, d) = (
                    corners[ty][tx],
                    corners[ty][tx + 1],
                    corners[ty + 1][tx],
                    corners[ty + 1][tx + 1],
                );
                if a == 256 && b == 256 && c == 256 && d == 256 {
                    continue;
                }
                let (x0, x1) = (tx * width / TILES_X, (tx + 1) * width / TILES_X);
                for y in y0..y1 {
                    let dy = (y - y0) as i32;
                    let span_y = (y1 - y0) as i32;
                    let left = a + (c - a) * dy / span_y;
                    let right = b + (d - b) * dy / span_y;
                    for x in x0..x1 {
                        let scale = left + (right - left) * (x - x0) as i32 / (x1 - x0) as i32;
                        let at = (y * width + x) * 4;
                        for k in 0..3 {
                            pixels[at + k] = ((pixels[at + k] as i32 * scale) >> 8) as u8;
                        }
                    }
                }
            }
        }
    }
}

fn linear_table() -> &'static [f32; 256] {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = (i as f64 / 255.0).powf(2.2) as f32;
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FPS: f64 = 60.0;

    /// Plays a brightness signal through the guard and gives what the screen would show.
    fn through(
        signal: impl Fn(f64) -> f64,
        seconds: f64,
        limits: GuardLimits,
    ) -> (Vec<f64>, Vec<f64>) {
        let mut g = FlashGuard::new(limits);
        let (mut values, mut times) = (vec![], vec![]);
        let frames = (seconds * FPS) as usize;
        for f in 0..frames {
            let t = f as f64 / FPS;
            let m = signal(t);
            values.push(m * g.step(m as f32, (1.0 / FPS) as f32) as f64);
            times.push(t);
        }
        (values, times)
    }

    fn square(hz: f64, low: f64, high: f64) -> impl Fn(f64) -> f64 {
        move |t| if (t * hz) % 1.0 < 0.5 { high } else { low }
    }

    // Was: WittyVisualizer tests/safety.test.mjs: the counter itself recognises a flash when it sees one
    #[test]
    fn the_counter_itself_recognises_a_flash_when_it_sees_one() {
        let (mut t, mut v) = (vec![], vec![]);
        for f in 0..240 {
            t.push(f as f64 / FPS);
            v.push(square(8.0, 0.02, 0.9)(f as f64 / FPS));
        }
        assert_eq!(worst_flashes_per_second(&v, &t), 8);
        let small: Vec<f64> = v.iter().map(|x| x * 0.05).collect();
        assert_eq!(
            worst_flashes_per_second(&small, &t),
            0,
            "a small change is not a flash"
        );
    }

    // Was: tests/safety.test.mjs: the limits are small enough to keep any fast swing under a flash, by the sums
    #[test]
    fn the_limits_are_small_enough_to_keep_any_fast_swing_under_a_flash_by_the_sums() {
        for g in [GUARD, GUARD_CALM] {
            assert!(g.dead_band + g.rise / 3.0 < 0.1);
        }
    }

    // Was: tests/safety.test.mjs: no strobe gets through at any rate, from any level
    #[test]
    fn no_strobe_gets_through_at_any_rate_from_any_level() {
        for limits in [GUARD, GUARD_CALM] {
            for hz in [
                1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 25.0, 30.0,
            ] {
                for (low, high) in [(0.0, 1.0), (0.02, 0.9), (0.1, 0.4), (0.3, 0.75), (0.5, 1.0)] {
                    let (values, times) = through(square(hz, low, high), 8.0, limits);
                    let n = worst_flashes_per_second(&values, &times);
                    assert!(
                        n <= 3,
                        "{hz} Hz between {low} and {high}: {n} flashes in a second"
                    );
                }
            }
        }
    }

    // Was: tests/safety.test.mjs: sudden flashes, random bursts and beats followed by darkness get through no better
    #[test]
    fn sudden_flashes_random_bursts_and_beats_followed_by_darkness_get_through_no_better() {
        let mut seed: u64 = 7;
        let mut rnd = move || {
            seed = (seed * 16807) % 2147483647;
            seed as f64 / 2147483647.0
        };
        let bursts: Vec<f64> = (0..2000).map(|_| rnd()).collect();
        let random = |t: f64| bursts[(t * 30.0).floor() as usize % bursts.len()];
        let (values, times) = through(random, 20.0, GUARD);
        assert!(worst_flashes_per_second(&values, &times) <= 3);
        let pulses = |t: f64| 0.05 + 0.9 * (-((t * 4.0) % 1.0) * 9.0).exp();
        let (values, times) = through(pulses, 20.0, GUARD);
        assert!(worst_flashes_per_second(&values, &times) <= 3);
    }

    // Was: tests/safety.test.mjs: a low frame rate does not open a gap in the guard
    #[test]
    fn a_low_frame_rate_does_not_open_a_gap_in_the_guard() {
        for fps in [15.0, 24.0, 30.0, 144.0] {
            let mut g = FlashGuard::new(GUARD);
            let (mut v, mut ts) = (vec![], vec![]);
            for f in 0..(fps * 8.0) as usize {
                let t = f as f64 / fps;
                let m = square(5.0, 0.02, 0.9)(t);
                v.push(m * g.step(m as f32, (1.0 / fps) as f32) as f64);
                ts.push(t);
            }
            assert!(worst_flashes_per_second(&v, &ts) <= 3, "{fps} fps");
        }
    }

    // Was: tests/safety.test.mjs: a steady picture is left alone once it has risen
    #[test]
    fn a_steady_picture_is_left_alone_once_it_has_risen() {
        let (values, _) = through(|_| 0.2, 3.0, GUARD);
        assert!(*values.last().unwrap() > 0.195);
    }

    // Was: tests/safety.test.mjs: falling needs no help, and the rise afterwards is slow
    #[test]
    fn falling_needs_no_help_and_the_rise_afterwards_is_slow() {
        let step = |t: f64| {
            if t < 4.0 {
                0.5
            } else if t < 5.0 {
                0.02
            } else {
                0.5
            }
        };
        let (values, times) = through(step, 7.0, GUARD);
        let at = |s: f64| values[times.iter().position(|t| *t >= s).unwrap()];
        assert!(at(4.1) <= 0.03);
        assert!(at(5.2) < 0.12, "not straight back up");
        assert!(at(6.9) > at(5.2));
    }

    // Was: tests/safety.test.mjs: small movement below the flash size passes through untouched
    #[test]
    fn small_movement_below_the_flash_size_passes_through_untouched() {
        let wobble = |t: f64| 0.2 + 0.015 * (t * 2.0 * std::f64::consts::PI * 6.0).sin();
        let (values, _) = through(wobble, 6.0, GUARD);
        let tail = &values[values.len() - 60..];
        let max = tail.iter().cloned().fold(f64::MIN, f64::max);
        let min = tail.iter().cloned().fold(f64::MAX, f64::min);
        assert!(max - min > 0.02, "the movement is still there");
    }

    // Was: tests/safety.test.mjs: saturated red counts for more, as the guideline says
    #[test]
    fn saturated_red_counts_for_more_as_the_guideline_says() {
        assert!(flash_metric(1.0, 0.0, 0.0) > flash_metric(0.0, 0.0, 1.0));
        assert!(flash_metric(1.0, 0.0, 0.0) >= 1.5);
        assert!((flash_metric(1.0, 1.0, 1.0) - 1.0).abs() < 0.001);
        assert_eq!(flash_metric(0.0, 0.0, 0.0), 0.0);
    }

    fn solid(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            v.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        v
    }

    fn centre_light(img: &[u8], w: usize, h: usize) -> f64 {
        let at = ((h / 2) * w + w / 2) * 4;
        FlashLimiter::light_of(img[at], img[at + 1], img[at + 2]) as f64
    }

    // Was: tests/tst_core.cpp:flashLimiterHoldsStrobes
    #[test]
    fn flash_limiter_holds_strobes() {
        let frame = 1.0 / 30.0;
        let (w, h) = (320, 180);
        for colour in [[255, 255, 255], [255, 0, 0], [47, 214, 192]] {
            let mut limiter = FlashLimiter::new(GUARD.dead_band, GUARD.rise);
            let (mut shown, mut times) = (vec![], vec![]);
            for i in 0..300 {
                // fifteen flashes a second, the whole picture
                let mut img = solid(w, h, if i % 2 == 1 { colour } else { [0, 0, 0] });
                limiter.apply(&mut img, w, h, frame);
                shown.push(centre_light(&img, w, h));
                times.push(i as f64 * frame);
            }
            let worst = worst_flashes_per_second(&shown, &times);
            assert!(worst <= 3, "{worst} flashes a second of {colour:?}");
        }
        // The way this is counted does see a strobe, when nothing holds it.
        let raw: Vec<f64> = (0..300)
            .map(|i| if i % 2 == 1 { 1.0 } else { 0.0 })
            .collect();
        let times: Vec<f64> = (0..300).map(|i| i as f64 * frame).collect();
        assert!(worst_flashes_per_second(&raw, &times) > 3);
    }

    // Was: tests/tst_core.cpp:flashLimiterLeavesSteadyLight
    #[test]
    fn flash_limiter_leaves_steady_light() {
        let (w, h) = (320, 180);
        let mut limiter = FlashLimiter::new(GUARD.dead_band, GUARD.rise);
        let mut last = vec![];
        for _ in 0..300 {
            last = solid(w, h, [200, 200, 200]);
            limiter.apply(&mut last, w, h, 1.0 / 30.0);
        }
        // Light that stays comes up in full, in a few seconds.
        let at = ((h / 2) * w + w / 2) * 4;
        assert_eq!(&last[at..at + 3], &[200, 200, 200]);

        // A burst is held back, only where it happens.
        let mut fresh = FlashLimiter::new(GUARD.dead_band, GUARD.rise);
        for _ in 0..300 {
            let mut img = solid(w, h, [0, 0, 0]);
            for y in 0..h {
                for x in 0..w / 2 {
                    let p = (y * w + x) * 4;
                    img[p..p + 3].copy_from_slice(&[200, 200, 200]);
                }
            }
            fresh.apply(&mut img, w, h, 1.0 / 30.0);
        }
        let mut burst = solid(w, h, [200, 200, 200]);
        fresh.apply(&mut burst, w, h, 1.0 / 30.0);
        let left = ((h / 2) * w + 40) * 4;
        let right = ((h / 2) * w + 280) * 4;
        assert_eq!(&burst[left..left + 3], &[200, 200, 200]);
        let gray =
            (burst[right] as u32 * 11 + burst[right + 1] as u32 * 16 + burst[right + 2] as u32 * 5)
                / 32;
        assert!(gray < 100, "dimmed only where the burst is: {gray}");
    }

    #[test]
    fn tiny_pictures_are_left_alone() {
        let mut limiter = FlashLimiter::with_limits(GUARD);
        let mut img = solid(8, 4, [255, 255, 255]);
        limiter.apply(&mut img, 8, 4, 0.03);
        assert_eq!(img, solid(8, 4, [255, 255, 255]));
    }
}
