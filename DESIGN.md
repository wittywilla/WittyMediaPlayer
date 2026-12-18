# WittyMediaPlayer design note

The decisions behind the player, and why. It is one Cargo workspace in Rust (`crates/`). The step-by-step record of how it
was ported from Qt and Go, and each decision with its reason, is [docs/RUST-PORT.md](docs/RUST-PORT.md); this note is how
the parts fit now.

## Decisions

| Question | Decision | Why |
|---|---|---|
| Language | Rust, edition 2024, the toolchain `rust-toolchain.toml` names. `unsafe` stays in a few small modules (FFmpeg, libVLC, the Windows API), each with a `SAFETY` comment | One language and one process: no helper to start, no second runtime, and memory safety around untrusted discs and files |
| Window and look | WittyMediaClient's crates (`witty-shell`, `witty-scene`, `witty-paint`, `witty-text`, `witty-page`), pinned by commit, drawn with wgpu | The player draws every shared screen the way the client does, on every platform |
| Decoding | FFmpeg's libraries through `ffmpeg-next` (`avcodec`, `avformat`, `avfilter`, `swresample`, `swscale`), opened with a protocol whitelist of `file` and the player's own byte reader | A disc needs streams chosen by the id the disc gives them, reads by byte range, and deinterlacing. Nothing can reach the network, even with a system FFmpeg |
| FFmpeg build | A release uses the project's own minimal build (`scripts/setup-toolchain*.sh`, component list in `scripts/ffmpeg-components.sh`): `--disable-network`, no `libbluray`, `libdvdread` or `libdvdnav`, no GPL or non-free parts | A program that promises never to load decryption libraries shouldn't carry a loader for them. `scripts/check-package*.sh` stops a build if this slips, or if a Qt library appears |
| Picture | Colour conversion and scaling on the graphics card (`crates/wmp-core/shaders`, WGSL, checked with naga by a test); hardware decoding through D3D11VA, VideoToolbox or VA-API where present | The most important thing for low-end machines. Idle cost is meant to be near zero |
| Sound | `cpal`, with the audio clock the picture follows. Tests use a null sink and never open a device | |
| Disc engines | `witty-dvd`, `witty-bluray` on WittyDisc's `witty-isofs` and `witty-disc-session`, and CD images through `witty-disc-image` (audio), linked in. Every disc call runs on a worker thread under `catch_unwind` with a time limit (`wmp_engine::guard`) | A damaged or hostile disc can fail a call, never the window. The window says "This disc may be damaged" and carries on |
| Network | Only `wittymediaplayer-updater` has network code (`ureq`, rustls). Tests check that no other crate has network crates or `std::net` | Nothing leaves the computer unless a button says so |

## The crates

| Crate | What it is |
|---|---|
| `wittymediaplayer` | The window and the command line (`--drives`, `--image`, `--cd-image`, `--cd-rip`, `--cd-stream`, `--version`) |
| `wmp-core` | What the window knows without drawing: settings, themes and import, keys, menus, subtitles, disc memory and guide, extent reader, rip names, WGSL shaders |
| `wmp-engine` | Discs: classification, fingerprints, the disc engines behind the guard, SDUI pages, drives, imaging, CD reading and copying |
| `wmp-media` | Playback (FFmpeg, audio out, libVLC), CD streams, the rip encoders |
| `wmp-visual` | The visualizer: WittyVisualizer's effects, spectrum, flash limiter |
| `wmp-updater` | `wittymediaplayer-updater`: update checks and CD lookups |
| `wmp-uninstall` | `wittymediaplayer-uninstall` |

## How a disc plays

The window and the disc engines share a process. The disc controller (`wittymediaplayer/src/disc.rs`) asks an engine for
the next presentation, and the player reads the disc's byte ranges and decodes them directly with FFmpeg: no
transcoding, no temporary files and no loopback server. Disc menus are drawn from the disc's own buttons.

**Which title is the film** is the engines' answer, not the window's: the guide gives the title picked, one sentence on
why, how sure the pick is, the film's other versions, a TV disc's episodes and the engines' warnings. The window only
draws it, caps every list, and copes with fields that are missing. **The viewer's own pick** wins: a fingerprint (a hash
of the disc's kind and each title's number, length to the second and chapter count, with no label) keys one choice per
disc in the settings (`wmp-core::disc_memory`, at most 500 discs, oldest dropped).

**Subtitles** are decoded in the stream as it plays, so a real drive isn't read twice. **Seeking** uses the disc's own
structures: a Blu-ray clip's entry-point map, and a search through a DVD cell's navigation packs.

**Drives.** A read that fails is retried, then skipped and counted; playback carries on and the window says so. Stopping
cancels the read, so a bad sector can't hold it. Copy protection on a drive is checked three ways: the drive's copyright
marking (a label read, nothing unlocked), sampling the feature for scrambled packs, and treating a feature that won't
read at all as a refusal. The player never unlocks or decrypts anything.

## Making disc images

`wmp_engine::imaging` copies a disc sector by sector to `.iso` or `.img`. It refuses protected discs before writing,
writes a `.part` file and takes the final name only when finished, never overwrites, turns unreadable sectors into
counted zeros (after retries; it stops past about 100 MB of them), and opens the finished image with the same engines to
say whether it reads.

## The VLC libraries, as an option

Settings can play through the viewer's own VLC libraries, with clear credit (Settings, About, the start page, README,
NOTICE and licences). They are never shipped: `wmp-media::vlc` loads libVLC at run time from an installed VLC or a folder
the viewer names. The no-bypass rule holds because VLC never reads a disc: protected discs are refused before playback,
and everything reaches VLC through the player's own reader as a plain stream, with its demuxer named for every stream so
its disc modules are never chosen. Through VLC, subtitles are drawn into the picture and the disc seek bar is approximate;
surround sound plays.

## Disc engines update with the player

The built-in WittyDVD, WittyBluray and WittyCD versions are shown on the Disc modules page. A newer engine arrives as a
newer signed player release, found by **Look for updates now** (or the start-up check, off by default), which talks only
to GitHub through `wittymediaplayer-updater`. There are no per-module downloads or rollbacks: see decision 3 in
[docs/RUST-PORT.md](docs/RUST-PORT.md).

## Audio CDs

**Reading** (`wmp_engine::cd`) is one source by sector: a drive, through the ioctls any CD player uses, or an image,
through WittyCD. Nothing issues vendor commands or works around a failing disc; one that won't read gets a plain message.
**Careful reads** read each half-second chunk twice and compare checksums, re-reading until two reads agree; sectors that
never read become counted silence. The drive offset shifts the samples read. **Encoders** (`wmp-media::encoder`) write FLAC,
ALAC, WAV, MP3, AAC, Opus and Ogg Vorbis, with tags and cover art; the package check fails if one is missing from FFmpeg.
**Playing** a CD goes through a stream over a virtual WAV, so seeking, sound and clock are the normal player's, and always
the built-in decoder. **Lookups** go through the updater, only when the viewer presses **Look up names**; returned names
are untrusted, and each part of a file name is cleaned (`wmp-core::rip`) so a title can't climb out of the chosen folder
or take a reserved name. The CD screen's Classic look is original work, drawn in code.

**The visualizer** reads a sample tap in the audio output, which costs one atomic read when off, and stops entirely while
hidden. Everything goes through a flash limiter that no style can get around (WCAG 2.3.1), and a notice about flashing
light comes first.

## Screens are SDUI documents

Every screen that is not playback is a server-driven UI document, drawn by the client's page renderer. The standalone
player has no server, so `wmp_engine::pages` makes the documents itself: given a page id, a size and a state (recent items,
settings, the open disc's guide, the open CD), it answers a document with the catalogue components WittyMediaServer's
own pages use. Actions are `navigate` and `command` ops starting `app.`, which only the app sends. The video picture,
subtitles, the control bar, disc menus and the CD screen's LCD and transport stay native. Themes are the server's token
set and fifteen built-in themes (`crates/wmp-core/themes`, copied by `scripts/sync-themes.sh`), and ZIP import follows the
server's rules (variables and fonts only). Aero's gloss and glass and the Satellite bevel are drawn from a theme's
`finish` block.

## Other platforms

Windows (MSI and ZIP), Linux (AppImage) and macOS (a .app in a .dmg) are built by CI. Places a port still needs work:
raw whole-disc reads and the drive's copyright query outside Windows (`wmp-engine/src/drives/other.rs`), and each
platform's hardware decoder. The Windows checks still to run are in the handoff list in
[docs/RUST-PORT.md](docs/RUST-PORT.md).

## Known limits

- **Blu-ray Java menus** don't run. The disc plays its titles instead, and the window says so.
- **Sound outside the main stream** (a slideshow's music) isn't played.
- **Built-in sound is stereo.** Surround tracks are mixed down.
- **DVD subtitles** use FFmpeg's decoder; colour changes within a subtitle that the engine's own decoder handles aren't shown.
