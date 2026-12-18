//! Subtitle cues, language names and track lists: what the window shows in its menus and over the picture.

use std::sync::Arc;

/// One audio or subtitle stream a viewer can pick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackInfo {
    /// Stream index in a file, or sidecar number with `external` set.
    pub index: i32,
    pub language: String,
    pub title: String,
    pub codec: String,
    pub channels: u32,
    pub external: bool,
    pub forced: bool,
    pub is_default: bool,
}

/// A bitmap subtitle (from a disc or a picture-based format).
#[derive(Clone, Debug)]
pub struct SubtitleImage {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGBA, straight alpha, rows with no gaps.
    pub rgba: Arc<Vec<u8>>,
    /// Where it goes, in 0..1 of the picture: x, y, width, height.
    pub rect: [f32; 4],
}

/// One subtitle on screen: a picture or words.
#[derive(Clone, Debug)]
pub struct SubtitleCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub image: Option<SubtitleImage>,
    pub forced: bool,
    pub id: u64,
}

pub use wmp_core::subtitles::language_name;

/// Plain words from the event text FFmpeg's decoders give for a subtitle (ReadOrder,Layer,Style,Name,MarginL,MarginR,
/// MarginV,Effect,Text): the fields and override tags off.
pub fn ass_text(line: &str) -> String {
    let mut commas = 0;
    let mut text = line;
    for (i, c) in line.char_indices() {
        if c == ',' {
            commas += 1;
            if commas == 8 {
                text = &line[i + 1..];
                break;
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ass_markup() {
        assert_eq!(
            ass_text("0,0,Default,,0,0,0,,{\\i1}Hello\\Nthere{\\i0}"),
            "Hello\nthere"
        );
        assert_eq!(ass_text("just words"), "just words");
    }
}
