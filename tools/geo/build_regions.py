#!/usr/bin/env python3
"""Packs the server browser's country database and flags.

    build_regions.py <dbip-country-ipv4.csv> <flag-icons package dir> <output dir>

The CSV (start,end,code) is DB-IP Lite as published by
https://www.npmjs.com/package/@ip-location-db/dbip-country (CC BY 4.0), the
flags are https://www.npmjs.com/package/flag-icons (MIT). Needs Pillow and a
Chromium based browser (RUSTCLIENT_BROWSER, default google-chrome).

countries.bin.bz2: u16 count, count two-letter codes, then for every range in
address order a LEB128 length in /24 blocks and a code index + 1 (0: unknown).
flags.bin.bz2: 32x24 RGB flags in the same order as the codes.
"""

import bz2
import ipaddress
import os
import pathlib
import subprocess
import sys
import tempfile

from PIL import Image

WIDTH, HEIGHT, ACROSS, ZOOM = 32, 24, 16, 4
BLOCKS = 1 << 24


def blocks(path):
    """The code of every /24, taken from the address in its middle."""
    table = [None] * BLOCKS
    for line in open(path, encoding="ascii"):
        start, end, code = line.strip().split(",")
        start, end = (int(ipaddress.IPv4Address(a)) for a in (start, end))
        # First and last block whose .128 address lies in the range.
        first, last = (start + 127) >> 8, (end - 128) >> 8
        if last >= first:
            table[first : last + 1] = [code] * (last + 1 - first)
    return table


def leb128(value):
    out = bytearray()
    while value > 127:
        out.append(value & 127 | 128)
        value >>= 7
    out.append(value)
    return out


def sheet(codes, package):
    """Every flag on one page, drawn large and scaled down for clean edges."""
    w, h = WIDTH * ZOOM, HEIGHT * ZOOM
    cells = "".join(
        f'<img src="{(package / "flags/4x3" / f"{code.lower()}.svg").as_uri()}">'
        for code in codes
    )
    page = (
        f"<style>body{{margin:0;width:{w * ACROSS}px;font-size:0}}"
        f"img{{width:{w}px;height:{h}px}}</style>{cells}"
    )
    rows = -(-len(codes) // ACROSS)
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        (folder / "flags.html").write_text(page)
        subprocess.run(
            [
                os.environ.get("RUSTCLIENT_BROWSER", "google-chrome"),
                "--headless",
                "--hide-scrollbars",
                "--force-device-scale-factor=1",
                f"--user-data-dir={folder / 'profile'}",
                f"--window-size={w * ACROSS},{h * rows}",
                f"--screenshot={folder / 'flags.png'}",
                (folder / "flags.html").as_uri(),
            ],
            check=True,
            stderr=subprocess.DEVNULL,
        )
        image = Image.open(folder / "flags.png").convert("RGB")
    out = bytearray()
    for index in range(len(codes)):
        x, y = index % ACROSS * w, index // ACROSS * h
        flag = image.crop((x, y, x + w, y + h))
        out += flag.resize((WIDTH, HEIGHT), Image.Resampling.BOX).tobytes()
    return bytes(out)


def main():
    csv, package, output = map(pathlib.Path, sys.argv[1:])
    table = blocks(csv)
    codes = sorted({code for code in table if code})
    missing = [c for c in codes if not (package / f"flags/4x3/{c.lower()}.svg").exists()]
    if missing:
        sys.exit(f"no flag for {missing}")
    number = {code: index + 1 for index, code in enumerate(codes)}
    number[None] = 0
    data = bytearray(len(codes).to_bytes(2, "little") + "".join(codes).encode())
    start = ranges = 0
    for block in range(1, BLOCKS + 1):
        if block == BLOCKS or table[block] != table[start]:
            data += leb128(block - start) + bytes([number[table[start]]])
            start = block
            ranges += 1
    output.mkdir(parents=True, exist_ok=True)
    flags = sheet(codes, package.resolve())
    for name, raw in (("countries", bytes(data)), ("flags", flags)):
        packed = bz2.compress(raw)
        (output / f"{name}.bin.bz2").write_bytes(packed)
        print(f"{name}: {len(raw)} -> {len(packed)} bytes")
    print(f"{len(codes)} countries, {ranges} ranges")


main()
