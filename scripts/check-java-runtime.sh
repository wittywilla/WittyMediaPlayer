#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks the Java runtime in a package, which Blu-rays' Java menus run on (scripts/java-runtime.sh makes it): it is
# the one the third-party list names, with its licences, and it needs nothing the package or the system doesn't have.
#
#   bash scripts/check-java-runtime.sh <linux|macos|windows> <java folder> <THIRD-PARTY.tsv> [--run]
#
# --run also starts it, on a machine of its own kind: the clean-machine jobs do.
set -euo pipefail
OS="$1"; JAVA="$2"; TSV="$3"; RUN="${4:-}"
fail=0
say() { echo "check-java-runtime: $*" >&2; fail=1; }
exe=java; [ "$OS" != windows ] || exe=java.exe
[ -x "$JAVA/bin/$exe" ] || { say "bin/$exe is missing or can't run"; exit 1; }
for f in runtime.txt release lib/modules legal/java.base/LICENSE legal/java.desktop/LICENSE; do
  [ -s "$JAVA/$f" ] || say "$f is missing"
done
name=OpenJDK; [ "$(cut -d' ' -f1 "$JAVA/runtime.txt")" != windows-arm64 ] || name="OpenJDK (Eclipse Temurin), Windows on Arm"
want="$(awk -F'\t' -v n="$name" '$5 == "java-runtime" && $1 == n { print $2 }' "$TSV")"
got="$(cut -d' ' -f2 "$JAVA/runtime.txt")"
[ -n "$want" ] && [ "$want" = "$got" ] || say "the runtime is $got and the third-party list says ${want:-nothing}"
[ "$(sed -n 's/^MODULES="\(.*\)"$/\1/p' "$JAVA/release" | tr ' ' '\n' | sort | tr '\n' ' ')" = "java.base java.datatransfer java.desktop java.prefs java.xml jdk.charsets " ] ||
  say "its modules aren't those the menus need: $(grep '^MODULES=' "$JAVA/release")"
# What a menu never needs is left out; the player starts no Java that has it.
for f in lib/jrt-fs.jar lib/security/cacerts conf/net.properties; do [ ! -e "$JAVA/$f" ] || say "it has $f"; done
if find "$JAVA" -type l | grep -q .; then say "it has links, which a zip doesn't keep"; fi
if [ "$OS" = linux ]; then
  # What Java draws with where the computer has no fonts of its own.
  for f in lib/fontconfig.properties lib/fonts/IBMPlexSans-Regular.ttf legal/fonts/IBM-Plex-Sans.txt; do [ -s "$JAVA/$f" ] || say "$f is missing"; done
fi
if [ "$OS" = macos ] && command -v otool >/dev/null; then
  while IFS= read -r f; do
    if otool -L "$f" 2>/dev/null | awk 'NR > 1 { print $1 }' | grep -Evq '^(@rpath/|@loader_path/|@executable_path/|/usr/lib/|/System/Library/)'; then
      say "${f#$JAVA/} loads a library from outside the package"
    fi
  done < <(find "$JAVA" -type f \( -name '*.dylib' -o -name "$exe" \))
fi
if [ "$RUN" = --run ]; then
  # With nothing of the computer's own Java about.
  out="$(env -u JAVA_HOME -u JAVA_TOOL_OPTIONS -u _JAVA_OPTIONS -u LD_LIBRARY_PATH "$JAVA/bin/$exe" -version 2>&1)" || say "it doesn't start: $out"
  echo "$out"
fi
[ "$fail" = 0 ] && echo "check-java-runtime: all good"
exit "$fail"
