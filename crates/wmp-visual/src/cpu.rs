// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures that move with the sound, drawn on the processor. Small and scaled up, so they stay
//! light on modest machines and need no graphics card (the old `VisualizerView`'s four styles).
//! They are the fallback beside WittyVisualizer's shader effects, and what tests use.
//!
//! Every picture goes through the flash limiter before it is shown; that is the caller's last
//! step (see [`crate::visualizer::Visualizer`]).

use crate::spectrum::spectrum_bands;
use std::f64::consts::PI;

pub const FRAMES: usize = 1024;
pub const BANDS: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Bars,
    Scope,
    Rings,
    Plasma,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Bars, Style::Scope, Style::Rings, Style::Plasma];

    pub fn id(self) -> &'static str {
        match self {
            Style::Bars => "bars",
            Style::Scope => "scope",
            Style::Rings => "rings-trail",
            Style::Plasma => "plasma",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Style::Bars => "Bars",
            Style::Scope => "Scope",
            Style::Rings => "Rings",
            Style::Plasma => "Plasma",
        }
    }

    pub fn from_id(id: &str) -> Option<Style> {
        Style::ALL.into_iter().find(|s| s.id() == id)
    }

    /// Bars and Scope are the gentle two.
    pub fn gentle(self) -> bool {
        matches!(self, Style::Bars | Style::Scope)
    }
}

/// The four styles as effect descriptions, so the controls can list them like the shader effects.
pub fn style_infos() -> Vec<crate::effects::EffectInfo> {
    Style::ALL
        .iter()
        .map(|s| crate::effects::EffectInfo {
            id: s.id().into(),
            name: s.name().into(),
            description: String::new(),
            cost: 1,
            gentle: s.gentle(),
            feedback: false,
            quads: 0,
        })
        .collect()
}

pub type Rgb = [u8; 3];

/// A picture of RGBA bytes, opaque.
#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize, fill: Rgb) -> Canvas {
        let mut pixels = Vec::with_capacity(width * height * 4);
        for _ in 0..width * height {
            pixels.extend_from_slice(&[fill[0], fill[1], fill[2], 255]);
        }
        Canvas {
            width,
            height,
            pixels,
        }
    }

    pub fn fill(&mut self, c: Rgb) {
        for px in self.pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }

    fn blend(&mut self, x: i64, y: i64, c: Rgb, alpha: f32) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        let at = (y as usize * self.width + x as usize) * 4;
        for k in 0..3 {
            let d = self.pixels[at + k] as f32;
            self.pixels[at + k] = (d + (c[k] as f32 - d) * alpha).round().clamp(0.0, 255.0) as u8;
        }
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: Rgb, alpha: f32) {
        let (x0, x1) = (
            x.round().max(0.0) as i64,
            (x + w).round().min(self.width as f64) as i64,
        );
        let (y0, y1) = (
            y.round().max(0.0) as i64,
            (y + h).round().min(self.height as f64) as i64,
        );
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.blend(xx, yy, c, alpha);
            }
        }
    }

    /// A line of the given thickness, by stepping along it.
    pub fn line(&mut self, a: (f64, f64), b: (f64, f64), thick: f64, c: Rgb, alpha: f32) {
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (len.ceil() as usize).max(1);
        let r = (thick / 2.0).max(0.5);
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let (px, py) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (x0, x1) = ((px - r).floor() as i64, (px + r).ceil() as i64);
            let (y0, y1) = ((py - r).floor() as i64, (py + r).ceil() as i64);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let d =
                        ((xx as f64 + 0.5 - px).hypot(yy as f64 + 0.5 - py) - r).clamp(-0.5, 0.5);
                    let cover = (0.5 - d) as f32;
                    if cover > 0.0 {
                        self.blend(xx, yy, c, alpha * cover);
                    }
                }
            }
        }
    }

    fn sample(&self, x: f64, y: f64) -> [f32; 3] {
        let x = x.clamp(0.0, self.width as f64 - 1.0);
        let y = y.clamp(0.0, self.height as f64 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let px =
            |xx: usize, yy: usize, k: usize| self.pixels[(yy * self.width + xx) * 4 + k] as f32;
        let mut out = [0.0; 3];
        for (k, o) in out.iter_mut().enumerate() {
            let top = px(x0, y0, k) * (1.0 - fx) + px(x1, y0, k) * fx;
            let bottom = px(x0, y1, k) * (1.0 - fx) + px(x1, y1, k) * fx;
            *o = top * (1.0 - fy) + bottom * fy;
        }
        out
    }

    /// This picture scaled to another size, smoothly.
    pub fn scaled(&self, width: usize, height: usize) -> Canvas {
        let mut out = Canvas::new(width, height, [0, 0, 0]);
        for y in 0..height {
            let sy = (y as f64 + 0.5) * self.height as f64 / height as f64 - 0.5;
            for x in 0..width {
                let sx = (x as f64 + 0.5) * self.width as f64 / width as f64 - 0.5;
                let p = self.sample(sx, sy);
                let at = (y * width + x) * 4;
                out.pixels[at] = p[0].round() as u8;
                out.pixels[at + 1] = p[1].round() as u8;
                out.pixels[at + 2] = p[2].round() as u8;
            }
        }
        out
    }
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let f = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    [f(0), f(1), f(2)]
}

/// The state of the processor-drawn pictures between steps.
#[derive(Debug, Clone)]
pub struct CpuRenderer {
    pub style: Style,
    pub calm: bool,
    pub low: Rgb,
    pub high: Rgb,
    pub background: Rgb,
    samples: Vec<i16>,
    bands: [f32; BANDS],
    peaks: [f32; BANDS],
    fall: [f32; BANDS],
    level: f32,
    bass: f32,
    phase: f32,
    canvas: Option<Canvas>,
}

impl Default for CpuRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuRenderer {
    pub fn new() -> Self {
        CpuRenderer {
            style: Style::Bars,
            calm: false,
            low: [0x2f, 0xd6, 0xc0],
            high: [0xff, 0xb4, 0x3c],
            background: [0x05, 0x08, 0x12],
            samples: vec![0; FRAMES * 2],
            bands: [0.0; BANDS],
            peaks: [0.0; BANDS],
            fall: [0.0; BANDS],
            level: 0.0,
            bass: 0.0,
            phase: 0.0,
            canvas: None,
        }
    }

    /// How much it is showing, 0 to 1.
    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn set_style(&mut self, style: Style) {
        self.style = if self.calm && !style.gentle() {
            Style::Bars
        } else {
            style
        };
        self.canvas = None;
    }

    pub fn set_calm(&mut self, on: bool) {
        self.calm = on;
        if on && !self.style.gentle() {
            self.set_style(Style::Bars);
        }
    }

    pub fn set_colors(&mut self, low: Rgb, high: Rgb, background: Rgb) {
        self.low = low;
        self.high = high;
        self.background = background;
        self.canvas = None;
    }

    /// Takes the newest 1024 interleaved stereo frames (fewer are padded with silence), and
    /// moves the meters on one step.
    pub fn listen(&mut self, stereo: &[i16], rate: u32) {
        let got = (stereo.len() / 2).min(FRAMES);
        self.samples[..got * 2].copy_from_slice(&stereo[..got * 2]);
        self.samples[got * 2..].fill(0);
        let mut now = [0.0f32; BANDS];
        spectrum_bands(&self.samples, FRAMES, rate, &mut now);
        let (mut sum, mut bass_now) = (0.0f32, 0.0f32);
        for b in 0..BANDS {
            // Up at once, down gently, as a meter does.
            self.bands[b] = now[b].max(self.bands[b] - 0.035);
            if self.bands[b] >= self.peaks[b] {
                self.peaks[b] = self.bands[b];
                self.fall[b] = 0.0;
            } else {
                self.fall[b] += 0.0016;
                self.peaks[b] = (self.peaks[b] - self.fall[b]).max(0.0);
            }
            sum += self.bands[b];
            if b < 5 {
                bass_now += self.bands[b] / 5.0;
            }
        }
        self.level = sum / BANDS as f32;
        self.bass = bass_now.max(self.bass - 0.03);
        self.phase += (0.02 + self.level * 0.08) * if self.calm { 0.4 } else { 1.0 };
    }

    /// Draws the picture of the current style, `width` by `height`.
    pub fn draw(&mut self, width: usize, height: usize) -> Canvas {
        let (width, height) = (width.max(16), height.max(9));
        match self.style {
            Style::Bars => {
                let mut c = Canvas::new(width, height, self.background);
                self.draw_bars(&mut c);
                c
            }
            Style::Scope => {
                let mut c = Canvas::new(width, height, self.background);
                self.draw_scope(&mut c);
                c
            }
            Style::Rings => {
                self.step_rings();
                // A copy: the limiter's dimming must not feed back into the next picture.
                self.canvas
                    .as_ref()
                    .map(|c| c.scaled(width, height))
                    .unwrap_or_else(|| Canvas::new(width, height, self.background))
            }
            Style::Plasma => {
                self.step_plasma();
                self.canvas
                    .as_ref()
                    .map(|c| c.scaled(width, height))
                    .unwrap_or_else(|| Canvas::new(width, height, self.background))
            }
        }
    }

    fn draw_bars(&self, c: &mut Canvas) {
        let (w, h) = (c.width as f64, c.height as f64);
        // The old picture was built for a few hundred pixels across: scale its fixed sizes.
        let k = (w / 480.0).max(0.5);
        let gap = (3.0 * k).max(1.0);
        let bar_w = (w - gap * (BANDS as f64 + 1.0)) / BANDS as f64;
        let (led_h, led_gap) = ((5.0 * k).max(2.0), (2.0 * k).max(1.0));
        let rows = (((h - 12.0 * k) / (led_h + led_gap)).floor() as i64).max(4);
        for b in 0..BANDS {
            let x = gap + b as f64 * (bar_w + gap);
            let lit = (self.bands[b] * rows as f32).round() as i64;
            for r in 0..lit {
                let t = r as f32 / (rows - 1).max(1) as f32;
                c.rect(
                    x,
                    h - 6.0 * k - (r + 1) as f64 * (led_h + led_gap),
                    bar_w,
                    led_h,
                    mix(self.low, self.high, t),
                    1.0,
                );
            }
            let peak = (self.peaks[b] * rows as f32).round() as i64;
            if peak > 0 {
                c.rect(
                    x,
                    h - 6.0 * k - peak as f64 * (led_h + led_gap),
                    bar_w,
                    led_h,
                    [255, 255, 255],
                    220.0 / 255.0,
                );
            }
        }
    }

    fn draw_scope(&self, c: &mut Canvas) {
        let (w, h) = (c.width as f64, c.height as f64);
        let k = (w / 480.0).max(0.5);
        c.line(
            (0.0, h / 3.0),
            (w, h / 3.0),
            1.0,
            [255, 255, 255],
            24.0 / 255.0,
        );
        c.line(
            (0.0, h * 2.0 / 3.0),
            (w, h * 2.0 / 3.0),
            1.0,
            [255, 255, 255],
            24.0 / 255.0,
        );
        for (channel, centre, colour) in
            [(0usize, h / 3.0, self.low), (1, h * 2.0 / 3.0, self.high)]
        {
            let n = FRAMES.min(c.width * 2);
            let point = |i: usize| {
                (
                    i as f64 * w / n as f64,
                    centre - self.samples[i * 2 + channel] as f64 / 32768.0 * h * 0.42,
                )
            };
            for pass in 0..2 {
                let (thick, alpha) = if pass == 0 {
                    (5.0 * k, 60.0 / 255.0)
                } else {
                    (1.5 * k, 1.0)
                };
                let mut last = point(0);
                for i in 1..n {
                    let p = point(i);
                    c.line(last, p, thick, colour, alpha);
                    last = p;
                }
            }
        }
    }

    // Each picture is the last one, a little larger and fainter, with the sound drawn over it.
    fn step_rings(&mut self) {
        let (w, h) = (320usize, 180usize);
        let last = self
            .canvas
            .take()
            .unwrap_or_else(|| Canvas::new(w, h, self.background));
        let mut c = Canvas::new(w, h, self.background);
        let grow = 1.018 + self.bass as f64 * 0.03;
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        let angle = (0.35 + self.level as f64 * 1.4).to_radians();
        let (cos, sin) = (angle.cos(), angle.sin());
        for y in 0..h {
            for x in 0..w {
                // Where this pixel came from in the last picture: undo the turn and the growth.
                let (dx, dy) = ((x as f64 + 0.5 - cx) / grow, (y as f64 + 0.5 - cy) / grow);
                let (sx, sy) = (
                    dx * cos + dy * sin + cx - 0.5,
                    -dx * sin + dy * cos + cy - 0.5,
                );
                let p = last.sample(sx, sy);
                let at = (y * w + x) * 4;
                for k in 0..3 {
                    c.pixels[at + k] = (c.pixels[at + k] as f32
                        + (p[k] - c.pixels[at + k] as f32) * 0.90)
                        .round() as u8;
                }
            }
        }
        let base = 16.0 + self.bass as f64 * 22.0;
        for b in 0..BANDS {
            let a0 = 2.0 * PI * b as f64 / BANDS as f64 + self.phase as f64;
            let r = base + self.bands[b] as f64 * 52.0;
            let inner = (cx + a0.cos() * base, cy + a0.sin() * base);
            let outer = (cx + a0.cos() * r, cy + a0.sin() * r);
            c.line(
                inner,
                outer,
                2.0,
                mix(self.low, self.high, b as f32 / BANDS as f32),
                1.0,
            );
        }
        self.canvas = Some(c);
    }

    fn step_plasma(&mut self) {
        let (w, h) = (192usize, 108usize);
        let mut c = self
            .canvas
            .take()
            .filter(|c| c.width == w)
            .unwrap_or_else(|| Canvas::new(w, h, [0, 0, 0]));
        let table = sine_table();
        let wave = |v: f32| table[(v * 162.97) as i32 as usize & 1023];
        let t = self.phase * 2.2;
        let energy = 0.25 + self.bass * 0.75;
        let f = |c: u8| c as f32 / 255.0;
        for y in 0..h {
            let fy = y as f32 * 0.075;
            for x in 0..w {
                let fx = x as f32 * 0.06;
                let v = wave(fx + t)
                    + wave(fy - t * 0.7)
                    + wave((fx + fy) * 0.6 + t * 0.5)
                    + wave(fx * 0.5 - fy * 0.8 + t * 1.3);
                let n = (v + 4.0) / 8.0;
                let glow = energy * (0.35 + 0.65 * n);
                let mix_at = 0.5 + 0.5 * wave(n * std::f32::consts::TAU + t);
                let at = (y * w + x) * 4;
                for k in 0..3 {
                    let v = (f(self.low[k]) + (f(self.high[k]) - f(self.low[k])) * mix_at) * glow;
                    c.pixels[at + k] = (v.min(1.0) * 255.0) as u8;
                }
                c.pixels[at + 3] = 255;
            }
        }
        self.canvas = Some(c);
    }
}

fn sine_table() -> &'static [f32; 1024] {
    use std::sync::OnceLock;
    static T: OnceLock<[f32; 1024]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0.0f32; 1024];
        for (i, v) in t.iter_mut().enumerate() {
            *v = (2.0 * PI * i as f64 / 1024.0).sin() as f32;
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, amp: f64) -> Vec<i16> {
        (0..FRAMES)
            .flat_map(|i| {
                let v = ((2.0 * PI * hz * i as f64 / 48000.0).sin() * amp) as i16;
                [v, v]
            })
            .collect()
    }

    fn lit(c: &Canvas) -> usize {
        c.pixels
            .chunks_exact(4)
            .filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 45)
            .count()
    }

    #[test]
    fn every_style_draws_something_for_a_tone_and_the_right_size() {
        for style in Style::ALL {
            let mut r = CpuRenderer::new();
            r.set_style(style);
            let mut img = r.draw(160, 90);
            for _ in 0..10 {
                r.listen(&tone(440.0, 20000.0), 48000);
                img = r.draw(160, 90);
            }
            assert_eq!((img.width, img.height), (160, 90));
            assert_eq!(img.pixels.len(), 160 * 90 * 4);
            assert!(
                img.pixels.chunks_exact(4).all(|p| p[3] == 255),
                "{style:?} is opaque"
            );
            assert!(lit(&img) > 20, "{style:?} shows the sound");
            assert!(r.level() > 0.0);
        }
    }

    #[test]
    fn silence_leaves_bars_dark() {
        let mut r = CpuRenderer::new();
        r.listen(&[], 48000);
        let img = r.draw(160, 90);
        assert_eq!(lit(&img), 0);
    }

    #[test]
    fn calm_mode_gives_up_the_lively_styles() {
        let mut r = CpuRenderer::new();
        r.set_style(Style::Plasma);
        r.set_calm(true);
        assert_eq!(r.style, Style::Bars);
        r.set_style(Style::Rings);
        assert_eq!(r.style, Style::Bars);
        r.set_style(Style::Scope);
        assert_eq!(r.style, Style::Scope);
    }

    #[test]
    fn styles_are_listed_by_name_without_brands() {
        let infos = style_infos();
        assert_eq!(infos.len(), 4);
        assert_eq!(Style::from_id("plasma"), Some(Style::Plasma));
        assert!(infos.iter().filter(|e| e.gentle).count() == 2);
    }
}
