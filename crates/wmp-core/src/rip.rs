//! What an audio CD copy writes: the formats and qualities on offer, how files get named (safely, and
//! never over something already there), and the choices the CD screen remembers.

use crate::say;
use crate::words::tr;
use std::path::{Path, PathBuf};

use crate::settings::CdSettings;

// ------------------------------------------------------------------ names

const MAX_PART: usize = 120; // characters in one folder or file name

fn is_bad_char(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20
}

fn is_reserved(s: &str) -> bool {
    let lower = s.to_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    let b = stem.as_bytes();
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (b.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && b[3].is_ascii_digit())
}

/// One folder or file name made safe: no characters Windows refuses, no leading dots, no reserved
/// device names, not too long. A part can't climb out of the folder.
pub fn safe_part(s: &str) -> String {
    let replaced: String = s
        .chars()
        .map(|c| if is_bad_char(c) { '_' } else { c })
        .collect();
    let mut s = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    let s = s.trim_start_matches('.').to_string();
    let mut s = if is_reserved(&s) { format!("_{s}") } else { s };
    if s.chars().count() > MAX_PART {
        s = s
            .chars()
            .take(MAX_PART)
            .collect::<String>()
            .trim()
            .to_string();
    }
    s
}

/// A name for a disc image or a file: `label.extension`, with the label made safe for any system.
pub fn suggested_image_name(label: &str, extension: &str) -> String {
    let mut name: String = label
        .trim()
        .chars()
        .map(|c| if is_bad_char(c) { '_' } else { c })
        .collect();
    while name.ends_with('.') || name.ends_with(' ') {
        name.pop();
    }
    if name.is_empty() {
        name = tr("Disc").to_string();
    }
    format!("{name}.{extension}")
}

/// What a track's file name is made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RipNames {
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub title: String,
    pub year: String,
    pub track: u32,
    pub tracks: u32,
    pub disc: u32,
}

pub const DEFAULT_RIP_TEMPLATE: &str = "{albumartist}/{album}/{track} {title}";

pub fn default_rip_template() -> &'static str {
    DEFAULT_RIP_TEMPLATE
}

/// The file's place under the chosen folder, from a template such as `{albumartist}/{album}/{track}
/// {title}`. Names come from outside, so each part is made safe: it can't climb out of the folder, or
/// be a name Windows won't take.
pub fn rip_relative_path(template: &str, n: &RipNames, extension: &str) -> String {
    let or_else = |a: &str, b: &str| {
        if a.trim().is_empty() {
            b.to_string()
        } else {
            a.to_string()
        }
    };
    let track_no = format!("{:02}", n.track);
    let album_artist = or_else(&n.album_artist, &or_else(&n.artist, tr("Unknown artist")));
    let tokens: Vec<(&str, String)> = vec![
        ("{albumartist}", album_artist.clone()),
        ("{artist}", or_else(&n.artist, &album_artist)),
        ("{album}", or_else(&n.album, tr("Unknown album"))),
        (
            "{title}",
            or_else(&n.title, &say!("Track {track_no}", track_no)),
        ),
        ("{track}", track_no.clone()),
        ("{tracks}", n.tracks.to_string()),
        (
            "{disc}",
            if n.disc > 0 {
                n.disc.to_string()
            } else {
                String::new()
            },
        ),
        ("{year}", n.year.chars().take(4).collect()),
    ];
    // The template's own slashes make folders. A slash in a song's name doesn't.
    let mut parts = Vec::new();
    for raw in template
        .replace('\\', "/")
        .split('/')
        .filter(|p| !p.is_empty())
    {
        let mut part = raw.to_string();
        for (k, v) in &tokens {
            part = part.replace(k, &safe_part(v));
        }
        let part = safe_part(&part);
        if !part.is_empty() {
            parts.push(part);
        }
    }
    if parts.is_empty() {
        parts.push(say!("Track {track_no}", track_no));
    }
    format!("{}.{extension}", parts.join("/"))
}

/// `path`, or `path` with a number added if something's already there (or its `.part` is). `None` after
/// a thousand tries.
pub fn unique_path(path: &Path) -> Option<PathBuf> {
    let taken = |p: &Path| {
        let mut part = p.as_os_str().to_owned();
        part.push(".part");
        p.exists() || Path::new(&part).exists()
    };
    if !taken(path) {
        return Some(path.to_path_buf());
    }
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    for i in 2..1000 {
        let name = match &ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let next = dir.join(name);
        if !taken(&next) {
            return Some(next);
        }
    }
    None
}

// ------------------------------------------------------------------ formats

#[derive(Clone, Debug, PartialEq)]
pub struct RipQuality {
    pub id: &'static str,
    pub label: &'static str,
    /// Bits per second, for a set rate.
    pub bitrate: u32,
    /// The encoder's own quality scale, when it isn't a set rate.
    pub vbr: Option<i32>,
    pub compression: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RipFormat {
    pub id: &'static str,
    pub name: &'static str,
    pub extension: &'static str,
    pub muxer: &'static str,
    pub codec: &'static str,
    pub lossless: bool,
    pub qualities: Vec<RipQuality>,
    pub default_quality: usize,
}

fn q(
    id: &'static str,
    label: &'static str,
    bitrate: u32,
    vbr: Option<i32>,
    compression: Option<i32>,
) -> RipQuality {
    RipQuality {
        id,
        label,
        bitrate,
        vbr,
        compression,
    }
}

/// Every format the player writes, in the order the CD screen offers them.
pub fn rip_formats() -> Vec<RipFormat> {
    let kbit = |id, label, rate| q(id, label, rate, None, None);
    vec![
        RipFormat {
            id: "flac",
            name: "FLAC (lossless)",
            extension: "flac",
            muxer: "flac",
            codec: "flac",
            lossless: true,
            qualities: vec![
                q("5", tr("Balanced"), 0, None, Some(5)),
                q("8", tr("Smallest files, slower"), 0, None, Some(8)),
                q("0", tr("Fastest, bigger files"), 0, None, Some(0)),
            ],
            default_quality: 0,
        },
        RipFormat {
            id: "alac",
            name: "ALAC (lossless, in .m4a)",
            extension: "m4a",
            muxer: "ipod",
            codec: "alac",
            lossless: true,
            qualities: vec![q("", tr("Lossless"), 0, None, None)],
            default_quality: 0,
        },
        RipFormat {
            id: "wav",
            name: "WAV (uncompressed)",
            extension: "wav",
            muxer: "wav",
            codec: "pcm_s16le",
            lossless: true,
            qualities: vec![q("", tr("Exactly as on the disc"), 0, None, None)],
            default_quality: 0,
        },
        RipFormat {
            id: "mp3",
            name: "MP3",
            extension: "mp3",
            muxer: "mp3",
            codec: "libmp3lame",
            lossless: false,
            qualities: vec![
                kbit("320", "320 kbit/s", 320_000),
                kbit("256", "256 kbit/s", 256_000),
                kbit("192", "192 kbit/s", 192_000),
                kbit("128", "128 kbit/s", 128_000),
                q("v0", tr("Variable, about 245 kbit/s"), 0, Some(0), None),
                q("v2", tr("Variable, about 190 kbit/s"), 0, Some(2), None),
            ],
            default_quality: 0,
        },
        RipFormat {
            id: "aac",
            name: "AAC (in .m4a)",
            extension: "m4a",
            muxer: "ipod",
            codec: "aac",
            lossless: false,
            qualities: vec![
                kbit("256", "256 kbit/s", 256_000),
                kbit("192", "192 kbit/s", 192_000),
                kbit("128", "128 kbit/s", 128_000),
            ],
            default_quality: 0,
        },
        RipFormat {
            id: "opus",
            name: tr("Opus"),
            extension: "opus",
            muxer: "ogg",
            codec: "libopus",
            lossless: false,
            qualities: vec![
                kbit("192", "192 kbit/s", 192_000),
                kbit("128", "128 kbit/s", 128_000),
                kbit("96", "96 kbit/s", 96_000),
            ],
            default_quality: 1,
        },
        RipFormat {
            id: "vorbis",
            name: tr("Ogg Vorbis"),
            extension: "ogg",
            muxer: "ogg",
            codec: "libvorbis",
            lossless: false,
            qualities: vec![
                q("q8", tr("Quality 8, about 256 kbit/s"), 0, Some(8), None),
                q("q6", tr("Quality 6, about 192 kbit/s"), 0, Some(6), None),
                q("q4", tr("Quality 4, about 128 kbit/s"), 0, Some(4), None),
            ],
            default_quality: 1,
        },
    ]
}

pub fn rip_format(id: &str) -> Option<RipFormat> {
    rip_formats().into_iter().find(|f| f.id == id)
}

/// The quality ids of a format, in order.
pub fn qualities_of(format: &str) -> Vec<&'static str> {
    rip_format(format)
        .map(|f| f.qualities.iter().map(|q| q.id).collect())
        .unwrap_or_default()
}

/// What the CD screen has chosen for a copy, and what it remembers between runs: the format and the
/// quality last used with each, the folder, the name template, checked reading and the drive offset.
#[derive(Clone, Debug, PartialEq)]
pub struct RipOptions {
    pub format: String,
    pub quality: String,
    pub folder: String,
    pub template: String,
    pub secure: bool,
    pub offset: i32,
    /// Compare copies with other people's, by the databases that keep their checksums.
    pub compare: bool,
    last_quality: std::collections::BTreeMap<String, String>,
}

impl RipOptions {
    /// What was used last time. `default_folder` is the music folder when nothing was chosen yet.
    pub fn from_settings(s: &CdSettings, default_folder: &str) -> RipOptions {
        let format = if rip_format(&s.format).is_some() {
            s.format.clone()
        } else {
            rip_formats()[0].id.to_string()
        };
        let mut o = RipOptions {
            format,
            quality: String::new(),
            folder: s
                .folder
                .clone()
                .unwrap_or_else(|| default_folder.to_string()),
            template: s
                .template
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_RIP_TEMPLATE.to_string()),
            secure: s.secure,
            offset: s.offset,
            compare: s.compare,
            last_quality: s.quality.clone(),
        };
        o.refill_qualities();
        o
    }

    pub fn save_to(&self, s: &mut CdSettings) {
        s.format = self.format.clone();
        let mut last = self.last_quality.clone();
        last.insert(self.format.clone(), self.quality.clone());
        s.quality = last;
        s.folder = Some(self.folder.clone());
        s.template = Some(self.template.clone());
        s.secure = self.secure;
        s.offset = self.offset;
        s.compare = self.compare;
    }

    /// The format's quality: the one last used with it, else its default.
    fn refill_qualities(&mut self) {
        let Some(f) = rip_format(&self.format) else {
            return;
        };
        self.quality = f
            .qualities
            .get(f.default_quality)
            .map(|q| q.id.to_string())
            .unwrap_or_default();
        if let Some(last) = self.last_quality.get(&self.format)
            && !last.is_empty()
            && f.qualities.iter().any(|q| q.id == last)
        {
            self.quality = last.clone();
        }
    }

    /// Changes the format (an unknown one is ignored) and takes its remembered or default quality.
    pub fn select_format(&mut self, id: &str) {
        if rip_format(id).is_some() {
            self.last_quality
                .insert(self.format.clone(), self.quality.clone());
            self.format = id.to_string();
            self.refill_qualities();
        }
    }

    /// The panel names a format by its name, a quality by its label.
    pub fn select_format_named(&mut self, name: &str) {
        if let Some(f) = rip_formats().into_iter().find(|f| f.name == name) {
            self.select_format(f.id);
        }
    }

    pub fn select_quality_labelled(&mut self, label: &str) {
        if let Some(f) = rip_format(&self.format)
            && let Some(q) = f.qualities.iter().find(|q| q.label == label)
        {
            self.quality = q.id.to_string();
        }
    }

    /// Steps to the next (or, with a negative step, previous) format, wrapping round.
    pub fn cycle_format(&mut self, step: i32) {
        let all = rip_formats();
        let at = all.iter().position(|f| f.id == self.format).unwrap_or(0) as i32;
        let next = (at + step).rem_euclid(all.len() as i32) as usize;
        self.select_format(all[next].id);
    }

    /// Steps to the next (or previous) quality of this format, wrapping round.
    pub fn cycle_quality(&mut self, step: i32) {
        let ids = qualities_of(&self.format);
        if ids.is_empty() {
            return;
        }
        let at = ids.iter().position(|i| *i == self.quality).unwrap_or(0) as i32;
        self.quality = ids[(at + step).rem_euclid(ids.len() as i32) as usize].to_string();
    }

    /// All of it at once, as `CdPage::setRipOptions` takes it: an unknown format or quality, or an empty
    /// quality or template, changes nothing.
    pub fn set(
        &mut self,
        format: &str,
        quality: &str,
        folder: &str,
        template: &str,
        secure: bool,
        offset: i32,
    ) {
        if rip_format(format).is_some() {
            self.select_format(format);
        }
        if !quality.is_empty() && qualities_of(&self.format).contains(&quality) {
            self.quality = quality.to_string();
        }
        self.folder = folder.to_string();
        if !template.is_empty() {
            self.template = template.to_string();
        }
        self.secure = secure;
        self.offset = offset;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: tests/tst_core.cpp:ripNamesAreSafe
    #[test]
    fn rip_names_are_safe() {
        let mut n = RipNames {
            artist: "AC/DC".into(),
            album: "..\\..\\Windows".into(),
            title: "What? <Now>: \"Yes\" | no*".into(),
            track: 3,
            tracks: 12,
            year: "2001-05-01".into(),
            ..Default::default()
        };
        assert_eq!(
            rip_relative_path(default_rip_template(), &n, "flac"),
            "AC_DC/_.._Windows/03 What_ _Now__ _Yes_ _ no_.flac"
        );
        assert_eq!(
            rip_relative_path("{year} {album}/{track}", &n, "mp3"),
            "2001 _.._Windows/03.mp3"
        );
        // A template can't climb out of the folder either.
        for t in [
            "../../x/{title}",
            "..\\..\\{track}",
            "C:/x/{track}",
            "/{track}",
        ] {
            let path = rip_relative_path(t, &n, "flac");
            assert!(
                !path.starts_with('/') && !path.contains("../") && !path.contains(':'),
                "{path}"
            );
        }
        let blank = RipNames {
            track: 1,
            ..Default::default()
        };
        assert_eq!(
            rip_relative_path(default_rip_template(), &blank, "wav"),
            "Unknown artist/Unknown album/01 Track 01.wav"
        );
        assert_eq!(rip_relative_path("", &blank, "wav"), "Track 01.wav");
        n.title = "CON".into();
        assert_eq!(rip_relative_path("{title}", &n, "wav"), "_CON.wav");
        n.title = "x".repeat(500);
        assert!(rip_relative_path("{title}", &n, "wav").len() < 130);
    }

    // Was: tests/tst_core.cpp:ripNamesNeverOverwrite
    #[test]
    fn rip_names_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("song.flac");
        assert_eq!(unique_path(&a).unwrap(), a);
        std::fs::File::create(&a).unwrap();
        assert_eq!(unique_path(&a).unwrap(), dir.path().join("song (2).flac"));
        std::fs::File::create(dir.path().join("song (2).flac.part")).unwrap();
        assert_eq!(unique_path(&a).unwrap(), dir.path().join("song (3).flac"));
    }

    // Was: tests/tst_core.cpp:imageNames
    #[test]
    fn image_names() {
        assert_eq!(suggested_image_name("MY_DISC", "iso"), "MY_DISC.iso");
        assert_eq!(suggested_image_name("a/b:c?", "img"), "a_b_c_.img");
        assert_eq!(suggested_image_name("  ", "iso"), "Disc.iso");
        assert_eq!(suggested_image_name("Trailing. ", "iso"), "Trailing.iso");
    }

    // Was: src/cd/audioencoder.cpp buildFormats (the CD screen's formats and qualities)
    #[test]
    fn formats_and_qualities_are_the_screens() {
        let all = rip_formats();
        let ids: Vec<_> = all.iter().map(|f| f.id).collect();
        assert_eq!(ids, ["flac", "alac", "wav", "mp3", "aac", "opus", "vorbis"]);
        assert_eq!(qualities_of("flac"), ["5", "8", "0"]);
        assert_eq!(
            qualities_of("mp3"),
            ["320", "256", "192", "128", "v0", "v2"]
        );
        assert_eq!(qualities_of("aac"), ["256", "192", "128"]);
        assert_eq!(qualities_of("opus"), ["192", "128", "96"]);
        assert_eq!(qualities_of("vorbis"), ["q8", "q6", "q4"]);
        assert_eq!(
            rip_format("wav").unwrap().qualities[0].label,
            "Exactly as on the disc"
        );
        assert_eq!(rip_format("alac").unwrap().qualities[0].label, "Lossless");
        assert_eq!(rip_format("flac").unwrap().qualities[0].label, "Balanced");
        assert!(
            rip_format("opus").unwrap().qualities[rip_format("opus").unwrap().default_quality].id
                == "128"
        );
        assert!(all.iter().filter(|f| f.lossless).count() == 3);
    }

    #[test]
    fn options_default_cycle_and_remember() {
        let mut s = CdSettings::default();
        let mut o = RipOptions::from_settings(&s, "/music");
        assert_eq!(
            (o.format.as_str(), o.quality.as_str(), o.folder.as_str()),
            ("flac", "5", "/music")
        );
        assert_eq!(o.template, DEFAULT_RIP_TEMPLATE);
        assert!(o.secure && o.offset == 0);
        o.select_format("opus");
        assert_eq!(o.quality, "128"); // the format's own default
        o.cycle_quality(1);
        assert_eq!(o.quality, "96");
        o.cycle_quality(1);
        assert_eq!(o.quality, "192"); // wraps
        o.cycle_format(1);
        assert_eq!(o.format, "vorbis");
        o.cycle_format(-2);
        assert_eq!(o.format, "aac");
        o.select_format("opus");
        assert_eq!(o.quality, "192"); // what was last used with it
        // Unknown choices change nothing.
        o.set("nonsense", "999", "/x", "", false, 12);
        assert_eq!((o.format.as_str(), o.quality.as_str()), ("opus", "192"));
        assert_eq!((o.folder.as_str(), o.secure, o.offset), ("/x", false, 12));
        o.select_format_named("MP3");
        o.select_quality_labelled("Variable, about 245 kbit/s");
        assert_eq!((o.format.as_str(), o.quality.as_str()), ("mp3", "v0"));
        o.save_to(&mut s);
        let again = RipOptions::from_settings(&s, "/music");
        assert_eq!(
            (again.format.as_str(), again.quality.as_str()),
            ("mp3", "v0")
        );
        assert_eq!(again.folder, "/x");
        assert_eq!(
            RipOptions::from_settings(
                &CdSettings {
                    format: "zzz".into(),
                    ..CdSettings::default()
                },
                ""
            )
            .format,
            "flac"
        );
    }
}
