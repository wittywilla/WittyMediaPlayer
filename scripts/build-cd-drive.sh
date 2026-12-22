#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds the drive helper, witty-cd-drive, from WittyDisc at the commit the player is pinned to,
# into the folder given (the one of the player's own programs: it is looked for nowhere else).
#
#   bash scripts/build-cd-drive.sh <folder> [rust target]
#
# On Linux and macOS it holds libcdio and libcdio-paranoia (GPL-3.0-or-later), linked statically
# from the builds scripts/setup-toolchain-unix.sh makes, so nothing has to be installed. On Windows
# it uses the system's own calls. The store profile (WMP_FFMPEG_PROFILE)
# ships no helper on Linux and macOS, because of libcdio's licence.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$1"
TARGET="${2:-}"
case "$(uname -s)" in Linux|Darwin) unix=1 ;; *) unix=0 ;; esac
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = store ] && [ "$unix" = 1 ]; then
  echo "The store profile ships no drive helper."
  exit 0
fi
REV="$(sed -n 's/^witty-disc-drive = .*rev = "\([0-9a-f]*\)".*/\1/p' "$HERE/crates/wmp-engine/Cargo.toml")"
[ -n "$REV" ] || { echo "No witty-disc-drive commit in crates/wmp-engine/Cargo.toml." >&2; exit 1; }
EXE=witty-cd-drive
case "$(uname -s)" in
  Linux|Darwin)
    T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-unix}"
    [ -f "$T/cdio/lib/libcdio_paranoia.a" ] || { echo "Run scripts/setup-toolchain-unix.sh first." >&2; exit 1; }
    # Only our static builds are found, never one installed on this computer.
    export PKG_CONFIG_LIBDIR="$T/cdio/lib/pkgconfig" PKG_CONFIG_PATH="" PKG_CONFIG_ALL_STATIC=1
    ;;
  *) EXE=witty-cd-drive.exe ;;
esac
ROOT="${CARGO_TARGET_DIR:-$HERE/target}/cd-drive"
(cd "$HERE" && cargo install --locked --force --git https://github.com/wittywilla/WittyDisc --rev "$REV" \
  --root "$ROOT" ${TARGET:+--target "$TARGET"} witty-cd-drive)
mkdir -p "$DEST"
install -m 0755 "$ROOT/bin/$EXE" "$DEST/$EXE"
echo "witty-cd-drive from WittyDisc $REV in $DEST"
