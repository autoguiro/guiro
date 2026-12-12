#!/usr/bin/env python3
"""Batch 07 task 5: compare the `vision` map of a window with a map that is
known to be right (the probe's, or the accessibility tree's).

    scripts/vision-compare.py 'application[pid="1234"]' --truth probe
    scripts/vision-compare.py 'application[name="kesl-gui"]' --truth probe \
        --expect Scan,Update,Reports,Settings,View

For every visible, named control of the truth (buttons, tabs, check boxes,
…; not the buttons of a Windows title bar) with screen bounds it looks for the vision node that overlaps it most and
reports:
  * label read  - a vision node whose text equals the control's name lies on it
  * IoU > 0.5   - the best-overlapping vision node covers it (task 5)
and the time `tree --source vision` took. Exit 1 when a name of `--expect`
is not read, or a share is below `--min-labels` / `--min-iou`.

GUIRO selects the binary (default: guiro on PATH).
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time

CONTROLS = {
    "button",
    "toggle_button",
    "check_box",
    "radio_button",
    "combo_box",
    "tab",
    "menu_item",
    "link",
    "list_item",
}


def tree(guiro, selector, source):
    started = time.monotonic()
    out = subprocess.run(
        [guiro, "tree", "--source", source, selector, "--format", "json"],
        capture_output=True,
        text=True,
    )
    took = time.monotonic() - started
    if out.returncode != 0:
        sys.exit(f"guiro tree --source {source} failed ({out.returncode}): {out.stderr.strip()}")
    data = json.loads(out.stdout)
    return (data if isinstance(data, list) else [data]), took


def walk(nodes):
    for node in nodes:
        # A Windows title bar draws glyphs, not the names of its buttons
        # (System, Minimize, Maximize, Close): no label to read there.
        if node.get("native_role") == "TitleBar":
            continue
        yield node
        yield from walk(node.get("children") or [])


def norm(text):
    return re.sub(r"\s+", " ", (text or "").replace("&", "")).strip().lower()


def iou(a, b):
    x0, y0 = max(a["x"], b["x"]), max(a["y"], b["y"])
    x1 = min(a["x"] + a["w"], b["x"] + b["w"])
    y1 = min(a["y"] + a["h"], b["y"] + b["h"])
    if x1 <= x0 or y1 <= y0:
        return 0.0
    inter = (x1 - x0) * (y1 - y0)
    return inter / (a["w"] * a["h"] + b["w"] * b["h"] - inter)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("selector")
    parser.add_argument("--truth", default="probe", choices=("probe", "a11y"))
    parser.add_argument("--expect", default="", help="comma-separated labels that must be read")
    parser.add_argument("--min-labels", type=float, default=0.0)
    parser.add_argument("--min-iou", type=float, default=0.0)
    args = parser.parse_args()
    guiro = os.environ.get("GUIRO", "guiro")

    truth_roots, _ = tree(guiro, args.selector, args.truth)
    vision_roots, took = tree(guiro, args.selector, "vision")
    vision = [
        n for n in walk(vision_roots) if n.get("bounds") and n.get("role") not in ("application", "window")
    ]
    # A menu item of a closed menu is `visible` on AT-SPI but not `showing`.
    showing = any("showing" in n.get("states", []) for n in walk(truth_roots))
    controls = [
        n
        for n in walk(truth_roots)
        if n.get("role") in CONTROLS
        and (not showing or "showing" in n.get("states", []))
        and norm(n.get("name"))
        and n.get("bounds")
        and n["bounds"]["w"] > 0
        and n["bounds"]["h"] > 0
    ]
    if not controls:
        sys.exit(f"the {args.truth} map has no named control with bounds to compare")

    labels = overlaps = 0
    print(f"{'control':<34}{'best vision node':<40}{'IoU':>6}  label")
    for control in controls:
        b = control["bounds"]
        best = max(vision, key=lambda v: iou(b, v["bounds"]), default=None)
        best_iou = iou(b, best["bounds"]) if best else 0.0
        name = norm(control["name"])
        read = any(
            norm(v.get("name") or v.get("value")) == name and iou(b, v["bounds"]) > 0 for v in vision
        )
        labels += read
        overlaps += best_iou > 0.5
        shown = f'{best["role"]} "{best.get("name") or ""}"' if best else "-"
        print(f'{control["role"] + " " + repr(control["name"]):<34}{shown:<40}{best_iou:>6.2f}  {"yes" if read else "NO"}')

    total = len(controls)
    print(
        f"\n{total} controls: labels read {labels}/{total} ({100 * labels / total:.0f}%), "
        f"IoU > 0.5 {overlaps}/{total} ({100 * overlaps / total:.0f}%); "
        f"tree --source vision {took:.2f} s"
    )
    failed = False
    names = {norm(v.get("name")) for v in vision}
    for want in filter(None, (w.strip() for w in args.expect.split(","))):
        if norm(want) not in names:
            print(f"FAIL: {want!r} was not read")
            failed = True
    if labels / total < args.min_labels or overlaps / total < args.min_iou:
        print("FAIL: below the required share")
        failed = True
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
