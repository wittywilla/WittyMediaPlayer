#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks the installed layout of the .deb, the .rpm and the Flatpak (scripts/check-package-linux.sh is
# the AppImage's).
#
#   bash scripts/check-package-tree.sh <program folder, holding bin and lib> <share folder>
set -euo pipefail
PROG="$1"
SHARE="$2"
APP_ID=com.wittywilla.WittyMediaPlayer
HERE="$(dirname "$0")"
fail=0
say() { echo "check-package-tree: $*" >&2; fail=1; }

for f in bin/wittymediaplayer bin/bin/wittymediaplayer-updater bin/bin/wmp-disc-helper; do
  [ -x "$PROG/$f" ] || say "$f is missing or can't run"
done
[ "${WMP_FFMPEG_PROFILE:-desktop}" = store ] || [ -x "$PROG/bin/bin/witty-cd-drive" ] || say "bin/bin/witty-cd-drive is missing or can't run"

# Nothing may carry or load a disc-decryption library or a key database.
for pattern in libdvdcss dvdcss libaacs libbdplus libmmbd KEYDB keydb.cfg libbluray libdvdread libdvdnav; do
  while IFS= read -r f; do say "$pattern is mentioned in $f"; done < <(find "$PROG/bin" "$PROG/lib" -type f \( -name '*.so*' -o -perm -u+x \) -exec grep -lai -- "$pattern" {} + 2>/dev/null || true)
done
bash "$HERE/check-no-disc-decryption.sh" "$PROG" || fail=1
bash "$HERE/check-no-disc-decryption.sh" "$SHARE" || fail=1
bash "$HERE/check-package-libs.sh" linux "$PROG" || fail=1
D="$SHARE/doc/wittymediaplayer"
bash "$HERE/check-third-party.sh" "$D/licenses/THIRD-PARTY.tsv" "$PROG/lib" || fail=1
bash "$HERE/check-java-runtime.sh" linux "$PROG/lib/wittymediaplayer/java" "$D/licenses/THIRD-PARTY.tsv" || fail=1

for f in LICENSE NOTICE README.md licenses/SOURCE-OFFER.txt licenses/THIRD-PARTY.txt licenses/THIRD-PARTY.tsv licenses/LGPL-3.0.txt licenses/GPL-3.0.txt licenses/GPL-2.0.txt licenses/AGPL-3.0.txt; do
  [ -s "$D/$f" ] || say "$f is missing"
done
for f in "applications/$APP_ID.desktop" "metainfo/$APP_ID.metainfo.xml" "mime/packages/$APP_ID.xml" "icons/hicolor/scalable/apps/$APP_ID.svg"; do
  [ -s "$SHARE/$f" ] || say "$f is missing"
done
for s in 16 22 24 32 48 64 128 256; do
  [ -s "$SHARE/icons/hicolor/${s}x$s/apps/$APP_ID.png" ] || say "the ${s}px icon is missing"
done

[ "$fail" = 0 ] && echo "check-package-tree: all good"
exit "$fail"
