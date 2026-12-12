#!/usr/bin/env python3
"""Acceptance for batch 09: drives `guiro tui` in a pty against
tests/apps/gtk3-sample.py on X11 and checks tasks 1-4.

Usage: scripts/e2e-tui.py <guiro binary> [<repo>]    (needs DISPLAY; xdotool if installed)

A tiny VT parser keeps the screen as text and collects the OSC 52 payloads,
so the copied selector is checked with `guiro find` as the batch's "done"
asks. kesl-gui on the VM is a manual check (PROGRESS, VM debt).
"""
import base64
import ctypes
import fcntl
import json
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import termios
import time

H = sys.argv[1]
REPO = sys.argv[2] if len(sys.argv) > 2 else os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROWS, COLS = 45, 200
APP = 'application[name="guiro-sample"]'
env = dict(os.environ)
env.setdefault("DISPLAY", ":0")
failures = []


def sh(*args, check=True):
    out = subprocess.run(args, capture_output=True, text=True, env=env)
    if check and out.returncode != 0:
        raise SystemExit(f"{args}: {out.returncode} {out.stderr}")
    return out


XDOTOOL = shutil.which("xdotool")


def mousemove(x, y):
    """Puts the pointer at a screen position: xdotool, or XWarpPointer from
    libX11 when xdotool is not installed (it needs root to install)."""
    if XDOTOOL:
        sh(XDOTOOL, "mousemove", str(x), str(y))
        return
    x11 = ctypes.CDLL("libX11.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XDefaultRootWindow.restype = ctypes.c_ulong
    x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x11.XWarpPointer.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                                ctypes.c_uint, ctypes.c_uint, ctypes.c_int, ctypes.c_int]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    dpy = x11.XOpenDisplay(env["DISPLAY"].encode())
    if not dpy:
        raise SystemExit(f"cannot open display {env['DISPLAY']}")
    root = x11.XDefaultRootWindow(dpy)
    x11.XWarpPointer(dpy, 0, root, 0, 0, 0, 0, int(x), int(y))
    x11.XCloseDisplay(dpy)


class Tui:
    def __init__(self):
        self.raw = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
            os.environ["TERM"] = "xterm-256color"
            os.execvp(H, [H, "tui"])

    def pump(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            ready, _, _ = select.select([self.fd], [], [], 0.05)
            if ready:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    return
                if b"\x1b[6n" in data:
                    os.write(self.fd, b"\x1b[1;1R")
                self.raw += data

    def send(self, text, wait=0.6):
        os.write(self.fd, text.encode())
        self.pump(wait)

    def parse(self):
        grid = [[" "] * COLS for _ in range(ROWS)]
        osc = []
        data = self.raw.decode("utf-8", "replace")
        r = c = 0
        i = 0
        csi = re.compile(r"\x1b\[([0-9;?<>=]*)([ -/]*)([@-~])")
        while i < len(data):
            ch = data[i]
            if ch == "\x1b" and i + 1 < len(data):
                if data[i + 1] == "[":
                    m = csi.match(data, i)
                    if not m:
                        break
                    params, final = m.group(1), m.group(3)
                    if final == "H":
                        parts = (params.split(";") + ["1", "1"])[:2]
                        r, c = int(parts[0] or 1) - 1, int(parts[1] or 1) - 1
                    elif final == "J" and params in ("2", "3"):
                        grid = [[" "] * COLS for _ in range(ROWS)]
                    elif final == "K":
                        for x in range(c, COLS):
                            if 0 <= r < ROWS:
                                grid[r][x] = " "
                    i = m.end()
                elif data[i + 1] == "]":
                    end = data.find("\x07", i)
                    if end < 0:
                        break
                    osc.append(data[i + 2:end])
                    i = end + 1
                else:
                    i += 2
            elif ch == "\r":
                c = 0
                i += 1
            elif ch == "\n":
                r += 1
                i += 1
            else:
                if 0 <= r < ROWS and 0 <= c < COLS:
                    grid[r][c] = ch
                c += 1
                i += 1
        return "\n".join("".join(row).rstrip() for row in grid), osc

    def screen(self):
        return self.parse()[0]

    def status(self):
        return self.screen().split("\n")[ROWS - 2]

    def wait_status(self, text, seconds=5.0):
        """The status line once it contains `text`, or as it is at the deadline."""
        end = time.time() + seconds
        while text not in self.status() and time.time() < end:
            self.pump(0.25)
        return self.status()

    def wait_exit(self):
        for _ in range(50):
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                return os.waitstatus_to_exitcode(status)
            self.pump(0.1)
        return None


def check(name, ok, detail=""):
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f"\n     {detail}"))
    if not ok:
        failures.append(name)


def centre(selector):
    out = sh(H, "find", selector, "--format", "json")
    nodes = json.loads(out.stdout)["nodes"]
    b = nodes[0]["bounds"]
    return b["x"] + b["w"] // 2, b["y"] + b["h"] // 2


# A sample killed by the previous run stays on the registry for a while in
# WSLg; its elements would match the same selectors and answer `stale`.
sh(H, "wait", APP, "--gone", "--timeout", "30000", check=False)
app = subprocess.Popen(
    ["python3", f"{REPO}/tests/apps/gtk3-sample.py", "--backend", "x11"],
    env=dict(env, GDK_BACKEND="x11"),
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
)
try:
    sh(H, "wait", APP, "--timeout", "15000")
    time.sleep(1)
    print("     apps:", "; ".join(sh(H, "apps").stdout.split(chr(10))))
    tui = Tui()
    tui.pump(2.5)
    check("starts with the applications", "guiro-sample" in tui.screen(), tui.screen())

    # Task 2: under the cursor (X11).
    scan = f'{APP} >> button[name="Scan"]'
    x, y = centre(scan)
    mousemove(x, y)
    tui.send("c", 2.0)
    check("cursor mode selects the button under the pointer",
          'cursor: button "Scan"' in tui.status(), tui.screen())
    shot = tui.screen()

    # Task 3: copy (OSC 52) and find by the copied selector.
    tui.send("y", 1.0)
    osc = [p for p in tui.parse()[1] if p.startswith("52;c;")]
    copied = base64.b64decode(osc[-1][5:]).decode() if osc else ""
    print("     copied:", copied)
    found = sh(H, "find", copied, check=False) if copied else None
    lines = found.stdout.strip().splitlines() if found else []
    check("guiro find <copied> finds exactly that button",
          len(lines) == 1 and lines[0].endswith('button "Scan"'),
          f"{found.returncode if found else '-'} {lines}")

    # Moving the pointer moves the selection; `c` again stops following.
    x2, y2 = centre(f'{APP} >> button[name="Reports"]')
    mousemove(x2, y2)
    status = tui.wait_status('button "Reports"')
    hit = sh(H, "inspect", "--at", f"{x2},{y2}", check=False).stdout.split("\n")[0]
    check("the selection follows the pointer", 'button "Reports"' in status,
          f"{status} | inspect --at {x2},{y2}: {hit}")
    tui.send("c", 0.5)
    mousemove(x, y)
    tui.pump(1.0)
    check("c again stops following", "following nothing" in tui.status(), tui.status())

    # Task 2: follow the focus.
    # GTK reports `focused` only inside the active window: activate it first.
    if XDOTOOL:
        sh(XDOTOOL, "search", "--pid", str(app.pid), "windowactivate", check=False)
    else:
        sh(H, "click", f'{APP} >> tab[name="Widgets"]', check=False)
    tui.send("f", 0.5)
    sh(H, "do", "focus", f"{APP} >> check_box")
    status = tui.wait_status('focus: check_box "Full scan"')
    focused = sh(H, "inspect", "--focused", check=False)
    check("focus mode selects the focused element", 'focus: check_box "Full scan"' in status,
          f"{status} | inspect --focused: {focused.stdout.split(chr(10))[0]}{focused.stderr.strip()}")
    tui.send("f", 0.3)

    # Task 3: search and refresh.
    tui.send("/" + f'{APP} >> radio_button', 0.3)
    tui.send("\r", 1.5)
    check("search selects the first of the matches", "match 1/2" in tui.status(), tui.status())
    tui.send("n", 1.0)
    check("n goes to the next match", "match 2/2" in tui.status(), tui.status())
    tui.send("r", 1.5)
    check("r refreshes the selected node", tui.status().startswith("refreshed"), tui.status())

    # Task 4: an action through the menu, with confirmation.
    tui.send("/" + f"{APP} >> check_box", 0.3)
    tui.send("\r", 1.5)
    before = "checked" in sh(H, "inspect", f"{APP} >> check_box").stdout.split("\n")[0]
    tui.send("a", 0.5)
    check("a opens the action menu", " action " in tui.screen(), tui.screen())
    tui.send("\r", 1.0)
    check("Enter asks for confirmation", "Perform `" in tui.screen(), tui.screen())
    tui.send("y", 2.0)
    after = "checked" in sh(H, "inspect", f"{APP} >> check_box").stdout.split("\n")[0]
    check("y performs it", tui.status().startswith("ok  ") and before != after,
          f"{tui.status()} before={before} after={after}")

    tui.send("q", 0.5)
    code = tui.wait_exit()
    check("q leaves with exit 0 and restores the screen",
          code == 0 and b"\x1b[?1049l" in tui.raw[-200:],
          f"exit={code} tail={tui.raw[-80:]!r}")
    print("\n--- screen in cursor mode ---")
    print("\n".join(line for line in shot.split("\n")))
finally:
    app.terminate()
    app.wait()

print("\nRESULT:", "FAIL " + ", ".join(failures) if failures else "PASS")
sys.exit(1 if failures else 0)
