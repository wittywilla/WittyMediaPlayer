//! Picture subtitles from a disc: decoded, and drawn in the colours of the table the session gives. Made here, in
//! process: a DVD subtitle packet written by hand into Matroska.

mod common;

use common::*;
use ffm::format;
use ffm::{ChannelLayout, Rational, codec, encoder, frame, media};
use ffmpeg_next as ffm;
use std::path::Path;
use wmp_media::{MediaSource, NullSink, OpenOptions, Player};

/// One DVD subtitle: a 16 by 8 block of the pattern colour (colour 1 of the four), shown for three seconds.
/// `colour` is the entry of the 16-colour table the pattern colour points at.
fn spu(colour: u8) -> Vec<u8> {
    let mut p = vec![0, 50, 0, 20];
    // The picture's lines, run length coded: a run of 16 of colour 1 fills a line. Four lines in each field.
    p.extend([0x04, 0x10].repeat(8));
    // The first control sequence: starts at once, then the next one; the colours, the alpha, the place, the fields.
    p.extend([0, 0, 0, 44]);
    p.extend([0x01]);
    p.extend([0x03, 0x00, colour << 4]);
    p.extend([0x04, 0x00, 0xF0]);
    p.extend([0x05, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x07]);
    p.extend([0x06, 0, 4, 0, 12]);
    p.push(0xFF);
    // The second: stops showing it, and points at itself.
    p.extend([0x01, 0x07, 0, 44, 0x02, 0xFF]);
    assert_eq!(p.len(), 50);
    p
}

fn make_clip_with_picture_subtitle(path: &Path) {
    init();
    let mut out = format::output(path).expect("output");
    let global = out.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let pcm = encoder::find(codec::Id::PCM_S16LE).expect("pcm");
    let mut enc = codec::context::Context::new_with_codec(pcm)
        .encoder()
        .audio()
        .unwrap();
    enc.set_rate(48000);
    enc.set_format(format::Sample::I16(format::sample::Type::Packed));
    enc.set_channel_layout(ChannelLayout::STEREO);
    enc.set_time_base(Rational(1, 48000));
    if global {
        enc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut enc = enc.open_as(pcm).expect("open pcm");
    let aidx = {
        let mut st = out.add_stream(pcm).unwrap();
        st.set_parameters(&enc);
        st.index()
    };
    // A picture: the subtitle is placed on it, so there has to be one.
    let vcodec = encoder::find(codec::Id::MPEG4).expect("mpeg4 encoder");
    let mut venc = codec::context::Context::new_with_codec(vcodec)
        .encoder()
        .video()
        .unwrap();
    venc.set_width(WIDTH);
    venc.set_height(HEIGHT);
    venc.set_format(format::Pixel::YUV420P);
    venc.set_time_base(Rational(1, 25));
    venc.set_frame_rate(Some(Rational(25, 1)));
    venc.set_bit_rate(200_000);
    venc.set_gop(25);
    if global {
        venc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let mut venc = venc.open_as(vcodec).expect("open mpeg4");
    let vidx = {
        let mut st = out.add_stream(vcodec).unwrap();
        st.set_parameters(&venc);
        st.index()
    };
    let sidx = {
        let mut params = codec::Parameters::new();
        params.set_medium(media::Type::Subtitle);
        params.set_id(codec::Id::DVD_SUBTITLE);
        let mut st = out
            .add_stream(encoder::find(codec::Id::DVD_SUBTITLE).expect("the dvdsub encoder"))
            .unwrap();
        st.set_parameters(params);
        st.index()
    };
    out.write_header().expect("header");
    let tbs: Vec<Rational> = (0..out.nb_streams() as usize)
        .map(|i| out.stream(i).unwrap().time_base())
        .collect();
    let per_s = f64::from(tbs[sidx].denominator()) / f64::from(tbs[sidx].numerator());
    let mut packet = codec::packet::Packet::copy(&spu(5));
    packet.set_stream(sidx);
    packet.set_pts(Some((0.5 * per_s) as i64));
    packet.set_dts(Some((0.5 * per_s) as i64));
    packet.set_duration((3.0 * per_s) as i64);
    packet.write_interleaved(&mut out).expect("subtitle");
    let mut pos = 0usize;
    let mut vf = frame::Video::new(format::Pixel::YUV420P, WIDTH, HEIGHT);
    for n in 0..(5 * 25) {
        for plane in 0..3 {
            vf.data_mut(plane).fill(if plane == 0 { 90 } else { 128 });
        }
        vf.set_pts(Some(n as i64));
        venc.send_frame(&vf).unwrap();
        let mut vpkt = codec::packet::Packet::empty();
        while venc.receive_packet(&mut vpkt).is_ok() {
            vpkt.set_stream(vidx);
            vpkt.rescale_ts(Rational(1, 25), tbs[vidx]);
            vpkt.write_interleaved(&mut out).unwrap();
        }
        let mut a = frame::Audio::new(
            format::Sample::I16(format::sample::Type::Packed),
            1920,
            ChannelLayout::STEREO,
        );
        a.set_rate(48000);
        a.set_pts(Some(pos as i64));
        enc.send_frame(&a).unwrap();
        let mut pkt = codec::packet::Packet::empty();
        while enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(aidx);
            pkt.rescale_ts(Rational(1, 48000), tbs[aidx]);
            pkt.write_interleaved(&mut out).unwrap();
        }
        pos += 1920;
    }
    out.write_trailer().unwrap();
}

/// The colours of the picture subtitle's block, with the table's entry 5 set to `entry`.
fn drawn_with(entry: u32) -> [u8; 4] {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disc.mkv");
    make_clip_with_picture_subtitle(&path);
    let p = Player::new(NullSink::new());
    p.set_volume(0.0);
    let mut table = vec![0u32; 16];
    table[5] = entry;
    p.open_with(
        MediaSource::File(path),
        OpenOptions {
            hardware: false,
            sub_palette: table,
            ..OpenOptions::default()
        },
    );
    assert!(wait_until(|| !p.subtitle_tracks().is_empty()), "a track");
    p.set_subtitle_track(p.subtitle_tracks()[0].index, false);
    assert!(
        wait_until(|| p.active_cues(false).iter().any(|c| c.image.is_some())),
        "the picture subtitle is shown"
    );
    let cue = p.active_cues(false).remove(0);
    let image = cue.image.expect("a picture");
    assert_eq!((image.width, image.height), (16, 8));
    assert_eq!(image.rgba.len(), 16 * 8 * 4);
    let px = [image.rgba[0], image.rgba[1], image.rgba[2], image.rgba[3]];
    assert!(
        image.rgba.as_chunks::<4>().0.iter().all(|q| *q == px),
        "the block is one colour"
    );
    p.stop();
    px
}

// Was: new, picture subtitles had no test of their own (a gap the earlier ports never covered)
#[test]
fn picture_subtitles_are_decoded_and_drawn_in_the_sessions_colours() {
    let green = drawn_with(0x00ff00);
    assert!(green[3] > 200, "opaque: {green:?}");
    assert!(
        green[1] > 200 && green[0] < 80 && green[2] < 80,
        "green: {green:?}"
    );
    let red = drawn_with(0xff0000);
    assert!(
        red[0] > 200 && red[1] < 80 && red[2] < 80,
        "the table's colour is the one drawn: {red:?}"
    );
}

// The packet written by hand is one FFmpeg's own decoder reads.
#[test]
fn the_hand_made_packet_decodes_to_one_picture() {
    init();
    let codec = ffm::decoder::find(codec::Id::DVD_SUBTITLE).expect("dvd subtitle decoder");
    let mut dec = codec::Context::new_with_codec(codec)
        .decoder()
        .subtitle()
        .expect("open");
    let mut sub = codec::subtitle::Subtitle::new();
    let packet = codec::packet::Packet::copy(&spu(5));
    let got = dec.decode(&packet, &mut sub).expect("decode");
    println!(
        "got {got}, rects {}, start {}, end {}",
        sub.rects().count(),
        sub.start(),
        sub.end()
    );
    assert!(got && sub.rects().count() == 1);
}
