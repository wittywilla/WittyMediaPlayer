#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer for Linux into an AppImage: one file that runs on most desktops with
# nothing installed. Runs on Linux, x86_64 or aarch64, for that machine's processor.
#
#   bash scripts/setup-toolchain-unix.sh    (once)
#   bash scripts/build-linux.sh
#
# The result lands in .build/linux/ , which Git ignores:
#   WittyMediaPlayer-<version>-linux-<arch>.AppDir/      the folder the image is made from
#   WittyMediaPlayer-<version>-linux-<arch>.AppImage     the image, to share
#   source/                                             FFmpeg's, libcdio's and Java's source, to go beside it
#
# APPIMAGETOOL=<program> uses your own appimagetool instead of the pinned download in
# packaging/linux/tools.lock. The window needs the desktop's own libasound, X11 or Wayland and
# graphics drivers, as for every AppImage; those come from the computer.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-unix}"
FFMPEG_VERSION=9.1
APP_ID=com.wittywilla.WittyMediaPlayer
LOCK="$HERE/packaging/linux/tools.lock"

[ "$(uname -s)" = Linux ] || { echo "This builds the Linux AppImage: run it on Linux." >&2; exit 1; }
case "$(uname -m)" in
  x86_64|amd64) ARCH=amd64; IMAGE_ARCH=x86_64 ;;
  aarch64|arm64) ARCH=arm64; IMAGE_ARCH=aarch64 ;;
  *) echo "No Linux build for $(uname -m) yet." >&2; exit 1 ;;
esac
FF="$T/ffmpeg-min"
OUT="$HERE/.build/linux"
VERSION="$(bash "$HERE/scripts/version.sh")"
NAME="WittyMediaPlayer-$VERSION-linux-$ARCH"
APP="$OUT/$NAME.AppDir"

[ -f "$FF/lib/libavcodec.so" ] || { echo "Run scripts/setup-toolchain-unix.sh first." >&2; exit 1; }
mkdir -p "$OUT/tools"

# The programs. Their libraries are found beside them in the image, through AppRun.
export FFMPEG_DIR="$FF"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target}"
# The window looks for FFmpeg in ../lib from its own folder ($ORIGIN), so it needs no LD_LIBRARY_PATH.
# It is a DT_RPATH (not RUNPATH) on purpose: that one is passed on to the libraries it loads, so FFmpeg's
# own libraries find each other in the same folder too.
(cd "$HERE" && RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,--disable-new-dtags,-rpath,\$ORIGIN/../lib" cargo build --release --locked -p wittymediaplayer -p wmp-updater -p wmp-disc-helper)
REL="$CARGO_TARGET_DIR/release"

# The AppDir: nothing in it but what's needed to run and what its licences ask for.
rm -rf "$APP"
mkdir -p "$APP/usr/bin/bin" "$APP/usr/lib" "$APP/usr/share/doc/wittymediaplayer/licenses" \
  "$APP/usr/share/applications" "$APP/usr/share/metainfo" "$APP/usr/share/icons/hicolor/256x256/apps" "$APP/usr/share/icons/hicolor/scalable/apps"
install -m 0755 "$REL/wittymediaplayer" "$APP/usr/bin/wittymediaplayer"
install -m 0755 "$REL/wittymediaplayer-updater" "$REL/wmp-disc-helper" "$APP/usr/bin/bin/"
bash "$HERE/scripts/build-cd-drive.sh" "$APP/usr/bin/bin"
strip --strip-unneeded "$APP/usr/bin/wittymediaplayer" "$APP"/usr/bin/bin/*
install -m 0755 "$HERE/packaging/linux/AppRun" "$APP/AppRun"
# FFmpeg: the libraries the window links to, at the versions it links to.
for lib in libavcodec.so.63 libavformat.so.63 libavutil.so.61 libswresample.so.7 libswscale.so.10 libavfilter.so.12; do
  cp -L "$FF/lib/$lib" "$APP/usr/lib/"
done
# VA-API (hardware decoding): libva and libva-drm, built by the toolchain script (MIT), never the computer's.
# The VA drivers stay the system's own, found in its standard folders (or LIBVA_DRIVERS_PATH), like the GPU drivers.
for lib in libva.so.2 libva-drm.so.2; do
  cp -L "$FF/lib/$lib" "$APP/usr/lib/"
done
# The Java that Blu-rays' Java menus run on (crates/wmp-engine/src/disc/bluray.rs looks for it here).
case "$ARCH" in amd64) JAVA_ARCH=x64 ;; *) JAVA_ARCH="$ARCH" ;; esac
sh "$HERE/scripts/java-runtime.sh" linux "$JAVA_ARCH" "$APP/usr/lib/wittymediaplayer/java"
if [ -d "$HERE/resources/themes" ]; then
  mkdir -p "$APP/usr/share/wittymediaplayer"
  cp -R "$HERE/resources/themes" "$HERE/resources/tokens.json" "$APP/usr/share/wittymediaplayer/"
fi

# The menu entry, its icon and the description software centres read, where AppImage tools look.
cp "$HERE/packaging/linux/$APP_ID.desktop" "$APP/$APP_ID.desktop"
cp "$HERE/packaging/linux/$APP_ID.desktop" "$APP/usr/share/applications/"
sed "s/@VERSION@/$VERSION/" "$HERE/packaging/linux/$APP_ID.metainfo.xml" > "$APP/usr/share/metainfo/$APP_ID.metainfo.xml"
cp "$HERE/resources/icon-256.png" "$APP/$APP_ID.png"
cp "$HERE/resources/icon-256.png" "$APP/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"
cp "$HERE/resources/icon.svg" "$APP/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"
ln -s "$APP_ID.png" "$APP/.DirIcon"
cp "$HERE/README.md" "$HERE/LICENSE" "$HERE/NOTICE" "$APP/usr/share/doc/wittymediaplayer/"
cp "$HERE/licenses/"* "$APP/usr/share/doc/wittymediaplayer/licenses/"

# LGPL: FFmpeg's source travels beside the image.
mkdir -p "$OUT/source"
cp "$T/downloads/ffmpeg-$FFMPEG_VERSION.tar.xz" "$T/downloads"/lame-*.tar.gz "$T/downloads"/opus-*.tar.gz "$T/downloads"/libvorbis-*.tar.gz "$T/downloads"/libogg-*.tar.gz "$T/downloads"/libva-*.tar.bz2 "$T/downloads"/libdrm-*.tar.xz "$OUT/source/"
# GPL: what the drive helper holds travels beside it too (scripts/build-cd-drive.sh says how it is built).
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = desktop ]; then
  cp "$T/downloads"/libcdio-*.tar.bz2 "$HERE/scripts/build-cd-drive.sh" "$OUT/source/"
fi
# GPL: so does the Java runtime's, with how it is made.
sh "$HERE/scripts/java-runtime.sh" sources linux "$JAVA_ARCH" "$OUT/source"
cp "$HERE/scripts/java-runtime.sh" "$HERE/scripts/java-runtime.lock" "$OUT/source/"
{ cat "$HERE/scripts/ffmpeg-components.sh"; sed -n '/\.\/configure/,/--extra-ldflags/p' "$HERE/scripts/setup-toolchain-unix.sh"; } > "$OUT/source/how-ffmpeg-was-configured.txt"

bash "$HERE/scripts/check-package-linux.sh" "$APP"

# appimagetool and the runtime: exactly the files tools.lock names.
fetch_locked() { # <out> <name>
  local out="$1" name="$2" want url got=""
  read -r want url < <(awk -v n="$name" '$1 == n { print $2, $3 }' "$LOCK") || true
  [ -n "${want:-}" ] && [ -n "${url:-}" ] || { echo "$LOCK names no file for $name" >&2; return 1; }
  if [ -s "$out" ]; then got=$(sha256sum "$out" | cut -d' ' -f1); fi
  [ "$got" = "$want" ] && return 0
  curl -fsSL --retry 5 --retry-all-errors -o "$out.part" "$url" || { rm -f "$out.part"; echo "download failed: $url" >&2; return 1; }
  got=$(sha256sum "$out.part" | cut -d' ' -f1)
  [ "$got" = "$want" ] || { rm -f "$out.part"; echo "$url does not match $LOCK" >&2; return 1; }
  mv "$out.part" "$out"
}
TOOL="${APPIMAGETOOL:-}"
if [ -z "$TOOL" ]; then
  TOOL="$OUT/tools/appimagetool-$IMAGE_ARCH.AppImage"
  fetch_locked "$TOOL" "appimagetool-$IMAGE_ARCH"
  chmod +x "$TOOL"
fi
RUNTIME="$OUT/tools/runtime-$IMAGE_ARCH"
fetch_locked "$RUNTIME" "runtime-$IMAGE_ARCH"

TARGET="$OUT/$NAME.AppImage"
rm -f "$TARGET"
# Unpacking itself to run means the build machine needs no FUSE.
ARCH="$IMAGE_ARCH" VERSION="$VERSION" APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --runtime-file "$RUNTIME" "$APP" "$TARGET"
chmod +x "$TARGET"
du -sh "$APP" "$TARGET"
echo "Built $TARGET"
