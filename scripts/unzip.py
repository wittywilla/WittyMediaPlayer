# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# unzip.py <archive> <folder>: a zip unpacked with its programs still runnable and its links still links (Python's own
# zipfile command loses both, which the Android NDK can't do without).
import os, stat, sys, zipfile

archive, out = sys.argv[1], os.path.realpath(sys.argv[2])
with zipfile.ZipFile(archive) as z:
    links = []
    for info in z.infolist():
        mode = info.external_attr >> 16
        if stat.S_ISLNK(mode):
            links.append(info)
            continue
        path = z.extract(info, out)
        if mode & 0o111 and not info.is_dir():
            os.chmod(path, 0o755)
    # Links last, so nothing is written through one; each must stay inside the folder.
    for info in links:
        path = os.path.join(out, info.filename)
        target = z.read(info).decode()
        if not os.path.realpath(os.path.join(os.path.dirname(path), target)).startswith(out + os.sep):
            sys.exit(f"unzip: {info.filename} points outside")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        os.symlink(target, path)
