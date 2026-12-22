//! Reads audio CDs, from a drive or an image, for playing and copying. It reads what the disc gives by ordinary
//! means and nothing more: a disc that won't read normally gets a clear message, and nothing here works around copy
//! protection.
//!
//! The disc itself comes in through [`CdSource`]: a table of contents plus audio by sector. A drive is read through
//! the drive helper (`cd/drive.rs`), an image by `witty-disc-image` (`cd/image.rs`). Encoding ripped tracks (FLAC,
//! MP3, ...) is not here: the secure reader hands raw PCM to its caller.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use wmp_core::say;
use wmp_core::words::tr;

use serde::{Deserialize, Serialize};

mod discid;
mod drive;
mod image;
mod run;
mod toc;

pub use drive::open_drive;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use drive::open_drive_silently_failing;
pub use run::run_cd_image_with;
pub use witty_disc_image::Toc;
pub use witty_disc_image::ripsum;

use discid::Crc32;

/// The id the Disc modules page gives WittyCD, which the player is built with like the video disc engines.
pub const MODULE: &str = "wittycdplayer";
/// The version of WittyCD the player is built with. It comes with a player update.
pub const VERSION: &str = "0.5.0";

/// What the Disc modules page says of WittyCD.
pub fn module() -> crate::disc::ModuleInfo {
    crate::disc::ModuleInfo {
        id: MODULE.into(),
        name: "WittyCD".into(),
        version: VERSION.into(),
    }
}

/// A made-up audio CD image for tests: a `.cue` and a `.bin` of sectors with a pattern in them. Not for a program.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::SECTOR_BYTES;
    use std::path::{Path, PathBuf};

    /// Writes `album.cue` and `album.bin` in `dir`, one track for each length in sectors (a pregap of two
    /// seconds is not made: tracks follow each other). Returns the cue's path and the audio the bin holds.
    pub fn cd_image(dir: &Path, sectors: &[usize]) -> (PathBuf, Vec<u8>) {
        let total: usize = sectors.iter().sum();
        let pcm: Vec<u8> = (0..total * SECTOR_BYTES)
            .map(|i| ((i * 7) ^ (i >> 9)) as u8)
            .collect();
        std::fs::write(dir.join("album.bin"), &pcm).expect("the test folder is writable");
        let mut cue = String::from(
            "TITLE \"Made Here\"\nPERFORMER \"The Testers\"\nFILE \"album.bin\" BINARY\n",
        );
        let mut at = 0;
        for (i, n) in sectors.iter().enumerate() {
            cue.push_str(&format!(
                "  TRACK {:02} AUDIO\n    TITLE \"Song {}\"\n    INDEX 01 {:02}:{:02}:{:02}\n",
                i + 1,
                i + 1,
                at / 75 / 60,
                at / 75 % 60,
                at % 75
            ));
            at += n;
        }
        let path = dir.join("album.cue");
        std::fs::write(&path, cue).expect("the test folder is writable");
        (path, pcm)
    }
}

/// One sector of CD audio, 1/75 of a second.
pub const SECTOR_BYTES: usize = 2352;
/// The stereo samples in one.
pub const SECTOR_SAMPLES: i64 = 588;
/// One stereo sample.
pub const SAMPLE_BYTES: usize = 4;
/// The 2 seconds before sector 0.
pub const LEAD_IN: i64 = 150;

/// What's read at a time: a little over half a second, so a bad spot costs one short re-read rather than the whole track.
pub const CHUNK_SECTORS: usize = 40;
/// How many reads a chunk gets before going sector by sector.
const TRIES: usize = 4;
/// How many reads one sector gets before it's given up on.
const SECTOR_TRIES: usize = 8;
/// Stops a track that clearly isn't going to read: about 30 seconds of it.
const TOO_MANY_BAD: i64 = 2250;
/// How far away a read goes to empty the drive's cache: about 10 MB, more than drives keep.
const FLUSH_DISTANCE: i64 = 4500;

/// Why reading didn't work, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CdError {
    /// A disc that won't read by ordinary means. It's all a copy-protected disc ever gets from this program.
    #[error(
        "this disc can't be read normally. It may be dirty or damaged, or made so that ordinary reading fails. WittyMediaPlayer only reads discs the ordinary way"
    )]
    NoRead,
    /// A drive whose disc has been taken out.
    #[error("the disc was taken out of the drive")]
    DiscGone,
    /// The drive helper died or hung.
    #[error("the drive stopped answering")]
    NoAnswer,
    #[error("the copy was stopped")]
    Cancelled,
    /// An image that holds no music. It may hold a film.
    #[error("this image has no audio tracks")]
    NoAudio,
    #[error("{0}")]
    Other(String),
}

impl From<io::Error> for CdError {
    fn from(e: io::Error) -> CdError {
        CdError::Other(e.to_string())
    }
}

/// One track of a disc's table of contents. Sector numbers (LBAs) count from the start of the first track.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub number: i32,
    pub audio: bool,
    pub pregap: i64,
    pub start: i64,
    pub end: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub performer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub isrc: String,
    /// The track was mastered with emphasis; a copy keeps the disc's samples.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre_emphasis: bool,
}

impl Track {
    /// The track's length from its start to its end.
    pub fn sectors(&self) -> i64 {
        self.end - self.start
    }
}

/// Describes a disc.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    /// Always `audiocd`.
    pub kind: String,
    pub drive: bool,
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub performer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub date: String,
    pub tracks: Vec<Track>,
    /// There is sound between the start of the disc and track 1, which most players pass over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// For looking the disc up: only these numbers ever leave the computer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub disc_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub toc: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cddb_id: String,
    /// Plain things worth knowing about the disc.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl Info {
    pub fn new() -> Info {
        Info {
            kind: "audiocd".into(),
            ..Info::default()
        }
    }

    /// The tracks with sound.
    pub fn audio_tracks(&self) -> Vec<&Track> {
        self.tracks.iter().filter(|t| t.audio).collect()
    }

    /// The sound before track 1 as a track of its own, on a disc that hides some there: number 0.
    pub fn hidden_track(&self) -> Option<Track> {
        let f = self.tracks.iter().find(|t| t.audio)?;
        (self.hidden && f.pregap < f.start).then(|| Track {
            number: 0,
            audio: true,
            pregap: f.pregap,
            start: f.pregap,
            end: f.start,
            title: tr("Hidden track").into(),
            pre_emphasis: f.pre_emphasis,
            ..Track::default()
        })
    }

    /// An audio track by its number; 0 is the hidden one.
    pub fn audio_track(&self, number: i32) -> Option<Track> {
        if number == 0 {
            return self.hidden_track();
        }
        let mut all = self.tracks.iter();
        all.find(|t| t.number == number && t.audio).cloned()
    }
}

/// How much is listened to, at how many places, to find sound before track 1, and the least there has to be of it.
/// The image reader goes by the same.
const LISTEN: i64 = 10;
const PLACES: i64 = 8;
const HIDDEN_LEAST: i64 = 75;

/// Whether there is sound before a drive's first track. A little of it is read at a few places: silence there is no
/// hidden track, and neither is what won't read.
fn sound_before(src: &mut dyn CdSource) -> bool {
    let info = src.info();
    let Some((from, to)) = info.audio_tracks().first().map(|t| (t.pregap, t.start)) else {
        return false;
    };
    if to - from < HIDDEN_LEAST {
        return false;
    }
    let mut buf = vec![0u8; LISTEN as usize * SECTOR_BYTES];
    (0..PLACES).any(|i| {
        let at = from + (i * 2 + 1) * (to - from) / (PLACES * 2);
        let n = (to - at).min(LISTEN) as usize * SECTOR_BYTES;
        let read = src.read_sectors(at, &mut buf[..n]).bytes;
        buf[..read]
            .chunks_exact(2)
            .any(|s| !(-256..=256).contains(&i16::from_le_bytes([s[0], s[1]])))
    })
}

/// Fills in the IDs a lookup uses.
pub(crate) fn info_of_toc(info: &mut Info, toc: &Toc) {
    info.disc_id = toc.music_brainz_id();
    info.toc = toc.lookup_string();
    info.cddb_id = toc.cddb_id();
}

/// What a read of sectors gave: how many bytes arrived, and why not all of them if not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadResult {
    pub bytes: usize,
    pub error: Option<CdError>,
}

impl ReadResult {
    pub fn ok(bytes: usize) -> ReadResult {
        ReadResult { bytes, error: None }
    }
    pub fn failed(bytes: usize, error: CdError) -> ReadResult {
        ReadResult {
            bytes,
            error: Some(error),
        }
    }
}

/// A disc's audio by sector. The seam to the CD engine: a drive or an image behind it, nothing else assumed.
pub trait CdSource: Send {
    fn info(&self) -> &Info;
    /// Reads little-endian PCM from sector `lba`, whole 2352-byte sectors at a time. Sectors that aren't audio, or
    /// lie outside the disc, read as silence where the source can say so.
    fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult;
    /// Reads can't vary: an image needs no second pass.
    fn exact(&self) -> bool;
    /// Asks for reads the drive helper checks against each other as it goes, which is slower. Nothing to an image.
    fn set_verified(&mut self, _on: bool) {}
    /// The table of contents as the databases of other people's copies know it.
    fn rip_toc(&self) -> Option<ripsum::RipToc> {
        let info = self.info();
        let tracks = info.tracks.iter();
        ripsum::RipToc::new(
            tracks
                .map(|t| (i64::from(t.number), t.start, t.audio))
                .collect(),
            info.audio_tracks().last()?.end,
            info.tracks.last()?.end,
        )
    }
}

/// Opens a drive (`D:`, `/dev/sr0`) or an image.
pub fn open(path: &str) -> Result<Box<dyn CdSource>, CdError> {
    if crate::drives::is_drive_path(path) {
        return open_drive(crate::drives::system(), path);
    }
    image::open_image(Path::new(path))
}

/// Says whether a path looks like a CD image by its name alone.
pub fn is_image(path: &str) -> bool {
    matches!(
        ext(path).as_str(),
        "cue" | "toc" | "ccd" | "mds" | "nrg" | "chd"
    )
}

/// Says a path might be bare CD audio, which only opening it tells.
pub fn may_be_image(path: &str) -> bool {
    matches!(ext(path).as_str(), "iso" | "img" | "bin")
}

fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Says how to read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Reads everything twice, and again where two reads disagree.
    pub secure: bool,
    /// Corrects the drive's read offset, in samples.
    pub offset: i32,
}

/// Says how one track went.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub number: i32,
    pub bytes: i64,
    /// The CRC-32 of the samples delivered, for comparing with other copies.
    pub crc: String,
    /// Two reads agreed on all of it.
    pub verified: bool,
    /// How many times something had to be read again.
    pub retries: i64,
    /// How many chunks differed between reads before settling.
    pub disagreed: i64,
    /// How many sectors never read, and are silence in the copy.
    pub unreadable: i64,
    pub seconds: f64,
}

impl Report {
    /// Says in words how a track came out.
    pub fn quality(&self) -> String {
        if self.unreadable > 0 {
            say!(
                "{unreadable} sectors couldn't be read and are silent",
                unreadable = self.unreadable
            )
        } else if self.disagreed > 0 || self.retries > 0 {
            tr("Read correctly, after some retries").into()
        } else if self.verified {
            tr("Read correctly, checked twice").into()
        } else {
            tr("Read correctly").into()
        }
    }
}

fn stopped(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Nothing more will come from this source: reading again is no use.
fn over(e: &CdError) -> bool {
    matches!(e, CdError::DiscGone | CdError::NoAnswer)
}

/// Reads with retries, and with the drive's offset applied.
struct Reader<'a> {
    src: &'a mut dyn CdSource,
    cancel: &'a AtomicBool,
    offset: i64,
    report: Report,
    tmp: Vec<u8>,
}

impl Reader<'_> {
    /// Fills `p` with the audio at a sample position, reading whatever sectors that spans. Before the disc's first
    /// audio and after its last, it's silence.
    fn read(&mut self, sector: i64, sectors: usize, p: &mut [u8]) -> Result<i64, CdError> {
        let pos = sector * SECTOR_SAMPLES + self.offset;
        let first = pos.div_euclid(SECTOR_SAMPLES);
        let skip = (pos - first * SECTOR_SAMPLES) as usize * SAMPLE_BYTES;
        let span = sectors + usize::from(skip > 0);
        let need = span * SECTOR_BYTES;
        if self.tmp.len() < need {
            self.tmp.resize(need, 0);
        }
        // Take the buffer out so reading can borrow the rest of self.
        let mut buf = std::mem::take(&mut self.tmp);
        let res = self.read_range(first, span, &mut buf[..need]);
        if res.is_ok() {
            p[..sectors * SECTOR_BYTES].copy_from_slice(&buf[skip..skip + sectors * SECTOR_BYTES]);
        }
        self.tmp = buf;
        res
    }

    /// Reads one sector far from `at`, so that the next read of `at` comes from the disc and not from what the drive
    /// keeps of its last reads. Two reads that agree only count when both came from the disc. What it reads is
    /// thrown away, and a failure doesn't matter.
    fn flush_cache(&mut self, at: i64, sectors: usize) -> Result<(), CdError> {
        let tracks = &self.src.info().tracks;
        let lo = tracks
            .iter()
            .map(|t| t.pregap.min(t.start))
            .min()
            .unwrap_or(0);
        let hi = tracks.iter().map(|t| t.end).max().unwrap_or(0);
        let end = at + sectors as i64;
        if hi - lo <= sectors as i64 {
            return Ok(());
        }
        let far = if end + FLUSH_DISTANCE < hi {
            end + FLUSH_DISTANCE
        } else if at - FLUSH_DISTANCE >= lo {
            at - FLUSH_DISTANCE
        } else if hi - end > at - lo {
            hi - 1
        } else {
            lo
        };
        let mut sector = [0u8; SECTOR_BYTES];
        if let Some(e) = self.src.read_sectors(far, &mut sector).error
            && over(&e)
        {
            return Err(e);
        }
        Ok(())
    }

    /// Reads sectors with retries, then one by one, and leaves what never reads as silence, counted.
    fn read_range(&mut self, first: i64, count: usize, buf: &mut [u8]) -> Result<i64, CdError> {
        for attempt in 0..TRIES {
            if stopped(self.cancel) {
                return Err(CdError::Cancelled);
            }
            if attempt > 0 {
                self.report.retries += 1;
            }
            let r = self.src.read_sectors(first, buf);
            if r.bytes == buf.len() {
                return Ok(0);
            }
            match r.error {
                Some(e) if over(&e) => return Err(e),
                None => break,
                Some(_) => {}
            }
        }
        let mut bad = 0;
        for i in 0..count {
            if stopped(self.cancel) {
                return Err(CdError::Cancelled);
            }
            let s = &mut buf[i * SECTOR_BYTES..(i + 1) * SECTOR_BYTES];
            let mut ok = false;
            for _ in 0..SECTOR_TRIES {
                if ok {
                    break;
                }
                self.report.retries += 1;
                let r = self.src.read_sectors(first + i as i64, s);
                if let Some(e) = r.error.filter(over) {
                    return Err(e);
                }
                ok = r.bytes == s.len();
            }
            if !ok {
                s.fill(0);
                bad += 1;
            }
        }
        Ok(bad)
    }
}

/// How much of what lies on each side of a track [`edges`] reads.
const EDGE_SECTORS: usize = 2;

/// The audio just before a track and just after it, where the disc's sound goes on: what a format with another sample
/// rate needs for the copies to join without a seam. Empty where the sound starts or ends, or won't read.
pub fn edges(
    src: &mut dyn CdSource,
    t: &Track,
    offset: i32,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Vec<u8>), CdError> {
    let info = src.info();
    let n = EDGE_SECTORS as i64;
    let holds = |from: i64| {
        let whole = |a: i64, b: i64| a <= from && from + n <= b;
        let tracks = info.tracks.iter().filter(|t| t.audio);
        info.hidden_track()
            .iter()
            .chain(tracks)
            .any(|t| whole(t.start, t.end))
    };
    let wanted = [t.start - n, t.end].map(|at| holds(at).then_some(at));
    let mut r = Reader {
        src,
        cancel,
        offset: i64::from(offset),
        report: Report::default(),
        tmp: Vec::new(),
    };
    let mut side = |at: Option<i64>| -> Result<Vec<u8>, CdError> {
        let Some(at) = at else {
            return Ok(Vec::new());
        };
        let mut p = vec![0u8; EDGE_SECTORS * SECTOR_BYTES];
        let bad = r.read(at, EDGE_SECTORS, &mut p)?;
        Ok(if bad == 0 { p } else { Vec::new() })
    };
    Ok((side(wanted[0])?, side(wanted[1])?))
}

/// Reads one track and hands its samples to `out` in order: every one from its start to its end, so that copies of
/// tracks that follow each other join exactly. With `secure` it reads everything twice, the second time with reads the
/// drive helper verifies, delivering only what agrees with the first; where they differ, it reads until two reads match, emptying the
/// drive's cache before each so that every read comes from the disc. A stretch that never reads the same twice is
/// silence in the copy, and counted. Nothing is held on disk, and a chunk of memory is all it needs however long the
/// track is.
pub fn rip_track(
    src: &mut dyn CdSource,
    t: &Track,
    opt: Options,
    cancel: &AtomicBool,
    progress: Option<&mut dyn FnMut(usize, usize)>,
    out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> Result<Report, CdError> {
    let done = read_track(src, t, opt, cancel, progress, out);
    // Whatever is read next, the disc playing say, is read the quick way again.
    src.set_verified(false);
    done
}

fn read_track(
    src: &mut dyn CdSource,
    t: &Track,
    opt: Options,
    cancel: &AtomicBool,
    mut progress: Option<&mut dyn FnMut(usize, usize)>,
    out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> Result<Report, CdError> {
    let started = Instant::now();
    let secure = opt.secure && !src.exact();
    let total = t.sectors();
    if total <= 0 {
        return Err(CdError::Other(say!(
            "track {number} has no audio",
            number = t.number
        )));
    }
    let total = total as usize;
    let chunks = total.div_ceil(CHUNK_SECTORS);
    let mut r = Reader {
        src,
        cancel,
        offset: i64::from(opt.offset),
        report: Report {
            number: t.number,
            ..Report::default()
        },
        tmp: Vec::new(),
    };
    let work = if secure { total * 2 } else { total };
    let mut done = 0;
    let size = |c: usize| CHUNK_SECTORS.min(total - c * CHUNK_SECTORS);
    let mut buf = vec![0u8; CHUNK_SECTORS * SECTOR_BYTES];
    let mut first = Vec::new();
    if secure {
        for c in 0..chunks {
            let n = size(c);
            r.read(
                t.start + (c * CHUNK_SECTORS) as i64,
                n,
                &mut buf[..n * SECTOR_BYTES],
            )?;
            first.push(discid::crc32(&buf[..n * SECTOR_BYTES]));
            done += n;
            if let Some(p) = progress.as_deref_mut() {
                p(done, work);
            }
        }
    }
    if secure {
        // A track shorter than the drive's cache would otherwise have its second pass read from it.
        r.flush_cache(t.start, total)?;
        r.src.set_verified(true);
    }
    let mut crc = Crc32::new();
    // `first` is only filled in for a secure read, so the chunks are counted rather than zipped with it.
    #[allow(clippy::needless_range_loop)]
    for c in 0..chunks {
        let n = size(c);
        let at = t.start + (c * CHUNK_SECTORS) as i64;
        let p = &mut buf[..n * SECTOR_BYTES];
        let mut bad = r.read(at, n, p)?;
        if secure {
            let mut sum = discid::crc32(p);
            if sum != first[c] {
                r.report.disagreed += 1;
                // Keep reading until two reads in a row agree.
                let mut prev = sum;
                let mut settled = false;
                for _ in 0..SECTOR_TRIES {
                    r.report.retries += 1;
                    r.flush_cache(at, n)?;
                    bad = r.read(at, n, p)?;
                    sum = discid::crc32(p);
                    if sum == prev {
                        settled = true;
                        break;
                    }
                    prev = sum;
                }
                if !settled {
                    // It reads differently every time: as good as unreadable, and silent like an unreadable sector.
                    p.fill(0);
                    r.report.unreadable += n as i64;
                    bad = 0;
                }
            }
        }
        r.report.unreadable += bad;
        if r.report.unreadable > TOO_MANY_BAD {
            return Err(CdError::NoRead);
        }
        crc.update(p);
        r.report.bytes += p.len() as i64;
        out(p)?;
        done += n;
        if let Some(pr) = progress.as_deref_mut() {
            pr(done, work);
        }
    }
    let mut rep = r.report;
    rep.crc = format!("{:08X}", crc.finish());
    rep.verified = secure && rep.unreadable == 0;
    rep.seconds = started.elapsed().as_secs_f64();
    Ok(rep)
}

fn nothing_there(paths: &[&Path]) -> Result<(), CdError> {
    for p in paths {
        if std::fs::symlink_metadata(p).is_ok() {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(CdError::Other(say!(
                "{name} is already there, and copying a disc never overwrites anything",
                name
            )));
        }
    }
    Ok(())
}

/// Removes the temporary names unless everything was taken.
struct Temps(Vec<PathBuf>);

impl Drop for Temps {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Copies a disc's audio to a `.bin` and a `.cue` beside it. It writes to temporary names first and never
/// overwrites anything. A data track on the same disc is left out: an image is for the music.
pub fn write_image(
    src: &mut dyn CdSource,
    cue_path: &Path,
    opt: Options,
    cancel: &AtomicBool,
    progress: Option<&mut dyn FnMut(usize, usize)>,
) -> Result<Report, CdError> {
    let info = src.info().clone();
    if !ext(&cue_path.to_string_lossy()).eq("cue") {
        return Err(CdError::Other(
            tr("the image's name has to end in .cue").into(),
        ));
    }
    let bin_path = cue_path.with_extension("bin");
    nothing_there(&[cue_path, &bin_path])?;
    let audio = info.audio_tracks();
    let (Some(f), Some(l)) = (audio.first(), audio.last()) else {
        return Err(CdError::Other(tr("this disc has no audio tracks").into()));
    };
    let (first, end) = (f.pregap, l.end);
    let started = Instant::now();
    let (bin_part, cue_part) = (
        with_suffix(&bin_path, ".part"),
        with_suffix(cue_path, ".part"),
    );
    let _temps = Temps(vec![bin_part.clone(), cue_part.clone()]);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&bin_part)?;
    // Everything from the first sector, read as one long track so it gets the same care.
    let whole = Track {
        number: 0,
        audio: true,
        start: first,
        end,
        ..Track::default()
    };
    use std::io::Write;
    let mut rep = rip_track(src, &whole, opt, cancel, progress, &mut |p| f.write_all(p))?;
    rep.seconds = started.elapsed().as_secs_f64();
    f.sync_all()?;
    drop(f);
    let bin_name = bin_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::fs::write(&cue_part, cue_sheet(&audio_only(&info, first), &bin_name))?;
    // A copy takes a while, and something may have appeared under these names meanwhile.
    nothing_there(&[cue_path, &bin_path])?;
    std::fs::rename(&bin_part, &bin_path)?;
    if let Err(e) = std::fs::rename(&cue_part, cue_path) {
        let _ = std::fs::remove_file(&bin_path);
        return Err(e.into());
    }
    Ok(rep)
}

/// A disc's table of contents as its audio-only image has it: the audio tracks, counted from where the image starts.
pub fn audio_only(info: &Info, first: i64) -> Info {
    let mut c = info.clone();
    c.tracks = info
        .audio_tracks()
        .into_iter()
        .map(|t| Track {
            pregap: t.pregap - first,
            start: t.start - first,
            end: t.end - first,
            ..t.clone()
        })
        .collect();
    c
}

pub(crate) fn msf(lba: i64) -> String {
    format!("{:02}:{:02}:{:02}", lba / 75 / 60, lba / 75 % 60, lba % 75)
}

fn cue_quote(s: &str) -> String {
    s.replace('"', "'").replace(['\n', '\r'], " ")
}

/// Writes a disc's table of contents for one `.bin` of the whole disc.
pub fn cue_sheet(info: &Info, bin_name: &str) -> String {
    use std::fmt::Write;
    let mut b = String::new();
    if !info.performer.is_empty() {
        let _ = write!(b, "PERFORMER \"{}\"\r\n", cue_quote(&info.performer));
    }
    if !info.title.is_empty() {
        let _ = write!(b, "TITLE \"{}\"\r\n", cue_quote(&info.title));
    }
    let _ = write!(b, "FILE \"{}\" BINARY\r\n", cue_quote(bin_name));
    for t in &info.tracks {
        let mode = if t.audio { "AUDIO" } else { "MODE1/2352" };
        let _ = write!(b, "  TRACK {:02} {mode}\r\n", t.number);
        if !t.title.is_empty() {
            let _ = write!(b, "    TITLE \"{}\"\r\n", cue_quote(&t.title));
        }
        if !t.performer.is_empty() {
            let _ = write!(b, "    PERFORMER \"{}\"\r\n", cue_quote(&t.performer));
        }
        if !t.isrc.is_empty() {
            let _ = write!(b, "    ISRC {}\r\n", t.isrc);
        }
        if t.pre_emphasis {
            b.push_str("    FLAGS PRE\r\n");
        }
        if t.pregap < t.start {
            let _ = write!(b, "    INDEX 00 {}\r\n", msf(t.pregap));
        }
        let _ = write!(b, "    INDEX 01 {}\r\n", msf(t.start));
    }
    b
}

/// Where a disc's audio sits in one continuous stream, for playing, in sectors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    pub first: i64,
    pub last: i64,
}

/// The stretch of a disc that plays: from the first audio track's start (or the hidden one's) to the last one's end,
/// gaps included as they are on the disc.
pub fn stream_layout(info: &Info) -> Layout {
    let audio = info.audio_tracks();
    match (audio.first(), audio.last()) {
        (Some(f), Some(l)) => Layout {
            first: info.hidden_track().map_or(f.start, |h| h.start),
            last: l.end,
        },
        _ => Layout::default(),
    }
}

/// The 44 bytes before CD audio of this many bytes.
pub fn wav_header(bytes: i64) -> [u8; 44] {
    let cap = |v: i64| u32::try_from(v.max(0)).unwrap_or(u32::MAX).to_le_bytes();
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&cap(bytes + 36));
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20] = 1; // PCM
    h[22] = 2; // stereo
    h[24..28].copy_from_slice(&44100u32.to_le_bytes());
    h[28..32].copy_from_slice(&(44100 * SAMPLE_BYTES as u32).to_le_bytes());
    h[32] = SAMPLE_BYTES as u8;
    h[34] = 16;
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&cap(bytes));
    h
}

/// Reads the WAV form of a disc's playing stretch at a byte offset: what the player's decoder reads. A sector that
/// won't read plays as silence rather than stopping.
pub fn read_stream(
    src: &mut dyn CdSource,
    l: Layout,
    p: &mut [u8],
    off: i64,
) -> Result<usize, CdError> {
    let total = (l.last - l.first) * SECTOR_BYTES as i64;
    let h = wav_header(total);
    let mut n = 0;
    let mut off = off;
    let mut p = p;
    if off < h.len() as i64 {
        let m = p.len().min(h.len() - off as usize);
        p[..m].copy_from_slice(&h[off as usize..off as usize + m]);
        n = m;
        off += m as i64;
        p = &mut p[m..];
    }
    off -= h.len() as i64;
    if off >= total || p.is_empty() {
        return Ok(n);
    }
    let sector = off / SECTOR_BYTES as i64 + l.first;
    let skip = (off % SECTOR_BYTES as i64) as usize;
    let want = (p.len() as i64).min(total - off) as usize;
    let count = (skip + want).div_ceil(SECTOR_BYTES);
    let mut buf = vec![0u8; count * SECTOR_BYTES];
    let r = src.read_sectors(sector, &mut buf);
    if r.bytes < buf.len() {
        match r.error {
            Some(e) if r.bytes == 0 && over(&e) => return Err(e),
            Some(_) if r.bytes == 0 => buf.fill(0),
            _ => buf[r.bytes..].fill(0),
        }
    }
    p[..want].copy_from_slice(&buf[skip..skip + want]);
    Ok(n + want)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A drive that does what real ones do: fails sometimes, and now and then hands back different samples for the
    /// same place.
    struct FakeDisc {
        pcm: Vec<u8>,
        inf: Info,
        /// `fail[sector]` is how many more times reading that sector fails.
        fail: HashMap<i64, i64>,
        /// `jitter[sector]` is how many more reads of that sector come back wrong.
        jitter: HashMap<i64, i64>,
        reads: usize,
        exact: bool,
        /// A drive's cache: asking again for the range read last gives what it gave then, without reading.
        caching: bool,
        last: Option<(i64, Vec<u8>)>,
    }

    impl CdSource for FakeDisc {
        fn info(&self) -> &Info {
            &self.inf
        }
        fn exact(&self) -> bool {
            self.exact
        }
        fn read_sectors(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
            self.reads += 1;
            if self.caching
                && let Some((at, kept)) = &self.last
                && *at == lba
                && kept.len() == p.len()
            {
                p.copy_from_slice(kept);
                return ReadResult::ok(p.len());
            }
            let r = self.read_disc(lba, p);
            if self.caching && r.error.is_none() {
                self.last = Some((lba, p.to_vec()));
            }
            r
        }
    }

    impl FakeDisc {
        fn read_disc(&mut self, lba: i64, p: &mut [u8]) -> ReadResult {
            for s in 0..p.len() / SECTOR_BYTES {
                let sec = lba + s as i64;
                if let Some(f) = self.fail.get_mut(&sec)
                    && *f > 0
                {
                    *f -= 1;
                    return ReadResult::failed(
                        s * SECTOR_BYTES,
                        CdError::Other(format!("can't read sector {sec}")),
                    );
                }
                let d = &mut p[s * SECTOR_BYTES..(s + 1) * SECTOR_BYTES];
                if sec < 0 || (sec as usize + 1) * SECTOR_BYTES > self.pcm.len() {
                    d.fill(0);
                    continue;
                }
                d.copy_from_slice(
                    &self.pcm[sec as usize * SECTOR_BYTES..(sec as usize + 1) * SECTOR_BYTES],
                );
                if let Some(j) = self.jitter.get_mut(&sec)
                    && *j > 0
                {
                    *j -= 1;
                    d[10] ^= (*j + 1) as u8;
                }
            }
            ReadResult::ok(p.len())
        }
    }

    pub(super) fn tone(sectors: usize) -> Vec<u8> {
        let mut b = vec![0u8; sectors * SECTOR_BYTES];
        for i in (0..b.len()).step_by(4) {
            let v = (12000.0
                * (i as f64 / 4.0 / 44100.0 * 2.0 * std::f64::consts::PI * 440.0).sin())
                as i16;
            b[i..i + 2].copy_from_slice(&v.to_le_bytes());
            b[i + 2..i + 4].copy_from_slice(&(-v).to_le_bytes());
        }
        b
    }

    fn disc(sectors: i64) -> FakeDisc {
        let mut inf = Info::new();
        inf.tracks = vec![
            Track {
                number: 1,
                audio: true,
                pregap: 0,
                start: 0,
                end: sectors / 2,
                ..Track::default()
            },
            Track {
                number: 2,
                audio: true,
                pregap: sectors / 2,
                start: sectors / 2,
                end: sectors,
                ..Track::default()
            },
        ];
        FakeDisc {
            pcm: tone(sectors as usize),
            inf,
            fail: HashMap::new(),
            jitter: HashMap::new(),
            reads: 0,
            exact: false,
            caching: false,
            last: None,
        }
    }

    fn rip(f: &mut FakeDisc, n: usize, opt: Options) -> (Vec<u8>, Result<Report, CdError>) {
        let mut out = Vec::new();
        let t = f.inf.tracks[n].clone();
        let r = rip_track(f, &t, opt, &AtomicBool::new(false), None, &mut |p| {
            out.extend_from_slice(p);
            Ok(())
        });
        (out, r)
    }

    const SECURE: Options = Options {
        secure: true,
        offset: 0,
    };
    const BURST: Options = Options {
        secure: false,
        offset: 0,
    };

    // Was: engine/internal/cdrip/cdrip_test.go:TestCleanCopy
    #[test]
    fn clean_copy() {
        let mut f = disc(500);
        let (got, rep) = rip(&mut f, 1, SECURE);
        let rep = rep.unwrap();
        let want = &f.pcm[250 * SECTOR_BYTES..500 * SECTOR_BYTES];
        assert_eq!(got, want, "the copy differs");
        assert!(
            rep.verified && rep.retries == 0 && rep.unreadable == 0,
            "{rep:?}"
        );
        assert_eq!(rep.crc, format!("{:08X}", discid::crc32(want)));
        assert_eq!(rep.quality(), "Read correctly, checked twice");
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestReadFailuresAreRetried
    #[test]
    fn read_failures_are_retried() {
        let mut f = disc(300);
        f.fail.insert(50, 2); // fails twice, then reads
        let (got, rep) = rip(&mut f, 0, BURST);
        let rep = rep.unwrap();
        assert!(
            got == f.pcm[..150 * SECTOR_BYTES] && rep.retries > 0 && rep.unreadable == 0,
            "{rep:?}"
        );
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestSectorThatNeverReadsIsSilenceAndCounted
    #[test]
    fn sector_that_never_reads_is_silence_and_counted() {
        let mut f = disc(300);
        f.fail.insert(50, 1 << 30);
        f.fail.insert(51, 1 << 30);
        let (got, rep) = rip(&mut f, 0, BURST);
        let rep = rep.unwrap();
        assert!(
            rep.unreadable == 2 && rep.quality().contains("2 sectors"),
            "{rep:?}"
        );
        let mut want = f.pcm[..150 * SECTOR_BYTES].to_vec();
        want[50 * SECTOR_BYTES..52 * SECTOR_BYTES].fill(0);
        assert_eq!(
            got, want,
            "everything readable should be there, and the rest silent"
        );
    }

    // Two reads that disagree are read again until two in a row match.
    // Was: engine/internal/cdrip/cdrip_test.go:TestDisagreementIsSettled
    #[test]
    fn disagreement_is_settled() {
        let mut f = disc(300);
        f.jitter.insert(60, 2); // the first two reads of this sector are wrong, and differ
        let (got, rep) = rip(&mut f, 0, SECURE);
        let rep = rep.unwrap();
        assert!(
            rep.disagreed == 1 && rep.unreadable == 0 && rep.verified,
            "{rep:?}"
        );
        assert_eq!(
            got,
            f.pcm[..150 * SECTOR_BYTES],
            "it should have settled on the true samples"
        );
        assert_eq!(rep.quality(), "Read correctly, after some retries");
    }

    // A drive answers a second read of the same place from its cache, so two reads in a row would agree on a wrong
    // read. Emptying the cache before each re-read makes them come from the disc.
    #[test]
    fn rereads_come_from_the_disc_not_the_cache() {
        let mut f = disc(300);
        f.caching = true;
        f.jitter.insert(60, 3); // three wrong reads, each different
        let (got, rep) = rip(&mut f, 0, SECURE);
        let rep = rep.unwrap();
        assert_eq!(
            got,
            f.pcm[..150 * SECTOR_BYTES],
            "a cached wrong read was taken as settled: {rep:?}"
        );
        assert!(
            rep.disagreed == 1 && rep.unreadable == 0 && rep.verified,
            "{rep:?}"
        );
    }

    // A track shorter than the cache: its second pass would come straight from it.
    #[test]
    fn a_short_tracks_second_pass_comes_from_the_disc() {
        let mut f = disc(60);
        f.caching = true;
        f.jitter.insert(10, 1); // the first read of this sector is wrong
        let (got, rep) = rip(&mut f, 0, SECURE);
        let rep = rep.unwrap();
        assert_eq!(
            got,
            f.pcm[..30 * SECTOR_BYTES],
            "the second pass read the first one back from the cache: {rep:?}"
        );
        assert_eq!(rep.disagreed, 1, "{rep:?}");
    }

    // A stretch that reads differently every time is silence in the copy, as the report says.
    #[test]
    fn what_never_settles_is_silent() {
        let mut f = disc(300);
        f.jitter.insert(60, 1 << 20);
        let (got, rep) = rip(&mut f, 0, SECURE);
        let rep = rep.unwrap();
        let chunk = 40 * SECTOR_BYTES..80 * SECTOR_BYTES;
        assert!(
            got[chunk.clone()].iter().all(|&b| b == 0),
            "the unsettled chunk should be silent"
        );
        assert_eq!(got[..chunk.start], f.pcm[..chunk.start]);
        assert_eq!(got[chunk.end..], f.pcm[chunk.end..150 * SECTOR_BYTES]);
        assert!(rep.unreadable == 40 && !rep.verified, "{rep:?}");
        assert_eq!(rep.quality(), "40 sectors couldn't be read and are silent");
    }

    // Without verifying, a bad read isn't noticed, which is why secure is the default.
    // Was: engine/internal/cdrip/cdrip_test.go:TestBurstReadsOnce
    #[test]
    fn burst_reads_once() {
        let mut f = disc(300);
        let (_, rep) = rip(&mut f, 0, BURST);
        assert!(!rep.unwrap().verified);
        assert!(f.reads <= 150 / CHUNK_SECTORS + 1, "{} reads", f.reads);
    }

    // An image can't read differently, so it needs no second pass.
    // Was: engine/internal/cdrip/cdrip_test.go:TestImagesReadOnce
    #[test]
    fn images_read_once() {
        let mut f = disc(300);
        f.exact = true;
        rip(&mut f, 0, SECURE).1.unwrap();
        assert!(f.reads <= 150 / CHUNK_SECTORS + 1, "{} reads", f.reads);
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestDriveOffsetShiftsTheSamples
    #[test]
    fn drive_offset_shifts_the_samples() {
        let mut f = disc(400);
        let (got, _) = rip(
            &mut f,
            0,
            Options {
                secure: false,
                offset: 6,
            },
        );
        assert_eq!(
            got,
            f.pcm[6 * SAMPLE_BYTES..6 * SAMPLE_BYTES + 200 * SECTOR_BYTES],
            "a positive offset reads later samples"
        );
        let (got, _) = rip(
            &mut f,
            1,
            Options {
                secure: false,
                offset: -30,
            },
        );
        let start = 200 * SECTOR_BYTES - 30 * SAMPLE_BYTES;
        assert_eq!(
            got,
            f.pcm[start..start + 200 * SECTOR_BYTES],
            "a negative offset reads earlier samples"
        );
        // Past the disc's start, it's silence.
        let (got, _) = rip(
            &mut f,
            0,
            Options {
                secure: false,
                offset: -10,
            },
        );
        assert!(
            got[..10 * SAMPLE_BYTES].iter().all(|&b| b == 0),
            "before the disc's start should be silence"
        );
        assert_eq!(
            got[10 * SAMPLE_BYTES..],
            f.pcm[..200 * SECTOR_BYTES - 10 * SAMPLE_BYTES]
        );
    }

    // A disc that won't read at all gets a clear message rather than a silent copy.
    // Was: engine/internal/cdrip/cdrip_test.go:TestDiscThatWontReadStops
    #[test]
    fn disc_that_wont_read_stops() {
        let mut f = disc(6000);
        for s in 0..3000 {
            f.fail.insert(s, 1 << 30);
        }
        let (_, r) = rip(&mut f, 0, BURST);
        let err = r.unwrap_err();
        assert_eq!(err, CdError::NoRead);
        assert!(err.to_string().contains("can't be read normally"), "{err}");
    }

    // The sound before track 1 is track 0: played, and copied from the disc's first sample to track 1's.
    #[test]
    fn sound_before_track_one_is_a_track() {
        let mut f = disc(300);
        f.inf.tracks[0].start = 100;
        assert!(sound_before(&mut f));
        assert!(f.inf.audio_track(0).is_none(), "nobody has said so yet");
        assert_eq!(stream_layout(&f.inf).first, 100);
        f.inf.hidden = true;
        let t = f.inf.audio_track(0).unwrap();
        assert_eq!((t.number, t.start, t.end), (0, 0, 100));
        assert_eq!(stream_layout(&f.inf).first, 0);
        let mut got = Vec::new();
        let go = AtomicBool::new(false);
        rip_track(&mut f, &t, BURST, &go, None, &mut |p| {
            got.extend_from_slice(p);
            Ok(())
        })
        .unwrap();
        assert_eq!(got, f.pcm[..100 * SECTOR_BYTES]);
        // Silence, or the few sectors most discs start with, is no track.
        f.pcm[..100 * SECTOR_BYTES].fill(0);
        assert!(!sound_before(&mut f));
        f.inf.tracks[0].start = 32;
        assert!(!sound_before(&mut f));
    }

    // Tracks that follow each other are copied without a sample lost or doubled, and each copy can be told what lies
    // on either side of it.
    #[test]
    fn copies_join_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let pcm = tone(900);
        std::fs::write(dir.path().join("d.bin"), &pcm).unwrap();
        let cue = "FILE \"d.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:05:00\n    INDEX 01 00:07:00\n";
        let path = dir.path().join("d.cue");
        std::fs::write(&path, cue).unwrap();
        let mut src = open(&path.to_string_lossy()).unwrap();
        let tracks = src.info().tracks.clone();
        assert_eq!(
            tracks[0].end, 525,
            "the pregap goes with the track before it"
        );
        let go = AtomicBool::new(false);
        let mut got = Vec::new();
        for t in &tracks {
            rip_track(src.as_mut(), t, BURST, &go, None, &mut |p| {
                got.extend_from_slice(p);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(got, pcm);
        let at = |a: usize, b: usize| pcm[a * SECTOR_BYTES..b * SECTOR_BYTES].to_vec();
        let one = edges(src.as_mut(), &tracks[0], 0, &go).unwrap();
        assert_eq!(one, (Vec::new(), at(525, 527)));
        let two = edges(src.as_mut(), &tracks[1], 0, &go).unwrap();
        assert_eq!(two, (at(523, 525), Vec::new()));
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestStopWorks
    #[test]
    fn stop_works() {
        let mut f = disc(300);
        let t = f.inf.tracks[0].clone();
        let r = rip_track(
            &mut f,
            &t,
            Options::default(),
            &AtomicBool::new(true),
            None,
            &mut |_| Ok(()),
        );
        assert_eq!(r.unwrap_err(), CdError::Cancelled);
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestStreamIsAWAVOfTheAudio
    #[test]
    fn stream_is_a_wav_of_the_audio() {
        let mut f = disc(300);
        f.inf.tracks[0].start = 10;
        let l = stream_layout(&f.inf);
        assert_eq!(
            l,
            Layout {
                first: 10,
                last: 300
            }
        );
        let mut head = [0u8; 44];
        assert_eq!(read_stream(&mut f, l, &mut head, 0).unwrap(), 44);
        assert!(&head[..4] == b"RIFF" && &head[36..40] == b"data");
        assert_eq!(
            u32::from_le_bytes(head[40..44].try_into().unwrap()) as usize,
            290 * SECTOR_BYTES
        );
        // Any range reads, across the header's end and part way through sectors.
        let mut p = vec![0u8; 5000];
        assert_eq!(read_stream(&mut f, l, &mut p, 30).unwrap(), 5000);
        assert_eq!(
            p[14..],
            f.pcm[10 * SECTOR_BYTES..10 * SECTOR_BYTES + 5000 - 14],
            "the samples after the header"
        );
        let off = (44 + 7 * SECTOR_BYTES + 100) as i64;
        assert_eq!(read_stream(&mut f, l, &mut p, off).unwrap(), 5000);
        assert_eq!(
            p,
            f.pcm[17 * SECTOR_BYTES + 100..17 * SECTOR_BYTES + 5100],
            "mid-sector read"
        );
        // A scratched sector plays as silence rather than stopping.
        f.fail.insert(20, 1 << 30);
        assert_eq!(
            read_stream(
                &mut f,
                l,
                &mut p[..SECTOR_BYTES],
                44 + 10 * SECTOR_BYTES as i64
            )
            .unwrap(),
            SECTOR_BYTES
        );
    }

    // Real images, made here from nothing: a cue and bin, read back through the image reader.
    fn write_test_image(dir: &Path, tracks: &[usize]) -> (PathBuf, Vec<u8>) {
        let pcm = tone(tracks.iter().sum());
        std::fs::write(dir.join("disc.bin"), &pcm).unwrap();
        let mut cue = String::from(
            "PERFORMER \"The Testers\"\nTITLE \"Made Here\"\nFILE \"disc.bin\" BINARY\n",
        );
        let mut at = 0;
        for (i, s) in tracks.iter().enumerate() {
            cue.push_str(&format!(
                "  TRACK {:02} AUDIO\n    TITLE \"Song {}\"\n    INDEX 01 {}\n",
                i + 1,
                i + 1,
                msf(at)
            ));
            at += *s as i64;
        }
        let path = dir.join("disc.cue");
        std::fs::write(&path, cue).unwrap();
        (path, pcm)
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestRealImageThroughWittyCD
    #[test]
    fn real_image_through_the_image_reader() {
        let dir = tempfile::tempdir().unwrap();
        let (cue, pcm) = write_test_image(dir.path(), &[400, 600, 300]);
        let mut src = open(&cue.to_string_lossy()).unwrap();
        let info = src.info().clone();
        assert!(
            info.audio_tracks().len() == 3
                && info.title == "Made Here"
                && info.performer == "The Testers"
                && info.tracks[1].title == "Song 2"
                && !info.disc_id.is_empty()
                && !info.toc.is_empty()
                && src.exact(),
            "{info:?}"
        );
        let mut out = Vec::new();
        let t = info.audio_tracks()[1].clone();
        let rep = rip_track(
            src.as_mut(),
            &t,
            SECURE,
            &AtomicBool::new(false),
            None,
            &mut |p| {
                out.extend_from_slice(p);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            out,
            pcm[400 * SECTOR_BYTES..1000 * SECTOR_BYTES],
            "track 2's samples differ"
        );
        assert!(rep.unreadable == 0 && rep.retries == 0, "{rep:?}");
        // The whole disc to a new cue and bin, which reads back the same.
        let out_dir = tempfile::tempdir().unwrap();
        let img = out_dir.path().join("copy.cue");
        let no = AtomicBool::new(false);
        write_image(src.as_mut(), &img, SECURE, &no, None).unwrap();
        assert_eq!(
            std::fs::read(img.with_extension("bin")).unwrap(),
            pcm,
            "the image's samples differ"
        );
        let back = open(&img.to_string_lossy()).unwrap();
        let bi = back.info();
        assert!(
            bi.disc_id == info.disc_id && bi.tracks[2].title == "Song 3" && bi.title == "Made Here",
            "{bi:?}"
        );
        // And it never overwrites.
        let err = write_image(src.as_mut(), &img, Options::default(), &no, None).unwrap_err();
        assert!(err.to_string().contains("never overwrites"), "{err}");
        assert_eq!(
            std::fs::read_dir(out_dir.path()).unwrap().count(),
            2,
            "something was left behind"
        );
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestStoppedImageLeavesNothing
    #[test]
    fn stopped_image_leaves_nothing() {
        let mut f = disc(300);
        let dir = tempfile::tempdir().unwrap();
        let err = write_image(
            &mut f,
            &dir.path().join("x.cue"),
            Options::default(),
            &AtomicBool::new(true),
            None,
        )
        .unwrap_err();
        assert_eq!(err, CdError::Cancelled);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "something was left behind"
        );
    }

    // A file that appears during the copy is still never overwritten.
    // Was: engine/internal/cdrip/cdrip_test.go:TestImageNeverOverwritesWhatAppearedMeanwhile
    #[test]
    fn image_never_overwrites_what_appeared_meanwhile() {
        for name in ["x.bin", "x.cue"] {
            let dir = tempfile::tempdir().unwrap();
            let there = dir.path().join(name);
            let mut appeared = false;
            let mut cb = |_: usize, _: usize| {
                if !appeared {
                    appeared = true;
                    std::fs::write(&there, "mine").unwrap();
                }
            };
            let err = write_image(
                &mut disc(40),
                &dir.path().join("x.cue"),
                Options::default(),
                &AtomicBool::new(false),
                Some(&mut cb),
            )
            .unwrap_err();
            assert!(err.to_string().contains("already there"), "{name}: {err}");
            assert_eq!(
                std::fs::read(&there).unwrap(),
                b"mine",
                "{name} was overwritten"
            );
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                1,
                "{name}: left behind"
            );
        }
    }

    // Was: engine/internal/cdrip/cdrip_test.go:TestCueSheet
    #[test]
    fn cue_sheet_has_the_tracks() {
        let mut info = Info::new();
        info.title = "A \"Quoted\" Album".into();
        info.tracks = vec![
            Track {
                number: 1,
                audio: true,
                pregap: 0,
                start: 150,
                end: 300,
                title: "One".into(),
                isrc: "USABC0000001".into(),
                ..Track::default()
            },
            Track {
                number: 2,
                pregap: 300,
                start: 300,
                end: 900,
                ..Track::default()
            },
        ];
        let got = cue_sheet(&info, "x.bin");
        for want in [
            "TITLE \"A 'Quoted' Album\"",
            "FILE \"x.bin\" BINARY",
            "TRACK 01 AUDIO",
            "ISRC USABC0000001",
            "INDEX 00 00:00:00",
            "INDEX 01 00:02:00",
            "TRACK 02 MODE1/2352",
            "INDEX 01 00:04:00",
        ] {
            assert!(got.contains(want), "no {want:?} in:\n{got}");
        }
    }

    // An image keeps only the audio of a disc with a data track, counted from its own start.
    // Was: engine/internal/cdrip/toc_test.go:TestImageOfMixedDisc
    #[test]
    fn image_of_mixed_disc() {
        let mut info = Info::new();
        info.tracks = vec![
            Track {
                number: 1,
                pregap: 0,
                start: 0,
                end: 100,
                ..Track::default()
            },
            Track {
                number: 2,
                audio: true,
                pregap: 100,
                start: 150,
                end: 300,
                ..Track::default()
            },
            Track {
                number: 3,
                audio: true,
                pregap: 300,
                start: 300,
                end: 500,
                ..Track::default()
            },
        ];
        let got = audio_only(&info, 100);
        assert!(
            got.tracks.len() == 2
                && got.tracks[0].pregap == 0
                && got.tracks[0].start == 50
                && got.tracks[1].end == 400
                && info.tracks.len() == 3,
            "{:?}",
            got.tracks
        );
    }

    #[test]
    fn data_tracks_are_not_copied() {
        let mut info = Info::new();
        info.tracks = vec![Track {
            number: 1,
            pregap: 0,
            start: 0,
            end: 100,
            ..Track::default()
        }];
        let mut f = FakeDisc {
            pcm: vec![],
            inf: info,
            fail: HashMap::new(),
            jitter: HashMap::new(),
            reads: 0,
            exact: true,
            caching: false,
            last: None,
        };
        let dir = tempfile::tempdir().unwrap();
        let err = write_image(
            &mut f,
            &dir.path().join("d.cue"),
            Options::default(),
            &AtomicBool::new(false),
            None,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "this disc has no audio tracks");
    }

    #[test]
    fn image_names_by_extension() {
        assert!(is_image("a/B.CUE") && is_image("x.chd") && !is_image("x.iso"));
        assert!(may_be_image("x.ISO") && !may_be_image("x.cue"));
    }
}
