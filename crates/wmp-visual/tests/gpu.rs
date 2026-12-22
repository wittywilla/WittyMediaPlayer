// SPDX-License-Identifier: GPL-3.0-or-later
//! The effects on a real graphics device, when there is one (otherwise each test says so and passes).
//! Nothing here plays sound: the "music" is numbers handed to the analysis.

#![allow(clippy::chunks_exact_to_as_chunks)]
use wmp_visual::Visualizer;
use wmp_visual::analysis::{Analyzer, FFT_SIZE};
use wmp_visual::effects::{Palettes, builtin_infos, builtin_palettes, parse_effect};
use wmp_visual::gpu::{DrawInput, GpuRenderer, headless_device};
use wmp_visual::limiter::{GUARD, GUARD_CALM, flash_metric, worst_flashes_per_second};

fn song(t: f64) -> (f32, f32) {
    let two = std::f64::consts::TAU;
    let since = t % 0.5;
    let kick = (two * 55.0 * since).sin() * (-since * 9.0).exp() * 0.8;
    let pad = (two * 440.0 * t).sin() * 0.12 + (two * 1500.0 * t).sin() * 0.05;
    ((kick + pad) as f32, (kick + pad * 0.8) as f32)
}

struct Bench {
    r: GpuRenderer,
    analyzer: Analyzer,
    palettes: Palettes,
    l: Vec<f32>,
    rr: Vec<f32>,
    t: f64,
}

/// `WMP_REQUIRE_GPU=1` says this computer has a graphics device (CI installs a software Vulkan one): the tests
/// then fail instead of skipping when none can be opened.
fn gpu() -> Option<(wgpu::Device, wgpu::Queue, String)> {
    let found = headless_device();
    let required = std::env::var("WMP_REQUIRE_GPU").is_ok_and(|v| !v.is_empty() && v != "0");
    assert!(
        found.is_some() || !required,
        "WMP_REQUIRE_GPU is set, but no graphics device could be opened"
    );
    found
}

fn bench(size: (u32, u32)) -> Option<Bench> {
    let (device, queue, name) = gpu()?;
    eprintln!("graphics: {name}");
    let mut r = GpuRenderer::new(device, queue).expect("shared passes build");
    r.set_size(size.0, size.1);
    Some(Bench {
        r,
        analyzer: Analyzer::new(),
        palettes: Palettes::new(builtin_palettes(), 4),
        l: vec![0.0; FFT_SIZE],
        rr: vec![0.0; FFT_SIZE],
        t: 0.0,
    })
}

impl Bench {
    fn frame(&mut self, a: &str, b: Option<&str>, mix: f64, calm: bool) -> Vec<u8> {
        self.draw(a, b, mix, calm);
        let mut px = vec![];
        self.r.read_pixels(&mut px).expect("reads back");
        px
    }

    /// Draws without reading back, as the live visualizer does.
    fn draw(&mut self, a: &str, b: Option<&str>, mix: f64, calm: bool) {
        let dt = 1.0 / 60.0;
        for i in 0..FFT_SIZE {
            let (l, r) = song(self.t - (FFT_SIZE - i) as f64 / 48000.0);
            self.l[i] = l;
            self.rr[i] = r;
        }
        self.analyzer.process(&self.l, &self.rr, 48000, dt);
        self.palettes.step(dt, 0, calm);
        let frame = self.analyzer.frame().clone();
        let input = DrawInput {
            audio: &frame,
            time: self.t,
            flow: self.t,
            dt,
            intensity: 1.0,
            calm,
            palette: self.palettes.out,
            guard: if calm { GUARD_CALM } else { GUARD },
            a,
            b,
            mix,
            mix_style: 0,
        };
        self.r.draw(&input).expect("draws");
        self.t += dt;
    }
}

fn mean_luma(px: &[u8]) -> f64 {
    let mut sum = 0.0;
    for p in px.chunks_exact(4) {
        sum += flash_metric(
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        ) as f64;
    }
    sum / (px.len() / 4) as f64
}

// Was: WittyVisualizer qt/tests/tst_visualizer.cpp:everyEffectDrawsAndLooksDifferent
#[test]
fn every_effect_draws_and_looks_different() {
    let Some(mut b) = bench((96, 54)) else {
        return eprintln!("no graphics API here: skipped");
    };
    let mut shots: Vec<(String, Vec<u8>)> = vec![];
    for e in builtin_infos() {
        b.r.prepare_builtin(&e.id)
            .unwrap_or_else(|err| panic!("{}: {err}", e.id));
        let mut last = vec![];
        // Long enough for the guard to let the picture come up.
        for _ in 0..240 {
            last = b.frame(&e.id, None, 0.0, false);
        }
        assert_eq!(last.len(), 96 * 54 * 4);
        assert!(last.chunks_exact(4).all(|p| p[3] == 255));
        assert!(last.iter().any(|v| *v > 8), "{} is not black", e.id);
        shots.push((e.id.clone(), last));
        b.r.release_target(&e.id);
    }
    for i in 0..shots.len() {
        for j in i + 1..shots.len() {
            assert_ne!(
                shots[i].1, shots[j].1,
                "{} and {} look the same",
                shots[i].0, shots[j].0
            );
        }
    }
}

// Was: tst_visualizer.cpp:transitionsBlend
#[test]
fn transitions_blend() {
    let Some(mut b) = bench((64, 36)) else {
        return eprintln!("no graphics API here: skipped");
    };
    b.r.prepare_builtin("skyline").unwrap();
    b.r.prepare_builtin("molten").unwrap();
    for _ in 0..200 {
        b.frame("skyline", None, 0.0, false);
    }
    let a = b.frame("skyline", Some("molten"), 0.0, false);
    let half = b.frame("skyline", Some("molten"), 0.5, false);
    let full = b.frame("skyline", Some("molten"), 1.0, false);
    assert_ne!(a, full);
    assert_ne!(half, a);
    assert_ne!(half, full);
}

// Was: tst_visualizer.cpp:strobeCannotGetThrough
#[test]
fn strobe_cannot_get_through() {
    let Some(mut b) = bench((64, 36)) else {
        return eprintln!("no graphics API here: skipped");
    };
    let source = include_str!("strobe.glsl");
    let info = parse_effect(source).expect("test effect reads");
    b.r.prepare(&info, source).expect("strobe compiles");
    for calm in [false, true] {
        let (mut vals, mut times) = (vec![], vec![]);
        for i in 0..400 {
            let px = b.frame("strobe", None, 0.0, calm);
            vals.push(mean_luma(&px));
            times.push(i as f64 / 60.0);
        }
        let tail = &vals[60..];
        let lo = tail.iter().cloned().fold(f64::MAX, f64::min);
        let hi = tail.iter().cloned().fold(f64::MIN, f64::max);
        eprintln!("a black and white strobe comes out between {lo:.3} and {hi:.3} (calm: {calm})");
        assert!(hi - lo < 0.1, "a swing this big counts as a flash");
        assert!(worst_flashes_per_second(&vals, &times) <= 3);
    }
}

#[test]
fn the_visualizer_draws_and_reads_back_on_the_card() {
    let Some((device, queue, _)) = gpu() else {
        return eprintln!("no graphics API here: skipped");
    };
    let mut v = Visualizer::new(device, queue).unwrap();
    v.set_size(1280, 720);
    let tap = v.tap();
    tap.set_rate(48000);
    v.set_running(true);
    let mut at = 0usize;
    for _ in 0..30 {
        let chunk: Vec<i16> = (at..at + 800)
            .flat_map(|i| {
                let x = ((i as f64 * 0.05).sin() * 12000.0) as i16;
                [x, x]
            })
            .collect();
        at += 800;
        tap.write(&chunk);
        assert!(v.step_dt(1.0 / 60.0).unwrap());
    }
    assert!(v.uses_gpu());
    let f = v.frame().expect("a picture");
    assert!(
        f.width <= 960 && f.height <= 540,
        "modest: {}x{}",
        f.width,
        f.height
    );
    assert_eq!(f.pixels.len(), (f.width * f.height * 4) as usize);
    assert!(v.texture().is_some());
    // Changing effects blends and settles.
    v.controls_mut().next();
    for _ in 0..400 {
        v.step_dt(1.0 / 60.0).unwrap();
    }
    v.set_running(false);
    assert!(v.next_frame_in().is_none());
}

// Was: frames were sent to the card with nothing waiting on them, and a slow one (a software renderer) fell
// further behind until the driver gave up. At most two are with the card at once.
#[test]
fn a_slow_card_is_never_more_than_two_frames_behind() {
    let Some(mut b) = bench((640, 360)) else {
        return eprintln!("no graphics API here: skipped");
    };
    b.r.prepare_builtin("skyline").unwrap();
    for _ in 0..120 {
        b.draw("skyline", None, 0.0, false);
        assert!(b.r.frames_in_flight() <= 2, "{}", b.r.frames_in_flight());
    }
}

#[test]
fn many_threads_can_ask_for_the_card_at_once() {
    let names: Vec<_> = std::thread::scope(|s| {
        let asked: Vec<_> = (0..8)
            .map(|_| s.spawn(|| headless_device().map(|(_, _, name)| name)))
            .collect();
        asked.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(names.iter().all(|n| *n == names[0]), "{names:?}");
}
