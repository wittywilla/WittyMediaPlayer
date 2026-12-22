//! Copying a CD to an image, in the window's own process: a function over a writer that gets one line of JSON per
//! report, and a flag the caller sets to stop.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use wmp_core::words::tr;

use serde_json::{Value, json};

use super::{CdError, Options, open, write_image};
use crate::imaging::capitalize;

fn say(out: &mut dyn Write, v: Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn sentence(e: &CdError) -> String {
    format!("{}.", capitalize(&e.to_string()))
}

/// Copies a disc to a `.cue` and `.bin`, and opens the result to check it. Setting `cancel` stops it.
pub fn run_cd_image_with(
    source: &str,
    cue: &str,
    secure: bool,
    offset: i32,
    cancel: &AtomicBool,
    stdout: &mut dyn Write,
) -> i32 {
    let fail = |out: &mut dyn Write, code: &str, msg: String| {
        say(out, json!({"event": "error", "code": code, "message": msg}));
        1
    };
    let mut src = match open(source) {
        Ok(s) => s,
        Err(e) => return fail(stdout, "unreadable", sentence(&e)),
    };
    let mut last = -1i64;
    let res = {
        let mut progress = |done: usize, total: usize| {
            let pct = (done * 100 / total) as i64;
            if pct != last {
                last = pct;
                say(&mut *stdout, json!({"event": "progress", "percent": pct}));
            }
        };
        write_image(
            src.as_mut(),
            Path::new(cue),
            Options { secure, offset },
            cancel,
            Some(&mut progress),
        )
    };
    let rep = match res {
        Ok(r) => r,
        Err(CdError::Cancelled) => {
            return fail(
                stdout,
                "cancelled",
                tr("The copy was stopped, and the partial file removed.").into(),
            );
        }
        Err(e) => return fail(stdout, "failed", sentence(&e)),
    };
    let verified = open(cue).is_ok_and(|check| check.info().disc_id == src.info().disc_id);
    say(
        stdout,
        json!({"event": "done", "path": cue, "report": rep, "verified": verified}),
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cd::SECTOR_BYTES;
    use std::path::PathBuf;

    /// Writes a two-track CD image of made-up samples.
    fn make_cue(dir: &Path) -> (String, Vec<u8>) {
        let pcm: Vec<u8> = (0..300 * SECTOR_BYTES).map(|i| (i * 7) as u8).collect();
        std::fs::write(dir.join("d.bin"), &pcm).unwrap();
        let cue = "TITLE \"Album\"\nFILE \"d.bin\" BINARY\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:02:00\n";
        let path: PathBuf = dir.join("d.cue");
        std::fs::write(&path, cue).unwrap();
        (path.to_string_lossy().into_owned(), pcm)
    }

    // Was: engine/cdmain_test.go:TestOpenSaysItsACD
    #[test]
    fn open_says_its_a_cd() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, _) = make_cue(dir.path());
        let src = open(&cue).unwrap();
        let info = src.info();
        assert!(
            info.kind == "audiocd"
                && info.tracks.len() == 2
                && info.title == "Album"
                && info.tracks[1].title == "Two"
                && !info.disc_id.is_empty(),
            "{info:?}"
        );
        // A cue sheet that's nothing of the kind gets a plain answer.
        let bad = dir.path().join("x.cue");
        std::fs::write(&bad, "nonsense").unwrap();
        assert!(open(&bad.to_string_lossy()).is_err(), "that isn't a CD");
    }

    // Was: engine/cdmain_test.go:TestImageCommand
    #[test]
    fn image_command() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, pcm) = make_cue(dir.path());
        let out_dir = tempfile::tempdir().unwrap();
        let dst = out_dir.path().join("copy.cue");
        let mut out = Vec::new();
        let code = run_cd_image_with(
            &cue,
            &dst.to_string_lossy(),
            true,
            0,
            &AtomicBool::new(false),
            &mut out,
        );
        let text = String::from_utf8_lossy(&out);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains(r#""verified":true"#), "{text}");
        assert_eq!(std::fs::read(dst.with_extension("bin")).unwrap(), pcm);
    }

    #[test]
    fn image_command_stops_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, _) = make_cue(dir.path());
        let out_dir = tempfile::tempdir().unwrap();
        let dst = out_dir.path().join("copy.cue");
        let mut out = Vec::new();
        let code = run_cd_image_with(
            &cue,
            &dst.to_string_lossy(),
            true,
            0,
            &AtomicBool::new(true),
            &mut out,
        );
        assert_eq!(code, 1);
        assert!(String::from_utf8_lossy(&out).contains(r#""code":"cancelled""#));
        assert_eq!(std::fs::read_dir(out_dir.path()).unwrap().count(), 0);
    }
}
