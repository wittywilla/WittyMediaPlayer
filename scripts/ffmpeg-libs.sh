#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The libraries WittyMedia's FFmpeg is made with: every one pinned (version, address, SHA-256), with its licence as
# read in its own source. scripts/build-ffmpeg.sh sources this and builds them, static and position-independent,
# into FFmpeg's prefix. Each is here to READ something FFmpeg can't on its own (and, for the server, to make streams).
#
# Left out on purpose, with why (scripts/ffmpeg-table.sh writes the same list into its report):
#   fdk-aac, libmpeghdec   non-free.
#   libbluray, libdvdread, libdvdnav, dvdcss, aacs, bdplus   disc decryption or loaders for it.
#   LCEVCdec               BSD-3-Clause-Clear: states that it grants no patent rights, with added terms.
#   snappy, gsm, iLBC      FFmpeg reads HAP, GSM and iLBC itself (libsnappy is only for making HAP).
#   speex, opencore-amr, theora, vvdec, openjpeg, lc3   FFmpeg reads these itself.
#   shaderc                libplacebo's shader compiler is glslang alone (BSD, MIT and Apache-2.0).

# name|version|licence|sha256|address
FFMPEG_PINS="
ffmpeg|9.1|LGPL-2.1-or-later (GPL-3.0-or-later as built for desktop)|1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433|https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz
zlib|1.4|Zlib|02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584|https://github.com/madler/zlib/releases/download/v1.4/zlib-1.4.tar.gz
bzip2|1.0.8|bzip2-1.0.6|ab5a03176ee106d3f0fa90e381da478ddae405918153cca248e682cd0c4a2269|https://sourceware.org/pub/bzip2/bzip2-1.0.8.tar.gz
xz|5.8.5|0BSD|753b33d20371fc0765e202763ef7771000b255fcb0b73951cf8c2baa86be47d2|https://github.com/tukaani-project/xz/releases/download/v5.8.5/xz-5.8.5.tar.xz
libiconv|1.19|LGPL-2.1-or-later|88dd96a8c0464eca144fc791ae60cd31cd8ee78321e67397e25fc095c4a19aa6|https://ftp.gnu.org/gnu/libiconv/libiconv-1.19.tar.gz
libxml2|2.15.4|MIT|98087fd181d9070724f3fbc65c7377db03038eb92bd882374daff44940138821|https://download.gnome.org/sources/libxml2/2.15/libxml2-2.15.4.tar.xz
freetype|2.15.0|FTL|93cd47eb719c325107f2d3cf087d06299e944c3b48a40b55537302304dea1dd5|https://download.savannah.gnu.org/releases/freetype/freetype-2.15.0.tar.xz
fribidi|1.0.18|LGPL-2.1-or-later|1de5e8073d035388b71d0b2d452b1da1f8caeea8a7702997b401fe1b6250727f|https://github.com/fribidi/fribidi/releases/download/v1.0.18/fribidi-1.0.18.tar.xz
harfbuzz|15.2.0|MIT|e2ec49090744383cdbe7df808c1cedaafba06a97be8dc4211fe546ba585f12cb|https://github.com/harfbuzz/harfbuzz/releases/download/15.2.0/harfbuzz-15.2.0.tar.xz
fontconfig|2.18.4|HPND-sell-variant|95013637eff5f81d4871dd16cd098c273264c16d0f9f0b27cc43b81b2794bee3|https://gitlab.freedesktop.org/api/v4/projects/890/packages/generic/fontconfig/2.18.4/fontconfig-2.18.4.tar.xz
libass|0.17.5|ISC|2dca25c0e0c837ddf00b52011b3f82cac1e4ddd3ad018227806b0c2288864acc|https://github.com/libass/libass/releases/download/0.17.5/libass-0.17.5.tar.xz
zvbi|0.2.47|LGPL-2.0-or-later|e993da38cd10519e0f04b9b2d7ea39893078cc17459684b4fa01d8d19fff883a|https://github.com/zapping-vbi/zvbi/archive/refs/tags/v0.2.47.tar.gz
libaribcaption|1.1.2|MIT|649b50bde99272b97c66af2a8400163e2f84eae072d252daa26baaaf0866a1c2|https://github.com/xqq/libaribcaption/archive/refs/tags/v1.1.2.tar.gz
dav1d|1.5.5|BSD-2-Clause|76ad07ab121d68407b64a6f50f540c90ca0b066d178bdc9adbea14acf4ce25a9|https://code.videolan.org/videolan/dav1d/-/archive/1.5.5/dav1d-1.5.5.tar.gz
libvpx|1.17.0|BSD-3-Clause|1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a|https://github.com/webmproject/libvpx/archive/refs/tags/v1.17.0.tar.gz
davs2|1.7|GPL-2.0-or-later|b697d0b376a1c7f7eda3a4cc6d29707c8154c4774358303653f0a9727f923cc8|https://github.com/pkuvcl/davs2/archive/refs/tags/1.7.tar.gz
uavs3d|1.2|BSD-3-Clause|faa1f1f82badc0603d9944bb5af7b961dd42236e2c3a7aa8fcfc080bbeb5b157|https://github.com/uavs3/uavs3d/archive/refs/tags/1.2.tar.gz
xevd|0.8.0|BSD-3-Clause|258d626fbb6c7ea1677b4fb0ffed3eaca2ec312810d6a76f67359fdc16068472|https://github.com/mpeg5/xevd/archive/refs/tags/v0.8.0.tar.gz
highway|1.4.0|Apache-2.0 OR BSD-3-Clause|e72241ac9524bb653ae52ced768b508045d4438726a303f10181a38f764a453c|https://github.com/google/highway/archive/refs/tags/1.4.0.tar.gz
brotli|1.2.0|MIT|816c96e8e8f193b40151dad7e8ff37b1221d019dbcb9c35cd3fadbfe6477dfec|https://github.com/google/brotli/archive/refs/tags/v1.2.0.tar.gz
lcms2|2.19.1|MIT|bfc54f7bab59fbc921012014a8032e4cba4abd46db47d46b76416a8c0b2815c8|https://github.com/mm2/Little-CMS/releases/download/lcms2.19.1/lcms2-2.19.1.tar.gz
libjxl|0.12.0|BSD-3-Clause|03e9be69a30be4011f559da75328b6d7cea8ad921fabfbd551ce10bf45cdc992|https://github.com/libjxl/libjxl/archive/refs/tags/v0.12.0.tar.gz
libopenmpt|0.8.11|BSD-3-Clause|8cb9e1952fa7dc362a31cce97a6c4586de22edf042de427121a8d4919d77e724|https://lib.openmpt.org/files/libopenmpt/src/libopenmpt-0.8.11+release.autotools.tar.gz
game-music-emu|0.6.6|LGPL-2.1-or-later|26cc300d0259b694fa228502a51e5cda9c9897d6a82389fb93ce7a261511708d|https://github.com/libgme/game-music-emu/archive/refs/tags/0.6.6.tar.gz
codec2|1.2.0|LGPL-2.1-only|cbccae52b2c2ecc5d2757e407da567eb681241ff8dadce39d779a7219dbcf449|https://github.com/drowe67/codec2/archive/refs/tags/1.2.0.tar.gz
zimg|3.0.6|WTFPL|be89390f13a5c9b2388ce0f44a5e89364a20c1c57ce46d382b1fcc3967057577|https://github.com/sekrit-twc/zimg/archive/refs/tags/release-3.0.6.tar.gz
libogg|1.3.6|BSD-3-Clause|83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638|https://downloads.xiph.org/releases/ogg/libogg-1.3.6.tar.gz
libvorbis|1.3.7|BSD-3-Clause|0e982409a9c3fc82ee06e08205b1355e5c6aa4c36bca58146ef399621b0ce5ab|https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.gz
opus|1.6.1|BSD-3-Clause|6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1|https://downloads.xiph.org/releases/opus/opus-1.6.1.tar.gz
lame|4.1|LGPL-2.0-or-later|9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11|https://downloads.sourceforge.net/project/lame/lame/4.1/lame-4.1.tar.gz
x264|b35605ace3dd|GPL-2.0-or-later|git:b35605ace3ddf7c1a5d67a2eb553f034aef41d55|https://code.videolan.org/videolan/x264.git
x265|4.2|GPL-2.0-or-later|40b1ea0453e0309f0eba934e0ddf533f8f6295966679e8894e8f1c1c8d5e1210|https://bitbucket.org/multicoreware/x265_git/downloads/x265_4.2.tar.gz
SVT-AV1|4.3.0|BSD-3-Clause-Clear AND AOM Patent License 1.0|95ce8fc2381ba707e65ac8b9b2e165915bfbe9cd4d2f7b0f58d64ce31bd98f6d|https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v4.3.0/SVT-AV1-v4.3.0.tar.gz
mbedtls|3.6.8|Apache-2.0 OR GPL-2.0-or-later|bc54b818e87f49c0b3281dd85d24adaede0e63b4e822e3fbd49c005a38b9595b|https://github.com/Mbed-TLS/mbedtls/releases/download/mbedtls-3.6.8/mbedtls-3.6.8.tar.bz2
srt|1.5.7|MPL-2.0|017cd1e437ef2073a4dd10ddf7b55e86bc3d6ebac0393d13bd22f6a57055d32b|https://github.com/Haivision/srt/archive/refs/tags/v1.5.7.tar.gz
nv-codec-headers|13.0.19.1|MIT|c293161bd92dac53f2f8fab08abcd4f96773c3644a57b23c2260b4be2311ab2f|https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/n13.0.19.1.tar.gz
amf-headers|1.5.3|MIT|0f521ad98041f8001147cded4a660127f18b1c27a801a5cd691bda1fa48381be|https://github.com/GPUOpen-LibrariesAndSDKs/AMF/releases/download/v1.5.3/AMF-headers-v1.5.3.tar.gz
libvpl|2023.4.0|MIT|978398c7bb1665a6ad7a1a15cc57dc0204608e56c88436e376b717320a9e63fd|https://github.com/intel/libvpl/archive/refs/tags/v2023.4.0.tar.gz
libva|2.24.1|MIT|eec6050b52876f229bd35e9df17cd31a06785e18e6f7990c445b584628483d67|https://github.com/intel/libva/releases/download/2.24.1/libva-2.24.1.tar.bz2
libdrm|2.4.134|MIT|ac5e74d157830eb8bee44c6a6bf3ad49774ef0dd2a72bdad74a8f20308b52a95|https://dri.freedesktop.org/libdrm/libdrm-2.4.134.tar.xz
Vulkan-Headers|1.4.369|Apache-2.0 OR MIT|a63c6efc6f611e46aa83d65947398d548a718d3a32075e7b2238a930b3a42ced|https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v1.4.369.tar.gz
libplacebo|7.387.0|LGPL-2.1-or-later|3bf5d72786682c194387c33d563872f6bfe202a9816f9dde6535a31a9b2e0d74|https://code.videolan.org/videolan/libplacebo/-/archive/v7.387.0/libplacebo-v7.387.0.tar.gz
glslang|16.7.0|BSD-3-Clause AND BSD-2-Clause AND MIT AND Apache-2.0 (its parser: GPL-3.0-or-later WITH Bison-exception-2.2)|68b6beb0d4575fdac61b0530a46a427993543124f751fd08954048b4bf6ec04e|https://github.com/KhronosGroup/glslang/archive/refs/tags/16.7.0.tar.gz
fast_float|9.0.2|MIT OR Apache-2.0 OR BSL-1.0|9626c2e310e0ae2f96efb971ccfa612c92fe9a3a4b13620098bf95feaf9b25a6|https://github.com/fastfloat/fast_float/archive/refs/tags/v9.0.2.tar.gz
android-ndk|30|Apache-2.0 WITH LLVM-exception (and the Android SDK licence)|753611f410d002cfcd3f3dc2ef49aad532089d3180b436c060a90bf0fcb64df2|https://dl.google.com/android/repository/android-ndk-r30-linux.zip
"
# Tools the build machine may lack. Nothing of them ships.
FFMPEG_TOOL_PINS="
llvm-mingw|20261215|Apache-2.0 WITH LLVM-exception, and ISC and MIT parts|7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be|https://github.com/mstorsjo/llvm-mingw/releases/download/20261215/llvm-mingw-20261215-ucrt-ubuntu-22.04-x86_64.tar.xz
cmake|4.5.2|BSD-3-Clause|0a00a79ae6bf9f829d9b88a9b1a770db7a5d6fc188cc18cdec698916ec9c257a|https://github.com/Kitware/CMake/releases/download/v4.5.2/cmake-4.5.2-linux-x86_64.tar.gz
ninja|1.13.2|Apache-2.0|5749cbc4e668273514150a80e387a957f933c6ed3f5f11e03fb30955e2bbead6|https://github.com/ninja-build/ninja/releases/download/v1.13.2/ninja-linux.zip
meson|1.13.1|Apache-2.0|5d9174368bcbd90902a8283311ac28f8d8a4aca7e0a01a8da4d547917add3cf2|https://github.com/mesonbuild/meson/releases/download/1.13.1/meson-1.13.1.tar.gz
meson-py39|1.10.2|Apache-2.0|7890287d911dd4ee1ebd0efb61ed0321bfcd87c725df923a837cf90c6508f96b|https://github.com/mesonbuild/meson/releases/download/1.10.2/meson-1.10.2.tar.gz
m4|1.4.21|GPL-3.0-or-later|f25c6ab51548a73a75558742fb031e0625d6485fe5f9155949d6486a2408ab66|https://ftp.gnu.org/gnu/m4/m4-1.4.21.tar.xz
autoconf|2.73|GPL-3.0-or-later|9fd672b1c8425fac2fa67fa0477b990987268b90ff36d5f016dae57be0d6b52e|https://ftp.gnu.org/gnu/autoconf/autoconf-2.73.tar.xz
automake|1.20|GPL-2.0-or-later|f6f34dad4cbe395715762b0710f7c511e39bd5cf777e6b95818ccbecf7714248|https://ftp.gnu.org/gnu/automake/automake-1.20.tar.xz
libtool|2.6.2|GPL-2.0-or-later|2ef1067c16c97db930fd740cc9bc3d3ba9a583804ae5ac42cc3e8719e49e191e|https://ftp.gnu.org/gnu/libtool/libtool-2.6.2.tar.xz
jinja|3.1.6|BSD-3-Clause|2074b22a72caa65474902234b320d73463d6d4c223ee49f4b433495758356337|https://github.com/pallets/jinja/archive/refs/tags/3.1.6.tar.gz
markupsafe|3.0.4|BSD-3-Clause|d10493b310df657ec6e719f2c3e49a2e9189bfe065e3ba4b9c339c586979d5bc|https://github.com/pallets/markupsafe/archive/refs/tags/3.0.4.tar.gz
gperf|3.3|GPL-3.0-or-later|fd87e0aba7e43ae054837afd6cd4db03a3f2693deb3619085e6ed9d8d9604ad8|https://ftp.gnu.org/gnu/gperf/gperf-3.3.tar.gz
"

# <name> <field 1-5>
pin() { printf '%s\n%s\n' "$FFMPEG_PINS" "$FFMPEG_TOOL_PINS" | awk -F'|' -v n="$1" -v f="$2" '$1 == n && !done { print $f; done = 1 }'; }
pin_version() { pin "$1" 2; }
pin_file() { local u; u="$(pin "$1" 5)"; case "$1" in
  zvbi|libvpx|davs2|uavs3d|xevd|highway|brotli|libjxl|game-music-emu|codec2|zimg|srt|nv-codec-headers|libvpl|libaribcaption|Vulkan-Headers|libplacebo|glslang|fast_float|jinja|markupsafe) echo "$1-$(pin_version "$1").tar.gz" ;;
  ninja) echo "ninja-$(pin_version ninja)-linux.zip" ;;
  *) basename "$u" ;; esac; }
