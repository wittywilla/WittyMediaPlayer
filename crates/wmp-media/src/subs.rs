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

/// Plain words from an ASS event line: dialogue fields and override tags off.
pub fn ass_text(line: &str) -> String {
    // ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text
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
    out.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ").trim().to_string()
}

const LANGUAGES: &[(&str, &str, &str)] = &[
    ("en", "eng", "English"),
    ("fr", "fra", "French"),
    ("de", "deu", "German"),
    ("es", "spa", "Spanish"),
    ("it", "ita", "Italian"),
    ("pt", "por", "Portuguese"),
    ("nl", "nld", "Dutch"),
    ("sv", "swe", "Swedish"),
    ("da", "dan", "Danish"),
    ("no", "nor", "Norwegian"),
    ("nb", "nob", "Norwegian Bokmal"),
    ("fi", "fin", "Finnish"),
    ("is", "isl", "Icelandic"),
    ("pl", "pol", "Polish"),
    ("cs", "ces", "Czech"),
    ("sk", "slk", "Slovak"),
    ("hu", "hun", "Hungarian"),
    ("ro", "ron", "Romanian"),
    ("bg", "bul", "Bulgarian"),
    ("el", "ell", "Greek"),
    ("tr", "tur", "Turkish"),
    ("ru", "rus", "Russian"),
    ("uk", "ukr", "Ukrainian"),
    ("he", "heb", "Hebrew"),
    ("ar", "ara", "Arabic"),
    ("fa", "fas", "Persian"),
    ("hi", "hin", "Hindi"),
    ("bn", "ben", "Bengali"),
    ("ta", "tam", "Tamil"),
    ("th", "tha", "Thai"),
    ("vi", "vie", "Vietnamese"),
    ("id", "ind", "Indonesian"),
    ("ms", "msa", "Malay"),
    ("zh", "zho", "Chinese"),
    ("ja", "jpn", "Japanese"),
    ("ko", "kor", "Korean"),
    ("ca", "cat", "Catalan"),
    ("hr", "hrv", "Croatian"),
    ("sr", "srp", "Serbian"),
    ("sl", "slv", "Slovenian"),
    ("lt", "lit", "Lithuanian"),
    ("lv", "lav", "Latvian"),
    ("et", "est", "Estonian"),
    ("la", "lat", "Latin"),
];

/// A language's name for menus, from a two or three letter code ("fra" is French).
pub fn language_name(code: &str) -> String {
    let c = code.trim().to_ascii_lowercase();
    if c.is_empty() || c == "und" {
        return "Unknown language".to_string();
    }
    let base = c.split(['-', '_']).next().unwrap_or(&c);
    // Bibliographic three-letter codes some files use.
    let base = match base {
        "fre" => "fra",
        "ger" => "deu",
        "dut" => "nld",
        "chi" => "zho",
        "cze" => "ces",
        "gre" => "ell",
        "ice" => "isl",
        "rum" => "ron",
        "slo" => "slk",
        "per" => "fas",
        "may" => "msa",
        other => other,
    };
    LANGUAGES.iter().find(|(a, b, _)| *a == base || *b == base).map(|(_, _, n)| n.to_string()).unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_languages() {
        assert_eq!(language_name("fra"), "French");
        assert_eq!(language_name("fre"), "French");
        assert_eq!(language_name("en-GB"), "English");
        assert_eq!(language_name(""), "Unknown language");
        assert_eq!(language_name("zzz"), "zzz");
    }

    #[test]
    fn strips_ass_markup() {
        assert_eq!(ass_text("0,0,Default,,0,0,0,,{\\i1}Hello\\Nthere{\\i0}"), "Hello\nthere");
        assert_eq!(ass_text("just words"), "just words");
    }
}
