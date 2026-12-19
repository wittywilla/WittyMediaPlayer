//! Copying a disc to an `.iso` or `.img` in the window's own process: one JSON line per report on the output, and a
//! flag the caller sets to stop.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::{
    CODE_AUDIO_CD, CODE_NO_MEDIA, CODE_NOT_VIDEO, CODE_PROTECTED, CODE_UNREADABLE, DiscChecks,
    FileSource, ImagingError, KIND_DVD, KIND_FILE, MSG_DVD_PROTECTED, MSG_NO_MEDIA, Options,
    Progress, Source, check_out, copy,
};
use crate::drives;

/// Makes the first letter a capital, for a sentence made of an error.
pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn say(out: &mut dyn Write, p: &Progress) {
    if let Ok(line) = serde_json::to_string(p) {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn open_source(path: &str, drive: bool) -> Result<Box<dyn Source>, String> {
    if drive {
        return drives::open_raw(path)
            .map(|d| Box::new(d) as Box<dyn Source>)
            .map_err(|e| e.to_string());
    }
    FileSource::open(Path::new(path))
        .map(|f| Box::new(f) as Box<dyn Source>)
        .map_err(|e| e.to_string())
}

/// Copies a disc, printing one JSON line per report. Setting `cancel` stops it (Ctrl+C, a Stop button, ...), and the
/// partial file goes with it. Returns the exit code.
pub fn run_image_with(
    source: &str,
    out: &str,
    cancel: &AtomicBool,
    checks: &dyn DiscChecks,
    stdout: &mut dyn Write,
) -> i32 {
    let fail = |stdout: &mut dyn Write, code: &str, msg: &str| {
        say(
            stdout,
            &Progress {
                event: "error".into(),
                code: code.into(),
                message: msg.into(),
                ..Progress::default()
            },
        );
        1
    };
    let (mut path, mut drive) = (source.to_string(), false);
    if drives::is_drive_root(&path) {
        path = drives::normalize_root(&path);
        drive = true;
    }
    if drive && !drives::has_media(&path) {
        return fail(stdout, CODE_NO_MEDIA, MSG_NO_MEDIA);
    }
    // Writing the image onto the disc being copied can't work, and on a hard disk it would be a surprise to
    // overwrite the source.
    if drive && let Ok(abs) = std::path::absolute(out) {
        let a = abs.to_string_lossy();
        if a.len() >= 2 && a.as_bytes()[1] == b':' && a[..2].eq_ignore_ascii_case(&path[..2]) {
            return fail(
                stdout,
                "destination",
                "The image can't be saved on the disc it's copied from. Pick another folder.",
            );
        }
    }
    let kind = match checks.classify(Path::new(&path)) {
        Ok(k) => k,
        Err(e) => {
            return fail(
                stdout,
                CODE_UNREADABLE,
                &format!("This disc couldn't be read: {e}"),
            );
        }
    };
    if kind == KIND_FILE {
        return fail(
            stdout,
            CODE_NOT_VIDEO,
            "Only discs and disc images can be copied.",
        );
    }
    if drive && drives::is_audio_cd(&path) {
        return fail(
            stdout,
            CODE_AUDIO_CD,
            "This is an audio CD, which has no files to put in an image.",
        );
    }
    if drive && kind == KIND_DVD && drives::protection(&path) == drives::PROTECTION_CSS {
        return fail(stdout, CODE_PROTECTED, MSG_DVD_PROTECTED);
    }
    if let Err(r) = checks.check_protected(Path::new(&path), &kind, drive) {
        return fail(stdout, &r.code, &r.message);
    }
    let src = match open_source(&path, drive) {
        Ok(s) => s,
        Err(e) => {
            return fail(
                stdout,
                CODE_UNREADABLE,
                &format!("This disc couldn't be read: {e}"),
            );
        }
    };
    if let Err(e) = check_out(Path::new(out), src.size()) {
        return fail(
            stdout,
            "destination",
            &format!("{}.", capitalize(&e.to_string())),
        );
    }
    let res = {
        let mut report = |p: &Progress| say(&mut *stdout, p);
        let mut opt = Options::new(out);
        opt.kind = kind;
        opt.progress = Some(&mut report);
        opt.checks = Some(checks);
        opt.cancel = Some(cancel);
        copy(src.as_ref(), opt)
    };
    match res {
        Ok(done) => {
            say(stdout, &done);
            0
        }
        Err(ImagingError::Refused(r)) => fail(stdout, &r.code, &r.message),
        Err(ImagingError::Cancelled) => fail(
            stdout,
            "cancelled",
            "The copy was stopped, and the partial file removed.",
        ),
        Err(e) => fail(
            stdout,
            "failed",
            &format!("{}.", capitalize(&e.to_string())),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imaging::{KIND_DATA, Refusal};
    use std::io;

    struct Fake;
    impl DiscChecks for Fake {
        fn classify(&self, path: &Path) -> io::Result<String> {
            std::fs::metadata(path)?;
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
            Ok(if matches!(ext.as_deref(), Some("iso" | "img")) {
                KIND_DATA
            } else {
                KIND_FILE
            }
            .into())
        }
        fn check_protected(&self, _: &Path, _: &str, _: bool) -> Result<(), Refusal> {
            Ok(())
        }
    }

    fn image_reports(source: &Path, out: &Path) -> (Vec<Progress>, i32) {
        let mut buf = Vec::new();
        let code = run_image_with(
            &source.to_string_lossy(),
            &out.to_string_lossy(),
            &AtomicBool::new(false),
            &Fake,
            &mut buf,
        );
        let reports = String::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        (reports, code)
    }

    // Was: engine/main_test.go:TestImageOfADataDisc
    #[test]
    fn image_of_a_data_disc() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("data.iso");
        let want = b"sector..".repeat(2048);
        std::fs::write(&input, &want).unwrap();
        let out = dir.path().join("copy.img");
        let (r, code) = image_reports(&input, &out);
        let last = r.last().unwrap();
        assert!(
            code == 0 && last.event == "done" && last.kind == KIND_DATA,
            "{code} {r:?}"
        );
        assert!(last.verified);
        assert_eq!(std::fs::read(&out).unwrap(), want, "the copy differs");
        // It never overwrites, and says so.
        let (r, code) = image_reports(&input, &out);
        assert!(
            code != 0 && r[0].message.contains("never overwrites"),
            "{code} {r:?}"
        );
        assert_eq!(r[0].code, "destination");
    }

    #[test]
    fn image_stops_when_the_flag_is_set() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("data.iso");
        std::fs::write(&input, vec![0u8; 1 << 20]).unwrap();
        let out = dir.path().join("copy.iso");
        let mut buf = Vec::new();
        let cancel = AtomicBool::new(true);
        let code = run_image_with(
            &input.to_string_lossy(),
            &out.to_string_lossy(),
            &cancel,
            &Fake,
            &mut buf,
        );
        assert_eq!(code, 1);
        assert!(
            String::from_utf8(buf)
                .unwrap()
                .contains("\"code\":\"cancelled\"")
        );
        assert!(!out.exists() && !dir.path().join("copy.iso.part").exists());
    }

    // Was: engine/main_test.go:TestImageRefusals
    #[test]
    fn image_refusals() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        std::fs::write(&movie, "x").unwrap();
        let (r, code) = image_reports(&movie, &dir.path().join("out.iso"));
        assert!(
            code != 0
                && r.len() == 1
                && r[0].event == "error"
                && r[0].message.contains("Only discs"),
            "imaging a plain file: {code} {r:?}"
        );
        let (r, code) = image_reports(&dir.path().join("missing.iso"), &dir.path().join("out.iso"));
        assert!(
            code != 0 && r.len() == 1 && r[0].event == "error",
            "imaging nothing: {code} {r:?}"
        );
        assert!(
            !dir.path().join("out.iso").exists(),
            "a refused copy left a file"
        );
    }

    #[test]
    fn capitalize_makes_a_sentence() {
        assert_eq!(capitalize("the disc"), "The disc");
        assert_eq!(capitalize(""), "");
    }
}
