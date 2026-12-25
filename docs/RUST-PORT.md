# WittyMediaPlayer in Rust (0.10.0-alpha): decisions, gaps and build facts

WittyMediaPlayer is one Cargo workspace in Rust (`crates/`), with no Qt, no C++, no CMake and no Go. Its engines are
WittyDisc's crates and WittyDVD and WittyBluray, linked into the disc helper. The rest of the design is in
[DESIGN.md](DESIGN.md).

## Decisions

Each was made without waiting, as the owner asks; each can change.

3. **The disc engines are the ones the player was built with; newer engines come as a player update.** The Disc
   modules page shows the built-in WittyDVD, WittyBluray and WittyCD versions, and **Look for updates now** (and the
   start-up check, off by default) asks GitHub for a newer signed player release. There are no per-module downloads,
   no "Go back to the previous version" and no automatic rollback any more. *Why:* the Rust engines ship with the
   player, and the API 7 modules speak HTTP routes, not the old helper protocol, so a downloaded engine would need
   native code loaded at run time (unsafe and different on every platform) or a protocol that no longer exists.
   Going back to an older version also breaks the owner's rule against supporting older module versions. The
   feature behind MPL-046 to MPL-049, "the player gets newer disc engines without waiting", now arrives through the
   player's own update channel.

## Build facts

- One FFmpeg: 9.1. The release scripts and CI build FFmpeg 9.1; `wmp-media`'s build script refuses anything older.
- `scripts/setup-toolchain*.sh` builds the minimal FFmpeg (`--disable-network`, no libbluray, libdvdread or libdvdnav); `scripts/check-package*.sh` checks the package.
- `ffmpeg-sys-next` is vendored (`vendor/ffmpeg-sys-next`, `[patch.crates-io]`); `PATCH.md` has the diff.
- Windows: `bash scripts/setup-toolchain.sh` once, then `bash scripts/build-windows.sh`, in an MSYS2 MINGW64 shell.
- Cross builds: `scripts/setup-toolchain-cross.sh <Rust target>` for iOS, tvOS, Android, FreeBSD and Windows on ARM.

## Disc sandbox (`wmp-sandbox`)

`crates/wmp-sandbox` starts a helper executable as a limited child with stdin, stdout and stderr pipes. The disc helper, `wmp-disc-helper`, runs under it, so a damaged disc that aborts, overflows its stack or eats memory ends the helper, not the window.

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

## VA-API hardware decoding in the Linux package

The Linux FFmpeg is built with `--enable-vaapi` and the VA-API hwaccels (`VAAPI_HWACCELS` in `scripts/ffmpeg-components.sh`: H.263, H.264, HEVC, MPEG-2,
MPEG-4, VC-1, VP8, VP9, WMV3, AV1, VVC). `scripts/setup-toolchain-unix.sh` builds libva 2.24.1 itself (pinned, checksummed, MIT; shared, no X11, GLX or
Wayland backend) with libdrm 2.4.134 built static inside libva-drm (Meson 1.12.1 only builds it), so the AppImage carries `libva.so.2` and `libva-drm.so.2`
in `usr/lib` and needs nothing from the computer but the kernel's DRM interface. The VA *drivers* (iHD, i965, radeonsi, nouveau) stay the system's, like
the GPU drivers: libva's built-in driver path is `/usr/lib/<multiarch>/dri:/usr/lib64/dri:/usr/lib/dri`, and `LIBVA_DRIVERS_PATH` still overrides it.
With no GPU or no driver `av_hwdevice_ctx_create` fails and `wmp-media` plays in software, with `hw_note` saying why.

Checks: `check-package-linux.sh` (the `*_vaapi` hwaccels are in libavcodec; libva and libva-drm need only libc and each other and carry no build-folder run
path), `smoke-package.sh` (both resolve inside the package, libva searches the three system driver folders, and `--self-test --hardware` plays the clip,
in software with the reason on a GPU-less runner), and `the_release_ffmpeg_has_the_vaapi_hardware_decoders` in `wmp-media/tests/hardware.rs`.
`wittymediaplayer --self-test <clip> --hardware` asks for the hardware (offered to every codec) and its line ends `decoding=hardware|software hw_note="…"`.
The libva and libdrm source tarballs go in the third-party source archive; both are in `licenses/THIRD-PARTY.tsv` and `THIRD-PARTY.txt`.

## NVDEC in the Linux package

The order on Linux is VA-API (NVIDIA's own driver has none), then NVDEC, then software; Vulkan video stays for HEVC, VP9 and AV1 on other drivers and
never for H.264. The player's FFmpeg has `--enable-ffnvcodec --enable-nvdec` and the `*_nvdec` hwaccels (`NVDEC_HWACCELS`), built from nv-codec-headers
(MIT, pinned in `scripts/ffmpeg-libs.sh`) with no CUDA toolkit, libnpp or non-free switch. `libcuda.so.1` and `libnvcuvid.so.1` are the driver's, loaded
when the device starts. A card that refuses a video (size, profile, no session left) or stops half way hands over to the software decoder.
On a machine with such a card, `WMP_COMPARE_CLIPS=<folder> cargo test -p wmp-media --test hardware` compares every picture of every clip there with
software.

## Tests that need a real library

Each has a switch; with it set the test fails instead of skipping when the library is missing, and without it nothing changes.
CI sets them, on machines where it installs the real pieces.

| Switch | What runs for real | Where |
|---|---|---|
| `WMP_REQUIRE_GPU=1` | the five `wmp-visual` GPU tests on a real Vulkan or Direct3D 12 device | Linux CI (mesa lavapipe, `mesa-vulkan-drivers`), Windows CI (WARP), the PC's WSL (llvmpipe) |
| `WMP_REQUIRE_JAVA=1` | `the_packages_java_starts`: the runtime in `JAVA_HOME` is put where a package has it, and has to be found and start there | CI on all three systems (`scripts/java-runtime.sh` makes it) |
| `WMP_REQUIRE_ENCODERS=mp3,opus,vorbis,flac,h264` | `every_format_encodes` for each named format; the H.264 clip the hardware tests make with libopenh264 | CI on all three systems (the toolchain builds LAME, Opus and Vorbis from source; libopenh264 comes from apt, brew or MSYS2 and joins the test FFmpeg only under `WMP_FFMPEG_TEST_CODECS=1`, never a release) |

Hardware decoding leaves a decoder that stops mid-stream (errors, no pictures, a picture left in ordinary memory, a failed copy out of graphics memory): the video thread starts a software decoder from the last keyframe, drops what was already shown and sets `hw_note`; `HwTest::fail_after_frames` tests it (a software decoder stands in where there is no hardware). What is offered is chosen per picture from `avcodec_get_hw_config` and the device's frame constraints: H.264 8-bit, HEVC/VP9/AV1 8 and 10-bit (10-bit comes out as P010), MPEG-2 and VC-1 above SD. FFV1 is the never-hardware check.

H.264 hardware decoding (`wmp-media/tests/hardware.rs`) uses real hardware where the machine has a decoder, and a forced failure falls back to software. It skips where the FFmpeg has no libopenh264 (the PC's WSL FFmpeg has none, and cmake is not installed there to build the test one).

Time is injected: `wmp_media::Clock` (now and wait) is what the player's wall clock, the state ticker (four updates a second, a stall after more than a second) and the null sink's real-time pacing read, through the audio output (`AudioOutput::clock`). Production is `SystemClock` (one `Instant::now()` to read, the condition variable's own timed wait, no extra thread); `NullSink::with_clock` takes a `ManualClock` that moves only when a test says (`common::run` moves it a step at a time, once the sound for the step is queued and the picture has reached the clock; a wait on the clock names the time it was decided on, so no move can be missed). `state.rs`, the pause, stop and music tests of `player.rs` and the unit tests of the wall clock, `StallWatch` and the null sink therefore check "2x ends in half the time", "4 Hz at most" and "a stall after exactly 1 s" without waiting and without tolerances for load. The few tests that need the system's clock are in `tests/strict_timing.rs` (a 5 s clip ends within 5.3 s, 2x within 2.7 s, four updates a second): skipped unless `WMP_STRICT_TIMING=1`, and run last and one at a time (`--test-threads=1`) as a CI step on each system.

Still skipped, and why: the `#[ignore]`d real-disc tests (`WITTY_TEST_DVD`, `WITTY_TEST_BD`) need a real, unencrypted disc; no Java in the PC's WSL; no hardware video decoder in WSL (so the MPEG-2 and H.264 tests play in software there, as designed).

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
