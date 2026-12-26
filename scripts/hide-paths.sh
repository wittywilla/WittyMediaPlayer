#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Keeps the folders of the computer that builds out of what it builds: compilers and configure scripts write the
# paths they work with into programs, and a home folder's path is a person's name. The build scripts source this;
# scripts/check-build-paths.py proves it of the finished files.

# The path as each kind of program may be given it: one a line. In an MSYS2 shell, its own form and Windows' two.
_witty_forms() { # <path>
  printf '%s\n' "$1"
  if command -v cygpath >/dev/null 2>&1; then cygpath -u "$1"; cygpath -m "$1"; cygpath -w "$1"; fi
}

# witty_build_root <name>: a folder for building in, whose own path says nothing about anybody. The libraries that
# write their source or install folder into themselves (C's __FILE__, their configure) are built there. It is this
# account's alone, and the same from build to build. WMP_BUILD_ROOT puts it elsewhere.
witty_build_root() {
  local base="${WMP_BUILD_ROOT:-/var/tmp/witty-build-$(id -u)}" key
  key="$(printf '%s' "$1" | cksum | cut -d' ' -f1)"
  ( umask 077; mkdir -p "$base" )
  # A folder somebody else made under the shared name, or a link to one, is not ours to build in. One that was named
  # by whoever builds is theirs to choose.
  if [ -z "${WMP_BUILD_ROOT:-}" ]; then
    if [ -L "$base" ] || [ ! -O "$base" ]; then echo "$base isn't this account's own folder: set WMP_BUILD_ROOT to another." >&2; return 1; fi
    chmod go-w "$base"
  fi
  mkdir -p "$base/$key"
  (cd "$base/$key" && pwd -P)
}

# witty_scrub_ffmpeg <FFmpeg's source folder, configured> [folder]...: FFmpeg keeps its configure line, and the folder
# its data would be in, inside its libraries. The builder's folders are taken out of both.
witty_scrub_ffmpeg() {
  local src="$1" line from form out
  shift
  out="$src/config.h.hidden"
  : >"$out"
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      "#define FFMPEG_DATADIR "*) line='#define FFMPEG_DATADIR "/usr/local/share/ffmpeg"' ;;
      "#define AVCONV_DATADIR "*) line='#define AVCONV_DATADIR "/usr/local/share/ffmpeg"' ;;
      "#define FFMPEG_CONFIGURATION "*)
        # The folders given come first: they lie inside the home folder more often than not.
        for from in "$@" "${ANDROID_NDK_HOME:-}" "${HOME:-}" "${USERPROFILE:-}"; do
          [ "${#from}" -gt 6 ] || continue
          while IFS= read -r form; do line="${line//"$form"/\/witty}"; done < <(_witty_forms "${from%/}")
        done
        ;;
    esac
    printf '%s\n' "$line" >>"$out"
  done <"$src/config.h"
  grep -q '^#define FFMPEG_CONFIGURATION ' "$out" || { echo "FFmpeg's config.h has no configure line to clean." >&2; return 1; }
  mv "$out" "$src/config.h"
}

# witty_c_maps [folder=name]...: the C compiler's flags that name these folders otherwise, where it takes them.
# A path with a space can't travel in CFLAGS; the check of the finished files stops the packing if it shows.
witty_c_maps() {
  local pair from to form flags=""
  for pair in "${HOME:-}=/home" "$@"; do
    from="${pair%=*}" to="${pair##*=}"
    [ "${#from}" -gt 6 ] || continue
    while IFS= read -r form; do
      case "$form" in *[[:space:]\\]*) continue ;; esac
      flags="$flags -ffile-prefix-map=$form=$to"
    done < <(_witty_forms "${from%/}")
  done
  printf '%s' "${flags# }"
}

# witty_hide_paths <source folder> [more folder=name]...: what cargo builds from here on (Rust, and the C that Rust
# packages compile) names no folder of this computer. RUSTFLAGS given before are kept, one flag a word.
witty_hide_paths() {
  local repo="$1" cargo_home sysroot target pair from to form real flags sep=$'\x1f' maps=()
  shift
  cargo_home="${CARGO_HOME:-$HOME/.cargo}"
  sysroot="$(rustc --print sysroot)"
  target="${CARGO_TARGET_DIR:-$repo/target}"
  if [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then flags="$CARGO_ENCODED_RUSTFLAGS"
  else
    # shellcheck disable=SC2086 # one flag a word
    flags="$(printf '%s' "$(echo ${RUSTFLAGS:-})" | tr ' ' "$sep")"
  fi
  # The last that fits counts, so the home folder, which holds the others, comes first.
  for pair in "$HOME=/home" "${USERPROFILE:-}=/home" "$sysroot=/rust" "$cargo_home=/cargo" "$repo=/witty" "$target=/target" "$@"; do
    from="${pair%=*}" to="${pair##*=}"
    [ "${#from}" -gt 2 ] || continue
    maps+=("$from=$to")
    real="$(cd "$from" 2>/dev/null && pwd -P || true)"
    for form in "$from" "$real"; do
      [ -n "$form" ] || continue
      while IFS= read -r from; do
        flags="${flags:+$flags$sep}--remap-path-prefix=$from=$to"
      done < <(_witty_forms "${form%/}" | sort -u)
    done
  done
  unset RUSTFLAGS
  export CARGO_ENCODED_RUSTFLAGS="$flags"
  local c
  c="$(witty_c_maps "${maps[@]}")"
  export CFLAGS="${CFLAGS:-}${c:+ $c}" CXXFLAGS="${CXXFLAGS:-}${c:+ $c}"
}

# witty_tar_owner: the flags that keep this account's name out of a tar archive's list, for GNU tar or bsdtar.
witty_tar_owner() {
  if tar --version 2>/dev/null | grep -q 'GNU tar'; then echo "--owner=0 --group=0 --numeric-owner"
  else echo "--uid 0 --gid 0 --uname root --gname root"; fi
}

# witty_check_paths [--folder <build folder>]... <finished file or folder>...: stops if any of it names this computer.
witty_check_paths() {
  local py
  py="$(command -v python3 || command -v python)" || { echo "python is missing: the package can't be checked for this computer's paths." >&2; return 1; }
  "$py" -I "$(dirname "${BASH_SOURCE[0]}")/check-build-paths.py" "$@"
}
