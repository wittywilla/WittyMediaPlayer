#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The one FFmpeg recipe, for every WittyMedia program: the libraries of scripts/ffmpeg-libs.sh, built static, and
# FFmpeg with every decoder, demuxer, parser, bitstream filter and filter it has. Linux (x86_64, aarch64) and macOS.
#
#   bash scripts/build-ffmpeg.sh
#
#   WMP_FFMPEG_KIND     player (default): shared libraries for the player and apps; no network code; only the
#                       encoders copying CDs needs.
#                       server: the ffmpeg and ffprobe programs, with every encoder and muxer, the live TV and
#                       disc protocols and the hardware encoders; on Linux also libplacebo and the CUDA filters
#                       (needs clang). For Linux packages, build it on glibc 2.28: build-ffmpeg-glibc228.sh.
#   WMP_GLIBC_MAX       Linux server: stop if the programs or their libva need a newer glibc than this.
#   WMP_FFMPEG_PROFILE  desktop (default, GPL parts allowed) or store (LGPL only). ffmpeg-components.sh guards it.
#   WMP_TOOLCHAIN       where everything is built (default ~/.wittymediaplayer-toolchain-unix).
#   WMP_FFMPEG_PREFIX   where FFmpeg is installed (default $WMP_TOOLCHAIN/ffmpeg-min or .../ffmpeg-server).
#   WMP_JOBS            compile jobs (default: every processor).
#   WMP_FFMPEG_TARGET   empty: this computer. Or the player's kind, store profile (LGPL), for a phone or TV:
#                       aarch64-linux-android (on Linux; Meta Quest uses it too), aarch64-apple-ios,
#                       aarch64-apple-ios-sim, aarch64-apple-tvos, aarch64-apple-tvos-sim, aarch64-apple-visionos,
#                       aarch64-apple-visionos-sim (on macOS, with Xcode).
#                       FFmpeg is then in $WMP_TOOLCHAIN/<target>/ffmpeg-min: shared libraries for Android; static
#                       ones for Apple, with what to link in link.txt there.
#                       And x86_64-pc-windows-gnu (on Linux, x86-64, with llvm-mingw, fetched): the player for
#                       Windows, desktop or store, DLLs with their import libraries, D3D11VA and D3D12VA.
#
# Needs from the system: a C and C++ compiler, make, NASM (x86_64), curl, xz, python3, pkg-config, git (server).
# CMake, Ninja, Meson, the autotools and gperf are used from the system, or fetched (pinned) where missing.
# In the prefix afterwards: ffmpeg-libs.tsv (what went in, with licence and source), ffmpeg-sources.txt (the
# source archives to publish beside a package) and share/ffmpeg-config (what configure settled on).
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${WMP_FFMPEG_TARGET:-}"
# Phones and TVs are reached through stores, whatever the environment says. Windows is a computer like the others.
PHONE=""
case "$TARGET" in ""|*-windows-*) ;; *) PHONE=1; export WMP_FFMPEG_PROFILE=store ;; esac
ANDROID_API=26
APPLE_MIN=16.0
VISION_MIN=2.0
# shellcheck source=ffmpeg-components.sh
. "$HERE/scripts/ffmpeg-components.sh"
# shellcheck source=ffmpeg-libs.sh
. "$HERE/scripts/ffmpeg-libs.sh"
# shellcheck source=hide-paths.sh
. "$HERE/scripts/hide-paths.sh"

KIND="${WMP_FFMPEG_KIND:-player}"
case "$KIND" in player|server) ;; *) echo "WMP_FFMPEG_KIND is player or server, not $KIND." >&2; exit 1 ;; esac
PROFILE="$WMP_FFMPEG_PROFILE"
case "$(uname -s)" in Linux) OS=linux ;; Darwin) OS=darwin ;; *) echo "This recipe builds on Linux and macOS." >&2; exit 1 ;; esac
case "$(uname -m)" in
  x86_64|amd64) ARCH=x86_64 ;;
  aarch64|arm64) ARCH=aarch64 ;;
  *) echo "No build for $(uname -m): x86_64 and aarch64 only." >&2; exit 1 ;;
esac
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-unix}"
BUILD_OS="$OS" BUILD_ARCH="$ARCH"
SUFFIX=""
if [ -n "$TARGET" ]; then
  [ "$KIND" = player ] || { echo "Other systems get the player's kind only." >&2; exit 1; }
  SUFFIX="-$TARGET"
  WMP_FFMPEG_PREFIX="${WMP_FFMPEG_PREFIX:-$T/$TARGET/ffmpeg-min}"
  case "$TARGET" in
    aarch64-linux-android) OS=android ARCH=aarch64 ;;
    x86_64-pc-windows-gnu) OS=windows ARCH=x86_64 ;;
    aarch64-apple-ios) OS=ios ARCH=aarch64 SDK=iphoneos TRIPLE="arm64-apple-ios$APPLE_MIN" ;;
    aarch64-apple-ios-sim) OS=ios ARCH=aarch64 SDK=iphonesimulator TRIPLE="arm64-apple-ios$APPLE_MIN-simulator" ;;
    aarch64-apple-tvos) OS=tvos ARCH=aarch64 SDK=appletvos TRIPLE="arm64-apple-tvos$APPLE_MIN" ;;
    aarch64-apple-tvos-sim) OS=tvos ARCH=aarch64 SDK=appletvsimulator TRIPLE="arm64-apple-tvos$APPLE_MIN-simulator" ;;
    aarch64-apple-visionos) OS=visionos ARCH=aarch64 SDK=xros TRIPLE="arm64-apple-xros$VISION_MIN" APPLE_MIN="$VISION_MIN" ;;
    aarch64-apple-visionos-sim) OS=visionos ARCH=aarch64 SDK=xrsimulator TRIPLE="arm64-apple-xros$VISION_MIN-simulator" APPLE_MIN="$VISION_MIN" ;;
    *) echo "No build for $TARGET: see the top of this script." >&2; exit 1 ;;
  esac
fi
if [ "$KIND" = player ]; then P="${WMP_FFMPEG_PREFIX:-$T/ffmpeg-min}"; else P="${WMP_FFMPEG_PREFIX:-$T/ffmpeg-server}"; fi
# The libraries are unpacked, built and installed where the path names nobody: they write it into themselves.
B="$(witty_build_root "$T")"
D="$B/deps-$KIND-$PROFILE$SUFFIX" # the static libraries: never shipped on their own
SRC="$B/src-$KIND-$PROFILE$SUFFIX"
LOGS="$T/logs-$KIND-$PROFILE$SUFFIX"
TOOLS="$T/tools"
mkdir -p "$T/downloads" "$TOOLS/bin" "$D/lib/pkgconfig" "$D/include" "$P/lib" "$SRC" "$LOGS"
JOBS="${WMP_JOBS:-$(nproc 2>/dev/null || sysctl -n hw.ncpu)}"
export PATH="$TOOLS/bin:$PATH"

for tool in cc c++ make curl xz python3 pkg-config; do
  command -v "$tool" >/dev/null || { echo "$tool is missing: see the top of this script." >&2; exit 1; }
done
[ "$ARCH" != x86_64 ] || command -v nasm >/dev/null || { echo "nasm is missing." >&2; exit 1; }

sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
# <name>: downloads its pinned archive and checks it. Prints the path.
fetch() {
  local name="$1" file url want out
  file="$(pin_file "$name")"; url="$(pin "$name" 5)"; want="$(pin "$name" 4)"; out="$T/downloads/$file"
  if [ ! -s "$out" ]; then
    # Older curl (RHEL 8's) doesn't have --retry-all-errors.
    local retry=(--retry 5)
    ! curl --retry-all-errors --version >/dev/null 2>&1 || retry+=(--retry-all-errors)
    curl -fsSL "${retry[@]}" -o "$out.part" "$url" || { echo "download failed: $url" >&2; exit 1; }
    mv "$out.part" "$out"
  fi
  [ "$(sum "$out")" = "$want" ] || { rm -f "$out"; echo "$file is not the file this script expects; stopping." >&2; exit 1; }
  echo "$out"
}
# <name> [folder]: a fresh source tree of <name> in [folder] (default $SRC/<name>).
unpack() {
  local name="$1" dir="${2:-$SRC/$1}" archive
  rm -rf "$dir"; mkdir -p "$dir"
  if [[ "$(pin "$name" 4)" == git:* ]]; then
    local commit; commit="$(pin "$name" 4)"; commit="${commit#git:}"
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "$(pin "$name" 5)" "$commit"
    git -C "$dir" checkout -q FETCH_HEAD
    [ "$(git -C "$dir" rev-parse HEAD)" = "$commit" ] || { echo "$name is not at the pinned commit." >&2; exit 1; }
  else
    archive="$(fetch "$name")"
    case "$archive" in
      *.zip) python3 -I -m zipfile -e "$archive" "$dir" ;;
      *) tar -xf "$archive" -C "$dir" --strip-components=1 ;;
    esac
  fi
}
run() { # <log name> <command...>
  local log="$LOGS/$1.log"; shift
  "$@" >>"$log" 2>&1 || { echo "FAILED: $* (see $log)" >&2; tail -40 "$log" >&2; exit 1; }
}

[ "$OS" != darwin ] || export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"

# ---- build tools ------------------------------------------------------------------------------------------------
tool_auto() { # <name> <program it installs> [force]
  [ "${3:-}" = force ] || ! command -v "$2" >/dev/null || return 0
  echo "tool: $1 $(pin_version "$1")" >&2
  local s="$TOOLS/src/$1"; unpack "$1" "$s"; : >"$LOGS/$1.log"
  ( cd "$s" && run "$1" ./configure --prefix="$TOOLS" && run "$1" make -j"$JOBS" && run "$1" make install )
}
if ! command -v cmake >/dev/null; then
  [ "$BUILD_OS-$BUILD_ARCH" = linux-x86_64 ] || { echo "cmake is missing." >&2; exit 1; }
  unpack cmake "$TOOLS/cmake"; ln -sf "$TOOLS/cmake/bin/cmake" "$TOOLS/bin/cmake"
fi
if ! command -v ninja >/dev/null; then
  [ "$BUILD_OS-$BUILD_ARCH" = linux-x86_64 ] || { echo "ninja is missing." >&2; exit 1; }
  unpack ninja "$TOOLS/ninja"; cp "$TOOLS/ninja/ninja" "$TOOLS/bin/ninja"; chmod +x "$TOOLS/bin/ninja"
fi
if ! command -v meson >/dev/null; then
  # The newest Meson wants Python 3.10; macOS comes with 3.9.
  MESON=meson; python3 -I -c 'import sys; sys.exit(sys.version_info < (3, 10))' || MESON=meson-py39
  unpack "$MESON" "$TOOLS/meson"
  printf '#!/bin/sh\nexec python3 "%s/meson/meson.py" "$@"\n' "$TOOLS" >"$TOOLS/bin/meson"; chmod +x "$TOOLS/bin/meson"
fi
tool_auto gperf gperf
# macOS still ships GNU m4 1.4.6, too old for autoconf.
case "$(m4 --version 2>/dev/null | head -1)" in
  *" 1.4."1[6-9]|*" 1.4."[2-9][0-9]) ;;
  *) [ -x "$TOOLS/bin/m4" ] || tool_auto m4 m4 force ;;
esac
tool_auto autoconf autoreconf
tool_auto automake automake
# Homebrew's libtool is glibtoolize.
command -v libtoolize >/dev/null || command -v glibtoolize >/dev/null || tool_auto libtool libtoolize
export ACLOCAL_PATH="$TOOLS/share/aclocal${ACLOCAL_PATH:+:$ACLOCAL_PATH}:/usr/share/aclocal:/opt/homebrew/share/aclocal"

# ---- the target's compilers ---------------------------------------------------------------------------------------
CM_CROSS=() AC_CROSS=() MESON_CROSS=()
case "$OS" in
  windows)
    [ "$BUILD_OS-$BUILD_ARCH" = linux-x86_64 ] || { echo "Windows is built on Linux (x86-64)." >&2; exit 1; }
    MINGW="$T/llvm-mingw-$(pin_version llvm-mingw)"
    [ -x "$MINGW/bin/x86_64-w64-mingw32-clang" ] || { archive="$(fetch llvm-mingw)"; unpack llvm-mingw "$MINGW"; }
    export PATH="$MINGW/bin:$PATH"
    HOST=x86_64-w64-mingw32
    CC="$MINGW/bin/$HOST-clang" CXX="$MINGW/bin/$HOST-clang++"
    AR="$MINGW/bin/$HOST-ar" RANLIB="$MINGW/bin/$HOST-ranlib" NM="$MINGW/bin/$HOST-nm" STRIP="$MINGW/bin/$HOST-strip"
    WINDRES="$MINGW/bin/$HOST-windres"
    export WINDRES RC="$WINDRES"
    CM_CROSS=(-DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=AMD64 -DCMAKE_C_COMPILER="$CC"
      -DCMAKE_CXX_COMPILER="$CXX" -DCMAKE_RC_COMPILER="$WINDRES" -DCMAKE_AR="$AR" -DCMAKE_RANLIB="$RANLIB")
    # Some libraries' own lists name GCC's C++ library; here it is libc++, asked for below.
    mkdir -p "$D/cxx-static"; [ -f "$D/cxx-static/libstdc++.a" ] || "$AR" crs "$D/cxx-static/libstdc++.a"
    ;;
  android)
    if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -d "$ANDROID_NDK_HOME/toolchains" ]; then
      [ "$BUILD_OS" = linux ] || { echo "Set ANDROID_NDK_HOME, or build for Android on Linux." >&2; exit 1; }
      ANDROID_NDK_HOME="$T/android-ndk-$(pin_version android-ndk)"
      [ -d "$ANDROID_NDK_HOME/toolchains" ] || { archive="$(fetch android-ndk)"; rm -rf "$ANDROID_NDK_HOME"; python3 -I "$HERE/scripts/unzip.py" "$archive" "$T"; mv "$T/android-ndk-r$(pin_version android-ndk)" "$ANDROID_NDK_HOME"; }
    fi
    BIN="$(ls -d "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin | head -1)"
    SYSROOT="$(dirname "$BIN")/sysroot"
    CC="$BIN/aarch64-linux-android$ANDROID_API-clang" CXX="$BIN/aarch64-linux-android$ANDROID_API-clang++"
    AR="$BIN/llvm-ar" RANLIB="$BIN/llvm-ranlib" NM="$BIN/llvm-nm" STRIP="$BIN/llvm-strip"
    HOST=aarch64-linux-android MESON_SYSTEM=android
    CM_CROSS=(-DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" -DANDROID_ABI=arm64-v8a
      -DANDROID_PLATFORM="android-$ANDROID_API" -DANDROID_STL=c++_static)
    # Threads are inside Android's C library; some libraries still ask for -lpthread.
    mkdir -p "$D/lib"; [ -f "$D/lib/libpthread.a" ] || "$AR" crs "$D/lib/libpthread.a"
    ;;
  ios|tvos|visionos)
    [ "$BUILD_OS" = darwin ] || { echo "$TARGET is built on macOS, with Xcode." >&2; exit 1; }
    SYSROOT="$(xcrun --sdk "$SDK" --show-sdk-path)"
    mkdir -p "$D/bin"
    for c in cc:clang c++:clang++; do
      printf '#!/bin/sh\nexec "%s" -target %s -isysroot "%s" "$@"\n' "$(xcrun --sdk "$SDK" -f "${c#*:}")" "$TRIPLE" "$SYSROOT" >"$D/bin/${c%:*}"
      chmod +x "$D/bin/${c%:*}"
    done
    CC="$D/bin/cc" CXX="$D/bin/c++"
    AR="$(xcrun --sdk "$SDK" -f ar)" RANLIB="$(xcrun --sdk "$SDK" -f ranlib)" NM="$(xcrun --sdk "$SDK" -f nm)" STRIP="$(xcrun --sdk "$SDK" -f strip)"
    HOST=aarch64-apple-darwin MESON_SYSTEM=darwin
    case "$OS" in ios) system=iOS ;; tvos) system=tvOS ;; *) system=visionOS ;; esac
    CM_CROSS=(-DCMAKE_SYSTEM_NAME="$system" -DCMAKE_SYSTEM_PROCESSOR=arm64 -DCMAKE_OSX_SYSROOT="$SYSROOT"
      -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET="$APPLE_MIN" -DCMAKE_MACOSX_BUNDLE=OFF)
    ;;
esac
if [ -n "$TARGET" ]; then
  export CC CXX AR RANLIB NM STRIP
  CM_CROSS+=(-DCMAKE_FIND_ROOT_PATH="$D" -DCMAKE_FIND_ROOT_PATH_MODE_PACKAGE=BOTH -DCMAKE_FIND_ROOT_PATH_MODE_LIBRARY=BOTH -DCMAKE_FIND_ROOT_PATH_MODE_INCLUDE=BOTH)
  AC_CROSS=(--host="$HOST")
  {
    printf "[binaries]\nc = '%s'\ncpp = '%s'\nar = '%s'\nstrip = '%s'\npkg-config = 'pkg-config'\n" "$CC" "$CXX" "$AR" "$STRIP"
    [ "$OS" != windows ] || printf "windres = '%s'\nnasm = 'nasm'\n" "$WINDRES"
    printf "[properties]\npkg_config_libdir = '%s'\nneeds_exe_wrapper = true\n" "$D/lib/pkgconfig"
    cpu=aarch64; [ "$OS" != windows ] || { cpu=x86_64; MESON_SYSTEM=windows; }
    printf "[host_machine]\nsystem = '%s'\ncpu_family = '%s'\ncpu = '%s'\nendian = 'little'\n" "$MESON_SYSTEM" "$cpu" "$cpu"
    case "$OS" in ios|tvos|visionos) printf "subsystem = '%s'\n" "$OS" ;; esac
  } >"$D/meson-cross.ini"
  MESON_CROSS=(--cross-file "$D/meson-cross.ini")
  # Phones and TVs: the system has zlib; the libraries that ask pkg-config for it are told so.
  [ "$OS" = windows ] || printf 'Name: zlib\nDescription: the system zlib\nVersion: 1.3\nLibs: -lz\n' >"$D/lib/pkgconfig/zlib.pc"
fi

# ---- libraries --------------------------------------------------------------------------------------------------
export PKG_CONFIG_LIBDIR="$D/lib/pkgconfig" PKG_CONFIG_PATH=
BASE_CFLAGS="-O2 -fPIC"
[ "$OS" != windows ] || BASE_CFLAGS="-O2"
# Headers of a fetched toolchain, and this repository, under names of their own.
MAPS="$(witty_c_maps "$T=/witty-toolchain" "$HERE=/witty" "${ANDROID_NDK_HOME:-}=/android-ndk")"
BASE_CFLAGS="$BASE_CFLAGS${MAPS:+ $MAPS}"
export CFLAGS="$BASE_CFLAGS" CXXFLAGS="$BASE_CFLAGS" CPPFLAGS="-I$D/include" LDFLAGS="-L$D/lib"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
case "$OS" in linux) CXXLIB=-lstdc++ ;; android) CXXLIB="-lc++_static -lc++abi" ;; *) CXXLIB=-lc++ ;; esac
export CMAKE_BUILD_PARALLEL_LEVEL="$JOBS"

cm() { # <name> <source folder> <args...>
  local n="$1" s="$2"; shift 2
  # For a phone or TV, CMake picks the compiler's flags itself, and builds any helper program of the build for this computer.
  ( [ -z "$TARGET" ] || unset CC CXX AR RANLIB NM STRIP
  run "$n" cmake ${CM_CROSS[@]+"${CM_CROSS[@]}"} -S "$s" -B "$SRC/$n/_b" -G Ninja -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_INSTALL_PREFIX="$D" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$D" "$@"
  run "$n" cmake --build "$SRC/$n/_b"
  run "$n" cmake --install "$SRC/$n/_b" )
}
# Meson takes the target from its cross file; the environment's compilers are for this computer's own programs.
mesonsetup() { ( [ -z "$TARGET" ] || unset CC CXX AR RANLIB NM STRIP CFLAGS CXXFLAGS CPPFLAGS LDFLAGS
  n="$1"; shift; run "$n" meson setup ${MESON_CROSS[@]+"${MESON_CROSS[@]}"} "$@" ); }
ms() { # <name> <args...>
  local n="$1"; shift
  mesonsetup "$n" "$SRC/$n/_b" "$SRC/$n" --prefix="$D" --libdir=lib --buildtype=release --default-library=static \
    -Db_staticpic=true --wrap-mode=nodownload --pkg-config-path="$D/lib/pkgconfig" "$@"
  run "$n" meson compile -C "$SRC/$n/_b" -j "$JOBS"
  run "$n" meson install -C "$SRC/$n/_b"
}
ac() { # <name> <configure args...>: in the source folder
  local n="$1"; shift
  ( cd "$SRC/$n" && run "$n" ./configure --prefix="$D" --libdir="$D/lib" --disable-shared --enable-static ${AC_CROSS[@]+"${AC_CROSS[@]}"} "$@" \
      && run "$n" make -j"$JOBS" && run "$n" make install )
}

lib_zlib() {
  if [ "$OS" = windows ]; then
    ( cd "$SRC/zlib" && run zlib make -f win32/Makefile.gcc CC="$CC" AR="$AR" RC="$WINDRES" libz.a \
        && cp libz.a "$D/lib/" && cp zlib.h zconf.h "$D/include/" )
    printf 'Name: zlib\nDescription: zlib\nVersion: %s\nLibs: -L%s/lib -lz\nCflags: -I%s/include\n' "$(pin_version zlib)" "$D" "$D" >"$D/lib/pkgconfig/zlib.pc"
    return
  fi
  ( cd "$SRC/zlib" && run zlib ./configure --static --prefix="$D" && run zlib make -j"$JOBS" install ); }
lib_bzip2() {
  local tools=()
  [ -z "$TARGET" ] || tools=(CC="$CC" AR="$AR" RANLIB="$RANLIB")
  ( cd "$SRC/bzip2" && run bzip2 make -j"$JOBS" libbz2.a CFLAGS="$BASE_CFLAGS -D_FILE_OFFSET_BITS=64" ${tools[@]+"${tools[@]}"} \
      && cp libbz2.a "$D/lib/" && cp bzlib.h "$D/include/" )
}
lib_xz() { cm xz "$SRC/xz" -DBUILD_TESTING=OFF -DXZ_NLS=OFF -DXZ_DOC=OFF -DXZ_TOOL_XZ=OFF -DXZ_TOOL_XZDEC=OFF -DXZ_TOOL_LZMADEC=OFF -DXZ_TOOL_LZMAINFO=OFF -DXZ_TOOL_SCRIPTS=OFF; }
lib_libxml2() { cm libxml2 "$SRC/libxml2" -DLIBXML2_WITH_PYTHON=OFF -DLIBXML2_WITH_TESTS=OFF -DLIBXML2_WITH_PROGRAMS=OFF -DLIBXML2_WITH_DOCS=OFF -DLIBXML2_WITH_ICONV=ON -DLIBXML2_WITH_ZLIB=OFF; }
lib_freetype() {
  cm freetype "$SRC/freetype" -DFT_DISABLE_HARFBUZZ=ON -DFT_DISABLE_PNG=ON -DFT_DISABLE_BROTLI=ON -DFT_REQUIRE_ZLIB=ON -DFT_REQUIRE_BZIP2=ON -DFT_DISABLE_HVF=ON
}
lib_fribidi() { ms fribidi -Ddocs=false -Dtests=false -Dbin=false; }
lib_harfbuzz() {
  ms harfbuzz -Dfreetype=enabled -Dglib=disabled -Dgobject=disabled -Dcairo=disabled -Dicu=disabled -Dchafa=disabled \
    -Dtests=disabled -Ddocs=disabled -Dutilities=disabled -Dintrospection=disabled -Dpng=disabled -Dzlib=disabled
}
# The system's own /etc/fonts says where the fonts are.
lib_fontconfig() {
  # Installed aside first: what is under /etc (where the library looks at run time) must not be written here.
  local n=fontconfig dest="$SRC/fontconfig/_dest"
  run "$n" meson setup "$SRC/$n/_b" "$SRC/$n" --prefix="$D" --libdir=lib --buildtype=release --default-library=static \
    -Db_staticpic=true --wrap-mode=nodownload --pkg-config-path="$D/lib/pkgconfig" -Ddoc=disabled -Dtests=disabled \
    -Dtools=disabled -Dcache-build=disabled -Dnls=disabled -Dxml-backend=libxml2 --sysconfdir=/etc --localstatedir=/var
  run "$n" meson compile -C "$SRC/$n/_b" -j "$JOBS"
  run "$n" meson install -C "$SRC/$n/_b" --destdir "$dest"
  cp -R "$dest$D/." "$D/"
}
lib_libass() {
  local extra=()
  case "$OS" in
    darwin|ios|tvos|visionos) extra=(--disable-fontconfig) ;;
    # Android has no list of its fonts to ask: the app hands libass a font folder, and files carry their own.
    android) extra=(--disable-fontconfig --disable-require-system-font-provider) ;;
    # Windows' own DirectWrite knows the fonts.
    windows) extra=(--disable-fontconfig) ;;
  esac
  ac libass --with-pic --disable-libunibreak ${extra[@]+"${extra[@]}"}
}
# Teletext. Its translations are left out, so gettext isn't needed to prepare it: only iconv, which the C library
# (or macOS) has.
# Cross-built, zvbi would run its own font converter for the other system: made here with this computer's compiler.
zvbi_fonts() {
  [ "$OS" = windows ] || return 0
  local f
  cc -o src/xbmfont-here src/xbmfont.c || return 1
  for f in wstfont2 ccfont2; do src/xbmfont-here <"src/$f.glyphs" >"src/$f.xbm" || return 1; done
}
lib_zvbi() {
  local libs=""
  [ "$OS" != darwin ] || libs=-liconv
  ( cd "$SRC/zvbi" \
      && sed -i.orig -e '/^AM_GNU_GETTEXT/d' -e 's/^AM_ICONV_LINK.*/am_cv_func_iconv=yes; AC_DEFINE([HAVE_ICONV], [1], [iconv]) AC_DEFINE([ICONV_CONST], [], [iconv])/' configure.ac \
      && sed -i.orig -e '/^[[:space:]]*po \\$/d' Makefile.am && sed -i.orig -e '/po\/Makefile\.in/d' configure.ac \
      && AUTOPOINT=true run zvbi autoreconf -fi \
      && LIBS="$libs" ac_cv_lib_png_png_destroy_write_struct=no run zvbi ./configure --prefix="$D" --libdir="$D/lib" --disable-shared --enable-static --with-pic \
        --disable-dvb --disable-bktr --disable-v4l --disable-proxy --disable-nls --disable-tests --disable-examples --without-doxygen --without-x \
      && zvbi_fonts \
      && run zvbi make -C src all && run zvbi make -C src install && cp zvbi-0.2.pc "$D/lib/pkgconfig/" )
}
lib_libaribcaption() { cm libaribcaption "$SRC/libaribcaption" -DARIBCC_BUILD_TESTS=OFF -DARIBCC_SHARED_LIBRARY=OFF; }
lib_dav1d() { ms dav1d -Denable_tools=false -Denable_tests=false -Denable_examples=false; }
lib_libvpx() {
  local target asm=()
  case "$OS-$ARCH" in
    android-aarch64) target=arm64-android-gcc ;;
    windows-x86_64) target=x86_64-win64-gcc; asm=(--as=nasm) ;;
    # libvpx knows iPhones only; its plain 64-bit ARM code, with our compiler's target, serves them and the TVs alike.
    ios-aarch64|tvos-aarch64|visionos-aarch64) target=arm64-linux-gcc ;;
    linux-x86_64) target=x86_64-linux-gcc; asm=(--as=nasm) ;;
    linux-aarch64) target=arm64-linux-gcc ;;
    darwin-aarch64) target=arm64-darwin20-gcc ;;
    darwin-x86_64) target=x86_64-darwin20-gcc; asm=(--as=nasm) ;;
  esac
  [ -z "$TARGET" ] || export LD="$CC"
  ( cd "$SRC/libvpx" && LDFLAGS= CPPFLAGS= run libvpx ./configure --prefix="$D" --target="$target" ${asm[@]+"${asm[@]}"} --enable-pic \
      --enable-static --disable-shared --disable-examples --disable-tools --disable-docs --disable-unit-tests \
      --enable-vp9-highbitdepth && run libvpx make -j"$JOBS" && run libvpx make install )
  unset LD
}
lib_davs2() {
  # Its configure is from before Apple's ARM Macs: told what the machine is, and without its assembly there.
  local extra=()
  [ "$OS-$ARCH" != darwin-aarch64 ] || extra=(--host=aarch64-apple-darwin --disable-asm)
  [ "$OS" != windows ] || extra=(--host="$HOST" --cross-prefix="$HOST-")
  ( cd "$SRC/davs2/build/linux" && LDFLAGS= CPPFLAGS= run davs2 ./configure --prefix="$D" --libdir="$D/lib" --enable-pic --disable-cli \
        ${extra[@]+"${extra[@]}"} && run davs2 make -j"$JOBS" && run davs2 make install-lib-static )
}
# 10-bit: AVS3 broadcasts and films are 10-bit, and this build reads 8-bit too.
lib_uavs3d() {
  # Only the library: its test program has no start on phones and TVs.
  sed -i.orig '/uavs3dec/d' "$SRC/uavs3d/CMakeLists.txt"
  cm uavs3d "$SRC/uavs3d" -DCOMPILE_10BIT=ON
}
lib_xevd() {
  # Its warnings are GCC's and made errors, which stops other compilers (and newer GCCs).
  sed -i.orig -e 's/-Werror//g' -e '/add_subdirectory(app)/d' "$SRC/xevd/CMakeLists.txt"
  cm xevd "$SRC/xevd" -DXEVD_APP_STATIC_BUILD=ON
  cp "$D/lib/xevd/libxevd.a" "$D/lib/"
  rm -f "$D"/lib/libxevd.so* "$D"/lib/libxevd*.dylib "$D"/lib/libxevd*.dll.a "$D"/bin/libxevd*.dll
}
lib_highway() { cm highway "$SRC/highway" -DHWY_ENABLE_TESTS=OFF -DBUILD_TESTING=OFF -DHWY_ENABLE_EXAMPLES=OFF -DHWY_ENABLE_CONTRIB=OFF; }
lib_brotli() { cm brotli "$SRC/brotli" -DBROTLI_DISABLE_TESTS=ON -DBROTLI_BUILD_TOOLS=OFF; }
lib_lcms2() { ms lcms2 -Dutils=false -Dtests=disabled -Djpeg=disabled -Dtiff=disabled; }
lib_libjxl() {
  cm libjxl "$SRC/libjxl" -DBUILD_TESTING=OFF -DJPEGXL_ENABLE_TOOLS=OFF -DJPEGXL_ENABLE_DEVTOOLS=OFF -DJPEGXL_ENABLE_SKCMS=OFF \
    -DJPEGXL_FORCE_SYSTEM_LCMS2=ON -DJPEGXL_FORCE_SYSTEM_HWY=ON -DJPEGXL_FORCE_SYSTEM_BROTLI=ON -DJPEGXL_ENABLE_SJPEG=OFF \
    -DJPEGXL_ENABLE_OPENEXR=OFF -DJPEGXL_ENABLE_JPEGLI=OFF -DJPEGXL_ENABLE_MANPAGES=OFF -DJPEGXL_ENABLE_BENCHMARK=OFF \
    -DJPEGXL_ENABLE_EXAMPLES=OFF -DJPEGXL_ENABLE_DOXYGEN=OFF -DJPEGXL_ENABLE_VIEWERS=OFF -DJPEGXL_ENABLE_JNI=OFF \
    -DJPEGXL_BUNDLE_LIBPNG=OFF
}
lib_libopenmpt() {
  ac libopenmpt --with-pic --disable-openmpt123 --disable-examples --disable-tests --disable-doxygen-doc --without-mpg123 \
    --without-ogg --without-vorbis --without-vorbisfile --without-pulseaudio --without-portaudio --without-portaudiocpp \
    --without-sndfile --without-flac
}
# The Nuked YM2612 emulator is LGPL; MAME's, which this never picks, is GPL.
lib_game_music_emu() {
  cm game-music-emu "$SRC/game-music-emu" -DGME_BUILD_SHARED=OFF -DGME_BUILD_STATIC=ON -DGME_YM2612_EMU=Nuked \
    -DGME_BUILD_TESTING=OFF -DGME_BUILD_EXAMPLES=OFF -DENABLE_UBSAN=OFF
}
# For Windows its install would gather a program's DLLs, with a script CMake no longer has: only the library is wanted.
lib_codec2() { sed -i.orig '/install(SCRIPT.*GetDependencies/d' "$SRC/codec2/CMakeLists.txt"; cm codec2 "$SRC/codec2" -DUNITTEST=OFF -DINSTALL_EXAMPLES=OFF; }
lib_libiconv() { ac libiconv --with-pic --disable-nls; }
# It names std::exception_ptr without including <exception>, which only some C++ libraries forgive.
lib_zimg() { sed -i.orig '0,/^#include/s//#include <exception>\n#include/' "$SRC/zimg/src/zimg/api/zimg.cpp"; ( cd "$SRC/zimg" && run zimg autoreconf -fi ) && ac zimg --with-pic; }
lib_libogg() { cm libogg "$SRC/libogg" -DINSTALL_DOCS=OFF; }
lib_libvorbis() { cm libvorbis "$SRC/libvorbis" -DOGG_ROOT="$D"; }
lib_opus() { cm opus "$SRC/opus" -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF; }
lib_lame() { ac lame --with-pic --disable-frontend --disable-decoder; }
lib_x264() { ( cd "$SRC/x264" && LDFLAGS= CPPFLAGS= run x264 ./configure --prefix="$D" --libdir="$D/lib" --enable-static --enable-pic --disable-cli && run x264 make -j"$JOBS" && run x264 make install ); }
lib_x265() { cm x265 "$SRC/x265/source" -DENABLE_SHARED=OFF -DENABLE_CLI=OFF -DENABLE_PIC=ON; }
# Without its link-time optimisation, which makes linking FFmpeg take many minutes and ties it to one compiler.
lib_SVT_AV1() { cm SVT-AV1 "$SRC/SVT-AV1" -DBUILD_APPS=OFF -DBUILD_TESTING=OFF -DSVT_AV1_LTO=OFF; }
lib_mbedtls() { cm mbedtls "$SRC/mbedtls" -DENABLE_TESTING=OFF -DENABLE_PROGRAMS=OFF -DUSE_SHARED_MBEDTLS_LIBRARY=OFF; }
lib_srt() {
  cm srt "$SRC/srt" -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DENABLE_APPS=OFF -DUSE_ENCLIB=mbedtls
  # Its pkg-config file names Mbed TLS's archives in an order a static link can't use.
  sed -i.orig 's/^Libs\.private:.*/Libs.private: -lmbedtls -lmbedx509 -lmbedcrypto '"$CXXLIB"' -lm/' "$D/lib/pkgconfig/srt.pc"
}
lib_nv_codec_headers() { ( cd "$SRC/nv-codec-headers" && run nv-codec-headers make PREFIX="$D" install ); }
lib_amf_headers() { rm -rf "$D/include/AMF"; cp -R "$SRC/amf-headers/AMF" "$D/include/AMF"; }
lib_libvpl() { cm libvpl "$SRC/libvpl" -DBUILD_TESTS=OFF -DBUILD_EXAMPLES=OFF -DBUILD_TOOLS=OFF -DINSTALL_EXAMPLE_CODE=OFF; }
# VA-API: libva (and libva-drm) is built shared into FFmpeg's own prefix and ships with the program, so the computer's
# libva is never used. libdrm goes in static. The VA drivers are the system's, in its standard folders.
lib_libdrm() {
  ms libdrm -Dintel=disabled -Dradeon=disabled -Damdgpu=disabled -Dnouveau=disabled -Dvmwgfx=disabled -Domap=disabled \
    -Dexynos=disabled -Dfreedreno=disabled -Dtegra=disabled -Detnaviv=disabled -Dcairo-tests=disabled \
    -Dman-pages=disabled -Dvalgrind=disabled -Dfreedreno-kgsl=false -Dinstall-test-programs=false -Dudev=false -Dtests=false
}
LIBVA_DRIVERS_DEFAULT="/usr/lib/$ARCH-linux-gnu/dri:/usr/lib64/dri:/usr/lib/dri"
lib_libva() {
  # libtool would write this build folder into libva-drm as its run path; the package's libraries carry none.
  ( cd "$SRC/libva" && run libva ./configure --prefix="$P" --libdir="$P/lib" --enable-shared --disable-static \
        --sysconfdir=/etc --localstatedir=/var --enable-drm --disable-x11 --disable-glx --disable-wayland --disable-docs --with-drivers-path="$LIBVA_DRIVERS_DEFAULT" \
      && sed -i 's|^hardcode_libdir_flag_spec=.*|hardcode_libdir_flag_spec=""|; s|^runpath_var=.*|runpath_var=NO_RUN_PATH|' libtool \
      && run libva make -j"$JOBS" && run libva make install && rm -f "$P/lib/libva.la" "$P/lib/libva-drm.la" )
  cp "$P"/lib/pkgconfig/libva*.pc "$D/lib/pkgconfig/"
}
# Only headers: FFmpeg loads the computer's own Vulkan loader when it is there.
lib_Vulkan_Headers() {
  rm -rf "$D/include/vulkan" "$D/include/vk_video"
  cp -R "$SRC/Vulkan-Headers/include/vulkan" "$SRC/Vulkan-Headers/include/vk_video" "$D/include/"
  printf 'Name: vulkan\nDescription: Vulkan headers\nVersion: %s\nCflags: -I%s/include\n' "$(pin_version Vulkan-Headers)" "$D" >"$D/lib/pkgconfig/vulkan.pc"
}

: >"$D/.built"
: >"$P/ffmpeg-libs.tsv"
: >"$P/ffmpeg-sources.txt"
# <name> <configure flag, or - for one another library needs>: builds it unless that version is already there.
lib() {
  local name="$1" flag="$2" version stamp
  version="$(pin_version "$name")"; stamp="$D/.done-$name-$version"
  if [ ! -f "$stamp" ]; then
    echo "library: $name $version" >&2
    : >"$LOGS/$name.log"
    unpack "$name"
    "lib_${name//-/_}"
    : >"$stamp"
  fi
  echo "$name $version" >>"$D/.built"
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$version" "$(pin "$name" 3)" "$(pin "$name" 5)" ffmpeg-static "$flag" >>"$P/ffmpeg-libs.tsv"
  [[ "$(pin "$name" 4)" == git:* ]] || echo "$T/downloads/$(pin_file "$name")" >>"$P/ffmpeg-sources.txt"
}

LIB_FLAGS=()
# Vulkan shaders compiled to SPIR-V, for libplacebo. No optimiser, so SPIRV-Tools isn't needed.
lib_glslang() {
  cm glslang "$SRC/glslang" -DENABLE_OPT=OFF -DENABLE_GLSLANG_BINARIES=OFF -DGLSLANG_TESTS=OFF -DBUILD_EXTERNAL=OFF
}
# Headers only, compiled into libplacebo, which unpacks its own copy; built here so that it is listed.
lib_fast_float() { :; }
# HDR tone mapping on the graphics chip. It gets Vulkan from FFmpeg (vk-proc-addr off), so nothing links to a loader.
lib_libplacebo() {
  local third="$SRC/libplacebo/3rdparty" part
  # What its release archive leaves out (git submodules): the headers and registry, and what writes its sources.
  for part in Vulkan-Headers fast_float jinja markupsafe; do unpack "$part" "$third/$part"; done
  # Meson looks for glslang's static libraries only where the compiler itself looks.
  LIBRARY_PATH="$D/lib" ms libplacebo -Dvulkan=enabled -Dvk-proc-addr=disabled -Dglslang=enabled -Dshaderc=disabled -Dlcms=enabled \
    -Dopengl=disabled -Dd3d11=disabled -Ddovi=disabled -Dlibdovi=disabled -Dunwind=disabled -Dxxhash=disabled \
    -Ddemos=false -Dtests=false
  # It names glslang's archives by their paths, which FFmpeg's configure puts ahead of -lplacebo, where they give nothing.
  sed -i.orig -E '/^Libs:/ { s|[^ ]*/lib([A-Za-z0-9_-]+)\.a|-l\1|g; s|$| '"$CXXLIB"'| }' "$D/lib/pkgconfig/libplacebo.pc"
}

# Libraries a flag switches on in FFmpeg.
want() { lib "$1" "$2"; LIB_FLAGS+=("$2"); }

# Phones and TVs: the system's zlib.
if [ -z "$PHONE" ]; then want zlib --enable-zlib; else LIB_FLAGS+=(--enable-zlib); fi
want bzip2 --enable-bzlib
want xz --enable-lzma
case "$OS" in android|windows) lib libiconv - ;; esac
lib libxml2 --enable-libxml2; LIB_FLAGS+=(--enable-libxml2)
want freetype --enable-libfreetype
want fribidi --enable-libfribidi
want harfbuzz --enable-libharfbuzz
[ "$OS" != linux ] || want fontconfig --enable-libfontconfig
want libass --enable-libass
if [ "$PROFILE" = desktop ]; then
  want zvbi --enable-libzvbi
  want davs2 --enable-libdavs2
fi
want libaribcaption --enable-libaribcaption
want dav1d --enable-libdav1d
want libvpx --enable-libvpx
want uavs3d --enable-libuavs3d
want xevd --enable-libxevd
lib highway -
lib brotli -
lib lcms2 -
want libjxl --enable-libjxl
want libopenmpt --enable-libopenmpt
want game-music-emu --enable-libgme
want codec2 --enable-libcodec2
want zimg --enable-libzimg
# Encoders for copying CDs: computers only.
if [ -z "$PHONE" ]; then
  lib libogg -
  want libvorbis --enable-libvorbis
  want opus --enable-libopus
  want lame --enable-libmp3lame
fi

HW=()
if [ "$OS" = linux ]; then
  lib libdrm -
  if [ ! -f "$P/lib/libva.so.2" ]; then rm -f "$D/.done-libva-$(pin_version libva)"; fi
  lib libva -
  lib Vulkan-Headers -
  # NVIDIA's decoder (NVDEC): only free headers (ffnvcodec, MIT). FFmpeg loads the driver's libraries when they are
  # there; nothing of the CUDA toolkit or libnpp, and nothing non-free.
  lib nv-codec-headers -
  HW=(--enable-vaapi --enable-vulkan --enable-ffnvcodec --enable-nvdec)
elif [ "$OS" = android ]; then
  HW=(--enable-jni --enable-mediacodec)
elif [ "$OS" = windows ]; then
  # Not the gfxcapture filter: it records the screen, which no player does.
  HW=(--enable-d3d11va --enable-dxva2 --enable-d3d12va --disable-filter=gfxcapture)
else
  HW=(--enable-videotoolbox)
fi

if [ "$KIND" = server ]; then
  if [ "$PROFILE" = desktop ]; then
    want x264 --enable-libx264
    want x265 --enable-libx265
  fi
  want SVT-AV1 --enable-libsvtav1
  want mbedtls --enable-mbedtls
  want srt --enable-libsrt
  if [ "$OS" = linux ]; then
    lib glslang -
    lib fast_float -
    want libplacebo --enable-libplacebo
    # The CUDA filters are compiled by clang (not nvcc, which would make FFmpeg non-free).
    command -v clang >/dev/null || { echo "clang is missing: the server's CUDA filters are compiled with it." >&2; exit 1; }
    HW+=(--enable-nvenc --enable-cuvid --enable-cuda-llvm)
    if [ "$ARCH" = x86_64 ]; then
      lib amf-headers -; HW+=(--enable-amf)
      want libvpl --enable-libvpl
    fi
  fi
fi

# ---- FFmpeg -----------------------------------------------------------------------------------------------------
# C++ libraries are linked with the compiler's C++ library inside, so a package needs none from the computer: a folder
# that holds only the static one is searched first.
if [ "$OS" = linux ]; then
  mkdir -p "$D/cxx-static"
  ln -sf "$(c++ -print-file-name=libstdc++.a)" "$D/cxx-static/libstdc++.a"
else
  mkdir -p "$D/cxx-static"
fi

PROFILE_FLAGS=()
[ "$PROFILE" != desktop ] || PROFILE_FLAGS=(--enable-gpl)

CONF=(--prefix="$P" --enable-version3 --pkg-config-flags=--static
  --disable-autodetect --disable-doc --disable-debug --enable-iconv)
if [ "$OS" = windows ]; then CONF+=(--enable-w32threads --disable-pthreads); else CONF+=(--enable-pthreads); fi
[ "$ARCH" != x86_64 ] || CONF+=(--x86asmexe=nasm)
EXTRA_LD=""
EXTRA_LIBS="$CXXLIB -lm -lpthread"
if [ "$OS" = windows ]; then
  CONF+=(--enable-cross-compile --target-os=mingw32 --arch="$ARCH" --cross-prefix="$HOST-"
    --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM" --strip="$STRIP" --windres="$WINDRES"
    --pkg-config=pkg-config)
  # Everything inside FFmpeg's own DLLs: no C++ or thread library beside them.
  EXTRA_LD="-static"
  EXTRA_LIBS="$CXXLIB -liconv -lbcrypt"
elif [ -n "$TARGET" ]; then
  # Only FFmpeg's own encoders there (see the top).
  ENC="$(echo $ENC_NATIVE | tr ' ' ',')"
  MUX="flac,wav,ipod,mp4,mp3,ogg,opus"
  CONF+=(--enable-cross-compile --target-os="$([ "$OS" = android ] && echo android || echo darwin)" --arch="$ARCH"
    --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM -g" --strip="$STRIP" --sysroot="$SYSROOT"
    --pkg-config=pkg-config --enable-pic)
  # Pages of 16 KB, as Android 15 devices may have.
  # Android's C library has no iconv before API 28: link GNU libiconv, and fail here (-z defs), not on the phone,
  # if any symbol is left without a library.
  if [ "$OS" = android ]; then EXTRA_LD="-Wl,-z,max-page-size=16384 -Wl,-z,defs"; EXTRA_LIBS="$EXTRA_LIBS -liconv"; fi
fi
if [ "$KIND" = player ]; then
  HWACCELS="$VIDEOTOOLBOX_HWACCELS"
  [ "$OS" != linux ] || HWACCELS="$VAAPI_HWACCELS,$NVDEC_HWACCELS,$VULKAN_HWACCELS"
  [ "$OS" != windows ] || HWACCELS="$D3D11VA_HWACCELS,$D3D12VA_HWACCELS"
  LINK=(--enable-shared --disable-static)
  case "$OS" in ios|tvos|visionos) LINK=(--enable-static --disable-shared) ;; esac
  # Android decodes on the hardware through MediaCodec's decoders, which need no switching on.
  [ "$OS" != android ] || HWACCELS=none
  CONF+=("${LINK[@]}" --disable-network --disable-programs --disable-avdevice
    --disable-encoders --disable-muxers --disable-protocols --disable-hwaccels
    --enable-encoder="$ENC" --enable-muxer="$MUX" --enable-protocol="$PROTOCOLS" --enable-hwaccel="$HWACCELS" $EXTRA_CONFIGURE)
else
  # lavfi (a device to FFmpeg) makes the test sources the server uses; no other device.
  CONF+=(--enable-static --disable-shared --disable-ffplay --enable-network
    --disable-indevs --enable-indev=lavfi --disable-outdevs
    --disable-protocols --enable-protocol="$SERVER_PROTOCOLS")
fi
CONF+=(${HW[@]+"${HW[@]}"} "${LIB_FLAGS[@]}" ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"})

ffmpeg_guard_flags "${CONF[@]:1}"
STAMP="$BUILT_WITH|$(cksum <"$HERE/scripts/patch-ffmpeg.py")|$(cksum <"$HERE/scripts/hide-paths.sh")|$KIND|${CONF[*]}|$(tr '\n' ' ' <"$D/.built")"
BUILT=0
if [ "$KIND" = player ]; then
  if [ -n "$(ls "$P"/lib/libavcodec.so "$P"/lib/libavcodec.dylib "$P"/lib/libavcodec.a "$P"/bin/avcodec-*.dll 2>/dev/null || true)" ]; then BUILT=1; fi
else
  [ ! -x "$P/bin/ffmpeg" ] || BUILT=1
fi
if [ "$BUILT" = 0 ] || [ "$(cat "$P/.built-with" 2>/dev/null)" != "$STAMP" ]; then
  echo "FFmpeg $(pin_version ffmpeg) ($KIND, $PROFILE)" >&2
  unpack ffmpeg
  : >"$LOGS/ffmpeg.log"
  python3 -I "$HERE/scripts/patch-ffmpeg.py" "$SRC/ffmpeg"
  # Vision Pro has no OpenGL ES, which FFmpeg asks VideoToolbox for on every iPhone-like system.
  python3 -I -c 'import sys; p = sys.argv[1]; s = open(p).read(); old = "#if TARGET_OS_IPHONE\n    CFDictionarySetValue(buffer_attributes, kCVPixelBufferOpenGLESCompatibilityKey"; assert old in s, p; open(p, "w").write(s.replace(old, "#if defined(TARGET_OS_VISION) && TARGET_OS_VISION\n#elif TARGET_OS_IPHONE\n    CFDictionarySetValue(buffer_attributes, kCVPixelBufferOpenGLESCompatibilityKey"))' "$SRC/ffmpeg/libavcodec/videotoolbox.c"
  (
    cd "$SRC/ffmpeg"
    # Tests only (ffmpeg-components.sh): libopenh264 is the system's.
    if [ -n "$EXTRA_CONFIGURE" ]; then PKG_CONFIG_LIBDIR="$PKG_CONFIG_LIBDIR:$(env -u PKG_CONFIG_LIBDIR pkg-config --variable pc_path pkg-config)"; fi
    ./configure "${CONF[@]}" --extra-cflags="-I$D/include" --extra-ldflags="-L$D/cxx-static -L$D/lib -L$P/lib $EXTRA_LD" \
      --extra-libs="$EXTRA_LIBS" >"$LOGS/ffmpeg-configure.log" 2>&1 \
      || { tail -20 "$LOGS/ffmpeg-configure.log"; tail -40 ffbuild/config.log; exit 1; }
    ffmpeg_guard_configured
    witty_scrub_ffmpeg . "$P" "$B" "$T" "$HERE"
    # A decoder whose headers are missing is dropped without a word by configure: stop instead.
    if [ "$OS" = windows ]; then
      for h in $(echo "$D3D12VA_HWACCELS" | tr ',' ' ' | tr a-z A-Z); do
        grep -q "^#define CONFIG_${h}_HWACCEL 1" config_components.h || { echo "FFmpeg was configured without $h." >&2; exit 1; }
      done
    fi
    # The server's programs find libva beside them, in lib/.
    if [ "$KIND" = server ] && [ "$OS" = linux ]; then
      printf '%s\n' "LDEXEFLAGS+=-Wl,--disable-new-dtags,-rpath,'\$\$ORIGIN/lib'" >>ffbuild/config.mak
    fi
    {
      echo "FFmpeg components: $(for k in DECODER ENCODER DEMUXER MUXER PARSER BSF FILTER PROTOCOL HWACCEL; do printf '%s=%s ' "$k" "$(grep -c "^#define CONFIG_[A-Z0-9_]*_$k 1" config_components.h)"; done)"
    } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
    run ffmpeg make -j"$JOBS"
    run ffmpeg make install
    # The server's programs are one folder to take: bin/ffmpeg, bin/ffprobe and libva in bin/lib.
    if [ "$KIND" = server ] && [ "$OS" = linux ]; then
      mkdir -p "$P/bin/lib"; cp -L "$P/lib/libva.so.2" "$P/lib/libva-drm.so.2" "$P/bin/lib/"
    fi
    # Android: the libraries use the NDK's shared C++ library, which the app ships beside them.
    if [ "$OS" = android ]; then cp "$SYSROOT/usr/lib/aarch64-linux-android/libc++_shared.so" "$P/lib/"; fi
    mkdir -p "$P/share/ffmpeg-config"
    cp config.h config_components.h "$P/share/ffmpeg-config/"
    cp configure "$P/share/ffmpeg-config/configure"
    printf '%s' "$STAMP" >"$P/.built-with"
  )
  grep -i "^License" "$LOGS/ffmpeg-configure.log" || true
fi
if [ "$KIND" = server ] && [ "$OS" = linux ]; then
  newest="$(cat "$P/bin/ffmpeg" "$P/bin/ffprobe" "$P"/bin/lib/* | grep -ao 'GLIBC_2\.[0-9.]*' | cut -d_ -f2 | sort -V | tail -1)"
  echo "The programs need glibc $newest."
  if [ -n "${WMP_GLIBC_MAX:-}" ] && [ "$(printf '%s\n%s\n' "$newest" "$WMP_GLIBC_MAX" | sort -V | tail -1)" != "$WMP_GLIBC_MAX" ]; then
    echo "That is newer than $WMP_GLIBC_MAX: build on an older system." >&2; exit 1
  fi
fi
# The server's programs are packed as they are, so they are searched here. (The player's libraries are searched in
# each package, where their load paths have been rewritten.)
if [ "$KIND" = server ]; then witty_check_paths --folder "$T" --folder "$P" "$P/bin/ffmpeg" "$P/bin/ffprobe"; fi
if [ "$KIND" = server ] && [ "$OS" = linux ]; then witty_check_paths --folder "$T" --folder "$P" "$P/bin/lib"; fi
echo "$T/downloads/$(pin_file ffmpeg)" >>"$P/ffmpeg-sources.txt"
# Apple has no libstdc++: a .pc file that names it breaks whoever links by pkg-config (ffmpeg-sys does).
case "$OS" in
  darwin|ios|tvos|visionos)
    for pc in "$D"/lib/pkgconfig/*.pc "$P"/lib/pkgconfig/*.pc; do
      [ -f "$pc" ] || continue
      sed 's/-lstdc++/-lc++/g' "$pc" >"$pc.new" && mv "$pc.new" "$pc"
    done
    ;;
esac
# Static libraries are linked by the program that uses them: everything goes beside FFmpeg's, and link.txt says what.
case "$OS" in
  ios|tvos|visionos)
    cp "$D"/lib/*.a "$P/lib/"
    libs="$(PKG_CONFIG_LIBDIR="$P/lib/pkgconfig:$D/lib/pkgconfig" pkg-config --static --libs libavfilter libavformat libavcodec libswscale libswresample libavutil)"
    # The build folder's libraries are beside FFmpeg's now, and Apple's C++ library is libc++.
    echo "-L$P/lib $libs -lc++ -liconv -lm" | sed -e "s|$D/lib|$P/lib|g" -e 's/-lstdc++/-lc++/g' >"$P/link.txt"
    ;;
esac
echo "FFmpeg is in $P"
