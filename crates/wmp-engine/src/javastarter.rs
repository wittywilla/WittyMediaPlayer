// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's Java where the disc helper is in a box that puts no other round what it starts (macOS). The window starts
//! it, in the disc program's own box, and hands the helper the three pipes. The window reads and writes none of them:
//! what a disc says is heard by the boxed helper alone.
//!
//! The helper has three things to say, a line each: `start <session>`, `stop <session>` and `over <session>`. Which
//! Java runs, its arguments, folders, environment and limits are the window's (WittyBluray's
//! [`start_for`](witty_bluray::bdj::start_for)); a session is a name of a folder the helper filled, and no path.

use std::collections::HashMap;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use witty_bluray::bdj::{Over, Pipes, Started, Starter, start_for};
use wmp_sandbox::channel::{receive, send};

/// The most Java one helper has at a time: a session's, and the one before it while that ends.
const MOST: usize = 2;
/// The longest words about a failure.
const WORDS: usize = 200;

/// The window's side: answers one helper until it goes, then ends what it started.
pub(crate) fn serve(channel: UnixStream, data_dir: PathBuf) {
    // The platform's folder is beside the one the helper may write, not in it.
    let runtime = data_dir.join("bdj-starter");
    let mut running: HashMap<String, Started> = HashMap::new();
    let mut starts: Vec<Instant> = Vec::new();
    while let Ok(Some((line, _))) = receive(&channel) {
        let (what, session) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let answered = match what {
            "start" => {
                running.retain(|_, s| s.over().is_none());
                let started = if running.len() >= MOST || running.contains_key(session) {
                    Err(io::Error::other("enough Java runs already"))
                } else if crate::too_often(&mut starts) {
                    Err(io::Error::other(
                        "Java was started too often; try again in a minute",
                    ))
                } else {
                    starts.push(Instant::now());
                    start_for(&data_dir, &runtime, session, None)
                };
                match started {
                    Ok((s, pipes)) => {
                        running.insert(session.to_string(), s);
                        let ends = [
                            pipes.stdin.as_fd(),
                            pipes.stdout.as_fd(),
                            pipes.stderr.as_fd(),
                        ];
                        // This program's copies close as `pipes` goes, at once.
                        send(&channel, "ok", &ends)
                    }
                    Err(e) => {
                        let words: String = e
                            .to_string()
                            .replace('\n', " ")
                            .chars()
                            .take(WORDS)
                            .collect();
                        send(&channel, &format!("no {words}"), &[])
                    }
                }
            }
            "stop" => {
                if let Some(s) = running.get(session) {
                    s.stop();
                }
                send(&channel, "ok", &[])
            }
            "over" => match running.get(session).map(Started::over) {
                Some(None) => send(&channel, "running", &[]),
                Some(Some(o)) => {
                    let words: String = o.text.replace('\n', " ").chars().take(WORDS).collect();
                    send(&channel, &format!("over {} {words}", u8::from(o.ok)), &[])
                }
                None => send(&channel, "over 0 there is none", &[]),
            },
            _ => return,
        };
        if answered.is_err() {
            return;
        }
    }
}

/// The helper's side.
#[derive(Debug)]
pub(crate) struct Window(Mutex<UnixStream>);

impl Window {
    fn ask(&self, what: &str, session: &str) -> io::Result<(String, Vec<std::fs::File>)> {
        let channel = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        send(&channel, &format!("{what} {session}"), &[])?;
        receive(&channel)?.ok_or_else(|| io::Error::other("the player's window has gone"))
    }
}

impl Starter for Window {
    fn start(&self, session: &str) -> io::Result<Pipes> {
        let (answer, files) = self.ask("start", session)?;
        match <[std::fs::File; 3]>::try_from(files) {
            Ok([stdin, stdout, stderr]) if answer == "ok" => Ok(Pipes {
                stdin,
                stdout,
                stderr,
            }),
            _ => Err(io::Error::other(
                answer
                    .strip_prefix("no ")
                    .unwrap_or("Java wasn't started")
                    .to_string(),
            )),
        }
    }

    fn stop(&self, session: &str) {
        let _ = self.ask("stop", session);
    }

    fn over(&self, session: &str) -> Option<Over> {
        let gone = || Over {
            ok: false,
            text: "the player's window has gone".into(),
        };
        let Ok((answer, _)) = self.ask("over", session) else {
            return Some(gone());
        };
        let rest = answer.strip_prefix("over ")?;
        let (ok, text) = rest.split_once(' ').unwrap_or((rest, ""));
        Some(Over {
            ok: ok == "1",
            text: text.to_string(),
        })
    }
}

static WINDOW: std::sync::OnceLock<Arc<Window>> = std::sync::OnceLock::new();

/// Says, in the helper, that its window starts Java for it.
pub(crate) fn set_window(channel: UnixStream) {
    let _ = WINDOW.set(Arc::new(Window(Mutex::new(channel))));
}

/// The starter of this helper, when it has one.
pub(crate) fn window() -> Option<Arc<dyn Starter>> {
    WINDOW.get().map(|w| w.clone() as Arc<dyn Starter>)
}
