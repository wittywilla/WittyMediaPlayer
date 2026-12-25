#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# What the player's own FFmpeg is built with, the same on every system. Size is never a limit: every
# decoder, demuxer, parser, bitstream filter and filter FFmpeg has of its own is in (that is what
# FFmpeg builds when nothing is switched off, so there is no list of them here). What stays out is
# anything that reaches the network or a disc-decryption library, every protocol but file and pipe,
# and every library FFmpeg would borrow from the computer (--disable-autodetect). Encoders and muxers
# are the ones copying CDs needs: the libraries' encoders, and all of FFmpeg's own audio encoders.
# scripts/setup-toolchain.sh (Windows) and scripts/setup-toolchain-unix.sh source this; the
# packages carry it beside FFmpeg's source.
#
# FFmpeg's own audio encoders (each one is checked against ./configure --list-encoders).
ENC_NATIVE="aac ac3 ac3_fixed eac3 alac flac mp2 mp2fixed opus vorbis wmav1 wmav2 nellymoser dca truehd mlp tta wavpack g723_1 sbc comfortnoise s302m
     adpcm_adx adpcm_argo adpcm_g722 adpcm_g726 adpcm_g726le adpcm_ima_alp adpcm_ima_amv adpcm_ima_apm adpcm_ima_qt adpcm_ima_ssi adpcm_ima_wav
     adpcm_ima_ws adpcm_ms adpcm_swf adpcm_yamaha
     pcm_alaw pcm_mulaw pcm_s8 pcm_s16le pcm_s16be pcm_s24le pcm_s24be pcm_s32le pcm_s32be pcm_u8 pcm_u16le pcm_u16be pcm_u24le pcm_u24be pcm_u32le pcm_u32be
     pcm_f32le pcm_f32be pcm_f64le pcm_f64be pcm_s64le pcm_s64be pcm_bluray pcm_dvd pcm_vidc pcm_s8_planar pcm_s16le_planar pcm_s16be_planar pcm_s24le_planar pcm_s32le_planar"
ENC="$(echo $ENC_NATIVE | tr ' ' ',')"",libmp3lame,libopus,libvorbis"
MUX="flac,wav,ipod,mp4,mp3,ogg,opus"
PROTOCOLS="file,pipe"
# The server's build alone: what live TV really uses (tuners, playlists and streams), and subfile, concat and concatf,
# which join the parts of a disc's files for disc playback (the server writes those lists itself; FFmpeg's own
# whitelists keep a playlist fetched from the network from reaching them). Nothing more.
SERVER_PROTOCOLS="file,pipe,subfile,concat,concatf,http,https,tcp,tls,crypto,udp,rtp,rtmp,rtmps,libsrt"
# macOS hardware decoding (VideoToolbox, which the system provides). Windows' D3D11VA and DXVA2 are in setup-toolchain.sh.
VIDEOTOOLBOX_HWACCELS="h263_videotoolbox,h264_videotoolbox,hevc_videotoolbox,mpeg1_videotoolbox,mpeg2_videotoolbox,mpeg4_videotoolbox,prores_videotoolbox,vp9_videotoolbox,av1_videotoolbox"
# Linux hardware decoding: VA-API. FFmpeg links libva and libva-drm (MIT), which the Linux toolchain builds itself
# and the AppImage ships; the drivers (iHD, i965, radeonsi, nouveau) are the system's own, like the GPU drivers.
VAAPI_HWACCELS="h263_vaapi,h264_vaapi,hevc_vaapi,mpeg2_vaapi,mpeg4_vaapi,vc1_vaapi,vp8_vaapi,vp9_vaapi,wmv3_vaapi,av1_vaapi,vvc_vaapi"
# NVIDIA's NVDEC, tried after VA-API (the driver has none): the headers are nv-codec-headers (scripts/ffmpeg-libs.sh),
# the libraries (libcuda, libnvcuvid) are the driver's and loaded only when there.
NVDEC_HWACCELS="h264_nvdec,hevc_nvdec,mpeg2_nvdec,mpeg4_nvdec,vc1_nvdec,vp8_nvdec,vp9_nvdec,wmv3_nvdec,av1_nvdec"
# And Vulkan video beside them, for drivers with no VA-API: the headers come from setup-toolchain-unix.sh, the loader
# is the computer's own. Only the codecs the player trusts it with (crates/wmp-media/src/ff.rs), none that would
# need a shader compiler to build.
VULKAN_HWACCELS="h264_vulkan,hevc_vulkan,vp9_vulkan,av1_vulkan"
# Windows hardware decoding. The player tries Direct3D 12 after Direct3D 11 (it needs headers with d3d12video.h).
D3D11VA_HWACCELS="h264_d3d11va,h264_d3d11va2,hevc_d3d11va,hevc_d3d11va2,vc1_d3d11va,vc1_d3d11va2,wmv3_d3d11va,wmv3_d3d11va2,mpeg2_d3d11va,mpeg2_d3d11va2,vp9_d3d11va,vp9_d3d11va2,av1_d3d11va,av1_d3d11va2"
D3D12VA_HWACCELS="h264_d3d12va,hevc_d3d12va,vp9_d3d12va,av1_d3d12va"
# Tests make their own media: CI's FFmpeg adds these encoders and muxers when
# WMP_FFMPEG_TEST_CODECS=1. A release never sets it, so what ships stays as above.
# libopenh264 (BSD, from the system: apt libopenh264-dev, brew openh264, MSYS2 mingw-w64-x86_64-openh264) makes the
# H.264 clip the hardware-decoding test needs.
EXTRA_CONFIGURE=""
if [ "${WMP_FFMPEG_TEST_CODECS:-}" = 1 ]; then
  ENC="$ENC,mpeg4,mpeg2video,subrip,ffv1,ac3,dvdsub,libopenh264"
  EXTRA_CONFIGURE="--enable-libopenh264"
  MUX="$MUX,matroska,mpegts"
fi

# The licence profile. "desktop" (the default) is for the installers and the portable and AppImage
# builds, which may carry GPL parts of FFmpeg: the player is GPL-3.0-or-later. "store" is for
# app stores, whose terms don't take GPL: it stays LGPL-only. build-ffmpeg.sh switches the GPL
# parts on for desktop (davs2, zvbi, and the server's x264 and x265); the guard below keeps the
# store profile from ever getting one. --enable-nonfree is never allowed, in any profile.
WMP_FFMPEG_PROFILE="${WMP_FFMPEG_PROFILE:-desktop}"
case "$WMP_FFMPEG_PROFILE" in
  desktop|store) ;;
  *) echo "WMP_FFMPEG_PROFILE is desktop or store, not $WMP_FFMPEG_PROFILE." >&2; exit 1 ;;
esac
PROFILE_FLAGS=()
# Configure flags that make FFmpeg non-free, and ones that make it GPL (not LGPL).
FFMPEG_NONFREE_FLAGS="--enable-nonfree --enable-libfdk-aac --enable-libfdk_aac --enable-decklink --enable-libnpp --enable-openssl --enable-cuda-nvcc"
FFMPEG_GPL_FLAGS="--enable-gpl --enable-libx264 --enable-libx265 --enable-libxvid --enable-libxavs --enable-libxavs2 --enable-libdavs2 --enable-libvidstab --enable-librubberband --enable-libzvbi --enable-libcdio --enable-frei0r --enable-postproc --enable-avisynth"
# Libraries that decrypt discs: never, in any profile (nor libbluray or libdvdread, which load them).
FFMPEG_DECRYPT_PATTERN='dvdcss|aacs|bdplus|libbluray|libdvdread|libdvdnav|libmmbd'
# <the flags configure is given>: stops the build on a flag the profile may not have.
ffmpeg_guard_flags() {
  local f g
  for f in "$@"; do
    if printf '%s\n' "$f" | grep -qiE "$FFMPEG_DECRYPT_PATTERN"; then echo "FFmpeg: $f is a disc-decryption library, which no profile may ship." >&2; exit 1; fi
    for g in $FFMPEG_NONFREE_FLAGS; do
      [ "$f" != "$g" ] || { echo "FFmpeg: $f makes it non-free, which no profile may ship." >&2; exit 1; }
    done
    [ "$WMP_FFMPEG_PROFILE" = store ] || continue
    for g in $FFMPEG_GPL_FLAGS; do
      [ "$f" != "$g" ] || { echo "FFmpeg: $f is GPL-only, and the store profile stays LGPL." >&2; exit 1; }
    done
  done
}
# In FFmpeg's source folder, after configure: what it settled on, whatever flags led there (a flag can
# switch on a GPL part by itself).
ffmpeg_guard_configured() {
  if grep -q '^#define CONFIG_NONFREE 1' config.h; then echo "FFmpeg was configured non-free, which no profile may ship." >&2; exit 1; fi
  if [ "$WMP_FFMPEG_PROFILE" = store ]; then
    if grep -q '^#define CONFIG_GPL 1' config.h; then echo "FFmpeg was configured with GPL parts, and the store profile stays LGPL." >&2; exit 1; fi
    # The components FFmpeg's own configure marks as needing GPL (yadif, mcdeint, pp, ...): none may be on.
    local c bad=""
    for c in $(sed -n 's/^\([a-z0-9_]*\)_\(filter\|encoder\|decoder\|muxer\|demuxer\)_deps=.*\bgpl\b.*/\1_\2/p' configure); do
      grep -q "^#define CONFIG_$(echo "$c" | tr a-z A-Z) 1" config_components.h && bad="$bad $c"
    done
    [ -z "$bad" ] || { echo "FFmpeg has GPL-only components in the store profile:$bad" >&2; exit 1; }
  fi
  # Decryption libraries by name, whatever led there.
  if grep -qiE "^#define CONFIG_[A-Z0-9_]*(DVDCSS|AACS|BDPLUS|LIBBLURAY|LIBDVDREAD|LIBDVDNAV) 1" config.h config_components.h; then
    echo "FFmpeg was configured with a disc library." >&2; exit 1
  fi
}
# What a built FFmpeg was configured with: a change rebuilds it.
BUILT_WITH="all-components-1|$ENC|$MUX|$PROTOCOLS|$EXTRA_CONFIGURE|$WMP_FFMPEG_PROFILE|$VAAPI_HWACCELS|$VULKAN_HWACCELS|${PROFILE_FLAGS[*]:-}"
list() { echo $1 | tr ' ' ','; }
