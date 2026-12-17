#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Prints the version: [workspace.package] version in the root Cargo.toml, the one place it lives.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
v="$(awk '/^\[/ { in_ws = ($0 == "[workspace.package]") } in_ws && /^version *=/ { gsub(/^version *= *"|".*$/, ""); print; exit }' "$HERE/Cargo.toml")"
[ -n "$v" ] || { echo "Cargo.toml has no [workspace.package] version" >&2; exit 1; }
echo "$v"
