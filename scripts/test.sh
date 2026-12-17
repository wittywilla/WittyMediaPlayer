#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Runs WittyMediaPlayer's tests with no one at the screen. They open no windows and play no
# sound: every test uses a null sink, never an audio device.
#
#   bash scripts/test.sh [cargo test arguments]
#
# Discs named in WITTY_TEST_DVD or WITTY_TEST_BD are only ever read. FFMPEG_DIR (and on
# Linux LD_LIBRARY_PATH, on macOS DYLD_FALLBACK_LIBRARY_PATH) point at the toolchain's FFmpeg
# the way the build scripts set them.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
exec cargo test --workspace --locked "$@"
