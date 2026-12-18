//! A still picture, such as an album's cover, as RGBA for the window to draw.

use ffmpeg_next::software::scaling;
use ffmpeg_next::{Packet, codec, format, frame};

/// A JPEG as 8-bit RGBA, made no larger than `side` points either way: `(width, height, pixels)`. `None` for what
/// isn't a JPEG FFmpeg can read. (PNGs are the window's: the player's FFmpeg has no PNG decoder.)
pub fn jpeg_rgba(bytes: &[u8], side: u32) -> Option<(u32, u32, Vec<u8>)> {
    if !bytes.starts_with(&[0xff, 0xd8]) || side == 0 {
        return None;
    }
    crate::init();
    let codec = ffmpeg_next::decoder::find(codec::Id::MJPEG)?;
    let mut decoder = codec::Context::new_with_codec(codec)
        .decoder()
        .video()
        .ok()?;
    decoder.send_packet(&Packet::copy(bytes)).ok()?;
    decoder.send_eof().ok()?;
    let mut picture = frame::Video::empty();
    decoder.receive_frame(&mut picture).ok()?;
    let (w, h) = (picture.width(), picture.height());
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (f64::from(side) / f64::from(w.max(h))).min(1.0);
    let (ow, oh) = (
        ((f64::from(w) * scale).round() as u32).max(1),
        ((f64::from(h) * scale).round() as u32).max(1),
    );
    let mut scaler = scaling::Context::get(
        picture.format(),
        w,
        h,
        format::Pixel::RGBA,
        ow,
        oh,
        scaling::Flags::BILINEAR,
    )
    .ok()?;
    let mut out = frame::Video::new(format::Pixel::RGBA, ow, oh);
    scaler.run(&picture, &mut out).ok()?;
    let (stride, row) = (out.stride(0), ow as usize * 4);
    let data = out.data(0);
    let mut pixels = Vec::with_capacity(row * oh as usize);
    for y in 0..oh as usize {
        pixels.extend_from_slice(&data[y * stride..y * stride + row]);
    }
    for px in pixels.chunks_exact_mut(4) {
        px[3] = 255;
    }
    Some((ow, oh, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_isnt_a_jpeg_is_nothing() {
        assert_eq!(jpeg_rgba(b"not a picture", 64), None);
        assert_eq!(jpeg_rgba(&[0xff, 0xd8, 0xff, 0xd9], 64), None);
    }

    // A red picture 16 by 8, made smaller to fit 4.
    #[test]
    fn a_jpeg_becomes_rgba_no_larger_than_asked() {
        let bytes = include_bytes!("../tests/data/red-16x8.jpg");
        let (w, h, px) = jpeg_rgba(bytes, 64).expect("a JPEG");
        assert_eq!((w, h, px.len()), (16, 8, 16 * 8 * 4));
        let [r, g, b, a] = [px[0], px[1], px[2], px[3]];
        assert!(r > 150 && g < 100 && b < 100 && a == 255, "{r} {g} {b} {a}");
        let (w, h, _) = jpeg_rgba(bytes, 4).expect("a JPEG");
        assert_eq!((w, h), (4, 2));
    }
}
