#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks a built package against the rules it must keep. Stops the build if any fail.
#
#   bash scripts/check-package.sh <package folder>
set -euo pipefail
PKG="$1"
fail=0
say() { echo "check-package: $*" >&2; fail=1; }

# Nothing may carry or load a disc-decryption library or a key database.
for pattern in libdvdcss dvdcss libaacs libbdplus libmmbd KEYDB keydb.cfg libbluray libdvdread libdvdnav; do
  while IFS= read -r f; do
    say "$pattern is mentioned in $(basename "$f")"
  done < <(grep -lai -- "$pattern" "$PKG"/*.dll "$PKG"/*.exe "$PKG"/bin/*.exe 2>/dev/null || true)
done
for f in "$PKG"/*.dll; do
  case "$(basename "$f" | tr A-Z a-z)" in
    *dvdcss*|*aacs*|*bdplus*|*bluray*|*dvdread*|*dvdnav*) say "$(basename "$f") must not ship" ;;
  esac
done

# Nothing may reach the network, but the updater: it is the one program that does, and it sits
# apart in bin. FFmpeg has no network protocol, and the window has no network library.
for f in "$PKG"/av*.dll; do
  if grep -qa -- "http_protocol\|tcp_protocol\|tls_protocol" "$f"; then say "$(basename "$f") has network code"; fi
done
for dll in winhttp.dll wininet.dll; do
  if grep -qai -- "$dll" "$PKG/wittymediaplayer.exe" "$PKG/Uninstall WittyMediaPlayer.exe" "$PKG/bin/wmp-disc-helper.exe"; then say "a program other than the updater imports $dll"; fi
done
# Copying CDs needs every encoder the screen offers.
for enc in libmp3lame libopus libvorbis; do
  grep -qa -- "$enc" "$PKG"/avcodec-*.dll || say "FFmpeg was built without $enc"
done
# Hardware decoding: Direct3D 11, and Direct3D 12 after it.
for dec in h264_d3d11va hevc_d3d11va vp9_d3d11va av1_d3d11va h264_d3d12va hevc_d3d12va vp9_d3d12va av1_d3d12va; do
  grep -qa -- "$dec" "$PKG"/avcodec-*.dll || say "FFmpeg was built without $dec"
done
if grep -qa -- "--enable-network" "$PKG"/avformat-*.dll; then say "FFmpeg was built with its network code"; fi

bash "$(dirname "$0")/check-no-disc-decryption.sh" "$PKG" || fail=1
# FFmpeg's licence fits its profile (never non-free; the store profile LGPL only), and the third-party
# list says what the package holds.
bash "$(dirname "$0")/check-third-party.sh" "$PKG/licenses/THIRD-PARTY.tsv" "$PKG" || fail=1

# Every library a program imports is in the package or one every Windows install has (no Visual C++
# runtime, no MinGW runtime that isn't shipped).
bash "$(dirname "$0")/check-pe-imports.sh" "$PKG" || fail=1

# The Java that Blu-rays' Java menus run on.
bash "$(dirname "$0")/check-java-runtime.sh" windows "$PKG/java" "$PKG/licenses/THIRD-PARTY.tsv" || fail=1

# Only what a person opens goes at the top. Every other program does one job, and is named for it.
want_exes="Uninstall WittyMediaPlayer.exe
wittymediaplayer.exe"
got_exes="$(cd "$PKG" && ls -1 *.exe | LC_ALL=C sort)"
[ "$got_exes" = "$want_exes" ] || say "the package's top folder has these programs: $got_exes"
got_bin="$(cd "$PKG/bin" && ls -1 | LC_ALL=C sort)"
[ "$got_bin" = "$(printf 'witty-cd-drive.exe\nwittymediaplayer-updater.exe\nwmp-disc-helper.exe')" ] || say "bin has these: $got_bin"
# No Qt, and no Go: this is a Rust program.
for f in "$PKG"/Qt6*.dll; do [ ! -e "$f" ] || say "$(basename "$f") must not ship"; done

# The list the uninstaller works from has to be right.
LIST="$PKG/package-files.txt"
if [ "$(head -n 1 "$LIST" 2>/dev/null)" != "# WittyMediaPlayer package files" ]; then
  say "package-files.txt is missing or has no header"
else
  listed="$(tail -n +2 "$LIST")"
  actual="$(cd "$PKG" && find . -type f | sed 's|^\./||' | LC_ALL=C sort)"
  [ "$listed" = "$actual" ] || say "package-files.txt doesn't match what's in the package"
fi

# The licences have to go with it.
for f in LICENSE NOTICE README.md licenses/SOURCE-OFFER.txt licenses/THIRD-PARTY.txt licenses/THIRD-PARTY.tsv licenses/LGPL-3.0.txt licenses/GPL-3.0.txt licenses/GPL-2.0.txt licenses/AGPL-3.0.txt; do
  [ -s "$PKG/$f" ] || say "$f is missing"
done

[ "$fail" = 0 ] && echo "check-package: all good"
exit "$fail"
