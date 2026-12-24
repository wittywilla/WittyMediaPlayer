#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Writes, as Markdown, what one or more FFmpeg builds of scripts/build-ffmpeg.sh can read: every decoder and demuxer
# per build, and what FFmpeg has that a build lacks, with the reason. Reads what configure settled on, so it needs
# no program from the build and works for builds made on another system.
#
#   bash scripts/ffmpeg-table.sh <name>=<prefix> [<name>=<prefix> ...] >table.md
#
# <prefix> is an FFmpeg prefix (or any folder holding config.h, config_components.h and configure).
set -euo pipefail
[ $# -gt 0 ] || { echo "usage: ffmpeg-table.sh <name>=<prefix> ..." >&2; exit 64; }
python3 -I - "$@" <<'PY'
import os, re, sys

# Why a library FFmpeg could use is not in any build.
LEFT_OUT = {
    "libfdk_aac": "non-free", "libmpeghdec": "non-free", "libfdk_xhe_aac": "non-free", "decklink": "non-free",
    "libbluray": "disc decryption or a loader for it: never", "libdvdread": "disc decryption or a loader for it: never",
    "libdvdnav": "disc decryption or a loader for it: never",
    "liblcevc_dec": "BSD-3-Clause-Clear, which states it grants no patent rights, with added terms",
    "libplacebo": "only in the server build on Linux; elsewhere HDR is mapped with zimg and tonemap",
    "libsnappy": "FFmpeg reads HAP itself (the library is only for making it)",
}

def load(prefix):
    d = os.path.join(prefix, "share", "ffmpeg-config")
    if not os.path.isdir(d):
        d = prefix
    on = {}
    for name in ("config.h", "config_components.h"):
        with open(os.path.join(d, name), encoding="utf-8") as f:
            for m in re.finditer(r"^#define (?:CONFIG|HAVE|ARCH)_(\w+) ([01])$", f.read(), re.M):
                on[m.group(1).lower()] = on.get(m.group(1).lower()) or m.group(2) == "1"
    with open(os.path.join(d, "configure"), encoding="utf-8") as f:
        conf = f.read()
    deps = {}
    for m in re.finditer(r'^(\w+?)_(deps|deps_any|select)="([^"]*)"', conf, re.M):
        deps.setdefault(m.group(1), {})[m.group(2)] = m.group(3).split()
    return on, deps

def reason(comp, on, deps, seen=()):
    d = deps.get(comp, {})
    for dep in d.get("deps", []) + d.get("select", []):
        if on.get(dep):
            continue
        if dep in LEFT_OUT:
            return f"{dep}: {LEFT_OUT[dep]}"
        if dep == "lgpl_gpl":
            return "FFmpeg builds it only with --enable-gpl, and this build is LGPL"
        if dep == "gpl":
            return "GPL, and this build is LGPL"
        if dep in deps and dep not in seen:
            return reason(dep, on, deps, seen + (comp,))
        return f"needs {dep}, which this build or system does not have"
    any_ = d.get("deps_any", [])
    if any_ and not any(on.get(a) for a in any_):
        return "needs one of " + ", ".join(any_)
    if comp.endswith(("_hwaccel",)):
        return "not switched on"
    return "switched off in this recipe"

builds = []
for arg in sys.argv[1:]:
    name, _, prefix = arg.partition("=")
    builds.append((name, *load(prefix)))

print("# What this FFmpeg reads\n")
print("Made by `scripts/ffmpeg-table.sh` from what FFmpeg's configure settled on.\n")
print("| Build | " + " | ".join(n for n, _, _ in builds) + " |")
print("|---|" + "---|" * len(builds))
for kind in ("decoder", "demuxer", "parser", "bsf", "filter", "encoder", "muxer", "protocol", "hwaccel"):
    counts = [sum(1 for k, v in on.items() if v and k.endswith("_" + kind)) for _, on, _ in builds]
    print(f"| {kind}s | " + " | ".join(map(str, counts)) + " |")

for kind in ("decoder", "demuxer"):
    every = sorted({k for _, on, _ in builds for k in on if k.endswith("_" + kind)})
    print(f"\n## {kind.title()}s: missing somewhere\n")
    print("| Name | " + " | ".join(n for n, _, _ in builds) + " |")
    print("|---|" + "---|" * len(builds))
    for comp in every:
        if all(on.get(comp) for _, on, _ in builds):
            continue
        cells = ["yes" if on.get(comp) else reason(comp, on, deps) for _, on, deps in builds]
        print(f"| {comp[:-len(kind) - 1]} | " + " | ".join(cells) + " |")
    print(f"\n## {kind.title()}s: in every build\n")
    print(", ".join(c[:-len(kind) - 1] for c in every if all(on.get(c) for _, on, _ in builds)))
PY
