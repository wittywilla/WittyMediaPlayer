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
# Needs a C compiler, make, CMake, Ninja, NASM (x86_64 only), curl and xz, from the system (on Linux also
# Python 3, which runs the Meson that libdrm is built with):
#   Debian or Ubuntu:  sudo apt install build-essential cmake ninja-build nasm curl xz-utils pkg-config python3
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
# Linux only: VA-API (libva, MIT) for hardware decoding, built here so the package carries its own. libdrm (MIT)
# is built static inside libva-drm, so nothing but the kernel's DRM interface is needed from the computer; Meson
# (Apache-2.0) is only the tool that builds it. The VA drivers stay the system's.
LIBVA_VERSION=2.24.1
LIBVA_SHA256=eec6050b52876f229bd35e9df17cd31a06785e18e6f7990c445b584628483d67
LIBDRM_VERSION=2.4.134
LIBDRM_SHA256=ac5e74d157830eb8bee44c6a6bf3ad49774ef0dd2a72bdad74a8f20308b52a95
# Linux only: the Vulkan headers (Apache-2.0 or MIT), for hardware decoding through Vulkan video where a driver has no
# VA-API. Only headers: FFmpeg loads the computer's own Vulkan loader (part of its graphics stack) when it is there.
# Not newer than 1.4.369: later ones dropped a name FFmpeg 9.1 still uses (VK_KHR_PORTABILITY_SUBSET_EXTENSION_NAME).
VULKAN_HEADERS_VERSION=1.4.369
VULKAN_HEADERS_SHA256=a63c6efc6f611e46aa83d65947398d548a718d3a32075e7b2238a930b3a42ced
MESON_VERSION=1.13.1
MESON_SHA256=5d9174368bcbd90902a8283311ac28f8d8a4aca7e0a01a8da4d547917add3cf2
LAME_VERSION=4.1
LAME_SHA256=9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11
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
  [ -s "$out" ] || curl -fsSL --retry 5 --retry-all-errors -o "$out" "$1"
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

# Linux: VA-API, for hardware video decoding. libva (and its DRM half, libva-drm) is built here, shared, and
# ships in the package beside FFmpeg, so the player never uses the computer's libva. libdrm goes in static
# (libva-drm needs nothing from the computer but the kernel). The VA *drivers* (iHD, i965, radeonsi, nouveau) are
# part of the system's graphics stack and are never shipped: libva looks for them in the standard system folders
# below, or where LIBVA_DRIVERS_PATH says. No X11, GLX or Wayland backend, which would load more of the system.
# What FFmpeg is built with: the lists both the parts below read.
. "$HERE/scripts/ffmpeg-components.sh"
VAAPI_CONFIGURE=""
if [ "$OS" = Linux ]; then
  case "$ARCH" in
    x86_64) MULTIARCH=x86_64-linux-gnu ;;
    aarch64) MULTIARCH=aarch64-linux-gnu ;;
  esac
  LIBVA_DRIVERS_DEFAULT="/usr/lib/$MULTIARCH/dri:/usr/lib64/dri:/usr/lib/dri"
  if [ ! -f "$P/lib/libva.so.2" ] || [ ! -f "$P/lib/libva-drm.so.2" ] || [ "$(cat "$P/.libva-built-with" 2>/dev/null)" != "$LIBVA_VERSION|$LIBDRM_VERSION|$LIBVA_DRIVERS_DEFAULT|no-rpath" ]; then
    command -v python3 >/dev/null || { echo "python3 is missing: it runs the Meson that libdrm is built with." >&2; exit 1; }
    fetch "https://github.com/mesonbuild/meson/releases/download/$MESON_VERSION/meson-$MESON_VERSION.tar.gz" "meson-$MESON_VERSION.tar.gz" "$MESON_SHA256"
    fetch "https://dri.freedesktop.org/libdrm/libdrm-$LIBDRM_VERSION.tar.xz" "libdrm-$LIBDRM_VERSION.tar.xz" "$LIBDRM_SHA256"
    fetch "https://github.com/intel/libva/releases/download/$LIBVA_VERSION/libva-$LIBVA_VERSION.tar.bz2" "libva-$LIBVA_VERSION.tar.bz2" "$LIBVA_SHA256"
    untar "meson-$MESON_VERSION" "meson-$MESON_VERSION.tar.gz"
    untar "libdrm-$LIBDRM_VERSION" "libdrm-$LIBDRM_VERSION.tar.xz"
    untar "libva-$LIBVA_VERSION" "libva-$LIBVA_VERSION.tar.bz2"
    # libtool would write this build folder into libva-drm as its run path; the package's libraries carry none.
    D="$T/libdrm" # libdrm's own prefix: it is only built into libva-drm, never shipped or linked by anything else
    rm -rf "$D"
    {
      python3 "$T/src/meson-$MESON_VERSION/meson.py" setup "$T/src/libdrm-$LIBDRM_VERSION/b" "$T/src/libdrm-$LIBDRM_VERSION" \
        --prefix="$D" --libdir=lib --buildtype=release -Ddefault_library=static -Db_staticpic=true \
        -Dintel=disabled -Dradeon=disabled -Damdgpu=disabled -Dnouveau=disabled -Dvmwgfx=disabled -Domap=disabled \
        -Dexynos=disabled -Dfreedreno=disabled -Dtegra=disabled -Detnaviv=disabled -Dcairo-tests=disabled \
        -Dman-pages=disabled -Dvalgrind=disabled -Dfreedreno-kgsl=false -Dinstall-test-programs=false -Dudev=false -Dtests=false \
      && python3 "$T/src/meson-$MESON_VERSION/meson.py" install -C "$T/src/libdrm-$LIBDRM_VERSION/b" \
      && (cd "$T/src/libva-$LIBVA_VERSION" \
        && PKG_CONFIG_PATH="$D/lib/pkgconfig" CFLAGS="-O2 -fPIC" ./configure --prefix="$P" --libdir="$P/lib" --enable-shared --disable-static \
          --enable-drm --disable-x11 --disable-glx --disable-wayland --disable-docs --with-drivers-path="$LIBVA_DRIVERS_DEFAULT" \
        && sed -i 's|^hardcode_libdir_flag_spec=.*|hardcode_libdir_flag_spec=""|; s|^runpath_var=.*|runpath_var=NO_RUN_PATH|' libtool \
        && make -s -j"$JOBS" && make -s install)
    } >"$T/libva-build.log" 2>&1 || { tail -30 "$T/libva-build.log"; exit 1; }
    printf '%s' "$LIBVA_VERSION|$LIBDRM_VERSION|$LIBVA_DRIVERS_DEFAULT|no-rpath" >"$P/.libva-built-with"
    rm -f "$P/lib/libva.la" "$P/lib/libva-drm.la"
  fi
  VAAPI_CONFIGURE="--enable-vaapi --enable-hwaccel=$VAAPI_HWACCELS"
  # Vulkan video: the headers into this prefix, with the pkg-config file FFmpeg asks for. Nothing is linked.
  if [ "$(cat "$P/.vulkan-headers" 2>/dev/null)" != "$VULKAN_HEADERS_VERSION" ]; then
    fetch "https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v$VULKAN_HEADERS_VERSION.tar.gz" "Vulkan-Headers-$VULKAN_HEADERS_VERSION.tar.gz" "$VULKAN_HEADERS_SHA256"
    untar "Vulkan-Headers-$VULKAN_HEADERS_VERSION" "Vulkan-Headers-$VULKAN_HEADERS_VERSION.tar.gz"
    rm -rf "$P/include/vulkan" "$P/include/vk_video"
    cp -R "$T/src/Vulkan-Headers-$VULKAN_HEADERS_VERSION/include/vulkan" "$T/src/Vulkan-Headers-$VULKAN_HEADERS_VERSION/include/vk_video" "$P/include/"
    mkdir -p "$P/lib/pkgconfig"
    printf 'Name: vulkan\nDescription: Vulkan headers\nVersion: %s\nCflags: -I%s/include\n' "$VULKAN_HEADERS_VERSION" "$P" >"$P/lib/pkgconfig/vulkan.pc"
    printf '%s' "$VULKAN_HEADERS_VERSION" >"$P/.vulkan-headers"
  fi
  VAAPI_CONFIGURE="$VAAPI_CONFIGURE --enable-vulkan --enable-hwaccel=$VULKAN_HWACCELS"
fi

# FFmpeg: only what a player needs, no network code, no libbluray, no libdvdread; LGPL (no
# --enable-nonfree ever, and no --enable-gpl in the store profile: see ffmpeg-components.sh); shared libraries, so anyone can replace them. Hardware
# decoding: VideoToolbox on macOS, VA-API on Linux (libva built above, shipped in the package), and Vulkan video.
if [ -z "$(ls "$P"/lib/libavcodec.so "$P"/lib/libavcodec.dylib 2>/dev/null)" ] || [ "$(cat "$P/.built-with" 2>/dev/null)" != "$BUILT_WITH" ]; then
  fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
  untar "ffmpeg-$FFMPEG_VERSION" "ffmpeg-$FFMPEG_VERSION.tar.xz"
  ASM=()
  # Hardware decoding: Apple's VideoToolbox (the system's), VA-API through the libva built above.
  HWACCEL_CONFIGURE="$VAAPI_CONFIGURE"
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
