//! What a music file says of itself, for the queue and an album's page. The file is opened and nothing of it is played.

use std::path::Path;

use ffm::format::context::Input;
use ffm::format::stream::Disposition;
use ffm::media;
use ffmpeg_next as ffm;

use crate::ff;
use crate::loudness::Loudness;
use crate::player::{duration_of, open_file};

/// A song's own words. Empty is unsaid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Whose album it is, where that is another.
    pub album_artist: String,
    pub year: String,
    /// Its number on its disc, and that disc's of the album. 0 is unsaid.
    pub track: u32,
    pub disc: u32,
    /// How long it is, in seconds. 0 is unknown.
    pub seconds: f64,
    /// It carries a picture.
    pub cover: bool,
}

/// A tag by name, from the file or else from its sound: some kinds of file keep them there. Case doesn't matter.
fn find(input: &Input, name: &str) -> Option<String> {
    let whole = input.metadata().get(name).map(str::to_string);
    whole
        .or_else(|| {
            let sound = input.streams().best(media::Type::Audio)?;
            sound.metadata().get(name).map(str::to_string)
        })
        .map(|words| words.trim().to_string())
        .filter(|words| !words.is_empty())
}

/// The first number of `3`, `03` or `3/12`.
fn number(words: &str) -> u32 {
    let digits = words.trim();
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse().unwrap_or(0)
}

pub(crate) fn tags_of(input: &Input) -> Tags {
    let get = |name: &str| find(input, name).unwrap_or_default();
    let year: String = get("date").chars().take(4).collect();
    Tags {
        title: get("title"),
        artist: get("artist"),
        album: get("album"),
        album_artist: get("album_artist"),
        year: if year.chars().all(|c| c.is_ascii_digit()) {
            year
        } else {
            String::new()
        },
        track: number(&get("track")),
        disc: number(&get("disc")),
        seconds: duration_of(input),
        cover: input
            .streams()
            .any(|s| s.disposition().contains(Disposition::ATTACHED_PIC)),
    }
}

pub(crate) fn loudness_of(input: &Input) -> Loudness {
    Loudness::of(|name| find(input, name))
}

/// Reads a file's tags. `None` when it can't be read, or has no sound.
pub fn read_tags(path: &Path) -> Option<Tags> {
    crate::init();
    let input = open_file(path, || false).ok()?;
    input.streams().best(media::Type::Audio)?;
    Some(tags_of(&input))
}

/// The picture a file carries, as the bytes of a JPEG or PNG.
pub fn read_cover(path: &Path) -> Option<Vec<u8>> {
    crate::init();
    let input = open_file(path, || false).ok()?;
    let at = input
        .streams()
        .find(|s| s.disposition().contains(Disposition::ATTACHED_PIC))?
        .index();
    ff::attached_pic(&input, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_number_is_read_with_or_without_the_total() {
        assert_eq!(number("3/12"), 3);
        assert_eq!(number(" 07 "), 7);
        assert_eq!(number("A1"), 0);
        assert_eq!(number(""), 0);
    }
}
