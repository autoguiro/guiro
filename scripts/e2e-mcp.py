#!/usr/bin/env python3
"""Acceptance for batch 08: the calculator scenario through `guiro mcp`.

An MCP client on the standard library only: it starts `guiro mcp`, calls
`list_apps`, `snapshot`, `act` on the refs of the keys and `inspect` on the
display, the way a model does, and prints every call and answer (the log goes
into PROGRESS.md).

Defaults address gnome-calculator on the Ubuntu VM (17 × 23 = 391). Where the
VM is not available the GTK3 gallery stands in:

    python3 tests/apps/gtk3-sample.py &
    GUIRO=target/debug/guiro GUIRO_E2E_APP=guiro-sample \
    GUIRO_E2E_KEYS='7 + 5 =' GUIRO_E2E_EXPECT=12 \
    GUIRO_E2E_PID=$! GUIRO_E2E_DISPLAY='*[name="display"]' python3 scripts/e2e-mcp.py

`close` is always refused for the application above, which the script did not
start. With `GUIRO_E2E_LAUNCH` (a JSON array: program and arguments) the
script also launches that program and closes it; take one that is not running
and that hides rather than quits, e.g. on the KESL stand without its tray copy

    GUIRO_E2E_LAUNCH='["/opt/kaspersky/kesl/libexec/kesl-gui"]'
"""

import json
import os
import re
import subprocess
import sys
import time

GUIRO = os.environ.get("GUIRO", "guiro")
APP = os.environ.get("GUIRO_E2E_APP", "gnome-calculator")
KEYS = os.environ.get("GUIRO_E2E_KEYS", "1 7 × 2 3 =").split()
EXPECT = os.environ.get("GUIRO_E2E_EXPECT", "391")
DISPLAY = os.environ.get("GUIRO_E2E_DISPLAY", "edit")
LAUNCH = os.environ.get("GUIRO_E2E_LAUNCH")


class Client:
    def __init__(self):
        self.proc = subprocess.Popen(
            [GUIRO, "mcp"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )
        self.next_id = 0

    def send(self, method, params=None, notify=False):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if not notify:
            self.next_id += 1
            message["id"] = self.next_id
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()
        if notify:
            return None
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise SystemExit("guiro mcp closed its stdout")
            reply = json.loads(line)
            if reply.get("id") == self.next_id:
                return reply

    def call(self, name, refused=False, **arguments):
        """`refused`: the tool has to answer an error."""
        print(f"> {name} {json.dumps(arguments, ensure_ascii=False)}")
        reply = self.send("tools/call", {"name": name, "arguments": arguments})
        result = reply["result"]
        text = "\n".join(c["text"] for c in result["content"] if c["type"] == "text")
        images = sum(1 for c in result["content"] if c["type"] == "image")
        shown = text if len(text) < 1500 else text[:1500] + "\n…"
        print("< " + shown.replace("\n", "\n  ") + (f"\n  (+{images} image)" if images else ""))
        if bool(result.get("isError")) != refused:
            answered = "did not refuse" if refused else "answered an error"
            raise SystemExit(f"FAIL: {name} {answered}")
        return text

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=10)


def refs_by_label(snapshot):
    """`[e7] button "7" (invoke)` -> {"7": "e7"}."""
    found = {}
    for line in snapshot.splitlines():
        match = re.match(r'\s*\[(e\d+)\] (?:button|toggle_button) "([^"]*)"', line)
        if match:
            found.setdefault(match.group(2), match.group(1))
    return found


def main():
    client = Client()
    init = client.send(
        "initialize",
        {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "e2e-mcp", "version": "0"},
        },
    )
    print(f"initialize: {init['result']['serverInfo']}")
    client.send("notifications/initialized", notify=True)

    apps = client.call("list_apps")
    # Address the application by pid: another copy with the same name (a
    # parallel test run on the same desktop) must not make a step ambiguous.
    pids = re.findall(rf'^"{re.escape(APP)}"(?: "[^"]*")? pid (\d+)', apps, re.MULTILINE)
    if not pids:
        raise SystemExit(f"FAIL: {APP} is not running")
    pid = os.environ.get("GUIRO_E2E_PID", pids[0])
    snapshot = client.call("snapshot", app=pid)
    keys = refs_by_label(snapshot)
    for key in KEYS:
        if key not in keys:
            raise SystemExit(f"FAIL: no button {key!r} in the snapshot")
        client.call("act", ref=keys[key], action="invoke")

    selector = f'application[pid="{pid}"] >> {DISPLAY}'
    deadline = time.monotonic() + 3
    while True:
        details = client.call("inspect", selector=selector)
        value = re.search(r"^\s+value\s+(.*)$", details, re.MULTILINE)
        # A static text (macOS Calculator's display) says its text as the
        # name, on the first line, and has no value of its own.
        shown = value.group(1) if value else details.split("\n", 1)[0]
        if EXPECT in shown:
            break
        if time.monotonic() > deadline:
            raise SystemExit(f"FAIL: the display does not show {EXPECT}")
        time.sleep(0.25)

    # Not started by this server: `close` must leave it alone.
    client.call("close", refused=True, pid=int(pid))
    client.call("inspect", selector=selector)
    if LAUNCH:
        command, *args = json.loads(LAUNCH)
        answer = client.call("launch", command=command, args=args)
        started = int(re.search(r"\(pid (\d+)\)", answer).group(1))
        client.call("close", pid=started)
        left = client.call("list_apps")
        if re.search(rf"\bpid {started}\b", left):
            raise SystemExit(f"FAIL: pid {started} is still listed after close")
        client.call("close", refused=True, pid=started)
    client.close()
    print(f"PASS: {' '.join(KEYS)} -> {EXPECT}")


if __name__ == "__main__":
    sys.exit(main())
