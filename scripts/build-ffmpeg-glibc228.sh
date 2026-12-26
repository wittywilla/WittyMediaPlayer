#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The server's FFmpeg for Linux packages: built on glibc 2.28 (manylinux_2_28, pinned by digest, with its
# gcc-toolset-14 and that toolset's static libstdc++), so ffmpeg, ffprobe and lib/ run on glibc 2.28 and newer.
# It is scripts/build-ffmpeg.sh inside that image, and it fails if anything needs a newer glibc.
#
#   bash scripts/build-ffmpeg-glibc228.sh        x86_64 and aarch64 (the machine's own)
#
#   WMP_TOOLCHAIN       where it is built (default ~/.wittymediaplayer-toolchain-glibc228; never share it with a build
#                       made outside the image)
#   WMP_FFMPEG_PREFIX   where FFmpeg is installed (default $WMP_TOOLCHAIN/ffmpeg-server)
#   WMP_FFMPEG_PROFILE  desktop (default) or store
#   WMP_JOBS            compile jobs
#   WMP_ENGINE          docker, podman or rootfs. Default: the first of docker and podman found, else rootfs: the image
#                       unpacked into $WMP_TOOLCHAIN/rootfs and entered with unshare (needs user namespaces, python3).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
case "$(uname -m)" in
  x86_64|amd64) IMAGE=quay.io/pypa/manylinux_2_28_x86_64@sha256:70ef1f19865cfe172f19bc340a8937d119f29a00822803ae3f1880a6e5ae4de7 ;; # 2026.12.19-1
  aarch64|arm64) IMAGE=quay.io/pypa/manylinux_2_28_aarch64@sha256:1f465d74b21124b939ef162897c89b92d97d287e3e82480618edd5a9ae5126a6 ;; # 2026.12.19-1
  *) echo "No build for $(uname -m): x86_64 and aarch64 only." >&2; exit 1 ;;
esac
T="${WMP_TOOLCHAIN:-$HOME/.wittymediaplayer-toolchain-glibc228}"
mkdir -p "$T"; T="$(cd "$T" && pwd)"
P="${WMP_FFMPEG_PREFIX:-$T/ffmpeg-server}"
mkdir -p "$P"; P="$(cd "$P" && pwd)"
ENGINE="${WMP_ENGINE:-}"
if [ -z "$ENGINE" ]; then
  if command -v docker >/dev/null; then ENGINE=docker; elif command -v podman >/dev/null; then ENGINE=podman; else ENGINE=rootfs; fi
fi

# nasm, clang (the CUDA filters) and ninja come from the image's own distribution. With one user only (rootfs) dnf
# can't finish every package clang suggests, so what counts is that the programs are there.
INSIDE='set -eo pipefail
# As root, tar would give the sources the owners named in each archive: ids the one who builds cannot read or delete.
export TAR_OPTIONS=--no-same-owner
. /opt/rh/gcc-toolset-14/enable
export PATH=/opt/python/cp312-cp312/bin:$PATH
have() { for t in nasm clang ninja; do command -v $t >/dev/null || return 1; done; }
have || dnf -y -q install nasm clang ninja-build || true
have || { echo "nasm, clang or ninja did not install." >&2; exit 1; }
bash "$1/scripts/build-ffmpeg.sh"'
ENV=(WMP_FFMPEG_KIND=server WMP_GLIBC_MAX=2.28 "WMP_FFMPEG_PROFILE=${WMP_FFMPEG_PROFILE:-desktop}" "WMP_TOOLCHAIN=$T"
  "WMP_FFMPEG_PREFIX=$P" "WMP_JOBS=${WMP_JOBS:-$(nproc)}" WMP_BUILD_ROOT=/witty-build)
# Inside the image the libraries are built in /witty-build (scripts/hide-paths.sh), kept here between builds.
mkdir -p "$T/build-root"

case "$ENGINE" in
  docker|podman)
    # No SELinux labelling: the mounted folders stay as they are (where SELinux is on, the container couldn't read them).
    args=(run --rm --security-opt label=disable -v "$HERE:$HERE:ro" -v "$T:$T" -v "$P:$P" -v "$T/build-root:/witty-build")
    for e in "${ENV[@]}"; do args+=(-e "$e"); done
    # Docker's root would leave root's files on this computer.
    after=""
    [ "$ENGINE" != docker ] || after="trap 'chown -R $(id -u):$(id -g) \"$T\" \"$P\"' EXIT"
    "$ENGINE" "${args[@]}" "$IMAGE" bash -c "$after
$INSIDE" build "$HERE"
    ;;
  rootfs)
    R="$T/rootfs"
    if [ "$(cat "$R.image" 2>/dev/null)" != "$IMAGE" ]; then
      [ ! -d "$R" ] || { chmod -R u+w "$R"; rm -rf "$R"; }
      unshare -Ur python3 -I "$HERE/scripts/oci-rootfs.py" "$IMAGE" "$R"
      echo "$IMAGE" >"$R.image"
    fi
    cp /etc/resolv.conf "$R/etc/resolv.conf"
    unshare -Urmpf bash -c 'set -e
      R=$1 HERE=$2 T=$3 P=$4; shift 4
      mount --rbind /dev "$R/dev"; mount -t proc proc "$R/proc"
      for d in "$HERE" "$T" "$P"; do mkdir -p "$R$d"; mount --rbind "$d" "$R$d"; done
      mkdir -p "$R/witty-build"; mount --rbind "$T/build-root" "$R/witty-build"
      exec chroot "$R" /usr/bin/env -i HOME=/root PATH=/usr/local/bin:/usr/bin:/bin "$@"' \
      enter "$R" "$HERE" "$T" "$P" "${ENV[@]}" /bin/bash -c "$INSIDE" build "$HERE"
    ;;
  *) echo "WMP_ENGINE is docker, podman or rootfs, not $ENGINE." >&2; exit 1 ;;
esac
echo "FFmpeg for glibc 2.28 is in $P"
