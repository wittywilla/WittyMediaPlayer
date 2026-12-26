//! The kinds of file the player opens, by their names: what the Open dialog lists, what a folder is played from, and
//! what the File types page says.

use crate::later;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub const VIDEO: &[&str] = &[
    "mkv", "mk3d", "mp4", "m4v", "mov", "qt", "avi", "divx", "webm", "ts", "m2ts", "mts", "m2t",
    "tp", "trp", "mpg", "mpeg", "mpe", "m1v", "m2v", "vob", "evo", "wmv", "asf", "wtv", "flv",
    "f4v", "ogv", "ogm", "3gp", "3g2", "mj2", "mxf", "gxf", "nut", "rm", "rmvb", "ivf", "y4m",
    "h261", "h263", "h264", "264", "avc", "h265", "265", "hevc", "h266", "266", "vvc", "vc1",
    "obu", "drc", "av1", "dv", "nsv", "nuv", "roq", "bik", "bk2", "smk", "mve", "flc", "fli",
    "ismv", "mod", "tod", "pva", "ty", "amv", "xmv", "thp", "usm",
];
pub const AUDIO: &[&str] = &[
    "mp3", "mp2", "mp1", "mpa", "m2a", "flac", "wav", "w64", "rf64", "m4a", "m4b", "m4r", "aac",
    "adts", "loas", "latm", "ogg", "oga", "opus", "spx", "wma", "aiff", "aif", "aifc", "afc",
    "caf", "ape", "wv", "tta", "tak", "mpc", "shn", "ac3", "eac3", "ec3", "ac4", "dts", "dtshd",
    "thd", "truehd", "mlp", "amr", "awb", "au", "snd", "voc", "ra", "dsf", "dff", "mka", "gsm",
    "ilbc", "lbc", "c2", "aa3", "oma", "at3", "qcp", "s3m", "xm", "it", "mptm", "stm", "mtm",
    "med", "okt", "ult", "nsf", "nsfe", "spc", "vgm", "vgz", "gbs", "hes", "kss", "ay", "gym",
    "adx", "aix",
];
pub const DISC_IMAGES: &[&str] = &[
    "iso", "img", "udf", "bin", "cue", "toc", "ccd", "mds", "nrg", "chd",
];
pub const SUBTITLES: &[&str] = &["srt", "ass", "ssa", "vtt"];

/// The groups, as a page names them.
pub const GROUPS: &[(&str, &[&str])] = &[
    (later!("Video"), VIDEO),
    (later!("Audio"), AUDIO),
    (later!("Disc images"), DISC_IMAGES),
    (
        later!("Subtitles, beside a video or dropped on it"),
        SUBTITLES,
    ),
];

fn one_of(path: &Path, kinds: &[&str]) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| kinds.contains(&e.as_str()))
}

/// Video or audio, by its name.
pub fn is_media(path: &Path) -> bool {
    one_of(path, VIDEO) || one_of(path, AUDIO)
}

/// Audio, by its name.
pub fn is_audio(path: &Path) -> bool {
    one_of(path, AUDIO)
}

/// Endings that are never video or sound to play: a folder's pictures, words and lists aren't looked into.
const NOT_MEDIA: &[&str] = &[
    "txt",
    "nfo",
    "md",
    "pdf",
    "doc",
    "docx",
    "rtf",
    "log",
    "ini",
    "db",
    "dat",
    "json",
    "xml",
    "htm",
    "html",
    "url",
    "lnk",
    "jpg",
    "jpeg",
    "png",
    "gif",
    "bmp",
    "webp",
    "tif",
    "tiff",
    "heic",
    "svg",
    "ico",
    "srt",
    "ass",
    "ssa",
    "vtt",
    "sub",
    "idx",
    "sup",
    "smi",
    "lrc",
    "m3u",
    "m3u8",
    "pls",
    "xspf",
    "mpd",
    "sdp",
    "zip",
    "rar",
    "7z",
    "gz",
    "tar",
    "exe",
    "msi",
    "dll",
    "so",
    "dylib",
    "app",
    "part",
    "crdownload",
    "torrent",
    "sfv",
    "md5",
    "accurip",
    "ifo",
    "bup",
    "clpi",
    "mpls",
    "bdmv",
];

/// The most files of one folder whose ending says nothing that are looked into.
const MOST_LOOKS: usize = 200;

/// Video or audio: by its name, else (an ending that says nothing, or none) by what `look` finds in it.
pub fn is_media_or(path: &Path, look: &dyn Fn(&Path) -> bool) -> bool {
    is_media(path) || (!one_of(path, NOT_MEDIA) && !one_of(path, DISC_IMAGES) && look(path))
}

/// Words that are an address on a network, which this player opens nothing from. A drive's letter is no scheme.
pub fn is_address(words: &str) -> bool {
    words.trim().split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && !scheme.eq_ignore_ascii_case("file")
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// A folder that is a disc, or holds one: the engine opens those.
pub fn is_disc_folder(folder: &Path) -> bool {
    let named = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_uppercase())
            .is_some_and(|n| n == "VIDEO_TS" || n == "BDMV")
    };
    named(folder)
        || std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| named(&e.path()) || one_of(&e.path(), &["ifo"]))
}

/// The video and audio files in a folder, in the order a person counts: 2 before 10. Not what is in its folders.
/// `look` says what a file with an unknown ending, or none, holds.
pub fn media_in(folder: &Path, look: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let looks = std::cell::Cell::new(0);
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            // The folder's own list says what most are, which spares a look at each of a large one.
            let file = |e: &std::fs::DirEntry| match e.file_type() {
                Ok(kind) if kind.is_symlink() => e.path().is_file(),
                kind => kind.is_ok_and(|k| k.is_file()),
            };
            let takes = !name.starts_with('.')
                && file(&e)
                && (is_media(Path::new(&name))
                    || is_media_or(Path::new(&name), &|_| {
                        looks.set(looks.get() + 1);
                        looks.get() <= MOST_LOOKS && look(&e.path())
                    }));
            takes.then(|| (name, e.path()))
        })
        .collect();
    found.sort_by(|a, b| counted(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));
    // No more than the queue holds: the rest would only take memory.
    found.truncate(crate::queue::MOST);
    found.into_iter().map(|f| f.1).collect()
}

/// Compares names with the numbers in them as numbers.
fn counted(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let number = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (na, nb) = (number(a), number(b));
        if na > 0 && nb > 0 {
            let (x, y) = (
                a[..na].trim_start_matches('0'),
                b[..nb].trim_start_matches('0'),
            );
            let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if order != Ordering::Equal {
                return order;
            }
            (a, b) = (&a[na..], &b[nb..]);
            continue;
        }
        let (mut ca, mut cb) = (a.chars(), b.chars());
        match (ca.next(), cb.next()) {
            (Some(x), Some(y)) if x == y => (a, b) = (ca.as_str(), cb.as_str()),
            (x, y) => return x.cmp(&y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_told_from_paths() {
        for a in [
            "https://example.test/a.mkv",
            "rtsp://example.test/live",
            " smb://box/films/a.mkv",
        ] {
            assert!(is_address(a), "{a}");
        }
        for p in [
            "/films/a.mkv",
            "C:\\films\\a.mkv",
            "C://films/a.mkv",
            "file:///films/a.mkv",
            "\\\\box\\films\\a.mkv",
            "a film: part 2.mkv",
        ] {
            assert!(!is_address(p), "{p}");
        }
    }

    #[test]
    fn a_folder_is_played_in_the_order_a_person_counts() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "Part 10.mkv",
            "part 2.MKV",
            "part 1.mkv",
            "notes.txt",
            "list.m3u",
            "._part 1.mkv",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("more.mkv")).unwrap();
        let names: Vec<String> = media_in(dir.path(), &|_| false)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["part 1.mkv", "part 2.MKV", "Part 10.mkv"]);
        assert!(!is_disc_folder(dir.path()));
        std::fs::create_dir(dir.path().join("video_ts")).unwrap();
        assert!(is_disc_folder(dir.path()));
        assert!(is_disc_folder(&dir.path().join("video_ts")));
    }
}
