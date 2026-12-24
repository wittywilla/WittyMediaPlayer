#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Unpacks a container image pinned by digest into a folder, for machines with no Docker or Podman:
#   python3 -I oci-rootfs.py <registry>/<repository>@sha256:<digest> <folder>
# Every blob is checked against the digest that names it.
import hashlib, json, os, subprocess, sys, urllib.request

image, root = sys.argv[1], sys.argv[2]
name, digest = image.split("@")
registry, repo = name.split("/", 1)
TYPES = "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json"


def get(kind, ref, accept=None):
    url = f"https://{registry}/v2/{repo}/{kind}/{ref}"
    return urllib.request.urlopen(urllib.request.Request(url, headers={"Accept": accept} if accept else {}), timeout=600)


def check(data_hash, want):
    if "sha256:" + data_hash != want:
        sys.exit(f"{image}: a blob is not what its digest says")


raw = get("manifests", digest, TYPES).read()
check(hashlib.sha256(raw).hexdigest(), digest)
os.makedirs(root, exist_ok=True)
for layer in json.loads(raw)["layers"]:
    part = root + ".layer"
    h = hashlib.sha256()
    with get("blobs", layer["digest"]) as r, open(part, "wb") as f:
        while chunk := r.read(1 << 20):
            h.update(chunk)
            f.write(chunk)
    check(h.hexdigest(), layer["digest"])
    # No owners (one user only) and no device files (the host's /dev is mounted over them).
    subprocess.run(["tar", "-xzf", part, "-C", root, "--no-same-owner", "--exclude=dev/*", "--exclude=.wh.*"], check=True)
    os.remove(part)
