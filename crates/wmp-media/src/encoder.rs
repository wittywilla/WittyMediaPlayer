//! Turns CD audio into a music file: the formats and qualities on offer, and one encoder writing one file, tags and
//! cover included. Nothing here knows about discs. (Was: src/cd/audioencoder.cpp)
//!
//! This is FFmpeg's C interface used directly (the safe wrapper has no way to set an encoder's quality scale or to
//! ask which sample formats it takes), so every `unsafe` block here is about FFmpeg's own contracts, noted beside it.
#![allow(unsafe_code)]

use ffmpeg_next::ffi::*;
use std::ffi::{CStr, CString, c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use wmp_core::say;
use wmp_core::words::tr;

const IN_RATE: i32 = 44100;
const BYTES_PER_FRAME: usize = 4;
/// An encoder that takes any size still gets steady pieces.
const PCM_CHUNK: i32 = 1152;

/// One quality setting of a format.
#[derive(Clone, Debug, PartialEq)]
pub struct RipQuality {
    pub id: &'static str,
    pub label: &'static str,
    /// Bits per second, for a set rate.
    pub bitrate: i64,
    /// The encoder's own quality scale, when it isn't a set rate.
    pub vbr: i32,
    pub compression: i32,
}

/// A file format the player can write.
#[derive(Clone, Debug, PartialEq)]
pub struct RipFormat {
    pub id: &'static str,
    pub name: &'static str,
    pub extension: &'static str,
    pub muxer: &'static str,
    /// FFmpeg encoder names to try, best first.
    pub codecs: &'static [&'static str],
    pub lossless: bool,
    pub qualities: Vec<RipQuality>,
    pub default_quality: usize,
}

fn q(
    id: &'static str,
    label: &'static str,
    bitrate: i64,
    vbr: i32,
    compression: i32,
) -> RipQuality {
    RipQuality {
        id,
        label,
        bitrate,
        vbr,
        compression,
    }
}

/// Every format on offer, in menu order.
pub fn rip_formats() -> &'static [RipFormat] {
    use std::sync::OnceLock;
    static FORMATS: OnceLock<Vec<RipFormat>> = OnceLock::new();
    FORMATS.get_or_init(|| {
        vec![
            RipFormat {
                id: "flac",
                name: "FLAC (lossless)",
                extension: "flac",
                muxer: "flac",
                codecs: &["flac"],
                lossless: true,
                qualities: vec![
                    q("5", tr("Balanced"), 0, -1, 5),
                    q("8", tr("Smallest files, slower"), 0, -1, 8),
                    q("0", tr("Fastest, bigger files"), 0, -1, 0),
                ],
                default_quality: 0,
            },
            RipFormat {
                id: "alac",
                name: "ALAC (lossless, in .m4a)",
                extension: "m4a",
                muxer: "ipod",
                codecs: &["alac"],
                lossless: true,
                qualities: vec![q("", tr("Lossless"), 0, -1, -1)],
                default_quality: 0,
            },
            RipFormat {
                id: "wav",
                name: "WAV (uncompressed)",
                extension: "wav",
                muxer: "wav",
                codecs: &["pcm_s16le"],
                lossless: true,
                qualities: vec![q("", tr("Exactly as on the disc"), 0, -1, -1)],
                default_quality: 0,
            },
            RipFormat {
                id: "mp3",
                name: "MP3",
                extension: "mp3",
                muxer: "mp3",
                codecs: &["libmp3lame"],
                lossless: false,
                qualities: vec![
                    q("320", "320 kbit/s", 320_000, -1, -1),
                    q("256", "256 kbit/s", 256_000, -1, -1),
                    q("192", "192 kbit/s", 192_000, -1, -1),
                    q("128", "128 kbit/s", 128_000, -1, -1),
                    q("v0", tr("Variable, about 245 kbit/s"), 0, 0, -1),
                    q("v2", tr("Variable, about 190 kbit/s"), 0, 2, -1),
                ],
                default_quality: 0,
            },
            RipFormat {
                id: "aac",
                name: "AAC (in .m4a)",
                extension: "m4a",
                muxer: "ipod",
                codecs: &["aac"],
                lossless: false,
                qualities: vec![
                    q("256", "256 kbit/s", 256_000, -1, -1),
                    q("192", "192 kbit/s", 192_000, -1, -1),
                    q("128", "128 kbit/s", 128_000, -1, -1),
                ],
                default_quality: 0,
            },
            RipFormat {
                id: "opus",
                name: tr("Opus"),
                extension: "opus",
                muxer: "ogg",
                codecs: &["libopus", "opus"],
                lossless: false,
                qualities: vec![
                    q("192", "192 kbit/s", 192_000, -1, -1),
                    q("128", "128 kbit/s", 128_000, -1, -1),
                    q("96", "96 kbit/s", 96_000, -1, -1),
                ],
                default_quality: 1,
            },
            RipFormat {
                id: "vorbis",
                name: tr("Ogg Vorbis"),
                extension: "ogg",
                muxer: "ogg",
                codecs: &["libvorbis", "vorbis"],
                lossless: false,
                qualities: vec![
                    q("q8", tr("Quality 8, about 256 kbit/s"), 0, 8, -1),
                    q("q6", tr("Quality 6, about 192 kbit/s"), 0, 6, -1),
                    q("q4", tr("Quality 4, about 128 kbit/s"), 0, 4, -1),
                ],
                default_quality: 1,
            },
        ]
    })
}

/// The format with this id.
pub fn rip_format(id: &str) -> Option<&'static RipFormat> {
    rip_formats().iter().find(|f| f.id == id)
}

/// The tags written into a file.
#[derive(Clone, Debug, Default)]
pub struct TrackTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub date: String,
    pub isrc: String,
    pub track: u32,
    pub track_total: u32,
    pub disc: u32,
    pub disc_total: u32,
    /// A JPEG or PNG.
    pub cover: Vec<u8>,
}

/// Whether this FFmpeg has an encoder for the format (a build may lack libmp3lame, libopus or libvorbis).
pub fn encoder_available(format_id: &str) -> bool {
    crate::init();
    rip_format(format_id).is_some_and(|f| f.codecs.iter().any(|c| find_encoder(c).is_some()))
}

fn find_encoder(name: &str) -> Option<*const AVCodec> {
    let c = CString::new(name).ok()?;
    // SAFETY: a valid NUL-terminated name; the result is a static codec or null.
    let p = unsafe { avcodec_find_encoder_by_name(c.as_ptr()) };
    (!p.is_null()).then_some(p)
}

fn ff_error(code: c_int) -> String {
    let mut buf = [0 as std::ffi::c_char; AV_ERROR_MAX_STRING_SIZE];
    // SAFETY: buf is as long as av_strerror is told, and is NUL-terminated by it.
    unsafe {
        av_strerror(code, buf.as_mut_ptr(), buf.len());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

fn set_tag(d: *mut *mut AVDictionary, key: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) {
        // SAFETY: d points at a live dictionary pointer; the strings are copied.
        unsafe { av_dict_set(d, k.as_ptr(), v.as_ptr(), 0) };
    }
}

/// Width, height and whether it is a PNG, for the pictures worth embedding (PNG and JPEG).
fn image_info(data: &[u8]) -> Option<(u32, u32, bool)> {
    if data.len() > 24 && data.starts_with(b"\x89PNG") {
        let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
        return Some((w, h, true));
    }
    if data.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if marker == 0xff {
                i += 1;
                continue;
            }
            let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
            if (0xc0..=0xcf).contains(&marker) && marker != 0xc4 && marker != 0xc8 && marker != 0xcc
            {
                let h = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
                let w = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
                return Some((w, h, false));
            }
            i += 2 + len.max(2);
        }
    }
    None
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The picture block Ogg files carry their cover in, as a tag.
fn ogg_picture_block(cover: &[u8], w: u32, h: u32, png: bool) -> String {
    let mime: &[u8] = if png { b"image/png" } else { b"image/jpeg" };
    let mut b = Vec::new();
    let mut put = |v: u32| b.extend_from_slice(&v.to_be_bytes());
    put(3); // the front cover
    put(mime.len() as u32);
    b.extend_from_slice(mime);
    let mut put = |v: u32| b.extend_from_slice(&v.to_be_bytes());
    put(0); // no description
    put(w);
    put(h);
    put(24);
    put(0);
    put(cover.len() as u32);
    b.extend_from_slice(cover);
    base64(&b)
}

struct State {
    fmt: *mut AVFormatContext,
    ctx: *mut AVCodecContext,
    stream: *mut AVStream,
    swr: *mut SwrContext,
    fifo: *mut AVAudioFifo,
    frame: *mut AVFrame,
    pkt: *mut AVPacket,
    frame_size: i32,
    pts: i64,
    cover: Vec<u8>,
    cover_stream: *mut AVStream,
    header_written: bool,
    /// Frames of the track taken in, and how many of the encoder's own came of them.
    taken: i64,
    converted: i64,
    /// The encoder's frames that belong to the audio before the track, still to be dropped.
    skip: i64,
    packets: u64,
    /// The file, for a format whose gapless tag is added once it is closed.
    tag_after: Option<PathBuf>,
}

impl State {
    fn empty() -> State {
        State {
            fmt: ptr::null_mut(),
            ctx: ptr::null_mut(),
            stream: ptr::null_mut(),
            swr: ptr::null_mut(),
            fifo: ptr::null_mut(),
            frame: ptr::null_mut(),
            pkt: ptr::null_mut(),
            frame_size: 0,
            pts: 0,
            cover: Vec::new(),
            cover_stream: ptr::null_mut(),
            header_written: false,
            taken: 0,
            converted: 0,
            skip: 0,
            packets: 0,
            tag_after: None,
        }
    }

    /// How many of the encoder's frames this many of the disc's come to. A sector is a whole number of either.
    fn frames_out(&self, frames: i64) -> i64 {
        // SAFETY: ctx is live for as long as the State is.
        let rate = i64::from(unsafe { (*self.ctx).sample_rate });
        frames * rate / i64::from(IN_RATE)
    }

    fn converts(&self) -> bool {
        self.frames_out(i64::from(IN_RATE)) != i64::from(IN_RATE)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: every pointer is either null or exclusively owned by this State; each free function nulls its pointer.
        unsafe {
            if !self.fmt.is_null() {
                if !(*self.fmt).pb.is_null() {
                    avio_closep(&mut (*self.fmt).pb);
                }
                avformat_free_context(self.fmt);
            }
            avcodec_free_context(&mut self.ctx);
            swr_free(&mut self.swr);
            if !self.fifo.is_null() {
                av_audio_fifo_free(self.fifo);
            }
            av_frame_free(&mut self.frame);
            av_packet_free(&mut self.pkt);
        }
    }
}

// SAFETY: the pointers are owned by the State alone and FFmpeg objects may be used from any one thread at a time.
unsafe impl Send for State {}

/// One encoder writing one file at a time. It can be opened again for the next track: every file starts at zero.
#[derive(Default)]
pub struct AudioEncoder {
    st: Option<State>,
    error: String,
}

impl AudioEncoder {
    pub fn new() -> Self {
        crate::init();
        Self::default()
    }

    /// What went wrong, in plain words, after a call returned an error.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Gives up, closing what's open. The caller removes the partial file.
    pub fn close(&mut self) {
        self.st = None;
    }

    fn fail<T>(&mut self, message: &str, code: c_int) -> Result<T, String> {
        self.error = if code != 0 {
            format!("{message} ({})", ff_error(code))
        } else {
            message.to_string()
        };
        Err(self.error.clone())
    }

    /// Writes to `path`, which should not exist yet. Says why not on failure.
    pub fn open(
        &mut self,
        path: &std::path::Path,
        format_id: &str,
        quality_id: &str,
        tags: &TrackTags,
    ) -> Result<(), String> {
        self.close();
        self.error.clear();
        match self.open_inner(path, format_id, quality_id, tags) {
            Ok(st) => {
                self.st = Some(st);
                Ok(())
            }
            Err(e) => {
                self.st = None;
                Err(e)
            }
        }
    }

    fn open_inner(
        &mut self,
        path: &std::path::Path,
        format_id: &str,
        quality_id: &str,
        tags: &TrackTags,
    ) -> Result<State, String> {
        let Some(f) = rip_format(format_id) else {
            return self.fail(tr("This player doesn't write that format."), 0);
        };
        let Some(codec) = f.codecs.iter().find_map(|c| find_encoder(c)) else {
            return self.fail(
                &say!(
                    "This copy of the player has no {name} encoder.",
                    name = f.name
                ),
                0,
            );
        };
        let mut st = State::empty();
        st.tag_after = (f.id == "aac").then(|| path.to_path_buf());
        // SAFETY: the whole block follows FFmpeg's documented encode-setup order; every pointer stays owned by `st`,
        // whose Drop frees it on every early return.
        unsafe {
            st.ctx = avcodec_alloc_context3(codec);
            st.pkt = av_packet_alloc();
            st.frame = av_frame_alloc();
            if st.ctx.is_null() || st.pkt.is_null() || st.frame.is_null() {
                return self.fail(tr("Not enough memory."), 0);
            }
            if (*codec).capabilities & AV_CODEC_CAP_EXPERIMENTAL as c_int != 0 {
                (*st.ctx).strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL;
            }
            // What the encoder takes, nearest to what the disc has.
            let mut fmts: *const c_void = ptr::null();
            let mut count: c_int = 0;
            avcodec_get_supported_config(
                ptr::null(),
                codec,
                AVCodecConfig::AV_CODEC_CONFIG_SAMPLE_FORMAT,
                0,
                &mut fmts,
                &mut count,
            );
            let fmts = fmts as *const AVSampleFormat;
            let mut chosen = AVSampleFormat::AV_SAMPLE_FMT_NONE;
            for want in [
                AVSampleFormat::AV_SAMPLE_FMT_S16,
                AVSampleFormat::AV_SAMPLE_FMT_S16P,
                AVSampleFormat::AV_SAMPLE_FMT_FLTP,
                AVSampleFormat::AV_SAMPLE_FMT_FLT,
                AVSampleFormat::AV_SAMPLE_FMT_S32P,
                AVSampleFormat::AV_SAMPLE_FMT_S32,
            ] {
                for i in 0..count.max(0) as usize {
                    if !fmts.is_null() && *fmts.add(i) == want {
                        chosen = want;
                    }
                }
                if chosen != AVSampleFormat::AV_SAMPLE_FMT_NONE {
                    break;
                }
            }
            if chosen == AVSampleFormat::AV_SAMPLE_FMT_NONE {
                return self.fail(
                    &say!("The {name} encoder can't take this audio.", name = f.name),
                    0,
                );
            }
            let mut rates: *const c_void = ptr::null();
            let mut rate_count: c_int = 0;
            avcodec_get_supported_config(
                ptr::null(),
                codec,
                AVCodecConfig::AV_CODEC_CONFIG_SAMPLE_RATE,
                0,
                &mut rates,
                &mut rate_count,
            );
            let rates = rates as *const c_int;
            let mut rate = if rate_count > 0 { 0 } else { IN_RATE };
            for i in 0..rate_count.max(0) as usize {
                let r = *rates.add(i);
                if r == IN_RATE {
                    rate = IN_RATE;
                    break;
                }
                rate = rate.max(r);
            }
            (*st.ctx).sample_fmt = chosen;
            (*st.ctx).sample_rate = rate;
            (*st.ctx).time_base = AVRational { num: 1, den: rate };
            av_channel_layout_default(&mut (*st.ctx).ch_layout, 2);
            let quality = f
                .qualities
                .iter()
                .find(|q| q.id == quality_id)
                .unwrap_or(&f.qualities[f.default_quality]);
            if quality.bitrate > 0 {
                (*st.ctx).bit_rate = quality.bitrate;
            }
            if quality.compression >= 0 {
                (*st.ctx).compression_level = quality.compression;
            }
            if quality.vbr >= 0 {
                (*st.ctx).flags |= AV_CODEC_FLAG_QSCALE as c_int;
                (*st.ctx).global_quality = quality.vbr * FF_QP2LAMBDA as c_int;
            }

            let Some(utf8) = path.to_str().and_then(|s| CString::new(s).ok()) else {
                return self.fail(tr("Couldn't set up the file."), 0);
            };
            let muxer = CString::new(f.muxer).unwrap_or_default();
            let rc = avformat_alloc_output_context2(
                &mut st.fmt,
                ptr::null(),
                muxer.as_ptr(),
                utf8.as_ptr(),
            );
            if rc < 0 || st.fmt.is_null() {
                return self.fail(tr("Couldn't set up the file."), rc);
            }
            if (*(*st.fmt).oformat).flags & AVFMT_GLOBALHEADER as c_int != 0 {
                (*st.ctx).flags |= AV_CODEC_FLAG_GLOBAL_HEADER as c_int;
            }
            let rc = avcodec_open2(st.ctx, codec, ptr::null_mut());
            if rc < 0 {
                return self.fail(
                    &say!("The {name} encoder wouldn't start.", name = f.name),
                    rc,
                );
            }
            st.stream = avformat_new_stream(st.fmt, ptr::null());
            if st.stream.is_null() {
                return self.fail(tr("Couldn't set up the file."), 0);
            }
            (*st.stream).time_base = (*st.ctx).time_base;
            avcodec_parameters_from_context((*st.stream).codecpar, st.ctx);

            let d: *mut *mut AVDictionary = &mut (*st.fmt).metadata;
            set_tag(d, "title", &tags.title);
            set_tag(d, "artist", &tags.artist);
            set_tag(d, "album", &tags.album);
            set_tag(d, "album_artist", &tags.album_artist);
            set_tag(d, "date", &tags.date);
            set_tag(d, "ISRC", &tags.isrc);
            if tags.track > 0 {
                let v = if tags.track_total > 0 {
                    format!("{}/{}", tags.track, tags.track_total)
                } else {
                    tags.track.to_string()
                };
                set_tag(d, "track", &v);
            }
            if tags.disc > 0 {
                let v = if tags.disc_total > 0 {
                    format!("{}/{}", tags.disc, tags.disc_total)
                } else {
                    tags.disc.to_string()
                };
                set_tag(d, "disc", &v);
            }
            if !tags.cover.is_empty() && f.id != "wav" {
                // A bad picture is no reason to lose the music.
                if let Some((w, h, png)) = image_info(&tags.cover) {
                    if f.muxer == "ogg" {
                        let block = ogg_picture_block(&tags.cover, w, h, png);
                        set_tag(&mut (*st.stream).metadata, "METADATA_BLOCK_PICTURE", &block);
                    } else {
                        let cs = avformat_new_stream(st.fmt, ptr::null());
                        if cs.is_null() {
                            return self.fail(tr("Couldn't add the cover."), 0);
                        }
                        (*cs).disposition = AV_DISPOSITION_ATTACHED_PIC as c_int;
                        (*cs).time_base = AVRational { num: 1, den: 90000 };
                        (*(*cs).codecpar).codec_type = AVMediaType::AVMEDIA_TYPE_VIDEO;
                        (*(*cs).codecpar).codec_id = if png {
                            AVCodecID::AV_CODEC_ID_PNG
                        } else {
                            AVCodecID::AV_CODEC_ID_MJPEG
                        };
                        (*(*cs).codecpar).width = w as c_int;
                        (*(*cs).codecpar).height = h as c_int;
                        st.cover_stream = cs;
                        st.cover = tags.cover.clone();
                    }
                }
            }

            let rc = swr_alloc_set_opts2(
                &mut st.swr,
                &(*st.ctx).ch_layout,
                (*st.ctx).sample_fmt,
                (*st.ctx).sample_rate,
                &(*st.ctx).ch_layout,
                AVSampleFormat::AV_SAMPLE_FMT_S16,
                IN_RATE,
                0,
                ptr::null_mut(),
            );
            if rc < 0 || st.swr.is_null() || swr_init(st.swr) < 0 {
                return self.fail(tr("Couldn't convert the audio for this format."), 0);
            }
            st.frame_size = if (*st.ctx).frame_size > 0 {
                (*st.ctx).frame_size
            } else {
                PCM_CHUNK
            };
            st.fifo = av_audio_fifo_alloc((*st.ctx).sample_fmt, 2, st.frame_size * 4);
            if st.fifo.is_null() {
                return self.fail(tr("Not enough memory."), 0);
            }
            let rc = avio_open(&mut (*st.fmt).pb, utf8.as_ptr(), AVIO_FLAG_WRITE as c_int);
            if rc < 0 {
                return self.fail(tr("Couldn't write this file."), rc);
            }
            let rc = avformat_write_header(st.fmt, ptr::null_mut());
            if rc < 0 {
                return self.fail(tr("Couldn't start writing this file."), rc);
            }
            st.header_written = true;
            if !st.cover_stream.is_null() {
                let pic = av_packet_alloc();
                av_new_packet(pic, st.cover.len() as c_int);
                ptr::copy_nonoverlapping(st.cover.as_ptr(), (*pic).data, st.cover.len());
                (*pic).stream_index = (*st.cover_stream).index;
                (*pic).flags |= AV_PKT_FLAG_KEY as c_int;
                let rc = av_interleaved_write_frame(st.fmt, pic);
                let mut pic = pic;
                av_packet_free(&mut pic);
                if rc < 0 {
                    return self.fail(tr("Couldn't write the cover."), rc);
                }
            }
        }
        Ok(st)
    }

    /// What the disc holds just before this track, given before any of the track itself. A format with another sample
    /// rate is converted on from there, so the copy joins the one before it without a seam; the rest don't need it.
    pub fn lead_in(&mut self, pcm: &[u8]) -> Result<(), String> {
        let Some(mut st) = self.st.take() else {
            return self.fail(tr("Nothing is open."), 0);
        };
        let mut r = Ok(());
        if st.converts() {
            st.skip = st.frames_out((pcm.len() / BYTES_PER_FRAME) as i64);
            r = self.convert(&mut st, Some(pcm), i64::MAX);
        }
        self.st = Some(st);
        r
    }

    /// 16-bit stereo at 44.1 kHz, any amount at a time.
    pub fn write(&mut self, pcm: &[u8]) -> Result<(), String> {
        let Some(mut st) = self.st.take() else {
            return self.fail(tr("Nothing is open."), 0);
        };
        st.taken += (pcm.len() / BYTES_PER_FRAME) as i64;
        let r = self
            .convert(&mut st, Some(pcm), i64::MAX)
            .and_then(|()| self.drain(&mut st, false));
        self.st = Some(st);
        r
    }

    /// Converts the disc's audio, or with `None` what the converter still holds, and keeps at most `most` frames of
    /// it for the encoder.
    fn convert(&mut self, st: &mut State, pcm: Option<&[u8]>, most: i64) -> Result<(), String> {
        let in_frames = pcm.map_or(0, |p| p.len() / BYTES_PER_FRAME) as c_int;
        if pcm.is_some() && in_frames == 0 {
            return Ok(());
        }
        // SAFETY: `out` is allocated for `room` samples of the encoder's format and freed below; swr_convert reads
        // exactly `in_frames` frames from `pcm`, which holds at least that many.
        unsafe {
            let room = swr_get_out_samples(st.swr, in_frames);
            if room <= 0 {
                return Ok(());
            }
            let mut out: *mut *mut u8 = ptr::null_mut();
            let rc = av_samples_alloc_array_and_samples(
                &mut out,
                ptr::null_mut(),
                2,
                room,
                (*st.ctx).sample_fmt,
                0,
            );
            if rc < 0 {
                return self.fail(tr("Not enough memory."), 0);
            }
            let input = pcm.map_or(ptr::null(), <[u8]>::as_ptr);
            let from: *const *const u8 = if pcm.is_some() { &input } else { ptr::null() };
            let got = swr_convert(st.swr, out, room, from, in_frames);
            let mut ok = got >= 0;
            // What comes of the audio before the track is taken out of the front again.
            let keep = i64::from(got).min(most.saturating_add(st.skip)) as c_int;
            if ok && keep > 0 {
                ok = av_audio_fifo_write(st.fifo, out as *mut *mut c_void, keep) == keep;
                let drop = st.skip.min(i64::from(keep)) as c_int;
                if ok && drop > 0 {
                    ok = av_audio_fifo_drain(st.fifo, drop) >= 0;
                    st.skip -= i64::from(drop);
                }
                st.converted += i64::from(keep - drop);
            }
            av_freep(out as *mut c_void);
            av_freep(&mut out as *mut _ as *mut c_void);
            if !ok {
                return self.fail(tr("The audio couldn't be converted."), 0);
            }
        }
        Ok(())
    }

    fn encode_frame(&mut self, st: &mut State, frame: *mut AVFrame) -> Result<(), String> {
        // SAFETY: ctx, pkt, fmt and stream are live for as long as the State is.
        unsafe {
            let rc = avcodec_send_frame(st.ctx, frame);
            if rc < 0 {
                return self.fail(tr("The encoder stopped."), rc);
            }
            loop {
                let rc = avcodec_receive_packet(st.ctx, st.pkt);
                if rc == AVERROR(EAGAIN as c_int) || rc == AVERROR_EOF {
                    return Ok(());
                }
                if rc < 0 {
                    return self.fail(tr("The encoder stopped."), rc);
                }
                av_packet_rescale_ts(st.pkt, (*st.ctx).time_base, (*st.stream).time_base);
                (*st.pkt).stream_index = (*st.stream).index;
                st.packets += 1;
                let rc = av_interleaved_write_frame(st.fmt, st.pkt);
                if rc < 0 {
                    return self.fail(tr("Couldn't write the file. Is the disk full?"), rc);
                }
            }
        }
    }

    fn drain(&mut self, st: &mut State, flush: bool) -> Result<(), String> {
        // SAFETY: the frame buffer is allocated for `n` samples before the fifo reads exactly `n` into it.
        unsafe {
            while av_audio_fifo_size(st.fifo) >= if flush { 1 } else { st.frame_size } {
                let n = st.frame_size.min(av_audio_fifo_size(st.fifo));
                av_frame_unref(st.frame);
                (*st.frame).nb_samples = n;
                (*st.frame).format = (*st.ctx).sample_fmt as c_int;
                (*st.frame).sample_rate = (*st.ctx).sample_rate;
                av_channel_layout_copy(&mut (*st.frame).ch_layout, &(*st.ctx).ch_layout);
                if av_frame_get_buffer(st.frame, 0) < 0 {
                    return self.fail(tr("Not enough memory."), 0);
                }
                if av_audio_fifo_read(
                    st.fifo,
                    (*st.frame).data.as_mut_ptr() as *mut *mut c_void,
                    n,
                ) != n
                {
                    return self.fail(tr("The audio couldn't be converted."), 0);
                }
                (*st.frame).pts = st.pts;
                st.pts += n as i64;
                let f = st.frame;
                self.encode_frame(st, f)?;
            }
        }
        Ok(())
    }

    /// Ends the file properly. It isn't complete until this returns Ok.
    pub fn finish(&mut self) -> Result<(), String> {
        self.finish_before(&[])
    }

    /// Ends the file properly, `next` being what the disc holds just after this track: see [`Self::lead_in`].
    pub fn finish_before(&mut self, next: &[u8]) -> Result<(), String> {
        let Some(mut st) = self.st.take() else {
            return self.fail(tr("Nothing is open."), 0);
        };
        if !st.header_written {
            return self.fail(tr("Nothing is open."), 0);
        }
        // The copy is exactly as long as the track: what comes of the audio after it stays out.
        let left = |st: &State| (st.frames_out(st.taken) - st.converted).max(0);
        if st.converts() {
            let most = left(&st);
            self.convert(&mut st, Some(next), most)?;
        }
        let most = left(&st);
        self.convert(&mut st, None, most)?;
        self.drain(&mut st, true)?;
        self.encode_frame(&mut st, ptr::null_mut())?;
        // SAFETY: the header was written; the trailer closes the stream and the io is closed once.
        unsafe {
            let rc = av_write_trailer(st.fmt);
            if rc < 0 {
                return self.fail(tr("Couldn't finish writing the file."), rc);
            }
            let closed = avio_closep(&mut (*st.fmt).pb);
            if closed < 0 {
                return self.fail(tr("Couldn't finish writing the file."), closed);
            }
        }
        // MP3, Opus, Vorbis and the lossless formats say how long they are to the sample by themselves.
        if let Some(path) = st.tag_after.take() {
            // SAFETY: ctx is live for as long as the State is.
            let (delay, size) = unsafe { ((*st.ctx).initial_padding, (*st.ctx).frame_size) };
            let whole = st.packets as i64 * i64::from(size);
            let after = whole - i64::from(delay) - st.converted;
            if let (Ok(delay), Ok(after)) = (u32::try_from(delay), u32::try_from(after))
                && let Err(e) =
                    crate::gapless::tag_m4a(&path, delay, after, st.converted.max(0) as u64)
            {
                self.error = say!("Couldn't finish writing the file. ({e})", e);
                return Err(self.error.clone());
            }
        }
        Ok(())
    }
}
