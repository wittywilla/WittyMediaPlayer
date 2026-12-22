//! Work that goes on beside the window: worker threads and the updater program, and what they leave for `wake`.
//!
//! Everything here ends in one inbox. A job posts what it found and wakes the window, which reads the inbox in
//! `wake`; nothing polls, so a window with no work costs nothing.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wmp_core::say;
use wmp_core::words::tr;

use serde_json::Value;
use witty_shell::Waker;
use wmp_engine::disc::Engines;
use wmp_engine::drives::Drive;
use wmp_engine::helper::{CallError, Config, Engine, Reply};
use wmp_media::RipNotice;

/// The engine as the program uses it: the real drives, and discs read in a program of their own, never here (see
/// `wmp_engine::remote`).
pub fn engine() -> Engine {
    let mut config = Config::new(env!("CARGO_PKG_VERSION"), Engines::builtin());
    config.helper = Some(program(wmp_engine::remote::PROGRAM));
    Engine::new(config)
}

/// What a job has to say.
#[derive(Debug)]
pub enum Done {
    /// The ripper's news, for the CD that started it.
    Rip(u64, RipNotice),
    /// One line of a CD image's progress.
    CdImage(u64, Value),
    /// A subtitle file that was dropped on the video at `plays`: its lines, if it has any.
    Subtitles {
        plays: Option<String>,
        name: String,
        file: Option<Box<wmp_core::subtitles::SidecarTrack>>,
    },
    /// The updater's answer to a lookup of the disc.
    Lookup(u64, Result<Value, String>),
    /// The updater's answer to a cover.
    Cover(u64, Result<Vec<u8>, String>),
    /// The updater's answer to a look for a newer player. `asked`: the viewer pressed the button.
    Update {
        asked: bool,
        answer: Result<Value, String>,
    },
    /// One line of the disc image dialog's copy.
    Image(Value),
    /// The optical drives, listed.
    Drives(Vec<Drive>),
    /// How opening a drive's tray went.
    Ejected(Result<(), String>),
    /// What the viewer chose is open, or won't.
    Opened(Box<Opened>),
    /// A picture of the film, kept there, or why not.
    Picture(Result<PathBuf, String>),
    /// The cover of the song at this path.
    Art(PathBuf, Option<crate::music::Cover>),
    /// The songs of this folder.
    Album(PathBuf, Vec<crate::music::Read>),
}

/// An engine that went to a thread of its own to open something, back with its answer.
pub struct Opened {
    /// Which opening this was.
    pub number: u64,
    pub engine: Engine,
    pub answer: Result<Reply, CallError>,
    /// It is a folder that is no disc: what there is to play in it. `None` for anything else.
    pub files: Option<Vec<PathBuf>>,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Opened({}, {:?})", self.number, self.answer.is_ok())
    }
}

/// The inbox, and the way to wake the window.
#[derive(Clone)]
pub struct Work {
    inbox: Arc<Mutex<Vec<Done>>>,
    waker: Waker,
}

impl Work {
    pub fn new(waker: Waker) -> Work {
        Work {
            inbox: Arc::default(),
            waker,
        }
    }

    /// Leaves something for the window.
    pub fn post(&self, done: Done) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push(done);
        }
        self.waker.wake();
    }

    /// Does a job on a thread of its own and leaves what it has to say. `false` when no thread would start. The
    /// thread is never waited for, so one stuck on a drive doesn't stop the program closing.
    pub fn spawn(&self, name: &str, job: impl FnOnce() -> Done + Send + 'static) -> bool {
        let work = self.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || work.post(job()))
            .map_err(|e| log::warn!("the {name} thread wouldn't start: {e}"))
            .is_ok()
    }

    /// Everything left since last time.
    pub fn take(&self) -> Vec<Done> {
        self.inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default()
    }
}

/// The updater's file name.
pub const UPDATER: &str = if cfg!(windows) {
    "wittymediaplayer-updater.exe"
} else {
    "wittymediaplayer-updater"
};

pub use wmp_engine::program;

/// Where the updater is; `None` when it isn't there.
pub fn find_updater() -> Option<PathBuf> {
    Some(program(UPDATER)).filter(|p| p.is_file())
}

/// Runs the updater (or whatever stands in for it) with these arguments and reads the one line of JSON it answers
/// with. Its error answer, a program that won't start, one that takes longer than `limit`, and one that says
/// nothing readable are all errors, in words.
pub fn run_updater(path: &Path, args: &[String], limit: Duration) -> Result<Value, String> {
    run_updater_until(path, args, limit, &AtomicBool::new(false))
}

/// [`run_updater`], given up when `stop` is set: the program is ended, so nothing is left asking for a disc that has
/// been closed.
pub fn run_updater_until(
    path: &Path,
    args: &[String],
    limit: Duration,
    stop: &AtomicBool,
) -> Result<Value, String> {
    let mut command = Command::new(path);
    // The updater is a console program: without this a console window flashes up beside the player.
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| say!("The updater program wouldn't start: {e}.", e))?;
    let mut out = child
        .stdout
        .take()
        .ok_or(tr("The updater program has no answer to give."))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.by_ref().take(8 << 20).read_to_end(&mut bytes);
        bytes
    });
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if stop.load(Ordering::Acquire) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Stopped.".into());
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr("The updater program took too long.").into());
            }
            Err(e) => return Err(say!("The updater program couldn't be waited for: {e}.", e)),
        }
    }
    let bytes = reader.join().unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .ok_or(tr("The updater program said nothing."))?;
    let value: Value = serde_json::from_str(line)
        .map_err(|_| tr("The updater program's answer couldn't be read.").to_string())?;
    match value.get("error").and_then(Value::as_str) {
        Some(why) => Err(why.to_string()),
        None => Ok(value),
    }
}

/// A writer that hands each whole line of JSON written to it to a function: what the engine's runners write their
/// progress to, as they wrote it to a helper's standard output.
pub struct Lines<F: FnMut(Value)> {
    pending: Vec<u8>,
    each: F,
}

impl<F: FnMut(Value)> Lines<F> {
    pub fn new(each: F) -> Lines<F> {
        Lines {
            pending: Vec::new(),
            each,
        }
    }
}

impl<F: FnMut(Value)> Write for Lines<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            if let Ok(value) = serde_json::from_slice::<Value>(&line) {
                (self.each)(value);
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_json_arrive_whole() {
        let mut got = Vec::new();
        {
            let mut w = Lines::new(|v| got.push(v));
            w.write_all(b"{\"event\":\"prog").unwrap();
            w.write_all(b"ress\"}\n{\"event\":\"done\"}\nnot json\n")
                .unwrap();
        }
        assert_eq!(got.len(), 2);
        assert_eq!(got[1]["event"], "done");
    }

    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        // Written by a program of its own: were it open for writing here while another test starts a program, that
        // program would hold it open too, and the system refuses to run a file that is ("text file busy").
        let path = dir.join("updater");
        let ok = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "printf '#!/bin/sh\\n%s\\n' \"$2\" > \"$1\" && chmod 755 \"$1\"",
                "sh",
            ])
            .arg(&path)
            .arg(body)
            .status()
            .unwrap();
        assert!(ok.success());
        path
    }

    #[cfg(unix)]
    #[test]
    fn the_updaters_answer_is_read_and_its_troubles_are_words() {
        let dir = tempfile::tempdir().unwrap();
        let ok = script(dir.path(), "echo '{\"latest\":\"1.2.3\",\"newer\":true}'");
        assert_eq!(
            run_updater(&ok, &[], Duration::from_secs(5)).unwrap()["latest"],
            "1.2.3"
        );
        let bad = script(dir.path(), "echo '{\"error\":\"no network\"}'");
        assert_eq!(
            run_updater(&bad, &[], Duration::from_secs(5)).unwrap_err(),
            "no network"
        );
        let silent = script(dir.path(), "exit 0");
        assert!(
            run_updater(&silent, &[], Duration::from_secs(5))
                .unwrap_err()
                .contains("said nothing")
        );
        let slow = script(dir.path(), "sleep 5");
        assert!(
            run_updater(&slow, &[], Duration::from_millis(200))
                .unwrap_err()
                .contains("too long")
        );
        assert!(
            run_updater(&dir.path().join("nothing"), &[], Duration::from_secs(1))
                .unwrap_err()
                .contains("wouldn't start")
        );
    }

    // Closing a disc ends a lookup still running for it.
    #[cfg(unix)]
    #[test]
    fn a_stopped_lookup_ends_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let slow = script(dir.path(), "sleep 30");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let started = Instant::now();
        let asking = std::thread::spawn(move || {
            run_updater_until(&slow, &[], Duration::from_secs(60), &flag)
        });
        std::thread::sleep(Duration::from_millis(100));
        stop.store(true, Ordering::Release);
        assert_eq!(asking.join().unwrap().unwrap_err(), "Stopped.");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
