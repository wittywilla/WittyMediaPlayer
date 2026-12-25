//! wmp-media: decoding and playback (FFmpeg), sound output and the CD rip encoders.
#![allow(
    clippy::type_complexity,
    clippy::needless_update,
    clippy::chunks_exact_to_as_chunks,
    clippy::collapsible_if
)]
//!
//! Build note: with no pkg-config on a machine, point `FFMPEG_DIR` at an FFmpeg install before running cargo
//! (macOS with Homebrew: `FFMPEG_DIR=/opt/homebrew/opt/ffmpeg`).

pub mod audiooutput;
pub mod cdstream;
#[cfg(all(feature = "clips", target_os = "macos"))]
pub mod clips;
pub mod clock;
#[cfg(all(feature = "device", not(vega)))]
mod device;
#[cfg(all(feature = "device", vega))]
#[path = "device_host.rs"]
mod device;
#[cfg(all(feature = "device", vega))]
pub use device::{Pulls, set_speakers};
pub mod encoder;
mod ff;
pub mod formats;
mod gapless;
mod eq;
mod layout;
pub mod loudness;
pub mod music;
pub mod picture;
pub mod player;
pub mod renderer;
pub mod ripper;
mod room;
mod steady;
pub mod subs;
pub mod tags;
pub mod timeline;

pub use audiooutput::{AudioOutput, NullSink, SampleTap};
pub use cdstream::{CdPcmSource, CdStream, MemoryCd};
pub use clock::{Clock, ManualClock, SharedClock, SystemClock};
pub use encoder::{
    AudioEncoder, RipFormat, RipQuality, TrackTags, encoder_available, rip_format, rip_formats,
};
pub use eq::{EQ_BANDS, EQ_MAX_DB, EQ_PRESETS, Equalizer};
pub use loudness::{Level, Loudness};
pub use formats::plays;
pub use music::{Music, short_sound};
pub use tags::{Tags, read_cover, read_tags};

/// Whether this computer has a hardware video decoding device that starts (for tests and the about box).
pub fn hardware_decoding_available() -> bool {
    ff::hw_available()
}

pub use player::{
    ByteSource, Bytes, Chapter, CoverArt, Event, Hdr, HwTest, MAX_SPEED, MIN_SPEED, Matrix,
    MediaSource, OpenOptions, Pixels, Planes, Player, PlayerState, PlayerStats, Primaries,
    SOUND_MAX_SPEED, Status, Transfer, VideoFrame,
};
pub use ripper::{
    CdRipper, PcmRipSource, RipEvent, RipJob, RipNotice, RipResult, RipSource, RipTrackJob,
};
pub use subs::{SubtitleCue, SubtitleImage, TrackInfo, language_name};
pub use timeline::{TimeSegment, Timeline};

/// What the linked FFmpeg was configured with, and the protocols it has: for the no-network check.
pub mod build_info {
    pub use crate::ff::{configuration, hardware_decoders, knows_protocol, protocol_names};
}

use std::sync::Once;

/// Starts FFmpeg (once) and quietens its log. Every entry point calls this for itself.
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ffmpeg_next::init();
        ffmpeg_next::util::log::set_level(ffmpeg_next::util::log::Level::Fatal);
    });
}
