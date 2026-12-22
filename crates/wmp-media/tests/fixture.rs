//! Makes the tiny clip the package smoke check plays (tests/fixtures/smoke.mkv), with our own FFmpeg: colour bars in
//! MPEG-4 and a quiet tone in FLAC. It is no test of the player: it only runs when asked.
//!
//!   WMP_WRITE_SMOKE_CLIP=tests/fixtures/smoke.mkv cargo test -p wmp-media --test fixture -- --ignored
//!
//! It needs an FFmpeg with the test encoders (WMP_FFMPEG_TEST_CODECS=1 in scripts/ffmpeg-components.sh).

mod common;

use ffm::format::{self, Pixel, Sample, sample::Type as SampleType};
use ffm::{ChannelLayout, Rational, codec, encoder, frame};
use ffmpeg_next as ffm;

const W: u32 = 64;
const H: u32 = 48;
const FPS: i32 = 15;
const SECONDS: u32 = 2;
const RATE: u32 = 8000;

#[test]
#[ignore = "writes a file when WMP_WRITE_SMOKE_CLIP names one"]
fn write_smoke_clip() {
    let Some(path) = std::env::var_os("WMP_WRITE_SMOKE_CLIP") else {
        return;
    };
    common::init();
    let mut out = format::output_as(&path, "matroska").expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);

    let vcodec = encoder::find(codec::Id::MPEG4).expect("mpeg4 encoder");
    let mut venc = codec::context::Context::new_with_codec(vcodec)
        .encoder()
        .video()
        .unwrap();
    venc.set_width(W);
    venc.set_height(H);
    venc.set_format(Pixel::YUV420P);
    venc.set_time_base(Rational(1, FPS));
    venc.set_frame_rate(Some(Rational(FPS, 1)));
    venc.set_bit_rate(60_000);
    venc.set_gop(FPS as u32);
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut venc = venc.open_as(vcodec).expect("open mpeg4");
    let vidx = {
        let mut st = out.add_stream(vcodec).unwrap();
        st.set_parameters(&venc);
        st.index()
    };

    let acodec = encoder::find(codec::Id::FLAC).expect("flac encoder");
    let mut aenc = codec::context::Context::new_with_codec(acodec)
        .encoder()
        .audio()
        .unwrap();
    aenc.set_rate(RATE as i32);
    aenc.set_format(Sample::I16(SampleType::Packed));
    aenc.set_channel_layout(ChannelLayout::MONO);
    aenc.set_time_base(Rational(1, RATE as i32));
    if global {
        aenc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut aenc = aenc.open_as(acodec).expect("open flac");
    let aidx = {
        let mut st = out.add_stream(acodec).unwrap();
        st.set_parameters(&aenc);
        st.index()
    };

    out.write_header().expect("header");
    let tbs: Vec<Rational> = (0..out.nb_streams() as usize)
        .map(|i| out.stream(i).unwrap().time_base())
        .collect();
    let mut packet = codec::packet::Packet::empty();

    let mut vf = frame::Video::new(Pixel::YUV420P, W, H);
    for n in 0..(SECONDS as i32 * FPS) {
        for y in 0..H as usize {
            for x in 0..W as usize {
                let s = vf.stride(0);
                vf.data_mut(0)[y * s + x] = (40 + (x * 8 / W as usize) * 24) as u8;
            }
        }
        for p in 1..3 {
            let s = vf.stride(p);
            for y in 0..H as usize / 2 {
                for x in 0..W as usize / 2 {
                    vf.data_mut(p)[y * s + x] = if (x + n as usize) % 8 < 4 { 100 } else { 156 };
                }
            }
        }
        vf.set_pts(Some(i64::from(n)));
        venc.send_frame(&vf).unwrap();
        while venc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(vidx);
            packet.rescale_ts(Rational(1, FPS), tbs[vidx]);
            packet.write_interleaved(&mut out).unwrap();
        }
    }
    venc.send_eof().unwrap();
    while venc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(vidx);
        packet.rescale_ts(Rational(1, FPS), tbs[vidx]);
        packet.write_interleaved(&mut out).unwrap();
    }

    // The encoder says how many samples a frame holds (the last may be shorter).
    let chunk = (aenc.frame_size() as usize).max(1);
    let total = (RATE * SECONDS) as usize;
    let mut at = 0;
    while at < total {
        let n = chunk.min(total - at);
        let mut a = frame::Audio::new(Sample::I16(SampleType::Packed), n, ChannelLayout::MONO);
        a.set_rate(RATE);
        for i in 0..n {
            let t = (at + i) as f64 / f64::from(RATE);
            let v = (60.0 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16;
            a.data_mut(0)[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        a.set_pts(Some(at as i64));
        aenc.send_frame(&a).unwrap();
        while aenc.receive_packet(&mut packet).is_ok() {
            packet.set_stream(aidx);
            packet.rescale_ts(Rational(1, RATE as i32), tbs[aidx]);
            packet.write_interleaved(&mut out).unwrap();
        }
        at += n;
    }
    aenc.send_eof().unwrap();
    while aenc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(aidx);
        packet.rescale_ts(Rational(1, RATE as i32), tbs[aidx]);
        packet.write_interleaved(&mut out).unwrap();
    }
    out.write_trailer().unwrap();
}
