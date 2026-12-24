//! The thing that plays: the built-in player (FFmpeg), behind one set of
//! calls, with the control bar's state, the volume (remembered), the newest picture, and the tracks as the menus want
//! them. Events from the player's threads wait in an inbox until the window's `wake` reads them: a frame only sets a
//! flag, so a film costs the window a redraw and nothing else.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wmp_core::words::tr;

use witty_paint::{Fit, Hdr, Matrix, Pixels, Placement, Planes, Primaries, Transfer, Video};
use witty_shell::Waker;
use wmp_core::menus::{ControlBarModel, Part, Track, TrackState};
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

/// What came since the window last looked.
#[derive(Debug, Default)]
pub struct Heard {
    /// A new picture is waiting.
    pub frame: bool,
    pub events: Vec<Event>,
}

/// What the built-in player needs to play a disc's stream.
#[derive(Clone, Debug, Default)]
pub struct DiscStream {
    /// The title's stretches, for turning a byte place into a time.
    pub segments: Vec<TimeSegment>,
    /// The DVD's colour table for its picture subtitles, 0xRRGGBB.
    pub palette: Vec<u32>,
    /// The disc says its video is made of half pictures.
    pub deinterlace: bool,
}

pub struct Playback {
    audio: Arc<AudioOutput>,
    ff: Player,
    inbox: Arc<Inbox>,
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
    /// Decode with the graphics hardware where there is some.
    pub hardware: bool,
    /// Where a file's chapters start, and their titles.
    pub chapters: Vec<(f64, String)>,
    /// What is on the screen of the picture, in parts of it: x, y, width and height.
    pub crop: [f32; 4],
    /// The subtitles in the scene on the screen.
    pub cues_shown: Option<Vec<u64>>,
    /// The part of the file that is repeated, as far as it was chosen.
    part: Part,
    /// What the player noticed about what plays and was said.
    said: Option<String>,
    /// The file the player was told comes next.
    next: Option<PathBuf>,
}

/// The whole picture.
pub const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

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

/// The loudest a disc's short sound may be over a twentieth of a second, as a part of full scale: what people speaking
/// in a film come to (20 dB under full scale).
const SHORT_LOUDNESS: f64 = 0.1;
/// And its highest sample: 10 dB under full scale, so that a click isn't a crack.
const SHORT_PEAK: f64 = 0.316;

/// Makes a short sound (two channels) quieter when it is louder than a film. Discs store them as loud as can be, and the
/// film's own sound, folded from many channels to two, comes out much lower. One that is quiet stays as it is.
fn tame(sound: &mut [i16], rate: u32) {
    let full = f64::from(i16::MAX);
    let part = (rate as usize / 20).max(1) * 2;
    let power = |s: &[i16]| {
        let sum: f64 = s.iter().map(|v| (f64::from(*v) / full).powi(2)).sum();
        (sum / s.len() as f64).sqrt()
    };
    let loud = sound.chunks(part).map(power).fold(0.0, f64::max);
    let peak = sound
        .iter()
        .map(|v| f64::from(v.unsigned_abs()))
        .fold(0.0, f64::max)
        / full;
    let by = (SHORT_LOUDNESS / loud.max(SHORT_LOUDNESS)).min(SHORT_PEAK / peak.max(SHORT_PEAK));
    if by < 1.0 {
        for v in sound {
            *v = (f64::from(*v) * by) as i16;
        }
    }
}

impl Playback {
    pub fn new(audio: Arc<AudioOutput>, waker: Waker, volume: i32, muted: bool) -> Playback {
        let ff = Player::new(audio.clone());
        let inbox = Arc::new(Inbox::default());
        let (sink, wake) = (inbox.clone(), waker);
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
            inbox,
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
            hardware: true,
            chapters: Vec::new(),
            crop: WHOLE,
            cues_shown: None,
            part: (None, None),
            said: None,
            next: None,
        };
        playback.apply_volume();
        playback.bar.set_volume(volume, muted);
        playback
    }

    pub fn audio_output(&self) -> &Arc<AudioOutput> {
        &self.audio
    }

    /// How things are opened, from here on.
    fn options(&self, start_sec: f64) -> OpenOptions {
        let usual = OpenOptions::default();
        OpenOptions {
            hardware: usual.hardware && self.hardware,
            start_sec,
            ..usual
        }
    }

    /// Plays a file, starting `start_sec` in. Problems arrive as events, in the player's own words.
    pub fn open_file(&mut self, path: &str, start_sec: f64) {
        self.stop();
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.is_file(path);
        self.ff
            .open_with(MediaSource::File(path.into()), self.options(start_sec));
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(false);
        self.bar.set_playing(true);
    }

    fn is_file(&mut self, path: &str) {
        self.part_forget();
        self.path = Some(path.to_string());
        self.name = Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    }

    /// Something else is played: its own part and its own notice.
    fn part_forget(&mut self) {
        self.part = (None, None);
        self.said = None;
        self.bar.set_part(self.part);
    }

    /// The part of the file that is repeated, as far as it was chosen.
    pub fn part(&self) -> Part {
        self.part
    }

    /// Chooses the part that is repeated, once it has a start and an end. `false` when it is too short for that, and
    /// then it is as it was.
    pub fn set_part(&mut self, part: Part) -> bool {
        let whole = part.0.zip(part.1);
        if whole.is_some_and(|(from, to)| to - from < 0.1) {
            return false;
        }
        self.ff.set_repeat(whole);
        if whole.is_some() && self.ff.repeat().is_none() {
            return false;
        }
        self.part = part;
        self.bar.set_part(part);
        true
    }

    /// One picture on or back; it stands still from then on.
    pub fn step_frame(&mut self, forward: bool) {
        self.ff.step_frame(forward);
        self.paused = true;
        self.bar.set_playing(false);
    }

    /// What the player noticed about what plays, such as a file that ends early, for as long as it holds.
    pub fn noticed(&self) -> Option<String> {
        self.ff.state().notice.filter(|_| self.has_media)
    }

    /// The same, when it hasn't been said yet. One that was over and comes again is new.
    pub fn new_notice(&mut self) -> Option<String> {
        let now = self.noticed();
        if now.is_none() {
            self.said = None;
        }
        now.filter(|words| self.said.as_ref() != Some(words))
    }

    /// Whether anyone can see the window. While not, a film's pictures aren't decoded; its sound goes on.
    pub fn set_seen(&self, seen: bool) {
        self.ff.set_picture_wanted(seen);
    }

    pub fn notice_said(&mut self, words: String) {
        self.said = Some(words);
    }

    /// Says which file the sound goes on into without a pause.
    pub fn set_next(&mut self, next: Option<PathBuf>) {
        if self.next != next {
            self.next.clone_from(&next);
            self.ff.set_next(next);
        }
    }

    /// The sound went on into this file by itself.
    pub fn went_on(&mut self, path: &str) {
        self.is_file(path);
        self.ended = false;
        self.read_chapters();
        self.bar.set_playing(!self.paused);
    }

    fn read_chapters(&mut self) {
        let chapters = self.ff.state().chapters;
        self.chapters = chapters.into_iter().map(|c| (c.start, c.title)).collect();
        self.bar
            .set_chapters(self.chapters.iter().map(|c| c.0).collect());
    }

    /// Which loudness the files' tags are followed for.
    pub fn set_level(&self, level: wmp_media::Level) {
        self.ff.set_level(level);
    }

    /// Who made it, and what it is from.
    pub fn tags(&self) -> wmp_media::Tags {
        self.ff.tags()
    }

    /// The picture a song carries, as its file has it.
    pub fn cover_art(&self) -> Option<Vec<u8>> {
        self.ff.cover_art().map(|c| c.0)
    }

    /// Plays an audio CD's stream, starting `start_sec` in. The built-in player plays it.
    pub fn open_cd(&mut self, opener: wmp_media::player::CdOpener, name: &str, start_sec: f64) {
        self.stop();
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.path = None;
        self.name = name.to_string();
        self.ff.set_speed(1.0);
        self.ff
            .open_with(MediaSource::Cd(opener), self.options(start_sec));
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(false);
        self.bar.set_playing(true);
    }

    /// Plays bytes the engine laid out (a disc's extents), starting `start_sec` in.
    pub fn open_stream(
        &mut self,
        io: Box<dyn wmp_media::ByteSource>,
        name: &str,
        label: &str,
        start_sec: f64,
        disc: DiscStream,
    ) {
        self.ff.stop();
        self.frame = None;
        self.inbox.frame.store(false, Ordering::Release);
        self.ended = false;
        self.paused = false;
        self.has_media = true;
        self.path = None;
        self.name = label.to_string();
        let opts = OpenOptions {
            timeline: Timeline::new(disc.segments),
            sub_palette: disc.palette,
            deinterlace: disc.deinterlace,
            ..self.options(start_sec)
        };
        // A disc has its own time.
        self.ff.set_speed(1.0);
        self.ff.open_with(
            MediaSource::Stream {
                io,
                name: name.to_string(),
            },
            opts,
        );
        self.set_paused(false);
        self.apply_volume();
        self.bar.set_has_media(true);
        self.bar.set_disc_mode(true);
        self.bar.set_playing(true);
    }

    /// A clip that loops starts over.
    pub fn restart_clip(&mut self) {
        self.ended = false;
        self.ff.restart();
        self.set_paused(false);
    }

    /// Nothing plays, but a disc is still open (a menu with no clip behind it).
    pub fn stop_clip(&mut self) {
        self.ff.stop();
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

    /// A short sound over what plays, from the bytes of its file.
    /// A disc's short sound out of its file, made no louder than a film is.
    pub fn short_sound(&self, wav: Vec<u8>) -> Arc<[i16]> {
        let mut sound = wmp_media::short_sound(&self.audio, wav);
        tame(&mut sound, self.audio.sample_rate());
        sound.into()
    }

    /// Plays one over the film, with the film's volume. Muted, it isn't even queued: turning the sound on in the middle
    /// of it mustn't let the rest out.
    pub fn chime(&self, sound: &[i16]) {
        if !self.muted && self.volume > 0 {
            self.audio.chime(sound);
        }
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
        self.part_forget();
        self.display_aspect = None;
        self.chapters.clear();
        self.crop = WHOLE;
        self.ff.stop();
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
        self.bar.set_has_media(false);
        self.bar.set_playing(false);
        self.bar.set_has_tracks(false, false);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.ff.set_paused(paused);
        self.bar.set_playing(!paused && !self.ended);
    }

    /// Play or pause. After the end, play starts again from the beginning.
    pub fn toggle_pause(&mut self) -> &'static str {
        if self.ended {
            self.ended = false;
            self.ff.restart();
            self.part = (None, None);
            self.bar.set_part(self.part);
            self.set_paused(false);
            return tr(wmp_core::menus::say::PLAYING);
        }
        self.set_paused(!self.paused);
        wmp_core::menus::say::paused(self.paused)
    }

    pub fn seek(&self, sec: f64) {
        self.ff.seek(sec);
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
        self.ff.position()
    }

    pub fn duration(&self) -> f64 {
        self.ff.duration()
    }

    /// Times the usual speed. The sound keeps its pitch.
    pub fn set_speed(&self, speed: f64) {
        self.ff.set_speed(speed);
    }

    pub fn speed(&self) -> f64 {
        self.ff.speed()
    }

    /// Milliseconds the sound and the subtitles come later than the file says.
    pub fn set_delays(&self, sound: i64, subtitles: i64) {
        self.ff.set_sound_delay(sound as f64 / 1000.0);
        self.ff.set_subtitle_delay(subtitles as f64 / 1000.0);
    }

    /// The numbers behind the picture and the sound.
    pub fn stats(&self) -> wmp_media::PlayerStats {
        self.ff.stats()
    }

    /// The picture on the screen, to keep.
    pub fn picture(&self) -> Option<Arc<VideoFrame>> {
        self.frame.clone()
    }

    pub fn is_audio_only(&self) -> bool {
        self.ff.is_audio_only()
    }

    pub fn title(&self) -> String {
        self.ff.title()
    }

    fn apply_volume(&self) {
        let v = if self.muted {
            0.0
        } else {
            f64::from(self.volume) / 100.0
        };
        // The music is on the output whichever player has the picture.
        self.audio.set_volume(v);
        self.ff.set_volume(v);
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
        self.ff.audio_tracks()
    }

    pub fn subtitle_tracks(&self) -> Vec<TrackInfo> {
        self.ff.subtitle_tracks()
    }

    pub fn current_audio(&self) -> i32 {
        self.ff.current_audio_track()
    }

    pub fn current_subtitle(&self) -> (i32, bool) {
        (
            self.ff.current_subtitle_track(),
            self.ff.current_subtitle_external(),
        )
    }

    pub fn select_audio(&self, id: i32) {
        self.ff.set_audio_track(id);
    }

    pub fn select_subtitle(&self, id: i32, external: bool) {
        self.ff.set_subtitle_track(id, external);
    }

    pub fn add_subtitles(&self, file: wmp_core::subtitles::SidecarTrack) {
        self.ff.add_subtitles(file);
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

    /// Subtitles to draw now: the cues of a file's own or sidecar track.
    pub fn cues(&self, forced_only: bool) -> Vec<SubtitleCue> {
        self.ff.active_cues(forced_only)
    }

    /// Which subtitles are to show now.
    pub fn cue_ids(&self) -> Vec<u64> {
        self.ff.active_cue_ids()
    }

    /// Seconds of the film until other subtitles are to show.
    pub fn cues_change_in(&self) -> Option<f64> {
        self.ff.cues_change_in()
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
            self.frame = self.ff.latest_frame();
        }
        for event in &events {
            if *event == Event::Opened && self.path.is_some() {
                self.read_chapters();
            }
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
        self.frame.as_deref().map(|f| {
            let mut video = as_video(f);
            video.placement.source = self.crop;
            video
        })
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

/// The scene's place for the picture has the shape it is shown in, which on a DVD isn't its pixels'.
pub const AS_PLACED: Placement = Placement {
    source: [0.0, 0.0, 1.0, 1.0],
    shape: None,
    fit: Fit::Stretch,
    zoom: 1.0,
    anaglyph: None,
    effects: None,
};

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
            // Only on a device whose app gives the engine a renderer, which this one never does.
            Mine::Elsewhere(_) => Pixels::Rgba(&[]),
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
        matrix: match f.matrix {
            wmp_media::Matrix::Bt601 => Matrix::Bt601,
            wmp_media::Matrix::Bt709 => Matrix::Bt709,
            wmp_media::Matrix::Bt2020 => Matrix::Bt2020,
        },
        full_range: f.full_range,
        serial: f.serial,
        placement: AS_PLACED,
        subtitles: &[],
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
    use wmp_media::{NullSink, TimeSegment};

    #[test]
    fn a_frame_is_handed_over_with_its_planes_and_tags() {
        let frame = wmp_media::VideoFrame {
            width: 4,
            height: 2,
            pixels: wmp_media::Pixels::P010(wmp_media::Planes {
                y: vec![1; 16].into(),
                y_stride: 8,
                uv: vec![2; 8].into(),
                uv_stride: 8,
            }),
            hdr: Some(wmp_media::Hdr {
                transfer: wmp_media::Transfer::Hlg,
                primaries: wmp_media::Primaries::Bt2020,
                peak_nits: Some(1000.0),
            }),
            full_range: true,
            matrix: wmp_media::Matrix::Bt709,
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

    // A disc's stream plays on the built-in engine (muted): the time follows the title's segments, and the bad
    // blocks the reader skips are counted.
    #[test]
    fn disc_stream_plays_built_in() {
        let mut pb = Playback::new(NullSink::new(), Waker::new(|| {}), 0, true);
        let reader = bars();
        let bad = reader.bad_handle();
        let segments = vec![TimeSegment {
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
                segments,
                palette: Vec::new(),
                deinterlace: false,
            },
        );
        assert!(pb.has_media && !pb.ended);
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
        pb.stop();
        assert!(!pb.has_media);
    }

    #[test]
    fn a_discs_short_sound_is_never_louder_than_a_film() {
        let mut loud = vec![i16::MAX; 48_000];
        tame(&mut loud, 48_000);
        assert!(
            loud.iter().all(|v| (3_000..=3_300).contains(v)),
            "{}",
            loud[0]
        );
        // One sample as high as can be: it is short, but not let through whole.
        let mut click = vec![0; 48_000];
        click[10] = i16::MIN;
        tame(&mut click, 48_000);
        assert!((-10_400..-10_200).contains(&click[10]), "{}", click[10]);
        let mut quiet = vec![500; 9_600];
        tame(&mut quiet, 48_000);
        assert!(
            quiet.iter().all(|v| *v == 500),
            "a quiet one stays as it is"
        );
        tame(&mut [], 48_000);
    }
}
