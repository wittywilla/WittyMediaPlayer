#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer's native dependencies on Linux and macOS: its own minimal FFmpeg (and the
# encoders ripping uses), and libcdio with libcdio-paranoia for the drive helper (desktop profile),
# for this user only, nothing installed system-wide.
# Linux x86_64 or aarch64, macOS arm64 or x86_64.
#
#   bash scripts/setup-toolchain-unix.sh
#
# Needs from the system: a C and C++ compiler, make, NASM (x86_64 only), curl, xz, Python 3, pkg-config:
#   Debian or Ubuntu:  sudo apt install build-essential nasm curl xz-utils pkg-config python3 cmake ninja-build
#   macOS:             brew install cmake ninja nasm pkg-config xz autoconf automake libtool
# (CMake, Ninja, Meson, the autotools and gperf are fetched, pinned, where the system has none),
# plus clang/libclang for the Rust build's bindgen (apt: clang libclang-dev; macOS: Xcode tools).
# With WMP_FFMPEG_TEST_CODECS=1 (tests only, never a release) the system's libopenh264 is needed too
# (apt: libopenh264-dev, brew: openh264).
# Everything lands in WMP_TOOLCHAIN (default ~/.wittymediaplayer-toolchain-unix); delete that
# folder to remove it. The same FFmpeg as the Windows build: the component lists are
# scripts/ffmpeg-components.sh, with no network code and no disc-decryption library.
# Then build the player with FFMPEG_DIR=$WMP_TOOLCHAIN/ffmpeg-min (build-linux.sh and
# build-macos.sh do).
set -euo pipefail

# FFmpeg and the libraries inside it are scripts/build-ffmpeg.sh (pins in scripts/ffmpeg-libs.sh).
CDIO_VERSION=2.4.0
CDIO_SHA256=8e6a305f81e45a78b41ce696d34497cc208d97075469d7304c11a6d44bf006ac
PARANOIA_VERSION=10.2+2.0.2
PARANOIA_SHA256=186892539dedd661276014d71318c8c8f97ecb1250a86625256abd4defbf0d0c

OS="$(uname -s)"
case "$OS" in Linux|Darwin) ;; *) echo "This is the Linux and macOS toolchain." >&2; exit 1 ;; esac
case "$(uname -m)" in
  x86_64|amd64) ARCH=x86_64 ;;
  aarch64|arm64) ARCH=aarch64 ;;
  *) echo "No build for $(uname -m): x86_64 and aarch64 only." >&2; exit 1 ;;
esac
for tool in cc make curl xz; do
  command -v "$tool" >/dev/null || { echo "$tool is missing: see the top of this script for what to install." >&2; exit 1; }
done
[ "$ARCH" != x86_64 ] || command -v nasm >/dev/null || { echo "nasm is missing: FFmpeg's fast paths need it." >&2; exit 1; }
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-unix}"
mkdir -p "$T/downloads" "$T/src"
JOBS="$(nproc 2>/dev/null || sysctl -n hw.ncpu)"

fetch() { # <url> <file> <sha256>
  local out="$T/downloads/$2"
  [ -s "$out" ] || curl -fsSL --retry 5 --retry-all-errors -o "$out" "$1"
  echo "$3  $out" | { if command -v sha256sum >/dev/null; then sha256sum -c --quiet -; else shasum -a 256 -c --quiet -; fi; } || { echo "$2 is not the file this script expects; stopping." >&2; exit 1; }
}

untar() { rm -rf "$T/src/$1"; tar -xf "$T/downloads/$2" -C "$T/src"; }

# FFmpeg: every reader it has and can be given, no network code, no disc library, and the encoders copying CDs
# needs; shared libraries, so anyone can replace them. Everything lands in $T/ffmpeg-min.
. "$HERE/scripts/ffmpeg-components.sh"
WMP_TOOLCHAIN="$T" WMP_FFMPEG_KIND=player WMP_FFMPEG_PREFIX="$T/ffmpeg-min" bash "$HERE/scripts/build-ffmpeg.sh"

# libcdio and libcdio-paranoia (GPL-3.0-or-later), for the drive helper witty-cd-drive only: a program of its own,
# which they are linked into statically (scripts/build-cd-drive.sh), so nobody installs anything. The store profile
# ships no helper, so it needs neither.
if [ "$WMP_FFMPEG_PROFILE" = desktop ]; then
  C="$T/cdio"
  if [ ! -f "$C/lib/libcdio_paranoia.a" ] || [ "$(cat "$C/.built-with" 2>/dev/null)" != "$CDIO_VERSION $PARANOIA_VERSION" ]; then
    fetch "https://github.com/libcdio/libcdio/releases/download/$CDIO_VERSION/libcdio-$CDIO_VERSION.tar.bz2" "libcdio-$CDIO_VERSION.tar.bz2" "$CDIO_SHA256"
    fetch "https://github.com/libcdio/libcdio-paranoia/releases/download/release-${PARANOIA_VERSION/+/%2B}/libcdio-paranoia-$PARANOIA_VERSION.tar.bz2" "libcdio-paranoia-$PARANOIA_VERSION.tar.bz2" "$PARANOIA_SHA256"
    rm -rf "$C"
    untar "libcdio-$CDIO_VERSION" "libcdio-$CDIO_VERSION.tar.bz2"
    untar "libcdio-paranoia-$PARANOIA_VERSION" "libcdio-paranoia-$PARANOIA_VERSION.tar.bz2"
    (cd "$T/src/libcdio-$CDIO_VERSION" && ./configure --prefix="$C" --libdir="$C/lib" --disable-shared --enable-static --with-pic \
        --disable-cxx --disable-example-progs --disable-cddb --disable-vcd-info \
        --without-cd-drive --without-cd-info --without-cd-read --without-iso-info --without-iso-read \
      && make -j"$JOBS" && make install) >"$T/cdio-build.log" 2>&1 || { tail -30 "$T/cdio-build.log"; exit 1; }
    (cd "$T/src/libcdio-paranoia-$PARANOIA_VERSION" && PKG_CONFIG_PATH="$C/lib/pkgconfig" ./configure --prefix="$C" --libdir="$C/lib" \
        --disable-shared --enable-static --with-pic --disable-example-progs \
      && make -j"$JOBS" && make install) >>"$T/cdio-build.log" 2>&1 || { tail -30 "$T/cdio-build.log"; exit 1; }
    printf '%s' "$CDIO_VERSION $PARANOIA_VERSION" >"$C/.built-with"
  fi
fi

echo "Toolchain ready in $T"
