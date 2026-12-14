#!/usr/bin/env python3
"""Acceptance for batch 22: an action through `guiro mcp` with
`screenshot: true` comes back with the window and the mark of the action.

Uses the client of `scripts/e2e-mcp.py`. On WSLg (or any Linux desktop):

    python3 tests/apps/gtk3-sample.py &
    GUIRO=target/debug/guiro GUIRO_E2E_APP=guiro-sample GUIRO_E2E_PID=$! \
    GUIRO_E2E_BUTTON='7' GUIRO_E2E_OUT=/tmp/marks python3 scripts/e2e-marks.py

Writes `<out>-act.png` (the button's mark), `<out>-type.png` (the plaque)
and `<out>-plain.png` (`screenshot` without marks), and checks that the
mark's red is in the first one and not in the last one.
"""

import base64
import importlib.util
import os
import re
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("e2e_mcp", HERE / "e2e-mcp.py")
e2e = importlib.util.module_from_spec(spec)
spec.loader.exec_module(e2e)

APP = os.environ.get("GUIRO_E2E_APP", "guiro-sample")
BUTTON = os.environ.get("GUIRO_E2E_BUTTON", "7")
TYPE_INTO = os.environ.get("GUIRO_E2E_EDIT", "edit")
OUT = os.environ.get("GUIRO_E2E_OUT", "/tmp/guiro-marks")
# The layout of the desktop has to have the letters (WSLg: US only).
TEXT = os.environ.get("GUIRO_E2E_TEXT", "Hello 7")


def call_image(client, name, **arguments):
    """Like `Client.call`, plus the PNG bytes of the answer."""
    print(f"> {name} {arguments}")
    reply = client.send("tools/call", {"name": name, "arguments": arguments})
    result = reply["result"]
    if result.get("isError"):
        raise SystemExit(f"FAIL: {name}: {result['content']}")
    text = "\n".join(c["text"] for c in result["content"] if c["type"] == "text")
    print("< " + text.replace("\n", "\n  "))
    images = [c for c in result["content"] if c["type"] == "image"]
    if not images:
        raise SystemExit(f"FAIL: {name} returned no image")
    return base64.b64decode(images[0]["data"])


def red_pixels(png):
    """How many pixels are the mark's red (`#FF3B30` over anything)."""
    width, height = struct.unpack(">II", png[16:24])
    color_type = png[25]
    channels = {2: 3, 6: 4}[color_type]
    data = b""
    at = 8
    while at < len(png):
        length = struct.unpack(">I", png[at : at + 4])[0]
        kind = png[at + 4 : at + 8]
        if kind == b"IDAT":
            data += png[at + 8 : at + 8 + length]
        at += 12 + length
    raw = zlib.decompress(data)
    stride = width * channels
    rows, prev = [], bytearray(stride)
    pos = 0
    for _ in range(height):
        kind = raw[pos]
        line = bytearray(raw[pos + 1 : pos + 1 + stride])
        pos += 1 + stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = prev[i]
            c = prev[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + a) & 0xFF
            elif kind == 2:
                line[i] = (line[i] + b) & 0xFF
            elif kind == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 0xFF
        rows.append(bytes(line))
        prev = line
    count = 0
    for line in rows:
        for x in range(width):
            r, g, b = line[x * channels : x * channels + 3]
            if r > 200 and g < 140 and b < 140 and r - g > 90:
                count += 1
    return count


def main():
    client = e2e.Client()
    client.send(
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "e2e-marks", "version": "0"},
        },
    )
    client.send("notifications/initialized", notify=True)
    apps = client.call("list_apps")
    pids = re.findall(rf'^"{re.escape(APP)}"(?: "[^"]*")? pid (\d+)', apps, re.MULTILINE)
    pid = os.environ.get("GUIRO_E2E_PID") or (pids[0] if pids else None)
    if not pid:
        raise SystemExit(f"FAIL: {APP} is not running")
    snapshot = client.call("snapshot", app=pid)
    button = e2e.refs_by_label(snapshot).get(BUTTON)
    if not button:
        raise SystemExit(f"FAIL: no button {BUTTON!r} in the snapshot")

    act = call_image(client, "act", ref=button, action="invoke", screenshot=True)
    Path(f"{OUT}-act.png").write_bytes(act)
    plain = call_image(client, "screenshot", app=APP)
    Path(f"{OUT}-plain.png").write_bytes(plain)
    marked = call_image(client, "screenshot", app=APP, marks=True)
    Path(f"{OUT}-marked.png").write_bytes(marked)

    edit = next(
        (m.group(1) for m in re.finditer(r"\[(e\d+)\] edit\b", snapshot)), None
    )
    if edit:
        typed = call_image(client, "type_text", ref=edit, text=TEXT, screenshot=True)
        Path(f"{OUT}-type.png").write_bytes(typed)
    client.close()

    red_act, red_plain = red_pixels(act), red_pixels(plain)
    print(f"red pixels: act {red_act}, plain {red_plain}, marked {red_pixels(marked)}")
    if red_act <= red_plain + 100:
        raise SystemExit("FAIL: the action's PNG has no mark")
    print(f"PASS: {OUT}-act.png has the mark")


if __name__ == "__main__":
    sys.exit(main())
