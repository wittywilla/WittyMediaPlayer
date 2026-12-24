//! Test media, made here with the FFmpeg library itself: a tone and colour bars. Never real media.
#![allow(dead_code, unsafe_code)]

use ffm::format::{self, Pixel, Sample, sample::Type as SampleType};
use ffm::{ChannelLayout, Dictionary, Rational, codec, encoder, frame, media};
use ffmpeg_next as ffm;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wmp_media::{AudioOutput, ManualClock, NullSink, Player, Status};

pub const WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;

pub fn init() {
    wmp_media::init();
}

/// How long a wait goes on before the run counts as hung. Never a measure of speed: tests wait on what the
/// player does, so a slow or busy computer only takes longer.
pub const HUNG: Duration = Duration::from_secs(90);

/// Waits until the condition holds; false only if it never does before the run counts as hung.
/// A wait over a second says how long it took and where (seen with `--nocapture`), so a slow ending shows up.
#[track_caller]
pub fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let at = std::panic::Location::caller();
    let start = Instant::now();
    let end = start + HUNG;
    let mut ok = cond();
    while !ok && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        ok = cond();
    }
    let took = start.elapsed();
    if took > Duration::from_secs(1) {
        eprintln!(
            "waited {:.2} s at {}:{} ({})",
            took.as_secs_f64(),
            at.file(),
            at.line(),
            if ok { "done" } else { "hung" }
        );
    }
    ok
}

/// 16-bit stereo 44.1 kHz of two tones, `sectors` CD sectors long (2352 bytes each, 75 to the second).
pub fn cd_tone(sectors: usize) -> Vec<u8> {
    let frames = sectors * 588;
    let mut out = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let t = i as f64 / 44100.0;
        let l = (12000.0 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16;
        let r = (12000.0 * (2.0 * std::f64::consts::PI * 660.0 * t).sin()) as i16;
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
    }
    out
}

/// A 1x1 PNG, as a stand-in for cover art.
pub fn small_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

fn bars(f: &mut frame::Video, n: u32) {
    let (w, h) = (f.width() as usize, f.height() as usize);
    // Y 16..235, 8 bars, and a marker that moves so every frame differs.
    let ys = [235u8, 210, 170, 145, 106, 81, 41, 16];
    let us = [128u8, 16, 166, 54, 202, 90, 240, 128];
    let vs = [128u8, 146, 16, 34, 222, 240, 110, 128];
    let stride = f.stride(0);
    let marker = (n as usize * 3) % w;
    for y in 0..h {
        for x in 0..w {
            let b = x * 8 / w;
            let mut v = ys[b];
            if y < 8 && x.abs_diff(marker) < 6 {
                v = 16;
            }
            f.data_mut(0)[y * stride + x] = v;
        }
    }
    for p in 1..3 {
        let stride = f.stride(p);
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let b = x * 8 / (w / 2);
                f.data_mut(p)[y * stride + x] = if p == 1 { us[b] } else { vs[b] };
            }
        }
    }
}

fn tone(freq: f64, from: usize, n: usize) -> frame::Audio {
    let mut a = frame::Audio::new(Sample::I16(SampleType::Packed), n, ChannelLayout::STEREO);
    a.set_rate(48000);
    let data = a.data_mut(0);
    for i in 0..n {
        let t = (from + i) as f64 / 48000.0;
        let v = (10000.0 * (2.0 * std::f64::consts::PI * freq * t).sin()) as i16;
        data[i * 4..i * 4 + 2].copy_from_slice(&v.to_le_bytes());
        data[i * 4 + 2..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    a
}

/// A five second clip in a Matroska file: mpeg4 colour bars at 320x240, English and French tones, and one subtitle
/// track saying "Hello from the file".
pub fn make_clip(path: &Path, seconds: u32) {
    make_clip_with_chapters(path, seconds, &[]);
}

/// [`make_clip`] with chapters: (start, end, title), in seconds.
pub fn make_clip_with_chapters(path: &Path, seconds: u32, chapters: &[(f64, f64, &str)]) {
    make_shaped_clip(path, seconds, chapters, None);
}

/// [`make_clip_with_chapters`] whose samples have the given shape (width, height): anamorphic video, stored at
/// [`WIDTH`] by [`HEIGHT`] and shown wider or narrower.
pub fn make_shaped_clip(
    path: &Path,
    seconds: u32,
    chapters: &[(f64, f64, &str)],
    sar: Option<(i32, i32)>,
) {
    init();
    let mut out = format::output(path).expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);

    // video
    let vcodec = encoder::find(codec::Id::MPEG4).expect("mpeg4 encoder");
    let mut venc = codec::context::Context::new_with_codec(vcodec)
        .encoder()
        .video()
        .unwrap();
    venc.set_width(WIDTH);
    venc.set_height(HEIGHT);
    venc.set_format(Pixel::YUV420P);
    venc.set_time_base(Rational(1, 25));
    venc.set_frame_rate(Some(Rational(25, 1)));
    venc.set_bit_rate(400_000);
    venc.set_gop(25);
    if let Some((w, h)) = sar {
        venc.set_aspect_ratio(Rational(w, h));
    }
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut venc = venc.open_as(vcodec).expect("open mpeg4");
    let vidx = {
        let mut st = out.add_stream(vcodec).unwrap();
        st.set_parameters(&venc);
        st.index()
    };

    // two audio tracks
    let acodec = encoder::find(codec::Id::PCM_S16LE).expect("pcm");
    let mut aidx = Vec::new();
    let mut aencs = Vec::new();
    for lang in ["eng", "fra"] {
        let mut e = codec::context::Context::new_with_codec(acodec)
            .encoder()
            .audio()
            .unwrap();
        e.set_rate(48000);
        e.set_format(Sample::I16(SampleType::Packed));
        e.set_channel_layout(ChannelLayout::STEREO);
        e.set_time_base(Rational(1, 48000));
        if global {
            e.set_flags(codec::Flags::GLOBAL_HEADER);
        }
        let e = e.open_as(acodec).expect("open pcm");
        let mut st = out.add_stream(acodec).unwrap();
        st.set_parameters(&e);
        let mut md = Dictionary::new();
        md.set("language", lang);
        st.set_metadata(md);
        aidx.push(st.index());
        aencs.push(e);
    }

    // subtitles
    let sidx = {
        let mut params = codec::Parameters::new();
        params.set_medium(media::Type::Subtitle);
        params.set_id(codec::Id::SUBRIP);
        let mut st = out
            .add_stream(encoder::find(codec::Id::SUBRIP).unwrap_or(vcodec))
            .unwrap();
        st.set_parameters(params);
        let mut md = Dictionary::new();
        md.set("language", "eng");
        st.set_metadata(md);
        st.index()
    };

    let mut md = Dictionary::new();
    md.set("title", "A Test Clip");
    out.set_metadata(md);
    for (i, (start, end, title)) in chapters.iter().enumerate() {
        out.add_chapter(
            i as i64 + 1,
            Rational(1, 1000),
            (start * 1000.0) as i64,
            (end * 1000.0) as i64,
            title,
        )
        .expect("chapter");
    }
    out.write_header().expect("header");
    let tbs: Vec<Rational> = (0..out.nb_streams() as usize)
        .map(|i| out.stream(i).unwrap().time_base())
        .collect();

    // the subtitle: from 0.5 s for 4 s
    let mut pkt = codec::packet::Packet::copy(b"Hello from the file");
    let stb = tbs[sidx];
    let per_s = f64::from(stb.denominator()) / f64::from(stb.numerator());
    pkt.set_stream(sidx);
    pkt.set_pts(Some((0.5 * per_s) as i64));
    pkt.set_dts(Some((0.5 * per_s) as i64));
    pkt.set_duration((4.0 * per_s) as i64);
    pkt.write_interleaved(&mut out).expect("subtitle");

    let frames = seconds * 25;
    let mut audio_pos = 0usize;
    let mut packet = codec::packet::Packet::empty();
    let mut vf = frame::Video::new(Pixel::YUV420P, WIDTH, HEIGHT);
    for n in 0..frames {
        bars(&mut vf, n);
        vf.set_pts(Some(n as i64));
        venc.send_frame(&vf).unwrap();
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(vidx);
            packet.rescale_ts(Rational(1, 25), tbs[vidx]);
            packet.write_interleaved(&mut out).unwrap();
        }
        for (k, enc) in aencs.iter_mut().enumerate() {
            let mut a = tone(if k == 0 { 440.0 } else { 880.0 }, audio_pos, 1920);
            a.set_pts(Some(audio_pos as i64));
            enc.send_frame(&a).unwrap();
            while enc.receive_packet(&mut packet).is_ok() {
                packet.set_stream(aidx[k]);
                packet.rescale_ts(Rational(1, 48000), tbs[aidx[k]]);
                packet.write_interleaved(&mut out).unwrap();
            }
        }
        audio_pos += 1920;
    }
    venc.send_eof().unwrap();
    while venc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(vidx);
        packet.rescale_ts(Rational(1, 25), tbs[vidx]);
        packet.write_interleaved(&mut out).unwrap();
    }
    for (k, enc) in aencs.iter_mut().enumerate() {
        enc.send_eof().unwrap();
        while enc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(aidx[k]);
            packet.rescale_ts(Rational(1, 48000), tbs[aidx[k]]);
            packet.write_interleaved(&mut out).unwrap();
        }
    }
    out.write_trailer().unwrap();
}

/// Colour bars as an MPEG transport stream (what a Blu-ray title is made of), `seconds` long.
pub fn make_ts(path: &Path, seconds: u32) {
    let vcodec = encoder::find(codec::Id::MPEG2VIDEO).expect("mpeg2 encoder");
    make_ts_with(path, seconds, vcodec);
}

/// The same, as H.264, when this FFmpeg has the libopenh264 encoder (CI's and a developer's test build does);
/// false, and no file, when it doesn't. `WMP_REQUIRE_ENCODERS` naming `h264` turns that into a failure.
pub fn make_h264_ts(path: &Path, seconds: u32) -> bool {
    init();
    let Some(vcodec) = encoder::find_by_name("libopenh264") else {
        assert!(
            !encoder_required("h264"),
            "WMP_REQUIRE_ENCODERS names h264, but this FFmpeg has no libopenh264 encoder"
        );
        return false;
    };
    make_ts_with(path, seconds, vcodec);
    true
}

/// The same with FFV1, which no graphics chip decodes, in Matroska: the clip that must never be offered to hardware.
pub fn make_ffv1_mkv(path: &Path, seconds: u32) {
    let vcodec = encoder::find(codec::Id::FFV1).expect("ffv1 encoder");
    make_video_as(path, seconds, vcodec, "matroska");
}

fn make_ts_with(path: &Path, seconds: u32, vcodec: ffm::Codec) {
    make_video_as(path, seconds, vcodec, "mpegts");
}

fn make_video_as(path: &Path, seconds: u32, vcodec: ffm::Codec, muxer: &str) {
    init();
    let mut out = format::output_as(path, muxer).expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let mut venc = codec::context::Context::new_with_codec(vcodec)
        .encoder()
        .video()
        .unwrap();
    venc.set_width(WIDTH);
    venc.set_height(HEIGHT);
    venc.set_format(Pixel::YUV420P);
    venc.set_time_base(Rational(1, 25));
    venc.set_frame_rate(Some(Rational(25, 1)));
    venc.set_bit_rate(400_000);
    venc.set_gop(12);
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut venc = venc.open_as(vcodec).expect("open the video encoder");
    let vidx = {
        let mut st = out.add_stream(vcodec).unwrap();
        st.set_parameters(&venc);
        st.index()
    };
    out.write_header().expect("header");
    let tb = out.stream(vidx).unwrap().time_base();
    let mut packet = codec::packet::Packet::empty();
    let mut vf = frame::Video::new(Pixel::YUV420P, WIDTH, HEIGHT);
    for n in 0..seconds * 25 {
        bars(&mut vf, n);
        vf.set_pts(Some(i64::from(n)));
        venc.send_frame(&vf).unwrap();
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(vidx);
            packet.rescale_ts(Rational(1, 25), tb);
            packet.write_interleaved(&mut out).unwrap();
        }
    }
    venc.send_eof().unwrap();
    while venc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(vidx);
        packet.rescale_ts(Rational(1, 25), tb);
        packet.write_interleaved(&mut out).unwrap();
    }
    out.write_trailer().unwrap();
}

/// What a file's audio decodes to: 16-bit stereo at 44.1 kHz.
pub fn decode_pcm(path: &Path) -> Vec<u8> {
    init();
    let mut input = format::input(&path).expect("open");
    let idx = input
        .streams()
        .best(media::Type::Audio)
        .expect("audio")
        .index();
    let params = input.stream(idx).unwrap().parameters();
    let mut dec = codec::context::Context::from_parameters(params)
        .unwrap()
        .decoder()
        .audio()
        .unwrap();
    let mut swr: Option<ffm::software::resampling::Context> = None;
    let mut out = Vec::new();
    let take = |dec: &mut ffm::decoder::Audio,
                swr: &mut Option<ffm::software::resampling::Context>,
                out: &mut Vec<u8>| {
        let mut f = frame::Audio::empty();
        while dec.receive_frame(&mut f).is_ok() {
            if f.channel_layout().is_empty() {
                f.set_channel_layout(ChannelLayout::default(f.channels() as i32));
            }
            if swr.is_none() {
                let layout = f.channel_layout();
                *swr = ffm::software::resampling::Context::get(
                    f.format(),
                    layout,
                    f.rate(),
                    Sample::I16(SampleType::Packed),
                    ChannelLayout::STEREO,
                    44100,
                )
                .ok();
            }
            let mut o = frame::Audio::empty();
            if swr.as_mut().unwrap().run(&f, &mut o).is_ok() {
                out.extend_from_slice(&o.data(0)[..o.samples() * 4]);
            }
        }
    };
    for (s, p) in input.packets() {
        if s.index() == idx {
            let _ = dec.send_packet(&p);
            take(&mut dec, &mut swr, &mut out);
        }
    }
    let _ = dec.send_eof();
    take(&mut dec, &mut swr, &mut out);
    out
}

/// Everything about a file the tests ask: duration (s), start (s), tags from the file and its streams, whether it
/// has an attached picture.
pub struct Described {
    pub duration: f64,
    pub start: f64,
    pub tags: String,
    pub has_picture: bool,
}

pub fn describe(path: &Path) -> Described {
    init();
    let input = format::input(&path).expect("open");
    let mut tags = String::new();
    for (k, v) in input.metadata().iter() {
        tags.push_str(&format!("{k}={v}\n"));
    }
    let mut has_picture = false;
    for st in input.streams() {
        for (k, v) in st.metadata().iter() {
            tags.push_str(&format!("{k}={v}\n"));
        }
        if st
            .disposition()
            .contains(format::stream::Disposition::ATTACHED_PIC)
        {
            has_picture = true;
        }
    }
    let start = unsafe { (*input.as_ptr()).start_time };
    Described {
        duration: input.duration() as f64 / 1e6,
        start: if start == ffm::ffi::AV_NOPTS_VALUE {
            0.0
        } else {
            start as f64 / 1e6
        },
        tags,
        has_picture,
    }
}

/// How alike two stretches of 16-bit stereo are (1.0 is the same wave), using the left channel.
pub fn likeness(a: &[u8], b: &[u8]) -> f64 {
    let n = a.len().min(b.len()) / 4;
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for i in 0..n {
        let x = i16::from_le_bytes([a[i * 4], a[i * 4 + 1]]) as f64;
        let y = i16::from_le_bytes([b[i * 4], b[i * 4 + 1]]) as f64;
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 {
        0.0
    } else {
        ab / (aa.sqrt() * bb.sqrt())
    }
}

/// A picture as 8-bit RGBA, for tests that check colours: BT.709, nearest chroma, HDR not tone-mapped.
pub fn rgba_of(f: &wmp_media::VideoFrame) -> Vec<u8> {
    use wmp_media::Pixels;
    let (w, h) = (f.width as usize, f.height as usize);
    let planes = match &f.pixels {
        Pixels::Rgba(v) => return v.clone(),
        Pixels::Nv12(p) | Pixels::P010(p) => p,
        Pixels::Elsewhere(_) => panic!("no renderer is given to these"),
    };
    let ten = matches!(f.pixels, Pixels::P010(_));
    let at = |plane: &[u8], stride: usize, x: usize, y: usize| -> f32 {
        if ten {
            f32::from(u16::from_le_bytes([
                plane[y * stride + x * 2],
                plane[y * stride + x * 2 + 1],
            ])) / 64.0
        } else {
            f32::from(plane[y * stride + x])
        }
    };
    let scale = if ten { 4.0 } else { 1.0 };
    let (lo, span, cspan) = if f.full_range {
        (0.0, 255.0, 255.0)
    } else {
        (16.0, 219.0, 224.0)
    };
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let l = ((at(&planes.y, planes.y_stride, x, y) / scale - lo) / span).clamp(0.0, 1.0);
            let u = (at(&planes.uv, planes.uv_stride, x / 2 * 2, y / 2) / scale - 128.0) / cspan;
            let v =
                (at(&planes.uv, planes.uv_stride, x / 2 * 2 + 1, y / 2) / scale - 128.0) / cspan;
            let rgb = [l + 1.5748 * v, l - 0.1873 * u - 0.4681 * v, l + 1.8556 * u];
            out.extend(rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
            out.push(255);
        }
    }
    out
}

/// How a ten-bit test clip describes itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tags {
    /// BT.709, nothing HDR.
    Sdr,
    /// BT.2020, PQ, with mastering display (peak 1000 nits) and content light level (MaxCLL 1000, MaxFALL 400).
    Hdr10,
    /// BT.2020, HLG, with no light levels.
    Hlg,
}

/// Puts side data on a stream's parameters, so the container carries it.
fn add_stream_side_data(
    par: *mut ffm::ffi::AVCodecParameters,
    kind: ffm::ffi::AVPacketSideDataType,
    bytes: &[u8],
) {
    // SAFETY: `par` is a live stream's parameters; the new entry owns `bytes.len()` bytes, which are filled at once.
    unsafe {
        let sd = ffm::ffi::av_packet_side_data_new(
            &mut (*par).coded_side_data,
            &mut (*par).nb_coded_side_data,
            kind,
            bytes.len(),
            0,
        );
        assert!(!sd.is_null(), "side data");
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), (*sd).data, bytes.len());
    }
}

/// A second of 10-bit 4:2:0 colour bars (320x240, yuv420p10le) in a Matroska file, losslessly coded with FFV1 (always
/// built in). The stream says what `tags` says, and `full_range` for its range. Video only.
pub fn make_tenbit_clip(path: &Path, tags: Tags, full_range: bool) {
    use ffm::color::{Primaries, Range, Space, TransferCharacteristic as Trc};
    init();
    let mut out = format::output(path).expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let vcodec = encoder::find(codec::Id::FFV1).expect("ffv1 encoder");
    let mut venc = codec::context::Context::new_with_codec(vcodec)
        .encoder()
        .video()
        .unwrap();
    venc.set_width(WIDTH);
    venc.set_height(HEIGHT);
    venc.set_format(Pixel::YUV420P10LE);
    venc.set_time_base(Rational(1, 25));
    venc.set_frame_rate(Some(Rational(25, 1)));
    let (primaries, trc, space) = match tags {
        Tags::Sdr => (Primaries::BT709, Trc::BT709, Space::BT709),
        Tags::Hdr10 => (Primaries::BT2020, Trc::SMPTE2084, Space::BT2020NCL),
        Tags::Hlg => (Primaries::BT2020, Trc::ARIB_STD_B67, Space::BT2020NCL),
    };
    venc.set_color_primaries(primaries);
    venc.set_color_transfer_characteristic(trc);
    venc.set_colorspace(space);
    venc.set_color_range(if full_range { Range::JPEG } else { Range::MPEG });
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut venc = venc.open_as(vcodec).expect("open ffv1");
    let vidx = {
        let mut st = out.add_stream(vcodec).unwrap();
        st.set_parameters(&venc);
        if tags == Tags::Hdr10 {
            // AVMasteringDisplayMetadata: R, G, B primaries and the white point as x/y over 50000, then min and max
            // luminance over 10000 (0.0001 and 1000 nits), then has_primaries and has_luminance.
            let mut mastering = Vec::new();
            let rationals = [
                (34000, 50000),
                (16000, 50000), // R
                (13250, 50000),
                (34500, 50000), // G
                (7500, 50000),
                (3000, 50000), // B
                (15635, 50000),
                (16450, 50000), // white point
                (1, 10000),
                (10_000_000, 10000), // min, max luminance
            ];
            for (n, d) in rationals {
                mastering.extend(i32::to_le_bytes(n));
                mastering.extend(i32::to_le_bytes(d));
            }
            mastering.extend(1i32.to_le_bytes());
            mastering.extend(1i32.to_le_bytes());
            let mut light = Vec::new();
            light.extend(1000u32.to_le_bytes());
            light.extend(400u32.to_le_bytes());
            // SAFETY: the stream is live and not yet written.
            let par = unsafe { (*st.as_mut_ptr()).codecpar };
            add_stream_side_data(
                par,
                ffm::ffi::AVPacketSideDataType::AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
                &mastering,
            );
            add_stream_side_data(
                par,
                ffm::ffi::AVPacketSideDataType::AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
                &light,
            );
        }
        st.index()
    };
    out.write_header().expect("header");
    let tb = out.stream(vidx).unwrap().time_base();
    let mut packet = codec::packet::Packet::empty();
    let mut vf = frame::Video::new(Pixel::YUV420P10LE, WIDTH, HEIGHT);
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    // Eight bars from white to black, in limited or full range codes (10 bits).
    let ys: [u16; 8] = if full_range {
        [1023, 900, 700, 600, 430, 330, 170, 0]
    } else {
        [940, 840, 680, 600, 440, 360, 200, 64]
    };
    for n in 0..25u32 {
        let (stride, data) = (vf.stride(0), vf.data_mut(0));
        for y in 0..h {
            for x in 0..w {
                let v = if y < 8 && x.abs_diff((n as usize * 3) % w) < 6 {
                    ys[7]
                } else {
                    ys[x * 8 / w]
                };
                data[y * stride + x * 2..y * stride + x * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
        }
        for p in 1..3 {
            let (stride, data) = (vf.stride(p), vf.data_mut(p));
            for y in 0..h / 2 {
                for x in 0..w / 2 {
                    data[y * stride + x * 2..y * stride + x * 2 + 2]
                        .copy_from_slice(&512u16.to_le_bytes());
                }
            }
        }
        vf.set_pts(Some(n as i64));
        venc.send_frame(&vf).unwrap();
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(vidx);
            packet.rescale_ts(Rational(1, 25), tb);
            packet.write_interleaved(&mut out).unwrap();
        }
    }
    venc.send_eof().unwrap();
    while venc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(vidx);
        packet.rescale_ts(Rational(1, 25), tb);
        packet.write_interleaved(&mut out).unwrap();
    }
    out.write_trailer().unwrap();
}

/// Whether `WMP_REQUIRE_ENCODERS` (a comma list, such as `mp3,opus,vorbis,flac`) names this encoder: CI's FFmpeg is
/// built with them, so a missing one is a failure there, not a skip.
pub fn encoder_required(id: &str) -> bool {
    std::env::var("WMP_REQUIRE_ENCODERS")
        .is_ok_and(|v| v.split(',').any(|n| n.trim().eq_ignore_ascii_case(id)))
}

// ---- a clock the test moves by hand
//
// The player's timing (the picture's clock, the window's four updates a second, the stall after a second, the null
// sink playing in real time) all follow the audio output's clock. A test that gives the output a `ManualClock`
// decides how much time has passed, so what happens in 2.5 s or at twice the speed is checked exactly, and the
// computer's load changes how long the test takes, never what it finds.

/// A null sink on a clock that only moves when the test moves it, and that clock.
pub fn manual_sink() -> (Arc<AudioOutput>, Arc<ManualClock>) {
    let clock = ManualClock::new();
    (NullSink::with_clock(clock.clone()), clock)
}

/// Moves the clock on by `secs`, a step at a time, and before each step (and after the last) lets the player get
/// ready for it: the sound for the step in the output, and the picture up to the time it is now. The time that
/// takes is the computer's, the time that passes is the test's. (A device would have had the sound ready in the
/// same way; a step that finds none is an underrun, which loses time.)
pub fn run(p: &Player, out: &AudioOutput, clock: &ManualClock, secs: f64) {
    let mut left = secs;
    while left > 1e-9 {
        let step = left.min(0.25);
        feed(p, out, step);
        clock.advance(Duration::from_secs_f64(step));
        left -= step;
    }
    feed(p, out, 0.0);
}

/// Waits (in real time, for the decoders) until `step` seconds of sound are queued, or all that is left of the
/// media is, and the picture shown is the one for the time it is. Not when nothing is being played. A decoder
/// that has stopped delivering is given a long while, not for ever, and then the test finds out what it was by
/// what it sees.
pub fn feed(p: &Player, out: &AudioOutput, step: f64) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let s = p.state();
        if s.paused
            || !matches!(s.status, Status::Playing | Status::Opening)
            || Instant::now() > end
        {
            return;
        }
        let near_end = s.duration > 0.0 && s.position >= s.duration - 0.15;
        let all_in =
            s.duration > 0.0 && s.position + out.queued_sec() * s.speed >= s.duration - 0.15;
        // A picture is shown every 40 ms of the media.
        let picture = s.status == Status::Playing
            && (s.is_audio_only
                || near_end
                || (p.latest_frame().is_some() && s.position >= out.position_sec() - 0.045));
        if (out.queued_sec() >= step || all_in) && picture {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A moment for what was just done to have happened, for a test that something did *not* happen. Waiting
/// longer can only let a wrong thing show itself, so this is no measure of speed.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}
