#!/usr/bin/env python3
"""Acceptance for batch 24: a recording through `guiro mcp` —
`start_recording` → `act` → `stop_recording` gives the path of the MP4 and
the last frame as PNG, with the mark of the action.

Uses the clients of `scripts/e2e-mcp.py` and `scripts/e2e-marks.py`. On
WSLg (or any Linux desktop):

    python3 tests/apps/gtk3-sample.py &
    GUIRO=target/debug/guiro GUIRO_E2E_APP=guiro-sample GUIRO_E2E_PID=$! \
    GUIRO_E2E_BUTTON='7' GUIRO_E2E_OUT=/tmp/record python3 scripts/e2e-record-mcp.py

Writes `<out>.mp4` and `<out>-last.png`; checks that the MP4 starts with
`ftyp` and that the last frame has the mark's red.
"""

import importlib.util
import os
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, HERE / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


e2e = load("e2e_mcp", "e2e-mcp.py")
marks = load("e2e_marks", "e2e-marks.py")

APP = os.environ.get("GUIRO_E2E_APP", "guiro-sample")
BUTTON = os.environ.get("GUIRO_E2E_BUTTON", "7")
OUT = os.environ.get("GUIRO_E2E_OUT", "/tmp/guiro-record")


def main():
    client = e2e.Client()
    client.send(
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "e2e-record-mcp", "version": "0"},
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

    started = client.call("start_recording", app=APP)
    match = re.match(r"recording (r\d+): (\d+)x(\d+) at (\d+) fps", started)
    if not match:
        raise SystemExit(f"FAIL: start_recording said {started!r}")
    time.sleep(1)
    client.call("act", ref=button, action="invoke")
    time.sleep(0.3)
    path = f"{OUT}.mp4"
    last = marks.call_image(client, "stop_recording", id=match.group(1), path=path)
    Path(f"{OUT}-last.png").write_bytes(last)
    client.close()

    head = Path(path).read_bytes()[:8]
    if head[4:8] != b"ftyp":
        raise SystemExit(f"FAIL: {path} does not start with ftyp: {head!r}")
    red = marks.red_pixels(last)
    print(f"red pixels in the last frame: {red}")
    if red <= 100:
        raise SystemExit("FAIL: the last frame has no mark")
    print(f"PASS: {path}, {OUT}-last.png has the mark")


if __name__ == "__main__":
    sys.exit(main())
