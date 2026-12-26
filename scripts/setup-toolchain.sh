#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds the one native dependency WittyMediaPlayer's Windows build has: its own minimal FFmpeg
# (and the encoders ripping uses), as shared libraries with MinGW-w64, for Rust's
# x86_64-pc-windows-gnu target. Run it in an MSYS2 "MINGW64" shell:
#
#   bash scripts/setup-toolchain.sh
#
# Why the GNU target and not MSVC: FFmpeg is built with MinGW, and its import libraries
# (libavcodec.dll.a) link straight into a GNU Rust build, with no second compiler and no
# Visual Studio. The Rust side is `rustup target add x86_64-pc-windows-gnu`.
#
# Needs MSYS2 (https://www.msys2.org, preinstalled on GitHub's Windows runners) at C:\msys64.
# The packages it needs it installs itself with pacman (gcc, make, cmake, ninja, nasm,
# clang for bindgen). Everything it builds lands in WMP_TOOLCHAIN (default
# ~/.wittymediaplayer-toolchain); delete that folder to remove it. It takes about ten minutes.
set -euo pipefail

FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
ZLIB_VERSION=1.4
ZLIB_SHA256=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
OGG_SHA256=83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638
VORBIS_SHA256=0e982409a9c3fc82ee06e08205b1355e5c6aa4c36bca58146ef399621b0ce5ab
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
LAME_SHA256=9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11

T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain}"
# A C:/ path makes GNU tar look for a host called C; use the MSYS form throughout.
T="$(cygpath -u "$T")"
mkdir -p "$T/downloads" "$T/tmp"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$HERE/scripts/hide-paths.sh"
# Sources are built where the path names nobody (scripts/hide-paths.sh).
S="$(witty_build_root "$T")/src"
mkdir -p "$S"
MAPS="$(witty_c_maps "$T=/witty-toolchain")"
# FFmpeg's configure can't use a temporary folder written with backslashes.
export TMPDIR="$T/tmp"

# mingw32-make crashes at start (0xc0000005) when it's given SHELL=sh and there's no SHELL in its
# environment, which is how GitHub's Windows machines run a step. A shell started by a person
# exports one; this makes sure of it.
export SHELL="${SHELL:-/usr/bin/sh}"
mk() { mingw32-make "$@"; }

fetch() { # <url> <file> <sha256>
  local out="$T/downloads/$2"
  # Windows checks each certificate with its issuer, and that server is sometimes down: a check
  # that can't be made doesn't stop the download, which is compared with its checksum anyway.
  [ -s "$out" ] || curl -fsSL --retry 3 --retry-all-errors --ssl-revoke-best-effort -o "$out" "$1"
  if [ "$3" != "skip" ]; then
    echo "$3  $out" | sha256sum -c --quiet - || { echo "$2 is not the file this script expects; stopping." >&2; exit 1; }
  fi
}

[ "${MSYSTEM:-}" = MINGW64 ] || { echo "Run this in an MSYS2 MINGW64 shell (set MSYSTEM=MINGW64)." >&2; exit 1; }
# The compiler, GNU make, CMake, Ninja, NASM (assembles FFmpeg's fast paths) and clang (libclang,
# which ffmpeg-sys-next's bindgen reads FFmpeg's headers with). Packages come from MSYS2's own
# signed repository.
pacman -S --needed --noconfirm --noprogressbar make diffutils patch tar xz unzip curl \
  mingw-w64-x86_64-gcc mingw-w64-x86_64-make mingw-w64-x86_64-cmake mingw-w64-x86_64-ninja \
  mingw-w64-x86_64-nasm mingw-w64-x86_64-clang mingw-w64-x86_64-pkgconf mingw-w64-x86_64-python >/dev/null
# Tests only: libopenh264 makes the H.264 clip the hardware-decoding test needs (a release never has it).
[ "${WMP_FFMPEG_TEST_CODECS:-}" != 1 ] || pacman -S --needed --noconfirm --noprogressbar mingw-w64-x86_64-openh264 >/dev/null
export PATH="/mingw64/bin:$PATH"

# zlib: Matroska files often compress their subtitle tracks with it.
P="$T/ffmpeg-min"
if [ ! -f "$P/lib/libz.a" ]; then
  fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256"
  rm -rf "$S/zlib-$ZLIB_VERSION"
  tar -xzf "$T/downloads/zlib-$ZLIB_VERSION.tar.gz" -C "$S"
  mkdir -p "$P/include" "$P/lib"
  (cd "$S/zlib-$ZLIB_VERSION" && mk -s -f win32/Makefile.gcc libz.a CFLAGS="-O2 -w${MAPS:+ $MAPS}" && cp libz.a "$P/lib/" && cp zlib.h zconf.h "$P/include/")
fi

# What ripping CDs encodes with, all under licences that fit the LGPL route: LAME for MP3
# (LGPL), Opus and Vorbis (BSD). Built as static libraries inside FFmpeg's own, which stay
# replaceable as a whole. FLAC, ALAC, AAC and WAV are FFmpeg's own.
OGG_VERSION=1.3.6
VORBIS_VERSION=1.3.7
OPUS_VERSION=1.6.1
LAME_VERSION=4.1
if [ ! -f "$P/lib/libmp3lame.a" ] || [ ! -f "$P/lib/libopus.a" ] || [ ! -f "$P/lib/libvorbisenc.a" ]; then
  fetch "https://downloads.xiph.org/releases/ogg/libogg-$OGG_VERSION.tar.gz" "libogg-$OGG_VERSION.tar.gz" "$OGG_SHA256"
  fetch "https://downloads.xiph.org/releases/vorbis/libvorbis-$VORBIS_VERSION.tar.gz" "libvorbis-$VORBIS_VERSION.tar.gz" "$VORBIS_SHA256"
  fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz" "opus-$OPUS_VERSION.tar.gz" "$OPUS_SHA256"
  fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" "lame-$LAME_VERSION.tar.gz" "$LAME_SHA256"
  PM="$(cygpath -m "$P")"
  build_cmake() { # <folder> <extra args>
    local src="$S/$1"; shift
    cmake -S "$(cygpath -m "$src")" -B "$(cygpath -m "$src/b")" -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
      -DCMAKE_INSTALL_PREFIX="$PM" -DCMAKE_PREFIX_PATH="$PM" -DCMAKE_POLICY_VERSION_MINIMUM=3.5 "$@" >"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
    cmake --build "$(cygpath -m "$src/b")" --target install >>"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
  }
  export CFLAGS="$MAPS"
  for a in "libogg-$OGG_VERSION" "libvorbis-$VORBIS_VERSION" "opus-$OPUS_VERSION" "lame-$LAME_VERSION"; do
    rm -rf "$S/$a"
    tar -xzf "$T/downloads/$a.tar.gz" -C "$S"
  done
  build_cmake "libogg-$OGG_VERSION" -DINSTALL_DOCS=OFF
  build_cmake "libvorbis-$VORBIS_VERSION" -DOGG_ROOT="$PM"
  build_cmake "opus-$OPUS_VERSION" -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF
  # LAME: only the library, from its own configure (its vector files each need their own compiler flags). Without
  # its hardening, which with MinGW would bring one more runtime library.
  (
    cd "$S/lame-$LAME_VERSION"
    CFLAGS="-O2 -w${MAPS:+ $MAPS}" ./configure --prefix="$P" --disable-shared --enable-static --disable-frontend --disable-decoder --disable-hardening >/dev/null \
      && make -s -j"$(nproc)" >/dev/null && make -s install >/dev/null
  ) >>"$T/deps-build.log" 2>&1 || { tail -20 "$T/deps-build.log"; exit 1; }
  unset CFLAGS
fi
PM="$(cygpath -m "$P")"
# FFmpeg asks pkg-config about Opus and Vorbis; this answers for what was just built, and
# there's no need to install the real one.
mkdir -p "$T/pkgconfig-shim"
cat >"$T/pkgconfig-shim/pkg-config" <<SHIM
#!/bin/sh
case "\$*" in
  *--exists*|*--atleast-version*|*--print-errors*) exit 0 ;;
  *--version*|*--modversion*) echo 9.9.9; exit 0 ;;
  *--cflags*openh264*) echo "-I$(cygpath -m /mingw64/include)"; exit 0 ;;
  *--libs*openh264*) echo "-L$(cygpath -m /mingw64/lib) -lopenh264"; exit 0 ;;
  *--cflags*opus*) echo "-I$PM/include/opus"; exit 0 ;;
  *--cflags*) echo "-I$PM/include"; exit 0 ;;
  *--libs*opus*) echo "-L$PM/lib -lopus"; exit 0 ;;
  *--libs*vorbisenc*) echo "-L$PM/lib -lvorbisenc -lvorbis -logg"; exit 0 ;;
  *--libs*vorbis*) echo "-L$PM/lib -lvorbis -logg"; exit 0 ;;
  *--libs*ogg*) echo "-L$PM/lib -logg"; exit 0 ;;
esac
exit 1
SHIM
chmod +x "$T/pkgconfig-shim/pkg-config"

# FFmpeg, built with only what a player needs. It is much smaller than a general
# build, has no network code at all, and leaves out every library that could load
# a disc-decryption library: there is no libbluray and no libdvdread here, and none
# may be added.
#
# LGPL in the store profile, and never non-free in any (WMP_FFMPEG_PROFILE, ffmpeg-components.sh).
# No GPL part is switched on yet. Shared libraries, so anyone can replace them.
. "$(dirname "${BASH_SOURCE[0]}")/ffmpeg-components.sh"
# Not the gfxcapture filter: it records the screen, which no player does, and is C++ that would bring MinGW's C++ and
# thread DLLs.
BUILT_WITH="$BUILT_WITH|no-gfxcapture|d3d12va|$(cksum <"$HERE/scripts/hide-paths.sh")"
if [ ! -f "$P/bin/avcodec-63.dll" ] || [ "$(cat "$P/.built-with" 2>/dev/null)" != "$BUILT_WITH" ]; then
  fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
  rm -rf "$S/ffmpeg-$FFMPEG_VERSION"
  tar -xJf "$T/downloads/ffmpeg-$FFMPEG_VERSION.tar.xz" -C "$S"
  ffmpeg_guard_flags ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"}
  (
    cd "$S/ffmpeg-$FFMPEG_VERSION"
    ./configure --prefix="$P" --arch=x86_64 --target-os=mingw32 --cc=gcc --cxx=g++ --x86asmexe=nasm \
      --enable-shared --disable-static --enable-version3 --enable-w32threads --disable-pthreads \
      --disable-autodetect --disable-network --disable-programs --disable-doc --disable-debug --disable-avdevice \
      --disable-encoders --disable-muxers --disable-protocols --disable-hwaccels --enable-zlib --enable-d3d11va --enable-dxva2 --enable-d3d12va --disable-filter=gfxcapture \
      --pkg-config="$T/pkgconfig-shim/pkg-config" --enable-libmp3lame --enable-libopus --enable-libvorbis $EXTRA_CONFIGURE \
      --enable-encoder="$ENC" --enable-muxer="$MUX" \
      --enable-protocol="$PROTOCOLS" \
      --enable-hwaccel=h264_d3d11va,h264_d3d11va2,hevc_d3d11va,hevc_d3d11va2,vc1_d3d11va,vc1_d3d11va2,wmv3_d3d11va,wmv3_d3d11va2,mpeg2_d3d11va,mpeg2_d3d11va2,vp9_d3d11va,vp9_d3d11va2,av1_d3d11va,av1_d3d11va2,h264_d3d12va,hevc_d3d12va,vp9_d3d12va,av1_d3d12va \
      ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"} \
      --extra-cflags="-I$(cygpath -m "$P/include")" --extra-ldflags="-L$(cygpath -m "$P/lib") -static-libgcc" \
      >"$T/ffmpeg-configure.log" 2>&1 || { tail -20 "$T/ffmpeg-configure.log"; tail -30 ffbuild/config.log; exit 1; }
    ffmpeg_guard_configured
    witty_scrub_ffmpeg . "$P" "$S" "$T" "$HERE"
    # A decoder whose headers are missing is dropped without a word by configure: stop instead.
    for h in H264 HEVC VP9 AV1; do
      grep -q "^#define CONFIG_${h}_D3D12VA_HWACCEL 1" config_components.h || { echo "FFmpeg was configured without ${h}'s D3D12 decoding: the MinGW headers lack something for it." >&2; exit 1; }
    done
    # What got built in, for the log (and the job summary where there is one).
    {
      echo "FFmpeg components: $(for k in DECODER ENCODER DEMUXER MUXER PARSER BSF FILTER PROTOCOL HWACCEL; do printf '%s=%s ' "$k" "$(grep -c "^#define CONFIG_[A-Z0-9_]*_$k 1" config_components.h)"; done)"
    } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
    # Windows can't carry FFmpeg's long lists of object files on a command line, so
    # they travel through files. This changes how the libraries are linked, not what's
    # in them.
    sed -i -e 's|\$(Q)echo \$\$(filter %.o,\$\$^) > \$\$@.objs|$$(file >$$@.objs,$$(filter %.o,$$^))|' ffbuild/library.mak
    sed -i -e 's|^SLIB_CREATE_DEF_CMD=\(.*\)\$(OBJS) >|SLIB_CREATE_DEF_CMD=$$(file >$$@.defobjs,$(OBJS)) \1 @$$@.defobjs >|' ffbuild/config.mak
    sed -i -e 's|^shift$|shift\ncase "$1" in @*) list=${1#@}; set -- $(cat "$list");; esac|' compat/windows/makedef
    mk SHELL=sh RESPONSE_FILES=yes -s -j"$(nproc)" >"$T/ffmpeg-build.log" 2>&1 || { tail -30 "$T/ffmpeg-build.log"; exit 1; }
    mk SHELL=sh RESPONSE_FILES=yes -s install >>"$T/ffmpeg-build.log" 2>&1
    printf '%s' "$BUILT_WITH" >"$P/.built-with"
  )
  grep -i "^License" "$T/ffmpeg-configure.log" || true
fi

echo "Toolchain ready in $T"
echo "Build the player with:  FFMPEG_DIR=$(cygpath -m "$P") LIBCLANG_PATH=$(cygpath -m /mingw64/bin) cargo build --release --target x86_64-pc-windows-gnu"
