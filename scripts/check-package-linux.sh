#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks a Linux AppDir against the rules every package keeps (scripts/check-package.sh is the
# Windows one). Stops the build if any fail.
#
#   bash scripts/check-package-linux.sh <AppDir>
set -euo pipefail
APP="$1"
fail=0
say() { echo "check-package-linux: $*" >&2; fail=1; }
elves() { find "$APP/usr/bin" "$APP/usr/lib" -type f \( -name '*.so*' -o -perm -u+x \) 2>/dev/null; }

# Nothing may carry or load a disc-decryption library or a key database.
for pattern in libdvdcss dvdcss libaacs libbdplus libmmbd KEYDB keydb.cfg libbluray libdvdread libdvdnav; do
  while IFS= read -r f; do
    say "$pattern is mentioned in ${f#$APP/}"
  done < <(elves | xargs grep -lai -- "$pattern" 2>/dev/null || true)
done
for f in "$APP"/usr/lib/*; do
  case "$(basename "$f" | tr A-Z a-z)" in
    *dvdcss*|*aacs*|*bdplus*|*bluray*|*dvdread*|*dvdnav*) say "$(basename "$f") must not ship" ;;
  esac
done

# Nothing may reach the network, but the updater: FFmpeg has no network protocol, and the window
# links to no TLS library.
for f in "$APP"/usr/lib/libav*; do
  if grep -qa -- "http_protocol\|tcp_protocol\|tls_protocol" "$f"; then say "$(basename "$f") has network code"; fi
done
if grep -qa -- "--enable-network" "$APP"/usr/lib/libavformat.so*; then say "FFmpeg was built with its network code"; fi
if command -v readelf >/dev/null; then
  if readelf -d "$APP/usr/bin/wittymediaplayer" | grep -Eq "libssl|libcrypto|libcurl|libgnutls"; then say "the window must not link to a network library"; fi
fi
# Copying CDs needs every encoder the screen offers.
for enc in libmp3lame libopus libvorbis; do
  grep -qa -- "$enc" "$APP"/usr/lib/libavcodec.so* || say "FFmpeg was built without $enc"
done
# Hardware decoding: FFmpeg has the VA-API decoders, and libva and libva-drm travel in the package (the
# computer's own would be the wrong version), needing nothing but the C library and each other.
for h in h264 hevc vp9 av1 mpeg2 vc1; do
  grep -qa -- "${h}_vaapi" "$APP"/usr/lib/libavcodec.so* || say "FFmpeg was built without the ${h}_vaapi hardware decoder"
done
for lib in libva.so.2 libva-drm.so.2; do
  [ -f "$APP/usr/lib/$lib" ] || { say "$lib is missing from the package"; continue; }
  if command -v readelf >/dev/null; then
    for need in $(readelf -d "$APP/usr/lib/$lib" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'); do
      case "$need" in
        libc.so*|libm.so*|libmvec.so*|libdl.so*|libpthread.so*|ld-linux*) ;;
        libva.so.2) [ "$lib" != libva.so.2 ] || say "$lib needs itself" ;;
        *) say "$lib needs $need, which the package doesn't carry" ;;
      esac
    done
    runp="$(readelf -d "$APP/usr/lib/$lib" | sed -n 's/.*\(RUNPATH\|RPATH\).*\[\(.*\)\]/\2/p')"
    case "$runp" in ''|'$ORIGIN'*) ;; *) say "$lib has the run path $runp, which is a build folder" ;; esac
  fi
done
bash "$(dirname "$0")/check-no-disc-decryption.sh" "$APP" || fail=1
# FFmpeg's licence fits its profile (never non-free; the store profile LGPL only), and the third-party
# list says what the package holds.
bash "$(dirname "$0")/check-third-party.sh" "$APP/usr/share/doc/wittymediaplayer/licenses/THIRD-PARTY.tsv" "$APP/usr/lib" || fail=1
# The programs find their libraries beside them, through a run path that starts at their own folder.
if command -v readelf >/dev/null; then
  readelf -d "$APP/usr/bin/wittymediaplayer" | grep -E "RUNPATH|RPATH" | grep -q '\$ORIGIN' \
    || say "the window has no \$ORIGIN run path, so it needs LD_LIBRARY_PATH to find FFmpeg"
fi
# Every library anything loads is in the package or on every system.
bash "$(dirname "$0")/check-package-libs.sh" linux "$APP" || fail=1
# No Qt, no Go: this is a Rust program.
for f in "$APP"/usr/lib/libQt*; do [ ! -e "$f" ] || say "$(basename "$f") must not ship"; done

# The programs: the window, and the updater and the disc reader where it looks for them.
for f in AppRun usr/bin/wittymediaplayer usr/bin/bin/wittymediaplayer-updater usr/bin/bin/wmp-disc-helper; do
  [ -x "$APP/$f" ] || say "$f is missing or can't run"
done
got_bin="$(cd "$APP/usr/bin/bin" && ls -1 | grep -vx witty-cd-drive | LC_ALL=C sort)"
[ "$got_bin" = "$(printf 'wittymediaplayer-updater\nwmp-disc-helper')" ] || say "usr/bin/bin has these: $got_bin"

# The drive helper: in a desktop build, holding libcdio itself; not in a store build.
H="$APP/usr/bin/bin/witty-cd-drive"
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = store ]; then
  [ ! -e "$H" ] || say "the store profile must not ship witty-cd-drive"
else
  [ -x "$H" ] || say "usr/bin/bin/witty-cd-drive is missing or can't run"
  if command -v readelf >/dev/null && [ -e "$H" ] && readelf -d "$H" | grep -q "libcdio"; then
    say "witty-cd-drive needs a libcdio from the computer"
  fi
fi

# The Java that Blu-rays' Java menus run on.
bash "$(dirname "$0")/check-java-runtime.sh" linux "$APP/usr/lib/wittymediaplayer/java" "$APP/usr/share/doc/wittymediaplayer/licenses/THIRD-PARTY.tsv" || fail=1

# The menu entry, its icon and its description.
APP_ID=com.wittywilla.WittyMediaPlayer
for f in "$APP_ID.desktop" "$APP_ID.png" .DirIcon usr/share/applications/$APP_ID.desktop usr/share/metainfo/$APP_ID.metainfo.xml \
  usr/share/icons/hicolor/scalable/apps/$APP_ID.svg usr/share/mime/packages/$APP_ID.xml \
  usr/share/icons/hicolor/{16x16,22x22,24x24,32x32,48x48,64x64,128x128,256x256}/apps/$APP_ID.png; do
  [ -e "$APP/$f" ] || say "$f is missing"
done
if grep -q "@VERSION@" "$APP/usr/share/metainfo/$APP_ID.metainfo.xml" 2>/dev/null; then say "the metainfo has no version"; fi

# The licences have to go with it.
D="$APP/usr/share/doc/wittymediaplayer"
for f in LICENSE NOTICE README.md licenses/SOURCE-OFFER.txt licenses/THIRD-PARTY.txt licenses/THIRD-PARTY.tsv licenses/LGPL-3.0.txt licenses/GPL-3.0.txt licenses/GPL-2.0.txt licenses/AGPL-3.0.txt; do
  [ -s "$D/$f" ] || say "$f is missing"
done

[ "$fail" = 0 ] && echo "check-package-linux: all good"
exit "$fail"
