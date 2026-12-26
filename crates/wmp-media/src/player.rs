//! Plays one thing at a time: a thread demuxes, one decodes the picture and one the sound, and the picture follows
//! the sound. The window sees [`Status`], the track lists, [`Player::latest_frame`] and events through a callback.
//! (Was: src/media/player.cpp)
//!
//! Only frames that are shown are converted to RGBA; late ones are dropped before that. Nothing here can reach the
//! network: FFmpeg is only allowed the `file` protocol plus our own byte source, and only media demuxers.

use crate::audiooutput::AudioOutput;
use crate::cdstream::{CdPcmSource, CdStream};
use crate::clock::SharedClock;
use crate::eq::Equalizer;
use crate::ff;
use crate::formats::{self, media_formats};
use crate::loudness::{self, Level, Loudness};
use crate::renderer::{Film, Form, Picture, Renderer, start_codes};
use crate::room;
use crate::steady::{self, SteadyFile};
use crate::subs::{SubtitleCue, SubtitleImage, TrackInfo, ass_text};
use crate::tags::Tags;
use crate::timeline::Timeline;
use ffm::filter;
use ffm::format::context::{Input, StreamIo};
use ffm::software::{resampling, scaling};
use ffm::{ChannelLayout, Dictionary, Rational, codec, format, frame, media};
use ffmpeg_next as ffm;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wmp_core::words::{filled, tr};

mod rendered;

/// Formats of subtitle files that sit beside a video.
pub const SUBTITLE_FORMATS: &str = "srt,ass,webvtt";
/// The only protocol FFmpeg may open by name. Custom byte sources need no protocol at all.
pub const ALLOWED_PROTOCOLS: &str = "file";

const MAX_CUES: usize = 4000;
/// What the lines on hand may take in memory, pictures and all.
const MAX_CUE_BYTES: usize = 64 << 20;
/// What a waiting packet takes beside its data, so that a file of empty packets still fills a queue.
const PACKET_OVERHEAD: usize = 256;
/// The most tracks of one kind, chapters, and characters of a name that are kept.
const MAX_TRACKS: usize = 256;
const MAX_CHAPTERS: usize = 2000;
const MAX_NAME: usize = 512;
/// Longer than this (four months) is a damaged header, not a length.
const MAX_DURATION: f64 = 1e7;

/// How many threads decode the picture: one for each processor, up to eight, or sixteen above HD.
fn video_threads(cores: usize, width: u32, height: u32) -> usize {
    let most = if u64::from(width) * u64::from(height) > 1920 * 1200 {
        16
    } else {
        8
    };
    cores.clamp(1, most)
}

/// Sound whose numbers no real recording has is not played.
fn sane_sound(rate: u32, channels: u16) -> bool {
    (1000..=768_000).contains(&rate) && (1..=64).contains(&channels)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bytes FFmpeg reads as a media file: a file's own bytes, or extents of a disc joined into one stream.
pub trait ByteSource: Read + Seek + Send + 'static {}
impl<T: Read + Seek + Send + 'static> ByteSource for T {}

/// Opens a CD's audio. Called on the player's own thread (a drive may take a while to answer).
pub type CdOpener = Box<dyn FnOnce() -> Result<Box<dyn CdPcmSource>, String> + Send>;

/// What to play.
pub enum MediaSource {
    /// An ordinary file.
    File(PathBuf),
    /// An audio CD, a drive or an image, read as one stream.
    Cd(CdOpener),
    /// Bytes from anywhere (a disc's extents joined). `name` helps FFmpeg recognise the format, e.g. "title.vob".
    Stream {
        io: Box<dyn ByteSource>,
        name: String,
    },
}

/// How to play it.
#[derive(Clone, Debug)]
pub struct OpenOptions {
    /// Use the graphics hardware to decode when there is some (software when it won't start).
    pub hardware: bool,
    /// Where to start, in seconds.
    pub start_sec: f64,
    /// A disc title's stretches: the position, seeks and `start_sec` are on the disc's time then.
    pub timeline: Timeline,
    /// A DVD's colour table for its picture subtitles (16 colours as 0xRRGGBB), empty to use the stream's own.
    pub sub_palette: Vec<u32>,
    /// Pictures made of two half pictures (old television, many DVDs) are put together without combs. Only those marked
    /// as such are touched.
    pub deinterlace: bool,
    /// What shows films by itself, on a device that has such a player. [`Pixels::Elsewhere`] stands for its pictures.
    pub renderer: Option<Arc<dyn Renderer>>,
    /// For tests: what the hardware attempt is made to do. Leave at the default.
    #[doc(hidden)]
    pub hw_test: HwTest,
}

/// Test-only knobs for the hardware decoder choice; the default is the platform's own, as in release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HwTest {
    /// Ask for a device type this platform doesn't have, so creating it fails.
    pub wrong_device: bool,
    /// Offer the device to every codec, not only the ones worth it.
    pub every_codec: bool,
    /// Make the hardware path fail once it has delivered this many pictures, to reach the way back to software in
    /// the middle of a stream. Where there is no hardware decoder the software one stands in for it.
    pub fail_after_frames: Option<u32>,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions {
            hardware: std::env::var_os("WMP_NO_HWDEC").is_none(),
            start_sec: 0.0,
            timeline: Timeline::default(),
            sub_palette: Vec::new(),
            deinterlace: true,
            renderer: crate::renderer::system(),
            hw_test: HwTest::default(),
        }
    }
}

/// The newest picture, ready to draw. Plain video arrives as the decoder's own YUV planes (NV12, or P010 for 10-bit and
/// HDR) so the GPU does the colour work; anything else is 8-bit RGBA.
#[derive(Debug)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// `None` is SDR.
    pub hdr: Option<Hdr>,
    /// Y'CbCr that uses every code rather than 16 to 235 (64 to 940 in 10 bits). Only for the planes.
    pub full_range: bool,
    /// What turns the planes into colour (the RGBA pictures are converted already).
    pub matrix: Matrix,
    /// Changes whenever the picture does.
    pub serial: u64,
    /// When it belongs, in seconds.
    pub pts: f64,
    /// The shape of one sample, width over height, in lowest terms: `(1, 1)` for square samples. Anamorphic video
    /// (DVD, many broadcast and older files) is stored narrower or wider than it is shown. Taken from the frame, else
    /// from the stream (a container's display size), else square.
    pub sar: (u32, u32),
}

/// The coefficients between Y'CbCr and RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// The matrix of a picture: HDR's is BT.2020; else what the file says; else, as is usual, BT.601 up to 576 lines
/// (standard definition) and BT.709 above.
fn matrix_of(said: ffm::color::Space, height: u32, hdr: bool) -> Matrix {
    use ffm::color::Space;
    if hdr {
        return Matrix::Bt2020;
    }
    match said {
        Space::BT709 => Matrix::Bt709,
        Space::BT470BG | Space::SMPTE170M | Space::FCC => Matrix::Bt601,
        Space::BT2020NCL | Space::BT2020CL => Matrix::Bt2020,
        _ if height <= 576 => Matrix::Bt601,
        _ => Matrix::Bt709,
    }
}

impl VideoFrame {
    /// The shape the picture is shown at, width over height, with its sample shape applied. 0 for an empty frame.
    pub fn display_aspect(&self) -> f64 {
        if self.height == 0 || self.sar.1 == 0 {
            return 0.0;
        }
        f64::from(self.width) * f64::from(self.sar.0)
            / (f64::from(self.height) * f64::from(self.sar.1))
    }
}

/// A sample shape as `(width, height)` in lowest terms, or `None` when it's unknown (0 or negative).
fn sar_of(r: Rational) -> Option<(u32, u32)> {
    let (n, d) = (r.numerator(), r.denominator());
    if n <= 0 || d <= 0 {
        return None;
    }
    let (mut a, mut b) = (n as u32, d as u32);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Some((n as u32 / a, d as u32 / a))
}

/// How a [`VideoFrame`]'s bytes are laid out. Mirrors what the drawing side takes, without depending on it.
#[derive(Debug)]
pub enum Pixels {
    /// 8 bits per channel, rows one after the other with no gaps, opaque.
    Rgba(Vec<u8>),
    /// 8-bit 4:2:0: a plane of Y, then a plane of U and V pairs at half the width and height.
    Nv12(Planes),
    /// 10-bit 4:2:0: like NV12, but each sample is a little-endian `u16` with its ten bits at the top (`code << 6`).
    P010(Planes),
    /// Not here: a [`Renderer`] shows them.
    Elsewhere(Arc<dyn Film>),
}

/// The two planes of NV12 or P010. Strides are in bytes.
#[derive(Debug, Default)]
pub struct Planes {
    pub y: Bytes,
    pub y_stride: usize,
    pub uv: Bytes,
    pub uv_stride: usize,
}

/// A plane's rows: those of the decoder's own frame, which is kept for as long as they are, so a picture isn't copied
/// on its way to the graphics card.
pub enum Bytes {
    Own(Vec<u8>),
    Of(Arc<frame::Video>, usize, usize),
    /// In the graphics card's memory, and only read from there when these are.
    #[cfg(target_vendor = "apple")]
    #[doc(hidden)]
    Lent(Arc<ff::Lent>, usize, usize),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Own(bytes) => bytes,
            Bytes::Of(frame, plane, length) => &frame.data(*plane)[..*length],
            #[cfg(target_vendor = "apple")]
            Bytes::Lent(lent, plane, length) => lent.bytes(*plane, *length),
        }
    }
}

impl Default for Bytes {
    fn default() -> Bytes {
        Bytes::Own(Vec::new())
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Bytes {
        Bytes::Own(bytes)
    }
}

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Asking for these would read them.
            #[cfg(target_vendor = "apple")]
            Bytes::Lent(_, _, length) => write!(f, "{length} bytes on the graphics card"),
            _ => write!(f, "{} bytes", self.len()),
        }
    }
}

impl Planes {
    /// The planes of a frame that is NV12 or P010 already. `None` when its rows don't lie one after another.
    fn of(frame: frame::Video, rows: usize, chroma_rows: usize) -> Option<Planes> {
        let strides = [frame.stride(0), frame.stride(1)];
        let whole = |plane: usize, rows: usize| {
            strides[plane].checked_mul(rows).is_some_and(|n| {
                n > 0 && isize::try_from(strides[plane]).is_ok() && n <= frame.data(plane).len()
            })
        };
        if !(whole(0, rows) && whole(1, chroma_rows)) {
            return None;
        }
        let frame = Arc::new(frame);
        Some(Planes {
            y: Bytes::Of(frame.clone(), 0, strides[0] * rows),
            y_stride: strides[0],
            uv: Bytes::Of(frame, 1, strides[1] * chroma_rows),
            uv_stride: strides[1],
        })
    }

    /// The planes of a picture that is still in the graphics card's memory, and their layout.
    #[cfg(target_vendor = "apple")]
    fn lent(f: &frame::Video) -> Option<(format::Pixel, Planes)> {
        let (layout, lent) = ff::Lent::of(f)?;
        let (rows, chroma_rows) = (f.height() as usize, f.height().div_ceil(2) as usize);
        let (y_stride, uv_stride) = (lent.stride(0), lent.stride(1));
        let lent = Arc::new(lent);
        let planes = Planes {
            y: Bytes::Lent(lent.clone(), 0, y_stride * rows),
            y_stride,
            uv: Bytes::Lent(lent, 1, uv_stride * chroma_rows),
            uv_stride,
        };
        Some((layout, planes))
    }

    #[cfg(not(target_vendor = "apple"))]
    fn lent(_: &frame::Video) -> Option<(format::Pixel, Planes)> {
        None
    }

    /// The system's own buffer of a picture its hardware decoded, which can be drawn without a copy. It can be a few
    /// pixels wider and taller than the picture. The bytes stay in it for as long as it is held.
    #[cfg(target_vendor = "apple")]
    pub fn pixel_buffer(
        &self,
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>> {
        match &self.y {
            Bytes::Lent(lent, ..) => lent.buffer(),
            _ => None,
        }
    }

    /// The frame, when nothing else has it any more: the next picture is made in it.
    fn into_frame(self) -> Option<frame::Video> {
        drop(self.uv);
        match self.y {
            Bytes::Of(frame, ..) => Arc::try_unwrap(frame).ok(),
            _ => None,
        }
    }
}

/// What HDR video says about itself (BT.2020 primaries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hdr {
    pub transfer: Transfer,
    pub primaries: Primaries,
    /// The brightest the picture gets, if the stream says.
    pub peak_nits: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primaries {
    Bt2020,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// SMPTE ST 2084 (HDR10, Dolby Vision's base layer).
    Pq,
    /// ARIB STD-B67 (BT.2100 HLG).
    Hlg,
}

/// The picture's HDR description from its colour tags: PQ or HLG transfer with BT.2020 primaries. `peak_nits` comes
/// from the content light level, else the mastering display's brightest.
pub fn hdr_from_tags(
    trc: ffm::color::TransferCharacteristic,
    primaries: ffm::color::Primaries,
    peak_nits: Option<f32>,
) -> Option<Hdr> {
    use ffm::color::{Primaries as P, TransferCharacteristic as T};
    let transfer = match trc {
        T::SMPTE2084 => Transfer::Pq,
        T::ARIB_STD_B67 => Transfer::Hlg,
        _ => return None,
    };
    // HDR is BT.2020: an HDR transfer on anything else is a mislabelled stream, drawn as SDR. Many files name the
    // transfer and leave the primaries unsaid.
    matches!(primaries, P::BT2020 | P::Unspecified).then_some(Hdr {
        transfer,
        primaries: Primaries::Bt2020,
        peak_nits: peak_nits.filter(|p| *p > 0.0),
    })
}

/// What the window is told as things happen. Handlers run on the player's threads: do little and wake your loop.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Opened,
    TracksChanged,
    FirstFrame,
    /// A new picture is waiting in [`Player::latest_frame`].
    Frame,
    /// Without a pause, the sound went on into the file that was to be next ([`Player::set_next`]).
    Next(PathBuf),
    Ended,
    Failed(String),
}

/// Where the player is, for the window's buttons.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Opening,
    Playing,
    Paused,
    Ended,
    Failed(String),
}

/// Counters for the stats overlay.
#[derive(Clone, Debug, Default)]
pub struct PlayerStats {
    pub frames_decoded: i64,
    pub frames_shown: i64,
    pub frames_dropped: i64,
    pub audio_frames: i64,
    pub underruns: i64,
    pub width: u32,
    pub height: u32,
    pub hw_decode: bool,
    /// Why hardware decoding was asked for but not used ("" when it was used, or not asked for).
    pub hw_note: String,
    /// The picture is being woven back together from two fields.
    ///
    /// For the window: a line in the playback details; the choice itself is `OpenOptions::deinterlace`.
    pub deinterlacing: bool,
    pub video_codec: String,
    pub audio_codec: String,
}

/// One chapter the file names: where it starts and ends in seconds, and its title (empty when it has none).
#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

/// Everything a player's controls show, in one value with no window in it. [`Player::state`] makes one, and
/// [`Player::changed`] says when it is worth making another.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    /// Where playback is, in seconds (the disc's time for a disc title).
    pub position: f64,
    /// How long the media is; 0 when it isn't known.
    pub duration: f64,
    /// Seconds past `position` that are already read from the file and waiting to be decoded. Never past the end.
    pub buffered: f64,
    /// What the viewer asked for. `status` says what is happening.
    pub paused: bool,
    pub status: Status,
    /// 1.0 is normal; the sound keeps its pitch at any speed.
    pub speed: f64,
    pub volume: f64,
    pub audio_tracks: Vec<TrackInfo>,
    pub current_audio_track: i32,
    pub subtitle_tracks: Vec<TrackInfo>,
    pub current_subtitle_track: i32,
    pub current_subtitle_external: bool,
    pub chapters: Vec<Chapter>,
    /// Playing, not at the end, and for a moment now nothing new has been read, decoded or heard: show a spinner.
    pub stalled: bool,
    /// Why playing failed, when [`status`](Self::status) is [`Status::Failed`].
    pub error: Option<String>,
    pub is_audio_only: bool,
    pub title: String,
    /// Something is wrong with the file, but it plays: words for the viewer.
    ///
    /// For the window: show it once when it changes (it can appear while playing).
    pub notice: Option<String>,
}

/// The slowest and fastest the player goes.
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 16.0;
/// Above this speed speech is no use to anyone: the sound is silent, and fewer pictures are shown.
pub const SOUND_MAX_SPEED: f64 = 4.0;

/// The volume a [`Renderer`]'s own player gets at a speed.
fn heard(speed: f64, volume: f64) -> f64 {
    if speed > SOUND_MAX_SPEED { 0.0 } else { volume }
}
/// How often the state is looked at while playing (so at most four position changes a second reach the window).
const TICK: Duration = Duration::from_millis(250);
/// Nothing new for this long while playing is a stall.
const STALL_AFTER: Duration = Duration::from_millis(1000);

/// Cover art as the bytes of its image file (JPEG or PNG).
#[derive(Clone, Debug)]
pub struct CoverArt(pub Vec<u8>);

// ------------------------------------------------------------------ small tools

struct AtomicF64(AtomicU64);
impl AtomicF64 {
    fn new(v: f64) -> Self {
        AtomicF64(AtomicU64::new(v.to_bits()))
    }
    fn load(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Acquire))
    }
    fn store(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Release);
    }
}

/// Wakes the demux thread: a counter, so a wake-up that comes just before the wait isn't lost.
#[derive(Default)]
struct Signal {
    n: Mutex<u64>,
    cv: Condvar,
}
impl Signal {
    fn notify(&self) {
        *lock(&self.n) += 1;
        self.cv.notify_all();
    }
    fn wait(&self, seen: &mut u64, dur: Duration) {
        let mut g = lock(&self.n);
        if *g == *seen {
            g = self
                .cv
                .wait_timeout(g, dur)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        *seen = *g;
    }
    fn seen(&self) -> u64 {
        *lock(&self.n)
    }
}

/// No stretch of playback.
const NO_PLACE: u64 = u64::MAX;

/// A stretch of playback between two seeks. It travels in the queues with the packets, so a thread always knows
/// which stretch its work belongs to, and what is left over from before a seek can't touch the clock after it.
#[derive(Clone, Copy)]
struct Place {
    generation: u64,
    /// Decode forward to here without showing anything (below 0: show from the start).
    until: f64,
}

enum Item {
    Packet(codec::packet::Packet),
    /// What follows is from another place.
    Flush(Place),
    Eof,
    /// A new audio decoder for the audio thread (another track).
    Swap(Box<AudioDec>),
    /// The same, for the file that follows without a pause: what the decoder before it still holds is played first.
    Join(Box<AudioDec>),
}

struct AudioDec {
    dec: ffm::decoder::Audio,
    tb: Rational,
    /// The first timestamp of its file.
    start_us: i64,
    /// Where its file begins on the sound's own time line, which goes on from file to file.
    base: f64,
    loudness: Loudness,
}

/// The file after the one that is heard: read already, and part of what was queued for the speakers. It becomes the one
/// that plays when its first sound is heard.
struct Joint {
    path: PathBuf,
    base: f64,
    a_index: i32,
    start_us: i64,
    duration: f64,
    info: Info,
}

/// The file that is still heard while the next is read, for a viewer who goes back in it.
struct Before {
    path: Option<PathBuf>,
    input: Input,
    start_us: i64,
    a_index: i32,
    tbs: Vec<Rational>,
    base: f64,
    loudness: Loudness,
}

#[derive(Default)]
struct QInner {
    items: VecDeque<Item>,
    bytes: usize,
}

struct PacketQueue {
    inner: Mutex<QInner>,
    cv: Condvar,
    demux: Arc<Signal>,
    /// Told of all that is put in or taken away, for a thread that waits for both queues at once.
    given: Arc<Signal>,
}

impl PacketQueue {
    fn new(demux: Arc<Signal>, given: Arc<Signal>) -> Self {
        PacketQueue {
            given,
            inner: Mutex::new(QInner::default()),
            cv: Condvar::new(),
            demux,
        }
    }
    fn push(&self, it: Item) {
        let mut q = lock(&self.inner);
        if let Item::Packet(p) = &it {
            q.bytes += p.size() + PACKET_OVERHEAD;
        }
        q.items.push_back(it);
        self.cv.notify_all();
        drop(q);
        self.given.notify();
    }
    /// Whether what comes next is a packet, if anything does.
    fn next_is_packet(&self) -> Option<bool> {
        lock(&self.inner)
            .items
            .front()
            .map(|item| matches!(item, Item::Packet(_)))
    }
    /// The next item, if there is one.
    fn try_pop(&self) -> Option<Item> {
        let mut q = lock(&self.inner);
        let it = q.items.pop_front()?;
        if let Item::Packet(p) = &it {
            q.bytes = q.bytes.saturating_sub(p.size() + PACKET_OVERHEAD);
        }
        drop(q);
        self.demux.notify();
        Some(it)
    }
    /// Waits for an item, or returns None once stopped.
    fn pop(&self, stop: &AtomicBool) -> Option<Item> {
        let mut q = lock(&self.inner);
        loop {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            if let Some(it) = q.items.pop_front() {
                if let Item::Packet(p) = &it {
                    q.bytes = q.bytes.saturating_sub(p.size() + PACKET_OVERHEAD);
                }
                drop(q);
                self.demux.notify();
                return Some(it);
            }
            q = self.cv.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
    /// Empties the queue, but keeps a decoder on its way to the thread that needs it.
    fn clear(&self) {
        let mut q = lock(&self.inner);
        q.items.retain(|i| matches!(i, Item::Swap(_)));
        q.bytes = 0;
        self.cv.notify_all();
    }
    fn bytes(&self) -> usize {
        lock(&self.inner).bytes
    }
    fn is_empty(&self) -> bool {
        lock(&self.inner).items.is_empty()
    }
    fn wake(&self) {
        {
            let _g = lock(&self.inner);
            self.cv.notify_all();
        }
        self.given.notify();
    }
}

struct Wall {
    /// The stretch of playback this clock is for (see [`Place`]).
    generation: u64,
    base: f64,
    /// When `base` was set, by the clock.
    at: Duration,
    paused: bool,
    /// Media seconds per second of real time.
    speed: f64,
}

impl Wall {
    /// The clock goes on from `t`.
    fn start(&mut self, t: f64, now: Duration) {
        self.base = t;
        self.at = now;
    }
    fn pause(&mut self, on: bool, now: Duration) {
        if on && !self.paused && self.base >= 0.0 {
            self.base += now.saturating_sub(self.at).as_secs_f64() * self.speed;
        }
        self.paused = on;
        self.at = now;
    }
    fn set_speed(&mut self, speed: f64, now: Duration) {
        if self.base >= 0.0 && !self.paused {
            self.base += now.saturating_sub(self.at).as_secs_f64() * self.speed;
        }
        self.speed = speed;
        self.at = now;
    }
    /// Media seconds at `now`; -1 before it was set.
    fn at(&self, now: Duration) -> f64 {
        if self.base < 0.0 {
            -1.0
        } else if self.paused {
            self.base
        } else {
            self.base + now.saturating_sub(self.at).as_secs_f64() * self.speed
        }
    }
}

#[derive(Default)]
struct Requests {
    seek: Option<f64>,
    restart: bool,
    audio: Option<i32>,
    sub: Option<(i32, bool)>,
    /// A subtitle file the viewer gives while this plays.
    add_sub: Option<wmp_core::subtitles::SidecarTrack>,
    /// What comes after this file, when that was said: `Some(None)` is nothing.
    next: Option<Option<PathBuf>>,
}

#[derive(Default)]
struct Info {
    notice: Option<String>,
    audio_tracks: Vec<TrackInfo>,
    sub_tracks: Vec<TrackInfo>,
    current_audio: i32,
    current_sub: i32,
    current_sub_external: bool,
    title: String,
    tags: Tags,
    cover: Option<CoverArt>,
    audio_only: bool,
    chapters: Vec<Chapter>,
    stats: PlayerStats,
}

/// What the player shares with the window: events, the frame slot.
struct Outputs {
    handler: Mutex<Option<Arc<dyn Fn(Event) + Send + Sync>>>,
    frame: Mutex<Option<Arc<VideoFrame>>>,
    serial: AtomicU64,
    /// Counts every change a window would show; see [`Player::changed`].
    changes: AtomicU64,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Outputs {
    fn emit(&self, e: Event) {
        let h = lock(&self.handler).clone();
        let picture = e == Event::Frame;
        if let Some(h) = h {
            h(e);
        }
        // A new picture is the frame slot's business, not a change of state.
        if !picture {
            self.bump();
        }
    }

    /// Something a window shows has changed: count it and wake whoever sleeps until it does.
    fn bump(&self) {
        self.changes.fetch_add(1, Ordering::AcqRel);
        let w = lock(&self.waker).clone();
        if let Some(w) = w {
            w();
        }
    }
}

/// Everything one playing session's threads share.
struct Shared {
    /// Time for the wall clock, the ticker and the pacing: the audio output's.
    clock: SharedClock,
    out: Arc<Outputs>,
    audio: Arc<AudioOutput>,
    opts: OpenOptions,
    stop: AtomicBool,
    demux: Arc<Signal>,
    vq: PacketQueue,
    aq: PacketQueue,
    req: Mutex<Requests>,

    paused: AtomicBool,
    pause_mu: Mutex<()>,
    pause_cv: Condvar,

    opened: AtomicBool,
    failed: Mutex<Option<String>>,
    eof: AtomicBool,
    video_done: AtomicBool,
    audio_done: AtomicBool,
    ended_sent: AtomicBool,
    got_frame: AtomicBool,
    position: AtomicF64,
    /// The stream's first timestamp in seconds.
    first_sec: AtomicF64,
    duration: AtomicF64,
    /// The stretch of playback whose sound has begun.
    audio_started: AtomicU64,
    /// The stretch of playback being played (see [`Place`]); it only changes with the wall clock locked.
    seek_gen: AtomicU64,
    v_index: AtomicI32,
    a_index: AtomicI32,
    wall: Mutex<Wall>,
    /// Media seconds per second of real time, for the sound, the picture and the clock.
    speed: AtomicF64,
    sound_delay: AtomicF64,
    /// How far the file has been read, in seconds of its own time.
    demuxed_to: AtomicF64,
    /// The picture thread holds a frame back until its time: nothing is late, so nothing is stuck.
    pacing: AtomicBool,
    stalled: AtomicBool,
    /// Pictures to show although playback is paused: a seek's, and frames stepped to.
    owed: AtomicU32,
    /// Frames were stepped through while paused, so the sound is behind the picture.
    stepped: AtomicBool,
    /// How long one picture lasts, from the last two decoded.
    frame_secs: AtomicF64,
    /// Play this stretch over and over, in seconds of the stream.
    repeat: Mutex<Option<(f64, f64)>>,
    /// Some sound has been decoded.
    heard_any: AtomicBool,
    tick_mu: Mutex<()>,
    tick_cv: Condvar,
    info: Mutex<Info>,
    /// Where the file that is heard begins on the sound's time line.
    base: AtomicF64,
    joint: Mutex<Option<Joint>>,
    /// Which loudness the files' tags are followed for ([`Level`]).
    level: Arc<AtomicU8>,
    /// The window says nobody sees the picture.
    unseen: Arc<AtomicBool>,
    /// The picture thread is making none because of that.
    hidden: AtomicBool,
    /// The reader gave the file's end although more may come.
    left_early: AtomicBool,
    cues: Mutex<VecDeque<SubtitleCue>>,
    next_cue: AtomicU64,
    frames_decoded: AtomicI64,
    frames_shown: AtomicI64,
    frames_dropped: AtomicI64,
    thread: Mutex<Option<JoinHandle<()>>>,
    volume: AtomicF64,
    /// What a [`Renderer`] shows of this.
    rendered: Mutex<rendered::Now>,
    ticking: Mutex<Option<JoinHandle<()>>>,
}

impl Shared {
    /// The disc's time for a time in the stream.
    fn disc_time(&self, stream_sec: f64) -> f64 {
        self.opts
            .timeline
            .disc_time(stream_sec, self.first_sec.load())
    }

    /// The stream's time for a time on the disc.
    fn stream_time(&self, disc_sec: f64) -> f64 {
        self.opts
            .timeline
            .stream_time(disc_sec, self.first_sec.load())
    }

    fn fail(&self, message: &str) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        *lock(&self.failed) = Some(message.to_string());
        self.out.emit(Event::Failed(message.to_string()));
    }

    // ---- the wall clock, when there is no sound to follow
    fn set_wall(&self, t: f64) {
        lock(&self.wall).start(t, self.clock.now());
    }
    /// Does `f` to what playback shows of itself (the clock, the position, what is over), unless a seek has gone
    /// elsewhere since `generation`: then it does nothing, and says so. A seek can't come in between.
    fn if_still(&self, generation: u64, f: impl FnOnce(&mut Wall)) -> bool {
        let mut w = lock(&self.wall);
        if w.generation != generation {
            return false;
        }
        f(&mut w);
        true
    }
    fn pause_wall(&self, on: bool) {
        lock(&self.wall).pause(on, self.clock.now());
    }
    /// The clock goes on from where it is, at another speed.
    fn set_wall_speed(&self, speed: f64) {
        lock(&self.wall).set_speed(speed, self.clock.now());
    }
    fn wall(&self) -> f64 {
        lock(&self.wall).at(self.clock.now())
    }
    /// The time the picture should be at now: the sound being heard, or the wall clock.
    fn clock(&self) -> f64 {
        if self.a_index.load(Ordering::Acquire) >= 0
            && !self.audio_done.load(Ordering::Acquire)
            && self.audio_started.load(Ordering::Acquire) == self.seek_gen.load(Ordering::Acquire)
        {
            let a = self.audio.position_sec();
            if a >= 0.0 {
                return a;
            }
        }
        self.wall()
    }
    /// The time the picture should be at: later than the sound when the sound is to come later.
    fn picture_clock(&self) -> f64 {
        let now = self.clock();
        if now < 0.0 {
            now
        } else {
            (now + self.sound_delay.load()).max(0.0)
        }
    }
    /// The sound's time line has come this far: the file that was joined on is the one that plays, once it is heard.
    fn heard(&self, at: f64) {
        let joint = lock(&self.joint).take_if(|j| at >= j.base);
        let Some(joint) = joint else { return };
        *lock(&self.info) = joint.info;
        self.duration.store(joint.duration);
        self.first_sec.store(joint.start_us as f64 / 1e6);
        self.a_index.store(joint.a_index, Ordering::Release);
        self.demuxed_to.store(0.0);
        self.base.store(joint.base);
        self.out.emit(Event::Next(joint.path));
        self.demux.notify();
    }
    fn audio_only_now(&self) -> bool {
        // With the picture not being made, the sound says where we are as well.
        if self.hidden.load(Ordering::Acquire) {
            return true;
        }
        self.v_index.load(Ordering::Acquire) < 0
    }

    fn wait_while_paused(&self) {
        if !self.paused.load(Ordering::Acquire) {
            return;
        }
        let mut g = lock(&self.pause_mu);
        while self.paused.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
            g = self.pause_cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    /// The picture thread's wait: paused, but not while a picture is owed.
    fn wait_for_picture(&self) {
        if !self.paused.load(Ordering::Acquire) {
            return;
        }
        let mut g = lock(&self.pause_mu);
        while self.paused.load(Ordering::Acquire)
            && self.owed.load(Ordering::Acquire) == 0
            && !self.stop.load(Ordering::Acquire)
        {
            g = self.pause_cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    /// Asks the picture thread for `n` pictures although playback is paused.
    fn owe(&self, n: u32) {
        let _g = lock(&self.pause_mu);
        self.owed.store(n, Ordering::Release);
        self.pause_cv.notify_all();
    }
    /// The start of the stretch being repeated, when `t` has reached its end coming from inside it (`from`).
    fn repeat_back(&self, from: f64, t: f64) -> Option<f64> {
        let (a, b) = (*lock(&self.repeat))?;
        (from >= 0.0 && from < b && t >= b).then_some(a)
    }
    fn go_to(&self, sec: f64) {
        lock(&self.req).seek = Some(sec);
        self.demux.notify();
    }
    /// Sleeps until `d` of the clock after `since`, but wakes for a stop, a pause or a seek away from `generation`.
    fn sleep(&self, generation: u64, since: Duration, d: Duration) {
        let g = lock(&self.pause_mu);
        // Each of these is set before its setter takes this lock to notify, so none can slip past.
        if self.stop.load(Ordering::Acquire)
            || self.paused.load(Ordering::Acquire)
            || self.seek_gen.load(Ordering::Acquire) != generation
        {
            return;
        }
        drop(self.clock.wait(&self.pause_cv, g, since, d));
    }
    fn wake_all(&self) {
        self.vq.wake();
        self.aq.wake();
        {
            let _g = lock(&self.pause_mu);
            self.pause_cv.notify_all();
        }
        self.audio.wake();
        self.demux.notify();
        self.wake_ticker();
    }

    /// Seconds of the media read from the file past `here` (stream time), never past its end.
    fn buffered(&self, here: f64) -> f64 {
        let ahead = (self.demuxed_to.load() - here).max(0.0);
        let d = self.duration.load();
        if d > 0.0 {
            ahead.min((d - here).max(0.0))
        } else {
            ahead
        }
    }

    fn wake_ticker(&self) {
        let _g = lock(&self.tick_mu);
        self.tick_cv.notify_all();
    }

    /// Whether anything is expected to change by itself: playing, and not over.
    fn watching(&self) -> bool {
        self.opened.load(Ordering::Acquire)
            && !self.paused.load(Ordering::Acquire)
            && !self.ended_sent.load(Ordering::Acquire)
            && lock(&self.failed).is_none()
    }

    fn check_ended(&self) {
        if self.video_done.load(Ordering::Acquire)
            && self.audio_done.load(Ordering::Acquire)
            && self.eof.load(Ordering::Acquire)
            && !self.ended_sent.load(Ordering::Acquire)
        {
            // A stretch being repeated that reaches the end of the file starts over.
            let repeat = *lock(&self.repeat);
            if let Some((a, _)) = repeat {
                self.go_to(a);
                return;
            }
            if self.ended_sent.swap(true, Ordering::AcqRel) {
                return;
            }
            // From the start to the end and not one picture or sound: say so rather than just stop.
            if self.opts.start_sec <= 0.0
                && self.frames_decoded.load(Ordering::Relaxed) == 0
                && !self.heard_any.load(Ordering::Acquire)
            {
                self.fail(tr(
                    "Nothing in this file could be played: it may be damaged.",
                ));
                return;
            }
            // Time stands still at the end.
            self.pause_wall(true);
            self.out.emit(Event::Ended);
        }
    }

    fn flush_all(&self, target: f64) {
        self.vq.clear();
        self.aq.clear();
        let generation = {
            let mut w = lock(&self.wall);
            let generation = self.seek_gen.fetch_add(1, Ordering::AcqRel) + 1;
            w.generation = generation;
            w.start(target + self.base.load(), self.clock.now());
            w.paused = self.paused.load(Ordering::Acquire);
            self.video_done
                .store(self.v_index.load(Ordering::Acquire) < 0, Ordering::Release);
            self.audio_done
                .store(self.a_index.load(Ordering::Acquire) < 0, Ordering::Release);
            self.ended_sent.store(false, Ordering::Release);
            self.eof.store(false, Ordering::Release);
            generation
        };
        self.audio.clear(generation);
        let place = Place {
            generation,
            until: target,
        };
        self.demuxed_to.store(target.max(0.0));
        self.stepped.store(false, Ordering::Release);
        self.owe(u32::from(self.paused.load(Ordering::Acquire)));
        if self.v_index.load(Ordering::Acquire) >= 0 {
            self.vq.push(Item::Flush(place));
        }
        if self.a_index.load(Ordering::Acquire) >= 0 {
            self.aq.push(Item::Flush(place));
        }
        lock(&self.cues).clear();
        // A video thread sleeping for its frame's time must look again.
        self.wake_all();
        // The picture may have left the end, or the place; the window should look.
        self.out.bump();
    }
}

/// A name from a file, cut to a length a list can hold.
fn shortened(s: &str) -> String {
    s.chars().take(MAX_NAME).collect()
}

fn tag(md: &ffm::DictionaryRef<'_>, key: &str) -> String {
    shortened(md.get(key).unwrap_or(""))
}

// ------------------------------------------------------------------ opening

struct Opened {
    input: Input,
    /// The file being read, when it is one.
    path: Option<PathBuf>,
    vdec: Option<(ffm::decoder::Video, Rational)>,
    adec: Option<AudioDec>,
    sdec: Option<(ffm::decoder::Subtitle, Rational)>,
    v_index: i32,
    a_index: i32,
    s_index: i32,
    start_us: i64,
    sidecars: Vec<Vec<SubtitleCue>>,
    /// Set when the video decoder is the hardware one (or stands in for it in a test): what it takes to leave it.
    hw_watch: Option<HwWatch>,
    /// The picture, when a renderer shows it.
    rendered: Option<Picture>,
}

pub(crate) fn open_options(formats: &str, protocols: &str) -> Dictionary<'static> {
    let mut d = Dictionary::new();
    d.set("format_whitelist", formats);
    d.set("protocol_whitelist", protocols);
    d
}

/// An MP4 in fragments that is still coming: its bytes start as an MP4's do, and it can't say how long it is (the
/// server's HLS, one segment after the other). The source is left at its start.
fn endless_mp4(io: &mut dyn ByteSource) -> bool {
    let mut head = [0; 8];
    let mp4 = io.read_exact(&mut head).is_ok() && matches!(&head[4..], b"ftyp" | b"styp" | b"moov");
    let endless = mp4 && io.seek(SeekFrom::End(0)).is_err();
    io.seek(SeekFrom::Start(0)).is_ok() && endless
}

fn open_input(
    sh: &Arc<Shared>,
    src: MediaSource,
) -> Result<(Input, Option<PathBuf>, bool), String> {
    let stop = sh.clone();
    let interrupt = move || stop.stop.load(Ordering::Acquire);
    match src {
        MediaSource::File(path) => match open_steady(sh, &path, interrupt) {
            Ok(i) => Ok((i, Some(path), false)),
            Err(e) => {
                log::debug!("open {}: {e}", path.display());
                Err(match std::fs::metadata(&path) {
                    Ok(m) if m.len() == 0 => tr("This file is empty."),
                    Ok(_) => return Err(formats::not_opened(&path)),
                    Err(_) => tr("This file can't be found."),
                }
                .to_string())
            }
        },
        MediaSource::Cd(opener) => {
            let source = opener()?;
            let stream = CdStream::new(source)?;
            let io = StreamIo::from_read_seek(stream)
                .map_err(|_| tr("This CD couldn't be read.").to_string())?;
            format::input_from_stream_with_interrupt(
                io,
                Some("cd.wav"),
                Some(open_options("wav", "none")),
                interrupt,
            )
            .map(|i| (i, None, true))
            .map_err(|_| tr("This CD couldn't be read.").to_string())
        }
        MediaSource::Stream { mut io, name } => {
            let mut options = open_options(media_formats(), "none");
            // Such a film would be read to its last fragment before the first picture, and every segment of it asked
            // for. Not for others: without that walk, a file with no list of its fragments has no length and no seeking.
            if endless_mp4(&mut *io) {
                options.set("fflags", "+ignidx");
            }
            let io = StreamIo::from_read_seek(io)
                .map_err(|_| tr("This part of the disc couldn't be read.").to_string())?;
            format::input_from_stream_with_interrupt(io, Some(&name), Some(options), interrupt)
                .map(|i| (i, None, false))
                .map_err(|_| tr("This part of the disc couldn't be read.").to_string())
        }
    }
}

fn open_decoder(
    params: codec::Parameters,
    hw: Option<&Arc<ff::HwDevice>>,
    video: bool,
) -> Option<(codec::Context, bool)> {
    let mut ctx = codec::Context::from_parameters(params).ok()?;
    let mut used_hw = false;
    if video {
        ff::limit_pixels(&mut ctx);
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let size = ff::traits_of(&ctx);
        let threads = video_threads(cores, size.width, size.height).min(room::here().threads);
        if let Some(dev) = hw.filter(|d| d.offered_for(&ctx)) {
            ff::use_hw(&mut ctx, dev);
            used_hw = true;
        }
        ctx.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Frame,
            count: if used_hw { 1 } else { threads },
            ..Default::default()
        });
    }
    Some((ctx, used_hw))
}

/// The video decoder for a stream: hardware where it is offered and opens, else software. Also says whether the
/// picture is one the hardware is worth using for (`every_codec` for tests says every one is).
fn open_video(
    st: &format::stream::Stream<'_>,
    hw: Option<&Arc<ff::HwDevice>>,
    every_codec: bool,
) -> Option<(ffm::decoder::Video, bool, bool)> {
    let wanted = every_codec
        || codec::Context::from_parameters(st.parameters())
            .ok()
            .is_some_and(|c| ff::worth_it(&ff::traits_of(&c)));
    if let Some(v) = open_transparent(st) {
        return Some((v, false, false));
    }
    for use_hw in [true, false] {
        let (ctx, used) = open_decoder(st.parameters(), if use_hw { hw } else { None }, true)?;
        if used != use_hw && use_hw {
            // Nothing to try with hardware: go on to the software pass directly.
            continue;
        }
        let id = ctx.id();
        let mut dec = ctx.decoder();
        dec.set_packet_time_base(st.time_base());
        // Where the hardware decoder is a decoder of its own (Android's MediaCodec), it is opened by name.
        let opened = match ff::hw_decoder(id).filter(|_| used) {
            Some(codec) => dec.open_as(codec).and_then(|o| o.video()),
            None => dec.video(),
        };
        if let Ok(v) = opened {
            return Some((v, used, wanted));
        }
    }
    None
}

/// VP8 or VP9 with transparency: only libvpx reads its second picture, and only when asked for by name.
fn open_transparent(st: &format::stream::Stream<'_>) -> Option<ffm::decoder::Video> {
    if st.metadata().get("alpha_mode") != Some("1") {
        return None;
    }
    let name = match st.parameters().id() {
        codec::Id::VP8 => "libvpx",
        codec::Id::VP9 => "libvpx-vp9",
        _ => return None,
    };
    let codec = ffm::decoder::find_by_name(name)?;
    let (ctx, _) = open_decoder(st.parameters(), None, true)?;
    let mut dec = ctx.decoder();
    dec.set_packet_time_base(st.time_base());
    dec.open_as(codec).and_then(|o| o.video()).ok()
}

/// The sound decoder for a stream of the file that begins at `base` on the sound's time line.
fn open_audio(
    st: &format::stream::Stream<'_>,
    start_us: i64,
    base: f64,
    loudness: Loudness,
) -> Option<AudioDec> {
    let (ctx, _) = open_decoder(st.parameters(), None, false)?;
    let mut dec = ctx.decoder();
    dec.set_packet_time_base(st.time_base());
    Some(AudioDec {
        dec: dec.audio().ok()?,
        tb: st.time_base(),
        start_us,
        base,
        loudness,
    })
}

fn open_subtitle(
    st: &format::stream::Stream<'_>,
    palette: &[u32],
) -> Option<(ffm::decoder::Subtitle, Rational)> {
    let (mut ctx, _) = open_decoder(st.parameters(), None, false)?;
    ff::set_dvd_palette(&mut ctx, palette);
    let mut dec = ctx.decoder();
    dec.set_packet_time_base(st.time_base());
    Some((dec.subtitle().ok()?, st.time_base()))
}

fn codec_name(id: codec::Id) -> String {
    id.name().to_string()
}

fn track_of(st: &format::stream::Stream<'_>) -> TrackInfo {
    let md = st.metadata();
    TrackInfo {
        index: st.index() as i32,
        language: tag(&md, "language"),
        title: tag(&md, "title"),
        codec: codec_name(st.parameters().id()),
        is_default: st
            .disposition()
            .contains(format::stream::Disposition::DEFAULT),
        forced: st
            .disposition()
            .contains(format::stream::Disposition::FORCED),
        ..Default::default()
    }
}

fn is_cover(st: &format::stream::Stream<'_>) -> bool {
    st.disposition()
        .contains(format::stream::Disposition::ATTACHED_PIC)
}

/// How long a file is, in seconds; 0 when it doesn't say.
pub(crate) fn duration_of(input: &Input) -> f64 {
    let seconds = input.duration() as f64 / f64::from(ffm::ffi::AV_TIME_BASE);
    if input.duration() > 0 && seconds <= MAX_DURATION {
        seconds
    } else {
        0.0
    }
}

/// Opens a file for reading, with only what a media file may be.
pub(crate) fn open_file(
    path: &std::path::Path,
    interrupt: impl Fn() -> bool + Send + 'static,
) -> Result<Input, ffm::Error> {
    format::input_with_interrupt_and_dictionary(
        path,
        interrupt,
        open_options(media_formats(), ALLOWED_PROTOCOLS),
    )
}

/// [`open_file`], reading through [`SteadyFile`](crate::steady::SteadyFile): the file that is played.
fn open_steady(
    sh: &Arc<Shared>,
    path: &std::path::Path,
    interrupt: impl Fn() -> bool + Send + 'static,
) -> Result<Input, ffm::Error> {
    let file = SteadyFile::open(path.to_path_buf(), sh.clone(), steady::PATIENCE)
        .map_err(|_| ffm::Error::InvalidData)?;
    let io = StreamIo::from_read_seek(file)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    format::input_from_stream_with_interrupt(
        io,
        name.as_deref(),
        Some(open_options(media_formats(), "none")),
        interrupt,
    )
}

impl steady::Around for Arc<Shared> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn asked(&self) -> bool {
        let r = lock(&self.req);
        r.seek.is_some() || r.restart || r.audio.is_some() || r.sub.is_some() || r.add_sub.is_some()
    }

    fn playing(&self) -> bool {
        self.opened.load(Ordering::Acquire)
    }

    fn left_early(&self) {
        self.left_early.store(true, Ordering::Release);
    }

    fn waiting(&self, what: Option<steady::Wait>) {
        let more = tr("This file is still being written: waiting for more of it.").to_string();
        let back = tr("The drive or network share doesn't answer: waiting for it.").to_string();
        {
            let mut info = lock(&self.info);
            match what {
                Some(steady::Wait::More) => info.notice = Some(more),
                Some(steady::Wait::Back) => info.notice = Some(back),
                None if info.notice == Some(more) || info.notice == Some(back) => {
                    info.notice = None
                }
                None => {}
            }
        }
        self.out.bump();
    }
}

/// Opens a file to follow another without a pause. Only sound does: a film, or a file with subtitles beside it, opens
/// the usual way.
fn open_next(
    sh: &Arc<Shared>,
    path: &std::path::Path,
    base: f64,
) -> Option<(Input, AudioDec, Joint)> {
    if !wmp_core::subtitles::find_sidecars(path).is_empty() {
        return None;
    }
    let stop = sh.clone();
    let mut input = open_file(path, move || stop.stop.load(Ordering::Acquire))
        .map_err(|e| log::debug!("the next file: {e}"))
        .ok()?;
    let film = input
        .streams()
        .any(|s| s.parameters().medium() == media::Type::Video && !is_cover(&s));
    if film {
        return None;
    }
    let a_index = input.streams().best(media::Type::Audio)?.index() as i32;
    let start_us = ff::start_time_us(&input);
    let loudness = crate::tags::loudness_of(&input);
    let dec = open_audio(&input.stream(a_index as usize)?, start_us, base, loudness)?;
    let mut info = Info {
        title: shortened(input.metadata().get("title").unwrap_or("")),
        tags: crate::tags::tags_of(&input),
        audio_only: true,
        current_audio: a_index,
        current_sub: -1,
        ..Info::default()
    };
    info.stats.audio_codec = dec.dec.id().name().to_string();
    for st in input.streams() {
        if is_cover(&st) {
            info.cover = ff::attached_pic(&input, st.index())
                .map(CoverArt)
                .or(info.cover.take());
        } else if st.parameters().medium() == media::Type::Audio
            && info.audio_tracks.len() < MAX_TRACKS
        {
            let mut track = track_of(&st);
            track.channels = ff::stream_channels(&st);
            info.audio_tracks.push(track);
        }
    }
    info.chapters = chapters_of(sh, &input, start_us);
    for i in 0..input.streams().count() {
        if i as i32 != a_index {
            ff::set_discard(&mut input, i, true);
        }
    }
    let joint = Joint {
        path: path.to_path_buf(),
        base,
        a_index,
        start_us,
        duration: duration_of(&input),
        info,
    };
    Some((input, dec, joint))
}

fn chapters_of(sh: &Shared, input: &Input, start_us: i64) -> Vec<Chapter> {
    input
        .chapters()
        .filter(|c| c.time_base().denominator() > 0)
        .take(MAX_CHAPTERS)
        .map(|c| {
            let tb = c.time_base();
            let first = start_us as f64 / 1e6;
            let start = (ff::seconds(c.start(), tb) - first).max(0.0);
            let end = (ff::seconds(c.end(), tb) - first).max(start);
            Chapter {
                start: sh.disc_time(start),
                end: sh.disc_time(end),
                title: tag(&c.metadata(), "title"),
            }
        })
        .collect()
}

/// Builds a cue from a decoded subtitle. `frame` is the picture's size, for bitmap placement.
fn cue_from(
    sub: &codec::subtitle::Subtitle,
    start: f64,
    end: f64,
    frame: (u32, u32),
    id: u64,
) -> Option<SubtitleCue> {
    let mut cue = SubtitleCue {
        start: start + sub.start() as f64 / 1000.0,
        end,
        text: String::new(),
        image: None,
        forced: false,
        id,
    };
    for (r, forced) in ff::subtitle_rects(sub) {
        cue.forced |= forced;
        match r {
            ff::SubRect::Ass(a) => {
                if !cue.text.is_empty() {
                    cue.text.push('\n');
                }
                cue.text.push_str(&ass_text(&a));
            }
            ff::SubRect::Text(t) => {
                if !cue.text.is_empty() {
                    cue.text.push('\n');
                }
                cue.text.push_str(&t);
            }
            ff::SubRect::Bitmap {
                x, y, w, h, rgba, ..
            } if frame.0 > 0 && frame.1 > 0 => {
                cue.image = Some(SubtitleImage {
                    width: w,
                    height: h,
                    rgba: Arc::new(rgba),
                    rect: [
                        x as f32 / frame.0 as f32,
                        y as f32 / frame.1 as f32,
                        w as f32 / frame.0 as f32,
                        h as f32 / frame.1 as f32,
                    ],
                });
            }
            ff::SubRect::Bitmap { .. } => {}
        }
    }
    (cue.image.is_some() || !cue.text.is_empty()).then_some(cue)
}

/// Keeps a subtitle file's lines, and says how it is listed.
fn sidecar(
    sh: &Shared,
    side: wmp_core::subtitles::SidecarTrack,
    sidecars: &mut Vec<Vec<SubtitleCue>>,
) -> TrackInfo {
    let line = |c: wmp_core::subtitles::SubtitleCue| SubtitleCue {
        start: c.start,
        end: c.end,
        text: c.text,
        image: None,
        forced: false,
        id: sh.next_cue.fetch_add(1, Ordering::Relaxed),
    };
    sidecars.push(side.cues.into_iter().map(line).collect());
    TrackInfo {
        index: sidecars.len() as i32 - 1,
        external: true,
        language: side.language,
        title: side.title,
        ..Default::default()
    }
}

fn open_session(sh: &Arc<Shared>, src: MediaSource) -> Result<Opened, String> {
    let (input, path, is_cd) = open_input(sh, src)?;
    let mut input = input;
    let mut sidecars = Vec::new();
    let mut sub_tracks: Vec<TrackInfo> = Vec::new();
    let mut audio_tracks: Vec<TrackInfo> = Vec::new();
    let mut embedded_subs: Vec<TrackInfo> = Vec::new();
    if let (Some(p), false) = (&path, is_cd) {
        for side in wmp_core::subtitles::find_sidecars(p) {
            sub_tracks.push(sidecar(sh, side, &mut sidecars));
        }
    }
    let mut cover = None;
    for st in input.streams() {
        if is_cover(&st) {
            cover = ff::attached_pic(&input, st.index()).map(CoverArt).or(cover);
            continue;
        }
        let mut t = track_of(&st);
        match st.parameters().medium() {
            media::Type::Audio if audio_tracks.len() < MAX_TRACKS => {
                t.channels = ff::stream_channels(&st);
                audio_tracks.push(t);
            }
            media::Type::Subtitle if embedded_subs.len() < MAX_TRACKS => embedded_subs.push(t),
            _ => {}
        }
    }
    embedded_subs.extend(sub_tracks);
    let sub_tracks = embedded_subs;

    // The stream the file itself prefers, and no more decoders than needed.
    let attached: Vec<usize> = input
        .streams()
        .filter(|s| {
            s.disposition()
                .contains(format::stream::Disposition::ATTACHED_PIC)
        })
        .map(|s| s.index())
        .collect();
    let mut v_index = input
        .streams()
        .best(media::Type::Video)
        .map(|s| s.index() as i32)
        .unwrap_or(-1);
    if attached.contains(&(v_index.max(0) as usize)) && v_index >= 0 {
        v_index = -1;
    }
    let mut a_index = input
        .streams()
        .best(media::Type::Audio)
        .map(|s| s.index() as i32)
        .unwrap_or(-1);
    let n = input.streams().count();
    for i in 0..n {
        if i as i32 != v_index && i as i32 != a_index {
            ff::set_discard(&mut input, i, true);
        }
    }
    if v_index < 0 && a_index < 0 {
        return Err(
            tr("This file has no picture or sound that WittyMediaPlayer can play.").to_string(),
        );
    }
    let (need_video, need_audio) = (v_index >= 0, a_index >= 0);
    let mut notice = None;
    let too_large = v_index >= 0
        && input.stream(v_index as usize).is_some_and(|s| {
            let (w, h) = ff::stream_size(&s);
            u64::from(w) * u64::from(h) > ff::MAX_PIXELS
        });
    if too_large {
        ff::set_discard(&mut input, v_index as usize, true);
        v_index = -1;
        if a_index < 0 {
            return Err(tr("This picture is too large to play.").to_string());
        }
        notice = Some(tr("The picture is too large to play, so there is only sound.").to_string());
    }
    // Such Dolby Vision (profile 5) comes out green and purple without its own mapping: it is refused with words
    // rather than shown wrong.
    if v_index >= 0
        && input
            .stream(v_index as usize)
            .is_some_and(|s| ff::dolby_vision_only(&s))
    {
        return Err(tr(
            "The colours of this file can't be shown correctly yet, so it isn't played.",
        )
        .to_string());
    }
    let rendered = sh
        .opts
        .renderer
        .as_ref()
        .filter(|_| v_index >= 0)
        .and_then(|r| {
            let picture = ff::picture_of(&input.stream(v_index as usize)?);
            r.takes_picture(&picture).then_some(picture)
        });
    let test = sh.opts.hw_test;
    let hw = (sh.opts.hardware && v_index >= 0 && rendered.is_none())
        .then(|| input.stream(v_index as usize))
        .flatten()
        .and_then(|s| codec::Context::from_parameters(s.parameters()).ok())
        .and_then(|c| ff::HwDevice::for_video(&c, test.wrong_device, test.every_codec))
        .map(Arc::new);
    let hw = hw.as_ref();
    let mut vdec = None;
    let mut hw_used = false;
    let mut hw_wanted = false;
    let mut hw_watch = None;
    if v_index >= 0 && rendered.is_none() {
        let every = sh.opts.hw_test.every_codec;
        match input
            .stream(v_index as usize)
            .and_then(|s| open_video(&s, hw, every).map(|v| (v, s.parameters())))
        {
            Some(((d, used, wanted), params)) => {
                hw_used = used;
                hw_wanted = wanted;
                let fail_after = sh.opts.hw_test.fail_after_frames;
                if used || fail_after.is_some() {
                    hw_watch = Some(HwWatch::new(params, !used, fail_after));
                }
                vdec = Some((
                    d,
                    input
                        .stream(v_index as usize)
                        .map(|s| s.time_base())
                        .unwrap_or(Rational(1, 90000)),
                ));
            }
            None => v_index = -1,
        }
    }
    let mut adec = None;
    if a_index >= 0 {
        let (start_us, loudness) = (ff::start_time_us(&input), crate::tags::loudness_of(&input));
        match input
            .stream(a_index as usize)
            .and_then(|s| open_audio(&s, start_us, 0.0, loudness))
        {
            Some(d) => adec = Some(d),
            None => a_index = -1,
        }
    }
    // What was there and couldn't be decoded is named.
    let words = |wanted: bool, kind: media::Type| {
        wanted
            .then(|| input.streams().best(kind))
            .flatten()
            .map(|s| formats::codec_words(&s.parameters()))
    };
    let lost_video = words(need_video && v_index < 0 && !too_large, media::Type::Video);
    let lost_audio = words(need_audio && a_index < 0, media::Type::Audio);
    if v_index < 0 && a_index < 0 {
        let none = || tr("none").to_string();
        return Err(filled(
            "WittyMediaPlayer can't decode this file. Container: {container}. Picture: {picture}. Sound: {sound}.",
            &[
                ("container", &formats::container(&input)),
                ("picture", &lost_video.unwrap_or_else(none)),
                ("sound", &lost_audio.unwrap_or_else(none)),
            ],
        ));
    }
    if let Some(codec) = lost_video {
        notice = Some(filled(
            "The picture ({codec}) can't be decoded, so there is only sound.",
            &[("codec", &codec)],
        ));
    } else if let Some(codec) = lost_audio {
        notice = Some(filled(
            "The sound ({codec}) can't be decoded, so there is only the picture.",
            &[("codec", &codec)],
        ));
    }
    sh.duration.store(duration_of(&input));
    let start_us = ff::start_time_us(&input);
    sh.first_sec.store(start_us as f64 / 1e6);

    // Forced subtitle tracks show by themselves, as the file asks.
    let mut current_sub = -1;
    let mut sdec = None;
    let mut s_index = -1;
    if let Some(t) = sub_tracks.iter().find(|t| t.forced && !t.external) {
        current_sub = t.index;
        ff::set_discard(&mut input, t.index as usize, false);
        sdec = input
            .stream(t.index as usize)
            .and_then(|s| open_subtitle(&s, &sh.opts.sub_palette));
        if sdec.is_some() {
            s_index = t.index;
        }
    }
    let chapters = chapters_of(sh, &input, start_us);
    {
        let mut info = lock(&sh.info);
        info.chapters = chapters;
        info.title = shortened(input.metadata().get("title").unwrap_or(""));
        info.tags = crate::tags::tags_of(&input);
        info.notice = notice;
        info.cover = cover;
        info.audio_only = v_index < 0;
        info.audio_tracks = audio_tracks;
        info.sub_tracks = sub_tracks;
        info.current_audio = a_index;
        info.current_sub = current_sub;
        // The video thread says so with the first picture the hardware really delivers.
        info.stats.hw_decode = rendered.is_some();
        if sh.opts.hardware && hw_wanted && !hw_used {
            let why = if hw.is_none() {
                tr("no hardware decoder could be started: decoding in software")
            } else {
                tr("the hardware decoder wouldn't open this video: decoding in software")
            };
            log::info!("{why}");
            info.stats.hw_note = why.to_string();
        }
        if let Some((v, _)) = &vdec {
            info.stats.video_codec = v.id().name().to_string();
        }
        if let Some(picture) = &rendered {
            info.stats.video_codec.clone_from(&picture.codec);
            (info.stats.width, info.stats.height) = (picture.width, picture.height);
        }
        if let Some(a) = &adec {
            info.stats.audio_codec = a.dec.id().name().to_string();
        }
    }
    Ok(Opened {
        input,
        path,
        vdec,
        adec,
        sdec,
        v_index,
        a_index,
        s_index,
        start_us,
        sidecars,
        hw_watch,
        rendered,
    })
}

// ------------------------------------------------------------------ the demux thread

struct Demux {
    sh: Arc<Shared>,
    input: Input,
    start_us: i64,
    v_index: i32,
    a_index: i32,
    s_index: i32,
    sdec: Option<(ffm::decoder::Subtitle, Rational)>,
    sidecars: Vec<Vec<SubtitleCue>>,
    /// Each stream's time base, by index.
    tbs: Vec<Rational>,
    loudness: Loudness,
    /// How far into the file the last picture and sound packets reach, in seconds.
    v_end: f64,
    a_end: f64,
    /// Where the file that is read begins on the sound's time line.
    base: f64,
    next: Option<PathBuf>,
    /// The file that is read isn't heard yet: the one before it still is.
    before: Option<Before>,
    /// The file is read to its end, but its end hasn't been passed on.
    all_read: bool,
    path: Option<PathBuf>,
    /// How many times the usual size the queues may grow to.
    read_ahead: usize,
    /// The queues have been full since they last ran dry.
    filled: bool,
    /// Damaged packets in a row.
    damaged: u32,
}

impl Demux {
    /// Notes how far the file has been read.
    fn note_read(&mut self, pkt: &codec::packet::Packet, video: bool) {
        let Some(ts) = pkt.pts().or(pkt.dts()) else {
            return;
        };
        let Some(tb) = self.tbs.get(pkt.stream()) else {
            return;
        };
        let end = ff::seconds(ts + pkt.duration().max(0), *tb) - self.start_us as f64 / 1e6;
        let slot = if video {
            &mut self.v_end
        } else {
            &mut self.a_end
        };
        *slot = slot.max(end);
        let to = match (self.v_index >= 0, self.a_index >= 0) {
            (true, true) => self.v_end.min(self.a_end),
            (true, false) => self.v_end,
            _ => self.a_end,
        };
        // What is read of the next file says nothing of the one that is heard.
        if self.before.is_none() || !self.waits() {
            self.sh.demuxed_to.store(to);
        }
    }

    /// The file that is read is still to be heard. Once it is, the one before it is let go of.
    fn waits(&mut self) -> bool {
        let waits = self.before.is_some() && lock(&self.sh.joint).is_some();
        if !waits {
            self.before = None;
        }
        waits
    }

    /// Goes on into the next file, without a pause between the two. `false` when there is none, or it can't.
    fn join(&mut self) -> bool {
        if self.v_index >= 0 || self.a_index < 0 || self.s_index >= 0 || !self.sidecars.is_empty() {
            return false;
        }
        let Some(path) = self.next.take() else {
            return false;
        };
        // The second between them only keeps the two apart on the time line: nothing is heard of it.
        let base = self.base + self.a_end.max(self.sh.duration.load()) + 1.0;
        let Some((input, dec, joint)) = open_next(&self.sh, &path, base) else {
            return false;
        };
        let tbs = input.streams().map(|st| st.time_base()).collect();
        let loudness = std::mem::replace(&mut self.loudness, dec.loudness);
        self.before = Some(Before {
            input: std::mem::replace(&mut self.input, input),
            start_us: std::mem::replace(&mut self.start_us, joint.start_us),
            a_index: std::mem::replace(&mut self.a_index, joint.a_index),
            tbs: std::mem::replace(&mut self.tbs, tbs),
            base: std::mem::replace(&mut self.base, base),
            path: std::mem::replace(&mut self.path, Some(joint.path.clone())),
            loudness,
        });
        self.sh.demuxed_to.store(self.sh.duration.load());
        *lock(&self.sh.joint) = Some(joint);
        self.a_end = 0.0;
        self.all_read = false;
        self.sh.aq.push(Item::Join(Box::new(dec)));
        true
    }

    /// Back to the file that is heard, when the next one is being read already. `true` when it was.
    fn unjoin(&mut self) -> bool {
        // Taken under its lock, so it can't begin to be heard from here on.
        let joint = lock(&self.sh.joint).take();
        let Some(before) = self.before.take() else {
            return false;
        };
        let Some(joint) = joint else {
            return false; // it is heard by now
        };
        self.input = before.input;
        self.start_us = before.start_us;
        self.a_index = before.a_index;
        self.tbs = before.tbs;
        self.base = before.base;
        self.path = before.path;
        self.loudness = before.loudness;
        self.next.get_or_insert(joint.path);
        self.all_read = false;
        let dec = self
            .input
            .stream(self.a_index as usize)
            .and_then(|s| open_audio(&s, self.start_us, self.base, self.loudness));
        self.sh.aq.clear();
        if let Some(dec) = dec {
            self.sh.aq.push(Item::Swap(Box::new(dec)));
        }
        true
    }

    /// The file ran out well before the length it gives.
    fn note_short_end(&mut self) {
        let (length, read) = (self.sh.duration.load(), self.sh.demuxed_to.load());
        if read > 0.0 && length - read > (length * 0.1).max(10.0) {
            lock(&self.sh.info).notice =
                Some(tr("This file ends early: it may be damaged or not finished.").to_string());
            self.sh.out.bump();
        }
    }

    fn set_index(&mut self) {
        self.sh.v_index.store(self.v_index, Ordering::Release);
        self.sh.a_index.store(self.a_index, Ordering::Release);
    }

    fn handle_requests(&mut self) {
        let (seek, restart, audio, sub, add_sub, next) = {
            let mut r = lock(&self.sh.req);
            (
                r.seek.take(),
                std::mem::take(&mut r.restart),
                r.audio.take(),
                r.sub.take(),
                r.add_sub.take(),
                r.next.take(),
            )
        };
        let mut seek = seek;
        let mut other = false;
        if let Some(next) = next {
            other = lock(&self.sh.joint)
                .as_ref()
                .is_some_and(|j| next.as_ref() != Some(&j.path));
            // The one that is joined on already isn't to come after itself.
            if other || !self.waits() {
                self.next = next;
            }
        }
        let asked =
            seek.is_some() || restart || audio.is_some() || sub.is_some() || add_sub.is_some();
        if (asked || other) && self.waits() {
            let keep = self.next.clone();
            if self.unjoin() {
                if other {
                    self.next = keep;
                }
                if seek.is_none() {
                    seek = Some(stream_position_of(&self.sh));
                }
            }
        }
        if let Some(side) = add_sub {
            let track = sidecar(&self.sh, side, &mut self.sidecars);
            let index = track.index;
            lock(&self.sh.info).sub_tracks.push(track);
            self.switch_subtitle(index, true);
            self.sh.out.emit(Event::TracksChanged);
        }
        if let Some((i, ext)) = sub {
            self.switch_subtitle(i, ext);
        }
        if let Some(i) = audio.filter(|&i| i != self.a_index) {
            self.switch_audio(i);
            if seek.is_none() {
                seek = Some(stream_position_of(&self.sh));
            }
        }
        if restart {
            seek = Some(0.0);
        }
        let Some(sec) = seek else { return };
        self.all_read = false;
        self.sh.flush_all(sec);
        (self.v_end, self.a_end) = (sec, sec);
        let mut ts = (sec * f64::from(ffm::ffi::AV_TIME_BASE)) as i64;
        ts += self.start_us;
        if let Err(e) = self.input.seek(ts, ..ts) {
            log::debug!("seek: {e}");
        }
    }

    fn switch_audio(&mut self, index: i32) {
        let mut next = None;
        if index >= 0 {
            let Some(d) = self
                .input
                .stream(index as usize)
                .filter(|s| s.parameters().medium() == media::Type::Audio)
                .and_then(|s| open_audio(&s, self.start_us, self.base, self.loudness))
            else {
                return;
            };
            next = Some(d);
        }
        if self.a_index >= 0 {
            ff::set_discard(&mut self.input, self.a_index as usize, true);
        }
        if index >= 0 {
            ff::set_discard(&mut self.input, index as usize, false);
        }
        self.sh.aq.clear();
        if let Some(d) = next {
            let codec = d.dec.id().name().to_string();
            self.sh.aq.push(Item::Swap(Box::new(d)));
            lock(&self.sh.info).stats.audio_codec = codec;
        }
        self.a_index = index;
        self.set_index();
        lock(&self.sh.info).current_audio = index;
        self.sh.out.emit(Event::TracksChanged);
    }

    fn switch_subtitle(&mut self, index: i32, external: bool) {
        if self.s_index >= 0 {
            ff::set_discard(&mut self.input, self.s_index as usize, true);
        }
        self.s_index = -1;
        self.sdec = None;
        {
            let mut cues = lock(&self.sh.cues);
            cues.clear();
            if external && index >= 0 {
                if let Some(side) = self.sidecars.get(index as usize) {
                    cues.extend(side.iter().cloned());
                }
            }
        }
        if !external && index >= 0 {
            ff::set_discard(&mut self.input, index as usize, false);
            if let Some(d) = self
                .input
                .stream(index as usize)
                .filter(|s| s.parameters().medium() == media::Type::Subtitle)
                .and_then(|s| open_subtitle(&s, &self.sh.opts.sub_palette))
            {
                self.sdec = Some(d);
                self.s_index = index;
                // Back a little: this stream's lines were being skipped until now.
                let mut r = lock(&self.sh.req);
                if r.seek.is_none() {
                    r.seek = Some(stream_position_of(&self.sh));
                }
            }
        }
        {
            let mut info = lock(&self.sh.info);
            info.current_sub = index;
            info.current_sub_external = external;
        }
        self.sh.out.bump();
    }

    fn decode_subtitle(&mut self, pkt: &codec::packet::Packet) {
        let Some((dec, tb)) = self.sdec.as_mut() else {
            return;
        };
        let mut sub = codec::subtitle::Subtitle::new();
        if !dec.decode(pkt, &mut sub).unwrap_or(false) {
            return;
        }
        let mut start = pkt
            .pts()
            .map(|p| ff::seconds(p, *tb))
            .unwrap_or_else(|| self.sh.position.load());
        start -= self.start_us as f64 / 1e6;
        let end_ms = sub.end();
        let end = if end_ms != u32::MAX && end_ms > 0 {
            start + end_ms as f64 / 1000.0
        } else if pkt.duration() > 0 {
            start + ff::seconds(pkt.duration(), *tb)
        } else {
            1e12
        };
        let (mut w, mut h) = {
            let i = lock(&self.sh.info);
            (i.stats.width, i.stats.height)
        };
        if w == 0 || h == 0 {
            // No picture has been decoded yet: the stream's own size places the subtitle.
            if let Some(st) = self.input.stream(self.v_index.max(0) as usize) {
                (w, h) = ff::stream_size(&st);
            }
        }
        let cue = cue_from(
            &sub,
            start,
            end,
            (w, h),
            self.sh.next_cue.fetch_add(1, Ordering::Relaxed),
        );
        let mut cues = lock(&self.sh.cues);
        // A new picture replaces the one before; an empty one only clears it.
        for c in cues.iter_mut() {
            if c.end > start && c.start < start && c.end >= 1e11 {
                c.end = start;
            }
        }
        if let Some(c) = cue {
            cues.push_back(c);
        }
        let before = self.sh.position.load() - 30.0;
        let weight = |c: &SubtitleCue| c.text.len() + c.image.as_ref().map_or(0, |i| i.rgba.len());
        let mut held: usize = cues.iter().map(weight).sum();
        while cues.front().is_some_and(|c| c.end < before)
            || cues.len() > MAX_CUES
            || (held > MAX_CUE_BYTES && cues.len() > 1)
        {
            held -= cues.pop_front().map_or(0, |c| weight(&c));
        }
    }

    fn run(
        mut self,
        vdec: Option<(ffm::decoder::Video, Rational)>,
        adec: Option<AudioDec>,
        hw_watch: Option<HwWatch>,
        rendered: Option<Picture>,
    ) {
        let sh = self.sh.clone();
        self.set_index();
        sh.video_done.store(self.v_index < 0, Ordering::Release);
        sh.audio_done.store(self.a_index < 0, Ordering::Release);
        if sh.stop.load(Ordering::Acquire) {
            return;
        }
        sh.opened.store(true, Ordering::Release);
        sh.wake_ticker();
        sh.out.emit(Event::Opened);
        sh.out.emit(Event::TracksChanged);

        let start = sh.stream_time(sh.opts.start_sec);
        if sh.opts.start_sec > 0.0 {
            lock(&sh.req).seek = Some(start);
        } else {
            sh.set_wall(-1.0);
        }
        // No seek has been carried out yet: only this thread does.
        let place = Place {
            generation: sh.seek_gen.load(Ordering::Acquire),
            until: -1.0,
        };
        let mut children = Vec::new();
        let shown = sh.opts.renderer.clone().zip(rendered);
        let by_renderer = shown.is_some();
        if let Some((v, tb)) = vdec {
            let s = sh.clone();
            let start_us = self.start_us;
            let stream_sar = self
                .input
                .stream(self.v_index as usize)
                // SAFETY: the stream is the input's own, alive for this borrow; only a plain field is read.
                .and_then(|st| sar_of(unsafe { (*st.as_ptr()).sample_aspect_ratio }.into()));
            children.push(
                std::thread::Builder::new()
                    .name("wmp-video".into())
                    .spawn(move || video_loop(s, v, tb, start_us, place, hw_watch, stream_sar)),
            );
        }
        if let Some((renderer, picture)) = shown {
            let stream = self.input.stream(self.v_index as usize);
            let tb = stream
                .as_ref()
                .map_or(Rational(1, 90_000), |st| st.time_base());
            // SAFETY: the stream is the input's own, alive for this borrow; only a plain field is read.
            let sar =
                stream.and_then(|st| sar_of(unsafe { (*st.as_ptr()).sample_aspect_ratio }.into()));
            // Its samples as broadcasts have them, which every player knows; as the file has them if that won't do.
            let codes = start_codes(&picture.codec, &picture.config);
            let as_stored = codes.is_some().then(|| picture.clone());
            let picture = match &codes {
                Some((_, sets)) => Picture {
                    config: sets.clone(),
                    form: Form::StartCodes,
                    ..picture
                },
                None => picture,
            };
            let start_us = self.start_us;
            let pump = rendered::Pump {
                sh: sh.clone(),
                renderer,
                picture,
                tb,
                start_us,
                sar,
                place,
                codes,
                as_stored,
            };
            children.push(
                std::thread::Builder::new()
                    .name("wmp-render".into())
                    .spawn(move || pump.run(adec)),
            );
        } else {
            let s = sh.clone();
            children.push(
                std::thread::Builder::new()
                    .name("wmp-audio".into())
                    .spawn(move || audio_loop(s, adec, place)),
            );
        }

        if by_renderer {
            log::info!("the device's own player shows the picture");
        }
        let mut seen = sh.demux.seen();
        while !sh.stop.load(Ordering::Acquire) {
            self.handle_requests();
            // Hold back when both queues have enough; never when one has run dry, or a badly interleaved file could
            // stall itself.
            let (vb, ab) = (sh.vq.bytes(), sh.aq.bytes());
            let dry =
                (self.v_index >= 0 && sh.vq.is_empty()) || (self.a_index >= 0 && sh.aq.is_empty());
            // Ran dry after being full: the disk or the network comes in bursts, so read further ahead.
            if dry && self.filled && !sh.eof.load(Ordering::Acquire) {
                self.filled = false;
                self.read_ahead = (self.read_ahead * 2).min(room::here().read_ahead);
            }
            let (most_v, most_a) = (
                room::here().video_queue * self.read_ahead,
                room::here().audio_queue * self.read_ahead,
            );
            if vb > most_v || ab > most_a {
                if !dry || vb > 3 * most_v || ab > 3 * most_a {
                    self.filled = true;
                    let paused = sh.paused.load(Ordering::Acquire);
                    let nap = Duration::from_millis(if paused { 5000 } else { 500 });
                    sh.demux.wait(&mut seen, nap);
                    continue;
                }
            }
            if sh.eof.load(Ordering::Acquire) {
                // Nothing to do until a seek, a track change or the end.
                sh.demux.wait(&mut seen, Duration::from_secs(5));
                continue;
            }
            if self.all_read {
                // One file after the other: the one that is read has to be heard before the next is joined on.
                if self.waits() {
                    sh.demux.wait(&mut seen, Duration::from_secs(5));
                    continue;
                }
                if lock(&sh.repeat).is_none() && self.join() {
                    continue;
                }
                sh.eof.store(true, Ordering::Release);
                // All of it has been read.
                let all = sh.duration.load().max(sh.demuxed_to.load());
                sh.demuxed_to.store(all);
                if self.v_index >= 0 {
                    sh.vq.push(Item::Eof);
                } else {
                    sh.video_done.store(true, Ordering::Release);
                }
                if self.a_index >= 0 {
                    sh.aq.push(Item::Eof);
                } else {
                    sh.audio_done.store(true, Ordering::Release);
                }
                sh.check_ended();
                continue;
            }
            let mut pkt = codec::packet::Packet::empty();
            match pkt.read(&mut self.input) {
                Ok(()) => {
                    self.damaged = 0;
                    // A file being written gets longer than it said it was.
                    let read = sh.demuxed_to.load();
                    if sh.duration.load() > 0.0 && read > sh.duration.load() {
                        sh.duration.store(read);
                    }
                }
                Err(ffm::Error::Other { errno }) if errno == ffm::ffi::EAGAIN => continue,
                Err(ffm::Error::Exit) => break,
                Err(e) => {
                    if sh.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let gone = self.path.as_ref().is_some_and(|p| !p.exists());
                    if ff::read_failed(&self.input) || (gone && e != ffm::Error::Eof) {
                        log::warn!("reading stopped: {e}");
                        sh.fail(if gone {
                            tr("This file is gone: was its drive or network share taken away?")
                        } else {
                            tr("This file can't be read any further: its drive or network share may be in trouble.")
                        });
                        break;
                    }
                    // The end was only given so that a seek can be served.
                    if e == ffm::Error::Eof && sh.left_early.swap(false, Ordering::AcqRel) {
                        ff::read_on(&mut self.input);
                        continue;
                    }
                    // A damaged stretch: go on past it, but not for ever.
                    if e == ffm::Error::InvalidData && self.damaged < 100 {
                        self.damaged += 1;
                        continue;
                    }
                    if self.next.is_none() && self.before.is_none() {
                        self.note_short_end();
                    }
                    self.all_read = true;
                    continue;
                }
            }
            let idx = pkt.stream() as i32;
            if idx == self.v_index {
                self.note_read(&pkt, true);
                sh.vq.push(Item::Packet(pkt));
            } else if idx == self.a_index {
                self.note_read(&pkt, false);
                sh.aq.push(Item::Packet(pkt));
            } else if idx == self.s_index {
                self.decode_subtitle(&pkt);
            }
        }
        sh.stop.store(true, Ordering::Release);
        sh.wake_all();
        for c in children.into_iter().flatten() {
            let _ = c.join();
        }
    }
}

fn demux_main(sh: Arc<Shared>, src: MediaSource) {
    let opened = match open_session(&sh, src) {
        Ok(o) => o,
        Err(m) => {
            sh.fail(&m);
            sh.stop.store(true, Ordering::Release);
            sh.wake_all();
            return;
        }
    };
    let Opened {
        input,
        path,
        vdec,
        adec,
        sdec,
        v_index,
        a_index,
        s_index,
        start_us,
        sidecars,
        hw_watch,
        rendered,
    } = opened;
    let tbs = input.streams().map(|st| st.time_base()).collect();
    let loudness = adec.as_ref().map(|a| a.loudness).unwrap_or_default();
    let d = Demux {
        sh,
        input,
        start_us,
        v_index,
        a_index,
        s_index,
        sdec,
        sidecars,
        tbs,
        loudness,
        v_end: 0.0,
        a_end: 0.0,
        base: 0.0,
        next: None,
        before: None,
        all_read: false,
        path,
        read_ahead: 1,
        filled: false,
        damaged: 0,
    };
    d.run(vdec, adec, hw_watch, rendered);
}

// ------------------------------------------------------------------ video

struct Presenter {
    sh: Arc<Shared>,
    tb: Rational,
    start_us: i64,
    /// The scaler, and what it is for: the format, size and range that come in, and the format that goes out.
    scaler: Option<(
        scaling::Context,
        format::Pixel,
        u32,
        u32,
        (Matrix, bool),
        format::Pixel,
    )>,
    out: frame::Video,
    /// Puts half pictures together, once there was one.
    fields: Option<Fields>,
    /// This FFmpeg can't do that for this video.
    no_fields: bool,
    spare: Option<Arc<VideoFrame>>,
    /// The stream's sample shape, for frames that don't carry one.
    stream_sar: Option<(u32, u32)>,
    convert_secs: f64,
    was_late: bool,
    keeping: Keeping,
    /// The seek this thread has caught up with: the last flush it took from its queue. A frame decoded while a
    /// newer seek is on its way comes from before that seek and is never shown, nor moves the clock.
    /// The stretch of playback the packets now belong to, and how far it is still decoding forward.
    place: Place,
    /// The next picture is the first after a seek: the position has moved, so the window should look.
    after_seek: bool,
    /// The time of the picture last shown (-1 for none yet).
    last_shown: f64,
    /// While a new decoder catches up after the hardware one stopped: pictures up to this time were already shown.
    replay_after: f64,
    /// A picture came that can't be drawn: it couldn't be copied out of graphics memory, or has no pixels here.
    unusable: bool,
    /// The time of the picture decoded last (-1 for none).
    last_decoded: f64,
}

impl Presenter {
    fn stale(&self) -> bool {
        self.sh.seek_gen.load(Ordering::Acquire) != self.place.generation
    }

    fn frame_time(&self, f: &frame::Video) -> f64 {
        match f.timestamp() {
            Some(ts) => ff::seconds(ts, self.tb) - self.start_us as f64 / 1e6,
            None => -1.0,
        }
    }

    fn handle(&mut self, dec: &mut ffm::decoder::Video, f: frame::Video) {
        let sh = self.sh.clone();
        sh.frames_decoded.fetch_add(1, Ordering::Relaxed);
        {
            let mut i = lock(&sh.info);
            i.stats.width = f.width();
            i.stats.height = f.height();
        }
        if self.stale() {
            return;
        }
        let t = self.frame_time(&f);
        let step = t - self.last_decoded;
        if self.last_decoded >= 0.0 && step > 0.001 && step < 0.5 {
            sh.frame_secs.store(step);
        }
        self.last_decoded = t;
        if self.replay_after >= 0.0 && t >= 0.0 {
            if t <= self.replay_after + 0.0005 {
                return;
            }
            self.replay_after = -1.0;
        }
        let target = self.place.until;
        if target >= 0.0 {
            if t >= 0.0 && t < target - (sh.frame_secs.load() * 0.5).min(0.02) {
                return; // decoding forward to the place asked for
            }
            self.place.until = -1.0;
            let paused = sh.paused.load(Ordering::Acquire);
            if !sh.if_still(self.place.generation, |w| {
                w.start(if t >= 0.0 { t } else { target }, sh.clock.now());
                w.paused = paused;
            }) {
                return;
            }
            self.after_seek = true;
        }
        // Behind: drop what can be dropped, before any conversion, and ask the decoder to skip work.
        if t >= 0.0 {
            let now = sh.picture_clock();
            if now >= 0.0 {
                // Late by media time; at double speed that is half the real time.
                let late = (now - t) / sh.speed.load().max(1.0);
                let behind = self.was_late || late > 0.08;
                if sh.speed.load() <= 1.0 && self.keeping.too_much(t, behind) {
                    lock(&sh.info).notice = Some(
                        tr("This computer can't keep up with this picture, so parts of it are skipped.").to_string(),
                    );
                    sh.out.bump();
                }
                if late > 0.08 && sh.got_frame.load(Ordering::Acquire) {
                    sh.frames_dropped.fetch_add(1, Ordering::Relaxed);
                    if late > 0.25 && !self.was_late {
                        dec.skip_frame(ffm::codec::discard::Discard::NonReference);
                        dec.skip_loop_filter(ffm::codec::discard::Discard::All);
                        self.was_late = true;
                    }
                    // Far behind for all that: only whole pictures until it has caught up.
                    let far = if sh.speed.load() > SOUND_MAX_SPEED {
                        0.5
                    } else {
                        2.0
                    };
                    if late > far {
                        dec.skip_frame(ffm::codec::discard::Discard::NonKey);
                    }
                    return;
                }
                if self.was_late && late < 0.04 {
                    dec.skip_frame(ffm::codec::discard::Discard::Default);
                    dec.skip_loop_filter(ffm::codec::discard::Discard::Default);
                    self.was_late = false;
                }
            }
        }
        self.show_whole(f, t);
    }

    /// Shows a picture, put together from its halves when it is made of them.
    fn show_whole(&mut self, f: frame::Video, t: f64) {
        if self.no_fields || !(f.is_interlaced() || self.fields.is_some()) {
            return self.show(f, t);
        }
        let f = if ff::is_hw_frame(&f) {
            let Some(own) = ff::hw_download(&f) else {
                self.unusable = true;
                return;
            };
            own
        } else {
            f
        };
        if !self.fields.as_ref().is_some_and(|w| w.fits(&f)) {
            self.fields = Fields::new(&f, self.tb);
            self.no_fields = self.fields.is_none();
            lock(&self.sh.info).stats.deinterlacing = self.fields.is_some();
        }
        let ready = match self.fields.as_mut() {
            Some(fields) => fields.push(f),
            None => return self.show(f, t),
        };
        self.show_all(ready);
    }

    fn show_all(&mut self, ready: Vec<frame::Video>) {
        for f in ready {
            if self.sh.stop.load(Ordering::Acquire) || self.stale() {
                return;
            }
            let t = self.frame_time(&f);
            self.show(f, t);
        }
    }

    /// The end of the video: the picture that waited for the one after it.
    fn finish(&mut self) {
        if let Some(mut fields) = self.fields.take() {
            let ready = fields.finish();
            self.show_all(ready);
        }
    }

    fn show(&mut self, f: frame::Video, t: f64) {
        let sh = self.sh.clone();
        // Very fast playing: a screen can't show them all, so those closer than a 60th of a second are passed by.
        let fast = sh.speed.load();
        if fast > SOUND_MAX_SPEED
            && !self.after_seek
            && !sh.paused.load(Ordering::Acquire)
            && self.last_shown >= 0.0
            && t > self.last_shown
            && t - self.last_shown < fast / 60.0
        {
            return;
        }
        // Pace it against the clock, which runs at the speed asked for.
        if t >= 0.0 {
            sh.pacing.store(true, Ordering::Release);
            loop {
                if sh.stop.load(Ordering::Acquire) {
                    break;
                }
                sh.wait_for_picture();
                // A paused picture that is owed has no time to wait for.
                if self.stale() || sh.paused.load(Ordering::Acquire) {
                    break;
                }
                // Read before the picture's time, so a move of the clock in between ends the sleep at once.
                let since = sh.clock.now();
                let now = sh.picture_clock();
                if now < 0.0 {
                    sh.if_still(self.place.generation, |w| w.start(t, sh.clock.now()));
                    break;
                }
                let speed = sh.speed.load();
                let delay = (t - now) / speed - self.convert_secs;
                if delay <= 0.002 {
                    break;
                }
                // A leap in the file's own times: don't wait it out.
                if delay > 10.0 {
                    sh.if_still(self.place.generation, |w| w.start(t, sh.clock.now()));
                    break;
                }
                sh.sleep(
                    self.place.generation,
                    since,
                    Duration::from_secs_f64(delay.min(0.05)),
                );
            }
            sh.pacing.store(false, Ordering::Release);
        }
        if sh.stop.load(Ordering::Acquire) {
            return;
        }
        let started = Instant::now();
        let Some(vf) = self.convert(&f, t) else {
            self.unusable = true;
            return;
        };
        self.convert_secs = self.convert_secs * 0.8 + started.elapsed().as_secs_f64() * 0.2;
        // A pause pressed while this frame was being made holds it back too: the picture and the clock stop
        // where the viewer paused, not one frame later.
        sh.wait_for_picture();
        if sh.stop.load(Ordering::Acquire) || self.stale() {
            return;
        }
        if let Some(a) = sh.repeat_back(self.last_shown, t) {
            self.last_shown = -1.0;
            sh.go_to(a);
            return;
        }
        let paused = sh.paused.load(Ordering::Acquire);
        let new = Arc::new(vf);
        let mut old = None;
        if !sh.if_still(self.place.generation, |w| {
            if paused && t >= 0.0 {
                w.start(t, sh.clock.now());
            }
            if t >= 0.0 {
                sh.position.store(t);
            }
            old = lock(&sh.out.frame).replace(new);
        }) {
            return;
        }
        if paused {
            let _ = sh
                .owed
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
            sh.out.bump();
        }
        self.last_shown = t.max(self.last_shown);
        self.spare = old;
        sh.frames_shown.fetch_add(1, Ordering::Relaxed);
        sh.out.emit(Event::Frame);
        if std::mem::take(&mut self.after_seek) {
            sh.out.bump();
        }
        if !sh.got_frame.swap(true, Ordering::AcqRel) {
            sh.out.emit(Event::FirstFrame);
        }
    }

    /// What the window draws, from whatever the decoder gave: only done for frames that are shown. 4:2:0 video stays
    /// YUV (NV12, or P010 for 10 bits and HDR) for the GPU to turn into colour; frames already in that layout, as
    /// hardware decoders give them, are handed on (on Apple's systems without leaving the graphics card's memory), and
    /// swscale only changes the layout or depth. Anything else
    /// (RGB, palettes, other chroma) becomes RGBA.
    fn convert(&mut self, f: &frame::Video, t: f64) -> Option<VideoFrame> {
        let mut downloaded = None;
        let tagged = || hdr_from_tags(f.color_transfer_characteristic(), f.color_primaries(), None);
        // HDR in 8 bits is made into P010 below, from bytes.
        let mut lent = Planes::lent(f)
            .filter(|(layout, _)| *layout == format::Pixel::P010LE || tagged().is_none());
        if lent.is_none() && ff::is_hw_frame(f) {
            downloaded = ff::hw_download(f);
            if downloaded.is_none() {
                return None;
            }
        }
        let src = downloaded.as_ref().unwrap_or(f);
        let (w, h) = (src.width(), src.height());
        let fmt = lent.as_ref().map_or(src.format(), |(layout, _)| *layout);
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > ff::MAX_PIXELS {
            return None;
        }
        // The tags are on the decoder's frame (a download may not carry them).
        let hdr = hdr_from_tags(
            f.color_transfer_characteristic(),
            f.color_primaries(),
            ff::peak_nits(f),
        )
        .or_else(|| {
            hdr_from_tags(
                src.color_transfer_characteristic(),
                src.color_primaries(),
                ff::peak_nits(src),
            )
        });
        let full_range = fmt == format::Pixel::YUVJ420P
            || f.color_range() == ffm::color::Range::JPEG
            || src.color_range() == ffm::color::Range::JPEG;
        let said = match f.color_space() {
            ffm::color::Space::Unspecified => src.color_space(),
            said => said,
        };
        let matrix = matrix_of(said, h, hdr.is_some());
        let kind = match (layout_of(fmt), hdr.is_some()) {
            (Layout::Rgba, _) => Layout::Rgba,
            (_, true) => Layout::P010,
            (kind, false) => kind,
        };
        let dst_fmt = match kind {
            Layout::Nv12 => format::Pixel::NV12,
            Layout::P010 => format::Pixel::P010LE,
            Layout::Rgba => format::Pixel::RGBA,
        };
        // The picture the window has finished with, when it has: the next one is made in it.
        let old = match self.spare.take().map(Arc::try_unwrap) {
            Some(Ok(old)) => Some(old.pixels),
            _ => None,
        };
        let (wu, hu) = (w as usize, h as usize);
        let (rows, chroma_rows) = (hu, hu.div_ceil(2));
        let hand_on = |planes: Planes| match kind {
            Layout::P010 => Pixels::P010(planes),
            _ => Pixels::Nv12(planes),
        };
        // Already in the layout: neither a scaler nor a copy.
        let direct = fmt == dst_fmt;
        let as_it_is = lent.take().map(|(_, planes)| planes).or_else(|| {
            (direct && kind != Layout::Rgba)
                .then(|| match downloaded.take() {
                    Some(own) => Some(own),
                    None => ff::shared(f),
                })
                .flatten()
                .and_then(|frame| Planes::of(frame, rows, chroma_rows))
        });
        let pixels = if let Some(planes) = as_it_is {
            hand_on(planes)
        } else {
            let src = downloaded.as_ref().unwrap_or(f);
            let colours = (matrix, full_range);
            if self.scaler.as_ref().is_none_or(|(_, sf, sw, shh, sr, to)| {
                (*sf, *sw, *shh, *sr, *to) != (fmt, w, h, colours, dst_fmt)
            }) {
                let mut ctx =
                    scaling::Context::get(fmt, w, h, dst_fmt, w, h, scaling::Flags::FAST_BILINEAR)
                        .ok()?;
                if kind == Layout::Rgba {
                    ff::set_colorspace(&mut ctx, matrix, full_range);
                } else {
                    ff::keep_colours(&mut ctx, full_range);
                }
                self.scaler = Some((ctx, fmt, w, h, colours, dst_fmt));
            }
            let (ctx, ..) = self.scaler.as_mut()?;
            if kind == Layout::Rgba {
                if (self.out.format(), self.out.width(), self.out.height()) != (dst_fmt, w, h) {
                    self.out = frame::Video::new(dst_fmt, w, h);
                }
                ctx.run(src, &mut self.out).ok()?;
                let mut pixels = match old {
                    Some(Pixels::Rgba(v)) => v,
                    _ => Vec::new(),
                };
                copy_rows(&mut pixels, &self.out, 0, wu * 4, hu)?;
                // Opaque, as the drawing side expects; a see-through video is laid over black first.
                let see_through = fmt == format::Pixel::YUVA420P;
                for px in pixels.chunks_exact_mut(4) {
                    if see_through {
                        let a = u16::from(px[3]);
                        for c in &mut px[..3] {
                            *c = (u16::from(*c) * a / 255) as u8;
                        }
                    }
                    px[3] = 255;
                }
                Pixels::Rgba(pixels)
            } else {
                let old = match old {
                    Some(Pixels::Nv12(p) | Pixels::P010(p)) => p.into_frame(),
                    _ => None,
                };
                // A frame the decoder still reads isn't written in.
                let mut out = old
                    .filter(|o| (o.format(), o.width(), o.height()) == (dst_fmt, w, h))
                    .filter(ff::is_writable)
                    .unwrap_or_else(|| frame::Video::new(dst_fmt, w, h));
                ctx.run(src, &mut out).ok()?;
                hand_on(Planes::of(out, rows, chroma_rows)?)
            }
        };
        let serial = self.sh.out.serial.fetch_add(1, Ordering::AcqRel) + 1;
        Some(VideoFrame {
            width: w,
            height: h,
            pixels,
            hdr,
            full_range,
            matrix,
            serial,
            pts: t,
            sar: sar_of(f.aspect_ratio())
                .or(self.stream_sar)
                .unwrap_or((1, 1)),
        })
    }
}

/// Half pictures put together: FFmpeg's `bwdif`, which looks at the pictures before and after and leaves alone what
/// isn't marked as made of halves.
struct Fields {
    graph: filter::Graph,
    of: (format::Pixel, u32, u32),
}

impl Fields {
    /// `None` when this FFmpeg can't do it for this kind of picture.
    fn new(f: &frame::Video, tb: Rational) -> Option<Fields> {
        let of = (f.format(), f.width(), f.height());
        let shape = sar_of(f.aspect_ratio()).unwrap_or((1, 1));
        let args = format!(
            "video_size={}x{}:pix_fmt={}:time_base={}/{}:pixel_aspect={}/{}:colorspace={}:range={}",
            of.1,
            of.2,
            ffm::ffi::AVPixelFormat::from(of.0) as i32,
            tb.numerator(),
            tb.denominator(),
            shape.0,
            shape.1,
            ffm::ffi::AVColorSpace::from(f.color_space()) as i32,
            ffm::ffi::AVColorRange::from(f.color_range()) as i32,
        );
        // The filter reads planes; pictures as hardware gives them are laid out so first.
        let planes = match of.0 {
            format::Pixel::NV12 | format::Pixel::NV21 => "format=yuv420p,",
            format::Pixel::P010LE | format::Pixel::P010BE => "format=yuv420p10le,",
            _ => "",
        };
        let spec = format!("{planes}bwdif=mode=send_frame:parity=auto:deint=interlaced");
        let mut graph = filter::Graph::new();
        graph
            .add(&filter::find("buffer")?, "in", &args)
            .and_then(|_| {
                let sink = filter::find("buffersink").ok_or(ffm::Error::FilterNotFound)?;
                graph.add(&sink, "out", "")
            })
            .map(drop)
            .and_then(|()| graph.output("in", 0)?.input("out", 0)?.parse(&spec))
            .and_then(|()| graph.validate())
            .map_err(|e| log::warn!("half pictures stay as they are: {e}"))
            .ok()?;
        Some(Fields { graph, of })
    }

    fn fits(&self, f: &frame::Video) -> bool {
        self.of == (f.format(), f.width(), f.height())
    }

    /// Takes a picture, and gives those that are ready: it is one behind.
    fn push(&mut self, mut f: frame::Video) -> Vec<frame::Video> {
        let at = f.timestamp();
        f.set_pts(at);
        if let Some(mut c) = self.graph.get("in")
            && let Err(e) = c.source().add(&f)
        {
            log::debug!("a picture couldn't be put together: {e}");
        }
        self.ready()
    }

    fn finish(&mut self) -> Vec<frame::Video> {
        if let Some(mut c) = self.graph.get("in") {
            let _ = c.source().flush();
        }
        self.ready()
    }

    fn ready(&mut self) -> Vec<frame::Video> {
        let mut out = Vec::new();
        if let Some(mut c) = self.graph.get("out") {
            let mut f = frame::Video::empty();
            while c.sink().frame(&mut f).is_ok() {
                out.push(std::mem::replace(&mut f, frame::Video::empty()));
            }
        }
        out
    }
}

/// How a decoded picture is handed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Nv12,
    P010,
    Rgba,
}

/// 8-bit 4:2:0 goes out as NV12, 10-bit (and 12-bit) 4:2:0 as P010; every other format becomes RGBA.
fn layout_of(fmt: format::Pixel) -> Layout {
    use format::Pixel as P;
    match fmt {
        P::NV12 | P::NV21 | P::YUV420P | P::YUVJ420P => Layout::Nv12,
        P::P010LE
        | P::P010BE
        | P::YUV420P10LE
        | P::YUV420P10BE
        | P::YUV420P12LE
        | P::YUV420P12BE => Layout::P010,
        _ => Layout::Rgba,
    }
}

/// Copies `rows` rows of `row` bytes of one plane into `out`, dropping the decoder's padding. None for a plane that
/// isn't that big (or is upside down), which shows nothing rather than reading past it.
fn copy_rows(
    out: &mut Vec<u8>,
    f: &frame::Video,
    plane: usize,
    row: usize,
    rows: usize,
) -> Option<()> {
    let (stride, data) = (f.stride(plane), f.data(plane));
    out.clear();
    out.reserve(row * rows);
    for y in 0..rows {
        let at = y.checked_mul(stride)?;
        out.extend_from_slice(data.get(at..at.checked_add(row)?)?);
    }
    Some(())
}

/// Packets in a row the hardware decoder may fail, or give no picture for, before it is given up.
const HW_ERRORS_LIMIT: u32 = 3;
const HW_QUIET_LIMIT: u32 = 48;

/// Watches a hardware video decoder for the day it stops working, and keeps what a software decoder needs to take
/// over at the same place: the packets since the last keyframe.
struct HwWatch {
    params: codec::Parameters,
    /// The decoder is software and the test hook stands in for the hardware.
    simulated: bool,
    fail_after: Option<u32>,
    gop: Vec<codec::packet::Packet>,
    gop_bytes: usize,
    /// `gop` starts at a keyframe and is whole.
    gop_ok: bool,
    /// A keyframe has gone in since the start or the last seek: errors before it are only a stream joined late.
    synced: bool,
    /// Pictures the hardware decoder has delivered.
    frames: u32,
    errors: u32,
    quiet: u32,
    confirmed: bool,
    /// The first picture came back in ordinary memory: the chip can't take this video.
    unsupported: bool,
    /// The decoder takes no input and gives no picture: nothing more is asked of it.
    stalled: bool,
}

impl HwWatch {
    fn new(params: codec::Parameters, simulated: bool, fail_after: Option<u32>) -> HwWatch {
        HwWatch {
            params,
            simulated,
            fail_after,
            gop: Vec::new(),
            gop_bytes: 0,
            gop_ok: false,
            synced: false,
            frames: 0,
            errors: 0,
            quiet: 0,
            confirmed: false,
            unsupported: false,
            stalled: false,
        }
    }

    fn remember(&mut self, pkt: &codec::packet::Packet) {
        if pkt.is_key() {
            self.gop.clear();
            self.gop_bytes = 0;
            self.gop_ok = true;
            self.synced = true;
        }
        if self.gop_bytes + pkt.size() > room::here().kept_packets {
            // Too long a stretch to keep: a new decoder will start at the next keyframe instead.
            self.gop.clear();
            self.gop_bytes = 0;
            self.gop_ok = false;
        }
        if self.gop_ok {
            self.gop_bytes += pkt.size();
            self.gop.push(pkt.clone());
        }
    }

    fn flushed(&mut self) {
        self.gop.clear();
        self.gop_bytes = 0;
        self.gop_ok = false;
        self.synced = false;
        self.errors = 0;
        self.quiet = 0;
    }

    /// The test hook has cut the hardware off.
    fn cut(&self) -> bool {
        self.fail_after.is_some_and(|n| self.frames >= n)
    }

    fn gave_up(&self) -> bool {
        self.unsupported
            || self.stalled
            || (self.synced && (self.errors >= HW_ERRORS_LIMIT || self.quiet >= HW_QUIET_LIMIT))
    }
}

/// Whether the computer keeps up with the picture: more than five seconds behind within twenty of the film.
#[derive(Default)]
struct Keeping {
    from: f64,
    last: f64,
    behind: f64,
    said: bool,
}

impl Keeping {
    /// Takes a picture of the time `t`, and says once when it has become too much.
    fn too_much(&mut self, t: f64, late: bool) -> bool {
        if self.said {
            return false;
        }
        if t < self.last || t - self.from > 20.0 {
            (self.from, self.behind) = (t, 0.0);
        } else if late {
            self.behind += (t - self.last).min(5.0);
        }
        self.last = t;
        self.said = self.behind > 5.0;
        self.said
    }
}

/// The packets since the last whole picture while nobody sees the picture: nothing is decoded then, and when it is
/// wanted again it is made from these, at once.
#[derive(Default)]
struct Unseen {
    kept: Vec<codec::packet::Packet>,
    bytes: usize,
    /// `kept` starts at a whole picture.
    whole: bool,
    /// Wait for the next whole picture: there is nothing to make one from.
    wait: bool,
}

impl Unseen {
    fn keep(&mut self, pkt: &codec::packet::Packet) {
        if pkt.is_key() {
            (self.bytes, self.whole) = (0, true);
            self.kept.clear();
        }
        if self.bytes + pkt.size() > room::here().kept_packets {
            self.whole = false;
            self.kept.clear();
        }
        if self.whole {
            self.bytes += pkt.size();
            self.kept.push(pkt.clone());
        }
    }
}

/// What came of giving the decoder a packet.
#[derive(Default)]
struct Fed {
    frames: u32,
    errored: bool,
    /// A picture in ordinary memory where hardware was expected.
    soft: bool,
    /// The decoder stopped working altogether (our FFmpeg's MediaCodec says so: scripts/patch-ffmpeg.py).
    stalled: bool,
}

/// How often in a row, and how far apart, a decoder that works on its own time (the hardware ones) is asked again
/// when it has no room for a packet, or has not said that it is drained.
const BUSY_TRIES: u32 = 100;
const BUSY_NAP: Duration = Duration::from_millis(5);
/// And for no longer than this without a picture: one call to a hardware decoder may itself take seconds.
const BUSY_LIMIT: Duration = Duration::from_secs(2);

/// Gives the decoder a packet (none to drain it, after the end was sent) and shows what comes out.
fn feed(
    p: &mut Presenter,
    dec: &mut ffm::decoder::Video,
    pkt: Option<&codec::packet::Packet>,
    expect_hw: bool,
) -> Fed {
    let mut out = Fed::default();
    let draining = pkt.is_none();
    let mut waiting = pkt;
    let mut idle = 0;
    let mut since = Instant::now();
    loop {
        if let Some(pkt) = waiting {
            match dec.send_packet(pkt) {
                Ok(()) | Err(ffm::Error::Eof) => waiting = None,
                // No room yet: the same packet goes in once pictures have come out.
                Err(ffm::Error::Other { errno }) if errno == ffm::error::EAGAIN => {}
                Err(ffm::Error::Other { errno }) if errno == ffm::error::ETIMEDOUT => {
                    out.stalled = true;
                    return out;
                }
                // A bad packet: the next keyframe recovers.
                Err(_) => {
                    out.errored = true;
                    waiting = None;
                }
            }
        }
        let mut got = false;
        loop {
            if p.sh.stop.load(Ordering::Acquire) {
                return out;
            }
            let mut f = frame::Video::empty();
            match dec.receive_frame(&mut f) {
                Ok(()) => {
                    if expect_hw && !ff::HW_FRAMES_IN_MEMORY && !ff::is_hw_frame(&f) {
                        out.soft = true;
                        return out;
                    }
                    got = true;
                    p.handle(dec, f);
                    // A picture that can't be drawn is a failure, not a picture.
                    if std::mem::take(&mut p.unusable) {
                        out.errored = true;
                    } else {
                        out.frames += 1;
                    }
                }
                Err(ffm::Error::Eof) => return out,
                Err(ffm::Error::Other { errno }) if errno == ffm::error::EAGAIN => break,
                Err(ffm::Error::Other { errno }) if errno == ffm::error::ETIMEDOUT => {
                    out.stalled = true;
                    return out;
                }
                Err(_) => {
                    out.errored = true;
                    return out;
                }
            }
        }
        if waiting.is_none() && !draining {
            return out;
        }
        if got {
            idle = 0;
            since = Instant::now();
            continue;
        }
        idle += 1;
        if idle > BUSY_TRIES || since.elapsed() > BUSY_LIMIT || p.stale() {
            // A decoder that never takes the packet has stopped working.
            out.errored |= waiting.is_some() && !p.stale();
            return out;
        }
        std::thread::sleep(BUSY_NAP);
    }
}

/// The hardware decoder is done for this session: a software decoder takes over from the last keyframe, with the
/// pictures already shown thrown away, and the stats say so. False when no software decoder could be made.
fn leave_hardware(
    sh: &Arc<Shared>,
    p: &mut Presenter,
    dec: &mut ffm::decoder::Video,
    w: &mut HwWatch,
    tb: Rational,
) -> bool {
    let why = if w.unsupported {
        tr("the graphics hardware can't decode this video: decoding in software")
    } else {
        tr("the hardware decoder stopped: decoding in software")
    };
    let Some((ctx, _)) = open_decoder(w.params.clone(), None, true) else {
        return false;
    };
    let mut fresh = ctx.decoder();
    fresh.set_packet_time_base(tb);
    let Ok(fresh) = fresh.video() else {
        return false;
    };
    log::warn!("{why}");
    *dec = fresh;
    p.was_late = false;
    p.fields = None;
    p.replay_after = p.last_shown;
    {
        let mut info = lock(&sh.info);
        info.stats.hw_decode = false;
        info.stats.hw_note = why.to_string();
    }
    if w.gop_ok {
        let shown = p.last_shown;
        for pkt in std::mem::take(&mut w.gop) {
            if sh.stop.load(Ordering::Acquire) {
                break;
            }
            // Pictures that were shown already only matter as references: skip the ones nothing refers to.
            let old = pkt.pts().or(pkt.dts()).is_some_and(|ts| {
                shown >= 0.0 && ff::seconds(ts, tb) - p.start_us as f64 / 1e6 <= shown
            });
            dec.skip_frame(if old {
                ffm::codec::discard::Discard::NonReference
            } else {
                ffm::codec::discard::Discard::Default
            });
            feed(p, dec, Some(&pkt), false);
        }
        dec.skip_frame(ffm::codec::discard::Discard::Default);
    }
    true
}

/// Lets a picture nobody sees go by when its time has come, so reading goes at the pace of the sound.
fn pass_by(sh: &Shared, p: &mut Presenter, due: f64) {
    while sh.unseen.load(Ordering::Acquire) && !sh.stop.load(Ordering::Acquire) && !p.stale() {
        let since = sh.clock.now();
        let now = sh.picture_clock();
        if now < 0.0 || due - now <= 0.5 || sh.paused.load(Ordering::Acquire) {
            break;
        }
        sh.sleep(p.place.generation, since, Duration::from_millis(250));
    }
    // A stretch played over and over is the sound's to end meanwhile.
    p.last_shown = due;
}

fn video_loop(
    sh: Arc<Shared>,
    mut dec: ffm::decoder::Video,
    tb: Rational,
    start_us: i64,
    first: Place,
    mut watch: Option<HwWatch>,
    stream_sar: Option<(u32, u32)>,
) {
    let mut p = Presenter {
        sh: sh.clone(),
        tb,
        start_us,
        scaler: None,
        out: frame::Video::empty(),
        fields: None,
        no_fields: !sh.opts.deinterlace,
        spare: None,
        stream_sar,
        convert_secs: 0.003,
        was_late: false,
        keeping: Keeping::default(),
        place: first,
        after_seek: false,
        last_shown: -1.0,
        replay_after: -1.0,
        unusable: false,
        last_decoded: -1.0,
    };
    // Decoding forward to a place a good way off: pictures nothing refers to are not decoded at all.
    let mut skipping = false;
    let mut unseen = Unseen::default();
    while let Some(item) = sh.vq.pop(&sh.stop) {
        sh.wait_for_picture();
        match item {
            Item::Flush(place) => {
                dec.flush();
                p.fields = None;
                p.place = place;
                p.last_shown = -1.0;
                p.replay_after = -1.0;
                p.last_decoded = -1.0;
                p.was_late = false;
                skipping = false;
                unseen = Unseen::default();
                sh.hidden.store(false, Ordering::Release);
                dec.skip_frame(ffm::codec::discard::Discard::Default);
                dec.skip_loop_filter(ffm::codec::discard::Discard::Default);
                if let Some(w) = watch.as_mut() {
                    w.flushed();
                }
            }
            Item::Swap(_) | Item::Join(_) => {}
            Item::Eof => {
                let _ = dec.send_eof();
                let fed = feed(
                    &mut p,
                    &mut dec,
                    None,
                    watch.as_ref().is_some_and(|w| !w.simulated),
                );
                // A hardware decoder that gave no picture at all, of a stream too short to have been given up on
                // already: the software one decodes it instead.
                if let Some(w) = watch.as_mut() {
                    if !w.simulated
                        && w.synced
                        && (w.frames + fed.frames == 0 || w.stalled || fed.stalled)
                        && !p.stale()
                        && leave_hardware(&sh, &mut p, &mut dec, w, tb)
                    {
                        watch = None;
                        let _ = dec.send_eof();
                        feed(&mut p, &mut dec, None, false);
                    }
                }
                p.finish();
                dec.flush();
                if sh.if_still(p.place.generation, |_| {
                    sh.video_done.store(true, Ordering::Release);
                }) {
                    sh.check_ended();
                }
            }
            Item::Packet(pkt) => {
                // Only with sound to keep the time, and never on the way to a place asked for.
                if sh.unseen.load(Ordering::Acquire)
                    && sh.a_index.load(Ordering::Acquire) >= 0
                    && sh.got_frame.load(Ordering::Acquire)
                    && p.place.until < 0.0
                {
                    sh.hidden.store(true, Ordering::Release);
                    unseen.keep(&pkt);
                    let due = pkt
                        .pts()
                        .or(pkt.dts())
                        .map(|ts| ff::seconds(ts, tb) - start_us as f64 / 1e6);
                    if let Some(due) = due {
                        pass_by(&sh, &mut p, due);
                    }
                    continue;
                }
                if sh.hidden.swap(false, Ordering::AcqRel) {
                    dec.flush();
                    p.fields = None;
                    p.was_late = false;
                    dec.skip_loop_filter(ffm::codec::discard::Discard::Default);
                    if unseen.whole {
                        // Up to now only what later pictures are made from is decoded, and none is shown.
                        p.replay_after = sh.picture_clock() - sh.frame_secs.load();
                        for old in std::mem::take(&mut unseen.kept) {
                            if sh.stop.load(Ordering::Acquire) {
                                break;
                            }
                            dec.skip_frame(ffm::codec::discard::Discard::Default);
                            if let Some(w) = watch.as_mut() {
                                w.remember(&old);
                            }
                            feed(&mut p, &mut dec, Some(&old), false);
                        }
                    } else {
                        unseen.wait = true;
                    }
                    unseen = Unseen {
                        wait: unseen.wait,
                        ..Unseen::default()
                    };
                }
                if unseen.wait {
                    if !pkt.is_key() {
                        continue;
                    }
                    unseen.wait = false;
                }
                let early = p.place.until >= 0.0
                    && pkt.pts().is_some_and(|ts| {
                        ff::seconds(ts, tb) - (start_us as f64 / 1e6) < p.place.until - 0.5
                    });
                if early != skipping {
                    skipping = early;
                    dec.skip_frame(if early {
                        ffm::codec::discard::Discard::NonReference
                    } else {
                        ffm::codec::discard::Discard::Default
                    });
                }
                let Some(w) = watch.as_mut() else {
                    feed(&mut p, &mut dec, Some(&pkt), false);
                    continue;
                };
                w.remember(&pkt);
                let fed = if w.cut() || w.stalled {
                    Fed {
                        errored: true,
                        ..Fed::default()
                    }
                } else {
                    feed(&mut p, &mut dec, Some(&pkt), !w.simulated)
                };
                w.stalled |= fed.stalled;
                if fed.soft && w.fail_after.is_some() {
                    // A test of a failure midway, on a chip that can't take this video at all: the pictures come in
                    // ordinary memory, so this decoder stands in for the hardware one from here.
                    w.simulated = true;
                    w.frames += 1 + feed(&mut p, &mut dec, None, false).frames;
                } else if fed.soft {
                    w.unsupported = true;
                } else if fed.errored {
                    w.errors += 1;
                } else if fed.frames > 0 {
                    w.errors = 0;
                    w.quiet = 0;
                    w.frames += fed.frames;
                    if !w.confirmed && !w.simulated {
                        w.confirmed = true;
                        lock(&sh.info).stats.hw_decode = true;
                    }
                } else if w.synced && !skipping && !p.was_late {
                    w.quiet += 1;
                }
                if w.gave_up() {
                    if leave_hardware(&sh, &mut p, &mut dec, w, tb) {
                        watch = None;
                    } else {
                        // No software decoder to go to: stay, and don't ask again.
                        w.unsupported = false;
                        w.errors = 0;
                        w.quiet = 0;
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ audio

struct Resampler {
    ctx: resampling::Context,
    fmt: format::Sample,
    rate: u32,
    channels: u16,
    layout: u64,
    /// The channels the sound is resampled to (at most the output's).
    width: usize,
    to: ChannelLayout,
    /// Where the sound given to it ends on the sound's time line (below 0: none was), and how loud it was made.
    end: f64,
    factor: f32,
}

/// Sound at another speed with its pitch kept: FFmpeg's `atempo` between 16-bit interleaved sound (the output's channels) going in and coming out.
struct Tempo {
    graph: filter::Graph,
    speed: f64,
    rate: u32,
    /// The channels of the sound, as many as the output has.
    channels: usize,
    /// Frames given to the filter so far (its timestamps).
    fed: i64,
    /// Where the media is, in seconds, at the end of what was given.
    in_end: f64,
    /// Where the media is at the start of what comes out next.
    out_at: f64,
}

impl Tempo {
    /// A filter for this speed, for sound that begins at `from` seconds of the media. None when this FFmpeg has no
    /// `atempo`.
    fn new(speed: f64, rate: u32, channels: usize, from: f64) -> Option<Tempo> {
        let mut graph = filter::Graph::new();
        let args = format!(
            "time_base=1/{rate}:sample_rate={rate}:sample_fmt=s16:channel_layout=0x{:x}",
            Tempo::layout(channels).bits()
        );
        graph
            .add(&filter::find("abuffer")?, "in", &args)
            .map_err(|e| log::warn!("speed: no abuffer: {e}"))
            .ok()?;
        graph
            .add(&filter::find("abuffersink")?, "out", "")
            .map_err(|e| log::warn!("speed: no abuffersink: {e}"))
            .ok()?;
        // atempo goes down to half speed in one step.
        let mut spec = String::new();
        let mut rest = speed;
        while rest < 0.5 {
            spec.push_str("atempo=0.5,");
            rest /= 0.5;
        }
        spec.push_str(&format!("atempo={rest}"));
        graph
            .output("in", 0)
            .and_then(|p| p.input("out", 0))
            .and_then(|p| p.parse(&spec))
            .and_then(|_| graph.validate())
            .map_err(|e| log::warn!("speed: no atempo: {e}"))
            .ok()?;
        Some(Tempo {
            graph,
            speed,
            rate,
            channels,
            fed: 0,
            in_end: from,
            out_at: from,
        })
    }

    /// The layout of sound with this many channels.
    fn layout(channels: usize) -> ChannelLayout {
        if channels == 2 {
            ChannelLayout::STEREO
        } else {
            ChannelLayout::default(channels as i32)
        }
    }

    /// Whether this filter no longer fits: another speed, or sound from somewhere else in the media.
    fn stale(&self, speed: f64, t: f64) -> bool {
        (self.speed - speed).abs() > 1e-9 || (t >= 0.0 && (t - self.in_end).abs() > 0.3)
    }

    /// Takes more sound (`secs` of the media), and adds what the filter has ready to `out`.
    fn push(&mut self, samples: &[i16], secs: f64, out: &mut Vec<i16>) {
        let n = samples.len() / self.channels;
        let mut f = frame::Audio::new(
            format::Sample::I16(format::sample::Type::Packed),
            n,
            Tempo::layout(self.channels),
        );
        f.set_rate(self.rate);
        f.set_pts(Some(self.fed));
        self.fed += n as i64;
        self.in_end += secs;
        for (dst, s) in f.data_mut(0)[..n * self.channels * 2]
            .chunks_exact_mut(2)
            .zip(samples.iter())
        {
            dst.copy_from_slice(&s.to_le_bytes());
        }
        let added = match self.graph.get("in") {
            Some(mut c) => c.source().add(&f).is_ok(),
            None => false,
        };
        if added {
            self.drain(out);
        }
    }

    /// The end of the sound: what the filter still holds.
    fn finish(&mut self, out: &mut Vec<i16>) {
        if let Some(mut c) = self.graph.get("in") {
            let _ = c.source().flush();
        }
        self.drain(out);
    }

    fn drain(&mut self, out: &mut Vec<i16>) {
        let Some(mut sink) = self.graph.get("out") else {
            return;
        };
        let mut f = frame::Audio::empty();
        while sink.sink().frame(&mut f).is_ok() {
            let n = f.samples();
            out.extend(
                f.data(0)[..n * self.channels * 2]
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]])),
            );
        }
    }
}

/// The thread that turns packets into sound for the speakers.
struct Sound {
    sh: Arc<Shared>,
    cur: Option<AudioDec>,
    swr: Option<Resampler>,
    tempo: Option<Tempo>,
    /// The speed there was no filter for.
    no_tempo: Option<f64>,
    /// The part of a silent frame not yet written, at speeds with no sound.
    owed: f64,
    slowed: Vec<i16>,
    samples: Vec<i16>,
    /// Where the next sound of the file is, for sound that doesn't say.
    next_pts: f64,
    place: Place,
}

impl Sound {
    /// What comes next isn't the rest of what was before.
    fn fresh(&mut self) {
        self.swr = None;
        self.tempo = None;
        self.next_pts = -1.0;
    }

    /// Plays what the decoder has ready. `false` when it was stopped, or a seek went elsewhere.
    fn play_ready(&mut self) -> bool {
        let mut f = frame::Audio::empty();
        while !self.sh.stop.load(Ordering::Acquire)
            && let Some(c) = self.cur.as_mut()
            && c.dec.receive_frame(&mut f).is_ok()
        {
            if !self.play(&mut f) {
                return false;
            }
        }
        true
    }

    /// Plays what the decoder still holds at the end of its file.
    fn play_rest(&mut self) {
        if let Some(c) = self.cur.as_mut() {
            let _ = c.dec.send_eof();
        }
        self.play_ready();
        if let Some(c) = self.cur.as_mut() {
            c.dec.flush();
        }
        // The filter for the speed keeps a little back too.
        if let Some(mut g) = self.tempo.take() {
            self.slowed.clear();
            g.finish(&mut self.slowed);
            if !self.slowed.is_empty() {
                self.sh.audio.write_at_speed(
                    &self.slowed,
                    g.out_at,
                    g.speed,
                    self.place.generation,
                    &self.sh.stop,
                );
            }
        }
    }

    /// Plays what the resampler keeps back, before it is made for another kind of sound.
    fn play_kept(&mut self) {
        let Some(mut rs) = self.swr.take() else {
            return;
        };
        // Only where one file's sound goes on into another's, and never into a place that was sought.
        if rs.end < 0.0 || self.tempo.is_some() {
            return;
        }
        let mut out = frame::Audio::empty();
        out.set_format(format::Sample::I16(format::sample::Type::Packed));
        out.set_channel_layout(rs.to);
        if rs.ctx.flush(&mut out).is_err() || out.samples() == 0 {
            return;
        }
        let bytes = &out.data(0)[..out.samples() * rs.width * 2];
        self.samples.clear();
        crate::layout::widen(bytes, rs.width, self.sh.audio.channels(), &mut self.samples);
        loudness::apply(&mut self.samples, rs.factor);
        self.sh
            .audio
            .write(&self.samples, rs.end, self.place.generation, &self.sh.stop);
    }

    fn play(&mut self, f: &mut frame::Audio) -> bool {
        let Some(c) = self.cur.as_ref() else {
            return true;
        };
        let (base, generation) = (c.base, self.place.generation);
        let level = Level::of(self.sh.level.load(Ordering::Acquire));
        let factor = c.loudness.factor(level);
        let t = match f.timestamp() {
            Some(ts) => ff::seconds(ts, c.tb) - c.start_us as f64 / 1e6,
            None => self.next_pts,
        };
        if !sane_sound(f.rate(), f.channels()) {
            return true;
        }
        self.sh.heard_any.store(true, Ordering::Release);
        let dur = f.samples() as f64 / f64::from(f.rate());
        if t >= 0.0 {
            self.next_pts = t + dur;
        }
        // Decoding forward to the place asked for.
        if self.place.until >= 0.0 {
            if t >= 0.0 && t + dur < self.place.until {
                return true;
            }
            self.place.until = -1.0;
        }
        // A layout the decoder left unsaid is the usual one for that many channels.
        if f.channel_layout().is_empty() {
            f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
        }
        let layout = f.channel_layout();
        // Sound alone: a repeated stretch ends here, once what came before has been heard. With a picture, the
        // picture says when.
        if self.sh.audio_only_now()
            && let Some(a) = self.sh.repeat_back(t - dur, t)
        {
            self.sh.audio.wait_drained(generation, &self.sh.stop);
            self.sh.go_to(a);
            // Nothing more until the flush of that seek.
            self.place.until = f64::INFINITY;
            return true;
        }
        let out_rate = self.sh.audio.sample_rate();
        // Decoders may change what they give in the middle of a file.
        if self.swr.as_ref().is_none_or(|s| {
            s.fmt != f.format()
                || s.rate != f.rate()
                || s.channels != f.channels()
                || s.layout != layout.bits()
        }) {
            self.play_kept();
            let (to, width) =
                crate::layout::target(f.channels() as usize, self.sh.audio.channels());
            match resampling::Context::get(
                f.format(),
                layout,
                f.rate(),
                format::Sample::I16(format::sample::Type::Packed),
                to,
                out_rate,
            ) {
                Ok(ctx) => {
                    self.swr = Some(Resampler {
                        ctx,
                        fmt: f.format(),
                        rate: f.rate(),
                        channels: f.channels(),
                        layout: layout.bits(),
                        width,
                        to,
                        end: -1.0,
                        factor,
                    })
                }
                Err(_) => return true,
            }
        }
        let Some(rs) = self.swr.as_mut() else {
            return true;
        };
        let mut out = ff::room_for(&rs.ctx, f);
        if rs.ctx.run(f, &mut out).is_err() || out.samples() == 0 {
            return true;
        }
        (rs.end, rs.factor) = (base + t.max(0.0) + dur, factor);
        let bytes = &out.data(0)[..out.samples() * rs.width * 2];
        self.samples.clear();
        crate::layout::widen(bytes, rs.width, self.sh.audio.channels(), &mut self.samples);
        loudness::apply(&mut self.samples, factor);
        self.sh.audio_started.store(generation, Ordering::Release);
        let at = base + t.max(0.0);
        let speed = self.sh.speed.load();
        if speed > SOUND_MAX_SPEED {
            // Silence as long as the sound would have been, so the clock runs at the speed.
            self.tempo = None;
            let channels = self.sh.audio.channels();
            self.owed += (self.samples.len() / channels) as f64 / speed;
            let frames = self.owed as usize;
            self.owed -= frames as f64;
            self.slowed.clear();
            self.slowed.resize(frames * channels, 0);
            return self.sh.audio.write_at_speed(
                &self.slowed,
                at,
                speed,
                generation,
                &self.sh.stop,
            );
        }
        if (speed - 1.0).abs() > 1e-3 {
            // No filter for this speed (an FFmpeg without atempo): the sound stays at normal speed.
            let t = if t >= 0.0 { at } else { t };
            if self.tempo.as_ref().is_none_or(|g| g.stale(speed, t)) && self.no_tempo != Some(speed)
            {
                self.tempo = Tempo::new(speed, out_rate, self.sh.audio.channels(), at);
                self.no_tempo = self.tempo.is_none().then_some(speed);
            }
            if let Some(g) = self.tempo.as_mut() {
                self.slowed.clear();
                g.push(&self.samples, dur, &mut self.slowed);
                if self.slowed.is_empty() {
                    return true;
                }
                // Over hours the sum of what came out must not stray from what went in.
                g.out_at = g.out_at.clamp(g.in_end - 1.0, g.in_end);
                let at = g.out_at;
                g.out_at += (self.slowed.len() / self.sh.audio.channels()) as f64
                    / f64::from(out_rate)
                    * speed;
                return self.sh.audio.write_at_speed(
                    &self.slowed,
                    at,
                    speed,
                    generation,
                    &self.sh.stop,
                );
            }
        } else {
            self.tempo = None;
        }
        self.sh
            .audio
            .write(&self.samples, at, generation, &self.sh.stop)
    }

    /// The end of all there is: lets what's queued play out before calling it done.
    fn end(&mut self) {
        let generation = self.place.generation;
        self.play_rest();
        self.play_kept();
        let sh = &self.sh;
        sh.audio.wait_drained(generation, &sh.stop);
        if sh.stop.load(Ordering::Acquire) {
            return;
        }
        let last = sh.audio.position_sec();
        if sh.if_still(generation, |w| {
            if last >= 0.0 {
                w.start(last, sh.clock.now());
            }
            sh.audio_done.store(true, Ordering::Release);
        }) {
            sh.check_ended();
        }
    }
}

fn audio_loop(sh: Arc<Shared>, first: Option<AudioDec>, place: Place) {
    let mut sound = Sound {
        sh: sh.clone(),
        cur: first,
        swr: None,
        tempo: None,
        no_tempo: None,
        owed: 0.0,
        slowed: Vec::new(),
        samples: Vec::new(),
        next_pts: -1.0,
        place,
    };
    while let Some(item) = sh.aq.pop(&sh.stop) {
        sh.wait_while_paused();
        match item {
            Item::Flush(p) => {
                sound.place = p;
                if let Some(c) = sound.cur.as_mut() {
                    c.dec.flush();
                }
                sound.fresh();
            }
            Item::Swap(d) => {
                sound.cur = Some(*d);
                sound.fresh();
            }
            Item::Join(d) => {
                // The resampler goes on from one to the other where both have the same kind of sound.
                sound.play_rest();
                sound.cur = Some(*d);
                sound.next_pts = -1.0;
                sound.place.until = -1.0;
            }
            Item::Eof => sound.end(),
            Item::Packet(pkt) => {
                let Some(c) = sound.cur.as_mut() else {
                    continue;
                };
                if c.dec.send_packet(&pkt).is_ok() {
                    sound.play_ready();
                }
            }
        }
    }
}

// ------------------------------------------------------------------ keeping the window up to date

/// Tells the window about what changes by itself while playing: the position and the read-ahead (four times a
/// second at most), and a stall starting or ending. It sleeps for as long as nothing is playing, so an idle or
/// paused player costs nothing here.
fn ticker(sh: Arc<Shared>) {
    let (mut pos, mut ahead) = (-1.0f64, -1.0f64);
    let mut watch = StallWatch::new(sh.clock.now());
    let mut resting = true;
    // When the last look was due: the next is a tick after this.
    let mut looked = sh.clock.now();
    loop {
        {
            let mut g = lock(&sh.tick_mu);
            loop {
                if sh.stop.load(Ordering::Acquire) {
                    return;
                }
                if !sh.watching() {
                    resting = true;
                    g = sh.tick_cv.wait(g).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if resting {
                    // Starting over: whatever came before was a pause or a seek, not a stall.
                    resting = false;
                    looked = sh.clock.now();
                    watch.restart(looked);
                    pos = -1.0;
                    ahead = -1.0;
                }
                if sh.clock.now() >= looked + TICK {
                    break;
                }
                g = sh.clock.wait(&sh.tick_cv, g, looked, TICK);
            }
        }
        looked = look_due(looked, sh.clock.now());
        if !sh.watching() {
            continue;
        }
        let here = stream_position_of(&sh);
        let marks = (
            sh.frames_decoded.load(Ordering::Relaxed),
            sh.frames_shown.load(Ordering::Relaxed),
            sh.audio.frames_written(),
            (here * 1000.0) as i64,
        );
        // A picture waiting for its time, or the file read to its end, is a wait that was asked for.
        let waiting = sh.pacing.load(Ordering::Acquire) || sh.eof.load(Ordering::Acquire);
        let stalled = watch.look(sh.clock.now(), marks, waiting);
        let was = sh.stalled.swap(stalled, Ordering::AcqRel);
        let read = sh.buffered(here);
        if was != stalled || (here - pos).abs() >= 0.001 || (read - ahead).abs() >= 0.1 {
            pos = here;
            ahead = read;
            sh.out.bump();
        }
    }
}

/// When the look being taken `now` was due, `last` being when the one before it was. A system that wakes threads late
/// (to save power, macOS does) would otherwise lose a little on every look. After a longer hold-up the missed looks
/// aren't made up for.
fn look_due(last: Duration, now: Duration) -> Duration {
    let due = last + TICK;
    if now < due + TICK { due } else { now }
}

/// What the ticker counts as progress: frames decoded and shown, sound written, the position in milliseconds.
type Marks = (i64, i64, i64, i64);

/// Tells a stall: nothing has moved for longer than [`STALL_AFTER`] and nothing asked for the wait. It reads no
/// clock of its own, the time is handed in, so a test says exactly how long it has been.
struct StallWatch {
    marks: Marks,
    moved: Duration,
}

impl StallWatch {
    fn new(now: Duration) -> StallWatch {
        StallWatch {
            marks: (0, 0, 0, 0),
            moved: now,
        }
    }

    /// Starting over: whatever came before was a pause or a seek, not a stall.
    fn restart(&mut self, now: Duration) {
        self.moved = now;
    }

    /// Whether this is a stall, at `now`, with the counters as they are.
    fn look(&mut self, now: Duration, marks: Marks, waiting: bool) -> bool {
        if marks != self.marks {
            self.marks = marks;
            self.moved = now;
        }
        !waiting && now.saturating_sub(self.moved) > STALL_AFTER
    }
}

/// Seconds since the stream's first timestamp, as [`Player::stream_position`] says it.
fn stream_position_of(s: &Shared) -> f64 {
    if let Some(at) = s.rendered_at() {
        return at;
    }
    if s.opened.load(Ordering::Acquire) && s.audio_only_now() {
        let at = s.clock();
        s.heard(at);
        let at = (at - s.base.load()).max(0.0);
        let d = s.duration.load();
        return if d > 0.0 { at.min(d) } else { at };
    }
    s.position.load()
}

// ------------------------------------------------------------------ the player

/// Sessions told to stop whose threads haven't ended yet, over all players.
static ENDING: AtomicUsize = AtomicUsize::new(0);

/// Has the process wait, when it leaves, for the threads of stopped sessions: decoders still being closed while the
/// system libraries under them are taken down crash it. A player may be dropped on a thread nobody waits for.
fn wait_at_exit() {
    #[cfg(unix)]
    {
        extern "C" fn wait() {
            // A source that won't answer gets a moment, not forever.
            for _ in 0..200 {
                if ENDING.load(Ordering::Acquire) == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        unsafe extern "C" {
            fn atexit(f: extern "C" fn()) -> std::ffi::c_int;
        }
        static ONCE: std::sync::Once = std::sync::Once::new();
        // SAFETY: the function lives as long as the program, takes nothing and doesn't unwind.
        ONCE.call_once(|| {
            unsafe { atexit(wait) };
        });
    }
}

/// Plays one thing at a time. Methods take `&self`, so a window can share it behind an `Arc`.
pub struct Player {
    audio: Arc<AudioOutput>,
    out: Arc<Outputs>,
    session: Mutex<Option<Arc<Shared>>>,
    generation: AtomicU64,
    paused: AtomicBool,
    volume: Mutex<f64>,
    speed: AtomicF64,
    /// Seconds the sound comes later than the file says, and the subtitles; less than nothing is earlier.
    sound_delay: AtomicF64,
    subtitle_delay: AtomicF64,
    level: Arc<AtomicU8>,
    unseen: Arc<AtomicBool>,
    next: Mutex<Option<PathBuf>>,
    retiring: Arc<AtomicUsize>,
}

impl Player {
    /// A player on this audio output (a [`NullSink`](crate::NullSink) in tests).
    pub fn new(audio: Arc<AudioOutput>) -> Player {
        crate::init();
        Player {
            audio,
            out: Arc::new(Outputs {
                handler: Mutex::new(None),
                frame: Mutex::new(None),
                serial: AtomicU64::new(0),
                changes: AtomicU64::new(0),
                waker: Mutex::new(None),
            }),
            session: Mutex::new(None),
            generation: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            volume: Mutex::new(1.0),
            speed: AtomicF64::new(1.0),
            sound_delay: AtomicF64::new(0.0),
            subtitle_delay: AtomicF64::new(0.0),
            level: Arc::default(),
            unseen: Arc::default(),
            next: Mutex::new(None),
            retiring: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn audio(&self) -> &Arc<AudioOutput> {
        &self.audio
    }

    /// Where events go. Called on the player's threads: do little and wake the window's loop.
    pub fn set_event_handler(&self, handler: impl Fn(Event) + Send + Sync + 'static) {
        *lock(&self.out.handler) = Some(Arc::new(handler));
    }

    /// Called after every [`changed`](Self::changed) bump, on whichever thread made the change: do little (wake the
    /// window's loop) and never call back into this player's setters from it. Replaces the waker before.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        *lock(&self.out.waker) = Some(Arc::new(waker));
    }

    /// A count that goes up whenever [`state`](Self::state) has something new for a window to show: opening,
    /// stopping, pausing, seeking, a new speed or volume, tracks, chapters, the end, a failure, a stall starting or
    /// ending, and the position and read-ahead while playing (at most four times a second). It never moves while
    /// nothing changes, so a window can sleep until it does. New pictures are not counted: they come as
    /// [`Event::Frame`] and [`latest_frame`](Self::latest_frame).
    pub fn changed(&self) -> u64 {
        self.out.changes.load(Ordering::Acquire)
    }

    fn session(&self) -> Option<Arc<Shared>> {
        lock(&self.session).clone()
    }

    fn retire(&self, s: Option<Arc<Shared>>) {
        let Some(s) = s else { return };
        // A source stuck on a bad sector mustn't hold up the window.
        s.stop.store(true, Ordering::Release);
        s.wake_all();
        let handle = lock(&s.thread).take();
        if let Some(h) = handle {
            self.retiring.fetch_add(1, Ordering::AcqRel);
            wait_at_exit();
            ENDING.fetch_add(1, Ordering::AcqRel);
            let count = self.retiring.clone();
            let s2 = s.clone();
            std::thread::spawn(move || {
                while !h.is_finished() {
                    s2.wake_all();
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = h.join();
                let tick = lock(&s2.ticking).take();
                if let Some(tick) = tick {
                    s2.wake_all();
                    let _ = tick.join();
                }
                drop(s2);
                count.fetch_sub(1, Ordering::AcqRel);
                ENDING.fetch_sub(1, Ordering::AcqRel);
            });
        }
    }

    /// Starts playing. Problems arrive as [`Event::Failed`] and [`Status::Failed`].
    pub fn open(&self, source: MediaSource) {
        self.open_with(source, OpenOptions::default());
    }

    pub fn open_with(&self, source: MediaSource, opts: OpenOptions) {
        let previous = lock(&self.session).take();
        self.retire(previous);
        // Far enough on that nothing a finished session counted can meet it.
        let generation = self.generation.fetch_add(1 << 32, Ordering::AcqRel) + (1 << 32);
        self.audio.clear(generation);
        *lock(&self.out.frame) = None;
        let (demux, given) = (Arc::new(Signal::default()), Arc::new(Signal::default()));
        let paused = self.paused.load(Ordering::Acquire);
        let sh = Arc::new(Shared {
            clock: self.audio.clock(),
            out: self.out.clone(),
            audio: self.audio.clone(),
            opts,
            stop: AtomicBool::new(false),
            demux: demux.clone(),
            vq: PacketQueue::new(demux.clone(), given.clone()),
            aq: PacketQueue::new(demux, given),
            req: Mutex::new(Requests {
                next: Some(lock(&self.next).clone()),
                ..Requests::default()
            }),
            paused: AtomicBool::new(paused),
            pause_mu: Mutex::new(()),
            pause_cv: Condvar::new(),
            opened: AtomicBool::new(false),
            failed: Mutex::new(None),
            eof: AtomicBool::new(false),
            video_done: AtomicBool::new(false),
            audio_done: AtomicBool::new(false),
            ended_sent: AtomicBool::new(false),
            got_frame: AtomicBool::new(false),
            position: AtomicF64::new(0.0),
            first_sec: AtomicF64::new(0.0),
            duration: AtomicF64::new(0.0),
            audio_started: AtomicU64::new(NO_PLACE),
            seek_gen: AtomicU64::new(generation),
            v_index: AtomicI32::new(-1),
            a_index: AtomicI32::new(-1),
            wall: Mutex::new(Wall {
                generation,
                base: -1.0,
                at: self.audio.clock().now(),
                paused,
                speed: self.speed.load(),
            }),
            speed: AtomicF64::new(self.speed.load()),
            sound_delay: AtomicF64::new(self.sound_delay.load()),
            demuxed_to: AtomicF64::new(0.0),
            pacing: AtomicBool::new(false),
            stalled: AtomicBool::new(false),
            owed: AtomicU32::new(u32::from(paused)),
            stepped: AtomicBool::new(false),
            frame_secs: AtomicF64::new(0.04),
            repeat: Mutex::new(None),
            heard_any: AtomicBool::new(false),
            tick_mu: Mutex::new(()),
            tick_cv: Condvar::new(),
            info: Mutex::new(Info {
                current_audio: -1,
                current_sub: -1,
                ..Default::default()
            }),
            base: AtomicF64::new(0.0),
            joint: Mutex::new(None),
            level: self.level.clone(),
            unseen: self.unseen.clone(),
            hidden: AtomicBool::new(false),
            left_early: AtomicBool::new(false),
            cues: Mutex::new(VecDeque::new()),
            next_cue: AtomicU64::new(1),
            frames_decoded: AtomicI64::new(0),
            frames_shown: AtomicI64::new(0),
            frames_dropped: AtomicI64::new(0),
            thread: Mutex::new(None),
            volume: AtomicF64::new(self.volume()),
            rendered: Mutex::default(),
            ticking: Mutex::new(None),
        });
        // A clock moved by hand (a test's) wakes whatever sleeps on it; the system's has nothing to do here.
        let weak = Arc::downgrade(&sh);
        sh.clock.on_advance(Box::new(move || {
            let Some(s) = weak.upgrade() else {
                return false;
            };
            {
                let _g = lock(&s.pause_mu);
                s.pause_cv.notify_all();
            }
            s.wake_ticker();
            true
        }));
        let s2 = sh.clone();
        match std::thread::Builder::new()
            .name("wmp-demux".into())
            .spawn(move || demux_main(s2, source))
        {
            Ok(h) => *lock(&sh.thread) = Some(h),
            Err(_) => sh.fail(tr("WittyMediaPlayer couldn't start playing.")),
        }
        let s3 = sh.clone();
        let tick = std::thread::Builder::new()
            .name("wmp-tick".into())
            .spawn(move || ticker(s3));
        *lock(&sh.ticking) = tick.ok();
        *lock(&self.session) = Some(sh);
        self.out.bump();
    }

    /// Stops and lets go of everything.
    pub fn stop(&self) {
        let s = lock(&self.session).take();
        if s.is_some() {
            self.retire(s);
            let generation = self.generation.fetch_add(1 << 32, Ordering::AcqRel) + (1 << 32);
            self.audio.clear(generation);
            self.out.bump();
        }
        *lock(&self.out.frame) = None;
    }

    pub fn has_media(&self) -> bool {
        self.session().is_some()
    }

    pub fn set_paused(&self, paused: bool) {
        let before = self.paused.swap(paused, Ordering::AcqRel);
        self.audio.set_paused(paused);
        if let Some(s) = self.session() {
            {
                let _g = lock(&s.pause_mu);
                s.paused.store(paused, Ordering::Release);
                s.pause_cv.notify_all();
            }
            if !paused {
                s.owed.store(0, Ordering::Release);
                // Frames were stepped through: bring the sound to the picture.
                if s.stepped.swap(false, Ordering::AcqRel) {
                    s.go_to(s.position.load());
                }
            }
            s.pause_wall(paused);
            if let Some(film) = s.film() {
                film.pause(paused);
            }
            s.wake_ticker();
        }
        if before != paused {
            self.out.bump();
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// Goes to a time, in seconds.
    pub fn seek(&self, sec: f64) {
        let Some(s) = self.session() else { return };
        let d = s.duration.load();
        let sec = s.stream_time(sec);
        let sec = if d > 0.0 {
            sec.clamp(0.0, d)
        } else {
            sec.max(0.0)
        };
        lock(&s.req).seek = Some(sec);
        s.demux.notify();
    }

    /// Pauses, and moves one picture on, or back.
    ///
    /// For the window: a key and a button for each direction while a file is open.
    pub fn step_frame(&self, forward: bool) {
        self.set_paused(true);
        let Some(s) = self.session() else { return };
        if !s.opened.load(Ordering::Acquire) || s.audio_only_now() {
            return;
        }
        if forward && s.film().is_some() {
            s.go_to(stream_position_of(&s) + s.frame_secs.load());
        } else if forward {
            s.stepped.store(true, Ordering::Release);
            s.owe(1);
        } else {
            s.go_to((s.position.load() - s.frame_secs.load()).max(0.0));
        }
    }

    /// For the window: a control that marks A, then B, then ends it, drawing [`repeat`](Self::repeat) on the bar.
    ///
    /// Plays the stretch from `a` to `b`, in seconds as [`position`](Self::position) says them, over and over;
    /// None ends that. A stretch shorter than a tenth of a second is not taken. It ends with the file.
    pub fn set_repeat(&self, stretch: Option<(f64, f64)>) {
        let Some(s) = self.session() else { return };
        let stretch = stretch
            .filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0.0 && b - a >= 0.1)
            .map(|(a, b)| (s.stream_time(a), s.stream_time(b)));
        *lock(&s.repeat) = stretch;
        // Already past its end: go to it now.
        if let Some((a, b)) = stretch
            && s.position.load() >= b
        {
            s.go_to(a);
        }
        self.out.bump();
    }

    /// The stretch being repeated, if one is.
    pub fn repeat(&self) -> Option<(f64, f64)> {
        let s = self.session()?;
        let stretch = *lock(&s.repeat);
        stretch.map(|(a, b)| (s.disc_time(a), s.disc_time(b)))
    }

    /// Moves by this many seconds (negative is back).
    pub fn seek_by(&self, delta: f64) {
        self.seek(self.position() + delta);
    }

    /// Back 10 seconds.
    pub fn skip_back(&self) {
        self.seek_by(-10.0);
    }

    /// Forward 10 seconds.
    pub fn skip_forward(&self) {
        self.seek_by(10.0);
    }

    /// From the start again.
    pub fn restart(&self) {
        let Some(s) = self.session() else { return };
        lock(&s.req).restart = true;
        s.demux.notify();
    }

    pub fn set_volume(&self, v: f64) {
        let before = std::mem::replace(&mut *lock(&self.volume), v);
        self.audio.set_volume(v);
        if let Some(s) = self.session() {
            s.volume.store(v);
            if let Some(film) = s.film() {
                film.volume(heard(self.speed.load(), v));
            }
        }
        if before != v {
            self.out.bump();
        }
    }

    pub fn volume(&self) -> f64 {
        *lock(&self.volume)
    }

    /// Plays at this many times normal speed, from [`MIN_SPEED`] to [`MAX_SPEED`] (anything else is moved to the
    /// nearest). The sound keeps its pitch and the picture follows it. Above [`SOUND_MAX_SPEED`] there is no sound.
    /// Takes effect at once, from where it is.
    pub fn set_speed(&self, speed: f64) {
        let speed = if speed.is_finite() {
            speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        if (self.speed.load() - speed).abs() < 1e-9 {
            return;
        }
        self.speed.store(speed);
        if let Some(s) = self.session() {
            s.speed.store(speed);
            s.set_wall_speed(speed);
            if let Some(film) = s.film() {
                film.speed(speed);
                film.volume(heard(speed, self.volume()));
            } else if s.opened.load(Ordering::Acquire) {
                // What is already queued runs at the old speed: start again from here.
                let here = self.stream_position();
                let mut r = lock(&s.req);
                if r.seek.is_none() {
                    r.seek = Some(here);
                }
                drop(r);
                s.demux.notify();
            }
        }
        self.out.bump();
    }

    pub fn speed(&self) -> f64 {
        self.speed.load()
    }

    /// The equaliser on the film's sound, `None` for off (decibels beyond [`EQ_MAX_DB`](crate::EQ_MAX_DB) are held
    /// to it). Heard at once and kept across files. It doesn't reach what a [`Renderer`]'s own player plays.
    pub fn set_equalizer(&self, equalizer: Option<Equalizer>) {
        self.audio.set_equalizer(equalizer);
        self.out.bump();
    }

    pub fn equalizer(&self) -> Option<Equalizer> {
        self.audio.equalizer()
    }

    /// Makes the sound come this many seconds later than the file says, or earlier when it is less than nothing. The
    /// picture moves to it, at once. Kept across files.
    pub fn set_sound_delay(&self, seconds: f64) {
        self.sound_delay.store(seconds);
        if let Some(s) = self.session() {
            let before = s.sound_delay.load();
            s.sound_delay.store(seconds);
            // What it was given already has the time it had.
            if before != seconds && s.film().is_some() {
                s.go_to(stream_position_of(&s));
            }
        }
    }

    /// The same for the subtitles.
    pub fn set_subtitle_delay(&self, seconds: f64) {
        self.subtitle_delay.store(seconds);
    }

    /// Picks an audio stream by index from [`audio_tracks`](Self::audio_tracks); -1 is off.
    pub fn set_audio_track(&self, index: i32) {
        let Some(s) = self.session() else { return };
        lock(&s.req).audio = Some(index);
        s.demux.notify();
    }

    /// Picks a subtitle stream by index from [`subtitle_tracks`](Self::subtitle_tracks); -1 is off. `external` is a
    /// sidecar file.
    pub fn set_subtitle_track(&self, index: i32, external: bool) {
        let Some(s) = self.session() else { return };
        lock(&s.req).sub = Some((index, external));
        s.demux.notify();
    }

    /// Adds a subtitle file to what plays, and shows it.
    pub fn add_subtitles(&self, file: wmp_core::subtitles::SidecarTrack) {
        let Some(s) = self.session() else { return };
        lock(&s.req).add_sub = Some(file);
        s.demux.notify();
    }

    pub fn audio_tracks(&self) -> Vec<TrackInfo> {
        self.session()
            .map(|s| lock(&s.info).audio_tracks.clone())
            .unwrap_or_default()
    }

    pub fn subtitle_tracks(&self) -> Vec<TrackInfo> {
        self.session()
            .map(|s| lock(&s.info).sub_tracks.clone())
            .unwrap_or_default()
    }

    pub fn current_audio_track(&self) -> i32 {
        self.session().map_or(-1, |s| lock(&s.info).current_audio)
    }

    pub fn current_subtitle_track(&self) -> i32 {
        self.session().map_or(-1, |s| lock(&s.info).current_sub)
    }

    pub fn current_subtitle_external(&self) -> bool {
        self.session()
            .is_some_and(|s| lock(&s.info).current_sub_external)
    }

    /// Where playback is, in seconds.
    /// Where playback is: the disc's time for a disc title, else seconds into the media.
    pub fn position(&self) -> f64 {
        let Some(s) = self.session() else { return 0.0 };
        s.disc_time(self.stream_position())
    }

    /// Seconds since the stream's first timestamp.
    fn stream_position(&self) -> f64 {
        let Some(s) = self.session() else { return 0.0 };
        // With no picture, the sound says where we are.
        stream_position_of(&s)
    }

    pub fn duration(&self) -> f64 {
        self.session().map_or(0.0, |s| s.duration.load())
    }

    pub fn is_audio_only(&self) -> bool {
        self.session().is_some_and(|s| lock(&s.info).audio_only)
    }

    pub fn title(&self) -> String {
        self.session()
            .map(|s| lock(&s.info).title.clone())
            .unwrap_or_default()
    }

    /// Says what plays after this file, so that music goes on into it without a pause ([`Event::Next`]). It holds until
    /// it is said again, for the files opened after this one too. A film doesn't go on by itself.
    pub fn set_next(&self, path: Option<PathBuf>) {
        lock(&self.next).clone_from(&path);
        if let Some(s) = self.session() {
            lock(&s.req).next = Some(path);
            s.demux.notify();
        }
    }

    /// Which of the files' own words on how loud they are is followed. Heard within a moment.
    /// Whether anyone can see the picture. While not, a film's pictures are not decoded and the sound goes on.
    ///
    /// For the window: `false` while it is minimised, hidden or wholly covered, `true` again when it shows.
    pub fn set_picture_wanted(&self, wanted: bool) {
        self.unseen.store(!wanted, Ordering::Release);
        if let Some(s) = self.session() {
            // Paused, one picture is owed, or the old one would stay.
            if wanted && s.hidden.load(Ordering::Acquire) && s.paused.load(Ordering::Acquire) {
                s.owe(1);
            }
            let _g = lock(&s.pause_mu);
            s.pause_cv.notify_all();
        }
    }

    pub fn set_level(&self, level: Level) {
        self.level.store(level.number(), Ordering::Release);
    }

    /// Who made it, and what it is from.
    pub fn tags(&self) -> Tags {
        self.session()
            .map(|s| lock(&s.info).tags.clone())
            .unwrap_or_default()
    }

    pub fn cover_art(&self) -> Option<CoverArt> {
        self.session().and_then(|s| lock(&s.info).cover.clone())
    }

    pub fn status(&self) -> Status {
        let Some(s) = self.session() else {
            return Status::Idle;
        };
        if let Some(m) = lock(&s.failed).clone() {
            return Status::Failed(m);
        }
        if !s.opened.load(Ordering::Acquire) {
            return Status::Opening;
        }
        if s.ended_sent.load(Ordering::Acquire) {
            return Status::Ended;
        }
        if self.paused() {
            Status::Paused
        } else {
            Status::Playing
        }
    }

    pub fn stats(&self) -> PlayerStats {
        let mut out = PlayerStats::default();
        if let Some(s) = self.session() {
            out = lock(&s.info).stats.clone();
            out.frames_decoded = s.frames_decoded.load(Ordering::Relaxed);
            out.frames_shown = s.frames_shown.load(Ordering::Relaxed);
            out.frames_dropped = s.frames_dropped.load(Ordering::Relaxed);
        }
        out.audio_frames = self.audio.frames_written();
        out.underruns = self.audio.underruns();
        out
    }

    /// Everything the controls show, as it is now. Cheap enough to call on every change of [`changed`](Self::changed).
    pub fn state(&self) -> PlayerState {
        let status = self.status();
        let mut st = PlayerState {
            position: 0.0,
            duration: 0.0,
            buffered: 0.0,
            paused: self.paused(),
            error: match &status {
                Status::Failed(m) => Some(m.clone()),
                _ => None,
            },
            status,
            speed: self.speed(),
            volume: self.volume(),
            audio_tracks: Vec::new(),
            current_audio_track: -1,
            subtitle_tracks: Vec::new(),
            current_subtitle_track: -1,
            current_subtitle_external: false,
            chapters: Vec::new(),
            stalled: false,
            is_audio_only: false,
            title: String::new(),
            notice: None,
        };
        let Some(s) = self.session() else { return st };
        st.duration = s.duration.load();
        {
            let i = lock(&s.info);
            st.audio_tracks = i.audio_tracks.clone();
            st.current_audio_track = i.current_audio;
            st.subtitle_tracks = i.sub_tracks.clone();
            st.current_subtitle_track = i.current_sub;
            st.current_subtitle_external = i.current_sub_external;
            st.chapters = i.chapters.clone();
            st.is_audio_only = i.audio_only;
            st.title = i.title.clone();
            st.notice = i.notice.clone();
        }
        let here = self.stream_position();
        st.position = s.disc_time(here);
        st.buffered = s.buffered(here);
        st.stalled = s.stalled.load(Ordering::Acquire);
        st
    }

    /// The newest picture. Cheap to call: it hands out a shared pointer. Compare `serial` to see whether it changed.
    pub fn latest_frame(&self) -> Option<Arc<VideoFrame>> {
        lock(&self.out.frame).clone()
    }

    /// How long it is until other subtitles are to show than now, in seconds of the film.
    pub fn cues_change_in(&self) -> Option<f64> {
        let s = self.session()?;
        let now = self.stream_position() - self.subtitle_delay.load();
        lock(&s.cues)
            .iter()
            .flat_map(|c| [c.start, c.end])
            .filter(|at| *at > now)
            .min_by(f64::total_cmp)
            .map(|at| at - now)
    }

    /// Which cues are to show at this moment, by their ids.
    pub fn active_cue_ids(&self) -> Vec<u64> {
        let Some(s) = self.session() else {
            return Vec::new();
        };
        let now = self.stream_position() - self.subtitle_delay.load();
        lock(&s.cues)
            .iter()
            .filter(|c| c.start <= now && c.end > now)
            .map(|c| c.id)
            .collect()
    }

    /// Cues to show at this moment (only a disc's forced ones when `forced_only`).
    pub fn active_cues(&self, forced_only: bool) -> Vec<SubtitleCue> {
        let Some(s) = self.session() else {
            return Vec::new();
        };
        let now = self.stream_position() - self.subtitle_delay.load();
        lock(&s.cues)
            .iter()
            .filter(|c| c.start <= now && c.end > now && (!forced_only || c.forced))
            .cloned()
            .collect()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
        // A source that won't answer gets a moment, not forever.
        for _ in 0..200 {
            if self.retiring.load(Ordering::Acquire) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod stall_tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn wall() -> Wall {
        Wall {
            generation: 0,
            base: -1.0,
            at: Duration::ZERO,
            paused: false,
            speed: 1.0,
        }
    }

    #[test]
    fn the_wall_clock_runs_at_the_speed_and_stops_when_paused() {
        let mut w = wall();
        assert_eq!(w.at(ms(5000)), -1.0, "not set yet");
        w.start(10.0, ms(1000));
        assert_eq!(w.at(ms(1000)), 10.0);
        assert_eq!(w.at(ms(3500)), 12.5);
        w.pause(true, ms(3500));
        assert_eq!(w.at(ms(60_000)), 12.5, "a pause holds the time");
        w.pause(false, ms(60_000));
        assert_eq!(w.at(ms(61_000)), 13.5);
        // Pausing twice, or resuming twice, loses and gains nothing.
        w.pause(true, ms(62_000));
        w.pause(true, ms(70_000));
        assert_eq!(w.at(ms(80_000)), 14.5);
    }

    #[test]
    fn the_wall_clock_goes_on_from_where_it_is_at_a_new_speed() {
        let mut w = wall();
        w.start(0.0, ms(0));
        w.set_speed(2.0, ms(1000));
        assert_eq!(w.at(ms(1000)), 1.0, "up to the change it ran at 1x");
        assert_eq!(w.at(ms(2000)), 3.0);
        w.set_speed(0.5, ms(2000));
        assert_eq!(w.at(ms(4000)), 4.0);
        // A change while paused is kept for when it runs again.
        w.pause(true, ms(4000));
        w.set_speed(4.0, ms(5000));
        assert_eq!(w.at(ms(6000)), 4.0);
        w.pause(false, ms(6000));
        assert_eq!(w.at(ms(7000)), 8.0);
    }

    #[test]
    fn a_picture_the_computer_cannot_keep_up_with_is_said_once() {
        let mut keeping = Keeping::default();
        // Now and then behind: nothing to say.
        assert!(!(0..2000).any(|i| keeping.too_much(f64::from(i) * 0.04, i % 10 == 0)));
        let mut keeping = Keeping::default();
        let said = (0..1000)
            .filter(|i| keeping.too_much(f64::from(*i) * 0.04, i % 2 == 0))
            .count();
        assert_eq!(said, 1);
    }

    #[test]
    fn the_matrix_is_the_files_or_goes_by_the_height() {
        use ffm::color::Space;
        assert_eq!(matrix_of(Space::Unspecified, 576, false), Matrix::Bt601);
        assert_eq!(matrix_of(Space::Unspecified, 577, false), Matrix::Bt709);
        assert_eq!(matrix_of(Space::BT709, 480, false), Matrix::Bt709);
        assert_eq!(matrix_of(Space::SMPTE170M, 1080, false), Matrix::Bt601);
        assert_eq!(matrix_of(Space::Unspecified, 2160, true), Matrix::Bt2020);
    }

    #[test]
    fn looks_that_come_late_are_still_four_a_second() {
        // Every wake 60 ms late, for four seconds.
        let (mut due, mut looks) = (ms(0), 0);
        while due < ms(4000) {
            due = look_due(due, due + TICK + ms(60));
            looks += 1;
        }
        assert_eq!((looks, due), (16, ms(4000)));
        // A hold-up of a second is one late look, not four at once.
        assert_eq!(look_due(ms(0), ms(1000)), ms(1000));
    }

    #[test]
    fn a_stall_is_nothing_moving_for_more_than_a_second() {
        let mut w = StallWatch::new(ms(0));
        let marks = (10, 10, 4800, 200);
        assert!(!w.look(ms(0), marks, false));
        assert!(!w.look(ms(250), marks, false));
        assert!(
            !w.look(ms(1000), marks, false),
            "a second exactly is not yet"
        );
        assert!(w.look(ms(1001), marks, false));
        assert!(w.look(ms(5000), marks, false), "and it stays one");
        // Moving again ends it, and the second starts over from there.
        let moved = (11, 11, 4800, 240);
        assert!(!w.look(ms(5250), moved, false));
        assert!(!w.look(ms(6250), moved, false));
        assert!(w.look(ms(6251), moved, false));
    }

    #[test]
    fn a_wait_that_was_asked_for_is_no_stall() {
        let mut w = StallWatch::new(ms(0));
        let marks = (1, 1, 1, 1);
        assert!(!w.look(ms(0), marks, true));
        assert!(
            !w.look(ms(60_000), marks, true),
            "a picture waiting for its time"
        );
        // The moment the wait is over, the minute that passed counts: nothing moved all that time.
        assert!(w.look(ms(60_250), marks, false));
    }

    #[test]
    fn a_pause_or_seek_starts_the_second_over() {
        let mut w = StallWatch::new(ms(0));
        let marks = (1, 1, 1, 1);
        assert!(!w.look(ms(0), marks, false));
        w.restart(ms(30_000));
        assert!(!w.look(ms(30_900), marks, false));
        assert!(w.look(ms(31_001), marks, false));
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use ffm::color::{Primaries as P, TransferCharacteristic as T};

    /// A picture whose odd rows are of another moment than its even ones: a comb.
    fn comb(n: i64) -> frame::Video {
        let mut f = frame::Video::new(format::Pixel::YUV420P, 64, 64);
        let stride = f.stride(0);
        for (y, row) in f.data_mut(0).chunks_exact_mut(stride).enumerate() {
            row.fill(if y % 2 == 0 { 40 } else { 200 });
        }
        for plane in [1, 2] {
            f.data_mut(plane).fill(128);
        }
        f.set_pts(Some(n));
        ff::mark_halves(&mut f);
        f
    }

    #[test]
    fn half_pictures_are_put_together_and_none_is_lost() {
        crate::init();
        let mut fields = Fields::new(&comb(0), Rational(1, 25)).expect("bwdif is in FFmpeg");
        let mut out = Vec::new();
        for n in 0..5 {
            assert!(fields.fits(&comb(n)));
            out.extend(fields.push(comb(n)));
        }
        out.extend(fields.finish());
        assert_eq!(out.len(), 5);
        assert!(out.iter().all(|f| f.format() == format::Pixel::YUV420P));
    }

    #[test]
    fn hdr_tags_map_to_hdr() {
        let pq = hdr_from_tags(T::SMPTE2084, P::BT2020, Some(1000.0));
        assert_eq!(
            pq,
            Some(Hdr {
                transfer: Transfer::Pq,
                primaries: Primaries::Bt2020,
                peak_nits: Some(1000.0)
            })
        );
        let hlg = hdr_from_tags(T::ARIB_STD_B67, P::BT2020, None);
        assert_eq!(
            hlg.map(|h| (h.transfer, h.peak_nits)),
            Some((Transfer::Hlg, None))
        );
        // A zero peak is no peak.
        assert_eq!(
            hdr_from_tags(T::SMPTE2084, P::BT2020, Some(0.0)).and_then(|h| h.peak_nits),
            None
        );
        // SDR, or HDR transfer on other primaries, is SDR.
        assert_eq!(hdr_from_tags(T::BT709, P::BT709, None), None);
        assert_eq!(hdr_from_tags(T::BT709, P::BT2020, None), None);
        assert_eq!(hdr_from_tags(T::SMPTE2084, P::BT709, None), None);
    }

    #[test]
    fn layouts_follow_chroma_and_depth() {
        use format::Pixel as F;
        for f in [F::YUV420P, F::YUVJ420P, F::NV12, F::NV21] {
            assert_eq!(layout_of(f), Layout::Nv12, "{f:?}");
        }
        for f in [F::YUV420P10LE, F::P010LE, F::YUV420P12LE] {
            assert_eq!(layout_of(f), Layout::P010, "{f:?}");
        }
        for f in [
            F::YUVA420P,
            F::RGBA,
            F::BGRA,
            F::YUV444P,
            F::YUV422P,
            F::PAL8,
            F::GRAY8,
        ] {
            assert_eq!(layout_of(f), Layout::Rgba, "{f:?}");
        }
    }
}
