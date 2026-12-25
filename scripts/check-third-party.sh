#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Checks that a package's third-party list (licenses/THIRD-PARTY.tsv: name, version, licence,
# source, how it is linked, and the flag or files that show it) says what the package really
# holds, and that its FFmpeg has the licence its profile allows. Run by every package check,
# and by the release workflow's clean-machine job on the installed package.
#
#   bash scripts/check-third-party.sh <THIRD-PARTY.tsv> <folder with the libraries> [desktop|store]
#
# What it asserts:
#   - the FFmpeg libraries the list names are there, and every other library in the folder is listed;
#   - the libraries built into FFmpeg (the --enable-lib* flags it was configured with, and zlib) are
#     exactly the ones the list names as ffmpeg-static;
#   - --enable-nonfree and a non-free licence never; --enable-gpl and a GPL licence only in the
#     desktop profile (the default; WMP_FFMPEG_PROFILE says it too). The store profile stays LGPL.
set -euo pipefail
TSV="$1"
LIBDIR="$2"
PROFILE="${3:-${WMP_FFMPEG_PROFILE:-desktop}}"
fail=0
say() { echo "check-third-party: $*" >&2; fail=1; }
case "$PROFILE" in desktop|store) ;; *) say "the profile is desktop or store, not $PROFILE"; exit 1 ;; esac
[ -s "$TSV" ] || { say "$TSV is missing"; exit 1; }
[ "$(head -n 1 "$TSV")" = "$(printf 'name\tversion\tlicense\tsource\tlinked\ttoken')" ] || say "$TSV has the wrong header"

rows="$(tail -n +2 "$TSV" | tr -d '\r')"
tab="$(printf '\t')"
while IFS="$tab" read -r name version license source linked token; do
  [ -n "$name" ] || continue
  [ -n "$version" ] && [ -n "$license" ] && [ -n "$source" ] && [ -n "$linked" ] && [ -n "$token" ] || say "$name: a column is empty"
  case "$source" in https://*) ;; *) say "$name: no source address" ;; esac
done <<< "$rows"

set -f # the list's file patterns are patterns, not paths
# Library files in the folder, other than links to one another.
set +f
shopt -s nullglob nocaseglob
files=()
for f in "$LIBDIR"/*.dll "$LIBDIR"/*.so.* "$LIBDIR"/*.so "$LIBDIR"/*.dylib; do
  [ -L "$f" ] || files+=("$(basename "$f")")
done
shopt -u nocaseglob
set -f
listed_glob() { # <file> -> is it covered by a bundled or FFmpeg row?
  local file="$1" g
  while IFS="$tab" read -r _ _ _ _ linked token; do
    case "$linked" in ffmpeg-libs|bundled-libs) for g in $token; do case "$file" in $g) return 0 ;; esac; done ;; esac
  done <<< "$rows"
  return 1
}
for f in ${files[@]+"${files[@]}"}; do listed_glob "$f" || say "$f is in the package but not in the third-party list"; done
# The libraries the list says FFmpeg is made of are there.
core="$(awk -F'\t' '$5 == "ffmpeg-libs" { print $6 }' "$TSV" | tr -d '\r')"
for g in $core; do
  found=0
  for f in ${files[@]+"${files[@]}"}; do case "$f" in $g) found=1 ;; esac; done
  [ "$found" = 1 ] || say "no library matching $g is in the package"
done

AVCODEC=""
for f in ${files[@]+"${files[@]}"}; do case "$f" in *avcodec*) AVCODEC="$LIBDIR/$f" ;; esac; done
[ -n "$AVCODEC" ] || { say "no avcodec library in $LIBDIR"; exit 1; }

# What FFmpeg was configured with, as it sits inside the library.
export LC_ALL=C
config="$(grep -aoE -- '--prefix=[[:print:]]*' "$AVCODEC" | head -n 1 || true)"
[ -n "$config" ] || say "$(basename "$AVCODEC") carries no configuration line"
flags="$(printf '%s\n' "$config" | grep -oE -- '--enable-[a-z0-9_-]+( |$)' | tr -d ' ' | sort -u || true)"
# No disc-decryption library, in any profile.
if printf '%s\n' "$config" | grep -qiE 'dvdcss|aacs|bdplus|libbluray|libdvdread|libdvdnav|libmmbd'; then say "FFmpeg's configuration mentions a disc library"; fi
# The flags that mean non-free, or GPL-only in the store profile, come from scripts/ffmpeg-components.sh.
eval "$(bash -c '. "$1" >/dev/null; printf "NONFREE=%q\nGPLONLY=%q\n" "$FFMPEG_NONFREE_FLAGS" "$FFMPEG_GPL_FLAGS"' _ "$(dirname "$0")/ffmpeg-components.sh")"
for f in $flags; do
  for g in $NONFREE; do [ "$f" != "$g" ] || say "FFmpeg is configured with $f, which is non-free"; done
  if [ "$PROFILE" = store ]; then for g in $GPLONLY; do [ "$f" != "$g" ] || say "the store profile's FFmpeg is configured with $f, which is GPL-only"; done; fi
done
if printf '%s\n' "$flags" | grep -qx -- '--enable-nonfree'; then say "FFmpeg must not be built with --enable-nonfree"; fi
if [ "$PROFILE" = store ] && printf '%s\n' "$flags" | grep -qx -- '--enable-gpl'; then say "the store profile's FFmpeg must be LGPL: it has --enable-gpl"; fi
license_line="$(grep -aoE -- 'license: [[:print:]]*' "$AVCODEC" | head -n 1 | sed 's/^license: //' || true)"
case "$license_line" in
  nonfree*) say "FFmpeg's licence is non-free" ;;
  LGPL*) ;;
  GPL*) [ "$PROFILE" = desktop ] || say "the store profile's FFmpeg is $license_line, and must be LGPL" ;;
  *) say "FFmpeg says no licence" ;;
esac
# Built-in libraries: the flags that name one (minus the options that name none), against the list.
benign='--enable-shared --enable-version3 --enable-gpl --enable-pthreads --enable-w32threads --enable-d3d11va --enable-d3d12va --enable-dxva2 --enable-cross-compile --enable-pic --enable-videotoolbox --enable-vaapi --enable-vulkan --enable-ffnvcodec --enable-nvdec --enable-iconv'
is_benign() { case " $benign " in *" $1 "*) return 0 ;; esac; return 1; }
built="$(for f in $flags; do is_benign "$f" || echo "$f"; done | sort -u)"
named="$(awk -F'\t' '$5 == "ffmpeg-static" && $6 != "-" { print $6 }' "$TSV" | tr -d '\r' | sort -u)"
[ "$built" = "$named" ] || say "FFmpeg is configured with [$(echo $built)] and the third-party list names [$(echo $named)]"

[ "$fail" = 0 ] && echo "check-third-party: all good ($PROFILE profile, ${license_line:-no licence})"
exit "$fail"
