//! Optional playback through the VLC libraries (libVLC 3, by VideoLAN and its contributors), loaded at run time from a
//! VLC the viewer has installed. None of it ships with this player. (Was: src/media/vlcplayback.cpp)
//!
//! All input reaches VLC through this player's own byte reader, so VLC never opens a file, a web address or a disc
//! itself. Its disc modules, which can use libdvdcss, are never chosen (the demuxers are listed by name), and a
//! protected disc has already been refused before anything gets here.
//!
//! This is a player of its own with the same shape as [`crate::Player`]: the window picks one or the other for what it
//! opens. Pictures arrive as RGBA in [`VlcPlayback::latest_frame`].
#![allow(unsafe_code)]

use crate::player::{ByteSource, Event, Pixels, PlayerStats, VideoFrame};
use crate::subs::TrackInfo;
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_float, c_int, c_uint, c_void};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What VLC may read a file as: never its disc modules, which can use libdvdcss. A file that's really a disc image
/// with the wrong name just won't open.
pub const FILE_DEMUXERS: &str =
    ":demux=mkv,mp4,avi,ps,ts,ogg,flac,wav,asf,mpgv,mpga,es,aiff,caf,avformat,none";

/// The disc modules VLC must never be allowed to load.
pub const FORBIDDEN_MODULES: &[&str] = &[
    "libdvdnav_plugin",
    "libdvdread_plugin",
    "liblibbluray_plugin",
    "libdvdcss",
];

/// A stretch of a disc title's timeline, for turning a byte place into a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub bytes: i64,
    pub start_sec: f64,
    pub duration_sec: f64,
    /// On a 90 kHz clock; -1 until the stream shows it.
    pub base_pts: i64,
}

/// The stream ids VLC gives a DVD's streams, from the ids FFmpeg and the engine use.
pub fn disc_stream_id(container: &str, id: i32) -> i32 {
    if container == "mpegts" || id == 0 {
        return id; // a PID
    }
    if id >= 0x1c0 {
        return id & 0xff; // 0x1e0 video, 0x1c0 MPEG audio
    }
    0xbd00 | id // AC-3, DTS, LPCM and sub-pictures are in private stream 1
}

/// A byte place (0..1 of the stream) as a time on the title's timeline.
pub fn time_at(segments: &[Segment], fraction: f64) -> f64 {
    let total: i64 = segments.iter().map(|g| g.bytes).sum();
    if total <= 0 {
        return 0.0;
    }
    let mut at = (fraction.clamp(0.0, 1.0) * total as f64) as i64;
    for (i, g) in segments.iter().enumerate() {
        if at < g.bytes || i + 1 == segments.len() {
            return g.start_sec
                + if g.bytes > 0 {
                    at as f64 / g.bytes as f64
                } else {
                    0.0
                } * g.duration_sec;
        }
        at -= g.bytes;
    }
    0.0
}

/// A time on the title's timeline as a byte place (0..1 of the stream): the other way round from [`time_at`].
pub fn fraction_at(segments: &[Segment], sec: f64) -> f64 {
    let total: i64 = segments.iter().map(|g| g.bytes).sum();
    if total <= 0 {
        return 0.0;
    }
    let mut before = 0i64;
    for (i, g) in segments.iter().enumerate() {
        if sec < g.start_sec + g.duration_sec || i + 1 == segments.len() {
            let inside = if g.duration_sec > 0.0 {
                ((sec - g.start_sec) / g.duration_sec).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (before as f64 + inside * g.bytes as f64) / total as f64;
        }
        before += g.bytes;
    }
    0.0
}

// libVLC's names, the installed runtime's first. A stock install has only the versioned files
// (libvlc.so.5, libvlccore.so.9); the unversioned names come from development packages.
#[cfg(windows)]
const LIB_NAMES: &[&str] = &["libvlc.dll"];
#[cfg(windows)]
const CORE_NAMES: &[&str] = &["libvlccore.dll"];
#[cfg(target_os = "macos")]
const LIB_NAMES: &[&str] = &["libvlc.5.dylib", "libvlc.dylib"];
#[cfg(target_os = "macos")]
const CORE_NAMES: &[&str] = &["libvlccore.9.dylib", "libvlccore.dylib"];
#[cfg(all(unix, not(target_os = "macos")))]
const LIB_NAMES: &[&str] = &["libvlc.so.5", "libvlc.so"];
#[cfg(all(unix, not(target_os = "macos")))]
const CORE_NAMES: &[&str] = &["libvlccore.so.9", "libvlccore.so"];

/// The first of `names` that is in `folder`.
fn in_folder(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    names.iter().map(|n| folder.join(n)).find(|p| p.exists())
}

/// Where VLC is installed on this computer, if anywhere. Only ever reads.
pub fn detect_folder() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_LOCAL_MACHINE;
        if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\VideoLAN\\VLC") {
            if let Ok(dir) = key.get_value::<String, _>("InstallDir") {
                places.push(PathBuf::from(dir));
            }
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            places.push(PathBuf::from(pf).join("VideoLAN").join("VLC"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        places.push(PathBuf::from("/Applications/VLC.app/Contents/MacOS/lib"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for d in [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/lib",
        ] {
            places.push(PathBuf::from(d));
        }
    }
    places
        .into_iter()
        .find(|p| in_folder(p, LIB_NAMES).is_some())
}

type OpenCb = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut u64) -> c_int;
type ReadCb = unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> isize;
type SeekCb = unsafe extern "C" fn(*mut c_void, u64) -> c_int;
type CloseCb = unsafe extern "C" fn(*mut c_void);
type LockCb = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type UnlockCb = unsafe extern "C" fn(*mut c_void, *mut c_void, *const *mut c_void);
type DisplayCb = unsafe extern "C" fn(*mut c_void, *mut c_void);
type FormatCb = unsafe extern "C" fn(
    *mut *mut c_void,
    *mut c_char,
    *mut c_uint,
    *mut c_uint,
    *mut c_uint,
    *mut c_uint,
) -> c_uint;
type CleanupCb = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
struct TrackDesc {
    id: c_int,
    name: *mut c_char,
    next: *mut TrackDesc,
}

/// The parts of libVLC 3 used here, resolved by name: nothing is needed at build time.
struct Api {
    _core: Library,
    _lib: Library,
    new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void,
    release: unsafe extern "C" fn(*mut c_void),
    get_version: unsafe extern "C" fn() -> *const c_char,
    media_new_callbacks: unsafe extern "C" fn(
        *mut c_void,
        OpenCb,
        ReadCb,
        SeekCb,
        CloseCb,
        *mut c_void,
    ) -> *mut c_void,
    media_add_option: unsafe extern "C" fn(*mut c_void, *const c_char),
    media_release: unsafe extern "C" fn(*mut c_void),
    player_new_from_media: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    player_release: unsafe extern "C" fn(*mut c_void),
    player_play: unsafe extern "C" fn(*mut c_void) -> c_int,
    player_stop: unsafe extern "C" fn(*mut c_void),
    player_set_pause: unsafe extern "C" fn(*mut c_void, c_int),
    player_get_time: unsafe extern "C" fn(*mut c_void) -> i64,
    player_set_time: unsafe extern "C" fn(*mut c_void, i64),
    player_get_length: unsafe extern "C" fn(*mut c_void) -> i64,
    player_get_position: unsafe extern "C" fn(*mut c_void) -> c_float,
    player_set_position: unsafe extern "C" fn(*mut c_void, c_float),
    video_get_size: unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint, *mut c_uint) -> c_int,
    player_get_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    video_set_callbacks:
        unsafe extern "C" fn(*mut c_void, LockCb, UnlockCb, DisplayCb, *mut c_void),
    video_set_format_callbacks: unsafe extern "C" fn(*mut c_void, FormatCb, CleanupCb),
    audio_set_volume: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    audio_get_track_description: unsafe extern "C" fn(*mut c_void) -> *mut TrackDesc,
    audio_get_track: unsafe extern "C" fn(*mut c_void) -> c_int,
    audio_set_track: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    video_get_spu_description: unsafe extern "C" fn(*mut c_void) -> *mut TrackDesc,
    video_get_spu: unsafe extern "C" fn(*mut c_void) -> c_int,
    video_set_spu: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    track_description_list_release: unsafe extern "C" fn(*mut TrackDesc),
}

// SAFETY: the table is plain function pointers into libraries that stay loaded for as long as it lives; libVLC's
// functions are thread safe by its documentation.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

const STATE_PLAYING: c_int = 3;
const STATE_PAUSED: c_int = 4;
const STATE_ENDED: c_int = 6;
const STATE_ERROR: c_int = 7;

fn load_api(folder: &Path) -> Result<(Api, String), String> {
    let (Some(lib_path), Some(core_path)) =
        (in_folder(folder, LIB_NAMES), in_folder(folder, CORE_NAMES))
    else {
        return Err("VLC's libraries aren't in that folder.".to_string());
    };
    // SAFETY: loading a shared library runs its initialisers; these are VLC's own, from a folder the viewer chose.
    let (core, lib) = unsafe {
        let core = Library::new(core_path);
        let lib = Library::new(lib_path);
        match (core, lib) {
            (Ok(c), Ok(l)) => (c, l),
            _ => {
                return Err(
                    "VLC's libraries couldn't be loaded. A 64-bit VLC 3 is needed.".to_string(),
                );
            }
        }
    };
    macro_rules! get {
        ($name:literal) => {
            // SAFETY: the symbol's real C signature is the field's type, from libVLC 3's public header.
            match unsafe { lib.get($name) } {
                Ok(s) => *s,
                Err(_) => return Err("This version of VLC isn't one WittyMediaPlayer knows how to use. VLC 3 is needed.".to_string()),
            }
        };
    }
    let api = Api {
        new: get!(b"libvlc_new\0"),
        release: get!(b"libvlc_release\0"),
        get_version: get!(b"libvlc_get_version\0"),
        media_new_callbacks: get!(b"libvlc_media_new_callbacks\0"),
        media_add_option: get!(b"libvlc_media_add_option\0"),
        media_release: get!(b"libvlc_media_release\0"),
        player_new_from_media: get!(b"libvlc_media_player_new_from_media\0"),
        player_release: get!(b"libvlc_media_player_release\0"),
        player_play: get!(b"libvlc_media_player_play\0"),
        player_stop: get!(b"libvlc_media_player_stop\0"),
        player_set_pause: get!(b"libvlc_media_player_set_pause\0"),
        player_get_time: get!(b"libvlc_media_player_get_time\0"),
        player_set_time: get!(b"libvlc_media_player_set_time\0"),
        player_get_length: get!(b"libvlc_media_player_get_length\0"),
        player_get_position: get!(b"libvlc_media_player_get_position\0"),
        player_set_position: get!(b"libvlc_media_player_set_position\0"),
        player_get_state: get!(b"libvlc_media_player_get_state\0"),
        video_get_size: get!(b"libvlc_video_get_size\0"),
        video_set_callbacks: get!(b"libvlc_video_set_callbacks\0"),
        video_set_format_callbacks: get!(b"libvlc_video_set_format_callbacks\0"),
        audio_set_volume: get!(b"libvlc_audio_set_volume\0"),
        audio_get_track_description: get!(b"libvlc_audio_get_track_description\0"),
        audio_get_track: get!(b"libvlc_audio_get_track\0"),
        audio_set_track: get!(b"libvlc_audio_set_track\0"),
        video_get_spu_description: get!(b"libvlc_video_get_spu_description\0"),
        video_get_spu: get!(b"libvlc_video_get_spu\0"),
        video_set_spu: get!(b"libvlc_video_set_spu\0"),
        track_description_list_release: get!(b"libvlc_track_description_list_release\0"),
        _core: core,
        _lib: lib,
    };
    // SAFETY: a static NUL-terminated string.
    let v = unsafe { CStr::from_ptr((api.get_version)()) }
        .to_string_lossy()
        .into_owned();
    let short = v.split(' ').next().unwrap_or("").to_string();
    if !v.starts_with("3.") {
        return Err(format!(
            "This is VLC {short}. WittyMediaPlayer works with VLC 3."
        ));
    }
    Ok((api, short))
}

/// Says whether a folder holds VLC's libraries, without starting anything.
pub fn check_folder(folder: &Path) -> Result<String, String> {
    load_api(folder).map(|(_, v)| v)
}

/// How VLC is started.
#[derive(Clone, Debug, Default)]
pub struct VlcOptions {
    /// No sound at all (`--no-audio`, and the volume at 0): for tests and silent previews.
    pub muted: bool,
}

/// What to play: a file, or any bytes (a disc's extents). VLC only ever sees our reader.
pub enum VlcInput {
    File(PathBuf),
    Stream {
        io: Box<dyn ByteSource>,
        size: u64,
        container: Option<String>,
    },
}

struct Out {
    handler: Mutex<Option<Arc<dyn Fn(Event) + Send + Sync>>>,
    frame: Mutex<Option<Arc<VideoFrame>>>,
    serial: AtomicU64,
}

struct Session {
    api: Arc<Api>,
    media: AtomicPtr<c_void>,
    player: AtomicPtr<c_void>,
    reader: Mutex<Box<dyn ByteSource>>,
    size: u64,
    out: Arc<Out>,
    stopping: AtomicBool,
    frames_shown: AtomicI64,
    width: AtomicI32,
    height: AtomicI32,
    /// The visible picture inside VLC's buffer, as the event thread last asked VLC (0 = not known yet). Asked
    /// there, never from VLC's own display callback: calling into libVLC from its callbacks can deadlock it.
    visible: AtomicU64,
    has_video: AtomicBool,
    got_frame: AtomicBool,
    buffer: Mutex<Vec<u8>>,
    playing_ticks: AtomicI32,
    /// Where to go once it plays (0..1 of the stream, as f32 bits); 0 is the start.
    start_at: AtomicU32,
}

impl Session {
    fn player(&self) -> *mut c_void {
        self.player.load(Ordering::Acquire)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the handles are ours, released once, player before media.
        unsafe {
            let (p, m) = (*self.player.get_mut(), *self.media.get_mut());
            if !p.is_null() {
                (self.api.player_release)(p);
            }
            if !m.is_null() {
                (self.api.media_release)(m);
            }
        }
    }
}

unsafe extern "C" fn on_open(opaque: *mut c_void, data: *mut *mut c_void, size: *mut u64) -> c_int {
    // SAFETY: `opaque` is the Session we gave VLC, kept alive until its player is released.
    unsafe {
        let s = &*(opaque as *const Session);
        *data = opaque;
        *size = s.size;
        let _ = std::io::Seek::seek(&mut **lock(&s.reader), SeekFrom::Start(0));
    }
    0
}
unsafe extern "C" fn on_read(data: *mut c_void, buf: *mut u8, len: usize) -> isize {
    // SAFETY: as above; VLC gives a writable buffer of `len` bytes.
    unsafe {
        let s = &*(data as *const Session);
        if s.stopping.load(Ordering::Acquire) {
            return -1;
        }
        let slice = std::slice::from_raw_parts_mut(buf, len.min(1 << 24));
        match std::io::Read::read(&mut **lock(&s.reader), slice) {
            Ok(n) => n as isize,
            Err(_) => -1,
        }
    }
}
unsafe extern "C" fn on_seek(data: *mut c_void, off: u64) -> c_int {
    // SAFETY: as above.
    unsafe {
        let s = &*(data as *const Session);
        if std::io::Seek::seek(&mut **lock(&s.reader), SeekFrom::Start(off)).is_ok() {
            0
        } else {
            -1
        }
    }
}
unsafe extern "C" fn on_close(_: *mut c_void) {}

/// Pictures as RGBA, so the window draws them as it draws everything else.
unsafe extern "C" fn on_format(
    opaque: *mut *mut c_void,
    chroma: *mut c_char,
    w: *mut c_uint,
    h: *mut c_uint,
    pitches: *mut c_uint,
    lines: *mut c_uint,
) -> c_uint {
    // SAFETY: VLC passes valid out pointers (one pitch/lines entry for a packed format) and our Session via opaque.
    unsafe {
        let s = &*(*opaque as *const Session);
        std::ptr::copy_nonoverlapping(c"RGBA".as_ptr(), chroma, 4);
        s.width.store(*w as i32, Ordering::Release);
        s.height.store(*h as i32, Ordering::Release);
        *pitches = *w * 4;
        *lines = *h;
        *lock(&s.buffer) = vec![0; (*w as usize) * 4 * (*h as usize)];
        s.has_video.store(true, Ordering::Release);
    }
    1
}
unsafe extern "C" fn on_cleanup(_: *mut c_void) {}
unsafe extern "C" fn on_lock(opaque: *mut c_void, planes: *mut *mut c_void) -> *mut c_void {
    // SAFETY: the buffer is only resized in on_format, which VLC never runs while it is decoding into it.
    unsafe {
        let s = &*(opaque as *const Session);
        *planes = lock(&s.buffer).as_mut_ptr() as *mut c_void;
    }
    std::ptr::null_mut()
}
unsafe extern "C" fn on_unlock(_: *mut c_void, _: *mut c_void, _: *const *mut c_void) {}
unsafe extern "C" fn on_display(opaque: *mut c_void, _: *mut c_void) {
    // SAFETY: as above.
    let s = unsafe { &*(opaque as *const Session) };
    if s.stopping.load(Ordering::Acquire) {
        return;
    }
    // VLC's buffers can be taller than the picture in them: keep what is visible.
    let (bw, bh) = (
        s.width.load(Ordering::Acquire) as u32,
        s.height.load(Ordering::Acquire) as u32,
    );
    let seen = s.visible.load(Ordering::Acquire);
    let (vw, vh) = ((seen >> 32) as u32, seen as u32);
    let (w, h) = if vw > 0 && vh > 0 && vw <= bw && vh <= bh {
        (vw, vh)
    } else {
        (bw, bh)
    };
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    {
        let buf = lock(&s.buffer);
        let stride = bw as usize * 4;
        for y in 0..h as usize {
            pixels.extend_from_slice(&buf[y * stride..y * stride + w as usize * 4]);
        }
    }
    for px in pixels.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let serial = s.out.serial.fetch_add(1, Ordering::AcqRel) + 1;
    *lock(&s.out.frame) = Some(Arc::new(VideoFrame {
        width: w,
        height: h,
        pixels: Pixels::Rgba(pixels),
        hdr: None,
        full_range: false,
        serial,
        pts: 0.0,
        sar: (1, 1),
    }));
    s.frames_shown.fetch_add(1, Ordering::Relaxed);
    if let Some(h) = lock(&s.out.handler).clone() {
        h(Event::Frame);
    }
}

/// libVLC playing one thing at a time.
pub struct VlcPlayback {
    api: Arc<Api>,
    instance: *mut c_void,
    version: String,
    session: Mutex<Option<Arc<Session>>>,
    out: Arc<Out>,
    volume: Mutex<f64>,
    muted: bool,
    paused: AtomicBool,
    retiring: Arc<AtomicUsize>,
}

// SAFETY: the instance pointer is a libVLC instance, usable from any thread.
unsafe impl Send for VlcPlayback {}
unsafe impl Sync for VlcPlayback {}

impl VlcPlayback {
    /// Where VLC is installed on this computer, or None.
    pub fn detect_folder() -> Option<PathBuf> {
        detect_folder()
    }

    /// Loads the libraries from a folder. Says why not, in plain words, on failure.
    pub fn load(folder: &Path, options: &VlcOptions) -> Result<VlcPlayback, String> {
        let (api, version) = load_api(folder)?;
        let mut args: Vec<CString> = [
            "--intf=dummy",
            "--no-video-title-show",
            "--no-stats",
            "--no-lua",
            "--no-metadata-network-access",
            "--no-sub-autodetect-file",
            "--no-playlist-autostart",
            "--no-snapshot-preview",
            "--quiet",
        ]
        .iter()
        .map(|a| CString::new(*a).unwrap_or_default())
        .collect();
        // VLC on macOS has no such option (it picks VideoToolbox by itself) and refuses to start if given it.
        #[cfg(not(target_os = "macos"))]
        args.push(c"--avcodec-hw=any".to_owned());
        if options.muted {
            args.push(c"--no-audio".to_owned());
        }
        // VLC finds its plugins through this variable. Set once, when the viewer turns VLC on, before VLC has any thread
        // of its own to read the environment.
        if let Some(p) = [folder.join("plugins"), folder.join("..").join("plugins")]
            .into_iter()
            .find(|p| p.is_dir())
        {
            // SAFETY: see above; nothing else in this crate reads or writes the environment.
            unsafe { std::env::set_var("VLC_PLUGIN_PATH", p) };
        }
        let ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        // SAFETY: argv is a list of valid NUL-terminated strings that outlive the call.
        let instance = unsafe { (api.new)(ptrs.len() as c_int, ptrs.as_ptr()) };
        if instance.is_null() {
            return Err("VLC's libraries wouldn't start.".to_string());
        }
        Ok(VlcPlayback {
            api: Arc::new(api),
            instance,
            version,
            session: Mutex::new(None),
            out: Arc::new(Out {
                handler: Mutex::new(None),
                frame: Mutex::new(None),
                serial: AtomicU64::new(0),
            }),
            volume: Mutex::new(1.0),
            muted: options.muted,
            paused: AtomicBool::new(false),
            retiring: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// VLC's version, like "3.0.21".
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn set_event_handler(&self, handler: impl Fn(Event) + Send + Sync + 'static) {
        *lock(&self.out.handler) = Some(Arc::new(handler));
    }

    fn session(&self) -> Option<Arc<Session>> {
        lock(&self.session).clone()
    }

    /// Starts playing; problems come back at once or as [`Event::Failed`].
    pub fn open(&self, input: VlcInput, container: Option<&str>) -> Result<(), String> {
        self.open_at(input, container, 0.0)
    }

    /// Starts playing a stream at a byte place (0..1 of it): a disc's title begins at its sync point.
    pub fn open_at(
        &self,
        input: VlcInput,
        container: Option<&str>,
        start_fraction: f32,
    ) -> Result<(), String> {
        self.stop();
        *lock(&self.out.frame) = None;
        let (reader, size, demux): (Box<dyn ByteSource>, u64, String) = match input {
            VlcInput::File(path) => {
                let f = std::fs::File::open(&path)
                    .map_err(|_| "This file can't be found.".to_string())?;
                let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                (Box::new(f), size, FILE_DEMUXERS.to_string())
            }
            VlcInput::Stream {
                io,
                size,
                container: c,
            } => {
                let c = c.or_else(|| container.map(str::to_string));
                let d = match c.as_deref() {
                    Some("mpegts") => ":demux=ts",
                    _ => ":demux=ps",
                };
                (io, size, d.to_string())
            }
        };
        let session = Arc::new(Session {
            api: self.api.clone(),
            media: AtomicPtr::new(std::ptr::null_mut()),
            player: AtomicPtr::new(std::ptr::null_mut()),
            reader: Mutex::new(reader),
            size,
            out: self.out.clone(),
            stopping: AtomicBool::new(false),
            frames_shown: AtomicI64::new(0),
            width: AtomicI32::new(0),
            height: AtomicI32::new(0),
            visible: AtomicU64::new(0),
            has_video: AtomicBool::new(false),
            got_frame: AtomicBool::new(false),
            buffer: Mutex::new(Vec::new()),
            playing_ticks: AtomicI32::new(0),
            start_at: AtomicU32::new(start_fraction.to_bits()),
        });
        let opaque = Arc::as_ptr(&session) as *mut c_void;
        // SAFETY: handles are created in order and stored into the session (which is not shared yet, so the pointer
        // writes below are exclusive); the callbacks' opaque is the session itself, which outlives the player because
        // Session::drop releases the player first.
        unsafe {
            let media = (self.api.media_new_callbacks)(
                self.instance,
                on_open,
                on_read,
                on_seek,
                on_close,
                opaque,
            );
            if media.is_null() {
                return Err("VLC's libraries couldn't open this.".to_string());
            }
            let demux = CString::new(demux).unwrap_or_default();
            (self.api.media_add_option)(media, demux.as_ptr());
            let player = (self.api.player_new_from_media)(media);
            session.media.store(media, Ordering::Release);
            session.player.store(player, Ordering::Release);
            if player.is_null() {
                return Err("VLC's libraries couldn't open this.".to_string());
            }
            (self.api.video_set_callbacks)(player, on_lock, on_unlock, on_display, opaque);
            (self.api.video_set_format_callbacks)(player, on_format, on_cleanup);
            let vol = if self.muted { 0.0 } else { *lock(&self.volume) };
            (self.api.audio_set_volume)(player, (vol * 100.0) as c_int);
            (self.api.player_play)(player);
        }
        *lock(&self.session) = Some(session.clone());
        let paused = self.paused.load(Ordering::Acquire);
        let out = self.out.clone();
        let api = self.api.clone();
        std::thread::Builder::new()
            .name("wmp-vlc-poll".into())
            .spawn(move || poll(api, session, out, paused))
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Stops; the libraries' own stop runs on a thread of its own so a stuck source can't hold up the window.
    pub fn stop(&self) {
        let Some(s) = lock(&self.session).take() else {
            return;
        };
        s.stopping.store(true, Ordering::Release);
        self.retiring.fetch_add(1, Ordering::AcqRel);
        let count = self.retiring.clone();
        std::thread::spawn(move || {
            let p = s.player();
            if !p.is_null() {
                // SAFETY: the player handle is live until the session drops at the end of this thread.
                unsafe { (s.api.player_stop)(p) };
            }
            drop(s);
            count.fetch_sub(1, Ordering::AcqRel);
        });
    }

    pub fn has_media(&self) -> bool {
        self.session().is_some()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        if let Some(s) = self.session() {
            // SAFETY: live player handle.
            unsafe { (self.api.player_set_pause)(s.player(), paused as c_int) };
        }
    }

    pub fn seek(&self, sec: f64) {
        if let Some(s) = self.session() {
            // SAFETY: live player handle.
            unsafe { (self.api.player_set_time)(s.player(), (sec.max(0.0) * 1000.0) as i64) };
        }
    }

    /// Goes to a byte place (0..1 of the stream): how a disc's stream is sought, by where the engine says the time is.
    pub fn seek_fraction(&self, fraction: f32) {
        if let Some(s) = self.session() {
            // SAFETY: live player handle.
            unsafe { (self.api.player_set_position)(s.player(), fraction.clamp(0.0, 1.0)) };
        }
    }

    /// Plays the same stream again from its start, also after it ended.
    pub fn restart(&self) {
        if let Some(s) = self.session() {
            // SAFETY: live player handle; play on a finished player starts the media again (its reader is rewound by
            // the open callback).
            unsafe {
                (self.api.player_play)(s.player());
                (self.api.player_set_position)(s.player(), 0.0);
            }
        }
    }

    pub fn set_volume(&self, v: f64) {
        *lock(&self.volume) = v;
        if let (Some(s), false) = (self.session(), self.muted) {
            // SAFETY: live player handle.
            unsafe { (self.api.audio_set_volume)(s.player(), (v * 100.0) as c_int) };
        }
    }

    pub fn set_audio_track(&self, id: i32) {
        if let Some(s) = self.session() {
            // SAFETY: live player handle.
            unsafe { (self.api.audio_set_track)(s.player(), id) };
        }
    }

    pub fn set_subtitle_track(&self, id: i32) {
        if let Some(s) = self.session() {
            // SAFETY: live player handle.
            unsafe { (self.api.video_set_spu)(s.player(), id) };
        }
    }

    pub fn position(&self) -> f64 {
        // SAFETY: live player handle.
        self.session().map_or(0.0, |s| {
            (unsafe { (self.api.player_get_time)(s.player()) } as f64 / 1000.0).max(0.0)
        })
    }

    /// A byte place in a disc stream as a time on its timeline.
    pub fn position_on(&self, segments: &[Segment]) -> f64 {
        // SAFETY: live player handle.
        self.session().map_or(0.0, |s| {
            time_at(
                segments,
                f64::from(unsafe { (self.api.player_get_position)(s.player()) }),
            )
        })
    }

    pub fn duration(&self) -> f64 {
        // SAFETY: live player handle.
        self.session().map_or(0.0, |s| {
            (unsafe { (self.api.player_get_length)(s.player()) } as f64 / 1000.0).max(0.0)
        })
    }

    pub fn is_audio_only(&self) -> bool {
        self.session().is_some_and(|s| {
            s.playing_ticks.load(Ordering::Relaxed) > 15 && !s.has_video.load(Ordering::Acquire)
        })
    }

    fn describe(&self, list: *mut TrackDesc) -> Vec<TrackInfo> {
        let mut out = Vec::new();
        let mut d = list;
        // SAFETY: the list is VLC's linked list of descriptions, valid until released below.
        unsafe {
            while !d.is_null() {
                if (*d).id >= 0 {
                    // VLC's own "disable" entry (id -1) is left out: the window has an Off of its own.
                    let title = if (*d).name.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr((*d).name).to_string_lossy().into_owned()
                    };
                    out.push(TrackInfo {
                        index: (*d).id,
                        title,
                        ..Default::default()
                    });
                }
                d = (*d).next;
            }
            if !list.is_null() {
                (self.api.track_description_list_release)(list);
            }
        }
        out
    }

    pub fn audio_tracks(&self) -> Vec<TrackInfo> {
        // SAFETY: live player handle.
        self.session()
            .map(|s| self.describe(unsafe { (self.api.audio_get_track_description)(s.player()) }))
            .unwrap_or_default()
    }

    pub fn subtitle_tracks(&self) -> Vec<TrackInfo> {
        // SAFETY: live player handle.
        self.session()
            .map(|s| self.describe(unsafe { (self.api.video_get_spu_description)(s.player()) }))
            .unwrap_or_default()
    }

    pub fn current_audio_track(&self) -> i32 {
        // SAFETY: live player handle.
        self.session()
            .map_or(-1, |s| unsafe { (self.api.audio_get_track)(s.player()) })
    }

    pub fn current_subtitle_track(&self) -> i32 {
        // SAFETY: live player handle.
        self.session()
            .map_or(-1, |s| unsafe { (self.api.video_get_spu)(s.player()) })
    }

    pub fn stats(&self) -> PlayerStats {
        let mut out = PlayerStats::default();
        if let Some(s) = self.session() {
            out.frames_shown = s.frames_shown.load(Ordering::Relaxed);
            out.frames_decoded = out.frames_shown;
            out.width = s.width.load(Ordering::Acquire) as u32;
            out.height = s.height.load(Ordering::Acquire) as u32;
            out.video_codec = format!("VLC {}", self.version);
        }
        out
    }

    /// The newest picture, RGBA.
    pub fn latest_frame(&self) -> Option<Arc<VideoFrame>> {
        lock(&self.out.frame).clone()
    }
}

impl Drop for VlcPlayback {
    fn drop(&mut self) {
        self.stop();
        // A source that won't answer gets a moment, not forever: then the libraries stay as they are until the
        // program ends.
        for _ in 0..300 {
            if self.retiring.load(Ordering::Acquire) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if self.retiring.load(Ordering::Acquire) == 0 {
            // SAFETY: no session is left using the instance.
            unsafe { (self.api.release)(self.instance) };
        }
    }
}

fn poll(api: Arc<Api>, s: Arc<Session>, out: Arc<Out>, start_paused: bool) {
    let emit = |e: Event| {
        if let Some(h) = lock(&out.handler).clone() {
            h(e);
        }
    };
    let (mut sent_opened, mut sent_ended, mut first_frame) = (false, false, false);
    if start_paused {
        // SAFETY: live player handle (the session is held by this thread).
        unsafe { (api.player_set_pause)(s.player(), 1) };
    }
    while !s.stopping.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: as above.
        let state = unsafe { (api.player_get_state)(s.player()) };
        let (mut vw, mut vh): (c_uint, c_uint) = (0, 0);
        // SAFETY: a live player handle and two valid out pointers; this thread is ours, not one of VLC's callbacks.
        if unsafe { (api.video_get_size)(s.player(), 0, &mut vw, &mut vh) } == 0 && vw > 0 && vh > 0
        {
            s.visible
                .store(((vw as u64) << 32) | vh as u64, Ordering::Release);
        }
        if state == STATE_PLAYING || state == STATE_PAUSED {
            s.playing_ticks.fetch_add(1, Ordering::Relaxed);
            if !sent_opened {
                sent_opened = true;
                emit(Event::Opened);
                emit(Event::TracksChanged);
                let start = f32::from_bits(s.start_at.load(Ordering::Acquire));
                if start > 0.0 {
                    // SAFETY: as above.
                    unsafe { (api.player_set_position)(s.player(), start) };
                }
            }
        }
        if !first_frame && s.frames_shown.load(Ordering::Relaxed) > 0 {
            first_frame = true;
            s.got_frame.store(true, Ordering::Release);
            emit(Event::FirstFrame);
        }
        if state == STATE_ENDED && !sent_ended {
            sent_ended = true;
            emit(Event::Ended);
        } else if state == STATE_ERROR && !sent_ended {
            sent_ended = true;
            emit(Event::Failed(
                "VLC's libraries couldn't play this.".to_string(),
            ));
        }
        if sent_ended {
            // Keep watching only for a seek back from the end.
            if state != STATE_ENDED {
                sent_ended = false;
            }
        }
    }
}

#[cfg(test)]
mod names {
    use super::*;

    // Was: VLC could only be found through the development packages' unversioned names.
    #[test]
    fn a_runtime_only_install_is_found_by_its_versioned_names() {
        let dir = tempfile::tempdir().unwrap();
        assert!(in_folder(dir.path(), LIB_NAMES).is_none());
        // Only the last name is unversioned; a stock install has the first.
        std::fs::write(dir.path().join(LIB_NAMES[0]), b"").unwrap();
        std::fs::write(dir.path().join(CORE_NAMES[0]), b"").unwrap();
        assert_eq!(
            in_folder(dir.path(), LIB_NAMES),
            Some(dir.path().join(LIB_NAMES[0]))
        );
        assert_eq!(
            in_folder(dir.path(), CORE_NAMES),
            Some(dir.path().join(CORE_NAMES[0]))
        );
        // With both present, the installed runtime's name wins.
        if let Some(dev) = LIB_NAMES.last().filter(|n| **n != LIB_NAMES[0]) {
            std::fs::write(dir.path().join(dev), b"").unwrap();
            assert_eq!(
                in_folder(dir.path(), LIB_NAMES),
                Some(dir.path().join(LIB_NAMES[0]))
            );
        }
    }
}
