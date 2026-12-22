#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks a macOS app bundle against the rules every package keeps (scripts/check-package.sh is
# the Windows one). Stops the build if any fail.
#
#   bash scripts/check-package-macos.sh <WittyMediaPlayer.app>
set -euo pipefail
APP="$1"
fail=0
say() { echo "check-package-macos: $*" >&2; fail=1; }
machos() { find "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Helpers" -type f 2>/dev/null; }

# Nothing may carry or load a disc-decryption library or a key database.
for pattern in libdvdcss dvdcss libaacs libbdplus libmmbd KEYDB keydb.cfg libbluray libdvdread libdvdnav; do
  while IFS= read -r f; do say "$pattern is mentioned in ${f#$APP/}"; done < <(machos | xargs grep -lai -- "$pattern" 2>/dev/null || true)
done
for f in "$APP"/Contents/Frameworks/*; do
  case "$(basename "$f" | tr A-Z a-z)" in *dvdcss*|*aacs*|*bdplus*|*bluray*|*dvdread*|*dvdnav*) say "$(basename "$f") must not ship" ;; esac
done

# FFmpeg has no network code, and has the encoders ripping needs.
for f in "$APP"/Contents/Frameworks/libav*; do
  if grep -qa -- "http_protocol\|tcp_protocol\|tls_protocol" "$f"; then say "$(basename "$f") has network code"; fi
done
if grep -qa -- "--enable-network" "$APP"/Contents/Frameworks/libavformat*.dylib; then say "FFmpeg was built with its network code"; fi
for enc in libmp3lame libopus libvorbis; do
  grep -qa -- "$enc" "$APP"/Contents/Frameworks/libavcodec*.dylib || say "FFmpeg was built without $enc"
done
bash "$(dirname "$0")/check-no-disc-decryption.sh" "$APP" || fail=1
# FFmpeg's licence fits its profile (never non-free; the store profile LGPL only), and the third-party
# list says what the bundle holds.
bash "$(dirname "$0")/check-third-party.sh" "$APP/Contents/Resources/licenses/THIRD-PARTY.tsv" "$APP/Contents/Frameworks" || fail=1

# Every library a program loads is the system's or inside the bundle: nothing from the build folder.
for f in $(machos); do
  if otool -L "$f" 2>/dev/null | awk 'NR > 1 { print $1 }' | grep -Eq '^(/Users/|/opt/|/usr/local/|/private/|/home/|/Volumes/)'; then
    say "${f#$APP/} loads a library from outside the bundle"
  fi
done

# The same for Java's programs, and nothing newer than the oldest macOS the app says it runs on.
bash "$(dirname "$0")/check-package-libs.sh" macos "$APP" || fail=1

# The drive helper: in a desktop build, holding libcdio itself; not in a store build.
H="$APP/Contents/Helpers/witty-cd-drive"
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = store ]; then
  [ ! -e "$H" ] || say "the store profile must not ship witty-cd-drive"
else
  [ -x "$H" ] || say "Contents/Helpers/witty-cd-drive is missing or can't run"
  if [ -e "$H" ] && otool -L "$H" | grep -q "libcdio"; then say "witty-cd-drive needs a libcdio from the computer"; fi
fi

# The Java that Blu-rays' Java menus run on.
bash "$(dirname "$0")/check-java-runtime.sh" macos "$APP/Contents/Resources/java" "$APP/Contents/Resources/licenses/THIRD-PARTY.tsv" || fail=1

# The programs, the plist and the signature.
for f in Contents/MacOS/wittymediaplayer Contents/Helpers/wittymediaplayer-updater Contents/Helpers/wmp-disc-helper; do [ -x "$APP/$f" ] || say "$f is missing or can't run"; done
for f in Contents/Info.plist Contents/Resources/WittyMediaPlayer.icns; do [ -s "$APP/$f" ] || say "$f is missing"; done
if grep -q "@VERSION@\|@BUILD@" "$APP/Contents/Info.plist" 2>/dev/null; then say "Info.plist has no version"; fi
codesign --verify --strict "$APP" 2>/dev/null || say "the bundle's signature doesn't verify"
# The player and its helpers ask for no entitlements (only the bundled Java does).
for f in "$APP/Contents/MacOS/wittymediaplayer" "$APP"/Contents/Helpers/*; do
  if codesign -d --entitlements - "$f" 2>/dev/null | grep -q "com\.apple\."; then say "${f#$APP/} has entitlements"; fi
done
# Every kind of file is offered under Open With and none is taken over.
P="$APP/Contents/Info.plist"
[ "$(grep -c "<key>CFBundleTypeName</key>" "$P")" = "$(grep -c "<key>LSHandlerRank</key><string>Alternate</string>" "$P")" ] \
  || say "a document type in Info.plist is not an alternate opener"
# No Qt: this is a Rust program.
if find "$APP" -iname "*QtCore*" | grep -q .; then say "Qt must not ship"; fi

# The licences have to go with it.
D="$APP/Contents/Resources"
for f in LICENSE NOTICE README.md licenses/SOURCE-OFFER.txt licenses/THIRD-PARTY.txt licenses/THIRD-PARTY.tsv licenses/LGPL-3.0.txt licenses/GPL-3.0.txt licenses/GPL-2.0.txt licenses/AGPL-3.0.txt; do
  [ -s "$D/$f" ] || say "$f is missing"
done

[ "$fail" = 0 ] && echo "check-package-macos: all good"
exit "$fail"
