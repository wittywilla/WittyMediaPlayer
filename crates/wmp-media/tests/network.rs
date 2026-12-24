//! The player can't reach the network.

mod common;

use wmp_media::build_info;
use wmp_media::formats::media_formats;
use wmp_media::player::ALLOWED_PROTOCOLS;

/// Release builds use the minimal FFmpeg that scripts/setup-toolchain*.sh build, configured with
/// `--disable-network` (and no playlist, reference or disc demuxers), and run this test with
/// `WMP_REQUIRE_NETWORK_FREE=1` so that anything else fails. A developer's system FFmpeg (Homebrew, a
/// distribution's) has network code: against it this test says so, and checks what our own open path allows instead,
/// which is the same on every build: only the `file` protocol and our own byte source, and only media demuxers.
#[test]
fn ffmpeg_has_no_network() {
    common::init();
    let config = build_info::configuration();
    let protocols = build_info::protocol_names(false);
    println!("FFmpeg protocols: {protocols:?}");
    let require = std::env::var("WMP_REQUIRE_NETWORK_FREE").as_deref() == Ok("1");
    let network_free = config.contains("--disable-network");
    if network_free || require {
        assert!(
            config.contains("--disable-network"),
            "release FFmpeg must be built with --disable-network: {config}"
        );
        assert!(!config.contains("--enable-network"));
        assert!(!config.contains("libbluray") && !config.contains("dvdread"));
        for p in [
            "http", "https", "tcp", "udp", "rtp", "rtmp", "tls", "ftp", "bluray", "crypto",
        ] {
            assert!(
                !protocols.iter().any(|x| x == p),
                "protocol {p} is built in"
            );
        }
        assert!(!build_info::knows_protocol("http://example.invalid/x"));
        assert!(!build_info::knows_protocol("bluray:D:"));
    } else {
        println!(
            "note: this FFmpeg was built with network code (no --disable-network); the release's own FFmpeg is checked in CI with WMP_REQUIRE_NETWORK_FREE=1"
        );
    }
    // Our open path, whatever FFmpeg is linked:
    assert_eq!(ALLOWED_PROTOCOLS, "file");
    assert!(protocols.iter().any(|p| p == "file"));
    for banned in [
        "http", "https", "tcp", "udp", "rtsp", "rtmp", "ftp", "concat", "ffconcat", "hls", "sdp",
        "pls", "bluray", "dvd",
    ] {
        assert!(
            !media_formats().split(',').any(|f| f == banned),
            "{banned} is an allowed demuxer"
        );
    }
}
