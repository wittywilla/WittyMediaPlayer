#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The player's own FFmpeg for a system other than the one building it, with the same component lists as the desktop
# builds (scripts/ffmpeg-components.sh): every decoder, demuxer, parser, bitstream filter and filter, no network code,
# no disc-decryption library, never non-free.
#
#   bash scripts/setup-toolchain-cross.sh <Rust target>
#
#   aarch64-apple-ios, aarch64-apple-ios-sim,           on macOS with Xcode: static libraries (an iPhone, iPad,
#   aarch64-apple-tvos, aarch64-apple-tvos-sim,          Apple TV or Vision Pro app links them in), VideoToolbox
#   aarch64-apple-visionos, aarch64-apple-visionos-sim   decoding; with every library (scripts/build-ffmpeg.sh)
#   aarch64-linux-android                                on Linux (x86-64), the same recipe; also Meta Quest
#   armv7-linux-androideabi, x86_64-linux-android        on Linux (x86-64) with the Android NDK (ANDROID_NDK_HOME, or
#                                                        r29 is fetched): shared libraries for the APK, MediaCodec
#   x86_64-unknown-freebsd                              on Linux with clang and lld: FreeBSD 14.5's own base system
#                                                        is fetched as the sysroot; shared libraries, software decoding
#   aarch64-pc-windows-msvc, aarch64-pc-windows-gnullvm on Linux (x86-64): llvm-mingw is fetched; DLLs with both
#                                                        MinGW (.dll.a) and MSVC (.lib) import libraries, D3D11VA
#   x86_64-pc-windows-gnu                               on Linux (x86-64) with MinGW-w64 on PATH (msvcrt, posix:
#                                                        Ubuntu's gcc-mingw-w64-x86-64-posix and
#                                                        mingw-w64-x86-64-dev, installed or unpacked); D3D11VA
#                                                        and D3D12VA. The headers need d3d12video.h: Ubuntu 24.04's
#                                                        (11.0) lack it, 26.04's (13.0) have it
#   armv7-unknown-linux-gnueabihf,                       on Linux (x86-64 or ARM) or an Apple silicon Mac: Zig is
#   aarch64-unknown-linux-gnu                            fetched as the compiler, for glibc 2.28. Only for Amazon's
#                                                        Vega OS (Fire TV; the second is the SDK's virtual device),
#                                                        not for desktop Linux. Shared libraries, software decoding
#                                                        only: the TV's own player decodes on the hardware. Amazon's
#                                                        SDK is not used
#
# The iPhone, iPad, Apple TV, Vision Pro, Android and Vega builds are for app stores: they are always the "store" profile, LGPL only,
# and the guard in ffmpeg-components.sh stops the build otherwise. The others follow WMP_FFMPEG_PROFILE.
# The encoders CD copying uses from outside FFmpeg (LAME, Opus, Vorbis) are built here for Windows, as
# setup-toolchain.sh builds them, and left out elsewhere: FFmpeg's own encoders stay. zlib is the system's on Apple, Android and FreeBSD (each has it as a public library), and built
# here for Windows and Vega.
#
# Everything lands in $WMP_TOOLCHAIN/<target> (default ~/.wittymediaplayer-toolchain-cross); delete it to remove it.
# The last line printed is the folder to give cargo as FFMPEG_DIR. Lines before it starting "export " are the rest of
# what cargo needs for the target (the sysroot for bindgen, the linker), for `eval`.
set -euo pipefail

TARGET="${1:?which Rust target? see the top of this script}"
FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
ZLIB_VERSION=1.4
ZLIB_SHA256=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
OGG_VERSION=1.3.6
OGG_SHA256=83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638
VORBIS_VERSION=1.3.7
VORBIS_SHA256=0e982409a9c3fc82ee06e08205b1355e5c6aa4c36bca58146ef399621b0ce5ab
OPUS_VERSION=1.6.1
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
LAME_VERSION=4.1
LAME_SHA256=9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11
NDK_VERSION=r29
NDK_SHA256=4abbbcdc842f3d4879206e9695d52709603e52dd68d3c1fff04b3b5e7a308ecf
ANDROID_API=26
FREEBSD_VERSION=14.5-RELEASE
FREEBSD_BASE_SHA256=d16b68fe0e9e136ce67ab1084042c848bbffecd1eb295f206bd1c6785deb45a4
LLVM_MINGW_VERSION=20261215
LLVM_MINGW_SHA256=7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be
ZIG_VERSION=0.17.1
ZIG_SHA256_X86_64_LINUX=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
ZIG_SHA256_AARCH64_LINUX=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795
ZIG_SHA256_AARCH64_MACOS=75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ROOT="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-cross}"
mkdir -p "$ROOT/downloads"
ROOT="$(cd "$ROOT" && pwd)"
T="$ROOT/$TARGET"
P="$T/ffmpeg-min"
. "$HERE/scripts/hide-paths.sh"
# Sources are built where the path names nobody (scripts/hide-paths.sh).
S="$(witty_build_root "$ROOT/$TARGET")/src"
mkdir -p "$S" "$P/include" "$P/lib"
MAPS="$(witty_c_maps "$ROOT=/witty-toolchain")"
JOBS="${WMP_JOBS:-$(nproc 2>/dev/null || sysctl -n hw.ncpu)}"
say() { echo "$*" >&2; }

fetch() { # <url> <file> <sha256>
  local out="$ROOT/downloads/$2"
  if [ ! -s "$out" ]; then
    curl -fsSL --retry 3 -o "$out.part" "$1"
    mv "$out.part" "$out"
  fi
  echo "$3  $out" | { if command -v sha256sum >/dev/null; then sha256sum -c --quiet -; else shasum -a 256 -c --quiet -; fi; } \
    || { say "$2 is not the file this script expects; stopping."; exit 1; }
}

# Phones and TVs (and Meta Quest, as Android) are scripts/build-ffmpeg.sh, with every reader and its library.
case "$TARGET" in
  aarch64-apple-ios|aarch64-apple-ios-sim|aarch64-apple-tvos|aarch64-apple-tvos-sim|aarch64-apple-visionos|aarch64-apple-visionos-sim|aarch64-linux-android)
    WMP_TOOLCHAIN="$ROOT" WMP_FFMPEG_KIND=player WMP_FFMPEG_TARGET="$TARGET" WMP_JOBS="$JOBS" bash "$HERE/scripts/build-ffmpeg.sh" >&2
    if [ -f "$P/link.txt" ]; then
      # Static libraries: what else the program links, for cargo (this target's builds only).
      flags=""
      for f in $(cat "$P/link.txt"); do flags="$flags -C link-arg=$f"; done
      echo "export CARGO_TARGET_$(echo "$TARGET" | tr a-z- A-Z_)_RUSTFLAGS='${flags# }'"
    else
      ndk="${ANDROID_NDK_HOME:-}"
      [ -d "$ndk/toolchains" ] || ndk="$(ls -d "$ROOT"/android-ndk-[0-9]* | tail -1)"
      echo "export SYSROOT=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/sysroot | head -1)"
    fi
    echo "$P"
    exit 0
    ;;
esac

# The licence profile: the store builds are LGPL only, whatever the environment says.
case "$TARGET" in
  *-apple-ios*|*-apple-tvos*|*-apple-visionos*|*-android*|armv7-unknown-linux-gnueabihf|aarch64-unknown-linux-gnu) export WMP_FFMPEG_PROFILE=store ;;
  *) export WMP_FFMPEG_PROFILE="${WMP_FFMPEG_PROFILE:-desktop}" ;;
esac
. "$HERE/scripts/ffmpeg-components.sh"
# Windows' hardware decoders, as the desktop build (setup-toolchain.sh) has them.

# What each target is built with: FFmpeg's names for the system and processor, the compiler, and what decodes on the
# hardware.
EXTRA_CONF=()
SYSROOT=""
EXPORTS=()
SHARED=1
case "$TARGET" in
  armv7-linux-androideabi|x86_64-linux-android)
    if [ -z "${ANDROID_NDK_HOME:-}" ] || [ ! -d "$ANDROID_NDK_HOME/toolchains" ]; then
      fetch "https://dl.google.com/android/repository/android-ndk-$NDK_VERSION-linux.zip" "android-ndk-$NDK_VERSION-linux.zip" "$NDK_SHA256"
      [ -d "$ROOT/android-ndk-$NDK_VERSION" ] || (cd "$ROOT" && unzip -q "downloads/android-ndk-$NDK_VERSION-linux.zip")
      ANDROID_NDK_HOME="$ROOT/android-ndk-$NDK_VERSION"
    fi
    BIN="$(ls -d "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin | head -1)"
    SYSROOT="$(dirname "$BIN")/sysroot"
    case "$TARGET" in
      armv7-linux-androideabi) CC="$BIN/armv7a-linux-androideabi$ANDROID_API-clang"; ARCH=arm; EXTRA_CONF=(--cpu=armv7-a --enable-neon) ;;
      x86_64-linux-android) CC="$BIN/x86_64-linux-android$ANDROID_API-clang"; ARCH=x86_64; EXTRA_CONF=(--x86asmexe=nasm) ;;
    esac
    # Pages of 16 KB, as Android 15 devices may have.
    FLAGS="-fPIC"
    LDFLAGS_EXTRA="-Wl,-z,max-page-size=16384"
    OS=android
    EXTRA_CONF+=(--ar="$BIN/llvm-ar" --ranlib="$BIN/llvm-ranlib" --nm="$BIN/llvm-nm" --strip="$BIN/llvm-strip"
      --enable-zlib --enable-jni --enable-mediacodec)
    EXPORTS+=("export SYSROOT=$SYSROOT")
    ;;
  x86_64-unknown-freebsd)
    command -v clang >/dev/null && command -v ld.lld >/dev/null || { say "clang and lld build for FreeBSD."; exit 1; }
    fetch "https://download.freebsd.org/releases/amd64/$FREEBSD_VERSION/base.txz" "freebsd-$FREEBSD_VERSION-base.txz" "$FREEBSD_BASE_SHA256"
    SYSROOT="$ROOT/freebsd-$FREEBSD_VERSION-sysroot"
    if [ ! -f "$SYSROOT/usr/include/stdio.h" ]; then
      mkdir -p "$SYSROOT"
      tar -xf "$ROOT/downloads/freebsd-$FREEBSD_VERSION-base.txz" -C "$SYSROOT" ./lib ./usr/include ./usr/lib ./usr/libdata 2>/dev/null \
        || tar -xf "$ROOT/downloads/freebsd-$FREEBSD_VERSION-base.txz" -C "$SYSROOT" lib usr/include usr/lib usr/libdata
    fi
    # The compiler and linker for FreeBSD: the build machine's clang, told the target and the sysroot.
    mkdir -p "$T/bin"
    cat >"$T/bin/cc" <<CC
#!/bin/sh
exec clang --target=x86_64-unknown-freebsd14 --sysroot="$SYSROOT" -fuse-ld=lld "\$@"
CC
    chmod +x "$T/bin/cc"
    CC="$T/bin/cc"
    FLAGS="-fPIC"
    OS=freebsd ARCH=x86_64
    EXTRA_CONF=(--ar=ar --ranlib=ranlib --nm=nm --strip=strip --x86asmexe=nasm --enable-zlib)
    EXPORTS+=("export SYSROOT=$SYSROOT" "export CARGO_TARGET_X86_64_UNKNOWN_FREEBSD_LINKER=$T/bin/cc"
      "export CC_x86_64_unknown_freebsd=$T/bin/cc" "export AR_x86_64_unknown_freebsd=ar")
    ;;
  aarch64-pc-windows-msvc|aarch64-pc-windows-gnullvm)
    [ "$(uname -s)" = Linux ] || { say "Windows on ARM is built on Linux (x86-64), with llvm-mingw."; exit 1; }
    fetch "https://github.com/mstorsjo/llvm-mingw/releases/download/$LLVM_MINGW_VERSION/llvm-mingw-$LLVM_MINGW_VERSION-ucrt-ubuntu-22.04-x86_64.tar.xz" \
      "llvm-mingw-$LLVM_MINGW_VERSION.tar.xz" "$LLVM_MINGW_SHA256"
    MINGW="$ROOT/llvm-mingw-$LLVM_MINGW_VERSION-ucrt-ubuntu-22.04-x86_64"
    [ -d "$MINGW" ] || tar -xf "$ROOT/downloads/llvm-mingw-$LLVM_MINGW_VERSION.tar.xz" -C "$ROOT"
    export PATH="$MINGW/bin:$PATH"
    HOST=aarch64-w64-mingw32 CC=aarch64-w64-mingw32-clang
    FLAGS=""
    OS=mingw32 ARCH=aarch64
    ;;
  x86_64-pc-windows-gnu)
    HOST=x86_64-w64-mingw32 CC=x86_64-w64-mingw32-gcc
    command -v "$CC" >/dev/null || { say "$CC isn't on PATH (gcc-mingw-w64-x86-64-posix, mingw-w64-x86-64-dev)."; exit 1; }
    command -v nasm >/dev/null || { say "nasm isn't on PATH."; exit 1; }
    FLAGS=""
    # All static: the posix MinGW would otherwise leave FFmpeg needing libwinpthread-1.dll.
    LDFLAGS_EXTRA="-static"
    OS=mingw32 ARCH=x86_64
    EXTRA_CONF=(--x86asmexe=nasm)
    # What cargo needs: the compiler for the C in the crates, the linker, and MinGW's headers for bindgen.
    INC="$(cd "$(dirname "$($CC -print-file-name=libpthread.a)")/../include" && pwd)"
    EXPORTS+=("export CC_x86_64_pc_windows_gnu=$CC" "export CXX_x86_64_pc_windows_gnu=$HOST-g++"
      "export AR_x86_64_pc_windows_gnu=$HOST-ar" "export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=$CC"
      "export BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnu='--target=$HOST -idirafter $INC'")
    ;;
  armv7-unknown-linux-gnueabihf|aarch64-unknown-linux-gnu)
    case "$(uname -s)-$(uname -m)" in
      Linux-x86_64) ZIG_HOST=x86_64-linux ZIG_SHA256="$ZIG_SHA256_X86_64_LINUX" ;;
      Linux-aarch64) ZIG_HOST=aarch64-linux ZIG_SHA256="$ZIG_SHA256_AARCH64_LINUX" ;;
      Darwin-arm64) ZIG_HOST=aarch64-macos ZIG_SHA256="$ZIG_SHA256_AARCH64_MACOS" ;;
      *) say "$TARGET is built on Linux (x86-64 or ARM) or an Apple silicon Mac."; exit 1 ;;
    esac
    fetch "https://ziglang.org/download/$ZIG_VERSION/zig-$ZIG_HOST-$ZIG_VERSION.tar.xz" "zig-$ZIG_HOST-$ZIG_VERSION.tar.xz" "$ZIG_SHA256"
    ZIG="$ROOT/zig-$ZIG_HOST-$ZIG_VERSION"
    [ -x "$ZIG/zig" ] || tar -xf "$ROOT/downloads/zig-$ZIG_HOST-$ZIG_VERSION.tar.xz" -C "$ROOT"
    # Every Fire TV with Vega has at least a Cortex-A7's instructions, with NEON and VFPv4. The glibc is old on
    # purpose: Vega's own version isn't documented.
    case "$TARGET" in
      armv7-*) ARCH=arm ZIG_TARGET=arm-linux-gnueabihf.2.28 ZIG_CPU=-mcpu=cortex_a7 LIBC_ARCH=arm ;;
      *) ARCH=aarch64 ZIG_TARGET=aarch64-linux-gnu.2.28 ZIG_CPU="" LIBC_ARCH=aarch64 ;;
    esac
    OS=linux
    FLAGS="-fPIC"
    # Wrappers, since configure and cargo each want one program. The C compiler and the linker drop other
    # toolchains' names for the processor, which zig does not take. No sanitizer: zig adds one to unoptimised C.
    # A shared library is stripped and looks for the other libraries in its own folder.
    mkdir -p "$T/bin"
    ZIG_ENV="export ZIG_GLOBAL_CACHE_DIR=\"$ROOT/zig-cache\" ZIG_LOCAL_CACHE_DIR=\"$ROOT/zig-cache\""
    cat >"$T/bin/cc" <<CC
#!/bin/sh
$ZIG_ENV
shared=
for a in "\$@"; do
  shift
  case "\$a" in
    --target=*|-march=*|-mcpu=*|-mtune=*|-mfpu=*) continue ;;
    -shared) shared=1 ;;
  esac
  set -- "\$@" "\$a"
done
[ -z "\$shared" ] || set -- "\$@" -s '-Wl,-rpath,\$ORIGIN'
exec "$ZIG/zig" cc -target $ZIG_TARGET $ZIG_CPU -fno-sanitize=undefined "\$@"
CC
    # Rust names GCC's unwinder, which zig has as libunwind, and may pass linker fixes zig doesn't know.
    # Not named "link" or "ld": rustc reads the arguments to pass from the name.
    cat >"$T/bin/linker" <<LINK
#!/bin/sh
$ZIG_ENV
for a in "\$@"; do
  shift
  case "\$a" in
    --target=*|-march=*|-mcpu=*|-Wl,--fix-cortex-a8|-Wl,--fix-cortex-a53-843419|-Wl,--no-undefined-version) continue ;;
    -lgcc_s) a=-lunwind ;;
  esac
  set -- "\$@" "\$a"
done
exec "$ZIG/zig" cc -target $ZIG_TARGET $ZIG_CPU "\$@"
LINK
    for tool in ar ranlib; do
      printf '#!/bin/sh\n%s\nexec "%s" %s "$@"\n' "$ZIG_ENV" "$ZIG/zig" "$tool" >"$T/bin/$tool"
    done
    chmod +x "$T/bin/cc" "$T/bin/linker" "$T/bin/ar" "$T/bin/ranlib"
    CC="$T/bin/cc"
    # The libraries are stripped as they are linked (above), so configure's strip, which knows only this computer's
    # own programs, stays off. The hardware decoders are named too, though nothing switches them on.
    EXTRA_CONF=(--ar="$T/bin/ar" --ranlib="$T/bin/ranlib" --nm=nm --disable-stripping --enable-zlib
      --disable-v4l2-m2m --disable-vaapi --disable-vulkan)
    MARK_EXTRA="zig $ZIG_VERSION, zlib $ZLIB_VERSION"
    # What cargo needs: the compiler for the C in the crates, the linker, and zig's glibc headers for bindgen.
    INC="-nostdlibinc -D__GLIBC_MINOR__=28"
    for d in "$LIBC_ARCH-linux-gnu" generic-glibc "$LIBC_ARCH-linux-any" any-linux-any; do
      [ -d "$ZIG/lib/libc/include/$d" ] || { say "Zig has no headers in lib/libc/include/$d."; exit 1; }
      INC="$INC -isystem $ZIG/lib/libc/include/$d"
    done
    VAR="${TARGET//-/_}"
    EXPORTS+=("export CARGO_TARGET_$(echo "$VAR" | tr a-z A-Z)_LINKER=$T/bin/linker" "export CC_$VAR=$T/bin/cc"
      "export AR_$VAR=$T/bin/ar" "export BINDGEN_EXTRA_CLANG_ARGS_$VAR='--target=$TARGET $INC'")
    ;;
  *) say "No cross build for $TARGET: see the top of this script."; exit 1 ;;
esac
if [ "$OS" = mingw32 ]; then
  # Windows' own threads, so no winpthread DLL. Not the gfxcapture filter: it records the screen, which no player
  # does, and is C++ that would bring a C++ runtime. The encoders CD copying uses are all in (ffmpeg-components.sh).
  EXTRA_CONF+=(--cross-prefix="$HOST-" --enable-w32threads --disable-pthreads --enable-zlib --disable-filter=gfxcapture
    --enable-d3d11va --enable-dxva2 --enable-d3d12va --enable-hwaccel="$D3D11VA_HWACCELS,$D3D12VA_HWACCELS"
    --enable-libmp3lame --enable-libopus --enable-libvorbis)
  PKG_CONFIG_FOR="$T/pkg-config"
else
  EXTRA_CONF+=(--enable-pthreads)
  # Only FFmpeg's own encoders here (see the top).
  ENC="$(echo $ENC_NATIVE | tr ' ' ',')"
  MUX="flac,wav,ipod,mp4,mp3,ogg,opus"
  PKG_CONFIG_FOR=false
fi

# zlib for Vega: what the TV has of it isn't documented.
if [ "$OS" = linux ] && [ ! -f "$P/lib/libz.a" ]; then
  fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256"
  rm -rf "$S/zlib-$ZLIB_VERSION"
  tar -xf "$ROOT/downloads/zlib-$ZLIB_VERSION.tar.gz" -C "$S"
  # CHOST, so that on a Mac zlib doesn't pick Apple's tools.
  (cd "$S/zlib-$ZLIB_VERSION" && CHOST="$TARGET" CC="$CC" AR="$T/bin/ar" RANLIB="$T/bin/ranlib" CFLAGS="-O2 -fPIC -w${MAPS:+ $MAPS}" \
    ./configure --static >"$T/deps-build.log" 2>&1 && make libz.a >>"$T/deps-build.log" 2>&1 \
    && cp libz.a "$P/lib/" && cp zlib.h zconf.h "$P/include/") || { tail -30 "$T/deps-build.log" >&2; exit 1; }
fi

# zlib for Windows (the other systems have their own).
if [ "$OS" = mingw32 ] && [ ! -f "$P/lib/libz.a" ]; then
  fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256"
  rm -rf "$S/zlib-$ZLIB_VERSION"
  tar -xf "$ROOT/downloads/zlib-$ZLIB_VERSION.tar.gz" -C "$S"
  (cd "$S/zlib-$ZLIB_VERSION" && make -s -f win32/Makefile.gcc CC="$CC" AR="$HOST-ar" RC="$HOST-windres" libz.a CFLAGS="-O2 -w${MAPS:+ $MAPS}" >/dev/null \
    && cp libz.a "$P/lib/" && cp zlib.h zconf.h "$P/include/")
fi

# LAME for MP3 (LGPL), Opus and Vorbis (BSD), as static libraries inside FFmpeg's own.
if [ "$OS" = mingw32 ]; then
  build_lib() { # <folder> <configure flags>
    local src="$S/$1"; shift
    (cd "$src" && CC="$CC" CFLAGS="-O2 -w${MAPS:+ $MAPS}" CPPFLAGS="-I$P/include" LDFLAGS="-L$P/lib" ./configure --host="$HOST" --prefix="$P" --disable-shared --enable-static "$@" >"$T/deps-build.log" 2>&1 \
      && make -j"$JOBS" >>"$T/deps-build.log" 2>&1 && make install >>"$T/deps-build.log" 2>&1) || { tail -30 "$T/deps-build.log" >&2; exit 1; }
  }
  if [ ! -f "$P/lib/libmp3lame.a" ] || [ ! -f "$P/lib/libopus.a" ] || [ ! -f "$P/lib/libvorbisenc.a" ]; then
    fetch "https://downloads.xiph.org/releases/ogg/libogg-$OGG_VERSION.tar.gz" "libogg-$OGG_VERSION.tar.gz" "$OGG_SHA256"
    fetch "https://downloads.xiph.org/releases/vorbis/libvorbis-$VORBIS_VERSION.tar.gz" "libvorbis-$VORBIS_VERSION.tar.gz" "$VORBIS_SHA256"
    fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz" "opus-$OPUS_VERSION.tar.gz" "$OPUS_SHA256"
    fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" "lame-$LAME_VERSION.tar.gz" "$LAME_SHA256"
    for a in "libogg-$OGG_VERSION" "libvorbis-$VORBIS_VERSION" "opus-$OPUS_VERSION" "lame-$LAME_VERSION"; do
      rm -rf "$S/$a"
      tar -xzf "$ROOT/downloads/$a.tar.gz" -C "$S"
    done
    build_lib "libogg-$OGG_VERSION"
    build_lib "libvorbis-$VORBIS_VERSION" --with-ogg="$P" --disable-oggtest
    build_lib "opus-$OPUS_VERSION" --disable-doc --disable-extra-programs --disable-stack-protector --disable-hardening
    # Without LAME's hardening, which with MinGW would bring one more runtime library.
    build_lib "lame-$LAME_VERSION" --disable-frontend --disable-decoder --disable-hardening
  fi
  # FFmpeg asks pkg-config about Opus and Vorbis; this answers for what was just built.
  cat >"$PKG_CONFIG_FOR" <<SHIM
#!/bin/sh
case "\$*" in
  *--exists*|*--atleast-version*|*--print-errors*) exit 0 ;;
  *--version*|*--modversion*) echo 9.9.9; exit 0 ;;
  *--cflags*opus*) echo "-I$P/include/opus"; exit 0 ;;
  *--cflags*) echo "-I$P/include"; exit 0 ;;
  *--libs*opus*) echo "-L$P/lib -lopus"; exit 0 ;;
  *--libs*vorbisenc*) echo "-L$P/lib -lvorbisenc -lvorbis -logg"; exit 0 ;;
  *--libs*vorbis*) echo "-L$P/lib -lvorbis -logg"; exit 0 ;;
  *--libs*ogg*) echo "-L$P/lib -logg"; exit 0 ;;
esac
exit 1
SHIM
  chmod +x "$PKG_CONFIG_FOR"
fi

CROSS_BUILT_WITH="cross-2|$TARGET|$ENC|$MUX|$PROTOCOLS|$WMP_FFMPEG_PROFILE|${EXTRA_CONF[*]}|${LDFLAGS_EXTRA:-}${MARK_EXTRA:+|$MARK_EXTRA}|$(cksum <"$HERE/scripts/patch-ffmpeg.py")|$(cksum <"$HERE/scripts/hide-paths.sh")"
LIB_MARK="$P/lib/libavcodec.a"
[ "$SHARED" = 0 ] || LIB_MARK="$({ ls "$P"/lib/libavcodec.so "$P"/bin/avcodec-*.dll 2>/dev/null || true; } | head -1)"
if [ -z "$LIB_MARK" ] || [ ! -f "$LIB_MARK" ] || [ "$(cat "$P/.built-with" 2>/dev/null)" != "$CROSS_BUILT_WITH" ]; then
  fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
  rm -rf "$S/ffmpeg-$FFMPEG_VERSION"
  tar -xf "$ROOT/downloads/ffmpeg-$FFMPEG_VERSION.tar.xz" -C "$S"
  python3 -I "$HERE/scripts/patch-ffmpeg.py" "$S/ffmpeg-$FFMPEG_VERSION"
  if [ "$SHARED" = 1 ]; then LINK=(--enable-shared --disable-static); else LINK=(--enable-static --disable-shared); fi
  ffmpeg_guard_flags ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"} "${EXTRA_CONF[@]}"
  (
    cd "$S/ffmpeg-$FFMPEG_VERSION"
    ./configure --prefix="$P" --enable-cross-compile --target-os="$OS" --arch="$ARCH" --cc="$CC" \
      ${SYSROOT:+--sysroot="$SYSROOT"} "${LINK[@]}" --enable-version3 --pkg-config="$PKG_CONFIG_FOR" --enable-pic \
      --disable-autodetect --disable-network --disable-programs --disable-doc --disable-debug --disable-avdevice \
      --disable-encoders --disable-muxers --disable-protocols --disable-hwaccels \
      --enable-encoder="$ENC" --enable-muxer="$MUX" --enable-protocol="$PROTOCOLS" \
      "${EXTRA_CONF[@]}" ${PROFILE_FLAGS[@]+"${PROFILE_FLAGS[@]}"} \
      --extra-cflags="$FLAGS -I$P/include${MAPS:+ $MAPS}" --extra-ldflags="$FLAGS -L$P/lib ${LDFLAGS_EXTRA:-}" \
      >"$T/ffmpeg-configure.log" 2>&1 || { tail -20 "$T/ffmpeg-configure.log" >&2; tail -30 ffbuild/config.log >&2; exit 1; }
    ffmpeg_guard_configured
    witty_scrub_ffmpeg . "$P" "$S" "$ROOT" "$HERE"
    # Vega: ARM's vector assembly is in, and no decoder that uses the hardware is.
    if [ "$OS" = linux ]; then
      # zig links glibc 2.28's sysctl(), but its headers are a newer glibc's, which have no sys/sysctl.h: not used.
      sed 's/^#define HAVE_SYSCTL 1$/#define HAVE_SYSCTL 0/' config.h >config.h.new && mv config.h.new config.h
      grep -q '^#define HAVE_NEON_EXTERNAL 1' config.h || { say "FFmpeg was configured without its NEON assembly."; exit 1; }
      if grep -qE '^#define CONFIG_[A-Z0-9_]*(_HWACCEL|_V4L2M2M_DECODER|_MEDIACODEC_DECODER) 1' config_components.h; then
        say "FFmpeg was configured with a hardware decoder."; exit 1
      fi
    fi
    # A decoder whose headers are missing is dropped without a word by configure: stop instead.
    if [ "$OS" = mingw32 ]; then
      for h in $(echo "$D3D12VA_HWACCELS" | tr ',' ' ' | tr a-z A-Z); do
        grep -q "^#define CONFIG_${h}_HWACCEL 1" config_components.h || { say "FFmpeg was configured without $h: the MinGW headers lack something for it."; exit 1; }
      done
    fi
    {
      echo "FFmpeg components ($TARGET, $WMP_FFMPEG_PROFILE): $(for k in DECODER ENCODER DEMUXER MUXER PARSER BSF FILTER PROTOCOL HWACCEL; do printf '%s=%s ' "$k" "$(grep -c "^#define CONFIG_[A-Z0-9_]*_$k 1" config_components.h)"; done)"
    } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}" >&2
    make -s -j"$JOBS" >"$T/ffmpeg-build.log" 2>&1 || { tail -30 "$T/ffmpeg-build.log" >&2; exit 1; }
    make -s install >>"$T/ffmpeg-build.log" 2>&1
  )
  grep -i "^License" "$T/ffmpeg-configure.log" >&2 || true
  # Rust's MSVC target links import libraries by their MSVC names (avcodec.lib), made from FFmpeg's .def files.
  if [ "$OS" = mingw32 ] && [ "$ARCH" = aarch64 ]; then
    for dll in "$P"/bin/av*.dll "$P"/bin/sw*.dll; do
      name="$(basename "$dll" .dll)"
      base="${name%-*}"
      def="$({ ls "$P/lib/$name.def" "$P/bin/$name.def" "$P/lib/$base.def" 2>/dev/null || true; } | head -1)"
      [ -n "$def" ] || { say "No .def file for $name."; exit 1; }
      aarch64-w64-mingw32-dlltool -m arm64 -d "$def" -l "$P/lib/$base.lib" -D "$name.dll"
    done
  fi
  printf '%s' "$CROSS_BUILT_WITH" >"$P/.built-with"
fi

for e in ${EXPORTS[@]+"${EXPORTS[@]}"}; do echo "$e"; done
echo "$P"
