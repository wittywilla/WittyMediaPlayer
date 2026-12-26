#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer for Windows into a portable folder and a zip. Run in an MSYS2
# "MINGW64" shell (or "CLANGARM64" for Arm, see below), with Rust installed (rustup):
#
#   bash scripts/setup-toolchain.sh    (once)
#   bash scripts/build-windows.sh
#
# The result lands in .build/ , which Git ignores:
#   WittyMediaPlayer-<version>-windows-<amd64|arm64>/       run wittymediaplayer.exe from here
#   WittyMediaPlayer-<version>-windows-<amd64|arm64>.zip    the same folder, to share
#   source/                                         FFmpeg's and Java's source, to go beside the zip
#
# packaging/windows/build-msi.ps1 then makes the installer from that folder.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain}"
FFMPEG_VERSION=9.1
FF="$T/ffmpeg-min"
OUT="$HERE/.build"
# The MSYS2 shell says which processor: MINGW64 for x64, CLANGARM64 for Arm. For Arm, FFmpeg comes from
# scripts/setup-toolchain-cross.sh aarch64-pc-windows-gnullvm (on Linux): WMP_FFMPEG_DIR says where it was put,
# and WMP_DOWNLOADS where the sources it was built from are.
case "${MSYSTEM:-}" in
  CLANGARM64) ARCH=arm64 JARCH=arm64 TARGET=aarch64-pc-windows-gnullvm MSYS=/clangarm64 PROCESSOR="Arm processors (arm64)" ;;
  *) ARCH=amd64 JARCH=x64 TARGET=x86_64-pc-windows-gnu MSYS=/mingw64 PROCESSOR="64-bit Intel and AMD processors (amd64)" ;;
esac
FF="${WMP_FFMPEG_DIR:-$FF}"
DOWNLOADS="${WMP_DOWNLOADS:-$T/downloads}"
VERSION="$(bash "$HERE/scripts/version.sh")"
PKG="$OUT/WittyMediaPlayer-$VERSION-windows-$ARCH"

# For x64 with every library: WMP_FFMPEG_TARGET=x86_64-pc-windows-gnu bash scripts/build-ffmpeg.sh, on Linux; then
# WMP_FFMPEG_DIR and WMP_DOWNLOADS say where that was put.
[ -f "$FF/bin/avcodec-63.dll" ] || { echo "Run scripts/setup-toolchain.sh first." >&2; exit 1; }
export PATH="$MSYS/bin:$FF/bin:$PATH"
export FFMPEG_DIR="$(cygpath -m "$FF")"
export LIBCLANG_PATH="$(cygpath -m "$MSYS/bin")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target}"
rustup target add "$TARGET" >/dev/null
# shellcheck source=hide-paths.sh
. "$HERE/scripts/hide-paths.sh"
witty_hide_paths "$HERE" "$FF=/ffmpeg" "$T=/witty-toolchain"

# The four programs. The icon, version details and manifest are embedded by each crate's build.rs.
(cd "$HERE" && cargo build --release --locked --target "$TARGET" -p wittymediaplayer -p wmp-updater -p wmp-disc-helper -p wmp-uninstall)
REL="$CARGO_TARGET_DIR/$TARGET/release"

# The package: nothing in it but what's needed to run and what its licences ask for.
rm -rf "$PKG"
mkdir -p "$PKG/licenses" "$PKG/bin"
# What a person opens stays at the top. In bin: the updater, which is the only program with network code,
# the disc reader and the drive reader.
cp "$REL/wittymediaplayer.exe" "$PKG/wittymediaplayer.exe"
cp "$REL/wittymediaplayer-uninstall.exe" "$PKG/Uninstall WittyMediaPlayer.exe"
cp "$REL/wittymediaplayer-updater.exe" "$REL/wmp-disc-helper.exe" "$PKG/bin/"
bash "$HERE/scripts/build-cd-drive.sh" "$PKG/bin" "$TARGET"
strip --strip-unneeded "$PKG/wittymediaplayer.exe" "$PKG/Uninstall WittyMediaPlayer.exe" "$PKG"/bin/*.exe 2>/dev/null || true
for lib in avcodec-63 avformat-63 avutil-61 swresample-7 swscale-10 avfilter-12; do cp "$FF/bin/$lib.dll" "$PKG/"; done

# Any MinGW runtime library a program or FFmpeg DLL imports (libwinpthread, libgcc, ...) comes
# along; Windows' own libraries aren't in the MSYS2 bin folder, so they never match.
copy_runtime() { # <dll or exe>
  local f="$1" dll
  for dll in $(objdump -p "$f" | sed -n 's/^\s*DLL Name: //p'); do
    [ -e "$PKG/$dll" ] && continue
    if [ -f "$MSYS/bin/$dll" ]; then cp "$MSYS/bin/$dll" "$PKG/"; copy_runtime "$PKG/$dll"; fi
  done
}
for f in "$PKG"/*.exe "$PKG"/bin/*.exe "$PKG"/*.dll; do copy_runtime "$f"; done

# The Java that Blu-rays' Java menus run on (crates/wmp-engine/src/disc/bluray.rs looks for it here). It comes with
# the Visual C++ runtime files it needs.
sh "$HERE/scripts/java-runtime.sh" windows "$JARCH" "$PKG/java"

# Themes and design tokens the window reads, if it reads them from files.
if [ -d "$HERE/resources/themes" ]; then
  mkdir -p "$PKG/resources"
  cp -R "$HERE/resources/themes" "$HERE/resources/tokens.json" "$PKG/resources/"
fi

cp "$HERE/README.md" "$HERE/LICENSE" "$HERE/NOTICE" "$PKG/"
cp "$HERE/licenses/"* "$PKG/licenses/"
printf 'This copy of WittyMediaPlayer %s is for %s.\r\n' "$VERSION" "$PROCESSOR" > "$PKG/PROCESSOR.txt"

# LGPL: FFmpeg's source travels beside the binaries.
mkdir -p "$OUT/source"
if [ -f "$FF/ffmpeg-sources.txt" ]; then
  # The one recipe (scripts/build-ffmpeg.sh) listed what it was built from, wherever that was.
  sed 's|.*/||' "$FF/ffmpeg-sources.txt" | sort -u | while read -r a; do cp "$DOWNLOADS/$a" "$OUT/source/"; done
else
  cp "$DOWNLOADS/ffmpeg-$FFMPEG_VERSION.tar.xz" "$OUT/source/"
  cp "$DOWNLOADS"/lame-*.tar.gz "$DOWNLOADS"/opus-*.tar.gz "$DOWNLOADS"/libvorbis-*.tar.gz "$DOWNLOADS"/libogg-*.tar.gz "$DOWNLOADS"/zlib-*.tar.gz "$OUT/source/"
fi
# GPL: so does the Java runtime's, with how it is made.
sh "$HERE/scripts/java-runtime.sh" sources windows "$JARCH" "$OUT/source"
cp "$HERE/scripts/java-runtime.sh" "$HERE/scripts/java-runtime.lock" "$OUT/source/"
CONFIGURED_BY=setup-toolchain.sh
[ "$ARCH" = amd64 ] || CONFIGURED_BY=setup-toolchain-cross.sh
if [ -f "$FF/ffmpeg-libs.tsv" ]; then
  cp "$HERE/scripts/build-ffmpeg.sh" "$HERE/scripts/ffmpeg-libs.sh" "$OUT/source/"
  cat "$HERE/scripts/ffmpeg-components.sh" "$HERE/scripts/build-ffmpeg.sh" > "$OUT/source/how-ffmpeg-was-configured.txt"
  bash "$HERE/scripts/ffmpeg-credits.sh" "$FF" "$PKG/licenses/THIRD-PARTY.tsv"
else
  { cat "$HERE/scripts/ffmpeg-components.sh"; sed -n '/\.\/configure/,/--extra-ldflags/p' "$HERE/scripts/$CONFIGURED_BY"; } > "$OUT/source/how-ffmpeg-was-configured.txt"
fi

# The list of what's in the package is how the uninstaller knows the folder is ours, and what in it
# it may remove.
LIST="package-files.txt"
{
  echo "# WittyMediaPlayer package files"
  (cd "$PKG" && { find . -type f -not -name "$LIST" | sed 's|^\./||'; echo "$LIST"; } | LC_ALL=C sort)
} > "$OUT/$LIST"
mv "$OUT/$LIST" "$PKG/$LIST"

# The Arm programs, and FFmpeg as scripts/build-ffmpeg.sh makes it, use the UCRT, which Windows 10 and later has.
if [ "$ARCH" = arm64 ] || [ -f "$FF/ffmpeg-libs.tsv" ]; then export WMP_UCRT=1; fi
bash "$HERE/scripts/check-package.sh" "$PKG"

rm -f "$PKG.zip"
(cd "$OUT" && powershell.exe -NoProfile -Command "Compress-Archive -Path '$(basename "$PKG")' -DestinationPath '$(basename "$PKG").zip'")
# No folder or account of this computer, in the package, its zip or the source that goes beside it.
witty_check_paths --folder "$FF" "$PKG" "$PKG.zip" "$OUT/source"
du -sh "$PKG" "$PKG.zip"
echo "Built $PKG"
