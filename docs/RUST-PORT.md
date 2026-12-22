# WittyMediaPlayer in Rust (0.10.0-alpha)

WittyMediaPlayer was a Qt 6 window in C++ (`src/`, about 16,000 lines) and a Go helper and updater (`engine/`, about
7,000 lines). For 0.10.0 it is one Cargo workspace in Rust, with no Qt, no C++, no CMake and no Go. Nothing the old
player did is missing; how it looks may change. The parity list is the `## WittyMediaPlayer` section of
WittyMediaServer's `docs/plans/parity/discs-player.md` (rows MPL-001 to MPL-100), with a Rust test for each row.

## The crates

| Crate | What it is | Was |
|---|---|---|
| `wittymediaplayer` | The window and the command line (`--version`, `--self-test`) | `src/ui`, `src/sdui`, `src/main.cpp`, `engine/main.go` (flags) |
| `wmp-core` | What the window knows without drawing: settings, recent list, themes and import, keys, menus, control bar, remote, subtitles, disc memory and guide, extent reader, rip names, CD formats | `src/ui/theme.cpp`, `src/disc`, `src/media/extentreader.cpp`, parts of `src/ui` and `src/cd` |
| `wmp-engine` | Discs: classification, fingerprints, the disc engines behind a guard, SDUI pages, drives, imaging, CD reading and copying | `engine/internal/*`, `engine/cdmain.go`, `engine/main.go` (helper) |
| `wmp-media` | Playback (FFmpeg, audio out), CD streams and the rip encoders | `src/media`, `src/cd/audioencoder.cpp`, `src/cd/cdripper.cpp` |
| `wmp-visual` | The visualizer: WittyVisualizer v0.3.0's eighteen effects (the old README said seventeen), four processor-drawn styles, spectrum, flash limiter | `src/visual`, WittyVisualizer's player part |
| `wmp-updater` | `wittymediaplayer-updater`: the only program with network code | `engine/cmd/wittymediaplayer-updater`, `engine/internal/cdlookup` |
| `wmp-disc-helper` | The program that reads discs, apart from the window | `engine/main.go` (helper) |
| `wmp-sandbox` | Starts a program under memory, network and process limits | new |
| `wmp-winres` | The Windows icon, manifest and version details of each program | `.rc` files |
| `wmp-uninstall` | `wittymediaplayer-uninstall` | `engine/cmd/wittymediaplayer-uninstall`, `engine/internal/uninstall` |

## Decisions

Each was made without waiting, as the owner asks; each can change.

1. **The window is built on WittyMediaClient's crates** (`witty-shell`, `witty-scene`, `witty-paint`, `witty-text`,
   `witty-page`), pinned by commit. *Why:* the player then looks and behaves like the client on every platform, and
   its SDUI pages are laid out by the same WittyScreens code as the client's. Qt goes.
2. **Disc code runs in a program of its own, `wmp-disc-helper`** (see "Discs" below). The engines (`witty-dvd`,
   `witty-bluray`, on WittyDisc's crates) are linked into it, under memory and network limits; the window asks it in
   frames. A crash, a stack overflow, too much memory or a hang costs that disc and not the window. *Why:* a panic can
   be caught inside one process, a stack overflow or an abort can't, and a disc is a stranger's data. Audio CDs, CD
   images and the pages stay in the window.
3. **The disc engines are the ones the player was built with; newer engines come as a player update.** The Disc
   modules page shows the built-in WittyDVD, WittyBluray and WittyCD versions, and **Look for updates now** (and the
   start-up check, off by default) asks GitHub for a newer signed player release. There are no per-module downloads,
   no "Go back to the previous version" and no automatic rollback any more. *Why:* the Rust engines ship with the
   player, and the API 7 modules speak HTTP routes, not the old helper protocol, so a downloaded engine would need
   native code loaded at run time (unsafe and different on every platform) or a protocol that no longer exists.
   Going back to an older version also breaks the owner's rule against supporting older module versions. The
   feature behind MPL-046 to MPL-049, "the player gets newer disc engines without waiting", now arrives through the
   player's own update channel.
4. **`--helper` and `--watch-stdin` are gone, and so are the other 0.9 engine flags** (`--drives`, `--image`,
   `--cd-image`, `--cd-rip`, `--cd-stream`): 0.10.0 keeps no backwards compatibility and no Rust code ran them, the
   window calls the same functions itself. A copy started from the window runs on a thread and stops
   through a cancel flag instead of a closed stdin. The program keeps `--version` and `--self-test`. The stdout-protocol
   wrappers (`run_image`, `run_cd_image`, `run_cd_rip`, `run_cd_stream`, `drives_json`, `watch_stop`) are deleted;
   `run_image_with` and `run_cd_image_with` stay. *Why:* nothing else calls them.
5. **Decoding is FFmpeg through `ffmpeg-next`** (`avcodec`, `avformat`, `avfilter` for the speed control, `swresample`, `swscale`), opened with a
   protocol whitelist of `file` and the player's own byte reader, so nothing can reach the network even with a
   system FFmpeg. Release builds use the minimal FFmpeg from `scripts/setup-toolchain*.sh` (`--disable-network`, no
   libbluray, libdvdread or libdvdnav), which `scripts/check-package*.sh` checks. Hardware decoding: VideoToolbox,
   D3D11VA, VA-API where present, with software otherwise. *Why:* the same promises as before, MPL-093 and MPL-097.
   The client's `witty-player` (libmpv, AVPlayer) can't read a disc's byte extents or hand samples to the
   visualizer and the encoders, so the player keeps its own playback.
6. **Sound goes out through `cpal`**; tests use a null sink and never open a sound device. On Linux it speaks to the
   sound server (PulseAudio, or PipeWire by the same protocol) over its socket, with ALSA where there is none. A device
   that goes away is replaced by the system's next one.
7. **The visualizer draws with wgpu** (WittyVisualizer's GLSL through naga) with a processor fallback, and stops
   entirely while it is hidden.
8. **Network code lives only in `wittymediaplayer-updater`** (`ureq` with rustls): GitHub for module updates,
   MusicBrainz and the Cover Art Archive for CD names, AccurateRip and CUETools for other people's copies (both through
   WittyCD's `wittycd-lookup`). The window starts it when a button says so. Tests check that
   no other crate has network crates or `std::net`. A second start of the player gives its files to the first over a
   socket or pipe on this computer (`witty_shell::handed_over`).
9. **Packages for Windows (MSI and portable ZIP), Linux (AppImage) and, new, macOS (a .app in a .dmg)** are built in CI.
10. **`ffmpeg-sys-next` is vendored** (`vendor/ffmpeg-sys-next`, `[patch.crates-io]`) with bindgen restricted to FFmpeg's own API.
    *Why:* unrestricted, it generates clang's AMX types on windows-gnu, which Rust rejects, and upstream has no hook. Drop it when upstream restricts bindgen; `PATCH.md` has the diff.

11. **Video reaches the window as the decoder's YUV planes, and the GPU does the colour and HDR tone mapping.**
    `wmp_media::VideoFrame` carries NV12 (8-bit 4:2:0), P010 (10-bit 4:2:0, and any HDR) or RGBA, plus `hdr` (PQ or HLG
    with BT.2020, and a peak in nits from the content light level or mastering display) and `full_range`; the window
    hands them to `witty_paint::Video`, whose shader (`video.wgsl`) converts and tone-maps, with `Video::to_rgba` on
    the CPU only where there is no GPU. swscale only changes layout and depth (never to RGBA for these), frames
    already in NV12 or P010 are copied plain, and everything else (RGB, palettes, other chroma) still becomes RGBA.
    The visualizer stays RGBA. *Why:* the RGBA conversion was the biggest per-frame CPU cost on weak PCs, and
    the tone map needs the HDR tags. *Checked:* the client's GPU path is verified on real hardware (Metal, NV12, P010
    and HDR, GPU equal to CPU), and the tests here make real 10-bit HDR10 and HLG streams (FFV1 in Matroska, BT.2020,
    PQ or HLG, mastering display and content light level) and check what our decoder reports. Not yet tried: an HDR
    stream from a real source decoded by our engine and watched on an HDR display; the test clips cover the metadata
    as far as it goes.

12. **No VLC: the player plays everything through its own engine (`wmp-media`, FFmpeg, vendored and bundled).** The
    optional libVLC backend (`wmp-media::vlc`, the "VLC libraries" setting and its folder, its credit lines, and the
    `libloading` dependency that loaded it) is removed, with the tests that only covered it. *Why:* the owner's rule: "I
    don't want to make users install VLC to use the software." No fallback, no setting, and no compatibility code
    (0.10.0 reads no older settings: an unknown key is not modelled). A disc title plays as
    `MediaSource::Stream` over its extents on the built-in engine, with its timeline for the title's time.

13. **Sound goes out on as many speakers as the device has (2 to 8), and surround stays surround.** The output opens the
    layout the system says the speakers have (`AudioOutput::channels`); only bare ALSA, which always says two, is tried at
    its widest first; a source with more than two channels is
    resampled to that layout (5.1 and 7.1 keep their channels) and mixed down only when the device has fewer. Mono and
    stereo sources play on the front pair and the other speakers stay silent: nothing is made up. *Why:* the owner's
    full-parity rule, once VLC (which played surround) was removed. *Checked:* `tests/surround.rs` reads each channel
    of a 6-channel test output while an in-process 5.1 clip plays (distinct tone per channel; a downmix to 2; a stereo
    clip leaves the other four silent). Not yet tried: a real 5.1 or 7.1 device.

- **One FFmpeg: 9.1.** The release scripts and CI build FFmpeg 9.1, and the player targets that line only (no backwards compatibility). wmp-media's build script reads the FFmpeg headers it builds against and refuses anything older than 9.1 with a plain message, rather than the code carrying version checks.

## Windows handoff

Checked on the Windows PC (x86_64-pc-windows-msvc, no sound, no disc drive), 2026-12-22, `disc-helper` 91cf764: every
workspace test passes, the disc helper's and the sandbox's included. CI does the same with x86_64-pc-windows-gnu, and
`release.yml` builds the MSI and the portable ZIP, installs them on a clean runner and plays a clip there.

What only a Windows machine with the hardware can still show:

- A real disc in a real drive: a DVD and a Blu-ray without copy protection, an audio CD (ideally scratched), one with a
  data track. `witty-cd-drive.exe` reads them; the tests use a stand-in.
- Speakers: a 5.1 or 7.1 device, and a headset pulled out while something plays (the sound should go on from the next
  device).
- Hardware decoding of 10-bit HDR film on an HDR display.
- Blu-ray Java menus through `wmp-disc-helper.exe`, with the Java in the package.

To build: `bash scripts/setup-toolchain.sh` once, then `bash scripts/build-windows.sh`, in an MSYS2 MINGW64 shell.

## Player state for the client

`wmp-media` gives a window everything the player's controls show as one value, with no UI in it, so the client draws the
player from it.

- `Player::state() -> PlayerState` (`Clone`, `Debug`, `PartialEq`): `position`, `duration`, `buffered`, `paused`, `status`,
  `speed`, `volume`, `audio_tracks` / `current_audio_track`, `subtitle_tracks` / `current_subtitle_track` /
  `current_subtitle_external`, `chapters` (`Vec<Chapter { start, end, title }>`, read from the file's chapters, on the
  disc's time for a disc title), `stalled`, `error` (the message of `Status::Failed`), `is_audio_only` and `title`.
  `buffered` is how many seconds past the position the file has been read (the demuxer's read-ahead, held back by the
  queue limits), never past the end. `stalled` is true when the player is playing, is not at the end, and for more than
  a second nothing new has been read, decoded or heard (a picture waiting for its time is not a stall).
- `Player::set_speed(f64)` (clamped to `MIN_SPEED` 0.25 .. `MAX_SPEED` 4.0, `Player::speed()` reads it): the clock, the
  picture's pacing and the sound follow. The sound goes through FFmpeg's `atempo` (libavfilter: `abuffer`, `atempo`,
  `abuffersink`, added to `scripts/ffmpeg-components.sh`, so the release FFmpeg now has `avfilter` and nothing else of it),
  so it keeps its pitch. The audio ring tags what it holds with how fast the media runs, so the audio clock stays in
  media time. A change plays again from where it is (a seek to the current position), so it is heard at once. A speed set
  before `open` applies to it. An FFmpeg without `atempo` leaves the sound at normal speed (and logs why).
- `Player::changed() -> u64` and `Player::set_waker(Fn() + Send + Sync)`: `changed` goes up on every change a window
  would show (open, stop, pause and resume, seek, speed, volume, tracks, chapters, the end, a failure, a stall starting or
  ending) and, while playing, when the position or read-ahead moved, checked four times a second at most (a small
  ticker thread per playing session). The waker is called after each bump, on the thread that made it, with no lock held:
  do little (wake the window's loop) and do not call the player's setters from it. A window sleeps until the waker fires,
  then reads `state()` and compares `changed()` to the last count it saw. New pictures are not counted: they arrive as
  `Event::Frame` and `latest_frame()`.
- Idle costs nothing: a player with nothing open, a paused one and one that has ended bump nothing and run no timer (the
  ticker sleeps with no timeout until playing again). Asking for what already is (pausing a paused player, the same
  volume or speed) bumps nothing. While paused, `buffered` is not refreshed by itself; it is read fresh by every
  `state()` call.
- Tests: `crates/wmp-media/tests/state.rs`.

## Disc sandbox (`wmp-sandbox`)

`crates/wmp-sandbox` starts a helper executable as a limited child with stdin, stdout and stderr pipes. The disc engines (DVD, Blu-ray, CD menus and reads) will run in one, so a damaged disc that aborts, overflows its stack or eats memory ends the helper, not the window. Nothing uses it yet.

API: `spawn(exe, args, &Limits { memory_bytes, no_network, cpu_seconds }) -> Child`; `Child::{stdin, stdout, close_stdin, wait_timeout, kill, id}`; `Exit::{Ok, Failed(code), Crashed(words)}` with words `aborted`, `stack overflow`, `out of memory`, `killed`, `used too much processor time`, `crashed (...)`. The child calls `enter_child_sandbox()` first thing in `main`.

| | Windows | Linux | macOS |
|---|---|---|---|
| Memory cap | Job object: per-process and job-wide commit limit; allocation fails | `RLIMIT_AS`; allocation fails | The child's allocator (`CappedAlloc`) refuses what would pass the cap; allocation fails. A watchdog in the parent also reads the child's footprint (`proc_pid_rusage`) every 50 ms, for memory taken in other ways, and kills it over the cap |
| Network | `no_network`: AppContainer with no capabilities (no `internetClient`), loopback included | `no_network`: seccomp filter denying `socket()` for every family and `io_uring_setup()` (`socketpair()` stays); needs `PR_SET_NO_NEW_PRIVS`, which is set | `no_network`: the child applies `(deny network*)` with `sandbox_init`; `spawn` fails unless the child confirms with a handshake line |
| Files | AppContainer: no user files, no writes; read and execute on the executable only (granted by changing its ACL). Without `no_network`: restricted token (privileges removed) at low integrity, which cannot write user files but can read them | not restricted (`NO_NEW_PRIVS` only; no Landlock yet); no core files | not restricted; no core files |
| One process | Job `ACTIVE_PROCESS` = 1 | not enforced (a child can fork) | not enforced |
| Parent dies / handle dropped | Job `KILL_ON_JOB_CLOSE` ends the child | `Drop` kills and reaps; a parent that is itself killed leaves the child (no `PDEATHSIG`) | same as Linux |
| Crash dialogs, desktop | `DIE_ON_UNHANDLED_EXCEPTION`; job UI limits (desktop, clipboard, handles, system parameters) | none to suppress | none |
| Processor time | job per-process user-time limit | `RLIMIT_CPU` | `RLIMIT_CPU` |
| Crash words from | exit code (`0xC00000FD` stack overflow, `0xC0000409` abort, memory codes), the child's stderr, job peak memory | signal, and the child's stderr (`has overflowed its stack`, `memory allocation of ... failed`) | same as Linux, plus the watchdog's out-of-memory flag |

Not enforced anywhere: the child can still read what its user can (outside Windows `no_network`); seccomp is for x86_64 and aarch64 only. Files next to the executable (DLLs) are not readable in the Windows AppContainer unless the caller grants them. The AppContainer profile `WittyMediaPlayer.DiscSandbox` is created once per user and left in place.

## C++ and CMake removed

`src/`, `tests/`, `CMakeLists.txt` and the unused `resources/themes` and `resources/tokens.json` (copies of what is now in `crates/wmp-core/themes`) are deleted; README, DESIGN and CLAUDE describe the Rust workspace, and `docs/LICENSES.md` lists the crates' licences. Every slot of `tests/tst_core.cpp` has a Rust test, `cdScreenMakesImage` (`cd_screen_makes_image`) and the three `engineClient*` slots (`engine_client_protocol`, `engine_client_helper_gone`, `engine_client_survives_its_helper_crashing`) included.

## Tests that need a real library

Each has a switch; with it set the test fails instead of skipping when the library is missing, and without it nothing changes.
CI sets them, on machines where it installs the real pieces.

| Switch | What runs for real | Where |
|---|---|---|
| `WMP_REQUIRE_GPU=1` | the five `wmp-visual` GPU tests on a real Vulkan or Direct3D 12 device | Linux CI (mesa lavapipe, `mesa-vulkan-drivers`), Windows CI (WARP), the PC's WSL (llvmpipe) |
| `WMP_REQUIRE_JAVA=1` | `java_is_optional`: the JDK in `JAVA_HOME` is taken as the Java for Blu-ray menus | CI on all three systems (`actions/setup-java`, Temurin 25) |
| `WMP_REQUIRE_ENCODERS=mp3,opus,vorbis,flac,h264` | `every_format_encodes` for each named format; the H.264 clip the hardware tests make with libopenh264 | CI on all three systems (the toolchain builds LAME, Opus and Vorbis from source; libopenh264 comes from apt, brew or MSYS2 and joins the test FFmpeg only under `WMP_FFMPEG_TEST_CODECS=1`, never a release) |

Hardware decoding leaves a decoder that stops mid-stream (errors, no pictures, a picture left in ordinary memory, a failed copy out of graphics memory): the video thread starts a software decoder from the last keyframe, drops what was already shown and sets `hw_note`; `HwTest::fail_after_frames` tests it (a software decoder stands in where there is no hardware). What is offered is chosen per picture from `avcodec_get_hw_config` and the device's frame constraints: H.264 8-bit, HEVC/VP9/AV1 8 and 10-bit (10-bit comes out as P010), MPEG-2 and VC-1 above SD. FFV1 is the never-hardware check.

H.264 hardware decoding (`wmp-media/tests/hardware.rs`) uses real hardware where the machine has a decoder, and a forced failure falls back to software. It skips where the FFmpeg has no libopenh264 (the PC's WSL FFmpeg has none, and cmake is not installed there to build the test one).

Time is injected: `wmp_media::Clock` (now and wait) is what the player's wall clock, the state ticker (four updates a second, a stall after more than a second) and the null sink's real-time pacing read, through the audio output (`AudioOutput::clock`). Production is `SystemClock` (one `Instant::now()` to read, the condition variable's own timed wait, no extra thread); `NullSink::with_clock` takes a `ManualClock` that moves only when a test says (`common::run` moves it a step at a time, once the sound for the step is queued and the picture has reached the clock; a wait on the clock names the time it was decided on, so no move can be missed). `state.rs`, the pause, stop and music tests of `player.rs` and the unit tests of the wall clock, `StallWatch` and the null sink therefore check "2x ends in half the time", "4 Hz at most" and "a stall after exactly 1 s" without waiting and without tolerances for load. The few tests that need the system's clock are in `tests/strict_timing.rs` (a 5 s clip ends within 5.3 s, 2x within 2.7 s, four updates a second): skipped unless `WMP_STRICT_TIMING=1`, and run last and one at a time (`--test-threads=1`) as a CI step on each system.

Still skipped, and why: the `#[ignore]`d real-disc tests (`WITTY_TEST_DVD`, `WITTY_TEST_BD`) need a real, unencrypted disc; no Java in the PC's WSL; no hardware video decoder in WSL (so the MPEG-2 and H.264 tests play in software there, as designed).

## The clean-machine package check

`release.yml` now has `smoke-windows` (MSI and portable zip), `smoke-linux` (AppImage) and `smoke-macos` (dmg) jobs, each on a fresh runner that
downloads only its package and runs `scripts/test/smoke-package.sh`: where the programs load libraries from, the third-party list against what is
linked, no disc-decryption file or configure flag, Windows imports against an allowlist, then `wittymediaplayer --self-test tests/fixtures/smoke.mkv`
(headless, null sink, no sound). `publish` needs all three. FFmpeg has a licence profile (`WMP_FFMPEG_PROFILE=desktop|store`, `docs/LICENSES.md`).
It runs on a tag or by hand, not in `ci.yml`: it needs three full FFmpeg builds.

## Other systems: cross builds and their hardware decoders

`scripts/setup-toolchain-cross.sh <Rust target>` builds the player's FFmpeg for iPhone and iPad (`aarch64-apple-ios`, `-sim`), Apple TV
(`aarch64-apple-tvos`, `-sim`), Android (`aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`), FreeBSD
(`x86_64-unknown-freebsd`) and Windows on ARM (`aarch64-pc-windows-msvc`), with `ffmpeg-components.sh`'s lists and guards. Apple's are made
on macOS with Xcode; the rest on Linux, with what the script fetches by checksum (Android NDK r29 unless `ANDROID_NDK_HOME` points at one,
FreeBSD 14.5's base system as the sysroot, llvm-mingw for Windows on ARM). It prints `export` lines (the sysroot for bindgen, FreeBSD's
linker) and the folder for `FFMPEG_DIR`.

Hardware decoding there (`ff.rs`): VideoToolbox on every Apple system, iOS and tvOS included (they used to fall into the VA-API arm).
Android uses MediaCodec through FFmpeg's own decoders (`h264_mediacodec`, `hevc_mediacodec`, VP8, VP9, AV1, MPEG-2, MPEG-4), opened by name
(`hw_decoder`) for what `worth_it` sends to the hardware, through the same `offered_for` check; with no surface in the device the pictures
come in ordinary memory (NV12 and the like), so `HW_FRAMES_IN_MEMORY` tells the video thread not to expect surfaces, and the mid-stream
fallback to software works as on the others. MediaCodec runs on the NDK's AMediaCodec (FFmpeg picks it when no Java VM is set), so no JNI
hookup is needed. FreeBSD decodes in software: VA-API there would need libva bundled, as the Linux package does, which the cross build doesn't
yet. Sound: cpal from its main line (pinned by commit) for Core Audio on tvOS and OSS on FreeBSD, which its 0.18 release lacks.

## Optical drives: the helper `witty-cd-drive`

The drives are read by WittyDisc's helper program, not by the player: `wmp_engine::drives::Helper` starts
`witty-cd-drive` from the player's own folder (never from `PATH` or a system folder) when a drive is first needed and
speaks `witty-disc-drive`'s messages to it on its stdin and stdout. It stays while a disc is in use, is ended after 20
seconds with nothing to do and when the player closes, and after it dies or hangs the next request starts another.
Drive lists, an audio CD's contents and sectors, a data disc's sectors (Windows imaging), the protection a drive
reports and the tray all go through it; only mount points and drive letter types are asked of the system.

On Linux and macOS it holds libcdio and libcdio-paranoia (GPL-3.0-or-later), linked statically, so nothing is
installed. `scripts/build-cd-drive.sh` builds it from the pinned WittyDisc commit; every package carries it but
the Linux and macOS store ones (libcdio is GPL; on Windows the helper uses only the system's calls). The helper
sends no word when a disc goes in or out, so the list is read when it is shown, and a disc taken out while in use is found by the next read.

## Discs: the helper `wmp-disc-helper`

The DVD and Blu-ray engines never run in the window. `wmp_engine::remote` starts `wmp-disc-helper` from the player's
own folder for each folder, image or drive that may hold a disc, and asks it in `witty-disc-wire` frames on its stdin
and stdout; a chapter's picture gets a helper of its own. A plain file starts none. An abort, a stack overflow, too much
memory or no answer ends the helper: the viewer is told that the disc may be damaged, and the next disc has a new one.

`wmp-sandbox` holds it down. Memory: 1 GB (2 GB where Java may run for a Blu-ray's menus; on Linux the limits are on
address space, so 4 and 16 GB). Linux and macOS: no network, enforced by the system. Windows: low integrity, so it reads
the viewer's files and writes none but Java's folder, and may start no program unless Java may run (then four processes
in all). Windows can only take the network from a program by taking the viewer's files too (an AppContainer), so there
"no network" rests on the helper having no network code, which a test checks. Elsewhere it can still write as the viewer.

`crates/wmp-disc-helper/tests/helper.rs` runs it with engines that crash on purpose (`--features test-engines`), and the
packaged program's `--self-test` starts the packaged one.

## VA-API hardware decoding in the Linux package

The Linux FFmpeg is built with `--enable-vaapi` and the VA-API hwaccels (`VAAPI_HWACCELS` in `scripts/ffmpeg-components.sh`: H.263, H.264, HEVC, MPEG-2,
MPEG-4, VC-1, VP8, VP9, WMV3, AV1, VVC). `scripts/setup-toolchain-unix.sh` builds libva 2.24.1 itself (pinned, checksummed, MIT; shared, no X11, GLX or
Wayland backend) with libdrm 2.4.134 built static inside libva-drm (Meson 1.13.1 only builds it), so the AppImage carries `libva.so.2` and `libva-drm.so.2`
in `usr/lib` and needs nothing from the computer but the kernel's DRM interface. The VA *drivers* (iHD, i965, radeonsi, nouveau) stay the system's, like
the GPU drivers: libva's built-in driver path is `/usr/lib/<multiarch>/dri:/usr/lib64/dri:/usr/lib/dri`, and `LIBVA_DRIVERS_PATH` still overrides it.
With no GPU or no driver `av_hwdevice_ctx_create` fails and `wmp-media` plays in software, with `hw_note` saying why.

Checks: `check-package-linux.sh` (the `*_vaapi` hwaccels are in libavcodec; libva and libva-drm need only libc and each other and carry no build-folder run
path), `smoke-package.sh` (both resolve inside the package, libva searches the three system driver folders, and `--self-test --hardware` plays the clip,
in software with the reason on a GPU-less runner), and `the_release_ffmpeg_has_the_vaapi_hardware_decoders` in `wmp-media/tests/hardware.rs`.
`wittymediaplayer --self-test <clip> --hardware` asks for the hardware (offered to every codec) and its line ends `decoding=hardware|software hw_note="…"`.
The libva and libdrm source tarballs go in the third-party source archive; both are in `licenses/THIRD-PARTY.tsv` and `THIRD-PARTY.txt`.
