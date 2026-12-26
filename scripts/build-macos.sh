#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds WittyMediaPlayer for macOS, from a clean checkout: an app bundle inside a .dmg, for this
# Mac's processor (arm64 or x86_64; each has its own .dmg). Runs on macOS with Rust, the Xcode
# command line tools and what scripts/setup-toolchain-unix.sh names (which this runs).
#
#   bash scripts/build-macos.sh
#
# The result lands in .build/macos/ , which Git ignores:
#   WittyMediaPlayer.app                              the bundle
#   WittyMediaPlayer-<version>-macos-<arch>.dmg       the bundle in a disk image, to share
#   source/ and ...-third-party-source.tar.gz         FFmpeg's, libcdio's and Java's source, to go beside it
#
# Without more said, the bundle is signed ad hoc (codesign -s -): it runs, and Gatekeeper warns.
# Signing and notarising are the owner's steps, taken only when asked for in the environment:
#   CODESIGN_IDENTITY  a "Developer ID Application: ..." identity of the keychain; signs everything
#                      with the hardened runtime.
#   NOTARY_PROFILE     the name of a keychain profile made with `xcrun notarytool store-credentials`;
#                      sends the app and the .dmg to Apple and staples the answer. Needs the above.
# No key or password is ever in this repository or in these variables.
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
IDENTITY="${CODESIGN_IDENTITY:--}"
NOTARY="${NOTARY_PROFILE:-}"
[ -z "$NOTARY" ] || [ "$IDENTITY" != - ] || { echo "NOTARY_PROFILE needs CODESIGN_IDENTITY: Apple notarises only Developer ID signatures." >&2; exit 1; }
# The oldest macOS it runs on (packaging/macos/Info.plist.in says the same), for FFmpeg and the rest too.
export MACOSX_DEPLOYMENT_TARGET=12.0
# Quick when it is already made.
bash "$HERE/scripts/setup-toolchain-unix.sh"
[ -f "$FF/lib/libavcodec.dylib" ] || { echo "scripts/setup-toolchain-unix.sh made no FFmpeg in $FF." >&2; exit 1; }

export FFMPEG_DIR="$FF"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HERE/target}"
# shellcheck source=hide-paths.sh
. "$HERE/scripts/hide-paths.sh"
witty_hide_paths "$HERE" "$FF=/ffmpeg" "$T=/witty-toolchain"
(cd "$HERE" && cargo build --release --locked -p wittymediaplayer -p wmp-updater -p wmp-disc-helper)
REL="$CARGO_TARGET_DIR/release"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources/licenses" "$APP/Contents/Helpers"
install -m 0755 "$REL/wittymediaplayer" "$APP/Contents/MacOS/wittymediaplayer"
install -m 0755 "$REL/wittymediaplayer-updater" "$REL/wmp-disc-helper" "$APP/Contents/Helpers/"
bash "$HERE/scripts/build-cd-drive.sh" "$APP/Contents/Helpers"
strip -x "$APP/Contents/MacOS/wittymediaplayer" "$APP"/Contents/Helpers/*
sed "s/@VERSION@/${VERSION%%-*}/g" "$HERE/packaging/macos/Info.plist.in" > "$APP/Contents/Info.plist"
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

# The icon, every size drawn from the project's SVG.
ICONSET="$OUT/WittyMediaPlayer.iconset"
rm -rf "${ICONSET:?}"; mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -s format png -z $s $s "$HERE/resources/icon.svg" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -s format png -z $((s * 2)) $((s * 2)) "$HERE/resources/icon.svg" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/WittyMediaPlayer.icns"
rm -rf "${ICONSET:?}"

# The Java that Blu-rays' Java menus run on (crates/wmp-engine/src/disc/bluray.rs looks for it here).
case "$ARCH" in x86_64) JAVA_ARCH=x64 ;; *) JAVA_ARCH="$ARCH" ;; esac
sh "$HERE/scripts/java-runtime.sh" macos "$JAVA_ARCH" "$APP/Contents/Resources/java"

if [ -d "$HERE/resources/themes" ]; then
  cp -R "$HERE/resources/themes" "$HERE/resources/tokens.json" "$APP/Contents/Resources/"
fi
cp "$HERE/README.md" "$HERE/LICENSE" "$HERE/NOTICE" "$APP/Contents/Resources/"
cp "$HERE/licenses/"* "$APP/Contents/Resources/licenses/"
bash "$HERE/scripts/ffmpeg-credits.sh" "$FF" "$APP/Contents/Resources/licenses/THIRD-PARTY.tsv"

# LGPL: FFmpeg's source travels beside the image.
mkdir -p "$OUT/source"
sort -u "$FF/ffmpeg-sources.txt" | while read -r archive; do cp "$archive" "$OUT/source/"; done
cp "$HERE/scripts/build-ffmpeg.sh" "$HERE/scripts/ffmpeg-libs.sh" "$OUT/source/"
# GPL: what the drive helper holds travels beside it too (scripts/build-cd-drive.sh says how it is built).
if [ "${WMP_FFMPEG_PROFILE:-desktop}" = desktop ]; then
  cp "$T/downloads"/libcdio-*.tar.bz2 "$HERE/scripts/build-cd-drive.sh" "$OUT/source/"
fi
# GPL: so does the Java runtime's, with how it is made.
sh "$HERE/scripts/java-runtime.sh" sources macos "$JAVA_ARCH" "$OUT/source"
cp "$HERE/scripts/java-runtime.sh" "$HERE/scripts/java-runtime.lock" "$OUT/source/"
{ cat "$HERE/scripts/ffmpeg-components.sh" "$HERE/scripts/build-ffmpeg.sh"; } > "$OUT/source/how-ffmpeg-was-configured.txt"

# Signed from the inside out. (Apple Silicon refuses to run an unsigned program at all.) The hardened
# runtime goes with a real identity only: ad-hoc signatures have no team, so under it the app couldn't
# load its own libraries. Only Java's programs get entitlements (packaging/macos/java.entitlements).
SIGN=(codesign --force --sign "$IDENTITY")
[ "$IDENTITY" = - ] || SIGN+=(--options runtime --timestamp)
for f in "$APP"/Contents/Frameworks/*.dylib "$APP"/Contents/Helpers/*; do "${SIGN[@]}" "$f"; done
while IFS= read -r f; do
  case "$(file -b "$f")" in
    *Mach-O*executable*) "${SIGN[@]}" --entitlements "$HERE/packaging/macos/java.entitlements" "$f" ;;
    *Mach-O*) "${SIGN[@]}" "$f" ;;
  esac
done < <(find "$APP/Contents/Resources/java" -type f \( -name '*.dylib' -o -perm -u+x \))
"${SIGN[@]}" "$APP"
codesign --verify --deep --strict "$APP"

bash "$HERE/scripts/check-package-macos.sh" "$APP"
# No folder or account of this computer, in the bundle or in the source that goes beside it.
witty_check_paths --folder "$FF" "$APP" "$OUT/source"

# Sends a file to Apple and waits for the answer. A refusal fails at the stapling after it.
notarise() { xcrun notarytool submit "$1" --keychain-profile "$NOTARY" --wait; }
if [ -n "$NOTARY" ]; then
  ZIP="$OUT/$NAME-to-notarise.zip"
  ditto -c -k --keepParent "$APP" "$ZIP"
  notarise "$ZIP"
  xcrun stapler staple "$APP"
  rm -f "${ZIP:?}"
fi

# The disk image: a plain window with the app and a link to Applications. -ov replaces an earlier image.
STAGE="${OUT:?}/dmg-stage"
rm -rf "${STAGE:?}"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
bash "$HERE/scripts/check-no-disc-decryption.sh" "$STAGE"
hdiutil create -quiet -volname "WittyMediaPlayer $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$OUT/$NAME.dmg"
rm -rf "${STAGE:?}"
if [ "$IDENTITY" != - ]; then codesign --force --sign "$IDENTITY" --timestamp "$OUT/$NAME.dmg"; fi
if [ -n "$NOTARY" ]; then
  notarise "$OUT/$NAME.dmg"
  xcrun stapler staple "$OUT/$NAME.dmg"
fi

# The source that goes beside it.
# shellcheck disable=SC2046 # one flag a word
tar $(witty_tar_owner) -C "$OUT" -czf "$OUT/$NAME-third-party-source.tar.gz" source
witty_check_paths --folder "$FF" "$OUT/$NAME-third-party-source.tar.gz"
du -sh "$APP" "$OUT/$NAME.dmg"
echo "Built $OUT/$NAME.dmg"
