#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer for macOS into an app bundle inside a .dmg, for this Mac's processor
# (arm64 or x86_64). Runs on macOS with Rust and the Xcode command line tools.
#
#   bash scripts/setup-toolchain-unix.sh    (once)
#   bash scripts/build-macos.sh
#
# The result lands in .build/macos/ , which Git ignores:
#   WittyMediaPlayer.app                              the bundle
#   WittyMediaPlayer-<version>-macos-<arch>.dmg       the bundle in a disk image, to share
#   source/                                           FFmpeg's, libcdio's and Java's source, to go beside it
#
# The bundle is signed ad hoc (codesign -s -): it runs, and Gatekeeper asks once. Signing with a
# Developer ID and notarising are a step for when there is a certificate: set CODESIGN_IDENTITY.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-unix}"
FFMPEG_VERSION=9.1
FF="$T/ffmpeg-min"
OUT="$HERE/.build/macos"
VERSION="$(bash "$HERE/scripts/version.sh")"
[ "$(uname -s)" = Darwin ] || { echo "This builds the macOS app: run it on a Mac." >&2; exit 1; }
case "$(uname -m)" in x86_64) ARCH=x86_64 ;; arm64) ARCH=arm64 ;; *) echo "No macOS build for $(uname -m)." >&2; exit 1 ;; esac
NAME="WittyMediaPlayer-$VERSION-macos-$ARCH"
APP="$OUT/WittyMediaPlayer.app"
[ -f "$FF/lib/libavcodec.dylib" ] || { echo "Run scripts/setup-toolchain-unix.sh first." >&2; exit 1; }

export FFMPEG_DIR="$FF"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target}"
export MACOSX_DEPLOYMENT_TARGET=12.0
(cd "$HERE" && cargo build --release --locked -p wittymediaplayer -p wmp-updater -p wmp-disc-helper)
REL="$CARGO_TARGET_DIR/release"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources/licenses" "$APP/Contents/Helpers"
install -m 0755 "$REL/wittymediaplayer" "$APP/Contents/MacOS/wittymediaplayer"
install -m 0755 "$REL/wittymediaplayer-updater" "$REL/wmp-disc-helper" "$APP/Contents/Helpers/"
bash "$HERE/scripts/build-cd-drive.sh" "$APP/Contents/Helpers"
strip -x "$APP/Contents/MacOS/wittymediaplayer" "$APP"/Contents/Helpers/*
sed "s/@VERSION@/${VERSION%%-*}/; s/@BUILD@/$VERSION/" "$HERE/packaging/macos/Info.plist.in" > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# FFmpeg's libraries travel inside the bundle, found through @rpath.
for lib in libavcodec.63 libavformat.63 libavutil.61 libswresample.7 libswscale.10 libavfilter.12; do
  cp -L "$FF/lib/$lib.dylib" "$APP/Contents/Frameworks/"
done
chmod u+w "$APP"/Contents/Frameworks/*.dylib
for d in "$APP"/Contents/Frameworks/*.dylib; do
  install_name_tool -id "@rpath/$(basename "$d")" "$d"
done
# Every reference to FFmpeg's build folder, in the programs and the libraries, becomes @rpath.
fix_refs() { # <macho>
  local f="$1" ref
  for ref in $(otool -L "$f" | awk 'NR > 1 { print $1 }' | grep "^$FF/lib/" || true); do
    install_name_tool -change "$ref" "@rpath/$(basename "$ref")" "$f"
  done
}
for f in "$APP/Contents/MacOS/wittymediaplayer" "$APP"/Contents/Frameworks/*.dylib; do fix_refs "$f"; done
install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP/Contents/MacOS/wittymediaplayer"

# The icon, from the one picture the project keeps.
ICONSET="$OUT/WittyMediaPlayer.iconset"
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
for s in 16 32 64 128 256; do sips -z $s $s "$HERE/resources/icon-256.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null; done
cp "$ICONSET/icon_32x32.png" "$ICONSET/icon_16x16@2x.png"
cp "$ICONSET/icon_64x64.png" "$ICONSET/icon_32x32@2x.png"
cp "$ICONSET/icon_256x256.png" "$ICONSET/icon_128x128@2x.png"
rm "$ICONSET/icon_64x64.png"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/WittyMediaPlayer.icns"
rm -rf "$ICONSET"

# The Java that Blu-rays' Java menus run on (crates/wmp-engine/src/disc/bluray.rs looks for it here).
case "$ARCH" in x86_64) JAVA_ARCH=x64 ;; *) JAVA_ARCH="$ARCH" ;; esac
sh "$HERE/scripts/java-runtime.sh" macos "$JAVA_ARCH" "$APP/Contents/Resources/java"

if [ -d "$HERE/resources/themes" ]; then
  cp -R "$HERE/resources/themes" "$HERE/resources/tokens.json" "$APP/Contents/Resources/"
fi
cp "$HERE/README.md" "$HERE/LICENSE" "$HERE/NOTICE" "$APP/Contents/Resources/"
cp "$HERE/licenses/"* "$APP/Contents/Resources/licenses/"

# LGPL: FFmpeg's source travels beside the image.
mkdir -p "$OUT/source"
cp "$T/downloads/ffmpeg-$FFMPEG_VERSION.tar.xz" "$T/downloads"/lame-*.tar.gz "$T/downloads"/opus-*.tar.gz "$T/downloads"/libvorbis-*.tar.gz "$T/downloads"/libogg-*.tar.gz "$OUT/source/"
# GPL: what the drive helper holds travels beside it too (scripts/build-cd-drive.sh says how it is built).
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = desktop ]; then
  cp "$T/downloads"/libcdio-*.tar.bz2 "$HERE/scripts/build-cd-drive.sh" "$OUT/source/"
fi
# GPL: so does the Java runtime's, with how it is made.
sh "$HERE/scripts/java-runtime.sh" sources macos "$JAVA_ARCH" "$OUT/source"
cp "$HERE/scripts/java-runtime.sh" "$HERE/scripts/java-runtime.lock" "$OUT/source/"
{ cat "$HERE/scripts/ffmpeg-components.sh"; sed -n '/\.\/configure/,/--extra-ldflags/p' "$HERE/scripts/setup-toolchain-unix.sh"; } > "$OUT/source/how-ffmpeg-was-configured.txt"

# Ad-hoc signed, libraries first. (Apple Silicon refuses to run an unsigned program at all.)
IDENTITY="${CODESIGN_IDENTITY:--}"
for f in "$APP"/Contents/Frameworks/*.dylib "$APP"/Contents/Helpers/*; do codesign --force --sign "$IDENTITY" "$f"; done
# Java's programs and libraries too. (With the hardened runtime, java would also need the entitlements
# com.apple.security.cs.allow-jit and allow-unsigned-executable-memory; these signatures don't turn it on.)
while IFS= read -r f; do
  case "$(file -b "$f")" in *Mach-O*) codesign --force --sign "$IDENTITY" "$f" ;; esac
done < <(find "$APP/Contents/Resources/java" -type f \( -name '*.dylib' -o -perm -u+x \))
codesign --force --sign "$IDENTITY" "$APP"
codesign --verify --strict "$APP"

bash "$HERE/scripts/check-package-macos.sh" "$APP"

# The disk image: the app and a link to Applications. -ov replaces an earlier image.
STAGE="$OUT/dmg-stage"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "WittyMediaPlayer $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$OUT/$NAME.dmg"
rm -rf "$STAGE"
du -sh "$APP" "$OUT/$NAME.dmg"
echo "Built $OUT/$NAME.dmg"
