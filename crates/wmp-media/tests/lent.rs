//! Pictures VideoToolbox decodes are handed on in the graphics card's memory: they say which buffer they are in, and
//! their bytes are those the software decoder makes. Needs `--features clips`.
#![cfg(all(feature = "clips", target_os = "macos"))]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wmp_media::{
    MediaSource, NullSink, OpenOptions, Pixels, Planes, Player, Transfer, VideoFrame, clips,
};

/// The first picture, and what the player says of its decoder.
fn first(path: &Path, hardware: bool) -> (Arc<VideoFrame>, bool) {
    let player = Player::new(NullSink::new());
    player.set_volume(0.0);
    player.set_paused(true);
    player.open_with(
        MediaSource::File(path.into()),
        OpenOptions {
            hardware,
            ..OpenOptions::default()
        },
    );
    let since = Instant::now();
    loop {
        if let Some(frame) = player.latest_frame() {
            return (frame, player.stats().hw_decode);
        }
        assert!(
            since.elapsed() < Duration::from_secs(20),
            "no picture: {:?}",
            player.status()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn planes(frame: &VideoFrame, deep: bool) -> &Planes {
    match &frame.pixels {
        Pixels::P010(planes) if deep => planes,
        Pixels::Nv12(planes) if !deep => planes,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_picture_on_the_graphics_card_has_the_bytes_of_the_software_decoder() {
    let dir = tempfile::tempdir().unwrap();
    // 1080 lines aren't whole blocks, so the decoder's buffer may have more than the picture.
    for (size, deep, hdr) in [
        ((1920, 1080), false, None),
        ((1280, 720), true, None),
        ((1920, 1080), true, Some(Transfer::Pq)),
        ((1280, 720), true, Some(Transfer::Hlg)),
    ] {
        let path = dir.path().join(format!("{}-{deep}-{hdr:?}.hevc", size.0));
        if !clips::hevc(&path, size, 12, deep, hdr) {
            println!("skipped: this Mac makes no such HEVC");
            continue;
        }
        let (hard, on_chip) = first(&path, true);
        let (soft, by_hand) = first(&path, false);
        assert!(!by_hand);
        assert_eq!((hard.width, hard.height), (size.0 as u32, size.1 as u32));
        assert_eq!(hard.hdr.map(|h| h.transfer), hdr);
        assert_eq!(
            (hard.pts, hard.matrix, hard.full_range),
            (soft.pts, soft.matrix, soft.full_range)
        );
        let (one, other) = (planes(&hard, deep), planes(&soft, deep));
        assert!(other.pixel_buffer().is_none());
        if !on_chip {
            println!("skipped: no hardware decoder for this here");
            continue;
        }
        assert!(
            one.pixel_buffer().is_some(),
            "decoded on the chip, and copied"
        );
        let bytes = if deep { 2 } else { 1 };
        for (a, a_stride, b, b_stride, rows) in [
            (&one.y, one.y_stride, &other.y, other.y_stride, size.1),
            (
                &one.uv,
                one.uv_stride,
                &other.uv,
                other.uv_stride,
                size.1 / 2,
            ),
        ] {
            for y in 0..rows {
                let row =
                    |plane: &[u8], stride: usize| plane[y * stride..][..size.0 * bytes].to_vec();
                assert!(
                    row(a, a_stride) == row(b, b_stride),
                    "{size:?} {deep} {hdr:?}: row {y}"
                );
            }
        }
        println!("checked {size:?}, ten bits {deep}, {hdr:?}");
    }
}
