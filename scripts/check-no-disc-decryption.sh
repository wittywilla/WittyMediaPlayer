#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Fails when a package holds a disc-decryption library: no file, anywhere in it (the folder, the
# unpacked AppImage, the .app, the MSI's extracted files), may be named for dvdcss, aacs or bdplus,
# in any case. (FFmpeg's configure line is checked by scripts/check-third-party.sh.)
#
#   bash scripts/check-no-disc-decryption.sh <folder>
#
# If vcpkg is ever used in CI for a disc port, it must be the [core] form (libbluray[core]), never
# default features, which pull in decryption libraries.
set -euo pipefail
ROOT="$1"
bad="$(find "$ROOT" \( -iname '*dvdcss*' -o -iname '*aacs*' -o -iname '*bdplus*' \) 2>/dev/null || true)"
if [ -n "$bad" ]; then
  echo "check-no-disc-decryption: these must not ship:" >&2
  echo "$bad" >&2
  exit 1
fi
echo "check-no-disc-decryption: all good"
