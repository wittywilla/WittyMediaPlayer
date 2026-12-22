// SPDX-License-Identifier: GPL-3.0-or-later
//! The visualizer as the window uses it: the sample tap, the listening, the effects (on the
//! graphics card when there is one, on the processor when there is not), the controls, and the
//! flash limiter, in one place.
//!
//! It does nothing at all until [`Visualizer::set_running`] says it is on screen: no frames, no
//! copying from the audio thread, no graphics memory for effects. While running, the window asks
//! [`Visualizer::next_frame_in`] when to step again and [`Visualizer::frame`] for the picture,
//! which it hands to witty-paint as `Video { width, height, pixels, serial }`.

use crate::analysis::{Analyzer, FFT_SIZE, MIN_BEAT_GAP};
use crate::controls::Controls;
use crate::cpu::{CpuRenderer, Style, style_infos};
use crate::effects::{Budget, Palettes, Rng, Settings, builtin_effects, builtin_palettes};
use crate::gpu::{DrawInput, GpuError, GpuRenderer};
use crate::limiter::{FlashLimiter, GUARD, GUARD_CALM};
use crate::tap::{SampleSource, SampleTap, TapReader};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum VisualError {
    #[error(transparent)]
    Gpu(#[from] GpuError),
}

/// One picture: RGBA, opaque, top row first.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
    /// Goes up with every new picture, so a window can tell whether it has seen this one.
    pub serial: u64,
}

enum Backend {
    Gpu(Box<GpuRenderer>),
    Cpu,
}

/// The longest side effects are drawn at unless told otherwise: modest, and stretched by the window.
pub const DEFAULT_MAX_LONG_EDGE: u32 = 960;

pub struct Visualizer {
    backend: Backend,
    tap: Arc<SampleTap>,
    source: Option<Arc<dyn SampleSource>>,
    reader: TapReader,
    controls: Controls,
    analyzer: Analyzer,
    palettes: Palettes,
    budget: Budget,
    cpu: CpuRenderer,
    limiter: FlashLimiter,
    left: Vec<f32>,
    right: Vec<f32>,
    full: (u32, u32),
    max_long_edge: u32,
    running: bool,
    weak: bool,
    from_id: String,
    to_id: Option<String>,
    mix: f64,
    mix_for: f64,
    mix_style: u32,
    shown_for: f64,
    time: f64,
    flow: f64,
    pattern_at: f64,
    hearing: bool,
    ever_heard: bool,
    quiet_frames: u32,
    last: Option<Instant>,
    pixels: Vec<u8>,
    size: (u32, u32),
    on_gpu_only: bool,
    stale: bool,
    serial: u64,
    problem: Option<String>,
    rng: Rng,
}

impl Visualizer {
    /// With the effects, on this graphics device.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Result<Visualizer, VisualError> {
        let gpu = GpuRenderer::new(device, queue)?;
        Ok(Self::build(
            Backend::Gpu(Box::new(gpu)),
            Settings::default(),
        ))
    }

    /// With the pictures drawn on the processor, for a machine with no graphics card.
    pub fn software() -> Visualizer {
        Self::build(Backend::Cpu, Settings::default())
    }

    fn build(backend: Backend, settings: Settings) -> Visualizer {
        let gpu = matches!(backend, Backend::Gpu(_));
        let infos = if gpu {
            crate::effects::builtin_infos()
        } else {
            style_infos()
        };
        let mut rng = Rng::from_clock();
        let controls = Controls::new(infos, settings, rng.next_u64());
        let mut v = Visualizer {
            backend,
            tap: Arc::new(SampleTap::new()),
            source: None,
            reader: TapReader::default(),
            from_id: controls.current().to_string(),
            controls,
            analyzer: Analyzer::new(),
            palettes: Palettes::new(builtin_palettes(), rng.next_u64()),
            budget: Budget::new(1.0, 0.25, 1.0),
            cpu: CpuRenderer::new(),
            limiter: FlashLimiter::with_limits(GUARD),
            left: vec![0.0; FFT_SIZE],
            right: vec![0.0; FFT_SIZE],
            full: (640, 360),
            max_long_edge: DEFAULT_MAX_LONG_EDGE,
            running: false,
            weak: false,
            to_id: None,
            mix: 0.0,
            mix_for: 2.4,
            mix_style: 0,
            shown_for: 0.0,
            time: 0.0,
            flow: 0.0,
            pattern_at: 0.0,
            hearing: true,
            ever_heard: false,
            quiet_frames: 0,
            last: None,
            pixels: vec![],
            size: (0, 0),
            on_gpu_only: gpu,
            stale: false,
            serial: 0,
            problem: None,
            rng,
        };
        v.apply_settings();
        v
    }

    /// Replaces the settings (read from the person's file), and starts on the effect they chose.
    pub fn with_settings(mut self, settings: Settings) -> Visualizer {
        let infos = self.controls.list().to_vec();
        let seed = self.rng.next_u64();
        self.controls = Controls::new(infos, settings, seed);
        self.from_id = self.controls.current().to_string();
        self.apply_settings();
        self
    }

    fn apply_settings(&mut self) {
        self.analyzer.sensitivity = self.controls.settings.sensitivity;
        self.analyzer.min_beat_gap = if self.controls.is_calm() {
            0.5
        } else {
            MIN_BEAT_GAP
        };
        let chosen = self.controls.settings.scale;
        let start = if chosen > 0.0 {
            chosen
        } else if self.weak {
            0.33
        } else {
            1.0
        };
        let floor = if chosen > 0.0 {
            chosen
        } else if self.weak {
            0.2
        } else {
            0.25
        };
        let ceiling = if chosen > 0.0 { chosen } else { 1.0 };
        self.budget = Budget::new(start, floor, ceiling);
        if self.weak {
            self.budget.frame_gap = 1.0 / 30.0;
        }
        let limits = if self.controls.is_calm() {
            GUARD_CALM
        } else {
            GUARD
        };
        self.limiter.set_limits(limits.dead_band, limits.rise);
        self.cpu.set_calm(self.controls.is_calm());
    }

    /// The sample tap: give this to the audio thread, which writes into it.
    pub fn tap(&self) -> Arc<SampleTap> {
        self.tap.clone()
    }

    /// Takes the sound from somewhere else (the player's own tap, adapted), instead of this
    /// visualizer's [`SampleTap`].
    pub fn set_source(&mut self, source: Arc<dyn SampleSource>) {
        self.source = Some(source);
    }

    fn rate(&self) -> u32 {
        self.source
            .as_ref()
            .map_or_else(|| self.tap.rate(), |s| s.rate())
    }

    pub fn controls(&self) -> &Controls {
        &self.controls
    }

    /// Change the controls (next, favourite...), then call [`Visualizer::settings_changed`].
    pub fn controls_mut(&mut self) -> &mut Controls {
        &mut self.controls
    }

    /// Takes in changed settings: sensitivity, calm, resolution.
    pub fn settings_changed(&mut self) {
        self.apply_settings();
    }

    pub fn settings(&self) -> &Settings {
        &self.controls.settings
    }

    /// Whether the effects run on the graphics card.
    pub fn uses_gpu(&self) -> bool {
        matches!(self.backend, Backend::Gpu(_))
    }

    /// A machine with only a software graphics device (or a slow one): fewer pixels and frames,
    /// and the costliest effects left out.
    pub fn set_weak(&mut self, weak: bool) {
        self.weak = weak;
        self.controls.set_weak(weak);
        self.apply_settings();
    }

    /// The longest side effects are drawn at.
    pub fn set_max_long_edge(&mut self, edge: u32) {
        self.max_long_edge = edge.max(64);
    }

    /// The size of the area the picture will fill. It is drawn at a share of this, and the
    /// window stretches it.
    pub fn set_size(&mut self, width: u32, height: u32) {
        self.full = (width.max(2), height.max(2));
    }

    /// The size the picture is drawn at now.
    pub fn draw_size(&self) -> (u32, u32) {
        let (w, h) = self.full;
        let fit = (self.max_long_edge as f64 / w.max(h) as f64).min(1.0);
        let scale = self.budget.scale * fit;
        (
            ((w as f64 * scale).round() as u32).max(2),
            ((h as f64 * scale).round() as u32).max(2),
        )
    }

    /// On screen or not. Off, nothing runs: no frames, the audio thread stops copying, and the
    /// graphics card lets go of the effects' pictures.
    pub fn set_running(&mut self, on: bool) {
        if on == self.running {
            return;
        }
        self.running = on;
        self.tap.set_enabled(on);
        if let Some(s) = &self.source {
            s.set_enabled(on);
        }
        self.last = None;
        if on {
            // It comes up gently each time.
            self.limiter.reset();
        } else if let Backend::Gpu(g) = &mut self.backend {
            g.release_effects();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// When to step again: `None` while it is off, so the window sets no timer at all.
    pub fn next_frame_in(&self) -> Option<Duration> {
        if !self.running {
            return None;
        }
        Some(Duration::from_secs_f64(if self.budget.frame_gap > 0.0 {
            self.budget.frame_gap
        } else {
            1.0 / 60.0
        }))
    }

    /// The effect on screen, or coming in.
    pub fn effect_id(&self) -> &str {
        self.to_id.as_deref().unwrap_or(&self.from_id)
    }

    /// False when the tap is not carrying sound (another playback path makes it) and the
    /// picture follows a pattern instead.
    pub fn hearing(&self) -> bool {
        self.hearing
    }

    /// What went wrong with the graphics, if anything, for a status line.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn fps(&self) -> f64 {
        self.budget.fps
    }

    pub fn beats(&self) -> u32 {
        self.analyzer.frame().beat_count
    }

    fn read_audio(&mut self, dt: f64) {
        let moving = if let Some(s) = self.source.clone() {
            let mut buf = vec![0i16; FFT_SIZE * 2];
            s.read(&mut buf, FFT_SIZE);
            let mut any = false;
            for i in 0..FFT_SIZE {
                any |= buf[i * 2] != 0 || buf[i * 2 + 1] != 0;
                self.left[i] = buf[i * 2] as f32 / 32768.0;
                self.right[i] = buf[i * 2 + 1] as f32 / 32768.0;
            }
            any
        } else {
            self.tap
                .read(&mut self.reader, &mut self.left, &mut self.right)
        };
        if moving {
            self.ever_heard = true;
        }
        self.quiet_frames = if moving { 0 } else { self.quiet_frames + 1 };
        self.hearing = self.ever_heard || self.quiet_frames < 60;
        if self.hearing {
            return;
        }
        // When this path is not carrying the sound, the picture follows slow swells and a soft
        // pulse instead (the same pattern as WittyVisualizer's tap.ts).
        let slow = self.pattern_at;
        let (low, middle, high) = (
            0.25 + 0.2 * (slow * 0.7).sin(),
            0.12 + 0.1 * (slow * 1.1 + 2.0).sin(),
            0.05 + 0.04 * (slow * 1.7 + 4.0).sin(),
        );
        let two = std::f64::consts::TAU;
        for i in 0..FFT_SIZE {
            let t = self.pattern_at + (i as f64 - FFT_SIZE as f64) / 44100.0;
            let phase = (t * 1.2).rem_euclid(1.0);
            let pulse = (-phase * 7.0).exp();
            self.left[i] = ((t * two * 70.0).sin() * low * pulse
                + (t * two * 440.0).sin() * middle
                + (t * two * 3500.0).sin() * high) as f32;
            self.right[i] = ((t * two * 70.0).sin() * low * pulse
                + (t * two * 660.0).sin() * middle
                + (t * two * 2500.0).sin() * high) as f32;
        }
        self.pattern_at += dt;
    }

    /// Draws one step, timed by the clock. False if it is off.
    pub fn step(&mut self) -> Result<bool, VisualError> {
        let now = Instant::now();
        let dt = self
            .last
            .map_or(1.0 / 60.0, |l| now.duration_since(l).as_secs_f64());
        self.last = Some(now);
        self.step_dt(dt)
    }

    /// Draws one step of `dt` seconds. False if it is off (nothing was drawn).
    pub fn step_dt(&mut self, dt: f64) -> Result<bool, VisualError> {
        if !self.running {
            return Ok(false);
        }
        let started = Instant::now();
        let dt = dt.clamp(0.001, 0.25);
        self.read_audio(dt);
        let calm = self.controls.is_calm();
        // Whoever changed the controls changed the effect: change over to it.
        if self.to_id.is_none() && self.controls.current() != self.from_id {
            self.begin_change(calm);
        }
        match self.backend {
            Backend::Gpu(_) => self.step_gpu(dt, calm)?,
            Backend::Cpu => self.step_cpu(dt, calm),
        }
        self.budget.frame(started.elapsed().as_secs_f64().max(dt));
        self.serial += 1;
        self.stale = true;
        Ok(true)
    }

    fn begin_change(&mut self, calm: bool) {
        let id = self.controls.current().to_string();
        if matches!(self.backend, Backend::Cpu) {
            self.from_id = id;
            return;
        }
        self.to_id = Some(id);
        self.mix = 0.0;
        self.mix_style = self.rng.below(4) as u32;
        self.mix_for = if calm { 4.0 } else { 2.4 };
        self.shown_for = 0.0;
    }

    fn finish_change(&mut self) {
        if let Some(id) = self.to_id.take() {
            if let Backend::Gpu(g) = &mut self.backend {
                g.release_target(&self.from_id);
            }
            self.from_id = id;
            self.mix = 0.0;
        }
    }

    fn step_gpu(&mut self, dt: f64, calm: bool) -> Result<(), VisualError> {
        let rate = self.rate();
        self.analyzer.process(&self.left, &self.right, rate, dt);
        let a = self.analyzer.frame().clone();
        let intensity = self.controls.settings.intensity;
        self.time += dt * if calm { 0.6 } else { 1.0 };
        self.flow +=
            dt * (0.3 + 0.75 * a.level * intensity + 0.5 * a.beat) * if calm { 0.45 } else { 1.0 };
        self.palettes.step(dt, a.beat_count, calm);
        self.shown_for += dt;
        let cycle = self.controls.settings.cycle_sec;
        if cycle > 0 && self.to_id.is_none() && self.shown_for >= cycle as f64 {
            self.controls.next();
            self.begin_change(calm);
        }

        let (dw, dh) = self.draw_size();
        let from = self.from_id.clone();
        let to = self.to_id.clone();
        let Backend::Gpu(g) = &mut self.backend else {
            return Ok(());
        };
        g.set_size(dw, dh);
        if let Err(e) = g.prepare_builtin(&from) {
            // An effect that will not compile is a reason to fall back, not to stop.
            self.problem = Some(e.to_string());
            log::warn!("visualizer: {e}");
            self.fall_back_to_cpu();
            return Ok(());
        }
        let mut incoming = None;
        if let Some(id) = &to {
            if g.prepare_builtin(id).is_ok() {
                incoming = Some(id.as_str());
                self.mix = (self.mix + dt / self.mix_for).min(1.0);
            } else {
                self.to_id = None;
            }
        }
        let eased = self.mix * self.mix * (3.0 - 2.0 * self.mix);
        let input = DrawInput {
            audio: &a,
            time: self.time,
            flow: self.flow,
            dt,
            intensity,
            calm,
            palette: self.palettes.out,
            guard: if calm { GUARD_CALM } else { GUARD },
            a: &from,
            b: incoming,
            mix: eased,
            mix_style: self.mix_style,
        };
        g.draw(&input)?;
        let done = self.to_id.is_some() && self.mix >= 1.0;
        if done {
            self.finish_change();
        }
        Ok(())
    }

    fn fall_back_to_cpu(&mut self) {
        self.backend = Backend::Cpu;
        let settings = self.controls.settings.clone();
        let seed = self.rng.next_u64();
        self.controls = Controls::new(
            style_infos(),
            Settings {
                effect: String::new(),
                ..settings
            },
            seed,
        );
        self.from_id = self.controls.current().to_string();
        self.to_id = None;
        self.apply_settings();
    }

    fn step_cpu(&mut self, _dt: f64, calm: bool) {
        self.cpu.set_calm(calm);
        if let Some(s) = Style::from_id(&self.from_id) {
            if s != self.cpu.style {
                self.cpu.set_style(s);
            }
        }
        // The newest 1024 frames, as 16-bit stereo.
        let mut stereo = Vec::with_capacity(crate::cpu::FRAMES * 2);
        for i in FFT_SIZE - crate::cpu::FRAMES..FFT_SIZE {
            stereo.push((self.left[i].clamp(-1.0, 1.0) * 32767.0) as i16);
            stereo.push((self.right[i].clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        let rate = self.rate();
        self.cpu.listen(&stereo, rate);
        // Small, and scaled up by the window.
        let (w, h) = self.draw_size();
        let (w, h) = (w.min(480) as usize, h.min(270) as usize);
        let mut canvas = self.cpu.draw(w, h);
        // The same rule as the guard on the graphics card, on the processor.
        self.limiter
            .apply(&mut canvas.pixels, canvas.width, canvas.height, _dt);
        self.size = (canvas.width as u32, canvas.height as u32);
        self.pixels = canvas.pixels;
        self.stale = false;
    }

    /// The newest picture, if any has been drawn. On the graphics card this reads it back, once
    /// per picture, so ask only when the window wants it.
    pub fn frame(&mut self) -> Option<Frame<'_>> {
        if self.serial == 0 {
            return None;
        }
        if let Backend::Gpu(g) = &mut self.backend {
            if self.stale {
                match g.read_pixels(&mut self.pixels) {
                    Ok(size) => self.size = size,
                    Err(e) => {
                        self.problem = Some(e.to_string());
                        return None;
                    }
                }
                self.stale = false;
            }
        }
        if self.pixels.is_empty() {
            return None;
        }
        Some(Frame {
            width: self.size.0,
            height: self.size.1,
            pixels: &self.pixels,
            serial: self.serial,
        })
    }

    /// The picture as a texture, for a window that draws on the same device. `None` on the
    /// processor path.
    pub fn texture(&self) -> Option<&wgpu::Texture> {
        match &self.backend {
            Backend::Gpu(g) => Some(g.output_texture()),
            Backend::Cpu => None,
        }
    }

    /// How many shader effects are built in.
    pub fn effect_count() -> usize {
        builtin_effects().len()
    }

    #[doc(hidden)]
    pub fn gpu_mut(&mut self) -> Option<&mut GpuRenderer> {
        match &mut self.backend {
            Backend::Gpu(g) => Some(g),
            Backend::Cpu => None,
        }
    }

    #[doc(hidden)]
    pub fn only_gpu(&self) -> bool {
        self.on_gpu_only
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pulse_frames(from: usize, n: usize) -> Vec<i16> {
        (from..from + n)
            .flat_map(|i| {
                let t = i as f64 / 48000.0;
                let v = ((2.0 * std::f64::consts::PI * 70.0 * t).sin()
                    * (-(t % 0.5) * 9.0).exp()
                    * 26000.0) as i16;
                [v, v]
            })
            .collect()
    }

    #[test]
    fn it_costs_nothing_until_it_is_on_screen() {
        let mut v = Visualizer::software();
        let tap = v.tap();
        assert!(!tap.enabled());
        assert!(v.next_frame_in().is_none(), "no timer while off");
        assert!(!v.step_dt(0.016).unwrap(), "nothing is drawn while off");
        assert!(v.frame().is_none());
        v.set_running(true);
        assert!(tap.enabled());
        assert!(v.next_frame_in().is_some());
        v.set_running(false);
        assert!(!tap.enabled());
        assert!(v.next_frame_in().is_none());
    }

    // Was: tests/tst_core.cpp:visualizerHearsTheMusicAndLeavesItAlone (the picture's half: it
    // turns on and off with the screen, hears the tap, and never touches playback)
    #[test]
    fn visualizer_hears_the_music_and_leaves_it_alone_on_the_processor() {
        let mut v = Visualizer::software();
        v.set_size(320, 180);
        let tap = v.tap();
        tap.set_rate(48000);
        v.set_running(true);
        let mut at = 0;
        let mut level = 0.0f32;
        for _ in 0..90 {
            tap.write(&pulse_frames(at, 800));
            at += 800;
            assert!(v.step_dt(0.016).unwrap());
            level = level.max(v.cpu.level());
        }
        assert!(level > 0.02, "the pictures follow the pulse: {level}");
        assert!(v.hearing());
        let f = v.frame().unwrap();
        assert_eq!(f.pixels.len(), (f.width * f.height * 4) as usize);
        assert!(f.serial >= 90);
        v.set_running(false);
        let written = tap.written();
        tap.write(&pulse_frames(0, 800));
        assert_eq!(tap.written(), written, "the audio thread stops copying");
    }

    #[test]
    fn a_path_that_carries_no_sound_gets_a_pattern() {
        let mut v = Visualizer::software();
        v.set_running(true);
        for _ in 0..70 {
            v.step_dt(0.016).unwrap();
        }
        assert!(!v.hearing(), "nothing came in, so the pattern stands in");
        assert!(v.cpu.level() > 0.0);
    }

    #[test]
    fn the_processor_pictures_go_through_the_limiter() {
        // A strobing tone is as loud as it gets: the picture's light must not swing by a flash.
        let mut v = Visualizer::software();
        v.set_size(320, 180);
        let tap = v.tap();
        tap.set_rate(48000);
        v.set_running(true);
        let (mut shown, mut times) = (vec![], vec![]);
        let mut at = 0;
        for i in 0..300 {
            let loud = i % 2 == 0;
            let chunk: Vec<i16> = (0..800)
                .flat_map(|k| {
                    let x = if loud {
                        ((k as f64 * 0.3).sin() * 30000.0) as i16
                    } else {
                        0
                    };
                    [x, x]
                })
                .collect();
            at += 800;
            tap.write(&chunk);
            v.step_dt(1.0 / 30.0).unwrap();
            let f = v.frame().unwrap();
            let mut sum = 0.0;
            for px in f.pixels.chunks_exact(4) {
                sum += crate::limiter::FlashLimiter::light_of(px[0], px[1], px[2]) as f64;
            }
            shown.push(sum / (f.pixels.len() / 4) as f64);
            times.push(i as f64 / 30.0);
        }
        let _ = at;
        assert!(crate::limiter::worst_flashes_per_second(&shown, &times) <= 3);
    }

    #[test]
    fn a_borrowed_source_is_switched_with_the_screen() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let on = Arc::new(AtomicBool::new(false));
        let flag = on.clone();
        let mut v = Visualizer::software();
        v.set_source(Arc::new(crate::tap::FnSource {
            read: |out: &mut [i16], frames: usize| {
                for i in 0..frames {
                    let x = ((i as f64 * 0.2).sin() * 20000.0) as i16;
                    out[i * 2] = x;
                    out[i * 2 + 1] = x;
                }
            },
            enable: move |b| flag.store(b, Ordering::Relaxed),
            rate: 48000,
        }));
        v.set_running(true);
        assert!(on.load(Ordering::Relaxed));
        for _ in 0..5 {
            v.step_dt(0.016).unwrap();
        }
        assert!(v.hearing() && v.cpu.level() > 0.0);
        v.set_running(false);
        assert!(!on.load(Ordering::Relaxed));
    }

    #[test]
    fn effect_changes_follow_the_controls() {
        let mut v = Visualizer::software();
        v.set_running(true);
        let first = v.effect_id().to_string();
        v.controls_mut().next();
        v.step_dt(0.016).unwrap();
        assert_ne!(v.effect_id(), first);
    }

    #[test]
    fn draw_size_is_modest_and_follows_the_budget() {
        let mut v = Visualizer::software();
        v.set_size(3840, 2160);
        let (w, h) = v.draw_size();
        assert!(w <= DEFAULT_MAX_LONG_EDGE && h <= 540, "{w}x{h}");
        v.set_max_long_edge(100000);
        assert_eq!(v.draw_size(), (3840, 2160));
    }

    #[test]
    fn eighteen_effects_are_built_in() {
        assert_eq!(Visualizer::effect_count(), 18);
    }
}
