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
# Needs a C compiler, make, CMake, Ninja, NASM (x86_64 only), curl and xz, from the system:
#   Debian or Ubuntu:  sudo apt install build-essential cmake ninja-build nasm curl xz-utils pkg-config
#   macOS:             brew install cmake ninja nasm pkg-config xz
# plus clang/libclang for the Rust build's bindgen (apt: clang libclang-dev; macOS: Xcode tools).
# With WMP_FFMPEG_TEST_CODECS=1 (tests only, never a release) the system's libopenh264 is needed too
# (apt: libopenh264-dev, brew: openh264).
# Everything lands in WMP_TOOLCHAIN (default ~/.wittymediaplayer-toolchain-unix); delete that
# folder to remove it. The same FFmpeg as the Windows build: the component lists are
# scripts/ffmpeg-components.sh, with no network code and no disc-decryption library.
# Then build the player with FFMPEG_DIR=$WMP_TOOLCHAIN/ffmpeg-min (build-linux.sh and
# build-macos.sh do).
set -euo pipefail

FFMPEG_VERSION=8.1
FFMPEG_SHA256=b072aed6871998cce9b36e7774033105ca29e33632be5b6347f3206898e0756a
ZLIB_VERSION=1.3.1
ZLIB_SHA256=9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23
OGG_VERSION=1.3.5
OGG_SHA256=0eb4b4b9420a0f51db142ba3f9c64b333f826532dc0f48c6410ae51f4799b664
VORBIS_VERSION=1.3.7
VORBIS_SHA256=0e982409a9c3fc82ee06e08205b1355e5c6aa4c36bca58146ef399621b0ce5ab
OPUS_VERSION=1.5.2
OPUS_SHA256=65c1d2f78b9f2fb20082c38cbe47c951ad5839345876e46941612ee87f9a7ce1
LAME_VERSION=3.100
LAME_SHA256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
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
for tool in cc make cmake ninja curl xz; do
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
  [ -s "$out" ] || curl -fsSL --retry 3 -o "$out" "$1"
  echo "$3  $out" | { if command -v sha256sum >/dev/null; then sha256sum -c --quiet -; else shasum -a 256 -c --quiet -; fi; } || { echo "$2 is not the file this script expects; stopping." >&2; exit 1; }
}

# zlib and what copying CDs encodes with (LAME is LGPL; Opus, Vorbis and Ogg are BSD), as
# static libraries inside FFmpeg's own, which stay replaceable as a whole.
P="$T/ffmpeg-min"
mkdir -p "$P/include" "$P/lib"
untar() { rm -rf "$T/src/$1"; tar -xf "$T/downloads/$2" -C "$T/src"; }
if [ ! -f "$P/lib/libz.a" ]; then
  fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256"
  untar "zlib-$ZLIB_VERSION" "zlib-$ZLIB_VERSION.tar.gz"
  (cd "$T/src/zlib-$ZLIB_VERSION" && CFLAGS="-O2 -fPIC" ./configure --static --prefix="$P" >/dev/null && make -s -j"$JOBS" install >/dev/null)
fi
if [ ! -f "$P/lib/libmp3lame.a" ] || [ ! -f "$P/lib/libopus.a" ] || [ ! -f "$P/lib/libvorbisenc.a" ]; then
  fetch "https://downloads.xiph.org/releases/ogg/libogg-$OGG_VERSION.tar.gz" "libogg-$OGG_VERSION.tar.gz" "$OGG_SHA256"
  fetch "https://downloads.xiph.org/releases/vorbis/libvorbis-$VORBIS_VERSION.tar.gz" "libvorbis-$VORBIS_VERSION.tar.gz" "$VORBIS_SHA256"
  fetch "https://github.com/xiph/opus/releases/download/v$OPUS_VERSION/opus-$OPUS_VERSION.tar.gz" "opus-$OPUS_VERSION.tar.gz" "$OPUS_SHA256"
  fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" "lame-$LAME_VERSION.tar.gz" "$LAME_SHA256"
  build_cmake() { # <folder> <extra args>
    local src="$T/src/$1"; shift
    cmake -S "$src" -B "$src/b" -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
      -DCMAKE_INSTALL_PREFIX="$P" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$P" -DCMAKE_POLICY_VERSION_MINIMUM=3.5 "$@" >"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
    cmake --build "$src/b" --target install >>"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
  }
  for a in "libogg-$OGG_VERSION" "libvorbis-$VORBIS_VERSION" "opus-$OPUS_VERSION" "lame-$LAME_VERSION"; do untar "$a" "$a.tar.gz"; done
  build_cmake "libogg-$OGG_VERSION" -DINSTALL_DOCS=OFF
  build_cmake "libvorbis-$VORBIS_VERSION" -DOGG_ROOT="$P"
  build_cmake "opus-$OPUS_VERSION" -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF
  # LAME: only the library, from its own configure.
  (cd "$T/src/lame-$LAME_VERSION" && CFLAGS="-O2 -fPIC" ./configure --prefix="$P" --disable-shared --enable-static --disable-frontend --disable-decoder >/dev/null \
    && make -s -j"$JOBS" >/dev/null && make -s install >/dev/null) >>"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
fi

# FFmpeg: only what a player needs, no network code, no libbluray, no libdvdread; LGPL (no
# --enable-nonfree ever, and no --enable-gpl in the store profile: see ffmpeg-components.sh); shared libraries, so anyone can replace them. Hardware
# decoding through VA-API needs libva on the build machine and is left out: decoding is in
# software, which the graphics card still draws.
. "$HERE/scripts/ffmpeg-components.sh"
if [ -z "$(ls "$P"/lib/libavcodec.so "$P"/lib/libavcodec.dylib 2>/dev/null)" ] || [ "$(cat "$P/.built-with" 2>/dev/null)" != "$BUILT_WITH" ]; then
  fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
  untar "ffmpeg-$FFMPEG_VERSION" "ffmpeg-$FFMPEG_VERSION.tar.xz"
  ASM=()
  # Hardware decoding that needs no library from the computer: Apple's VideoToolbox. (VA-API needs libva on the
  # machine, which a package can't count on, so it isn't here.)
  HWACCEL_CONFIGURE=""
  if [ "$OS" = Darwin ]; then
    HWACCEL_CONFIGURE="--enable-videotoolbox --enable-hwaccel=$VIDEOTOOLBOX_HWACCELS"
  fi
  RPATH="" # the program's own run path covers FFmpeg's libraries (scripts/build-linux.sh)
  [ "$ARCH" = x86_64 ] && ASM=(--x86asmexe=nasm)
  ffmpeg_guard_flags ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"}
  (
    cd "$T/src/ffmpeg-$FFMPEG_VERSION"
    PKG_CONFIG_PATH="$P/lib/pkgconfig" ./configure --prefix="$P" --enable-shared --disable-static --enable-version3 --pkg-config-flags=--static ${ASM[@]+"${ASM[@]}"} \
      --disable-autodetect --disable-network --disable-programs --disable-doc --disable-debug --disable-avdevice \
      --disable-encoders --disable-muxers --disable-protocols --disable-hwaccels --enable-zlib --enable-pthreads \
      --enable-libmp3lame --enable-libopus --enable-libvorbis $EXTRA_CONFIGURE \
      --enable-encoder="$ENC" --enable-muxer="$MUX" \
      --enable-protocol="$PROTOCOLS" $HWACCEL_CONFIGURE ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"} \
      --extra-cflags="-I$P/include" --extra-ldflags="-L$P/lib $RPATH" --extra-libs="-lm" \
      >"$T/ffmpeg-configure.log" 2>&1 || { tail -20 "$T/ffmpeg-configure.log"; tail -30 ffbuild/config.log; exit 1; }
    ffmpeg_guard_configured
    # What got built in, for the log (and the job summary where there is one).
    {
      echo "FFmpeg components: $(for k in DECODER ENCODER DEMUXER MUXER PARSER BSF FILTER PROTOCOL HWACCEL; do printf '%s=%s ' "$k" "$(grep -c "^#define CONFIG_[A-Z0-9_]*_$k 1" config_components.h)"; done)"
    } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
    make -s -j"$JOBS" >"$T/ffmpeg-build.log" 2>&1 || { tail -30 "$T/ffmpeg-build.log"; exit 1; }
    make -s install >>"$T/ffmpeg-build.log" 2>&1
    printf '%s' "$BUILT_WITH" >"$P/.built-with"
  )
  grep -i "^License" "$T/ffmpeg-configure.log" || true
fi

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
