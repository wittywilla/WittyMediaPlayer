//! A stand-in for `witty-cd-drive` in tests: the same messages (`witty_disc_drive::serve`) about a made-up disc.
//! Files beside the program say what goes wrong; it writes what it was asked to `log`. It reads no drive.

use std::fs::OpenOptions;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::time::Duration;

use witty_disc_drive::{
    Backend, Drive, DriveError, SECTOR_BYTES, Sectors, Stream, Text, Toc, Track, codes, flags,
    serve,
};

const DRIVE: &str = if cfg!(windows) { "D:\\" } else { "/dev/sr0" };
const DATA_BYTES: u64 = 700 * 2048;

struct Fake(PathBuf);

impl Fake {
    fn has(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    fn log(&self, what: &str) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.0.join("log"))
        {
            let _ = writeln!(f, "{} {what}", std::process::id());
        }
    }

    /// Dies once (`crash`) or stops answering (`hang`), as a helper with a bad drive might.
    fn mishaps(&self) {
        if std::fs::remove_file(self.0.join("crash")).is_ok() {
            std::process::exit(3);
        }
        if self.has("hang") {
            std::thread::sleep(Duration::from_secs(600));
        }
    }

    fn in_drive(&self) -> Result<(), DriveError> {
        if self.has("empty") {
            return Err(DriveError::refused(
                codes::NO_DISC,
                "There's no disc in the drive.",
            ));
        }
        Ok(())
    }
}

/// The made-up audio of one sector; sector 200 is digital silence.
fn sector(n: i64) -> Vec<u8> {
    if n == 200 || !(0..250).contains(&n) {
        return vec![0; SECTOR_BYTES];
    }
    (0..SECTOR_BYTES)
        .map(|i| (i as i64 * 7 + n * 13 + 1) as u8)
        .collect()
}

impl Backend for Fake {
    fn list(&mut self) -> Result<Vec<Drive>, DriveError> {
        self.log("list");
        let media = !self.has("empty");
        Ok(vec![Drive {
            path: DRIVE.into(),
            name: "Made Up Drive".into(),
            label: String::new(),
            media,
            audio: media && !self.has("data"),
        }])
    }

    fn open(&mut self, path: &str) -> Result<Toc, DriveError> {
        self.log("open");
        if path != DRIVE {
            return Err(DriveError::refused(
                codes::NO_DRIVE,
                "That isn't a CD drive.",
            ));
        }
        self.in_drive()?;
        let track = |number, start, end| Track {
            number,
            start,
            end,
            audio: true,
            ..Track::default()
        };
        Ok(Toc {
            tracks: vec![track(1, 0, 150), track(2, 150, 250)],
            lead_out: 250,
            text: vec![Text {
                track: 0,
                field: "title".into(),
                value: "Made Here".into(),
            }],
            mcn: String::new(),
        })
    }

    fn read(&mut self, from: i64, count: u32, verify: bool) -> Result<Sectors, DriveError> {
        self.log(if verify { "verify" } else { "read" });
        self.mishaps();
        self.in_drive()?;
        let bad: Option<i64> = std::fs::read_to_string(self.0.join("unreadable"))
            .ok()
            .and_then(|s| s.trim().parse().ok());
        let mut out = Sectors::default();
        for n in from..from + i64::from(count) {
            let lost = bad == Some(n);
            out.bytes.extend(if lost { sector(-1) } else { sector(n) });
            if verify {
                out.flags.push(if lost { flags::UNREADABLE } else { 0 });
            }
        }
        Ok(out)
    }

    fn protection(&mut self, _: &str) -> Result<i32, DriveError> {
        self.log("protection");
        Ok(if self.has("clear") {
            witty_disc_drive::PROTECTION_NONE
        } else {
            witty_disc_drive::PROTECTION_CSS
        })
    }

    fn size(&mut self, _: &str) -> Result<u64, DriveError> {
        self.log("size");
        self.in_drive()?;
        Ok(DATA_BYTES)
    }

    fn read_data(&mut self, offset: u64, length: u32) -> Result<Vec<u8>, DriveError> {
        self.log("data");
        self.mishaps();
        self.in_drive()?;
        Ok((offset..offset + u64::from(length))
            .map(|i| (i % 251) as u8)
            .collect())
    }

    fn eject(&mut self, path: &str) -> Result<(), DriveError> {
        self.log(&format!("eject {path}"));
        std::fs::write(self.0.join("empty"), "")
            .map_err(|e| DriveError::refused(codes::NO_READ, e.to_string()))
    }

    fn close(&mut self) {}
}

fn main() {
    // The folder it was started from, as the player names it: its files are there.
    let dir = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let mut fake = Fake(dir);
    let mut t = Stream::new(
        BufReader::new(std::io::stdin()),
        BufWriter::new(std::io::stdout()),
    );
    if let Err(e) = serve(&mut t, &mut fake) {
        eprintln!("fake drive helper: {e}");
    }
}
