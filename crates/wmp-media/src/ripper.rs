//! The job that copies ticked tracks of a CD to files. A file is written under a temporary name (`.part`) and
//! never replaces anything; stopping leaves nothing behind. (Was: src/cd/cdripper.cpp; naming templates live in
//! wmp-core, so each track arrives here with its final path already worked out.)

use crate::cdstream::{CdPcmSource, SECTOR_BYTES};
use crate::encoder::{AudioEncoder, TrackTags, rip_format};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use wmp_core::say;
use wmp_core::words::tr;

/// One track to copy.
#[derive(Clone, Debug)]
pub struct RipTrackJob {
    pub number: u32,
    /// Where the file should end up. If something is there already, the copy gets a number added.
    pub path: PathBuf,
    pub tags: TrackTags,
}

#[derive(Clone, Debug)]
pub struct RipJob {
    pub tracks: Vec<RipTrackJob>,
    pub format: String,
    pub quality: String,
    pub secure: bool,
    /// The drive's offset in samples, for the report.
    pub offset: i32,
    /// For the report's file name.
    pub album: String,
}

/// What came of one track.
#[derive(Clone, Debug, Default)]
pub struct RipResult {
    pub number: u32,
    pub ok: bool,
    pub path: PathBuf,
    pub crc: String,
    pub quality: String,
    pub error: String,
    pub verified: bool,
    pub retries: u32,
    pub unreadable: u32,
    /// Whether it is the same as other people's copies, when that was asked and somebody has one.
    pub same: Option<bool>,
    /// What comparing it said, in words.
    pub copies: String,
}

/// What a source (the engine reading the disc) tells the ripper, in order.
#[derive(Debug)]
pub enum RipEvent {
    /// This track's audio follows.
    Track(u32),
    Progress {
        number: u32,
        percent: u32,
    },
    /// What the disc holds just before the current track and just after it, where its sound goes on. It comes before
    /// the track's own audio, and only makes the copies join well.
    Edges {
        before: Vec<u8>,
        after: Vec<u8>,
    },
    /// How the current track compares with other people's copies. It comes before `Done`.
    Copies {
        same: Option<bool>,
        words: String,
    },
    /// 16-bit stereo 44.1 kHz audio of the current track.
    Pcm(Vec<u8>),
    /// The current track is whole.
    Done {
        crc: String,
        verified: bool,
        retries: u32,
        unreadable: u32,
        quality: String,
    },
    /// A track (or the whole job, when `number` is 0) went wrong. Code "cancelled" ends quietly and "unreadable"
    /// leaves the other tracks to carry on.
    Error {
        number: u32,
        code: String,
        message: String,
    },
    Finished,
}

/// Reads the disc and says what it finds, one event at a time. Returns None once it has nothing more.
pub trait RipSource: Send + 'static {
    fn next_event(&mut self, stop: &AtomicBool) -> Option<RipEvent>;
}

/// What the window hears while a job runs.
#[derive(Clone, Debug)]
pub enum RipNotice {
    TrackStarted(u32),
    TrackProgress {
        number: u32,
        percent: u32,
    },
    TrackFinished(RipResult),
    /// Everything's over. An empty message is a job finished without trouble.
    Finished {
        stopped: bool,
        message: String,
        report_path: Option<PathBuf>,
    },
}

const MAX_PCM: usize = 1 << 20;

/// `path`, or `path` with a number added if something is already there (or is being written).
pub fn unique_path(path: &Path) -> Option<PathBuf> {
    let part = |p: &Path| {
        let mut s = p.as_os_str().to_owned();
        s.push(".part");
        PathBuf::from(s)
    };
    if !path.exists() && !part(path).exists() {
        return Some(path.to_path_buf());
    }
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for i in 2..1000 {
        let next = path.with_file_name(format!("{stem} ({i}){ext}"));
        if !next.exists() && !part(&next).exists() {
            return Some(next);
        }
    }
    None
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn iso_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        t / 3600,
        t % 3600 / 60,
        t % 60
    )
}

fn write_report(job: &RipJob, results: &[RipResult]) -> Option<PathBuf> {
    use std::io::Write;
    let folder = results.iter().find(|r| r.ok)?.path.parent()?.to_path_buf();
    let path = unique_path(&folder.join(wmp_core::cd::report_file_name(&job.album)))?;
    let text = wmp_core::cd::report_text(
        &core_job(job),
        &core_results(results),
        env!("CARGO_PKG_VERSION"),
        &iso_now(),
    );
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    f.write_all(text.as_bytes()).ok()?;
    Some(path)
}

/// The parts of the job the report text reads, in wmp-core's shape.
fn core_job(job: &RipJob) -> wmp_core::cd::RipJob {
    wmp_core::cd::RipJob {
        source: String::new(),
        tracks: Vec::new(),
        format: job.format.clone(),
        quality: job.quality.clone(),
        folder: String::new(),
        name_template: String::new(),
        secure: job.secure,
        offset: job.offset,
        compare: false,
        album: job.album.clone(),
    }
}

fn core_results(results: &[RipResult]) -> Vec<wmp_core::cd::RipResult> {
    results
        .iter()
        .map(|r| wmp_core::cd::RipResult {
            number: r.number as i32,
            ok: r.ok,
            path: r.path.to_string_lossy().into_owned(),
            crc: r.crc.clone(),
            quality: r.quality.clone(),
            error: r.error.clone(),
            verified: r.verified,
            retries: r.retries as i32,
            unreadable: r.unreadable as i32,
            copies: r.copies.clone(),
        })
        .collect()
}

/// Runs a [`RipJob`] on a thread of its own.
pub struct CdRipper {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    done: Arc<AtomicBool>,
}

impl Default for CdRipper {
    fn default() -> Self {
        CdRipper {
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            done: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl CdRipper {
    pub fn new() -> Self {
        Self::default()
    }

    /// True while a job runs.
    pub fn running(&self) -> bool {
        !self.done.load(Ordering::Acquire)
    }

    /// Starts the job; does nothing if one is running. `notify` is called from the job's thread.
    pub fn start(
        &mut self,
        job: RipJob,
        source: Box<dyn RipSource>,
        notify: impl Fn(RipNotice) + Send + 'static,
    ) {
        if self.running() {
            return;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        crate::init();
        self.stop = Arc::new(AtomicBool::new(false));
        self.done = Arc::new(AtomicBool::new(false));
        let (stop, done) = (self.stop.clone(), self.done.clone());
        self.thread = Some(std::thread::spawn(move || {
            let (stopped, message, report) = run(&job, source, &stop, &notify);
            done.store(true, Ordering::Release);
            notify(RipNotice::Finished {
                stopped,
                message,
                report_path: report,
            });
        }));
    }

    /// The partial file goes too.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Waits for the job's thread.
    pub fn join(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for CdRipper {
    fn drop(&mut self) {
        self.stop();
        self.join();
    }
}

fn run(
    job: &RipJob,
    mut source: Box<dyn RipSource>,
    stop: &AtomicBool,
    notify: &dyn Fn(RipNotice),
) -> (bool, String, Option<PathBuf>) {
    let mut results: Vec<RipResult> = Vec::new();
    if rip_format(&job.format).is_none() {
        return (
            false,
            tr("This player doesn't write that format.").to_string(),
            None,
        );
    }
    let mut encoder = AudioEncoder::new();
    let (mut final_path, mut part_path) = (PathBuf::new(), PathBuf::new());
    let mut current = RipResult::default();
    let mut open = false;
    let mut after = Vec::new();
    let mut trouble = String::new();

    let drop_partial = |encoder: &mut AudioEncoder, part: &mut PathBuf, open: &mut bool| {
        encoder.close();
        if !part.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&*part);
        }
        part.clear();
        *open = false;
    };

    while let Some(ev) = source.next_event(stop) {
        // Whatever's still queued goes unread: a track cut short must never count as done.
        if stop.load(Ordering::Acquire) {
            break;
        }
        match ev {
            RipEvent::Track(number) => {
                current = RipResult {
                    number,
                    ..Default::default()
                };
                notify(RipNotice::TrackStarted(number));
                let Some(t) = job.tracks.iter().find(|t| t.number == number) else {
                    trouble =
                        tr("The helper program sent a track that wasn't asked for.").to_string();
                    break;
                };
                let Some(path) = unique_path(&t.path) else {
                    trouble = say!("The folder for track {number} couldn't be made.", number);
                    break;
                };
                if path
                    .parent()
                    .is_some_and(|p| std::fs::create_dir_all(p).is_err())
                {
                    trouble = say!("The folder for track {number} couldn't be made.", number);
                    break;
                }
                final_path = path;
                let mut s = final_path.as_os_str().to_owned();
                s.push(".part");
                part_path = PathBuf::from(s);
                if let Err(why) = encoder.open(&part_path, &job.format, &job.quality, &t.tags) {
                    trouble = say!("Track {number}: {why}", number, why);
                    let _ = std::fs::remove_file(&part_path);
                    part_path.clear();
                    break;
                }
                open = true;
                after.clear();
            }
            RipEvent::Edges { before, after: a } => {
                if open && let Err(e) = encoder.lead_in(&before) {
                    trouble = say!("Track {number}: {e}", number = current.number, e);
                    break;
                }
                after = a;
            }
            RipEvent::Copies { same, words } => {
                current.same = same;
                current.copies = words;
            }
            RipEvent::Progress { number, percent } => {
                notify(RipNotice::TrackProgress { number, percent })
            }
            RipEvent::Pcm(bytes) => {
                if bytes.is_empty() || bytes.len() > MAX_PCM || !open {
                    trouble = tr("The helper program stopped sending this track.").to_string();
                    break;
                }
                if let Err(e) = encoder.write(&bytes) {
                    trouble = say!("Track {number}: {e}", number = current.number, e);
                    break;
                }
            }
            RipEvent::Done {
                crc,
                verified,
                retries,
                unreadable,
                quality,
            } => {
                current.crc = crc;
                current.verified = verified;
                current.retries = retries;
                current.unreadable = unreadable;
                current.quality = quality;
                if !open {
                    trouble = say!(
                        "Track {number}: {open}",
                        number = current.number,
                        open = tr("Nothing is open.")
                    );
                    break;
                }
                if let Err(e) = encoder.finish_before(&after) {
                    trouble = say!("Track {number}: {e}", number = current.number, e);
                    break;
                }
                open = false;
                if std::fs::rename(&part_path, &final_path).is_err() {
                    trouble = say!(
                        "Track {number} couldn't be given its name.",
                        number = current.number
                    );
                    break;
                }
                part_path.clear();
                current.ok = true;
                current.path = final_path.clone();
                results.push(current.clone());
                notify(RipNotice::TrackFinished(current.clone()));
            }
            RipEvent::Error {
                number,
                code,
                message,
            } => {
                drop_partial(&mut encoder, &mut part_path, &mut open);
                if code == "cancelled" {
                    break;
                }
                if number > 0 {
                    current.number = number;
                    current.ok = false;
                    current.error = message.clone();
                    results.push(current.clone());
                    notify(RipNotice::TrackFinished(current.clone()));
                }
                if code != "unreadable" {
                    trouble = message;
                } else if trouble.is_empty() {
                    trouble = tr("Some tracks couldn't be read. The rest were copied.").to_string();
                }
            }
            RipEvent::Finished => break,
        }
    }
    drop_partial(&mut encoder, &mut part_path, &mut open);
    let stopped = stop.load(Ordering::Acquire);
    let report = if stopped && results.is_empty() {
        None
    } else {
        write_report(job, &results)
    };
    (
        stopped,
        if stopped { String::new() } else { trouble },
        report,
    )
}

/// The reading side for a [`CdPcmSource`]: copies sector ranges, in the order given, with a checksum for the
/// report. This is what a CD image (or a drive the engine reads as a flat byte range) needs.
pub struct PcmRipSource {
    source: Box<dyn CdPcmSource>,
    /// Track number, first sector, end sector (exclusive), relative to the start of the source.
    tracks: Vec<(u32, u64, u64)>,
    next_track: usize,
    state: PcmState,
    pending: std::collections::VecDeque<RipEvent>,
}

enum PcmState {
    Idle,
    Reading {
        number: u32,
        at: u64,
        end: u64,
        total: u64,
        crc: u32,
        last_percent: u32,
    },
    Report {
        number: u32,
        crc: u32,
    },
    Done,
}

impl PcmRipSource {
    pub fn new(source: Box<dyn CdPcmSource>, tracks: Vec<(u32, u64, u64)>) -> Self {
        PcmRipSource {
            source,
            tracks,
            next_track: 0,
            state: PcmState::Idle,
            pending: Default::default(),
        }
    }
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    crc = !crc;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

impl RipSource for PcmRipSource {
    fn next_event(&mut self, stop: &AtomicBool) -> Option<RipEvent> {
        if let Some(ev) = self.pending.pop_front() {
            return Some(ev);
        }
        loop {
            match &mut self.state {
                PcmState::Idle => {
                    let Some(&(number, start, end)) = self.tracks.get(self.next_track) else {
                        self.state = PcmState::Done;
                        return Some(RipEvent::Finished);
                    };
                    self.next_track += 1;
                    let (at, end) = (
                        start * SECTOR_BYTES,
                        (end * SECTOR_BYTES).min(self.source.size()),
                    );
                    self.state = PcmState::Reading {
                        number,
                        at,
                        end,
                        total: end.saturating_sub(at).max(1),
                        crc: 0,
                        last_percent: 0,
                    };
                    return Some(RipEvent::Track(number));
                }
                PcmState::Reading {
                    number,
                    at,
                    end,
                    total,
                    crc,
                    last_percent,
                } => {
                    if stop.load(Ordering::Acquire) {
                        return Some(RipEvent::Error {
                            number: *number,
                            code: "cancelled".into(),
                            message: String::new(),
                        });
                    }
                    if *at >= *end {
                        let (n, c) = (*number, *crc);
                        self.state = PcmState::Report { number: n, crc: c };
                        continue;
                    }
                    let mut buf = vec![0u8; ((*end - *at) as usize).min(64 * 1024)];
                    match self.source.read_at(*at, &mut buf) {
                        Ok(0) | Err(_) => {
                            let n = *number;
                            self.state = PcmState::Idle;
                            return Some(RipEvent::Error {
                                number: n,
                                code: "unreadable".into(),
                                message: tr("This track couldn't be read.").into(),
                            });
                        }
                        Ok(got) => {
                            buf.truncate(got);
                            *at += got as u64;
                            *crc = crc32_update(*crc, &buf);
                            let percent = (100 - (*end - *at) * 100 / *total) as u32;
                            if percent != *last_percent {
                                *last_percent = percent;
                                self.pending.push_back(RipEvent::Progress {
                                    number: *number,
                                    percent,
                                });
                            }
                            return Some(RipEvent::Pcm(buf));
                        }
                    }
                }
                PcmState::Report { number, crc } => {
                    let ev = RipEvent::Done {
                        crc: format!("{crc:08X}"),
                        verified: true,
                        retries: 0,
                        unreadable: 0,
                        quality: tr("Copied exactly").into(),
                    };
                    let _ = number;
                    self.state = PcmState::Idle;
                    return Some(ev);
                }
                PcmState::Done => return None,
            }
        }
    }
}
