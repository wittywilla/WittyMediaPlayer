//! wmp-core: the player's logic that is neither drawing nor decoding: themes, settings, keys, menus, the queue,
//! subtitles, disc guide and memory, the extent reader, colour and time helpers, and rip names.

pub mod cd;
pub mod color;
pub mod disc_guide;
pub mod disc_memory;
pub mod extent_reader;
pub mod icons;
pub mod keys;
pub mod kinds;
pub mod menus;
pub mod options;
pub mod queue;
pub mod rip;
pub mod settings;
pub mod subtitles;
pub mod theme;
pub mod theme_import;
pub mod trouble;
pub mod video;
pub mod words;

/// The WGSL shaders, ported from the old GLSL with the same maths. `quad` is the shared vertex stage;
/// join it in front of `video` or `overlay` (`format!("{QUAD}\n{VIDEO}")`) to make a module.
pub mod shaders {
    pub const QUAD: &str = include_str!("../shaders/quad.wgsl");
    pub const VIDEO: &str = include_str!("../shaders/video.wgsl");
    pub const OVERLAY: &str = include_str!("../shaders/overlay.wgsl");

    pub fn video_module() -> String {
        format!("{QUAD}\n{VIDEO}")
    }

    pub fn overlay_module() -> String {
        format!("{QUAD}\n{OVERLAY}")
    }
}

#[cfg(test)]
mod theme_tests;
