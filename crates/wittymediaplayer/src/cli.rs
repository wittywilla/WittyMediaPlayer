//! The command line. The 0.9 engine flags (`--drives`, `--image`, `--cd-image`, `--cd-rip`, `--cd-stream`) are
//! gone: the window calls those functions in its own process (0.10.0 keeps no backwards compatibility).
//!
//! ```text
//! wittymediaplayer --self-test <clip> [--frames N] [--timeout SECONDS]   plays a clip headless, muted
//! wittymediaplayer --check-start                                       starts and closes once, no window, no sound
//! wittymediaplayer --version
//! ```

use std::io::{self, Write};

/// What the arguments ask for: `None` opens the window.
pub fn run(args: &[String]) -> Option<i32> {
    let first = args.first()?.as_str();
    if !first.starts_with("--") || first == "--" {
        return None; // A file or a disc to open in the window; after `--`, its name may start with a dash.
    }
    let code = match (first, args.len()) {
        ("--version", 1) => {
            let _ = writeln!(
                io::stdout().lock(),
                "wittymediaplayer {}",
                env!("CARGO_PKG_VERSION")
            );
            0
        }
        ("--check-start", 1) => crate::startcheck::run(),
        ("--self-test", 2..) => crate::selftest::run(&args[1..]),
        _ => {
            eprintln!("{}", USAGE);
            2
        }
    };
    Some(code)
}

pub const USAGE: &str = "wittymediaplayer [file, folder or disc image]
  --self-test <clip> [--frames N] [--timeout SECONDS]
                                                 play a clip with no window or sound, for the release's package check
  --check-start                                  start and close once with no window or sound, and say what was found
  --version";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    // Was: engine/main_test.go (the flags) — MPL-074
    #[test]
    fn the_programs_own_flags() {
        assert_eq!(run(&args(&[])), None, "no arguments opens the window");
        assert_eq!(run(&args(&["film.mkv"])), None, "a path opens the window");
        assert_eq!(
            run(&args(&["--", "-film.mkv"])),
            None,
            "so does one after --"
        );
        assert_eq!(run(&args(&["--version"])), Some(0));
        for old in [
            "--drives",
            "--image",
            "--cd-image",
            "--cd-rip",
            "--cd-stream",
        ] {
            assert_eq!(run(&args(&[old])), Some(2), "{old} is gone");
        }
    }
}
