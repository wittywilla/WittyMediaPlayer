// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
//! What the player opens: every format the linked FFmpeg reads, but for the ones that are lists pointing elsewhere,
//! and the words for a file that can't be played.

use crate::ff;
use ffmpeg_next::{codec, format, media};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use wmp_core::words::filled;

/// Never opened, whatever a file holds: these read other files, patterns of names or addresses that the file itself
/// names (playlists, manifests, network sessions, scripts and discs). A file is the one the viewer chose, and no more.
pub const REFERENCING: &[&str] = &[
    "concat",
    "hls",
    "dash",
    "imf",
    "sdp",
    "rtsp",
    "rtp",
    "sap",
    "image2",
    "vapoursynth",
    "avisynth",
    "dvdvideo",
    "lavfi",
    "vobsub",
];

/// The demuxers FFmpeg may pick: all it has but [`REFERENCING`].
pub fn media_formats() -> &'static str {
    static ALL: OnceLock<String> = OnceLock::new();
    ALL.get_or_init(|| {
        crate::init();
        ff::demuxer_names()
            .into_iter()
            .filter(|names| !names.split(',').any(|n| REFERENCING.contains(&n)))
            .collect::<Vec<_>>()
            .join(",")
    })
}

/// Enough of a file's start to tell what it is.
const LOOK: u64 = 1 << 20;

/// What the start of a file looks like: the demuxer's names, its full name, and how sure FFmpeg is (0 to 100).
fn looks_like(path: &Path) -> Option<(String, String, i32)> {
    crate::init();
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(LOOK)
        .read_to_end(&mut head)
        .ok()?;
    ff::probe(&head, path)
}

/// Whether a file with an ending that says nothing (or none) holds video or sound: a look at what is in it.
pub fn plays(path: &Path) -> bool {
    // Under this, FFmpeg is only guessing.
    const SURE: i32 = 25;
    if !path.is_file() || looks_like(path).is_none_or(|(_, _, sure)| sure <= SURE) {
        return false;
    }
    crate::player::open_file(path, || false).is_ok_and(|input| {
        input.streams().any(|s| {
            matches!(
                s.parameters().medium(),
                media::Type::Audio | media::Type::Video
            )
        })
    })
}

/// Why a file that FFmpeg wouldn't open can't be played.
pub(crate) fn not_opened(path: &Path) -> String {
    match looks_like(path) {
        Some((names, long, _)) if names.split(',').any(|n| REFERENCING.contains(&n)) => filled(
            "This is a list that points to other files or addresses ({container}), which WittyMediaPlayer doesn't open.",
            &[("container", &long)],
        ),
        Some((_, long, _)) => filled(
            "WittyMediaPlayer can't read this file. It looks like {container}, and it may be damaged or not finished.",
            &[("container", &long)],
        ),
        None => wmp_core::words::tr(
            "WittyMediaPlayer can't read this file: what is in it isn't any video or sound format it knows.",
        )
        .to_string(),
    }
}

/// The name of what holds the streams.
pub(crate) fn container(input: &format::context::Input) -> String {
    input.format().description().to_string()
}

/// A stream's codec in words; its four-letter code when FFmpeg has no name for it.
pub(crate) fn codec_words(params: &codec::Parameters) -> String {
    ff::codec_words(params)
}
