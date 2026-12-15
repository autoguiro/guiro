#!/usr/bin/env python3
"""Checks a recording of `scripts/e2e-record.sh`: its frame rate, and that
the mark of every click is where the click was made.

    e2e-record-check.py GUIRO VIDEO RECORD.json CLICKS ORIGIN_X ORIGIN_Y

CLICKS holds one click a line, `before after x y`: when `guiro click` started
and returned (ms since the recording's first frame) and the point clicked (on
the screen). ORIGIN is where the recorded picture starts on the screen. A
mark is found as the pixels that turned red against the frame just before the
click; its centre must be within 4 px of the point.
"""

import json
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

MIN_FPS = 9.0
MAX_OFF = 4
# The click circle has a radius of 28 px (D22): about 2400 pixels, less at
# the edge of the picture.
RADIUS = 28
MIN_PIXELS = 800
HALF = 60


def pixels(path):
    """(width, height, channels, rows) of an 8-bit RGB or RGBA PNG."""
    png = Path(path).read_bytes()
    width, height = struct.unpack(">II", png[16:24])
    channels = {2: 3, 6: 4}[png[25]]
    data, at = b"", 8
    while at < len(png):
        length = struct.unpack(">I", png[at : at + 4])[0]
        if png[at + 4 : at + 8] == b"IDAT":
            data += png[at + 8 : at + 8 + length]
        at += 12 + length
    raw = zlib.decompress(data)
    stride = width * channels
    rows, above, pos = [], bytearray(stride), 0
    for _ in range(height):
        kind = raw[pos]
        line = bytearray(raw[pos + 1 : pos + 1 + stride])
        pos += 1 + stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = above[i]
            c = above[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + a) & 0xFF
            elif kind == 2:
                line[i] = (line[i] + b) & 0xFF
            elif kind == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 0xFF
        rows.append(line)
        above = line
    return width, height, channels, rows


def frame(guiro, video, at, out):
    subprocess.run(
        [guiro, "frame", video, "--at", str(max(at, 0)), "-o", str(out)],
        check=True,
        capture_output=True,
    )
    return pixels(out)


def reddened(before, after, x, y):
    """(count, centre) of the pixels near x,y that turned red."""
    width, height, channels, rows = after
    old = before[3]
    count = sum_x = sum_y = 0
    for row in range(max(y - HALF, 0), min(y + HALF, height)):
        for column in range(max(x - HALF, 0), min(x + HALF, width)):
            i = column * channels
            red = rows[row][i] - rows[row][i + 1]
            # Red now and much redder than before: a blue focus border that
            # turns grey also loses green against red.
            if red > 30 and red - (old[row][i] - old[row][i + 1]) > 40:
                count += 1
                sum_x += column
                sum_y += row
    return count, (sum_x / count, sum_y / count) if count else None


def expected(width, height, x, y):
    """The centre of the circle a click at x,y leaves in a picture of this
    size: not x,y where the edge of the picture cuts the circle."""
    disk = [
        (column, row)
        for row in range(max(y - RADIUS, 0), min(y + RADIUS + 1, height))
        for column in range(max(x - RADIUS, 0), min(x + RADIUS + 1, width))
        if (column - x) ** 2 + (row - y) ** 2 <= RADIUS**2
    ]
    return tuple(sum(axis) / len(disk) for axis in zip(*disk))


def main():
    guiro, video, summary, clicks, origin_x, origin_y = sys.argv[1:7]
    failed = False
    record = json.loads(Path(summary).read_text())
    fps = record["frames"] * 1000 / record["duration_ms"]
    ok = fps >= MIN_FPS
    failed |= not ok
    print(f"{'ok  ' if ok else 'FAIL'} {fps:.1f} fps, {record['dropped']} dropped")
    with tempfile.TemporaryDirectory() as tmp:
        for line in Path(clicks).read_text().splitlines():
            before, after, px, py = map(int, line.split())
            x, y = px - int(origin_x), py - int(origin_y)
            base = frame(guiro, video, before - 300, Path(tmp) / "base.png")
            best = (0, None)
            # The mark shows for 600 ms from the moment the input was sent,
            # somewhere between the start and the return of `guiro click`. The
            # clicks' clock starts when `guiro record` says it records, the
            # video's when its first picture was taken: where a first picture
            # takes long (macOS, 0.5 s) the video runs that much ahead of the
            # clicks' clock, so the search goes on up to a second past the return.
            for at in range(after - 100, after + 1000, 100):
                found = reddened(base, frame(guiro, video, at, Path(tmp) / "at.png"), x, y)
                best = max(best, found, key=lambda f: f[0])
            count, centre = best
            if count < MIN_PIXELS:
                ok, where = False, f"no mark near it ({count} red pixels)"
            else:
                wanted = expected(base[0], base[1], x, y)
                dx, dy = centre[0] - wanted[0], centre[1] - wanted[1]
                ok = abs(dx) <= MAX_OFF and abs(dy) <= MAX_OFF
                where = f"mark {dx:+.1f},{dy:+.1f} px off"
            failed |= not ok
            print(f"{'ok  ' if ok else 'FAIL'} click at {x},{y} ({after / 1000:.1f} s): {where}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
