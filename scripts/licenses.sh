#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Lists the licence of every crate the workspace builds with, from `cargo metadata` (so it needs
# only what `cargo fetch` already got from crates.io, and no other network).
#
#   bash scripts/licenses.sh            a table of crate, version, licence, source (Markdown)
#   bash scripts/licenses.sh --check    fail if a crate has no licence, or one that isn't on the allowed list
#
# The allowed list is open-source licences compatible with GPL-3.0-or-later. A crate whose licence
# is an OR of several passes when one of them is allowed.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo metadata --format-version 1 --locked | python3 -I -c '
import json, re, sys
check = "--check" in sys.argv[1:]
allowed = {"MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
           "MPL-2.0", "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "0BSD", "Unlicense", "BSL-1.0", "OFL-1.1",
           "LicenseRef-UFL-1.0", "CDLA-Permissive-2.0", "NCSA", "GPL-3.0-or-later", "GPL-3.0-only",
           "LGPL-2.1-or-later", "LGPL-3.0-or-later", "AGPL-3.0-or-later", "LGPL-2.1-only", "MIT-0", "bzip2-1.0.6", "OpenSSL", "WTFPL"}
meta = json.load(sys.stdin)
members = set(meta["workspace_members"])
rows, bad = [], []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    lic = (p.get("license") or "").strip()
    local = p["id"] in members
    src = "workspace" if local else ("git" if (p.get("source") or "").startswith("git") else "crates.io")
    rows.append((p["name"], p["version"], lic or "(none: see its source)", src))
    terms = [t.strip("() ") for t in re.split(r"\s+(?:OR|AND)\s+|/", lic.replace(" WITH ", "\x00"))] if lic else []
    terms = [t.replace("\x00", " WITH ") for t in terms]
    if not lic or not any(t in allowed for t in terms):
        bad.append((p["name"], p["version"], lic))
if check:
    for n, v, l in bad:
        print(f"licence not allowed or missing: {n} {v}: {l or chr(40) + chr(110) + chr(111) + chr(110) + chr(101) + chr(41)}", file=sys.stderr)
    sys.exit(1 if bad else 0)
print("| Crate | Version | Licence | From |\n|---|---|---|---|")
for r in rows:
    print("| " + " | ".join(r) + " |")
' "$@"
