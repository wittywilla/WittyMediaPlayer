#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Puts into a package's third-party list what its FFmpeg was really built with: the ffmpeg-static rows are replaced
# by the ones scripts/build-ffmpeg.sh wrote (name, version, licence, source, and the flag that shows it), and
# FFmpeg's own row says the licence this build has.
#
#   bash scripts/ffmpeg-credits.sh <FFmpeg prefix> <THIRD-PARTY.tsv to rewrite>
set -euo pipefail
PREFIX="$1"
TSV="$2"
licence=LGPL-3.0-or-later
! grep -q '^#define CONFIG_GPL 1' "$PREFIX/share/ffmpeg-config/config.h" || licence=GPL-3.0-or-later
new="$(mktemp)"
awk -F'\t' -v OFS='\t' -v lic="$licence" '$5 == "ffmpeg-static" { next } $1 == "FFmpeg" { $3 = lic } { print }' "$TSV" >"$new"
cat "$PREFIX/ffmpeg-libs.tsv" >>"$new"
cat "$new" >"$TSV"
rm -f "$new"
