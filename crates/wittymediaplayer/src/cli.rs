//! The command line: what the Go helper answered to, now the player program itself (RUST-PORT.md, decision 4).
//!
//! ```text
//! wittymediaplayer --drives                                    lists optical drives as JSON
//! wittymediaplayer --image <source> <out>                      copies a disc to an .iso or .img
//! wittymediaplayer --cd-image <source> <out.cue> [secure|burst] [offset]
//! wittymediaplayer --cd-rip <args…>                            copies an audio CD's tracks
//! wittymediaplayer --cd-stream <source>                        a CD's audio as WAV on standard output
//! wittymediaplayer --self-test <clip> [--frames N] [--timeout SECONDS]   plays a clip headless, muted
//! wittymediaplayer --version
//! ```
//!
//! Ctrl+C stops a copy, and the partial file is removed.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wmp_engine::{cd, disc::Engines, drives, imaging};

/// What the arguments ask for: `None` opens the window.
pub fn run(args: &[String]) -> Option<i32> {
    let first = args.first()?.as_str();
    if !first.starts_with("--") {
        return None; // A file or a disc to open in the window.
    }
    let mut out = io::stdout().lock();
    let code = match (first, args.len()) {
        ("--version", 1) => {
            let _ = writeln!(out, "wittymediaplayer {}", env!("CARGO_PKG_VERSION"));
            0
        }
        ("--drives", 1) => match drives::drives_json() {
            Ok(json) => {
                let _ = writeln!(out, "{json}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        ("--image", 3) => imaging::run_image_with(
            &args[1],
            &args[2],
            &stop_on_ctrl_c(),
            &Engines::builtin(),
            &mut out,
        ),
        ("--cd-image", 3..=5) => {
            let secure = args.get(3).is_none_or(|m| m != "burst");
            let offset = args.get(4).and_then(|o| o.parse().ok()).unwrap_or(0);
            cd::run_cd_image_with(
                &args[1],
                &args[2],
                secure,
                offset,
                &stop_on_ctrl_c(),
                &mut out,
            )
        }
        ("--cd-rip", 2..) => cd::run_cd_rip_with(&args[1..], &stop_on_ctrl_c(), &mut out),
        ("--self-test", 2..) => crate::selftest::run(&args[1..]),
        ("--cd-stream", 2) => cd::run_cd_stream(&args[1], &mut io::stdin().lock(), &mut out),
        _ => {
            eprintln!("{}", USAGE);
            2
        }
    };
    Some(code)
}

pub const USAGE: &str = "wittymediaplayer [file, folder or disc image]
  --drives                                       list optical drives
  --image <source> <out>                         copy a disc to an .iso or .img (protected discs are refused)
  --cd-image <source> <out.cue> [secure|burst] [offset]
  --cd-rip <args…>                               copy an audio CD's tracks
  --cd-stream <source>                           an audio CD as WAV on standard output
  --self-test <clip> [--frames N] [--timeout SECONDS]
                                                 play a clip with no window or sound, for the release's package check
  --version";

/// A flag Ctrl+C sets. The copy looks at it between reads, and removes what it wrote.
fn stop_on_ctrl_c() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let set = Arc::clone(&flag);
    // If a handler is already there (it can only be set once), the default one ends the program, which is fine too.
    let _ = ctrlc::set_handler(move || set.store(true, Ordering::SeqCst));
    flag
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    // Was: engine/main_test.go (the flags) — MPL-074
    #[test]
    fn engine_flags_are_the_programs_own() {
        assert_eq!(run(&args(&[])), None, "no arguments opens the window");
        assert_eq!(run(&args(&["film.mkv"])), None, "a path opens the window");
        assert_eq!(run(&args(&["--version"])), Some(0));
        assert_eq!(
            run(&args(&["--image", "only-one"])),
            Some(2),
            "--image takes two paths"
        );
        assert_eq!(
            run(&args(&["--helper"])),
            Some(2),
            "there is no helper any more"
        );
        assert_eq!(run(&args(&["--watch-stdin", "--image", "a", "b"])), Some(2));
    }

    #[test]
    fn an_image_of_something_missing_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("copy.iso");
        let code = run(&args(&[
            "--image",
            dir.path().join("nothing").to_str().unwrap(),
            out.to_str().unwrap(),
        ]));
        assert_eq!(code, Some(1));
        assert!(!out.exists(), "nothing is left behind");
    }
}
