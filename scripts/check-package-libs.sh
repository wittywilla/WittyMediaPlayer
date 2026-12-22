#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Reads every program and library in a package and fails on a library it loads that is neither in the
# package nor part of every system. A user installs nothing. Run by the Linux and macOS package checks.
#
#   bash scripts/check-package-libs.sh <linux|macos> <folder>
set -euo pipefail
OS="$1"
ROOT="$(cd "$2" && pwd)"
MACOS_MIN="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
fail=0
say() { echo "check-package-libs: $*" >&2; fail=1; }

# Every file and link name in the package.
have="$(find "$ROOT" \( -type f -o -type l \) | sed 's|.*/||' | LC_ALL=C sort -u)"
in_package() { grep -qxF -- "$1" <<<"$have"; }

count=0
case "$OS" in
  linux)
    command -v readelf >/dev/null || { echo "check-package-libs: readelf is missing (binutils)" >&2; exit 1; }
    # On every desktop: the C library and its loader, the compiler's runtime, sound (it has to match the
    # computer's sound server) and udev with the libcap it needs (game controllers).
    system='^(ld-linux[^/]*|libc|libm|libmvec|libdl|libpthread|librt|libgcc_s|libasound|libudev|libcap)\.so(\.|$)'
    # Only for Java's window libraries, which only a desktop's own X11 can serve.
    java_system='^(libz|libX11|libXext|libXi|libXrender|libXtst)\.so(\.|$)'
    while IFS= read -r -d '' f; do
      [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ] || continue
      count=$((count + 1))
      name="${f#$ROOT/}"
      dyn="$(readelf -d "$f" 2>/dev/null)" || { say "can't read $name"; continue; }
      for need in $(sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<<"$dyn"); do
        in_package "$need" && continue
        [[ "$need" =~ $system ]] && continue
        case "$name" in *java/*) [[ "$need" =~ $java_system ]] && continue ;; esac
        say "$name needs $need, which is not in the package and not on every system"
      done
      for p in $(sed -n 's/.*\(RUNPATH\|RPATH\).*\[\(.*\)\]/\2/p' <<<"$dyn" | tr ':' ' '); do
        case "$p" in '$ORIGIN'*) ;; *) say "$name looks for libraries in $p" ;; esac
      done
    done < <(find "$ROOT" -type f -print0)
    ;;
  macos)
    command -v otool >/dev/null || { echo "check-package-libs: otool is missing" >&2; exit 1; }
    while IFS= read -r -d '' f; do
      case "$(file -b "$f")" in *Mach-O*) ;; *) continue ;; esac
      count=$((count + 1))
      name="${f#$ROOT/}"
      while read -r dep; do
        case "$dep" in
          /usr/lib/*|/System/Library/*) ;;
          @rpath/*|@loader_path/*|@executable_path/*) in_package "${dep##*/}" || say "$name needs $dep, which is not in the package" ;;
          *) say "$name loads $dep, which is outside the package and not the system's" ;;
        esac
      done < <(otool -L "$f" | awk '/^\t/ { print $1 }')
      # Nothing may need a newer macOS than Info.plist promises.
      for v in $(otool -l "$f" | awk '$1 == "cmd" { c = $2 } (c == "LC_BUILD_VERSION" && $1 == "minos") || (c == "LC_VERSION_MIN_MACOSX" && $1 == "version") { print $2 }'); do
        if awk -v a="$v" -v b="$MACOS_MIN" 'BEGIN { split(a, x, "."); split(b, y, "."); exit !(x[1] + 0 > y[1] + 0 || (x[1] + 0 == y[1] + 0 && x[2] + 0 > y[2] + 0)) }'; then
          say "$name needs macOS $v, and the app says $MACOS_MIN"
        fi
      done
    done < <(find "$ROOT" -type f -print0)
    ;;
  *) echo "check-package-libs: linux or macos" >&2; exit 1 ;;
esac
[ "$count" -gt 0 ] || say "no programs found in $ROOT"
[ "$fail" = 0 ] && echo "check-package-libs: all good ($count programs and libraries)"
exit "$fail"
