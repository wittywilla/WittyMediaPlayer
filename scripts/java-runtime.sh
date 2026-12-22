#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Makes the small Java runtime a Blu-ray's Java (BD-J) menus run on, so nobody has to install Java: jlink, with
# only the modules the menus' platform (runtime.jar) needs, from the pinned OpenJDK build that
# scripts/java-runtime.lock names. WittyBluray and WittyMediaPlayer keep the same copy of both files.
#
#   sh scripts/java-runtime.sh <linux|macos|windows> <x64|arm64> <folder>
#   sh scripts/java-runtime.sh sources <linux|macos|windows> <x64|arm64> <folder>
#                                      the source archive of that system's JDK, to go beside a release
#
# The folder then holds bin/java, lib/, conf/ and legal/ (the licences). One that is up to date is left alone.
# Any system's runtime can be made on any system: jlink takes the modules of the one asked for.
# Downloads are kept in target/java-runtime, or in JAVA_RUNTIME_CACHE. Needs curl, tar and, for a zip, unzip, bsdtar
# or python3. In Windows, run it in Git Bash or MSYS2.
set -eu

HERE="$(cd "$(dirname "$0")/.." && pwd)"
LOCK="$HERE/scripts/java-runtime.lock"
CACHE="${JAVA_RUNTIME_CACHE:-$HERE/target/java-runtime}"
# `jdeps --print-module-deps runtime.jar` says java.base, java.desktop and java.rmi, and jdeps -s adds java.xml.
# jdk.charsets has the encodings discs from East Asia keep their texts in.
MODULES=java.base,java.desktop,java.rmi,java.xml,jdk.charsets

die() { echo "java-runtime: $*" >&2; exit 1; }
sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
# A path as the programs of this system take it.
native() { if command -v cygpath >/dev/null; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }

# Sets VERSION, WANT and URL from the lock file.
locked() { # <name>
  line="$(awk -v n="$1" '$1 == n { print $2, $3, $4 }' "$LOCK")"
  [ -n "$line" ] || die "$LOCK names no download for $1"
  VERSION="${line%% *}"; URL="${line##* }"; WANT="${line#* }"; WANT="${WANT%% *}"
}

# Downloads what the lock file names, once, and says where it is. A file that isn't the pinned one is refused.
fetch() { # <name>
  locked "$1"
  FILE="$CACHE/${URL##*/}"
  mkdir -p "$CACHE"
  if [ -f "$FILE" ] && [ "$(sum "$FILE")" = "$WANT" ]; then return 0; fi
  echo "java-runtime: downloading ${URL##*/}" >&2
  curl -fsSL --retry 5 -o "$FILE.part.$$" "$URL" || { rm -f "$FILE.part.$$"; die "the download failed: $URL"; }
  if [ "$(sum "$FILE.part.$$")" != "$WANT" ]; then rm -f "$FILE.part.$$"; die "$URL isn't the file $LOCK names"; fi
  mv "$FILE.part.$$" "$FILE"
}

unpack() { # <archive> <new folder>
  mkdir -p "$2"
  case "$1" in
    *.zip)
      win="${SYSTEMROOT:-}/System32/tar.exe"
      if [ -n "${SYSTEMROOT:-}" ] && [ -f "$win" ]; then "$win" -xf "$(native "$1")" -C "$(native "$2")"
      elif command -v unzip >/dev/null; then unzip -q "$1" -d "$2"
      elif tar --version 2>/dev/null | grep -q bsdtar; then tar -xf "$1" -C "$2"
      else python3 -I -m zipfile -e "$1" "$2"; fi ;;
    # GNU tar takes C:/… for another computer's file, so the archive comes in on standard input.
    *) tar -xzf - -C "$2" < "$1" ;;
  esac
}

# A download of the lock file, unpacked once: sets DIR.
unpacked() { # <name>
  fetch "$1"
  DIR="$CACHE/jdk-$1-$(printf '%.12s' "$WANT")"
  if [ ! -d "$DIR" ]; then
    rm -rf "$DIR.new.$$"
    unpack "$FILE" "$DIR.new.$$"
    mv "$DIR.new.$$" "$DIR"
  fi
}

if [ "${1:-}" = sources ] && [ $# = 4 ]; then
  locked "$2-$3"; BUILT="$VERSION"
  if grep -q "^sources-$2-$3 " "$LOCK"; then NAME="sources-$2-$3"; else NAME=sources; fi
  locked "$NAME"
  [ "$VERSION" = "$BUILT" ] || die "the source in $LOCK is $VERSION, and the Java for $2 $3 is $BUILT"
  fetch "$NAME"
  mkdir -p "$4"
  cp "$FILE" "$4/"
  exit 0
fi
[ $# = 3 ] || die "say which: <linux|macos|windows> <x64|arm64> <folder>"
TARGET="$1-$2"
OUT="$3"
locked "$TARGET"
EXE=""; [ "$1" = windows ] && EXE=.exe
STAMP="$TARGET $VERSION $(cat "$0" "$LOCK" | cksum | cut -d' ' -f1)"
if [ -f "$OUT/bin/java$EXE" ] && [ "$(cat "$OUT/runtime.txt" 2>/dev/null)" = "$STAMP" ]; then exit 0; fi

case "$(uname -s)" in
  Linux) host=linux ;;
  Darwin) host=macos ;;
  MINGW*|MSYS*|CYGWIN*) host=windows ;;
  *) die "no JDK here for $(uname -s)" ;;
esac
# An MSYS shell can be an x64 program on an arm64 Windows, whose own word is in PROCESSOR_ARCHITECTURE.
case "$(uname -m) ${PROCESSOR_ARCHITEW6432:-${PROCESSOR_ARCHITECTURE:-}}" in
  *ARM64*|aarch64*|arm64*) host="$host-arm64" ;;
  *) host="$host-x64" ;;
esac

# On Arm Windows the x64 JDK runs too, and is the line every system but that one is on.
[ "$host" != windows-arm64 ] || [ "$TARGET" = windows-arm64 ] || host=windows-x64
# jlink takes only the modules of its own line.
locked "$host"; have="${VERSION%%.*}"; locked "$TARGET"; want="${VERSION%%.*}"
[ "$have" = "$want" ] || [ "$host" = "$TARGET" ] || host="jlink$want-$host"
unpacked "$host"
TOOL="$(find "$DIR" -maxdepth 5 -type f \( -name jlink -o -name jlink.exe \) | head -n 1)"
[ -n "$TOOL" ] || die "${URL##*/} has no jlink"
# From 25 on Temurin's modules are a download of their own; before, they are in the JDK.
name="$TARGET"; if grep -q "^jmods-$TARGET " "$LOCK"; then name="jmods-$TARGET"; fi
unpacked "$name"
found="$(find "$DIR" -maxdepth 5 -name java.base.jmod | head -n 1)"
[ -n "$found" ] || die "${URL##*/} has no java.base.jmod"
JMODS="$(dirname "$found")"
WORK="$CACHE/work.$$"
rm -rf "$WORK"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK"
echo "java-runtime: linking Java $VERSION for $TARGET" >&2
"$TOOL" --module-path "$(native "$JMODS")" --add-modules "$MODULES" --output "$(native "$WORK/linked")" \
  --strip-java-debug-attributes --no-header-files --no-man-pages --compress=zip-6

# Packages hold no links, and jlink makes the licences' copies links: they become files here.
cp -RL "$WORK/linked" "$WORK/java"
chmod -R u+w "$WORK/java"
# Only java itself: not keytool, rmiregistry or javaw.
for f in "$WORK/java/bin"/*; do
  case "$(basename "$f")" in java|java.exe|*.dll|server) ;; *) rm -rf "$f" ;; esac
done
[ -f "$WORK/java/bin/java$EXE" ] || die "jlink made no java"
if [ "$1" = windows ]; then
  # The Visual C++ runtime lies in bin, beside java.exe, where Windows finds it for bin/server/jvm.dll too. witty's
  # packages must have it beside each file that imports it, so jvm.dll gets its own copy. (OpenJDK's build for Arm has
  # no api-ms-win-crt-*: that part is Windows' own there.)
  for f in "$WORK/java/bin"/vcruntime140*.dll "$WORK/java/bin"/api-ms-win-crt-*.dll; do
    [ ! -f "$f" ] || cp "$f" "$WORK/java/bin/server/"
  done
  [ -f "$WORK/java/bin/server/vcruntime140.dll" ] || die "the runtime came without the Visual C++ runtime"
fi
[ -f "$WORK/java/legal/java.base/LICENSE" ] || die "the runtime came without its licence"

# Windows and macOS have fonts. A Linux server may have none, nor fontconfig, and Java can then draw no text at all.
# Java asks fontconfig first; only when that finds nothing does it read this file and use these fonts.
if [ "$1" = linux ]; then
  fetch font
  unpack "$FILE" "$WORK/font"
  mkdir -p "$WORK/java/lib/fonts" "$WORK/java/legal/fonts"
  cp "$WORK/font/ibm-plex-sans/LICENSE.txt" "$WORK/java/legal/fonts/IBM-Plex-Sans.txt"
  {
    echo "version=1"
    echo "sequence.allfonts=all"
    for style in plain:Regular:medium:r bold:Bold:bold:r italic:Italic:medium:i bolditalic:BoldItalic:bold:i; do
      name="${style%%:*}"; rest="${style#*:}"; file="IBMPlexSans-${rest%%:*}.ttf"; rest="${rest#*:}"
      face="${rest%%:*}-${rest#*:}-normal--*-%d-*-*-p-*-iso10646-1"
      cp "$WORK/font/ibm-plex-sans/fonts/complete/ttf/$file" "$WORK/java/lib/fonts/"
      for font in serif sansserif monospaced dialog dialoginput; do echo "$font.$name.all=-ibm-ibm plex sans-$face"; done
      echo "filename.-ibm-ibm_plex_sans-$face=\$JRE_LIB_FONTS/$file"
    done
  } > "$WORK/java/lib/fontconfig.properties"
fi

cat > "$WORK/java/NOTICE.txt" <<'N'
The Java runtime that a Blu-ray's Java (BD-J) menus run on. scripts/java-runtime.sh makes it, with jlink, from the
OpenJDK build that scripts/java-runtime.lock names (Eclipse Temurin). The source of that build is in the same
release, from https://adoptium.net

OpenJDK: GNU General Public License, version 2, with the Classpath Exception. The licence, the exception and the
notices of the libraries in it are in legal/.
IBM Plex Sans, in the Linux runtime only: SIL Open Font License 1.1, in legal/fonts/.
N
printf '%s\n' "$STAMP" > "$WORK/java/runtime.txt"
mkdir -p "$OUT"
find "$OUT" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
cp -R "$WORK/java/." "$OUT/"
echo "java-runtime: made $OUT" >&2
