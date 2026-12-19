# Licences

WittyMediaPlayer is GNU GPL v3.0 or later ([LICENSE](../LICENSE), [NOTICE](../NOTICE)). This page says what each part is
under and how the third-party licences are gathered.

## The workspace's crates

Every crate takes its licence from the workspace (`license.workspace = true` in its `Cargo.toml`), so one line in the root
`Cargo.toml` is the whole list for our own code.

| Crate | Licence |
|---|---|
| `wittymediaplayer` | GPL-3.0-or-later |
| `wmp-core` | GPL-3.0-or-later |
| `wmp-engine` | GPL-3.0-or-later |
| `wmp-media` | GPL-3.0-or-later |
| `wmp-visual` | GPL-3.0-or-later, with WittyVisualizer's effects under AGPL-3.0-or-later (below) |
| `wmp-updater` | GPL-3.0-or-later |
| `wmp-uninstall` | GPL-3.0-or-later |

## WittyVisualizer's effects: AGPL notice

The effect files and shaders in `crates/wmp-visual/effects` and `crates/wmp-visual/shaders` come from
[WittyVisualizer](https://github.com/wittywilla/WittyVisualizer), "developed by WittyWilla" as part of the WittyMediaServer
project, and are licensed under the GNU Affero General Public License v3.0 or later. Its notice is kept in
[`crates/wmp-visual/NOTICE-WittyVisualizer`](../crates/wmp-visual/NOTICE-WittyVisualizer): if you redistribute the player or
build on it, keep that attribution in a NOTICE file, in documentation, or in an About display. The disc libraries the
player links (WittyDVD, WittyBluray, WittyCD, WittyDisc, WittyModule) are AGPL-3.0-or-later too, as WittyMediaServer is.
The combined program is distributed under GPL-3.0-or-later with those parts' AGPL terms honoured; the source of every
release is public.

## Third-party licences

- **Rust crates.** `bash scripts/licenses.sh` prints every crate in `Cargo.lock` with its version, licence and where it
  comes from, as a Markdown table, using `cargo metadata --locked` only (nothing beyond crates.io, which `cargo fetch`
  already needs). `bash scripts/licenses.sh --check` fails if a crate has no licence or one outside the list the script
  names (open-source licences compatible with GPL-3.0-or-later). It is not a CI step: the workspace depends on git repositories (WittyMediaClient, WittyModule), so it needs GitHub as well as crates.io. A crate's own licence text travels in its
  source, which `cargo` keeps in the registry.
- **FFmpeg** (today an LGPL build; see "FFmpeg's licence profiles" below), and the codecs inside it (LAME, Opus, Vorbis, Ogg), zlib, and the
  GCC and mingw-w64 runtimes: [`licenses/THIRD-PARTY.txt`](../licenses/THIRD-PARTY.txt) gives each one's licence and source,
  and `licenses/` carries the full GPL, LGPL and AGPL texts. A copy of FFmpeg's source goes with each release.
- **VLC and libVLC** are never shipped; the player only loads them from the viewer's own installation (LGPL 2.1 or later).

## FFmpeg's licence profiles

`scripts/ffmpeg-components.sh` has a switch, `WMP_FFMPEG_PROFILE`, which the toolchain scripts and the package checks read:

| Profile | For | May carry |
|---|---|---|
| `desktop` (the default) | The installer, the portable zip, the AppImage and the dmg that `release.yml` builds. The player is GPL-3.0-or-later. | LGPL parts, and GPL parts of FFmpeg. |
| `store` | App stores, whose terms don't take GPL. | LGPL parts only. |

No GPL part is switched on yet, so both profiles build the same LGPL FFmpeg today. `--enable-nonfree` is refused in every profile.
The guard sits in three places, so a change can't slip past one of them:

1. **Before configure** (`ffmpeg_guard_flags`): any flag that makes FFmpeg non-free stops the build, and in the store profile so does any
   GPL-only flag (`--enable-gpl`, `--enable-libx264`, and so on).
2. **After configure** (`ffmpeg_guard_configured`): FFmpeg's own `config.h` is read, because a flag can switch on a GPL part by itself.
3. **On the built package** (`scripts/check-third-party.sh`, run by each `check-package*.sh` and again on the installed package by the release
   workflow's clean-machine jobs): the configure line and the licence string inside `avcodec` are read. Non-free fails everywhere; GPL fails in
   the store profile. The profile is part of what a built FFmpeg is stamped with, so changing it rebuilds FFmpeg.

## The third-party list

`licenses/THIRD-PARTY.tsv` is the list a program can read: name, version, SPDX-style licence, source address, how it is linked, and the flag or
files that show it. `licenses/THIRD-PARTY.txt` is the one for people, with the full texts. `scripts/check-third-party.sh` makes the package keep
the first one honest:

- every library file in the package is named by a row, and the FFmpeg libraries the list names are there;
- the libraries built into FFmpeg (the `--enable-lib*` flags it was configured with, and zlib) are exactly the rows marked `ffmpeg-static`,
  no more and no fewer.

So adding an encoder library to the build without adding its row (and its licence text) fails the build.

Rows marked `cross-static` and `cross-sysroot` are for the builds `scripts/setup-toolchain-cross.sh` makes for other systems (iPhone, iPad,
Apple TV, Android, FreeBSD, Windows on ARM): what each one links in, or only compiles against. The iPhone, iPad, Apple TV and Android
builds are always the store profile (LGPL only), whatever the environment says. iPhone, iPad and Apple TV link FFmpeg statically, so the
apps built on them ship a relink kit (the app as a static library without FFmpeg, and how to link it again); `ffmpeg-sys-next` links
FFmpeg `static:-bundle` there for that (vendor/ffmpeg-sys-next/PATCH.md).

## Relinking, and what ships with the program

The player links FFmpeg's libraries dynamically (`avcodec`, `avformat`, `avutil`, `swresample`, `swscale` as DLLs, `.so` files and `.dylib`
files in the package), so anyone can replace them with their own build of the same FFmpeg version: that is what the LGPL asks for the program
itself, and no object files of the player are needed. LAME (LGPL), Opus, Vorbis, Ogg and zlib are built *into* those FFmpeg libraries, so
changing one means rebuilding `avcodec`. Each release therefore carries, beside the package, `WittyMediaPlayer-<version>-third-party-source.zip`
(Windows) and `WittyMediaPlayer-<version>-<linux|macos>-third-party-source.tar.gz`: the source tarballs of FFmpeg, LAME, Opus, libvorbis and libogg,
and `how-ffmpeg-was-configured.txt`, which is `scripts/ffmpeg-components.sh` and the exact `configure` line. With those, `scripts/setup-toolchain.sh`
(or `-unix.sh`) rebuilds the same libraries. The libraries' source is public and unchanged apart from how the Windows build links them.

## The clean-machine check

`release.yml` builds each package and then, on a fresh runner that has only the package, runs `scripts/test/smoke-package.sh`: it installs the package
as a person would (the MSI with `msiexec /qn` to a temporary folder, and the portable zip; the AppImage unpacked and also run as itself; the dmg
mounted and the app copied out), checks that every library the programs load comes from the package (Linux `ldd` and run path, macOS `otool -L`,
Windows imports), allowing only the system's base libraries by name, runs `scripts/check-third-party.sh`, and then runs
`wittymediaplayer --self-test tests/fixtures/smoke.mkv`. That plays the clip headless on the null sink (no window, no sound, no audio device), and
passes when it decodes pictures and the sound moves the clock. The clip is made by our own FFmpeg (`crates/wmp-media/tests/fixture.rs`).
