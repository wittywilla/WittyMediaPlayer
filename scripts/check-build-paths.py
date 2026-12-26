#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
"""Stops a packing that would carry the paths of the computer it was built on.

    check-build-paths.py [--folder <build folder>]... <finished file or folder>...

Looks in every file, and inside zip, jar, wmod, tar and gz/xz/bz2 archives, for the builder's home folder, user
name and build folders. All of them are worked out from this computer as it runs; none is written here, and none is
printed: a finding names the file and what kind of thing it holds. A disk image, installer or AppImage can't be
opened here, so the folder it is made from is checked before it is made.
"""

import bz2
import getpass
import gzip
import io
import lzma
import os
import re
import sys
import tarfile
import zipfile

# Accounts that build machines have, which say nothing about anybody and are common words in programs.
NOBODY = {"root", "user", "admin", "administrator", "runner", "runneradmin", "build", "builder", "ubuntu", "witty",
          "wittywilla", "vagrant", "docker", "ci"}
SOMEBODY = re.compile(rb"(?:[/\\]users[/\\]|/home/)([^/\\\0\"'<>:\n]{1,64})[/\\]\.(?:cargo|rustup)[/\\]")


def forms(path):
    """A folder as programs write it: either slash, and as MSYS and Windows name a drive."""
    out = set()
    for p in {path, os.path.realpath(path)}:
        p = p.rstrip("/\\")
        # A folder right under the root (/root, /mnt, /tmp) names nobody.
        if len([x for x in re.split(r"[/\\]+", p) if x and not x.endswith(":")]) < 2:
            continue
        f = p.replace("\\", "/")
        out.add(f)
        drive = re.match(r"^(?:/([a-zA-Z])|([a-zA-Z]):)(/.*)$", f)
        if drive:
            letter, rest = (drive[1] or drive[2]), drive[3]
            out.update({f"{letter}:{rest}", f"/{letter}{rest}"})
        out.update({x.replace("/", "\\") for x in list(out)})
    return out


def needles(folders):
    """(what it is, its bytes in lower case)"""
    env = os.environ
    found = []

    def folder(kind, path):
        if path:
            found.extend((kind, f) for f in forms(path))

    homes = [env.get("HOME"), env.get("USERPROFILE"), os.path.expanduser("~")]
    try:
        import pwd

        homes.append(pwd.getpwuid(os.getuid()).pw_dir)
    except ImportError:
        pass
    for home in homes:
        folder("the home folder", home)
    for key in ("CARGO_HOME", "CARGO_TARGET_DIR", "RUSTUP_HOME", "WMP_TOOLCHAIN", "GITHUB_WORKSPACE",
                "ANDROID_NDK_HOME"):
        folder(f"the folder of {key}", env.get(key))
    folder("the source folder", os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    for path in folders + env.get("WITTY_BUILD_FOLDERS", "").split(os.pathsep):
        folder("a build folder", path)

    names = [env.get("USER"), env.get("LOGNAME"), env.get("USERNAME")]
    try:
        names.append(getpass.getuser())
    except Exception:  # no account database: the variables above are what there is
        pass
    names += [os.path.basename(h.rstrip("/\\").replace("\\", "/")) for h in homes if h]
    for name in names:
        if name and len(name) >= 4 and name.lower() not in NOBODY:
            found.append(("the user name", name))

    out = {}
    for kind, text in found:
        low = text.lower()
        out.setdefault(low.encode("utf-8", "surrogateescape"), kind)
        out.setdefault(low.encode("utf-16-le", "surrogatepass"), kind)  # Windows resources and installers
    return [(kind, b) for b, kind in out.items()]


class Search:
    def __init__(self, wanted):
        self.wanted = wanted
        self.found = []
        self.files = 0

    def bytes_of(self, label, data):
        low = data.lower()
        kinds = {kind for kind, needle in self.wanted if needle in low}
        # A file built on another computer: its account is unknown here, but its cargo folder's shape isn't.
        kinds.update("somebody's cargo folder" for _ in SOMEBODY.finditer(low))
        kinds = sorted(kinds)
        if kinds:
            self.found.append(f"{self.clean(label)} holds {', '.join(kinds)}")

    def clean(self, label):
        """The label without what was found, should a file's own name hold it."""
        for _, needle in sorted(self.wanted, key=lambda n: -len(n[1])):
            try:
                text = needle.decode("utf-8")
            except UnicodeDecodeError:
                continue
            if "\0" not in text:
                label = re.sub(re.escape(text), "<hidden>", label, flags=re.I)
        return label

    def file(self, label, data, depth=0):
        self.files += 1
        self.bytes_of(label, data)
        self.bytes_of(f"the name of {label}", label.encode("utf-8", "surrogateescape"))
        if depth > 4:
            return
        try:
            if data[:2] == b"PK" and zipfile.is_zipfile(io.BytesIO(data)):
                with zipfile.ZipFile(io.BytesIO(data)) as z:
                    for info in z.infolist():
                        if not info.is_dir():
                            self.file(f"{label}!{info.filename}", z.read(info), depth + 1)
            elif data[257:262] == b"ustar":
                self.tar(label, data, depth)
            elif data[:2] == b"\x1f\x8b":
                self.file(f"{label}!unpacked", gzip.decompress(data), depth + 1)
            elif data[:6] == b"\xfd7zXZ\x00":
                self.file(f"{label}!unpacked", lzma.decompress(data), depth + 1)
            elif data[:3] == b"BZh":
                self.file(f"{label}!unpacked", bz2.decompress(data), depth + 1)
        except (zipfile.BadZipFile, tarfile.TarError, OSError, EOFError, lzma.LZMAError, RuntimeError,
                NotImplementedError, ValueError) as e:
            # What can't be opened can't be said to be clean.
            self.found.append(f"{self.clean(label)} can't be opened to be searched ({type(e).__name__})")

    def tar(self, label, data, depth):
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as t:
            for m in t:
                owner = f"{m.uname} {m.gname} {m.name} {m.linkname}"
                self.bytes_of(f"the list of {label}", owner.encode("utf-8", "surrogateescape"))
                if m.isfile():
                    self.file(f"{label}!{m.name}", t.extractfile(m).read(), depth + 1)

    def path(self, root):
        if not os.path.exists(root):
            self.found.append(f"{self.clean(root)} is not there to be searched")
        elif os.path.isfile(root):
            with open(root, "rb") as f:
                self.file(os.path.basename(root), f.read())
        else:
            for folder, dirs, files in os.walk(root):
                for name in sorted(dirs + files):
                    p = os.path.join(folder, name)
                    label = os.path.relpath(p, root).replace("\\", "/")
                    if os.path.islink(p):
                        self.bytes_of(f"the link {label}", os.readlink(p).encode("utf-8", "surrogateescape"))
                    elif os.path.isfile(p):
                        with open(p, "rb") as f:
                            self.file(label, f.read())


def main(argv):
    folders, paths = [], []
    args = iter(argv)
    for a in args:
        if a == "--folder":
            folders.append(next(args))
        else:
            paths.append(a)
    if not paths:
        sys.exit(__doc__)
    wanted = needles(folders)
    if not any(kind == "the home folder" for kind, _ in wanted) and not any(k == "the source folder" for k, _ in wanted):
        sys.exit("check-build-paths: nothing to look for could be worked out, so nothing was proven")
    search = Search(wanted)
    for p in paths:
        search.path(p)
    if search.found:
        for line in search.found[:60]:
            print(f"check-build-paths: {line}", file=sys.stderr)
        sys.exit(f"check-build-paths: {len(search.found)} finding(s): this must not be packed")
    if not search.files:
        sys.exit("check-build-paths: no file was searched")
    print(f"check-build-paths: {search.files} files searched, none names this computer's folders or account")


if __name__ == "__main__":
    main(sys.argv[1:])
