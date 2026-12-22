//! Copies a disc to an `.iso` or `.img` file, sector by sector, for a WittyMediaServer library or for playing later.
//!
//! It only ever copies what the drive hands over. A protected disc is refused before anything is written, and any
//! scrambled sector met on the way stops the copy and removes the partial file: nothing here unlocks, decrypts or
//! works around copy protection.
//!
//! What a disc *is* (its kind, whether its structure marks it protected) is the disc engines' to say: they come in
//! through [`DiscChecks`], so this module has no engine of its own.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wmp_core::later;
use wmp_core::say;
use wmp_core::trouble::said;
use wmp_core::words::tr;

use serde::{Deserialize, Serialize};

mod run;
mod space;

pub(crate) use run::capitalize;
pub use run::{run_image_on, run_image_with};
pub use space::free_space;

/// One sector of a data disc.
pub const SECTOR: usize = 2048;
/// Read at a time: a whole number of DVD (16 sector) and Blu-ray (32 sector) error-correction blocks, so a damaged
/// block costs one retry.
pub const CHUNK_SECTORS: usize = 64;
/// How often an unreadable chunk is tried again before going sector by sector.
pub const RETRIES: usize = 2;
/// Stops a copy of a disc that has clearly failed, at about 100 MB.
pub const MAX_BAD: i64 = 51200;

pub const KIND_FILE: &str = "file";
pub const KIND_DVD: &str = "dvd";
pub const KIND_BLURAY: &str = "bluray";
/// A disc or image with no video structure.
pub const KIND_DATA: &str = "data";

pub const CODE_PROTECTED: &str = "protected";
pub const CODE_NO_MEDIA: &str = "noMedia";
pub const CODE_NOT_VIDEO: &str = "notVideo";
pub const CODE_AUDIO_CD: &str = "audioCD";
pub const CODE_UNREADABLE: &str = "unreadable";
pub const MSG_NO_MEDIA: &str = later!("There's no disc in the drive.");
pub const MSG_DVD_PROTECTED: &str = later!(
    "This DVD is copy-protected, and WittyMediaPlayer doesn't play or copy protected discs."
);

/// A disc to read.
pub trait Source {
    /// The disc's length in bytes.
    fn size(&self) -> u64;
    /// Reads at a byte offset, like `FileExt::read_at`: the count read, which may be short.
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize>;
}

/// An image file read as if it were a disc.
#[derive(Debug)]
pub struct FileSource {
    file: std::fs::File,
    size: u64,
}

impl FileSource {
    pub fn open(path: &Path) -> io::Result<FileSource> {
        let file = std::fs::File::open(path)?;
        let md = file.metadata()?;
        if md.is_dir() {
            return Err(io::Error::other(tr(
                "a folder has no sectors to copy; open it to play it instead",
            )));
        }
        Ok(FileSource {
            file,
            size: md.len(),
        })
    }
}

impl Source for FileSource {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        #[cfg(unix)]
        {
            std::os::unix::fs::FileExt::read_at(&self.file, buf, off)
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::FileExt::seek_read(&self.file, buf, off)
        }
    }
}

/// How a copy is going, and how it ended. One line of JSON each.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// `progress`, `done` or `error`.
    pub event: String,
    pub done: u64,
    pub total: u64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub bad_sectors: i64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub bytes_per_sec: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verified: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}
fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

/// A plain refusal with a code the window acts on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Refusal {
    pub code: String,
    pub message: String,
}

impl Refusal {
    pub fn new(code: &str, message: &str) -> Refusal {
        Refusal {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn protected() -> Refusal {
        Refusal::new(CODE_PROTECTED, tr(MSG_DVD_PROTECTED))
    }
}

/// What the disc engines say about a disc. The seam to `wmp_engine::disc` and the engines behind it.
pub trait DiscChecks: Sync {
    /// The kind of a path: one of the `KIND_` names. A missing path is an `ErrorKind::NotFound` error.
    fn classify(&self, path: &Path) -> io::Result<String>;
    /// Refuses a disc whose structure marks it protected.
    fn check_protected(&self, path: &Path, kind: &str, drive: bool) -> Result<(), Refusal>;
}

/// Why a copy didn't happen or didn't finish, in plain words.
#[derive(Debug, thiserror::Error)]
pub enum ImagingError {
    #[error("a file with that name already exists, and copying a disc never overwrites anything")]
    Exists,
    #[error("the image's name has to end in .iso or .img")]
    Format,
    #[error("{}", say!("the folder {folder} doesn't exist", folder = _0))]
    NoFolder(String),
    #[error("{}", say!("there isn't enough room: the disc needs {need} and the folder's drive has {free} free", need, free))]
    NoRoom { need: String, free: String },
    #[error("{}", say!("the disc reports an unusable size ({bytes} bytes)", bytes = _0))]
    BadSize(u64),
    #[error("{}", say!("too much of this disc can't be read (over {sectors} sectors), so the copy has stopped", sectors = _0))]
    TooMuchBad(i64),
    #[error("{}", said(&.0.code, &.0.message))]
    Refused(Refusal),
    #[error("the copy was stopped")]
    Cancelled,
    #[error("{}", say!("the image couldn't be written: {why}", why = _0))]
    Write(io::Error),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Options say what to copy where.
pub struct Options<'a> {
    pub out: PathBuf,
    /// What the disc is, from [`DiscChecks::classify`]. A DVD's sectors are watched for scrambling as they are copied.
    pub kind: String,
    pub progress: Option<&'a mut dyn FnMut(&Progress)>,
    /// How often progress is reported. Zero means every half second.
    pub every: Duration,
    /// Checks the finished image with the disc engines, for [`Progress::verified`].
    pub checks: Option<&'a dyn DiscChecks>,
    /// Set from anywhere to stop the copy and remove the partial file.
    pub cancel: Option<&'a AtomicBool>,
}

impl<'a> Options<'a> {
    pub fn new(out: impl Into<PathBuf>) -> Options<'a> {
        Options {
            out: out.into(),
            kind: String::new(),
            progress: None,
            every: Duration::ZERO,
            checks: None,
            cancel: None,
        }
    }
}

/// Looks at a destination before any reading starts.
pub fn check_out(out: &Path, size: u64) -> Result<(), ImagingError> {
    let ext = out.extension().map(|e| e.to_string_lossy().to_lowercase());
    if !matches!(ext.as_deref(), Some("iso" | "img")) {
        return Err(ImagingError::Format);
    }
    if std::fs::symlink_metadata(out).is_ok() {
        return Err(ImagingError::Exists);
    }
    let dir = match out.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    if !std::fs::metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Err(ImagingError::NoFolder(dir.display().to_string()));
    }
    if let Some(free) = free_space(dir)
        && free < size + (64 << 20)
    {
        return Err(ImagingError::NoRoom {
            need: human_bytes(size),
            free: human_bytes(free),
        });
    }
    Ok(())
}

fn human_bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.0} MB", n as f64 / (1u64 << 20) as f64)
    }
}

/// Removes the partial file unless the copy finished.
struct Part {
    path: PathBuf,
    done: bool,
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn stopped(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Reads the whole source into `opt.out`. It writes to a temporary name beside the destination and takes that name
/// only when it has finished, so a stopped or refused copy leaves nothing a library would pick up.
pub fn copy(src: &dyn Source, mut opt: Options<'_>) -> Result<Progress, ImagingError> {
    let total = src.size();
    let mut res = Progress {
        event: "done".into(),
        total,
        path: opt.out.to_string_lossy().into_owned(),
        kind: opt.kind.clone(),
        ..Progress::default()
    };
    if total == 0 || !total.is_multiple_of(SECTOR as u64) {
        return Err(ImagingError::BadSize(total));
    }
    check_out(&opt.out, total)?;
    let part_path = {
        let mut s: OsString = opt.out.clone().into_os_string();
        s.push(".part");
        PathBuf::from(s)
    };
    // create_new: never write over a partial copy someone else may be making.
    let mut part = Part {
        path: part_path.clone(),
        done: false,
    };
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part_path)?;
    let every = if opt.every.is_zero() {
        Duration::from_millis(500)
    } else {
        opt.every
    };
    let mut buf = vec![0u8; CHUNK_SECTORS * SECTOR];
    let started = Instant::now();
    let mut last = Instant::now();
    let mut at = 0u64;
    while at < total {
        if stopped(opt.cancel) {
            return Err(ImagingError::Cancelled);
        }
        let n = (buf.len() as u64).min(total - at) as usize;
        let bad = read_chunk(src, &mut buf[..n], at, opt.cancel)?;
        res.bad_sectors += bad;
        if res.bad_sectors > MAX_BAD {
            return Err(ImagingError::TooMuchBad(MAX_BAD));
        }
        if opt.kind == KIND_DVD
            && buf[..n]
                .chunks(SECTOR)
                .any(|s| s.len() == SECTOR && pack_scrambled(s))
        {
            return Err(ImagingError::Refused(Refusal::protected()));
        }
        f.write_all(&buf[..n]).map_err(ImagingError::Write)?;
        at += n as u64;
        res.done = at;
        if let Some(cb) = opt.progress.as_deref_mut()
            && last.elapsed() >= every
        {
            last = Instant::now();
            let mut p = res.clone();
            p.event = "progress".into();
            p.bytes_per_sec = at as f64 / started.elapsed().as_secs_f64().max(1e-9);
            cb(&p);
        }
    }
    f.sync_all().map_err(ImagingError::Write)?;
    drop(f);
    // Final check of the name: something may have appeared there meanwhile.
    if std::fs::symlink_metadata(&opt.out).is_ok() {
        return Err(ImagingError::Exists);
    }
    std::fs::rename(&part_path, &opt.out)?;
    part.done = true;
    res.verified = opt
        .checks
        .is_some_and(|c| verify(c, &opt.out, &opt.kind).is_ok());
    Ok(res)
}

/// Fills `buf` from the source. A chunk that won't read is retried, then read sector by sector; sectors that stay
/// unreadable become zeros, counted so the viewer can be told the copy isn't perfect.
fn read_chunk(
    src: &dyn Source,
    buf: &mut [u8],
    at: u64,
    cancel: Option<&AtomicBool>,
) -> Result<i64, ImagingError> {
    for _ in 0..=RETRIES {
        if stopped(cancel) {
            return Err(ImagingError::Cancelled);
        }
        match src.read_at(buf, at) {
            Ok(n) if n == buf.len() => return Ok(0),
            Ok(_) => break, // a short read with no error: count what is missing below
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Err(e.into()),
            Err(_) => {}
        }
    }
    let mut bad = 0;
    for (i, s) in buf.chunks_mut(SECTOR).enumerate() {
        if stopped(cancel) {
            return Err(ImagingError::Cancelled);
        }
        let off = at + (i * SECTOR) as u64;
        match src.read_at(s, off) {
            Ok(n) if n == s.len() => {}
            // The drive is gone: the rest of the disc is not bad sectors.
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Err(e.into()),
            _ => {
                s.fill(0);
                bad += 1;
            }
        }
    }
    Ok(bad)
}

/// Opens a finished image with the same engines WittyMediaServer uses, so a library will read it too.
pub fn verify(checks: &dyn DiscChecks, path: &Path, kind: &str) -> Result<(), ImagingError> {
    let got = checks.classify(path)?;
    if !kind.is_empty() && got != kind {
        return Err(ImagingError::Io(io::Error::other(say!(
            "the image reads as {got}, not {kind}",
            got,
            kind
        ))));
    }
    if got == KIND_DVD || got == KIND_BLURAY {
        checks
            .check_protected(path, &got, false)
            .map_err(ImagingError::Refused)?;
    }
    Ok(())
}

/// Says the first packet of an MPEG program stream pack carries the scrambling flags a protected DVD sets. It reads
/// the flag and nothing else.
pub fn pack_scrambled(pack: &[u8]) -> bool {
    if pack.len() < 20 || pack[..4] != [0, 0, 1, 0xba] || pack[4] & 0xc0 != 0x40 {
        return false;
    }
    let mut p = 14 + usize::from(pack[13] & 7);
    while p + 9 <= pack.len() {
        if pack[p] != 0 || pack[p + 1] != 0 || pack[p + 2] != 1 {
            return false;
        }
        let id = pack[p + 3];
        let l = usize::from(u16::from_be_bytes([pack[p + 4], pack[p + 5]]));
        if id == 0xbb || id == 0xbe || id == 0xbf {
            // system header, padding, nav: no scrambling flag
            p += 6 + l;
            continue;
        }
        return pack[p + 6] & 0x30 != 0;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    /// A disc in memory.
    struct MemDisc {
        data: Vec<u8>,
        /// Bad sectors fail to read, as a scratched disc does.
        bad: HashSet<u64>,
        /// Reads, to check retries happen.
        tries: Cell<usize>,
        /// Each read takes a while, as a drive does, so the clock moves between them.
        slow: Duration,
        log: RefCell<Vec<u64>>,
    }

    impl MemDisc {
        fn new(data: Vec<u8>) -> MemDisc {
            MemDisc {
                data,
                bad: HashSet::new(),
                tries: Cell::new(0),
                slow: Duration::ZERO,
                log: RefCell::new(vec![]),
            }
        }
    }

    impl Source for MemDisc {
        fn size(&self) -> u64 {
            self.data.len() as u64
        }
        fn read_at(&self, p: &mut [u8], off: u64) -> io::Result<usize> {
            self.tries.set(self.tries.get() + 1);
            self.log.borrow_mut().push(off);
            if !self.slow.is_zero() {
                std::thread::sleep(self.slow);
            }
            let mut s = off / SECTOR as u64;
            while s * (SECTOR as u64) < off + p.len() as u64 {
                if self.bad.contains(&s) {
                    return Err(io::Error::other("the drive couldn't read this sector"));
                }
                s += 1;
            }
            let off = off as usize;
            if off >= self.data.len() {
                return Ok(0);
            }
            let n = p.len().min(self.data.len() - off);
            p[..n].copy_from_slice(&self.data[off..off + n]);
            Ok(n)
        }
    }

    fn patterned(sectors: usize) -> Vec<u8> {
        let mut b = vec![0u8; sectors * SECTOR];
        for s in 0..sectors {
            for i in 0..SECTOR {
                b[s * SECTOR + i] = (s + i) as u8;
            }
        }
        b
    }

    fn out_in(dir: &tempfile::TempDir, name: &str) -> PathBuf {
        dir.path().join(name)
    }

    fn assert_nothing_left(out: &Path) {
        let mut part = out.as_os_str().to_owned();
        part.push(".part");
        assert!(!out.exists(), "{} was left behind", out.display());
        assert!(!Path::new(&part).exists(), "the .part file was left behind");
    }

    // Was: engine/internal/imaging/imaging_test.go:TestCopyIsExact
    #[test]
    fn copy_is_exact() {
        let data = patterned(500);
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.iso");
        let mut reports = 0;
        let mut src = MemDisc::new(data.clone());
        src.slow = Duration::from_millis(2);
        let mut cb = |_: &Progress| reports += 1;
        let mut opt = Options::new(&out);
        opt.every = Duration::from_nanos(1);
        opt.progress = Some(&mut cb);
        let res = copy(&src, opt).unwrap();
        assert_eq!(
            std::fs::read(&out).unwrap(),
            data,
            "the copy differs from the disc"
        );
        assert_eq!(res.done, data.len() as u64);
        assert_eq!(res.bad_sectors, 0);
        assert!(reports > 0, "no progress reports");
        assert!(
            !out.with_extension("iso.part").exists(),
            "the temporary file was left behind"
        );
    }

    // Was: engine/internal/imaging/imaging_test.go:TestScratchedSectorsBecomeZerosAndAreCounted
    #[test]
    fn scratched_sectors_become_zeros_and_are_counted() {
        let data = patterned(200);
        let mut src = MemDisc::new(data.clone());
        src.bad = [70, 71].into();
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.img");
        let res = copy(&src, Options::new(&out)).unwrap();
        assert_eq!(res.bad_sectors, 2);
        let mut want = data;
        want[70 * SECTOR..72 * SECTOR].fill(0);
        assert_eq!(
            std::fs::read(&out).unwrap(),
            want,
            "everything readable should be there, and the rest zeros"
        );
        assert!(src.tries.get() > 3, "unreadable chunks are retried");
    }

    // Was: engine/internal/imaging/imaging_test.go:TestDeadDiscStops
    #[test]
    fn dead_disc_stops() {
        let sectors = MAX_BAD as usize + 200;
        let mut src = MemDisc::new(vec![0; sectors * SECTOR]);
        src.bad = (0..sectors as u64).collect();
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.iso");
        let err = copy(&src, Options::new(&out)).unwrap_err();
        assert!(
            err.to_string().contains("too much"),
            "copying a dead disc said {err}"
        );
        assert_nothing_left(&out);
    }

    // A scrambled sector anywhere on a DVD stops the copy, and leaves nothing.
    // Was: engine/internal/imaging/imaging_test.go:TestScrambledSectorStopsTheCopy
    #[test]
    fn scrambled_sector_stops_the_copy() {
        let mut data = vec![0u8; 300 * SECTOR];
        let pack = &mut data[150 * SECTOR..];
        pack[..5].copy_from_slice(&[0, 0, 1, 0xba, 0x44]);
        pack[14..21].copy_from_slice(&[0, 0, 1, 0xe0, 0x07, 0xec, 0x30]);
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.iso");
        let mut opt = Options::new(&out);
        opt.kind = KIND_DVD.into();
        let err = copy(&MemDisc::new(data), opt).unwrap_err();
        assert!(
            matches!(&err, ImagingError::Refused(r) if r.code == CODE_PROTECTED),
            "copying a scrambled disc said {err}"
        );
        assert_nothing_left(&out);
    }

    // Was: engine/internal/imaging/imaging_test.go:TestNeverOverwrites
    #[test]
    fn never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.iso");
        std::fs::write(&out, "precious").unwrap();
        let err = copy(&MemDisc::new(patterned(10)), Options::new(&out)).unwrap_err();
        assert!(matches!(err, ImagingError::Exists), "said {err}");
        assert_eq!(
            std::fs::read(&out).unwrap(),
            b"precious",
            "the existing file was changed"
        );
    }

    // Was: engine/internal/imaging/imaging_test.go:TestDestinationChecks
    #[test]
    fn destination_checks() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        assert!(matches!(
            check_out(&p("disc.mkv"), 2048),
            Err(ImagingError::Format)
        ));
        assert!(
            check_out(&p("missing").join("disc.iso"), 2048).is_err(),
            "a missing folder was accepted"
        );
        assert!(check_out(&p("disc.ISO"), 2048).is_ok(), "a good name");
        if let Some(free) = free_space(dir.path()) {
            let err = check_out(&p("disc.iso"), free).unwrap_err();
            assert!(
                err.to_string().contains("enough room"),
                "a disc bigger than the free space: {err}"
            );
        }
    }

    // Was: engine/internal/imaging/imaging_test.go:TestCancelRemovesThePartialFile
    #[test]
    fn cancel_removes_the_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "disc.iso");
        let cancel = AtomicBool::new(true);
        let mut opt = Options::new(&out);
        opt.cancel = Some(&cancel);
        let err = copy(&MemDisc::new(patterned(100)), opt).unwrap_err();
        assert!(matches!(err, ImagingError::Cancelled), "said {err}");
        assert_nothing_left(&out);
    }

    /// A fake of the disc engines: what is in a file decides nothing here but its name.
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

    // A real disc image copied through the same path as a drive is byte for byte the same, and the engines open the
    // copy. Needs a real image: set WITTY_TEST_DVD to one.
    // Was: engine/internal/imaging/imaging_test.go:TestRealImageRoundTrip
    #[test]
    fn real_image_round_trip() {
        let Some(path) = std::env::var_os("WITTY_TEST_DVD") else {
            return;
        };
        let Ok(src) = FileSource::open(Path::new(&path)) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let out = out_in(&dir, "copy.iso");
        let mut opt = Options::new(&out);
        opt.kind = KIND_DATA.into();
        opt.checks = Some(&Fake);
        let res = copy(&src, opt).unwrap();
        assert!(res.verified, "the engines couldn't open the copy");
        assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&path).unwrap());
    }

    #[test]
    fn a_file_source_copies_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let input = out_in(&dir, "in.iso");
        std::fs::write(&input, patterned(20)).unwrap();
        let out = out_in(&dir, "out.iso");
        let mut opt = Options::new(&out);
        opt.kind = KIND_DATA.into();
        opt.checks = Some(&Fake);
        let res = copy(&FileSource::open(&input).unwrap(), opt).unwrap();
        assert!(res.verified);
        assert!(
            FileSource::open(dir.path()).is_err(),
            "a folder has no sectors"
        );
    }

    #[test]
    fn progress_leaves_out_what_is_empty() {
        let p = Progress {
            event: "done".into(),
            done: 4,
            total: 4,
            ..Progress::default()
        };
        assert_eq!(
            serde_json::to_string(&p).unwrap(),
            r#"{"event":"done","done":4,"total":4}"#
        );
    }
}
