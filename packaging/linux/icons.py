#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
"""Writes the icon in every size a desktop looks for, from resources/icon-256.png and icon.svg.

    python3 -I packaging/linux/icons.py <resources folder> <icons/hicolor folder>

The smaller sizes are averaged down from the 256 one (Python's own library, so the build needs no
picture program); above that the desktop draws the SVG.
"""
import os
import struct
import sys
import zlib

APP = "com.wittywilla.WittyMediaPlayer"
SIZES = (16, 22, 24, 32, 48, 64, 128, 256)


def read_png(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path + " is not a PNG"
    pos, idat = 8, b""
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    assert depth == 8 and colour in (2, 6) and interlace == 0, path + ": only plain 8-bit RGB or RGBA"
    step = 4 if colour == 6 else 3
    raw, rows, prev, pos = zlib.decompress(idat), [], bytearray(width * step), 0
    for _ in range(height):
        mode = raw[pos]
        row = bytearray(raw[pos + 1 : pos + 1 + width * step])
        pos += 1 + width * step
        for i in range(len(row)):
            a = row[i - step] if i >= step else 0
            b = prev[i]
            c = prev[i - step] if i >= step else 0
            if mode == 1:
                row[i] = (row[i] + a) & 255
            elif mode == 2:
                row[i] = (row[i] + b) & 255
            elif mode == 3:
                row[i] = (row[i] + (a + b) // 2) & 255
            elif mode == 4:
                p = a + b - c
                near = min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]
                row[i] = (row[i] + near) & 255
        prev = row
        rows.append([tuple(row[x : x + 4]) if step == 4 else (*row[x : x + 3], 255) for x in range(0, len(row), step)])
    return rows


def shrink(rows, size):
    """Each new pixel is the average of the area it covers, weighted by how opaque that is."""
    src = len(rows)
    scale = src / size

    def spans(i):
        lo, hi = i * scale, (i + 1) * scale
        return [(j, min(hi, j + 1) - max(lo, j)) for j in range(int(lo), min(src, int(hi - 1e-9) + 1))]

    out = []
    for y in range(size):
        line = []
        for x in range(size):
            r = g = b = a = area = 0.0
            for sy, wy in spans(y):
                for sx, wx in spans(x):
                    pr, pg, pb, pa = rows[sy][sx]
                    w = wx * wy
                    area += w
                    a += pa * w
                    r += pr * pa * w
                    g += pg * pa * w
                    b += pb * pa * w
            line.append((round(r / a), round(g / a), round(b / a), round(a / area)) if a else (0, 0, 0, 0))
        out.append(line)
    return out


def write_png(path, rows):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)
    head = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 6, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main(resources, hicolor):
    big = read_png(os.path.join(resources, "icon-256.png"))
    for size in SIZES:
        folder = os.path.join(hicolor, f"{size}x{size}", "apps")
        os.makedirs(folder, exist_ok=True)
        write_png(os.path.join(folder, APP + ".png"), big if size == len(big) else shrink(big, size))
    folder = os.path.join(hicolor, "scalable", "apps")
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(resources, "icon.svg"), "rb") as svg, open(os.path.join(folder, APP + ".svg"), "wb") as out:
        out.write(svg.read())


if __name__ == "__main__":
    main(*sys.argv[1:3])
