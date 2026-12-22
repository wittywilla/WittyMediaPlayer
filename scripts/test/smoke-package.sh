#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Starts an INSTALLED package the way a person's computer would, with nothing else on it, and
# plays a clip headless (wittymediaplayer --self-test). Run by the release workflow's clean-machine
# jobs, which install nothing but the package: no Rust, no FFmpeg, no development packages.
#
#   bash scripts/test/smoke-package.sh <linux|macos|windows> <installed folder> <clip> [desktop|store]
#
# The folder is: the extracted AppImage (squashfs-root), the .app, or the install folder.
# It fails when
#   - anything the programs load at start comes from outside the package, other than the system's own
#     base libraries (allowed below, by name);
#   - the third-party list doesn't match what's in the package (scripts/check-third-party.sh);
#   - the program doesn't start, or doesn't decode the clip's pictures and sound.
# The run is with the library search paths emptied, so the package must find its own libraries.
set -euo pipefail
OS="$1"
ROOT="$(cd "$2" && pwd)"
CLIP="$3"
PROFILE="${4:-${WMP_FFMPEG_PROFILE:-desktop}}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fail=0
say() { echo "smoke-package: $*" >&2; fail=1; }
[ -s "$CLIP" ] || { echo "smoke-package: no clip at $CLIP" >&2; exit 1; }

case "$OS" in
  linux)
    PROG="$ROOT/usr/bin/wittymediaplayer"
    JAVA="$ROOT/usr/lib/wittymediaplayer/java"
    DRIVE_HELPER="$ROOT/usr/bin/bin/witty-cd-drive"
    LIBDIR="$ROOT/usr/lib"
    DOC="$ROOT/usr/share/doc/wittymediaplayer/licenses"
    ;;
  macos)
    PROG="$ROOT/Contents/MacOS/wittymediaplayer"
    JAVA="$ROOT/Contents/Resources/java"
    DRIVE_HELPER="$ROOT/Contents/Helpers/witty-cd-drive"
    LIBDIR="$ROOT/Contents/Frameworks"
    DOC="$ROOT/Contents/Resources/licenses"
    ;;
  windows)
    PROG="$ROOT/wittymediaplayer.exe"
    JAVA="$ROOT/java"
    DRIVE_HELPER="$ROOT/bin/witty-cd-drive.exe"
    LIBDIR="$ROOT"
    DOC="$ROOT/licenses"
    ;;
  *) echo "smoke-package: linux, macos or windows" >&2; exit 1 ;;
esac
[ -e "$PROG" ] || { echo "smoke-package: $PROG isn't there" >&2; exit 1; }
# The drive helper is with the player's other programs. Off Windows it holds libcdio (GPL), so no store package has it.
if [ "$PROFILE" = store ] && [ "$OS" != windows ]; then
  [ ! -e "$DRIVE_HELPER" ] || say "the store profile must not ship witty-cd-drive"
else
  [ -e "$DRIVE_HELPER" ] || say "the drive helper is missing"
fi

# ---- What gets loaded comes from the package.
case "$OS" in
  linux)
    # The system's own base: the C library and loader, the compiler runtime, and the sound system the
    # desktop provides (an AppImage never carries libasound: it has to match the computer's sound
    # server), and libudev with the libcap it needs, which game controllers are found with: it reads the
    # running system's own device list, and every desktop's input already depends on it. Everything else
    # must be inside the package.
    allowed='^(ld-linux[^/]*|libc|libm|libdl|libpthread|librt|libgcc_s|libasound|libudev|libcap)\.so'
    elfs=("$PROG" "$ROOT"/usr/bin/bin/*)
    for f in "${elfs[@]}"; do
      name="${f#$ROOT/}"
      out="$(ldd "$f" 2>&1)" || { say "ldd can't read $name: $out"; continue; }
      if grep -q "not found" <<<"$out"; then say "$name has libraries that aren't found:"; grep "not found" <<<"$out" >&2; fi
      while read -r lib arrow path _; do
        [ "$arrow" = "=>" ] || continue
        case "$path" in
          "$ROOT"/*|"") ;;
          "not") ;; # "not found", said above
          *) [[ "$(basename "$lib")" =~ $allowed ]] || say "$name loads $lib from $path, outside the package" ;;
        esac
      done <<<"$out"
    done
    # Hardware decoding: libva and libva-drm are the package's own (never the computer's), and the libva
    # inside looks for the VA drivers, which stay the system's, in the standard system folders.
    out="$(ldd "$PROG" 2>&1 || true)"
    for lib in libva.so.2 libva-drm.so.2; do
      grep -E "^[[:space:]]*$lib => $ROOT/" <<<"$out" >/dev/null || say "$lib doesn't resolve inside the package"
      [ -f "$LIBDIR/$lib" ] || say "$lib isn't in the package's library folder"
    done
    for dir in /usr/lib/x86_64-linux-gnu/dri /usr/lib64/dri /usr/lib/dri; do
      grep -qaF -- "$dir" "$LIBDIR/libva.so.2" || say "libva.so.2 doesn't search $dir for VA drivers"
    done
    # The programs say where to look: RUNPATH or RPATH with $ORIGIN, never a build folder.
    for f in "$PROG"; do
      [ -L "$f" ] && continue
      paths="$(readelf -d "$f" | sed -n 's/.*\(RUNPATH\|RPATH\).*\[\(.*\)\]/\2/p')"
      case "$paths" in *'$ORIGIN'*) ;; *) say "${f#$ROOT/} has no \$ORIGIN run path (has: ${paths:-none})" ;; esac
      case "$paths" in */home/*|*/Users/*|*/opt/*|*/runner/*) say "${f#$ROOT/} looks in a build folder: $paths" ;; esac
    done
    ;;
  macos)
    machos=("$PROG" "$ROOT"/Contents/Helpers/*)
    for f in "$LIBDIR"/*.dylib; do [ -L "$f" ] || machos+=("$f"); done
    for f in "${machos[@]}"; do
      name="${f#$ROOT/}"
      while read -r dep; do
        case "$dep" in
          @rpath/*|@executable_path/*|@loader_path/*|/usr/lib/*|/System/Library/*) ;;
          *) say "$name loads $dep, which is outside the package and not the system's" ;;
        esac
      done < <(otool -L "$f" | awk 'NR > 1 { print $1 }')
      while read -r rp; do
        case "$rp" in @executable_path/*|@loader_path/*) ;; *) say "$name looks for libraries in $rp" ;; esac
      done < <(otool -l "$f" | awk '$1 == "cmd" && $2 == "LC_RPATH" { f = 1 } f && $1 == "path" { print $2; f = 0 }')
    done
    codesign --verify --strict "$ROOT" 2>/dev/null || say "the bundle's signature doesn't verify"
    ;;
  windows)
    # The runner has the Visual C++ runtime and more, so a missing DLL wouldn't show by running: the
    # imports are read, and each must be in the package or on the list of DLLs every Windows has.
    bash "$HERE/scripts/check-pe-imports.sh" "$ROOT" || fail=1
    ;;
esac

# ---- The licences and the third-party list.
bash "$HERE/scripts/check-no-disc-decryption.sh" "$ROOT" || fail=1
bash "$HERE/scripts/check-third-party.sh" "$DOC/THIRD-PARTY.tsv" "$LIBDIR" "$PROFILE" || fail=1
# The Java that Blu-rays' Java menus run on starts, whatever Java the computer has or hasn't.
bash "$HERE/scripts/check-java-runtime.sh" "$OS" "$JAVA" "$DOC/THIRD-PARTY.tsv" --run || fail=1

# ---- Start it, with no help from the environment, and play the clip.
run_clean() {
  case "$OS" in
    linux) env -u LD_LIBRARY_PATH -u LD_PRELOAD "$@" ;;
    macos) env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH -u DYLD_FRAMEWORK_PATH -u DYLD_INSERT_LIBRARIES "$@" ;;
    windows) PATH="$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")/System32:$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")" "$@" ;;
  esac
}
log="$(mktemp)"
set +e
run_clean "$PROG" --version >"$log" 2>&1
code=$?
set -e
cat "$log"
[ "$code" = 0 ] && grep -q "^wittymediaplayer " "$log" || say "the program doesn't start (exit $code)"
if [ -e "$DRIVE_HELPER" ]; then
  set +e
  run_clean "$DRIVE_HELPER" --version >"$log" 2>&1
  code=$?
  set -e
  cat "$log"
  [ "$code" = 0 ] && grep -q "^witty-cd-drive " "$log" || say "the drive helper doesn't start (exit $code)"
fi
set +e
run_clean "$PROG" --self-test "$CLIP" --frames 10 --timeout 90 >"$log" 2>&1
code=$?
set -e
cat "$log"
if [ "$code" != 0 ] || ! grep -q "^self-test: ok " "$log"; then say "the self-test failed (exit $code)"; fi
# The same clip asking for the graphics hardware (Linux: VA-API through the package's own libva). A build
# runner has no GPU or VA driver, so this must end in software, silently and with the reason in the line;
# on a computer with a working driver it may say hardware. Either way it plays.
if [ "$OS" = linux ]; then
  set +e
  run_clean "$PROG" --self-test "$CLIP" --frames 10 --timeout 90 --hardware >"$log" 2>&1
  code=$?
  set -e
  cat "$log"
  if [ "$code" != 0 ] || ! grep -q "^self-test: ok " "$log"; then
    say "the self-test asking for hardware decoding failed (exit $code)"
  elif grep -q 'decoding=software' "$log" && ! grep -q 'hw_note="[^"]*software' "$log"; then
    say "decoding fell back to software without saying why"
  fi
fi
rm -f "$log"

[ "$fail" = 0 ] && echo "smoke-package: all good"
exit "$fail"
