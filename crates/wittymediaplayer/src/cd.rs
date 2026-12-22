//! The audio CD screen (port of the old CD page): its SDUI page, playing tracks, copying the ticked ones, the name
//! dialogs, looking names up, and making an image.
//!
//! The page is the engine's `cd` page, made from [`Player::cd_page_state`]; a press on it arrives as a
//! [`crate::pages::Command::Cd`] and is carried out by [`Player::cd_command`]. Tracks play through the player's
//! `MediaSource::Cd`; copying runs `wmp_media::CdRipper` on a thread of its own, reading the disc with the engine's
//! `rip_track`; lookups and covers are the updater program's, run as child processes; an image is the engine's
//! `run_cd_image_with` on a worker thread. Nothing here polls: the threads post to the inbox and wake the window.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use wmp_core::say;
use wmp_core::words::{tr, tr_any};

use serde_json::{Value, json};
use witty_paint::Pictures;
use witty_scene::{Action, NodeId, Role, Scene};
use witty_text::Text;
use wmp_core::cd::{
    CdInfo, CdSheet, NowPlaying, RipJob as NamedJob, now_playing, say, within_track,
};
use wmp_core::keys::Focus;
use wmp_core::menus::{ControlBarModel, ControlId};
use wmp_core::rip::{RipOptions, rip_format, rip_formats, rip_relative_path};
use wmp_core::settings::Settings;
use wmp_core::trouble::Trouble;
use wmp_engine::cd::{self as disc_cd, ripsum};
use wmp_engine::pages::{self, CD, CDTrack};
use wmp_media::{
    CdPcmSource, CdRipper, RipEvent, RipJob, RipNotice, RipSource, RipTrackJob, TrackTags,
};

use crate::app::{Player, Screen};
use crate::chrome::{self, BarView, Ui};
use crate::iconpic;
use crate::sheets::{Dialog, TextFor};
use crate::work::{Done, Lines, run_updater_until};

/// How long the updater gets to look a disc up.
const LOOKUP_LIMIT: Duration = Duration::from_secs(60);

/// What the screen knows of one track beyond the sheet's name and tick: how its copy is going.
#[derive(Clone, Debug, Default)]
pub struct Row {
    /// 0 to 100 while it copies.
    pub percent: Option<i64>,
    pub result: String,
}

/// The open audio CD.
pub struct CdScreen {
    pub sheet: CdSheet,
    pub opts: RipOptions,
    pub rows: Vec<Row>,
    /// The track the screen is on.
    pub current: usize,
    /// A stream of the disc is open in the player (playing or paused).
    pub streaming: bool,
    /// A seek the display waits for, and how many ticks it has waited.
    seek_target: Option<(f64, u32)>,
    pub status: String,
    pub lookup_note: String,
    /// A report of the last copy was written.
    pub report: bool,
    pub overall: i64,
    pub show_overall: bool,
    ripper: CdRipper,
    /// A copy was started and its last word hasn't reached the screen yet. The ripper's thread can be done
    /// before that: the screen stays busy until it has shown how the copy ended.
    copying: bool,
    rip_total: usize,
    rip_done: usize,
    results: Vec<wmp_media::RipResult>,
    /// An image is being made; setting this stops it.
    image: Option<Arc<AtomicBool>>,
    pub looking: bool,
    /// The cover a lookup found, for the copies' tags.
    pub cover: Vec<u8>,
    /// The cover's name among the window's pictures, once it has been made into one.
    pub cover_url: Option<String>,
    /// The readout counts down what is left of the track.
    pub left: bool,
    /// The visuals show on the screen, under the page.
    pub visuals: bool,
    /// Set when the disc closes: ends its lookups and cover fetches.
    asking: Arc<AtomicBool>,
    /// Set by the stream when the disc is taken out of its drive.
    gone: Arc<AtomicBool>,
    /// Which CD this is, so a late answer for an earlier one is ignored.
    pub generation: u64,
}

impl CdScreen {
    pub fn busy(&self) -> bool {
        self.copying || self.ripper.running() || self.image.is_some()
    }

    /// The drive is reading for a copy or an image, so it can't also play.
    fn drive_in_use(&self) -> bool {
        drive_in_use(self.busy(), self.sheet.info.drive)
    }

    fn row_of(&self, number: i32) -> Option<usize> {
        self.sheet
            .info
            .tracks
            .iter()
            .position(|t| t.number == number)
    }

    fn mark(&mut self, number: u32, percent: i64, words: &str) {
        if let Some(row) = self
            .row_of(number as i32)
            .and_then(|i| self.rows.get_mut(i))
        {
            row.percent = Some(percent);
            row.result = words.to_string();
        }
    }
}

/// Where a copy goes unless the viewer chose: the Music folder, when there is one.
/// How copies of CDs are made, as the settings have it.
pub(crate) fn copies(settings: &Settings) -> RipOptions {
    RipOptions::from_settings(&settings.cd, &music_folder())
}

fn music_folder() -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    home.map(|h| Path::new(&h).join("Music"))
        .filter(|m| m.is_dir())
        .map(|m| m.display().to_string())
        .unwrap_or_default()
}

fn sentence(e: &disc_cd::CdError) -> String {
    let s = e.to_string();
    let mut chars = s.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().collect::<String>() + chars.as_str() + ".")
        .unwrap_or_default()
}

// ---------------------------------------------------------------- reading the disc for the player and the copier

/// The disc's audio as the player's decoder reads it.
struct DiscPcm {
    src: Box<dyn disc_cd::CdSource>,
    layout: disc_cd::Layout,
    size: u64,
    /// Set when the disc is taken out of its drive while it plays.
    gone: Arc<AtomicBool>,
}

/// The offset of the first sample, after the WAV header the engine's stream form starts with.
const HEADER: i64 = 44;

impl CdPcmSource for DiscPcm {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&mut self, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
        if pos >= self.size {
            return Ok(0);
        }
        disc_cd::read_stream(self.src.as_mut(), self.layout, buf, pos as i64 + HEADER).map_err(
            |e| {
                if e == disc_cd::CdError::DiscGone {
                    self.gone.store(true, Ordering::Release);
                }
                io::Error::other(sentence(&e))
            },
        )
    }
}

/// Opens the disc for playing: what `MediaSource::Cd` calls on the player's thread.
fn pcm_opener(path: String, gone: Arc<AtomicBool>) -> wmp_media::player::CdOpener {
    Box::new(move || {
        let src = disc_cd::open(&path).map_err(|e| sentence(&e))?;
        let layout = disc_cd::stream_layout(src.info());
        let size = (layout.last - layout.first).max(0) as u64 * disc_cd::SECTOR_BYTES as u64;
        Ok(Box::new(DiscPcm {
            src,
            layout,
            size,
            gone,
        }) as Box<dyn CdPcmSource>)
    })
}

/// Asks what is known of other people's copies of a disc, given how its table of contents reads to them.
pub type AskCopies = Box<dyn FnOnce(&ripsum::RipToc) -> Result<ripsum::Known, String> + Send>;

/// Asks through the updater program. Only the table of contents leaves the computer; the checksums that come back are
/// compared here.
fn ask_copies(updater: std::path::PathBuf, stop: Arc<AtomicBool>) -> AskCopies {
    Box::new(move |toc| {
        let args = [
            "--cd-copies".to_string(),
            toc.accurate_rip_path(),
            toc.ctdb_path(),
        ];
        let answer = run_updater_until(&updater, &args, LOOKUP_LIMIT, &stop)?;
        known_from(toc, &answer)
    })
}

/// The updater's answer, read.
pub(crate) fn known_from(toc: &ripsum::RipToc, answer: &Value) -> Result<ripsum::Known, String> {
    ripsum::look_up(toc, &mut |host, _| {
        let at = ripsum::VERIFY_HOSTS.iter().position(|h| *h == host);
        let Some(one) = at.and_then(|i| answer["answers"].get(i)) else {
            return Err(tr("The updater program's answer couldn't be read.").into());
        };
        match (one["body"].as_str(), one["error"].as_str()) {
            (Some(b), _) => from_base64(b)
                .map(Some)
                .ok_or_else(|| tr("The updater program's answer couldn't be read.").into()),
            (None, Some(why)) => Err(why.to_string()),
            (None, None) => Ok(None),
        }
    })
}

/// Comparing a copy with other people's: the databases are asked while the first track is read.
struct Compare {
    toc: ripsum::RipToc,
    asking: Option<std::thread::JoinHandle<Result<ripsum::Known, String>>>,
    known: Option<Result<ripsum::Known, String>>,
}

impl Compare {
    fn start(toc: ripsum::RipToc, ask: AskCopies) -> Compare {
        let theirs = toc.clone();
        Compare {
            toc,
            asking: Some(std::thread::spawn(move || ask(&theirs))),
            known: None,
        }
    }

    /// Works out a track's checksums as it is read. Sound hidden before track 1 has none: the databases leave it out.
    fn summer(&self, number: i32) -> Option<ripsum::TrackSummer> {
        let spans = self.toc.spans();
        let span = spans.iter().find(|s| s.number == i64::from(number))?;
        Some(ripsum::TrackSummer::new(*span))
    }

    /// What there is to say of a track that has been read.
    fn verdict(&mut self, sums: Option<ripsum::TrackSums>) -> RipEvent {
        if let Some(asking) = self.asking.take() {
            let gone = |_| Err(tr("The databases couldn't be asked.").to_string());
            self.known = Some(asking.join().unwrap_or_else(gone));
        }
        let (same, words) = match (&self.known, sums) {
            (Some(Ok(known)), Some(s)) => {
                let v = known.compare(&self.toc, &[s]);
                v.tracks.first().map_or_else(
                    || (None, tr("Neither database knows this track.").into()),
                    |t| (t.matches(), t.text()),
                )
            }
            (Some(Err(why)), _) => (None, say!("Not compared. {why}", why)),
            _ => (
                None,
                tr("Not compared: the databases leave this out.").into(),
            ),
        };
        RipEvent::Copies { same, words }
    }
}

/// The tracks of a copy, read by the engine on a thread of its own and handed to the ripper one event at a time.
pub struct EngineRip {
    events: mpsc::Receiver<RipEvent>,
    cancel: Arc<AtomicBool>,
}

impl EngineRip {
    /// Copies the tracks of the disc at `path`. With `ask`, each is compared with other people's copies.
    pub fn start(
        path: String,
        numbers: Vec<i32>,
        secure: bool,
        offset: i32,
        ask: impl FnOnce(Arc<AtomicBool>) -> Option<AskCopies>,
    ) -> EngineRip {
        let (tx, events) = mpsc::sync_channel(16);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let ask = ask(cancel.clone());
        std::thread::spawn(move || {
            Self::read(
                &path,
                &numbers,
                disc_cd::Options { secure, offset },
                ask,
                &stop,
                &tx,
            )
        });
        EngineRip { events, cancel }
    }

    /// Copies the tracks of a source a test made, as `start` does for a disc it opens.
    #[allow(dead_code)]
    pub fn start_source(
        src: Box<dyn disc_cd::CdSource>,
        numbers: Vec<i32>,
        secure: bool,
        offset: i32,
        ask: Option<AskCopies>,
    ) -> EngineRip {
        let (tx, events) = mpsc::sync_channel(16);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::spawn(move || {
            Self::read_from(
                src,
                &numbers,
                disc_cd::Options { secure, offset },
                ask,
                &stop,
                &tx,
            )
        });
        EngineRip { events, cancel }
    }

    fn read(
        path: &str,
        numbers: &[i32],
        opt: disc_cd::Options,
        ask: Option<AskCopies>,
        cancel: &AtomicBool,
        tx: &mpsc::SyncSender<RipEvent>,
    ) {
        match disc_cd::open(path) {
            Ok(src) => Self::read_from(src, numbers, opt, ask, cancel, tx),
            Err(e) => {
                let _ = tx.send(RipEvent::Error {
                    number: 0,
                    code: "failed".into(),
                    message: sentence(&e),
                });
            }
        }
    }

    fn read_from(
        mut src: Box<dyn disc_cd::CdSource>,
        numbers: &[i32],
        opt: disc_cd::Options,
        ask: Option<AskCopies>,
        cancel: &AtomicBool,
        tx: &mpsc::SyncSender<RipEvent>,
    ) {
        let mut compare = ask
            .zip(src.rip_toc())
            .map(|(ask, toc)| Compare::start(toc, ask));
        let fail = |number: i32, code: &str, message: String| {
            let _ = tx.send(RipEvent::Error {
                number: number as u32,
                code: code.into(),
                message,
            });
        };
        let info = src.info().clone();
        for &n in numbers {
            let Some(t) = info.audio_track(n) else {
                return fail(n, "failed", say!("This disc has no audio track {n}.", n));
            };
            if tx.send(RipEvent::Track(n as u32)).is_err() {
                return;
            }
            match disc_cd::edges(src.as_mut(), &t, opt.offset, cancel) {
                Ok((before, after)) => {
                    if tx.send(RipEvent::Edges { before, after }).is_err() {
                        return;
                    }
                }
                Err(disc_cd::CdError::Cancelled) => return fail(n, "cancelled", String::new()),
                // Reading the track itself says what is wrong.
                Err(_) => {}
            }
            let mut sums = compare.as_ref().and_then(|c| c.summer(n));
            let mut last = -1i64;
            let mut progress = |done: usize, total: usize| {
                let percent = (done * 100 / total.max(1)) as i64;
                if percent != last {
                    last = percent;
                    let _ = tx.send(RipEvent::Progress {
                        number: n as u32,
                        percent: percent as u32,
                    });
                }
            };
            let mut pcm = |bytes: &[u8]| {
                if let Some(s) = &mut sums {
                    s.feed(bytes);
                }
                tx.send(RipEvent::Pcm(bytes.to_vec()))
                    .map_err(|_| io::Error::other(tr("the copy was given up")))
            };
            match disc_cd::rip_track(src.as_mut(), &t, opt, cancel, Some(&mut progress), &mut pcm) {
                Ok(rep) => {
                    if let Some(c) = &mut compare {
                        let sums = sums.take().and_then(ripsum::TrackSummer::finish);
                        if tx.send(c.verdict(sums)).is_err() {
                            return;
                        }
                    }
                    let quality = rep.quality();
                    let done = RipEvent::Done {
                        crc: rep.crc,
                        verified: rep.verified,
                        retries: rep.retries.max(0) as u32,
                        unreadable: rep.unreadable.max(0) as u32,
                        quality,
                    };
                    if tx.send(done).is_err() {
                        return;
                    }
                }
                // One bad track needn't cost the rest of the disc.
                Err(disc_cd::CdError::NoRead) => {
                    fail(n, "unreadable", sentence(&disc_cd::CdError::NoRead))
                }
                Err(disc_cd::CdError::Cancelled) => return fail(n, "cancelled", String::new()),
                Err(e) => return fail(n, "failed", sentence(&e)),
            }
        }
        let _ = tx.send(RipEvent::Finished);
    }
}

impl RipSource for EngineRip {
    fn next_event(&mut self, stop: &AtomicBool) -> Option<RipEvent> {
        loop {
            if stop.load(Ordering::Acquire) {
                self.cancel.store(true, Ordering::Release);
            }
            match self.events.recv_timeout(Duration::from_millis(100)) {
                Ok(event) => return Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl Drop for EngineRip {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// The copier's job from the sheet's: each track's file is worked out under the chosen folder.
fn media_job(job: &NamedJob, cover: &[u8]) -> RipJob {
    let extension = rip_format(&job.format).map_or("flac", |f| f.extension);
    RipJob {
        tracks: job
            .tracks
            .iter()
            .map(|t| RipTrackJob {
                number: t.number.max(0) as u32,
                path: Path::new(&job.folder).join(rip_relative_path(
                    &job.name_template,
                    &t.names,
                    extension,
                )),
                tags: TrackTags {
                    title: t.tags.title.clone(),
                    artist: t.tags.artist.clone(),
                    album: t.tags.album.clone(),
                    album_artist: t.tags.album_artist.clone(),
                    date: t.tags.date.clone(),
                    isrc: t.tags.isrc.clone(),
                    track: t.tags.track.max(0) as u32,
                    track_total: t.tags.track_total.max(0) as u32,
                    disc: 0,
                    disc_total: 0,
                    cover: cover.to_vec(),
                },
            })
            .collect(),
        format: job.format.clone(),
        quality: job.quality.clone(),
        secure: job.secure,
        offset: job.offset,
        album: job.album.clone(),
    }
}

/// The text of a base64 string as bytes, or `None` when it isn't one.
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0u32);
    for c in text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    Some(out)
}

// ---------------------------------------------------------------- the screen

impl Player {
    /// An audio CD the engine found at `path`; `cd` is its description.
    pub(crate) fn open_cd(&mut self, path: &str, cd: &Value) {
        self.engine.close();
        let mut info = CdInfo::from_json(cd);
        if info.path.is_empty() {
            info.path = path.to_string();
        }
        if info.tracks.is_empty() {
            self.show_trouble(Trouble::NotVideo, path, "");
            return;
        }
        let status = if info.warnings.is_empty() {
            say::tracks(info.listed())
        } else {
            info.warnings.join(" ")
        };
        let label = if info.drive {
            say!(
                "Audio CD in {drive_name}",
                drive_name = drive_name(&info.path)
            )
        } else {
            Path::new(&info.path)
                .file_name()
                .map_or_else(|| info.path.clone(), |n| n.to_string_lossy().into_owned())
        };
        let opts = copies(&self.settings);
        let rows = vec![Row::default(); info.tracks.len()];
        let current = info.first_track();
        self.cd_generation += 1;
        // An image is opened again from the recent list; a drive is in the drive list already.
        if !info.drive {
            self.settings.remember_recent(&info.path);
            self.save();
        }
        self.cd = Some(CdScreen {
            sheet: CdSheet::new(info),
            opts,
            rows,
            current,
            streaming: false,
            seek_target: None,
            status: status.clone(),
            lookup_note: String::new(),
            report: false,
            overall: 0,
            show_overall: false,
            ripper: CdRipper::new(),
            copying: false,
            rip_total: 0,
            rip_done: 0,
            results: Vec::new(),
            image: None,
            looking: false,
            cover: Vec::new(),
            cover_url: None,
            left: false,
            visuals: false,
            asking: Arc::new(AtomicBool::new(false)),
            gone: Arc::new(AtomicBool::new(false)),
            generation: self.cd_generation,
        });
        self.screen = Screen::Cd;
        self.cd_focus = (wmp_core::keys::Focus::Picture, None);
        self.pages.home();
        self.pages.show(pages::PAGE_CD);
        self.set_window_title(&label);
        self.status(&status);
        // Visuals that were on come back, once the notice about flashing has been read.
        if self.settings.cd.visuals_on && self.settings.flashing_notice_seen() {
            self.visuals_start(crate::sheets::Visuals::CdScreen);
        }
    }

    /// A copy or an image is under way, so nothing else may open over it.
    pub(crate) fn cd_busy(&self) -> bool {
        self.cd.as_ref().is_some_and(CdScreen::busy)
    }

    /// Ends the CD screen's work. Everything stops: what plays, a copy (its unfinished file is removed), an image, and a lookup or cover fetch.
    pub(crate) fn cd_close(&mut self) {
        let Some(cd) = self.cd.take() else { return };
        self.pb.stop();
        cd.asking.store(true, Ordering::Release);
        if let Some(stop) = &cd.image {
            // The image's thread removes what it had written.
            stop.store(true, Ordering::Release);
        }
        if self.screen != Screen::Visualizer {
            self.viz_off();
        }
        self.pictures.retain(|u| !u.starts_with("cd:cover:"));
        // The copier stops and waits for its thread as it goes, which removes the unfinished file.
        drop(cd);
    }

    /// Opens the tray of the drive the open disc or CD is in. `false` when nothing open is in a drive.
    pub(crate) fn eject_disc(&mut self) -> bool {
        let path = match (&self.disc, &self.cd) {
            (Some(d), _) if d.drive => d.path.clone(),
            (_, Some(cd)) if cd.sheet.info.drive => cd.sheet.info.path.clone(),
            _ => return false,
        };
        if self.cd_busy() {
            self.status(wmp_core::cd::say::busy_opening());
            return true;
        }
        self.go_home();
        // The tray can take seconds to open.
        let probe = self.engine.drive_probe();
        if !self
            .work
            .spawn("drive-eject", move || Done::Ejected(probe.eject(&path)))
        {
            self.status(tr("The drive couldn't be opened."));
        }
        true
    }

    pub(crate) fn cd_say(&mut self, words: &str) {
        if let Some(cd) = &mut self.cd {
            cd.status = words.to_string();
        }
        self.status(words);
        self.pages.changed();
    }

    /// The page's document is made from this.
    pub(crate) fn cd_page_state(&self) -> Option<CD> {
        let cd = self.cd.as_ref()?;
        let sheet = &cd.sheet;
        let format = rip_format(&cd.opts.format);
        let tracks = sheet
            .info
            .tracks
            .iter()
            .zip(&sheet.rows)
            .zip(&cd.rows)
            .enumerate()
            .map(|(i, ((t, r), row))| CDTrack {
                number: i64::from(t.number),
                title: r.title.clone(),
                artist: t.performer.clone(),
                duration_sec: t.seconds(),
                checked: r.checked,
                percent: row.percent.unwrap_or(0),
                result: row.result.clone(),
                playing: cd.streaming && i == cd.current,
                data: false,
            })
            .collect();
        Some(CD {
            title: sheet.album.clone(),
            artist: sheet.artist.clone(),
            year: sheet.year.clone(),
            tracks,
            format: format
                .as_ref()
                .map(|f| f.name.to_string())
                .unwrap_or_default(),
            formats: rip_formats().iter().map(|f| f.name.to_string()).collect(),
            quality: format
                .as_ref()
                .and_then(|f| f.qualities.iter().find(|q| q.id == cd.opts.quality))
                .map(|q| q.label.to_string())
                .unwrap_or_default(),
            qualities: format
                .as_ref()
                .map(|f| f.qualities.iter().map(|q| q.label.to_string()).collect())
                .unwrap_or_default(),
            folder: cd.opts.folder.clone(),
            template: cd.opts.template.clone(),
            secure: cd.opts.secure && sheet.info.drive,
            offset: if sheet.info.drive {
                i64::from(cd.opts.offset)
            } else {
                0
            },
            compare: cd.opts.compare,
            busy: cd.busy(),
            percent: if cd.show_overall { cd.overall } else { 0 },
            status: cd.status.clone(),
            lookup: cd.lookup_note.clone(),
            report: if cd.report {
                tr("A report of this copy is in the folder.").into()
            } else {
                String::new()
            },
            image_dir: self.settings.image_dir.clone(),
            drive: sheet.info.drive,
            can_look_up: !cd.looking && !sheet.info.disc_id.is_empty() && !cd.busy(),
        })
    }

    /// What a press on the CD page asks for.
    pub(crate) fn cd_command(&mut self, op: &str, item: &str, params: &Value) {
        // These three are on the settings page too, with no disc open.
        match op {
            "app.cd.folder" => return self.cd_choose_folder(),
            "app.cd.offset" => {
                let value = self.cd_options().offset.to_string();
                return self.ask_text(
                    tr("Drive offset").into(),
                    tr("Samples (most drives: 0)").into(),
                    value,
                    TextFor::Offset,
                );
            }
            "app.cd.template" => {
                let value = self.cd_options().template;
                return self.ask_text(tr("How files are named").into(), tr("You can use {albumartist} {artist} {album} {title} {track} {tracks} {disc} {year}. A slash makes a folder.").into(), value, TextFor::Template);
            }
            _ => {}
        }
        let Some(cd) = &mut self.cd else { return };
        let row = item.parse::<i32>().ok().and_then(|n| cd.row_of(n));
        match op {
            "app.cd.toggle" => {
                if let Some(r) = row {
                    cd.sheet.toggle(r);
                }
            }
            "app.cd.all" | "app.cd.none" => cd.sheet.all(op == "app.cd.all"),
            "app.cd.play" => {
                if let Some(r) = row {
                    self.cd_play_track(r);
                }
            }
            "app.cd.rename" => {
                if let Some(r) = row {
                    let (number, title) = (
                        cd.sheet.info.tracks[r].number,
                        cd.sheet.rows[r].title.clone(),
                    );
                    self.ask_text(
                        say!("Name of track {number}", number),
                        tr("Name").into(),
                        title,
                        TextFor::Track(number),
                    );
                }
            }
            "app.cd.album" => {
                let (field, title, label, value) = match item {
                    "artist" => (
                        "artist",
                        tr("Change the artist"),
                        tr("Artist"),
                        cd.sheet.artist.clone(),
                    ),
                    "year" => (
                        "year",
                        tr("Change the year"),
                        tr("Year"),
                        cd.sheet.year.clone(),
                    ),
                    _ => (
                        "album",
                        tr("Change the album's name"),
                        tr("Album"),
                        cd.sheet.album.clone(),
                    ),
                };
                self.ask_text(title.into(), label.into(), value, TextFor::Field(field));
            }
            "app.cd.lookup" => self.cd_lookup(),
            "app.cd.copy" => self.cd_copy(),
            "app.cd.stop" => self.cd_stop_copy(),
            "app.cd.image" => self.cd_choose_image(),
            "app.cd.format" => {
                cd.opts.select_format_named(item);
                self.cd_save_options();
            }
            "app.cd.quality" => {
                cd.opts.select_quality_labelled(item);
                self.cd_save_options();
            }
            "app.cd.secure" => {
                cd.opts.secure = params.get("on").and_then(Value::as_bool).unwrap_or(false);
                self.cd_save_options();
            }
            "app.cd.compare" => {
                cd.opts.compare = params.get("on").and_then(Value::as_bool).unwrap_or(false);
                self.cd_save_options();
            }
            other => log::debug!("the CD screen has nothing for {other}"),
        }
        self.pages.changed();
    }

    /// What a name dialog was given.
    pub(crate) fn cd_text(&mut self, what: TextFor, text: &str) -> Result<(), String> {
        let text = text.trim();
        match what {
            TextFor::Template => {
                if !text.is_empty() {
                    self.cd_options_change(|o| o.template = text.to_string());
                }
                return Ok(());
            }
            TextFor::Offset => {
                return match text.parse::<i32>() {
                    Ok(n) if (-5000..=5000).contains(&n) => {
                        self.cd_options_change(|o| o.offset = n);
                        Ok(())
                    }
                    _ => Err(tr("Type a whole number between -5000 and 5000.").into()),
                };
            }
            TextFor::Track(_) | TextFor::Field(_) => {}
        }
        let Some(cd) = &mut self.cd else {
            return Ok(());
        };
        match what {
            TextFor::Track(number) => {
                if let (false, Some(r)) = (text.is_empty(), cd.row_of(number)) {
                    cd.sheet.rows[r].title = text.to_string();
                }
            }
            TextFor::Field(field) => match field {
                "artist" => cd.sheet.artist = text.to_string(),
                "year" => cd.sheet.year = text.to_string(),
                _ => cd.sheet.album = text.to_string(),
            },
            TextFor::Template | TextFor::Offset => {}
        }
        self.pages.changed();
        Ok(())
    }

    /// How copies are made: the open disc's choices, else the kept ones.
    fn cd_options(&self) -> RipOptions {
        self.cd
            .as_ref()
            .map_or_else(|| copies(&self.settings), |cd| cd.opts.clone())
    }

    /// Changes how copies are made and keeps it, with a disc open or without.
    fn cd_options_change(&mut self, change: impl FnOnce(&mut RipOptions)) {
        let mut opts = self.cd_options();
        change(&mut opts);
        opts.save_to(&mut self.settings.cd);
        if let Some(cd) = &mut self.cd {
            cd.opts = opts;
        }
        self.save();
        self.pages.changed();
    }

    /// The settings page changed them: the open disc takes them too. A copy that runs goes on as it began.
    pub(crate) fn cd_options_again(&mut self) {
        let opts = copies(&self.settings);
        if let Some(cd) = &mut self.cd {
            cd.opts = opts;
        }
    }

    fn cd_save_options(&mut self) {
        if let Some(cd) = &self.cd {
            cd.opts.save_to(&mut self.settings.cd);
            self.save();
        }
        self.pages.changed();
    }

    /// Sets how a copy is made, all at once (a test's way in; the page does it a choice at a time).
    #[allow(dead_code)]
    pub fn cd_set_options(
        &mut self,
        format: &str,
        quality: &str,
        folder: &str,
        template: &str,
        secure: bool,
        offset: i32,
    ) {
        if let Some(cd) = &mut self.cd {
            cd.opts
                .set(format, quality, folder, template, secure, offset);
        }
        self.pages.changed();
    }

    /// Ticks exactly these tracks (a test's way in).
    #[allow(dead_code)]
    pub fn cd_set_checked(&mut self, numbers: &[i32]) {
        if let Some(cd) = &mut self.cd {
            cd.sheet.set_checked(numbers);
        }
        self.pages.changed();
    }

    #[allow(dead_code)]
    pub fn cd_checked(&self) -> Vec<i32> {
        self.cd
            .as_ref()
            .map(|c| c.sheet.checked_tracks())
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn cd_info(&self) -> Option<&CdInfo> {
        self.cd.as_ref().map(|c| &c.sheet.info)
    }

    #[allow(dead_code)]
    pub fn cd_sheet(&self) -> Option<&CdSheet> {
        self.cd.as_ref().map(|c| &c.sheet)
    }

    #[allow(dead_code)]
    pub fn cd_status(&self) -> &str {
        self.cd.as_ref().map_or("", |c| c.status.as_str())
    }

    #[allow(dead_code)]
    pub fn cd_current(&self) -> Option<usize> {
        self.cd.as_ref().map(|c| c.current)
    }

    #[allow(dead_code)]
    pub fn cd_is_playing(&self) -> bool {
        self.cd.as_ref().is_some_and(|c| c.streaming) && self.pb.playing()
    }

    // ---------------------------------------------------------------- the now-playing strip and the bar

    pub(crate) fn cd_bar_model(&self) -> Option<ControlBarModel> {
        self.cd_bar().map(|b| b.bar)
    }

    fn cd_bar(&self) -> Option<CdBar> {
        let cd = self.cd.as_ref()?;
        let index = cd.current;
        let open = cd.streaming && self.pb.has_media;
        let length = cd.sheet.info.tracks.get(index).map_or(0.0, |t| t.seconds());
        let within = if open {
            within_track(&cd.sheet.info, index, self.pb.position())
        } else {
            0.0
        };
        let mut bar = ControlBarModel::new();
        bar.set_cd_mode(true);
        bar.set_has_media(open);
        bar.set_seekable(open);
        bar.set_playing(open && self.pb.playing());
        bar.set_position(within, length);
        bar.set_volume(self.pb.volume, self.pb.muted);
        bar.set_visualizer(self.screen == Screen::Visualizer || self.cd_visuals_on());
        Some(CdBar {
            now: now_playing(&cd.sheet, index, within, cd.left),
            bar,
            within,
            length,
            cover: cd.cover_url.clone(),
        })
    }

    /// How much of the window's foot the CD screen keeps under its page: the bar, the strip, and its visuals.
    pub(crate) fn cd_foot(&self) -> f32 {
        let visuals = if self.cd_visuals_on() {
            chrome::VISUALS_H
        } else {
            0.0
        };
        (chrome::CONTROLS_H + chrome::NOW_H + visuals) * self.bar_zoom()
    }

    /// The strip and the control bar under the CD's page.
    pub(crate) fn cd_chrome(&mut self, scene: &mut Scene, text: &mut Text) {
        let Some(b) = self.cd_bar() else { return };
        let theme = self.cd_theme();
        let finish = self.look.finish();
        let mut ui = Ui {
            theme: &theme,
            finish: &finish,
            text,
            rtl: self.rtl,
            zoom: self.bar_zoom(),
        };
        let around = chrome::Zoom::begin(scene, ui.zoom);
        if self.cd_visuals_on() {
            let style = self
                .viz
                .as_ref()
                .map_or_else(String::new, |v| v.controls().current_name().to_string());
            chrome::cd_visuals(&ui, scene, &style, self.viz_paints());
        }
        let look = wmp_core::cd::look_name(self.settings.cd.classic);
        chrome::now_playing(&mut ui, scene, &b.now, b.cover.as_deref(), look);
        let pictures = &mut self.pictures;
        let view = BarView {
            model: &b.bar,
            position: b.within,
            duration: b.length,
            volume: self.pb.volume,
            muted: self.pb.muted,
            seek_name: tr(say::SEEK),
        };
        chrome::control_bar(&mut ui, scene, &view, &mut |icon, colour| {
            iconpic::ensure(pictures, icon, 48, colour)
        });
        around.end(scene);
    }

    /// A press on the bar under the CD's page.
    pub(crate) fn cd_control(&mut self, id: ControlId) {
        match id {
            ControlId::PlayPause => self.cd_toggle_play(),
            ControlId::Stop => self.cd_stop_playing(),
            ControlId::Previous => self.cd_previous(),
            ControlId::Next => self.cd_next(),
            ControlId::Mute => self.toggle_mute(),
            ControlId::Visualizer => self.toggle_visualizer(),
            other => log::debug!("the CD screen's bar has no {other:?}"),
        }
        self.pages.changed();
    }

    /// The seek bar: a place in the track the screen is on, never another.
    pub(crate) fn cd_seek_in_track(&mut self, fraction: f64) {
        let Some(cd) = &mut self.cd else { return };
        if !cd.streaming || !self.pb.has_media {
            return;
        }
        let Some(t) = cd.sheet.info.tracks.get(cd.current) else {
            return;
        };
        let at = cd.sheet.info.start_of(cd.current) + t.seconds() * fraction.clamp(0.0, 1.0);
        cd.seek_target = Some((at, 0));
        self.pb.seek(at);
        self.pages.changed();
    }

    /// Where the track is and how long it lasts, as the seek bar shows it.
    pub(crate) fn cd_place(&self) -> Option<(f64, f64)> {
        self.cd_bar().map(|b| (b.within, b.length))
    }

    /// A press on the readout: time gone, or time left.
    pub(crate) fn cd_switch_time(&mut self) {
        if let Some(cd) = &mut self.cd {
            cd.left = !cd.left;
        }
        self.pages.changed();
    }

    // ---------------------------------------------------------------- the look

    /// The CD screen's colours: its classic look's, or the app theme's.
    pub(crate) fn cd_theme(&mut self) -> witty_scene::Theme {
        let theme = self.cd_look().scene.clone();
        self.contrasted(theme)
    }

    /// The look the CD screen wears. The classic one is made once and kept while the theme's finish stays.
    pub(crate) fn cd_look(&mut self) -> &crate::look::Look {
        if !self.settings.cd.classic {
            return &self.look;
        }
        if self
            .classic_look
            .as_ref()
            .is_none_or(|l| l.flat != self.look.flat)
        {
            self.classic_look = Some(self.look.classic());
        }
        self.classic_look.as_ref().unwrap_or(&self.look)
    }

    /// The Look choice: Classic, or the app's theme. It is kept for every disc.
    pub(crate) fn cd_switch_look(&mut self) {
        self.settings.cd.classic = !self.settings.cd.classic;
        self.save();
        self.pages.changed();
    }

    // ---------------------------------------------------------------- visuals

    pub(crate) fn cd_visuals_on(&self) -> bool {
        self.cd.as_ref().is_some_and(|c| c.visuals)
    }

    /// E: the simple visuals on the screen, under the page, then the effects where there is a graphics card for them,
    /// then off again. They are remembered for the next disc.
    pub(crate) fn cd_toggle_visuals(&mut self) {
        if !self.cd_visuals_on() {
            return self.ask_flashing(crate::sheets::Visuals::CdScreen);
        }
        if self.cd_more_effects() {
            return;
        }
        self.cd_simple_again();
        if let Some(cd) = &mut self.cd {
            cd.visuals = false;
        }
        if !self.viz_showing() {
            self.viz_off();
        }
        self.settings.cd.visuals_on = false;
        self.save();
        self.pages.changed();
    }

    /// The visuals have started on the screen.
    pub(crate) fn cd_visuals_shown(&mut self) {
        let Some(cd) = &mut self.cd else { return };
        cd.visuals = true;
        self.settings.cd.visuals_on = true;
        self.save();
        self.pages.changed();
    }

    #[allow(dead_code)]
    pub fn cd_now_playing(&self) -> Option<NowPlaying> {
        self.cd_bar().map(|b| b.now)
    }

    // ---------------------------------------------------------------- playing

    /// Plays a track of the disc: the stream opens at its start, or the open one moves there.
    pub(crate) fn cd_play_track(&mut self, index: usize) {
        let Some(cd) = &mut self.cd else { return };
        if index >= cd.sheet.info.tracks.len() {
            return;
        }
        if cd.drive_in_use() {
            return self.cd_say(tr(say::DRIVE_BUSY));
        }
        cd.current = index;
        let at = cd.sheet.info.start_of(index);
        cd.seek_target = Some((at, 0));
        let (path, words) = (
            cd.sheet.info.path.clone(),
            say!(
                "Track {number}: {title}",
                number = cd.sheet.info.tracks[index].number,
                title = cd.sheet.rows[index].title
            ),
        );
        if cd.streaming && self.pb.has_media {
            self.pb.seek(at);
            self.pb.set_paused(false);
        } else {
            cd.streaming = true;
            let name = self.title.clone();
            self.pb
                .open_cd(pcm_opener(path, cd.gone.clone()), &name, at);
        }
        self.cd_say(&words);
        self.start_tick();
    }

    /// Space and K: plays the track the screen is on, or pauses and resumes.
    pub(crate) fn cd_toggle_play(&mut self) {
        match self.cd.as_ref() {
            Some(cd) if cd.streaming => self.toggle_play(),
            Some(cd) => {
                let at = cd.current;
                self.cd_play_track(at);
            }
            None => {}
        }
    }

    /// S: stops what plays and stays on the screen.
    pub(crate) fn cd_stop_playing(&mut self) {
        let Some(cd) = &mut self.cd else { return };
        if cd.streaming {
            self.pb.stop();
        }
        cd.streaming = false;
        cd.seek_target = None;
        self.tick_at = None;
        self.pages.changed();
    }

    /// P: this track's start when it's well along, else the one before.
    pub(crate) fn cd_previous(&mut self) {
        let Some(cd) = &self.cd else { return };
        let (current, streaming) = (cd.current, cd.streaming);
        if streaming && self.pb.position() - cd.sheet.info.start_of(current) > 3.0 {
            return self.cd_play_track(current);
        }
        let to = current.saturating_sub(1);
        if streaming {
            self.cd_play_track(to);
        } else if let Some(cd) = &mut self.cd {
            cd.current = to;
            self.pages.changed();
        }
    }

    /// N: the next track.
    pub(crate) fn cd_next(&mut self) {
        let Some(cd) = &self.cd else { return };
        let (to, streaming) = (cd.current + 1, cd.streaming);
        if to >= cd.sheet.info.tracks.len() {
            return;
        }
        if streaming {
            self.cd_play_track(to);
        } else if let Some(cd) = &mut self.cd {
            cd.current = to;
            self.pages.changed();
        }
    }

    /// Playing on into the next track, or seeking there, moves the screen with it.
    pub(crate) fn cd_tick(&mut self) -> bool {
        let Some(cd) = &mut self.cd else { return false };
        if !cd.streaming || !self.pb.has_media {
            return false;
        }
        let position = self.pb.position();
        if let Some((target, waited)) = &mut cd.seek_target {
            *waited += 1;
            if (position - *target).abs() < 1.5 || *waited > 25 {
                cd.seek_target = None;
            }
        }
        if cd.seek_target.is_none() && position >= 0.0 {
            let at = (0..cd.sheet.info.tracks.len())
                .rev()
                .find(|i| position + 0.05 >= cd.sheet.info.start_of(*i))
                .unwrap_or(0);
            if at != cd.current {
                cd.current = at;
                self.pages.changed();
                return true;
            }
        }
        false
    }

    /// The disc was taken out of its drive while it played: the screen closes and says so. True when that is what
    /// happened.
    pub(crate) fn cd_disc_gone(&mut self) -> bool {
        if !self
            .cd
            .as_ref()
            .is_some_and(|c| c.streaming && c.gone.load(Ordering::Acquire))
        {
            return false;
        }
        self.cd_stop_playing();
        let path = self
            .cd
            .as_ref()
            .map_or_else(String::new, |c| c.sheet.info.path.clone());
        self.show_trouble(Trouble::TakenOut, &path, "");
        true
    }

    /// Says that the disc was taken out (a test's way in: no drive can be emptied in a test).
    #[allow(dead_code)]
    pub fn cd_take_disc_out(&mut self) {
        if let Some(cd) = &self.cd {
            cd.gone.store(true, Ordering::Release);
        }
    }

    /// The disc played to its end.
    pub(crate) fn cd_ended(&mut self) -> bool {
        if !self.cd.as_ref().is_some_and(|c| c.streaming) {
            return false;
        }
        self.cd_stop_playing();
        self.cd_say(tr(say::END_OF_DISC));
        true
    }

    // ---------------------------------------------------------------- copying

    pub(crate) fn cd_copy(&mut self) {
        let Some(cd) = &mut self.cd else { return };
        if cd.busy() || cd.sheet.info.tracks.is_empty() {
            return;
        }
        let job = cd.sheet.build_job(&cd.opts);
        if job.tracks.is_empty() {
            return self.cd_say(tr(say::TICK_FIRST));
        }
        if job.folder.is_empty() || !Path::new(&job.folder).is_dir() {
            return self.cd_say(tr(say::CHOOSE_FOLDER));
        }
        let drive = cd.sheet.info.drive;
        if drive && cd.streaming {
            self.cd_stop_playing();
        }
        let Some(cd) = &mut self.cd else { return };
        cd.opts.save_to(&mut self.settings.cd);
        cd.results.clear();
        cd.rip_total = job.tracks.len();
        cd.copying = true;
        cd.rip_done = 0;
        cd.overall = 0;
        cd.show_overall = true;
        cd.report = false;
        for (row, sheet_row) in cd.rows.iter_mut().zip(&cd.sheet.rows) {
            row.percent = None;
            row.result = if sheet_row.checked {
                tr("Waiting").into()
            } else {
                String::new()
            };
        }
        let numbers: Vec<i32> = job.tracks.iter().map(|t| t.number).collect();
        let updater = self.updater.clone();
        let compare = job.compare;
        let source = EngineRip::start(
            job.source.clone(),
            numbers,
            job.secure,
            job.offset,
            move |stop| {
                compare.then(|| match updater {
                    Some(u) => ask_copies(u, stop),
                    None => Box::new(|_: &ripsum::RipToc| {
                        Err(tr(crate::updates::MISSING_FOR_NAMES).to_string())
                    }),
                })
            },
        );
        let (work, generation) = (self.work.clone(), cd.generation);
        cd.ripper.start(
            media_job(&job, &cd.cover),
            Box::new(source),
            move |notice| work.post(Done::Rip(generation, notice)),
        );
        let words = say::copying(job.tracks.len());
        self.save();
        self.cd_say(&words);
    }

    pub(crate) fn cd_stop_copy(&mut self) {
        let Some(cd) = &mut self.cd else { return };
        if cd.ripper.running() {
            cd.ripper.stop();
        }
        if let Some(image) = &cd.image {
            image.store(true, Ordering::Release);
        }
        let busy = cd.busy();
        if busy {
            self.cd_say(tr(say::STOPPING));
        }
    }

    /// The ripper's news.
    pub(crate) fn cd_rip_notice(&mut self, notice: RipNotice) {
        let Some(cd) = &mut self.cd else { return };
        match notice {
            RipNotice::TrackStarted(n) => cd.mark(n, 0, tr("Reading…")),
            RipNotice::TrackProgress { number, percent } => {
                cd.mark(number, i64::from(percent), &format!("{percent}%"));
                cd.overall = if cd.rip_total > 0 {
                    (cd.rip_done as i64 * 100 + i64::from(percent)) / cd.rip_total as i64
                } else {
                    0
                };
            }
            RipNotice::TrackFinished(r) => {
                cd.rip_done += 1;
                if let Some(row) = cd.row_of(r.number as i32).and_then(|i| cd.rows.get_mut(i)) {
                    row.percent = None;
                    row.result = if !r.ok {
                        tr("Not copied").into()
                    } else if r.unreadable == 0 {
                        if r.same == Some(true) {
                            tr("Done, same as other copies").into()
                        } else if r.same == Some(false) {
                            tr("Done, unlike other copies").into()
                        } else if r.verified {
                            tr("Done, checked").into()
                        } else {
                            tr("Done").into()
                        }
                    } else {
                        say!("{unreadable} bad sectors", unreadable = r.unreadable)
                    };
                }
                cd.results.push(r);
                cd.overall = if cd.rip_total > 0 {
                    cd.rip_done as i64 * 100 / cd.rip_total as i64
                } else {
                    0
                };
            }
            RipNotice::Finished {
                stopped,
                message,
                report_path,
            } => {
                cd.report = report_path.is_some();
                cd.copying = false;
                cd.show_overall = false;
                let good = cd.results.iter().filter(|r| r.ok).count();
                finish_rows(&mut cd.rows, stopped);
                let words = if stopped {
                    say::stopped(good, cd.rip_total)
                } else if !message.is_empty() {
                    message
                } else {
                    say::copied(good, cd.rip_total, &cd.opts.folder)
                };
                self.cd_say(&words);
            }
        }
        self.pages.changed();
    }

    // ---------------------------------------------------------------- images

    /// Asks where to save the image, then makes it.
    fn cd_choose_image(&mut self) {
        let Some(cd) = &self.cd else { return };
        let name = if cd.sheet.album.trim().is_empty() {
            "CD".to_string()
        } else {
            cd.sheet.album.trim().to_string()
        };
        let dir = if self.settings.image_dir.is_empty() {
            cd.opts.folder.clone()
        } else {
            self.settings.image_dir.clone()
        };
        let suggested = wmp_core::rip::suggested_image_name(&name, "cue");
        if let Some(path) = crate::dialogs::save_cue(&dir, &suggested) {
            if let Some(dir) = path.parent() {
                self.settings.image_dir = dir.display().to_string();
                self.save();
            }
            self.cd_make_image(&path.display().to_string());
        }
    }

    /// Copies the disc to a `.cue` and `.bin`, on a worker thread, and checks the result opens.
    pub fn cd_make_image(&mut self, cue: &str) {
        let Some(cd) = &mut self.cd else { return };
        if cd.busy() || cd.sheet.info.tracks.is_empty() {
            return;
        }
        if cd.sheet.info.drive && cd.streaming {
            self.cd_stop_playing();
        }
        let Some(cd) = &mut self.cd else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        cd.image = Some(cancel.clone());
        cd.overall = 0;
        cd.show_overall = true;
        let (source, cue, secure) = (cd.sheet.info.path.clone(), cue.to_string(), cd.opts.secure);
        let offset = if cd.sheet.info.drive {
            cd.opts.offset
        } else {
            0
        };
        let (work, generation) = (self.work.clone(), cd.generation);
        std::thread::spawn(move || {
            let post = work.clone();
            let mut out = Lines::new(move |line| post.post(Done::CdImage(generation, line)));
            disc_cd::run_cd_image_with(&source, &cue, secure, offset, &cancel, &mut out);
            work.post(Done::CdImage(generation, json!({ "event": "end" })));
        });
        self.cd_say(tr(say::MAKING_IMAGE));
    }

    /// One line of an image's progress.
    pub(crate) fn cd_image_line(&mut self, line: &Value) {
        let Some(cd) = &mut self.cd else { return };
        match line["event"].as_str().unwrap_or_default() {
            "progress" => {
                cd.overall = line["percent"].as_i64().unwrap_or(0);
                self.pages.changed();
            }
            "done" => {
                let path = line["path"].as_str().unwrap_or_default();
                let fine = if line["verified"].as_bool().unwrap_or(false) {
                    tr("It opens and matches the disc.")
                } else {
                    tr("It didn't match the disc when opened, so check it before relying on it.")
                };
                let words = say!("Image made: {path}. {fine}", path, fine);
                self.cd_say(&words);
            }
            "error" => {
                let words = line["message"]
                    .as_str()
                    .map_or_else(|| tr("The image couldn't be made.").to_string(), tr_any)
                    .to_string();
                self.cd_say(&words);
            }
            "end" => {
                cd.image = None;
                cd.show_overall = false;
                self.pages.changed();
            }
            _ => {}
        }
    }

    fn cd_choose_folder(&mut self) {
        if let Some(folder) = crate::dialogs::rip_folder(&self.cd_options().folder) {
            self.cd_set_folder(&folder.display().to_string());
        }
    }

    pub(crate) fn cd_set_folder(&mut self, folder: &str) {
        self.cd_options_change(|o| o.folder = folder.to_string());
    }

    // ---------------------------------------------------------------- names

    /// Asks the updater for what MusicBrainz calls this disc. Only the disc's table of contents leaves the computer.
    pub(crate) fn cd_lookup(&mut self) {
        let Some(cd) = &mut self.cd else { return };
        if cd.looking || cd.sheet.info.disc_id.is_empty() {
            return;
        }
        let Some(updater) = self.updater.clone() else {
            return self.cd_say(tr(crate::updates::MISSING_FOR_NAMES));
        };
        cd.looking = true;
        let info = &cd.sheet.info;
        let args = [
            "--cd-lookup".to_string(),
            info.disc_id.clone(),
            info.toc.clone(),
            info.listed().to_string(),
        ];
        let (work, generation, stop) = (self.work.clone(), cd.generation, cd.asking.clone());
        std::thread::spawn(move || {
            work.post(Done::Lookup(
                generation,
                run_updater_until(&updater, &args, LOOKUP_LIMIT, &stop),
            ))
        });
        self.cd_say(tr(say::LOOKING_UP));
    }

    /// The updater's answer to a lookup.
    pub(crate) fn cd_lookup_answer(&mut self, generation: u64, answer: Result<Value, String>) {
        let Some(cd) = &mut self.cd else { return };
        if cd.generation != generation {
            return;
        }
        cd.looking = false;
        let matches = answer
            .as_ref()
            .ok()
            .and_then(|v| v.get("matches"))
            .and_then(Value::as_array)
            .cloned();
        match matches {
            None => self.cd_say(tr(say::LOOKUP_UNREACHABLE)),
            Some(m) if m.is_empty() => self.cd_say(tr(say::LOOKUP_UNKNOWN)),
            Some(m) if m.len() == 1 => self.cd_apply_match(&m[0]),
            Some(m) => {
                let options = m
                    .iter()
                    .map(|m| {
                        let year: String = m["date"]
                            .as_str()
                            .unwrap_or_default()
                            .chars()
                            .take(4)
                            .collect();
                        let country = m["country"]
                            .as_str()
                            .filter(|c| !c.is_empty())
                            .map(|c| format!(", {c}"))
                            .unwrap_or_default();
                        format!(
                            "{}, {} ({year}{country})",
                            m["artist"].as_str().unwrap_or_default(),
                            m["title"].as_str().unwrap_or_default()
                        )
                    })
                    .collect();
                self.cd_say("");
                self.dialog = Some(Dialog::Release {
                    options,
                    matches: m,
                });
            }
        }
        self.pages.changed();
    }

    /// Names from a lookup land on the sheet; a cover, if there is one, is fetched.
    pub(crate) fn cd_apply_match(&mut self, found: &Value) {
        let Some(cd) = &mut self.cd else { return };
        cd.sheet.apply_match(found);
        cd.lookup_note = tr("Names from MusicBrainz.").into();
        let release = cd.sheet.cover_release.clone();
        let (generation, stop) = (cd.generation, cd.asking.clone());
        if let (Some(release), Some(updater)) = (release, self.updater.clone()) {
            let work = self.work.clone();
            std::thread::spawn(move || {
                let answer = run_updater_until(
                    &updater,
                    &["--cd-cover".to_string(), release],
                    LOOKUP_LIMIT,
                    &stop,
                )
                .and_then(|v| {
                    v["cover"]
                        .as_str()
                        .and_then(from_base64)
                        .ok_or_else(|| tr("There was no cover.").to_string())
                });
                work.post(Done::Cover(generation, answer));
            });
        }
        self.cd_say(tr(say::NAMES_APPLIED));
    }

    pub(crate) fn cd_cover(&mut self, generation: u64, answer: Result<Vec<u8>, String>) {
        let Some(cd) = &mut self.cd else { return };
        // Only a picture is kept: anything else changes nothing.
        if cd.generation == generation
            && let Ok(bytes) = answer
            && let Some(picture) = cover_picture(&bytes)
        {
            let url = format!("cd:cover:{generation}");
            self.pictures.retain(|u| !u.starts_with("cd:cover:"));
            self.pictures.insert(url.clone(), picture);
            cd.cover_url = Some(url);
            cd.cover = bytes;
            cd.lookup_note = tr("Names and cover from MusicBrainz.").into();
            self.pages.changed();
        }
    }

    #[allow(dead_code)]
    pub fn cd_cover_len(&self) -> usize {
        self.cd.as_ref().map_or(0, |c| c.cover.len())
    }

    /// The seek the display waits for, and how many ticks it has waited (a test's way to read it).
    #[allow(dead_code)]
    pub fn cd_seek_held(&self) -> Option<(f64, u32)> {
        self.cd.as_ref().and_then(|c| c.seek_target)
    }

    /// Makes the display wait for a seek to `at` seconds (a test's way in).
    #[allow(dead_code)]
    pub fn cd_hold_seek(&mut self, at: f64) {
        if let Some(cd) = &mut self.cd {
            cd.seek_target = Some((at, 0));
        }
    }

    /// How each copied track went, in order (a test's way to read it).
    #[allow(dead_code)]
    pub fn cd_results(&self) -> &[wmp_media::RipResult] {
        self.cd.as_ref().map_or(&[][..], |c| c.results.as_slice())
    }

    /// Sets the screen up as if a copy of `total` tracks had just started, so the ripper's news can be fed to it by hand.
    #[allow(dead_code)]
    pub fn cd_expect_copy(&mut self, total: usize) {
        if let Some(cd) = &mut self.cd {
            cd.results.clear();
            cd.rip_total = total;
            cd.rip_done = 0;
            cd.overall = 0;
            cd.show_overall = true;
        }
    }
}

/// The cover drawn on the CD screen: a JPEG or a PNG, no larger than it is shown (twice over, for sharp screens).
/// `None` for what isn't a picture, which then changes nothing.
fn cover_picture(bytes: &[u8]) -> Option<Arc<witty_paint::Pixmap>> {
    const SIDE: u32 = 2 * chrome::NOW_H as u32;
    let (w, h, rgba) = if bytes.starts_with(b"\x89PNG") {
        crate::disc::decode_png(bytes)?
    } else {
        wmp_media::picture::jpeg_rgba(bytes, SIDE)?
    };
    Pictures::from_rgba(w, h, &rgba)
}

/// What the CD screen's strip and bar show.
struct CdBar {
    now: NowPlaying,
    bar: ControlBarModel,
    within: f64,
    length: f64,
    cover: Option<String>,
}

/// What a key on the CD screen should take the focused node for: the page (its tracks, and the track's number when it
/// is on one), a slider of the bar, one of its buttons, or something else, where the screen's own keys work.
pub(crate) fn focus_of(scene: &Scene, id: NodeId) -> (Focus, Option<String>) {
    let Some(node) = scene.nodes.iter().find(|n| n.id == id) else {
        return (Focus::Picture, None);
    };
    if node.access.as_ref().is_some_and(|a| a.role == Role::Slider) {
        return (Focus::Slider, None);
    }
    match &node.action {
        // A track's row plays it and its tick box ticks it; F2 renames the track on either.
        Some(Action::Command { op, item, .. }) if op == "app.cd.play" || op == "app.cd.toggle" => {
            (Focus::TrackList, Some(item.clone()))
        }
        Some(Action::Command { op, .. }) if op.starts_with("app.") => (Focus::TrackList, None),
        Some(Action::Navigate(_) | Action::Back | Action::Frame(_)) => (Focus::TrackList, None),
        Some(Action::Command { op, .. }) if op == "control" => (Focus::Button, None),
        Some(Action::App(chrome::APP_CD_LCD | chrome::APP_CD_LOOK)) => (Focus::Button, None),
        _ => (Focus::Picture, None),
    }
}

/// A drive as a person knows it: `D:`, or `sr0` and `disk4` for a device.
fn drive_name(path: &str) -> &str {
    path.trim_start_matches("/dev/")
        .trim_start_matches(r"\\.\")
        .trim_end_matches(['\\', '/'])
}

/// Whether a drive is too busy to play: copying and making an image both read it. An image file can do both.
fn drive_in_use(busy: bool, drive: bool) -> bool {
    busy && drive
}

/// The rows when a copy ends: the one copying, and those still waiting, say it stopped; nothing is left "Waiting".
fn finish_rows(rows: &mut [Row], stopped: bool) {
    for row in rows
        .iter_mut()
        .filter(|r| r.percent.is_some() || r.result == tr("Waiting"))
    {
        row.percent = None;
        row.result = if stopped {
            tr("Stopped").into()
        } else {
            String::new()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0.9 left the tracks still queued saying "Waiting" after a stopped copy.
    #[test]
    fn a_stopped_copy_leaves_nothing_waiting() {
        let row = |percent: Option<i64>, result: &str| Row {
            percent,
            result: result.into(),
        };
        let mut rows = vec![
            row(None, "Done, checked"),
            row(Some(40), "40%"),
            row(None, "Waiting"),
            row(None, ""),
        ];
        finish_rows(&mut rows, true);
        let results: Vec<_> = rows
            .iter()
            .map(|r| (r.percent, r.result.as_str()))
            .collect();
        assert_eq!(
            results,
            [
                (None, "Done, checked"),
                (None, "Stopped"),
                (None, "Stopped"),
                (None, "")
            ]
        );
        let mut rows = vec![row(None, "Waiting")];
        finish_rows(&mut rows, false);
        assert_eq!(rows[0].result, "");
    }

    // 0.9 let a drive play while it made an image of the disc.
    #[test]
    fn a_drive_making_an_image_or_a_copy_doesnt_play() {
        assert!(drive_in_use(true, true));
        assert!(
            !drive_in_use(true, false),
            "an image file plays while it's copied"
        );
        assert!(!drive_in_use(false, true));
    }

    #[test]
    fn base64_is_read() {
        assert_eq!(from_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(
            from_base64("aGVs\nbG8gd29ybGQ"),
            Some(b"hello world".to_vec())
        );
        assert_eq!(from_base64("not*base64"), None);
    }
}
