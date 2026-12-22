//! `wittymediaplayer --self-test <clip>`: opens a clip headless and says whether the player really plays it.
//!
//! It is what the release workflow runs on a clean machine against the installed package: the program starts, the
//! FFmpeg libraries beside it load, a clip is decoded and its sound moves the clock. No window opens and no audio
//! device is touched: the sound goes to the null sink, so nothing is ever heard. It also refuses an FFmpeg built
//! with non-free parts, and a package whose disc reader doesn't start and answer.
//!
//! ```text
//! wittymediaplayer --self-test <clip> [--frames N] [--timeout SECONDS] [--hardware]
//! ```
//!
//! By default the clip is decoded in software, the same on every machine. `--hardware` asks for the graphics
//! hardware instead, offered to every codec: where the computer has no working decoder (a build runner has no
//! GPU) it plays in software all the same, and the line says so.
//!
//! One line says the result (`self-test: ok …` or `self-test: FAILED …`), and the exit code is 0 or 1 (2 for bad
//! arguments).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wmp_media::{Event, HwTest, MediaSource, NullSink, OpenOptions, Player, Status, build_info};

/// Decoded pictures to wait for, when the arguments don't say.
pub const DEFAULT_FRAMES: i64 = 10;
/// How long to wait, when the arguments don't say.
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;

/// What a self-test was asked to do.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub clip: PathBuf,
    pub frames: i64,
    pub timeout: Duration,
    /// Ask for hardware decoding (and report what happened) instead of plain software.
    pub hardware: bool,
}

/// The arguments after `--self-test`.
pub fn parse(args: &[String]) -> Result<Plan, String> {
    let mut clip = None;
    let mut frames = DEFAULT_FRAMES;
    let mut timeout = DEFAULT_TIMEOUT_SECS;
    let mut hardware = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--frames" => {
                frames = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("--frames needs a number above 0")?;
            }
            "--timeout" => {
                timeout = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("--timeout needs a number of seconds above 0")?;
            }
            "--hardware" => hardware = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            path => {
                if clip.replace(PathBuf::from(path)).is_some() {
                    return Err("only one clip".into());
                }
            }
        }
    }
    Ok(Plan {
        clip: clip.ok_or("--self-test needs a clip")?,
        frames,
        timeout: Duration::from_secs(timeout),
        hardware,
    })
}

/// Whether an FFmpeg configure line is one the player may ship with: never non-free.
pub fn configuration_problem(config: &str) -> Option<&'static str> {
    config
        .contains("--enable-nonfree")
        .then_some("FFmpeg was built with non-free parts")
}

/// Runs the test and returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let plan = match parse(args) {
        Ok(p) => p,
        Err(why) => {
            eprintln!("self-test: {why}");
            return 2;
        }
    };
    wmp_media::init();
    let config = build_info::configuration();
    if let Some(why) = configuration_problem(&config) {
        println!("self-test: FAILED {why}");
        return 1;
    }
    let reader = crate::work::program(wmp_engine::remote::PROGRAM);
    if let Err(why) = wmp_engine::remote::check(&reader) {
        println!("self-test: FAILED the disc reader: {why}");
        return 1;
    }
    let player = Player::new(NullSink::new());
    let failure = Arc::new(Mutex::new(None::<String>));
    let note = Arc::clone(&failure);
    player.set_event_handler(move |ev| {
        if let Event::Failed(why) = ev {
            *note.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
        }
    });
    // Software decoding unless asked: the same on every machine, with or without a graphics card.
    player.open_with(
        MediaSource::File(plan.clip.clone()),
        OpenOptions {
            hardware: plan.hardware,
            hw_test: HwTest {
                every_codec: plan.hardware,
                ..HwTest::default()
            },
            ..OpenOptions::default()
        },
    );
    let start = Instant::now();
    let verdict = loop {
        let stats = player.stats();
        let heard = stats.audio_frames > 0 && player.position() > 0.0;
        if let Some(why) = failure.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            break Err(why);
        }
        if let Status::Failed(why) = player.status() {
            break Err(why);
        }
        if stats.frames_decoded >= plan.frames && heard {
            break Ok(stats);
        }
        if player.status() == Status::Ended {
            break Err(format!(
                "the clip ended after {} pictures and {} sound frames",
                stats.frames_decoded, stats.audio_frames
            ));
        }
        if start.elapsed() > plan.timeout {
            break Err(format!(
                "timed out after {} s with {} pictures and {} sound frames",
                plan.timeout.as_secs(),
                stats.frames_decoded,
                stats.audio_frames
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let code = match verdict {
        Ok(s) => {
            println!(
                "self-test: ok pictures={} sound_frames={} position={:.2}s video={} audio={} size={}x{} decoding={} hw_note=\"{}\"",
                s.frames_decoded,
                s.audio_frames,
                player.position(),
                s.video_codec,
                s.audio_codec,
                s.width,
                s.height,
                if s.hw_decode { "hardware" } else { "software" },
                s.hw_note
            );
            0
        }
        Err(why) => {
            println!("self-test: FAILED {why}");
            1
        }
    };
    player.stop();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_clip_alone_takes_the_defaults() {
        let p = parse(&args(&["clip.mkv"])).unwrap();
        assert_eq!(p.clip, PathBuf::from("clip.mkv"));
        assert_eq!(p.frames, DEFAULT_FRAMES);
        assert_eq!(p.timeout, Duration::from_secs(DEFAULT_TIMEOUT_SECS));
    }

    #[test]
    fn options_come_before_or_after_the_clip() {
        let p = parse(&args(&["--frames", "3", "a.mkv", "--timeout", "5"])).unwrap();
        assert_eq!((p.frames, p.timeout), (3, Duration::from_secs(5)));
    }

    #[test]
    fn hardware_is_asked_for_by_name() {
        assert!(!parse(&args(&["a.mkv"])).unwrap().hardware);
        assert!(parse(&args(&["--hardware", "a.mkv"])).unwrap().hardware);
    }

    #[test]
    fn bad_arguments_are_refused() {
        for bad in [
            &[][..],
            &["--frames", "3"],
            &["a", "b"],
            &["a", "--frames"],
            &["a", "--frames", "0"],
            &["a", "--timeout", "soon"],
            &["a", "--loud"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_program_answers_bad_arguments_with_2() {
        assert_eq!(crate::cli::run(&args(&["--self-test"])), Some(2));
    }

    #[test]
    fn only_non_free_builds_are_refused_here() {
        assert!(configuration_problem("--enable-version3 --enable-nonfree").is_some());
        assert_eq!(
            configuration_problem("--enable-gpl --enable-version3"),
            None
        );
    }
}
