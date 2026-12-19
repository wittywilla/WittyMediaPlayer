//! The thing that plays: the built-in player (FFmpeg) or, when the viewer chose it, VLC's libraries, behind one set of
//! calls, with the control bar's state, the volume (remembered), the newest picture, and the tracks as the menus want
//! them. Events from the player's threads wait in an inbox until the window's `wake` reads them: a frame only sets a
//! flag, so a film costs the window a redraw and nothing else.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use witty_paint::{Hdr, Pixels, Planes, Primaries, Transfer, Video};
use witty_shell::Waker;
use wmp_core::menus::{ControlBarModel, Track, TrackState};
use wmp_media::vlc::{self, Segment, VlcInput, VlcOptions, VlcPlayback};
use wmp_media::{
    AudioOutput, Event, MediaSource, Music, OpenOptions, Player, SubtitleCue, TimeSegment,
    Timeline, TrackInfo, VideoFrame,
};

/// What the player's threads leave for the window.
#[derive(Default)]
struct Inbox {
    frame: AtomicBool,
    events: Mutex<Vec<Event>>,
}

/// VLC, loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct VlcFound {
    pub version: String,
    /// Set when the chosen folder couldn't be used and VLC was found elsewhere on this computer: why, and where.
    pub fell_back: Option<String>,
}

/// What came since the window last looked.
#[derive(Debug, Default)]
pub struct Heard {
    /// A new picture is waiting.
    pub frame: bool,
    pub events: Vec<Event>,
}

/// What VLC needs to play a disc's stream: it has no clock the disc knows, only bytes.
#[derive(Clone, Debug, Default)]
pub struct DiscStream {
    /// `mpeg` or `mpegts`.
    pub container: String,
    /// The byte place of the sync point playing begins at.
    pub start_offset: u64,
    /// The title's stretches, for turning a byte place into a time.
    pub segments: Vec<Segment>,
    /// The DVD's colour table for its picture subtitles, 0xRRGGBB.
    pub palette: Vec<u32>,
}

pub struct Playback {
    audio: Arc<AudioOutput>,
    ff: Player,
    vlc: Option<VlcPlayback>,
    inbox: Arc<Inbox>,
    waker: Waker,
    /// The current media is played by VLC.
    pub through_vlc: bool,
    /// The stretches of the disc title VLC plays, empty for anything else.
    segments: Vec<Segment>,
    /// Music beside the picture (a slideshow's sound), and the stream it is made of.
    music: Option<(Music, String)>,
    /// Where the media is, and what to call it.
    pub path: Option<String>,
    pub name: String,
    frame: Option<Arc<VideoFrame>>,
    pub bar: ControlBarModel,
    /// 0 to 100, remembered across files.
    pub volume: i32,
    pub muted: bool,
    paused: bool,
    /// The media played to its end.
    pub ended: bool,
    /// Something is open (or opening).
    pub has_media: bool,
    /// The shape a disc says its picture has (4:3 or 16:9), which wins over the decoded picture's own size.
    pub display_aspect: Option<f64>,
}

fn convert(t: &TrackInfo) -> Track {
    Track {
        id: t.index,
        language: t.language.clone(),
        title: t.title.clone(),
        codec: t.codec.clone(),
        purpose: String::new(),
        channels: t.channels,
        external: t.external,
        forced: t.forced,
    }
}

impl Playback {
    pub fn new(audio: Arc<AudioOutput>, waker: Waker, volume: i32, muted: bool) -> Playback {
        let ff = Player::new(audio.clone());
        let inbox = Arc::new(Inbox::default());
        let (sink, wake) = (inbox.clone(), waker.clone());
        ff.set_event_handler(move |event| {
            if event == Event::Frame {
                sink.frame.store(true, Ordering::Release);
            } else if let Ok(mut events) = sink.events.lock() {
                events.push(event);
            }
            wake.wake();
        });
        let mut playback = Playback {
            audio,
            ff,
            vlc: None,
            inbox,
            waker,
            through_vlc: false,
            segments: Vec::new(),
            music: None,
            path: None,
            name: String::new(),
            frame: None,
            bar: ControlBarModel::new(),
            volume,
            muted,
            paused: false,
            ended: false,
            has_media: false,
            display_aspect: None,
        };
        playback.apply_volume();
        playback.bar.set_volume(volume, muted);
        playback
    }

    /// VLC's libraries from a folder (an empty one looks for VLC), or why not.
    /// Loads VLC from the folder the viewer chose, or from where it's installed when none is chosen. A chosen
    /// folder that doesn't hold VLC falls back to looking on this computer, and says so.
    pub fn enable_vlc(&mut self, folder: &str) -> Result<VlcFound, String> {
        let options = VlcOptions { muted: cfg!(test) };
        let look = || {
            wmp_media::vlc::detect_folder().ok_or_else(|| {
                "VLC wasn't found on this computer. Install it from videolan.org, or choose its folder.".to_string()
            })
        };
        let (vlc, fell_back) = if folder.is_empty() {
            (VlcPlayback::load(&look()?, &options)?, None)
        } else {
            match VlcPlayback::load(Path::new(folder), &options) {
                Ok(vlc) => (vlc, None),
                Err(why) => {
                    let not_there =
                        format!("The folder chosen for VLC, {folder}, can't be used: {why}");
                    let found = look().map_err(|more| format!("{not_there} {more}"))?;
                    let vlc = VlcPlayback::load(&found, &options)
                        .map_err(|more| format!("{not_there} {more}"))?;
                    let note = format!(
                        "{not_there} The VLC found at {} is used instead.",
                        found.display()
                    );
                    (vlc, Some(note))
                }
            }
        };
        let (sink, wake) = (self.inbox.clone(), self.waker.clone());
        vlc.set_event_handler(move |event| {
            if event == Event::Frame {
                sink.frame.store(true, Ordering::Release);
            } else if let Ok(mut events) = sink.events.lock() {
                events.push(event);
            }
            wake.wake();
        });
        let version = vlc.version().to_string();
        self.vlc = Some(vlc);
        Ok(VlcFound { version, fell_back })
    }

    pub fn disable_vlc(&mut self) {
        if self.through_vlc {
            self.stop();
        }
        self.vlc = None;
    }

    pub fn vlc_ready(&self) -> bool {
        self.vlc.is_some()
    }

    pub fn audio_output(&self) -> &Arc<AudioOutput> {
        &self.audio
    }

    /// Plays a file. Problems arrive as events, in the player's own words.
    pub fn open_file(&mut self, path: &str, use_vlc: bool) -> Result<(), String> {
        self.stop();
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.path = Some(path.to_string());
        self.name = Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        self.through_vlc = use_vlc && self.vlc.is_some();
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.open(VlcInput::File(path.into()), None)?,
            _ => self.ff.open(wmp_media::MediaSource::File(path.into())),
        }
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(false);
        self.bar.set_playing(true);
        Ok(())
    }

    /// Plays an audio CD's stream, starting `start_sec` in. The built-in player plays it; VLC is never used for a CD.
    pub fn open_cd(&mut self, opener: wmp_media::player::CdOpener, name: &str, start_sec: f64) {
        self.stop();
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.path = None;
        self.name = name.to_string();
        self.through_vlc = false;
        self.ff.open_with(
            MediaSource::Cd(opener),
            OpenOptions {
                start_sec,
                ..OpenOptions::default()
            },
        );
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(false);
        self.bar.set_playing(true);
    }

    /// Plays bytes the engine laid out (a disc's extents), starting `start_sec` in. Through VLC when `vlc` says how
    /// and VLC is loaded (the viewer's choice, as for a file), else the built-in player.
    pub fn open_stream(
        &mut self,
        mut io: Box<dyn wmp_media::ByteSource>,
        name: &str,
        label: &str,
        start_sec: f64,
        disc: DiscStream,
        use_vlc: bool,
    ) {
        self.ff.stop();
        if let Some(vlc) = &self.vlc {
            vlc.stop();
        }
        self.frame = None;
        self.inbox.frame.store(false, Ordering::Release);
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.path = None;
        self.name = label.to_string();
        self.through_vlc = false;
        self.segments.clear();
        let size = io.seek(std::io::SeekFrom::End(0)).unwrap_or(0);
        let _ = io.seek(std::io::SeekFrom::Start(0));
        let through = match (&self.vlc, use_vlc) {
            (Some(player), true) if size > 0 => {
                let start = (disc.start_offset as f64 / size as f64).clamp(0.0, 1.0) as f32;
                match player.open_at(
                    VlcInput::Stream {
                        io,
                        size,
                        container: Some(disc.container.clone()),
                    },
                    None,
                    start,
                ) {
                    Ok(()) => {
                        self.segments = disc.segments;
                        true
                    }
                    Err(why) => {
                        log::warn!("VLC would not play the disc: {why}");
                        return self.vlc_refused_stream();
                    }
                }
            }
            (_, _) => {
                let timeline = Timeline::new(
                    disc.segments
                        .iter()
                        .map(|g| TimeSegment {
                            start_sec: g.start_sec,
                            duration_sec: g.duration_sec,
                            base_pts: g.base_pts,
                        })
                        .collect(),
                );
                let opts = OpenOptions {
                    start_sec,
                    timeline,
                    sub_palette: disc.palette,
                    ..OpenOptions::default()
                };
                self.ff.open_with(
                    MediaSource::Stream {
                        io,
                        name: name.to_string(),
                    },
                    opts,
                );
                false
            }
        };
        self.through_vlc = through;
        self.set_paused(false);
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(true);
        self.bar.set_playing(true);
    }

    /// VLC refused the stream and the reader went with it: the player has nothing, which it says by ending.
    fn vlc_refused_stream(&mut self) {
        self.ended = true;
        self.bar.set_playing(false);
        if let Ok(mut events) = self.inbox.events.lock() {
            events.push(Event::Failed(
                "VLC's libraries couldn't play this part of the disc.".into(),
            ));
        }
        self.waker.wake();
    }

    /// A clip that loops starts over.
    pub fn restart_clip(&mut self) {
        self.ended = false;
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.restart(),
            _ => self.ff.restart(),
        }
        self.set_paused(false);
    }

    /// Nothing plays, but a disc is still open (a menu with no clip behind it).
    pub fn stop_clip(&mut self) {
        self.ff.stop();
        if let Some(vlc) = &self.vlc {
            vlc.stop();
        }
        self.through_vlc = false;
        self.segments.clear();
        self.frame = None;
        self.inbox.frame.store(false, Ordering::Release);
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.bar.set_playing(false);
    }

    /// Plays a second, hidden stream mixed into the output: a still's or slideshow's music. The same `token` is the
    /// same stream, which goes on playing.
    pub fn play_music(
        &mut self,
        io: Box<dyn wmp_media::ByteSource>,
        name: &str,
        token: &str,
        looping: bool,
    ) {
        if self.music.as_ref().is_some_and(|(_, t)| t == token) {
            return;
        }
        self.stop_music();
        let music = Music::play(
            self.audio.clone(),
            MediaSource::Stream {
                io,
                name: name.to_string(),
            },
            looping,
        );
        self.music = Some((music, token.to_string()));
    }

    pub fn stop_music(&mut self) {
        if let Some((music, _)) = self.music.take() {
            music.stop();
        }
    }

    #[cfg(test)]
    pub fn has_music(&self) -> bool {
        self.music.is_some()
    }

    pub fn stop(&mut self) {
        self.stop_music();
        self.display_aspect = None;
        self.ff.stop();
        if let Some(vlc) = &self.vlc {
            vlc.stop();
        }
        self.frame = None;
        self.inbox.frame.store(false, Ordering::Release);
        if let Ok(mut events) = self.inbox.events.lock() {
            events.clear();
        }
        self.has_media = false;
        self.ended = false;
        self.paused = false;
        self.path = None;
        self.name.clear();
        self.through_vlc = false;
        self.segments.clear();
        self.bar.set_has_media(false);
        self.bar.set_playing(false);
        self.bar.set_has_tracks(false, false);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.set_paused(paused),
            _ => self.ff.set_paused(paused),
        }
        self.bar.set_playing(!paused && !self.ended);
    }

    /// Play or pause. After the end, play starts again from the beginning.
    pub fn toggle_pause(&mut self) -> &'static str {
        if self.ended {
            self.ended = false;
            if self.through_vlc {
                self.seek(0.0);
            } else {
                self.ff.restart();
            }
            self.set_paused(false);
            return wmp_core::menus::say::PLAYING;
        }
        self.set_paused(!self.paused);
        wmp_core::menus::say::paused(self.paused)
    }

    pub fn seek(&self, sec: f64) {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) if !self.segments.is_empty() => {
                vlc.seek_fraction(vlc::fraction_at(&self.segments, sec) as f32)
            }
            (Some(vlc), true) => vlc.seek(sec),
            _ => self.ff.seek(sec),
        }
    }

    pub fn seek_by(&self, delta: f64) {
        self.seek((self.position() + delta).max(0.0));
    }

    /// A place on the seek bar, 0 to 1.
    pub fn seek_fraction(&self, fraction: f64) {
        let d = self.duration();
        if d > 0.0 {
            self.seek(d * fraction.clamp(0.0, 1.0));
        }
    }

    pub fn position(&self) -> f64 {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) if !self.segments.is_empty() => vlc.position_on(&self.segments),
            (Some(vlc), true) => vlc.position(),
            _ => self.ff.position(),
        }
    }

    pub fn duration(&self) -> f64 {
        match (&self.vlc, self.through_vlc) {
            (Some(_), true) if !self.segments.is_empty() => self
                .segments
                .last()
                .map_or(0.0, |g| g.start_sec + g.duration_sec),
            (Some(vlc), true) => vlc.duration(),
            _ => self.ff.duration(),
        }
    }

    pub fn is_audio_only(&self) -> bool {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.is_audio_only(),
            _ => self.ff.is_audio_only(),
        }
    }

    pub fn title(&self) -> String {
        if self.through_vlc {
            String::new()
        } else {
            self.ff.title()
        }
    }

    fn apply_volume(&self) {
        let v = if self.muted {
            0.0
        } else {
            f64::from(self.volume) / 100.0
        };
        // The music is on the output whichever player has the picture.
        self.audio.set_volume(v);
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.set_volume(v),
            _ => self.ff.set_volume(v),
        }
    }

    pub fn set_volume(&mut self, percent: i32) {
        self.volume = percent.clamp(0, 100);
        if self.volume > 0 {
            self.muted = false;
        }
        self.apply_volume();
        self.bar.set_volume(self.volume, self.muted);
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_volume();
        self.bar.set_volume(self.volume, self.muted);
    }

    // ---- tracks

    pub fn audio_tracks(&self) -> Vec<TrackInfo> {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.audio_tracks(),
            _ => self.ff.audio_tracks(),
        }
    }

    pub fn subtitle_tracks(&self) -> Vec<TrackInfo> {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.subtitle_tracks(),
            _ => self.ff.subtitle_tracks(),
        }
    }

    pub fn current_audio(&self) -> i32 {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.current_audio_track(),
            _ => self.ff.current_audio_track(),
        }
    }

    pub fn current_subtitle(&self) -> (i32, bool) {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => (vlc.current_subtitle_track(), false),
            _ => (
                self.ff.current_subtitle_track(),
                self.ff.current_subtitle_external(),
            ),
        }
    }

    pub fn select_audio(&self, id: i32) {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.set_audio_track(id),
            _ => self.ff.set_audio_track(id),
        }
    }

    pub fn select_subtitle(&self, id: i32, external: bool) {
        match (&self.vlc, self.through_vlc) {
            (Some(vlc), true) => vlc.set_subtitle_track(id),
            _ => self.ff.set_subtitle_track(id, external),
        }
    }

    /// What the track menus and the A and S keys are made from.
    pub fn track_state(&self) -> TrackState {
        let (sub, external) = self.current_subtitle();
        TrackState {
            disc_active: false,
            has_media: self.has_media,
            audio: self.audio_tracks().iter().map(convert).collect(),
            subtitles: self.subtitle_tracks().iter().map(convert).collect(),
            current_audio: self.current_audio(),
            current_subtitle: sub,
            current_subtitle_external: external,
            audio_locked: false,
            subtitle_locked: false,
        }
    }

    /// Subtitles to draw now: the cues of a file's own or sidecar track (VLC draws its own).
    pub fn cues(&self, forced_only: bool) -> Vec<SubtitleCue> {
        if self.through_vlc {
            Vec::new()
        } else {
            self.ff.active_cues(forced_only)
        }
    }

    // ---- what the window reads

    /// Takes what came since last time, and makes the control bar say what the player says.
    pub fn hear(&mut self) -> Heard {
        let frame = self.inbox.frame.swap(false, Ordering::AcqRel);
        let events = self
            .inbox
            .events
            .lock()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default();
        if frame {
            self.frame = match (&self.vlc, self.through_vlc) {
                (Some(vlc), true) => vlc.latest_frame(),
                _ => self.ff.latest_frame(),
            };
        }
        for event in &events {
            if *event == Event::Ended {
                self.ended = true;
                self.bar.set_playing(false);
            }
        }
        Heard { frame, events }
    }

    /// Brings the control bar up to date with the player.
    pub fn sync_bar(&mut self) {
        let tracks = self.track_state();
        let menus = wmp_core::menus::track_menus(&tracks);
        self.bar
            .set_has_tracks(menus.has_audio_choice, menus.has_subtitles);
        self.bar.set_position(self.position(), self.duration());
        self.bar.set_volume(self.volume, self.muted);
    }

    /// The film's newest picture, for the scene.
    pub fn video(&self) -> Option<Video<'_>> {
        self.frame.as_deref().map(as_video)
    }

    /// The picture's shape, width over height, as it is shown: with the samples' own shape for anamorphic video.
    pub fn aspect(&self) -> Option<f64> {
        self.display_aspect.or_else(|| {
            self.frame
                .as_ref()
                .map(|f| f.display_aspect())
                .filter(|a| *a > 0.0)
        })
    }

    /// Whether the media is playing right now (what the position tick is for).
    pub fn playing(&self) -> bool {
        self.has_media && !self.paused && !self.ended
    }
}

/// A decoded picture as the drawing side takes it: the planes or RGBA as they are, with their HDR and range tags.
pub fn as_video(f: &wmp_media::VideoFrame) -> Video<'_> {
    use wmp_media::Pixels as Mine;
    fn planes(p: &wmp_media::Planes) -> Planes<'_> {
        Planes {
            y: &p.y,
            y_stride: p.y_stride,
            uv: &p.uv,
            uv_stride: p.uv_stride,
        }
    }
    Video {
        width: f.width,
        height: f.height,
        pixels: match &f.pixels {
            Mine::Rgba(v) => Pixels::Rgba(v),
            Mine::Nv12(p) => Pixels::Nv12(planes(p)),
            Mine::P010(p) => Pixels::P010(planes(p)),
        },
        hdr: f.hdr.map(|h| Hdr {
            transfer: match h.transfer {
                wmp_media::Transfer::Pq => Transfer::Pq,
                wmp_media::Transfer::Hlg => Transfer::Hlg,
            },
            primaries: match h.primaries {
                wmp_media::Primaries::Bt2020 => Primaries::Bt2020,
            },
            peak_nits: h.peak_nits,
        }),
        full_range: f.full_range,
        serial: f.serial,
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.ff.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use wmp_core::extent_reader::{Extent, ExtentReader};
    use wmp_media::NullSink;

    #[test]
    fn a_frame_is_handed_over_with_its_planes_and_tags() {
        let frame = wmp_media::VideoFrame {
            width: 4,
            height: 2,
            pixels: wmp_media::Pixels::P010(wmp_media::Planes {
                y: vec![1; 16],
                y_stride: 8,
                uv: vec![2; 8],
                uv_stride: 8,
            }),
            hdr: Some(wmp_media::Hdr {
                transfer: wmp_media::Transfer::Hlg,
                primaries: wmp_media::Primaries::Bt2020,
                peak_nits: Some(1000.0),
            }),
            full_range: true,
            serial: 7,
            pts: 0.0,
            sar: (2, 1),
        };
        // Its samples are twice as wide as they are tall: shown at 4:1, not 2:1.
        assert_eq!(frame.display_aspect(), 4.0);
        let v = as_video(&frame);
        let Pixels::P010(p) = v.pixels else {
            panic!("P010 expected")
        };
        assert_eq!(
            (p.y_stride, p.uv_stride, p.y.len(), p.uv.len()),
            (8, 8, 16, 8)
        );
        assert_eq!(
            v.hdr,
            Some(Hdr {
                transfer: Transfer::Hlg,
                primaries: Primaries::Bt2020,
                peak_nits: Some(1000.0)
            })
        );
        assert!(v.full_range && v.is_whole());
        assert_eq!(v.serial, 7);
    }

    fn bars() -> ExtentReader {
        let path = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/bars.ts"
        ));
        let len = std::fs::metadata(&path).unwrap().len();
        let half = len / 2 / 188 * 188;
        // Two extents, then a stretch past the file's end that won't read.
        ExtentReader::new(
            vec![path],
            vec![
                Extent {
                    file: 0,
                    offset: 0,
                    length: half,
                },
                Extent {
                    file: 0,
                    offset: half,
                    length: len - half,
                },
                Extent {
                    file: 0,
                    offset: len + 50_000,
                    length: 40_000,
                },
            ],
        )
    }

    // A chosen folder that doesn't hold VLC says so in words, then looks on this computer: VLC found there is used
    // and the note says where; with none, both reasons are given. It never fails without saying why.
    #[test]
    fn a_wrong_vlc_folder_says_so_and_looks_on_this_computer() {
        let empty = tempfile::tempdir().unwrap();
        let folder = empty.path().display().to_string();
        let mut pb = Playback::new(NullSink::new(), Waker::new(|| {}), 0, true);
        let installed = wmp_media::vlc::detect_folder();
        match pb.enable_vlc(&folder) {
            Ok(found) => {
                let note = found.fell_back.expect("the wrong folder is mentioned");
                assert!(
                    note.contains(&folder) && note.contains("can't be used"),
                    "{note}"
                );
                let at = installed
                    .expect("VLC was found, so it is installed")
                    .display()
                    .to_string();
                assert!(note.contains(&at), "{note}");
                assert!(!found.version.is_empty());
            }
            Err(why) => {
                assert!(
                    installed.is_none(),
                    "VLC is installed but wasn't used: {why}"
                );
                assert!(
                    why.contains(&folder) && why.contains("can't be used"),
                    "{why}"
                );
                assert!(why.contains("wasn't found on this computer"), "{why}");
            }
        }
    }

    // A disc's stream plays through VLC (muted) when VLC is there: the time follows the title's segments, and the
    // bad blocks the reader skips are counted.
    #[test]
    fn disc_stream_plays_through_vlc() {
        let mut pb = Playback::new(NullSink::new(), Waker::new(|| {}), 0, true);
        if pb.enable_vlc("").is_err() {
            println!("skipped: no VLC on this computer");
            return;
        }
        let reader = bars();
        let (size, bad) = (
            wmp_core::extent_reader::ByteSource::size(&reader),
            reader.bad_handle(),
        );
        let segments = vec![Segment {
            bytes: size as i64,
            start_sec: 100.0,
            duration_sec: 3.0,
            base_pts: -1,
        }];
        pb.open_stream(
            Box::new(reader),
            "title.m2ts",
            "Disc",
            100.0,
            DiscStream {
                container: "mpegts".into(),
                start_offset: 0,
                segments,
                palette: Vec::new(),
            },
            true,
        );
        assert!(pb.through_vlc, "VLC plays it");
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end && !(pb.position() >= 100.0 && bad.load(Ordering::Relaxed) > 0) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            pb.position() >= 100.0,
            "the time is on the title's timeline: {}",
            pb.position()
        );
        assert!(bad.load(Ordering::Relaxed) > 0, "bad blocks are counted");
        assert_eq!(pb.duration(), 103.0);
        pb.stop();
        assert!(!pb.through_vlc);
    }

    #[test]
    fn disc_stream_without_vlc_plays_built_in() {
        let mut pb = Playback::new(NullSink::new(), Waker::new(|| {}), 0, true);
        pb.open_stream(
            Box::new(bars()),
            "title.m2ts",
            "Disc",
            0.0,
            DiscStream {
                container: "mpegts".into(),
                ..DiscStream::default()
            },
            false,
        );
        assert!(!pb.through_vlc);
        pb.stop();
    }
}
