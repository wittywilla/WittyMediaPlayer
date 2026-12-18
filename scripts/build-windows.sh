#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer for Windows amd64 into a portable folder and a zip. Run in an MSYS2
# "MINGW64" shell, with Rust installed (rustup):
#
#   bash scripts/setup-toolchain.sh    (once)
#   bash scripts/build-windows.sh
#
# The result lands in .build/ , which Git ignores:
#   WittyMediaPlayer-<version>-windows-amd64/       run wittymediaplayer.exe from here
#   WittyMediaPlayer-<version>-windows-amd64.zip    the same folder, to share
#   source/                                         FFmpeg's source, to go beside the zip
#
# packaging/windows/build-msi.ps1 then makes the installer from that folder.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain}"
FFMPEG_VERSION=8.1
FF="$T/ffmpeg-min"
OUT="$HERE/.build"
TARGET=x86_64-pc-windows-gnu
VERSION="$(bash "$HERE/scripts/version.sh")"
PKG="$OUT/WittyMediaPlayer-$VERSION-windows-amd64"

[ -f "$FF/bin/avcodec-62.dll" ] || { echo "Run scripts/setup-toolchain.sh first." >&2; exit 1; }
export PATH="/mingw64/bin:$FF/bin:$PATH"
export FFMPEG_DIR="$(cygpath -m "$FF")"
export LIBCLANG_PATH="$(cygpath -m /mingw64/bin)"
# clang's AMX intrinsics headers make bindgen emit a struct Rust rejects; FFmpeg needs none of them.
export BINDGEN_EXTRA_CLANG_ARGS="-D__AMXINTRIN_H -D__AMXFP8INTRIN_H -D__AMXMOVRSINTRIN_H -D__AMX_AVX512INTRIN_H -D__AMX_BF16TRANSPOSEINTRIN_H -D__AMX_COMPLEXINTRIN_H -D__AMX_COMPLEXTRANSPOSEINTRIN_H -D__AMX_FP16INTRIN_H -D__AMX_FP16TRANSPOSEINTRIN_H -D__AMX_MOVRS_TRANSPOSEINTRIN_H -D__AMX_TF32INTRIN_H -D__AMX_TF32TRANSPOSEINTRIN_H -D__AMX_TRANSPOSEINTRIN_H"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target}"
rustup target add "$TARGET" >/dev/null

# The three programs. The icon, version details and manifest are embedded by each crate's build.rs.
(cd "$HERE" && cargo build --release --locked --target "$TARGET" -p wittymediaplayer -p wmp-updater -p wmp-uninstall)
REL="$CARGO_TARGET_DIR/$TARGET/release"

# The package: nothing in it but what's needed to run and what its licences ask for.
rm -rf "$PKG"
mkdir -p "$PKG/licenses" "$PKG/bin"
# What a person opens stays at the top. The updater, which is the only program with network code,
# is in bin.
cp "$REL/wittymediaplayer.exe" "$PKG/wittymediaplayer.exe"
cp "$REL/wittymediaplayer-uninstall.exe" "$PKG/Uninstall WittyMediaPlayer.exe"
cp "$REL/wittymediaplayer-updater.exe" "$PKG/bin/"
strip --strip-unneeded "$PKG/wittymediaplayer.exe" "$PKG/Uninstall WittyMediaPlayer.exe" "$PKG/bin/wittymediaplayer-updater.exe" 2>/dev/null || true
for lib in avcodec-62 avformat-62 avutil-60 swresample-6 swscale-9; do cp "$FF/bin/$lib.dll" "$PKG/"; done

# Any MinGW runtime library a program or FFmpeg DLL imports (libwinpthread, libgcc, ...) comes
# along; Windows' own libraries aren't in /mingw64/bin, so they never match.
copy_runtime() { # <dll or exe>
  local f="$1" dll
  for dll in $(objdump -p "$f" | sed -n 's/^\s*DLL Name: //p'); do
    [ -e "$PKG/$dll" ] && continue
    if [ -f "/mingw64/bin/$dll" ]; then cp "/mingw64/bin/$dll" "$PKG/"; copy_runtime "$PKG/$dll"; fi
  done
}
for f in "$PKG"/*.exe "$PKG"/bin/*.exe "$PKG"/*.dll; do copy_runtime "$f"; done

# Themes and design tokens the window reads, if it reads them from files.
if [ -d "$HERE/resources/themes" ]; then
  mkdir -p "$PKG/resources"
  cp -R "$HERE/resources/themes" "$HERE/resources/tokens.json" "$PKG/resources/"
fi

cp "$HERE/README.md" "$HERE/LICENSE" "$HERE/NOTICE" "$PKG/"
cp "$HERE/licenses/"* "$PKG/licenses/"

# LGPL: FFmpeg's source travels beside the binaries.
mkdir -p "$OUT/source"
cp "$T/downloads/ffmpeg-$FFMPEG_VERSION.tar.xz" "$OUT/source/"
cp "$T/downloads"/lame-*.tar.gz "$T/downloads"/opus-*.tar.gz "$T/downloads"/libvorbis-*.tar.gz "$T/downloads"/libogg-*.tar.gz "$OUT/source/"
{ cat "$HERE/scripts/ffmpeg-components.sh"; sed -n '/\.\/configure/,/--extra-ldflags/p' "$HERE/scripts/setup-toolchain.sh"; } > "$OUT/source/how-ffmpeg-was-configured.txt"

# The list of what's in the package is how the uninstaller knows the folder is ours, and what in it
# it may remove.
LIST="package-files.txt"
{
  echo "# WittyMediaPlayer package files"
  (cd "$PKG" && { find . -type f -not -name "$LIST" | sed 's|^\./||'; echo "$LIST"; } | LC_ALL=C sort)
} > "$OUT/$LIST"
mv "$OUT/$LIST" "$PKG/$LIST"

bash "$HERE/scripts/check-package.sh" "$PKG"

rm -f "$PKG.zip"
(cd "$OUT" && powershell.exe -NoProfile -Command "Compress-Archive -Path '$(basename "$PKG")' -DestinationPath '$(basename "$PKG").zip'")
du -sh "$PKG" "$PKG.zip"
echo "Built $PKG"
