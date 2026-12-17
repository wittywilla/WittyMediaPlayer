// SPDX-License-Identifier: GPL-3.0-or-later
//! The music visualizer for the audio screen.
//!
//! * [`tap`]: the lock-free ring the audio thread copies into.
//! * [`analysis`]: spectrum, waves, bands and beats, as WittyVisualizer hears them.
//! * [`limiter`]: the flash guard, always on, with WittyVisualizer's limits.
//! * [`effects`]: the shader effects' descriptions, settings, order and colours.
//! * [`shaders`]: puts the GLSL together and turns it into WGSL.
//! * [`gpu`]: draws the effects with wgpu, into a texture, with a readback path.
//! * [`cpu`]: the processor-drawn fallback, for machines with no graphics card.
//! * [`controls`]: next, previous, random, favourite, strength and calm.
//! * [`visualizer`]: all of it together, for the window.
#![forbid(unsafe_code)]

pub mod analysis;
pub mod controls;
pub mod cpu;
pub mod effects;
pub mod gpu;
pub mod limiter;
pub mod shaders;
pub mod spectrum;
pub mod tap;
pub mod visualizer;

pub use analysis::{AudioFrame, Analyzer, FFT_SIZE};
pub use controls::{ControlKey, Controls};
pub use effects::{Budget, Cycle, EffectInfo, Palettes, Settings};
pub use limiter::{FlashLimiter, GuardLimits, GUARD, GUARD_CALM};
pub use spectrum::spectrum_bands;
pub use tap::SampleTap;
pub use visualizer::{Frame, VisualError, Visualizer};
