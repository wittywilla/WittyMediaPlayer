//! Copying a disc to an `.iso` or `.img` in the window's own process: one JSON line per report on the output, and a
//! flag the caller sets to stop.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use wmp_core::say;
use wmp_core::words::tr;

use super::{
    CODE_AUDIO_CD, CODE_NO_MEDIA, CODE_NOT_VIDEO, CODE_PROTECTED, CODE_UNREADABLE, DiscChecks,
    FileSource, ImagingError, KIND_DVD, KIND_FILE, MSG_DVD_PROTECTED, MSG_NO_MEDIA, Options,
    Progress, Source, check_out, copy,
};
use crate::drives::{self, Helper, mounts};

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

/// `device` is the drive's, when the disc is in one.
fn open_source(
    helper: &Helper,
    path: &str,
    device: Option<&str>,
) -> Result<Box<dyn Source>, String> {
    if let Some(device) = device {
        return drives::open_raw_with(helper, device)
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
    let mounted = mounts::current();
    run_image_on(
        drives::system(),
        &mounted,
        source,
        out,
        cancel,
        checks,
        stdout,
    )
}

/// [`run_image_with`], with the drive helper and what the system has mounted given.
pub fn run_image_on(
    helper: &Helper,
    mounted: &[mounts::Mount],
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
    // Where the disc's files are, and the drive's own name when it is in one: a root is both on Windows; elsewhere
    // files are where the disc is mounted, and sectors and protection are asked of the device.
    let (mut path, mut device, mut audio) = (source.to_string(), None, false);
    let listed = || helper.list().map(|found| mounts::place(found, mounted));
    if drives::is_drive_root(&path) {
        path = drives::normalize_root(&path);
        if !drives::has_media(&path) {
            return fail(stdout, CODE_NO_MEDIA, tr(MSG_NO_MEDIA));
        }
        audio = listed().is_ok_and(|l| drives::find(&l, &path).is_some_and(|d| d.audio));
        device = Some(path.clone());
    } else if !cfg!(windows) && (drives::is_drive_path(&path) || Path::new(&path).is_dir()) {
        match listed() {
            Ok(list) => {
                if let Some(d) = drives::find(&list, &path) {
                    if !d.media {
                        return fail(
                            stdout,
                            CODE_NO_MEDIA,
                            tr("There's no disc in the drive, or the system hasn't mounted it."),
                        );
                    }
                    (path, device, audio) = (d.path.clone(), Some(d.name.clone()), d.audio);
                }
            }
            Err(e) if drives::is_drive_path(&path) => {
                return fail(
                    stdout,
                    CODE_UNREADABLE,
                    &say!("This disc couldn't be read: {e}", e),
                );
            }
            // A folder, on a computer whose drives can't be asked about.
            Err(_) => {}
        }
    }
    let drive = device.is_some();
    // An audio CD has no files, so this comes before anything looks for them.
    if audio {
        return fail(
            stdout,
            CODE_AUDIO_CD,
            tr("This is an audio CD, which has no files to put in an image."),
        );
    }
    // Writing the image onto the disc being copied can't work, and on a hard disk it would be a surprise to
    // overwrite the source.
    if drive && let Ok(abs) = std::path::absolute(out) {
        let a = abs.to_string_lossy();
        let same_letter =
            a.len() >= 2 && a.as_bytes()[1] == b':' && a[..2].eq_ignore_ascii_case(&path[..2]);
        if same_letter || (!cfg!(windows) && abs.starts_with(&path)) {
            return fail(
                stdout,
                "destination",
                tr("The image can't be saved on the disc it's copied from. Pick another folder."),
            );
        }
    }
    let kind = match checks.classify(Path::new(&path)) {
        Ok(k) => k,
        Err(e) => {
            return fail(
                stdout,
                CODE_UNREADABLE,
                &say!("This disc couldn't be read: {e}", e),
            );
        }
    };
    if kind == KIND_FILE {
        return fail(
            stdout,
            CODE_NOT_VIDEO,
            tr("Only discs and disc images can be copied."),
        );
    }
    if kind == KIND_DVD
        && let Some(device) = &device
        && helper.protection(device).ok() == Some(drives::PROTECTION_CSS)
    {
        return fail(stdout, CODE_PROTECTED, tr(MSG_DVD_PROTECTED));
    }
    if let Err(r) = checks.check_protected(Path::new(&path), &kind, drive) {
        return fail(
            stdout,
            &r.code,
            &wmp_core::trouble::said(&r.code, &r.message),
        );
    }
    let src = match open_source(helper, &path, device.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            return fail(
                stdout,
                CODE_UNREADABLE,
                &say!("This disc couldn't be read: {e}", e),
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
        Err(ImagingError::Refused(r)) => fail(
            stdout,
            &r.code,
            &wmp_core::trouble::said(&r.code, &r.message),
        ),
        Err(ImagingError::Cancelled) => fail(
            stdout,
            "cancelled",
            tr("The copy was stopped, and the partial file removed."),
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
