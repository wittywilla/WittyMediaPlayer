//! The `--cd-image`, `--cd-rip` and `--cd-stream` commands and their protocols, as functions over a reader and a
//! writer so the window's own command line can call them.

use std::cell::RefCell;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::{
    CdError, Options, SECTOR_BYTES, open, read_stream, rip_track, stream_layout, write_image,
};
use crate::imaging::{capitalize, watch_stop};

fn say(out: &mut dyn Write, v: Value) {
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn sentence(e: &CdError) -> String {
    format!("{}.", capitalize(&e.to_string()))
}

fn code_of(e: &CdError) -> &'static str {
    match e {
        CdError::NoRead => "unreadable",
        CdError::DiscGone => "gone",
        CdError::Cancelled => "cancelled",
        CdError::Other(_) => "failed",
    }
}

/// Reads tracks and writes them to `stdout` for the window to encode: one line of JSON per report, and a line
/// announcing each stretch of samples before its bytes. It never touches the disk. `args` are what follows the flag:
///
/// `<source> <tracks, comma-separated> <secure|burst> <offset in samples>`
///
/// Closing `stop` stops it. Returns the exit code.
pub fn run_cd_rip(
    args: &[String],
    stop: Option<Box<dyn Read + Send>>,
    stdout: &mut dyn Write,
) -> i32 {
    let cancel = watch_stop(stop);
    run_cd_rip_with(args, &cancel, stdout)
}

/// [`run_cd_rip`] with a flag the caller sets to stop.
pub fn run_cd_rip_with(args: &[String], cancel: &AtomicBool, stdout: &mut dyn Write) -> i32 {
    let out = RefCell::new(stdout);
    let fail = |track: i32, e: &CdError| {
        say(
            *out.borrow_mut(),
            json!({"event": "error", "track": track, "code": code_of(e), "message": sentence(e)}),
        );
        1
    };
    let other = |msg: String| CdError::Other(msg);
    if args.len() != 4 {
        return fail(0, &other("that isn't how to ask for a copy".into()));
    }
    let mut src = match open(&args[0]) {
        Ok(s) => s,
        Err(e) => return fail(0, &e),
    };
    let info = src.info().clone();
    let offset: i32 = args[3].trim().parse().unwrap_or(0);
    if !(-5000..=5000).contains(&offset) {
        return fail(
            0,
            &other("that drive offset isn't one any drive has".into()),
        );
    }
    let opt = Options {
        secure: args[2] == "secure",
        offset,
    };
    let mut failed = false;
    for s in args[1].split(',') {
        let Ok(n) = s.trim().parse::<i32>() else {
            return fail(0, &other(format!("{s:?} isn't a track")));
        };
        let Some(t) = info.tracks.iter().find(|t| t.number == n) else {
            return fail(n, &other(format!("this disc has no audio track {n}")));
        };
        if !t.audio {
            return fail(n, &other(format!("track {n} is a data track: not copied")));
        }
        say(
            *out.borrow_mut(),
            json!({"event": "track", "track": n, "bytes": t.sectors() * SECTOR_BYTES as i64}),
        );
        let mut last = -1i64;
        let mut progress = |done: usize, total: usize| {
            let pct = (done * 100 / total) as i64;
            if pct != last {
                last = pct;
                say(
                    *out.borrow_mut(),
                    json!({"event": "progress", "track": n, "percent": pct}),
                );
            }
        };
        let mut pcm = |p: &[u8]| -> std::io::Result<()> {
            let mut o = out.borrow_mut();
            writeln!(
                o,
                "{}",
                json!({"event": "pcm", "track": n, "bytes": p.len()})
            )?;
            o.write_all(p)?;
            o.flush()
        };
        match rip_track(src.as_mut(), t, opt, cancel, Some(&mut progress), &mut pcm) {
            Ok(rep) => say(
                *out.borrow_mut(),
                json!({"event": "done", "track": n, "report": rep, "quality": rep.quality()}),
            ),
            Err(CdError::NoRead) => {
                // One bad track needn't cost the rest of the disc.
                fail(n, &CdError::NoRead);
                failed = true;
            }
            Err(e) => return fail(n, &e),
        }
    }
    say(*out.borrow_mut(), json!({"event": "finished"}));
    i32::from(failed)
}

/// Copies a disc to a `.cue` and `.bin`, and opens the result to check it. Closing `stop` stops it.
pub fn run_cd_image(
    source: &str,
    cue: &str,
    secure: bool,
    offset: i32,
    stop: Option<Box<dyn Read + Send>>,
    stdout: &mut dyn Write,
) -> i32 {
    let cancel = watch_stop(stop);
    run_cd_image_with(source, cue, secure, offset, &cancel, stdout)
}

/// [`run_cd_image`] with a flag the caller sets to stop.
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
                "The copy was stopped, and the partial file removed.".into(),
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

/// Serves the WAV form of a disc to the player's decoder: a line `R <offset> <length>` on `input`, answered by a
/// line `D <count>` and then those bytes. First it says `S <size>`. It ends when `input` closes.
pub fn run_cd_stream(source: &str, input: &mut dyn BufRead, stdout: &mut dyn Write) -> i32 {
    let one_line = |e: &CdError| e.to_string().replace('\n', " ");
    let mut src = match open(source) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(stdout, "E {}", one_line(&e));
            let _ = stdout.flush();
            return 1;
        }
    };
    let l = stream_layout(src.info());
    let size = 44 + (l.last - l.first) * SECTOR_BYTES as i64;
    let _ = writeln!(stdout, "S {size}");
    let _ = stdout.flush();
    let mut buf = vec![0u8; 1 << 20];
    let mut line = String::new();
    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        let parsed = match f.as_slice() {
            ["R", off, n] => off.parse::<i64>().ok().zip(n.parse::<i64>().ok()),
            _ => None,
        };
        let Some((off, n)) = parsed.filter(|&(off, n)| n > 0 && off >= 0) else {
            return 1;
        };
        let n = (n as usize).min(buf.len());
        match read_stream(src.as_mut(), l, &mut buf[..n], off) {
            Ok(got) => {
                let _ = writeln!(stdout, "D {got}");
                let _ = stdout.write_all(&buf[..got]);
                let _ = stdout.flush();
            }
            Err(e) => {
                let _ = writeln!(stdout, "E {}", one_line(&e));
                let _ = stdout.flush();
                return 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cd::Report;
    use std::io::{BufReader, Cursor};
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

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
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

    // Was: engine/cdmain_test.go:TestRipProtocol
    #[test]
    fn rip_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, pcm) = make_cue(dir.path());
        let mut out = Vec::new();
        let code = run_cd_rip(&args(&[&cue, "2,1", "secure", "0"]), None, &mut out);
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
        let mut r = BufReader::new(Cursor::new(out));
        let mut got: std::collections::HashMap<i64, Vec<u8>> = Default::default();
        let (mut order, mut dones, mut finished) = (vec![], 0, false);
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap() == 0 {
                break;
            }
            let ev: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
            let track = ev["track"].as_i64().unwrap_or(0);
            match ev["event"].as_str().unwrap() {
                "track" => order.push(track),
                "pcm" => {
                    let mut p = vec![0u8; ev["bytes"].as_u64().unwrap() as usize];
                    r.read_exact(&mut p).unwrap();
                    got.entry(track).or_default().extend(p);
                }
                "done" => {
                    dones += 1;
                    let rep: Report = serde_json::from_value(ev["report"].clone()).unwrap();
                    assert!(!rep.crc.is_empty(), "no report: {line}");
                }
                "finished" => finished = true,
                _ => {}
            }
        }
        assert!(
            order == [2, 1] && dones == 2 && finished,
            "{order:?} {dones} {finished}"
        );
        assert!(
            got[&1] == pcm[..150 * SECTOR_BYTES] && got[&2] == pcm[150 * SECTOR_BYTES..],
            "the samples differ"
        );
    }

    // Was: engine/cdmain_test.go:TestRipRefusals
    #[test]
    fn rip_refusals() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, _) = make_cue(dir.path());
        let gone = dir.path().join("gone.cue").to_string_lossy().into_owned();
        let cases = [
            args(&[&cue, "9", "secure", "0"]),
            args(&[&cue, "x", "secure", "0"]),
            args(&[&cue, "1", "secure", "99999"]),
            args(&[&gone, "1", "secure", "0"]),
            args(&["too few"]),
        ];
        for a in cases {
            let mut out = Vec::new();
            let code = run_cd_rip(&a, None, &mut out);
            let text = String::from_utf8_lossy(&out);
            assert!(
                code != 0 && text.contains(r#""event":"error""#),
                "{a:?}: {code} {text}"
            );
        }
    }

    // Was: engine/cdmain_test.go:TestImageCommand
    #[test]
    fn image_command() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, pcm) = make_cue(dir.path());
        let out_dir = tempfile::tempdir().unwrap();
        let dst = out_dir.path().join("copy.cue");
        let mut out = Vec::new();
        let code = run_cd_image(&cue, &dst.to_string_lossy(), true, 0, None, &mut out);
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

    // Was: engine/cdmain_test.go:TestStreamCommand
    #[test]
    fn stream_command() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, pcm) = make_cue(dir.path());
        let mut input = Cursor::new("R 0 44\nR 44 100\nR 1000000000 10\n");
        let mut out = Vec::new();
        assert_eq!(run_cd_stream(&cue, &mut input, &mut out), 0);
        let mut r = BufReader::new(Cursor::new(out));
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert_eq!(line, format!("S {}\n", 44 + pcm.len()));
        let mut read = || {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let n: usize = line.trim().strip_prefix("D ").unwrap().parse().unwrap();
            let mut p = vec![0u8; n];
            r.read_exact(&mut p).unwrap();
            p
        };
        let h = read();
        assert!(h.len() == 44 && &h[..4] == b"RIFF", "{h:?}");
        assert_eq!(read(), pcm[..100], "the samples differ");
        assert_eq!(read().len(), 0, "past the end");
    }
}
