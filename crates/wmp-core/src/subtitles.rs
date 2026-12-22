//! Text subtitles: reading SRT, WebVTT and ASS/SSA files, finding the files that sit beside a video
//! (`Movie.srt`, `Movie.en.srt`), naming languages, and laying subtitle text out over the picture.

use crate::words::tr;
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{
    BIG5, EUC_KR, Encoding, GBK, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
use std::path::{Path, PathBuf};

/// More than this many cues in one file is cut, and a file larger than this is not read.
pub const MAX_CUES: usize = 4000;
pub const MAX_SIDECAR_BYTES: u64 = 16 * 1024 * 1024;
/// A cue with no end shows for this long.
pub const DEFAULT_CUE_SECONDS: f64 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub forced: bool,
    pub id: u64,
}

/// The cues showing at a time, by index into a sorted list.
pub fn active_cues(cues: &[SubtitleCue], at: f64) -> Vec<&SubtitleCue> {
    cues.iter()
        .filter(|c| c.start <= at && at < c.end)
        .collect()
}

// ------------------------------------------------------------------ reading

/// A subtitle file's text. A byte order mark says which Unicode it is; without one it is UTF-8 if it reads as
/// that; else the encoding files in `language` are usually written in (`pl`, `gre`, `zh-TW`, or empty); and where
/// there is none, or more than one, the text itself is looked at.
pub fn decode_text(bytes: &[u8], language: &str) -> String {
    let (encoding, mark) = match Encoding::for_bom(bytes) {
        Some(marked) => marked,
        None => match std::str::from_utf8(bytes) {
            Ok(s) => return s.to_string(),
            Err(_) => (
                usual_encoding(language).unwrap_or_else(|| detect(bytes, language)),
                0,
            ),
        },
    };
    encoding
        .decode_without_bom_handling(&bytes[mark..])
        .0
        .into_owned()
}

/// The one encoding older files in a language are written in. `None` when there are several, or it isn't known.
fn usual_encoding(language: &str) -> Option<&'static Encoding> {
    let tag = language.to_ascii_lowercase();
    let (language, rest) = tag.split_once('-').unwrap_or((&tag, ""));
    Some(match language {
        "en" | "eng" | "fr" | "fre" | "fra" | "de" | "ger" | "deu" | "es" | "spa" | "it"
        | "ita" | "pt" | "por" | "nl" | "dut" | "nld" | "da" | "dan" | "sv" | "swe" | "no"
        | "nor" | "nb" | "nob" | "nn" | "nno" | "fi" | "fin" | "is" | "ice" | "isl" | "ca"
        | "cat" | "eu" | "baq" | "eus" | "gl" | "glg" | "id" | "ind" | "ms" | "may" | "msa"
        | "sq" | "alb" | "sqi" => WINDOWS_1252,
        "pl" | "pol" | "cs" | "cze" | "ces" | "sk" | "slo" | "slk" | "hu" | "hun" | "sl"
        | "slv" | "hr" | "hrv" | "bs" | "bos" | "ro" | "rum" | "ron" => WINDOWS_1250,
        "bg" | "bul" | "uk" | "ukr" | "be" | "bel" | "mk" | "mac" | "mkd" => WINDOWS_1251,
        "el" | "gre" | "ell" => WINDOWS_1253,
        "tr" | "tur" | "az" | "aze" => WINDOWS_1254,
        "he" | "heb" | "iw" => WINDOWS_1255,
        "ar" | "ara" | "fa" | "per" | "fas" | "ur" | "urd" => WINDOWS_1256,
        "lt" | "lit" | "lv" | "lav" | "et" | "est" => WINDOWS_1257,
        "vi" | "vie" => WINDOWS_1258,
        "th" | "tha" => WINDOWS_874,
        "ko" | "kor" => EUC_KR,
        "zh" | "chi" | "zho" if ["tw", "hk", "mo", "hant"].contains(&rest) => BIG5,
        "zh" | "chi" | "zho" if ["cn", "sg", "hans"].contains(&rest) => GBK,
        _ => return None,
    })
}

/// The encoding the text looks like, helped by the language where it is one with several.
fn detect(bytes: &[u8], language: &str) -> &'static Encoding {
    let language = language.to_ascii_lowercase();
    let country: Option<&[u8]> = match language.split('-').next().unwrap_or_default() {
        "ru" | "rus" => Some(b"ru"),
        "ja" | "jpn" => Some(b"jp"),
        "zh" | "chi" | "zho" => Some(b"cn"),
        "sr" | "srp" => Some(b"rs"),
        _ => None,
    };
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    detector.guess(country, Utf8Detection::Deny)
}

/// `1:02:03,450`, `02:03.450`, `0:00:01.50` (ASS centiseconds) as seconds.
fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut secs = 0.0;
    for p in &parts[..parts.len() - 1] {
        secs = secs * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    let last: f64 = parts[parts.len() - 1].trim().parse().ok()?;
    // Hours and minutes were folded into `secs` as minutes.
    Some(secs * 60.0 + last)
}

fn unescape_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// Words with the markup taken off: `<i>`, `<font ...>`, `{\an8}` and the like.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut depth_angle = false;
    let mut depth_brace = false;
    for c in line.chars() {
        match c {
            '<' if !depth_brace => depth_angle = true,
            '>' if depth_angle => depth_angle = false,
            '{' if !depth_angle => depth_brace = true,
            '}' if depth_brace => depth_brace = false,
            _ if depth_angle || depth_brace => {}
            _ => out.push(c),
        }
    }
    unescape_entities(&out)
}

fn finish(mut cues: Vec<SubtitleCue>) -> Vec<SubtitleCue> {
    cues.retain(|c| !c.text.is_empty());
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues.truncate(MAX_CUES);
    for (i, c) in cues.iter_mut().enumerate() {
        c.id = i as u64 + 1;
    }
    cues
}

fn timing_line(line: &str) -> Option<(f64, f64)> {
    let (a, b) = line.split_once("-->")?;
    let start = parse_time(a)?;
    // After the end time come cue settings in WebVTT.
    let end = parse_time(b.split_whitespace().next()?)?;
    Some((start, end))
}

/// SRT and WebVTT share a shape: blocks of an optional id, a timing line and text lines.
pub fn parse_srt_or_vtt(text: &str) -> Vec<SubtitleCue> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(at) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        // WebVTT's notes and styles are not cues, even if they hold an arrow.
        if lines.first().is_some_and(|l| {
            l.starts_with("NOTE") || l.starts_with("STYLE") || l.starts_with("REGION")
        }) {
            continue;
        }
        let Some((start, end)) = timing_line(lines[at]) else {
            continue;
        };
        let words: Vec<String> = lines[at + 1..]
            .iter()
            .map(|l| plain(l).trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        cues.push(SubtitleCue {
            start,
            end: if end > start {
                end
            } else {
                start + DEFAULT_CUE_SECONDS
            },
            text: words.join("\n"),
            forced: false,
            id: 0,
        });
    }
    finish(cues)
}

/// Plain words from an ASS event text: override tags off, `\N` a new line, `\h` a space.
pub fn ass_text(s: &str) -> String {
    let mut t = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '{' => in_tag = true,
            '}' if in_tag => in_tag = false,
            _ if in_tag => {}
            _ => t.push(c),
        }
    }
    t.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

pub fn parse_ass(text: &str) -> Vec<SubtitleCue> {
    let (mut start_i, mut end_i, mut text_i, mut fields) = (None, None, None, 0usize);
    let mut in_events = false;
    let mut cues = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(f) = line.strip_prefix("Format:") {
            let names: Vec<String> = f.split(',').map(|n| n.trim().to_lowercase()).collect();
            fields = names.len();
            start_i = names.iter().position(|n| n == "start");
            end_i = names.iter().position(|n| n == "end");
            text_i = names.iter().position(|n| n == "text");
        } else if let Some(d) = line.strip_prefix("Dialogue:") {
            let (Some(si), Some(ei), Some(ti)) = (start_i, end_i, text_i) else {
                continue;
            };
            let parts: Vec<&str> = d.trim_start().splitn(fields.max(1), ',').collect();
            if parts.len() <= ti.max(si).max(ei) {
                continue;
            }
            if let (Some(start), Some(end)) = (parse_time(parts[si]), parse_time(parts[ei])) {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: ass_text(parts[ti]),
                    forced: false,
                    id: 0,
                });
            }
        }
    }
    finish(cues)
}

/// A subtitle file by its extension (`srt`, `vtt`, `ass`, `ssa`).
pub fn parse_by_extension(ext: &str, bytes: &[u8], language: &str) -> Vec<SubtitleCue> {
    let text = decode_text(bytes, language);
    match ext.to_ascii_lowercase().as_str() {
        "ass" | "ssa" => parse_ass(&text),
        "srt" | "vtt" => parse_srt_or_vtt(&text),
        _ => Vec::new(),
    }
}

// ------------------------------------------------------------------ files beside a video

/// A subtitle file next to a video.
#[derive(Clone, Debug, PartialEq)]
pub struct SidecarTrack {
    pub path: PathBuf,
    /// `en` from `Movie.en.srt`, or empty.
    pub language: String,
    /// The file's name.
    pub title: String,
    pub cues: Vec<SubtitleCue>,
}

/// Whether `file_name` is a subtitle file of the video named `base`: `base.srt`, `base.en.srt`, in any
/// case, with `.srt`, `.ass`, `.ssa` or `.vtt`. Returns the language part (maybe empty).
pub fn sidecar_language(base: &str, file_name: &str) -> Option<String> {
    let lower = file_name.to_lowercase();
    let ext = [".srt", ".ass", ".ssa", ".vtt"]
        .into_iter()
        .find(|e| lower.ends_with(e))?;
    let stem = &file_name[..file_name.len() - ext.len()];
    let rest = stem
        .get(..base.len())
        .filter(|h| h.to_lowercase() == base.to_lowercase())
        .map(|_| &stem[base.len()..])?;
    if rest.is_empty() {
        return Some(String::new());
    }
    let lang = rest.strip_prefix('.')?;
    let ok = (2..=8).contains(&lang.chars().count())
        && lang.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
    ok.then(|| lang.to_string())
}

/// The subtitle files beside a video that have something in them, by file name.
pub fn find_sidecars(video: &Path) -> Vec<SidecarTrack> {
    let (Some(dir), Some(base)) = (
        video.parent(),
        video.file_stem().map(|s| s.to_string_lossy().into_owned()),
    ) else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let mut out = Vec::new();
    for name in names {
        let Some(language) = sidecar_language(&base, &name) else {
            continue;
        };
        out.extend(
            read_file_in(&dir.join(&name), &language)
                .map(|track| SidecarTrack { language, ..track }),
        );
    }
    out
}

/// A subtitle file by its name's ending.
pub fn is_subtitle_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["srt", "ass", "ssa", "vtt"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

/// A subtitle file, with no language. `None` when it can't be read, is too large or has no lines.
pub fn read_file(path: &Path) -> Option<SidecarTrack> {
    read_file_in(path, "")
}

/// [`read_file`], for a file whose name says what language it is in.
fn read_file_in(path: &Path, language: &str) -> Option<SidecarTrack> {
    if std::fs::metadata(path).map_or(true, |m| m.len() > MAX_SIDECAR_BYTES) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let cues = parse_by_extension(&ext, &bytes, language);
    (!cues.is_empty()).then(|| SidecarTrack {
        path: path.to_path_buf(),
        language: String::new(),
        title: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        cues,
    })
}

// ------------------------------------------------------------------ language names

/// A language's name in English, from its two- or three-letter code. "und" and empty are "Unknown
/// language"; a code that isn't known is returned as it is.
pub fn language_name(code: &str) -> String {
    let c = code.trim().to_lowercase();
    if c.is_empty() || c == "und" {
        return tr("Unknown language").into();
    }
    let primary = c.split(['-', '_']).next().unwrap_or(&c);
    let name = match primary {
        "ar" | "ara" => tr("Arabic"),
        "bg" | "bul" => tr("Bulgarian"),
        "ca" | "cat" => tr("Catalan"),
        "cs" | "cze" | "ces" => tr("Czech"),
        "da" | "dan" => tr("Danish"),
        "de" | "ger" | "deu" => tr("German"),
        "el" | "gre" | "ell" => tr("Greek"),
        "en" | "eng" => tr("English"),
        "es" | "spa" => tr("Spanish"),
        "et" | "est" => tr("Estonian"),
        "fa" | "per" | "fas" => tr("Persian"),
        "fi" | "fin" => tr("Finnish"),
        "fr" | "fre" | "fra" => tr("French"),
        "he" | "heb" => tr("Hebrew"),
        "hi" | "hin" => tr("Hindi"),
        "hr" | "hrv" => tr("Croatian"),
        "hu" | "hun" => tr("Hungarian"),
        "id" | "ind" => tr("Indonesian"),
        "is" | "ice" | "isl" => tr("Icelandic"),
        "it" | "ita" => tr("Italian"),
        "ja" | "jpn" => tr("Japanese"),
        "ko" | "kor" => tr("Korean"),
        "lt" | "lit" => tr("Lithuanian"),
        "lv" | "lav" => tr("Latvian"),
        "ms" | "may" | "msa" => tr("Malay"),
        "nb" | "nob" => tr("Norwegian Bokmål"),
        "nl" | "dut" | "nld" => tr("Dutch"),
        "no" | "nor" => tr("Norwegian"),
        "pl" | "pol" => tr("Polish"),
        "pt" | "por" => tr("Portuguese"),
        "ro" | "rum" | "ron" => tr("Romanian"),
        "ru" | "rus" => tr("Russian"),
        "sk" | "slo" | "slk" => tr("Slovak"),
        "sl" | "slv" => tr("Slovenian"),
        "sr" | "srp" => tr("Serbian"),
        "sv" | "swe" => tr("Swedish"),
        "th" | "tha" => tr("Thai"),
        "tr" | "tur" => tr("Turkish"),
        "uk" | "ukr" => tr("Ukrainian"),
        "vi" | "vie" => tr("Vietnamese"),
        "zh" | "chi" | "zho" => tr("Chinese"),
        _ => return code.to_string(),
    };
    name.to_string()
}

// ------------------------------------------------------------------ laying text over the picture

/// The canvas subtitle text is drawn on: 1280 wide and the shape of the picture, so it scales with the
/// window. Returns width, height and the text's pixel size.
pub fn subtitle_canvas(frame_w: u32, frame_h: u32) -> (u32, u32, u32) {
    let w = 1280;
    let h = if frame_w > 0 && frame_h > 0 {
        w * frame_h / frame_w
    } else {
        720
    };
    (w, h, 24.max(h / 18))
}

/// What the renderer's font says at the subtitle pixel size.
pub struct TextMetrics<'a> {
    pub advance: &'a dyn Fn(&str) -> i32,
    pub ascent: i32,
    pub line_spacing: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLine {
    pub text: String,
    /// Left edge, centring the line on the canvas.
    pub x: i32,
    /// Baseline.
    pub y: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLayout {
    pub canvas_w: u32,
    pub box_h: u32,
    pub lines: Vec<SubtitleLine>,
    /// White words with a dark edge this wide, in canvas pixels.
    pub outline_width: f32,
    /// Where the picture goes, in frame units (0 to 1): low in the frame.
    pub rect: (f32, f32, f32, f32),
}

/// Wraps text to 90% of the canvas and places each line, centred.
pub fn layout_subtitle(
    text: &str,
    canvas_w: u32,
    canvas_h: u32,
    pixel: u32,
    m: &TextMetrics,
) -> SubtitleLayout {
    let max_width = (canvas_w * 9 / 10) as i32;
    let mut wrapped: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut rest: Vec<char> = para.trim().chars().collect();
        while !rest.is_empty() {
            let s: String = rest.iter().collect();
            if (m.advance)(&s) <= max_width {
                wrapped.push(s);
                break;
            }
            let head = |n: usize| rest[..n].iter().collect::<String>();
            let mut cut = rest.len();
            while cut > 0 && ((m.advance)(&head(cut)) > max_width || rest[cut - 1] != ' ') {
                cut -= 1;
            }
            if cut == 0 {
                cut = rest.len();
                while cut > 1 && (m.advance)(&head(cut)) > max_width {
                    cut -= 1;
                }
            }
            wrapped.push(head(cut).trim().to_string());
            rest = rest[cut..]
                .iter()
                .collect::<String>()
                .trim()
                .chars()
                .collect();
        }
    }
    let line_h = m.line_spacing;
    let box_h = line_h * wrapped.len() as i32 + pixel as i32 / 2;
    let mut y = m.ascent + pixel as i32 / 4;
    let mut lines = Vec::new();
    for t in wrapped {
        let x = (canvas_w as i32 - (m.advance)(&t)) / 2;
        lines.push(SubtitleLine { text: t, x, y });
        y += line_h;
    }
    let frac = box_h as f32 / canvas_h as f32;
    SubtitleLayout {
        canvas_w,
        box_h: box_h.max(0) as u32,
        lines,
        outline_width: pixel as f32 / 7.0,
        rect: (0.0, 0.94 - frac, 1.0, frac),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{EUC_JP, KOI8_R, SHIFT_JIS};

    // Was: tests/tst_core.cpp:readsSidecarSubtitles (the file lookup and parsing; playback is wmp-media's)
    #[test]
    fn reads_sidecar_subtitles() {
        let d = tempfile::tempdir().unwrap();
        let movie = d.path().join("movie.mkv");
        std::fs::write(&movie, b"not really a movie").unwrap();
        std::fs::write(
            d.path().join("movie.en.srt"),
            "1\n00:00:00,500 --> 00:00:04,000\nFrom beside the file\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("Movie.srt"),
            "1\r\n00:00:01,000 --> 00:00:02,000\r\n<i>Plain</i> one\r\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("movie.fr.vtt"),
            "WEBVTT\n\n00:01.000 --> 00:02.500 line:90%\n<c.yellow>Salut</c>\n",
        )
        .unwrap();
        std::fs::write(d.path().join("movie.empty.srt"), "").unwrap();
        std::fs::write(
            d.path().join("moviebonus.srt"),
            "1\n00:00:01,000 --> 00:00:02,000\nOther\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("other.srt"),
            "1\n00:00:01,000 --> 00:00:02,000\nOther\n",
        )
        .unwrap();
        let found = find_sidecars(&movie);
        let names: Vec<_> = found
            .iter()
            .map(|t| (t.title.as_str(), t.language.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("movie.en.srt", "en"),
                ("movie.fr.vtt", "fr"),
                ("Movie.srt", "")
            ]
        );
        let side = found.iter().find(|t| t.language == "en").unwrap();
        assert_eq!(side.cues.len(), 1);
        assert_eq!(side.cues[0].text, "From beside the file");
        assert_eq!((side.cues[0].start, side.cues[0].end), (0.5, 4.0));
        assert_eq!(active_cues(&side.cues, 1.0).len(), 1);
        assert!(active_cues(&side.cues, 4.0).is_empty());
        assert_eq!(found[2].cues[0].text, "Plain one");
        assert_eq!(found[1].cues[0].text, "Salut");
        assert_eq!(found[1].cues[0].start, 1.0);
        assert_eq!(language_name(&side.language), "English");
    }

    #[test]
    fn sidecar_names() {
        assert_eq!(sidecar_language("movie", "movie.srt"), Some(String::new()));
        assert_eq!(sidecar_language("movie", "MOVIE.EN.SRT"), Some("EN".into()));
        assert_eq!(
            sidecar_language("movie", "movie.zh-Hans.ass"),
            Some("zh-Hans".into())
        );
        assert_eq!(sidecar_language("movie", "movie.x.srt"), None); // one letter is no language
        assert_eq!(sidecar_language("movie", "movie2.srt"), None);
        assert_eq!(sidecar_language("movie", "movie.txt"), None);
        assert_eq!(sidecar_language("é", "é.srt"), Some(String::new()));
    }

    #[test]
    fn ass_files_read() {
        let ass = "[Script Info]\nTitle: x\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\an8}Hello, {\\i1}world\\Nsecond\n\
            Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Later\n";
        let cues = parse_ass(ass);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hello, world\nsecond");
        assert_eq!((cues[0].start, cues[0].end), (1.0, 3.5));
    }

    /// `text` as a file in `encoding` would hold it.
    fn written(encoding: &'static Encoding, text: &str) -> Vec<u8> {
        let (bytes, _, lost) = encoding.encode(text);
        assert!(!lost, "{text} doesn't fit {}", encoding.name());
        bytes.into_owned()
    }

    #[test]
    fn windows_quotes_dashes_and_the_euro_read() {
        let bytes = b"\x93So\x94 \x96 it\x92s \x805\x85";
        let text = "\u{201c}So\u{201d} \u{2013} it\u{2019}s \u{20ac}5\u{2026}";
        assert_eq!(decode_text(bytes, "en"), text);
        assert_eq!(decode_text(bytes, "pt-BR"), text);
    }

    #[test]
    fn each_language_reads_in_its_usual_encoding() {
        for (language, encoding, text) in [
            ("fr", WINDOWS_1252, "Voil\u{e0}, c\u{2019}est \u{e9}t\u{e9}"),
            ("pl", WINDOWS_1250, "Zażółć gęślą jaźń"),
            ("cze", WINDOWS_1250, "Příliš žluťoučký kůň"),
            ("bg", WINDOWS_1251, "Здравей, свят"),
            ("el", WINDOWS_1253, "Καλημέρα κόσμε"),
            ("tr", WINDOWS_1254, "Şişli İğne ışık"),
            ("he", WINDOWS_1255, "שלום עולם"),
            ("ar", WINDOWS_1256, "مرحبا بالعالم"),
            ("lt", WINDOWS_1257, "Ąžuolas šiaurėje"),
            ("vi", WINDOWS_1258, "Đă ơư êô"),
            ("th", WINDOWS_874, "สวัสดี"),
            ("ko", EUC_KR, "안녕하세요"),
            ("zh-CN", GBK, "你好，世界"),
            ("zh-TW", BIG5, "你好，世界"),
        ] {
            assert_eq!(
                decode_text(&written(encoding, text), language),
                text,
                "{language}"
            );
        }
    }

    #[test]
    fn a_text_with_no_usual_encoding_is_looked_at() {
        let russian = "Я не знаю, где он сейчас. Мы должны найти его до того, как стемнеет, иначе будет поздно.";
        for encoding in [WINDOWS_1251, KOI8_R] {
            assert_eq!(decode_text(&written(encoding, russian), "ru"), russian);
        }
        let japanese = "彼が今どこにいるのか分かりません。暗くなる前に見つけなければなりません。";
        for encoding in [SHIFT_JIS, EUC_JP] {
            assert_eq!(decode_text(&written(encoding, japanese), "ja"), japanese);
        }
        let french = "Je ne sais pas où il est. Nous devons le retrouver avant la nuit, sinon ce sera trop tard \u{2013} déjà.";
        assert_eq!(decode_text(&written(WINDOWS_1252, french), ""), french);
    }

    #[test]
    fn odd_encodings_and_junk_read() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi", "pl"), "hi");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'h', 0, b'i', 0], ""), "hi");
        assert_eq!(decode_text(&[0xFE, 0xFF, 0, b'h', 0, b'i'], ""), "hi");
        assert_eq!(decode_text("zażółć".as_bytes(), "en"), "zażółć");
        assert!(parse_srt_or_vtt("nothing here").is_empty());
        assert!(parse_srt_or_vtt("1\n00:00:01,000 --> nonsense\nx\n").is_empty());
        // Too many cues are cut.
        let many: String = (0..MAX_CUES + 50)
            .map(|i| format!("{i}\n00:00:{:02},000 --> 00:00:59,000\nx\n\n", i % 59))
            .collect();
        assert_eq!(parse_srt_or_vtt(&many).len(), MAX_CUES);
    }

    #[test]
    fn language_names() {
        assert_eq!(language_name("und"), "Unknown language");
        assert_eq!(language_name(""), "Unknown language");
        assert_eq!(language_name("fra"), "French");
        assert_eq!(language_name("pt-BR"), "Portuguese");
        assert_eq!(language_name("tlh"), "tlh");
    }

    #[test]
    fn subtitles_wrap_and_sit_low() {
        let adv = |s: &str| s.chars().count() as i32 * 20;
        let m = TextMetrics {
            advance: &adv,
            ascent: 30,
            line_spacing: 40,
        };
        let (w, h, pixel) = subtitle_canvas(1920, 1080);
        assert_eq!((w, h, pixel), (1280, 720, 40));
        let long = "word ".repeat(40);
        let l = layout_subtitle(&format!("short\n{long}"), w, h, pixel, &m);
        assert!(l.lines.len() >= 4);
        assert!(l.lines.iter().all(|x| adv(&x.text) <= 1152));
        assert_eq!(l.lines[0].text, "short");
        assert_eq!(l.lines[0].x, (1280 - 100) / 2);
        assert_eq!(l.lines[0].y, 30 + 10);
        assert_eq!(l.lines[1].y, 80);
        let frac = l.box_h as f32 / 720.0;
        assert!((l.rect.1 - (0.94 - frac)).abs() < 1e-6);
        // A word too long for a line is broken.
        let l = layout_subtitle(&"x".repeat(100), w, h, pixel, &m);
        assert_eq!(l.lines.len(), 2);
        assert_eq!(subtitle_canvas(0, 0).1, 720);
    }
}
