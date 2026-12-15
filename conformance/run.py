#!/usr/bin/env python3
"""Reference runner of the guiro conformance suite (README.md in this folder).

Standard library only. Usage:

    python3 run.py --bin /path/to/guiro        # or GUIRO_BIN=/path/to/guiro

Exit 0 when every case and process check passes.
"""

import argparse
import http.client
import json
import os
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def matches(expected, actual, path="$"):
    """The subset rule of README.md; returns a list of mismatches."""
    if expected == "$any":
        return []
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            return [f"{path}: expected an object, got {json.dumps(actual)}"]
        problems = []
        for key, want in expected.items():
            if want == "$absent":
                if key in actual:
                    problems.append(f"{path}.{key}: expected absent, got {json.dumps(actual[key])}")
                continue
            if key not in actual:
                problems.append(f"{path}.{key}: missing")
                continue
            problems += matches(want, actual[key], f"{path}.{key}")
        return problems
    if isinstance(expected, list):
        if not isinstance(actual, list) or len(actual) != len(expected):
            return [f"{path}: expected {len(expected)} items, got {json.dumps(actual)}"]
        problems = []
        for index, (want, got) in enumerate(zip(expected, actual)):
            problems += matches(want, got, f"{path}[{index}]")
        return problems
    if isinstance(expected, bool) or isinstance(actual, bool):
        ok = expected is actual
    elif isinstance(expected, (int, float)) and isinstance(actual, (int, float)):
        ok = expected == actual
    else:
        ok = expected == actual
    return [] if ok else [f"{path}: expected {json.dumps(expected)}, got {json.dumps(actual)}"]


# guiro without the config and the token of whoever runs the suite.
ENV = {name: value for name, value in os.environ.items() if name != "GUIRO_TOKEN"}
ENV["GUIRO_CONFIG_DIR"] = os.path.join(tempfile.gettempdir(), "guiro-no-config")


def substitute(value, port, fixture):
    return value.replace("{port}", str(port)).replace("{fixture}", fixture)


class Server:
    def __init__(self, binary, fixture):
        self.log = tempfile.NamedTemporaryFile(prefix="guiro-serve-", suffix=".log", delete=False)
        self.process = subprocess.Popen(
            [binary, "serve", "--port", "0", "--fixture", fixture],
            stdout=subprocess.PIPE,
            stderr=self.log,
            stdin=subprocess.DEVNULL,
            env=ENV,
        )
        line = {}

        def read():
            line["text"] = self.process.stdout.readline().decode("utf-8")

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        reader.join(10)
        if not line.get("text"):
            self.process.kill()
            raise SystemExit(f"no readiness line in 10 s; server log: {self.log.name}")
        ready = json.loads(line["text"])
        if ready.get("event") != "listening":
            raise SystemExit(f"unexpected first line: {line['text']!r}")
        self.port = ready["port"]
        self.state_file = ready["state_file"]
        with open(self.state_file, encoding="utf-8") as state:
            self.token = json.load(state)["token"]

    def send(self, request):
        method = request["method"]
        path = request["path"]
        headers = {"Host": f"127.0.0.1:{self.port}"}
        if request.get("auth", True):
            headers["Authorization"] = "Bearer " + request.get("token", self.token)
        for key, value in request.get("headers", {}).items():
            headers[key] = substitute(value, self.port, "")
        body = None
        if "raw_body" in request:
            body = request["raw_body"].encode("utf-8")
        elif "body" in request:
            body = json.dumps(request["body"]).encode("utf-8")
        if body is not None:
            headers["Content-Type"] = "application/json"
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        connection.putrequest(method, path, skip_host=True, skip_accept_encoding=True)
        for key, value in headers.items():
            connection.putheader(key, value)
        if body is not None:
            connection.putheader("Content-Length", str(len(body)))
        connection.endheaders(body)
        response = connection.getresponse()
        data = response.read()
        content_type = response.getheader("Content-Type", "")
        headers = {key.lower(): value for key, value in response.getheaders()}
        connection.close()
        return response.status, content_type, data, headers

    def stop(self):
        status, _, _, _ = self.send({"method": "POST", "path": "/v1/shutdown"})
        try:
            code = self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            return [f"the server did not exit within 10 s of shutdown (answered {status})"]
        problems = []
        if code != 0:
            problems.append(f"the server exited {code} after shutdown")
        if os.path.exists(self.state_file):
            problems.append(f"the state file {self.state_file} is still there")
        return problems


def check_step(server, step):
    status, content_type, data, headers = server.send(step["request"])
    expect = step["expect"]
    problems = []
    if status != expect["status"]:
        problems.append(f"status: expected {expect['status']}, got {status}: {data[:300]!r}")
    if "content_type" in expect and not content_type.startswith(expect["content_type"]):
        problems.append(f"content type: expected {expect['content_type']}, got {content_type}")
    if "json" in expect:
        try:
            actual = json.loads(data)
        except ValueError:
            return problems + [f"body is not JSON: {data[:300]!r}"]
        problems += matches(expect["json"], actual)
    if "png" in expect:
        if data[:8] != b"\x89PNG\r\n\x1a\n":
            return problems + ["body is not a PNG"]
        width = int.from_bytes(data[16:20], "big")
        height = int.from_bytes(data[20:24], "big")
        problems += matches(expect["png"], {"width": width, "height": height}, "png")
    if "prefix_hex" in expect:
        want = expect["prefix_hex"]
        pairs = [want[i : i + 2] for i in range(0, len(want), 2)]
        fits = len(data) >= len(pairs) and all(
            pair == "??" or int(pair, 16) == byte for pair, byte in zip(pairs, data)
        )
        if not fits:
            problems.append(f"body does not start with {want}")
    for name, want in expect.get("headers", {}).items():
        got = headers.get(name.lower())
        if got is None:
            fits = False
        elif want == "$any":
            fits = True
        elif isinstance(want, dict):
            try:
                fits = float(got) >= want.get("min", float("-inf"))
            except ValueError:
                fits = False
        else:
            fits = got == want
        if not fits:
            problems.append(f"header {name}: expected {json.dumps(want)}, got {got!r}")
    return problems


def has(binary, need):
    """`needs` of a case: the codec is there when it may be downloaded or
    `guiro doctor` finds it in the cache."""
    if need != "video_encoder":
        return False
    if os.environ.get("GUIRO_DOWNLOAD") not in ("0", "false"):
        return True
    done = subprocess.run(
        [binary, "doctor", "--format", "json"], capture_output=True, timeout=30, stdin=subprocess.DEVNULL
    )
    try:
        checks = json.loads(done.stdout)["checks"]
    except (ValueError, KeyError):
        return False
    return any(check.get("name") == need and check.get("status") == "ok" for check in checks)


def check_process(binary, check, port, fixture):
    args = [substitute(arg, port, fixture) for arg in check["args"]]
    try:
        done = subprocess.run(
            [binary] + args, capture_output=True, timeout=10, stdin=subprocess.DEVNULL, env=ENV
        )
    except subprocess.TimeoutExpired:
        return ["did not exit within 10 s"]
    expect = check["expect"]
    problems = []
    if done.returncode != expect["exit"]:
        problems.append(f"exit: expected {expect['exit']}, got {done.returncode}")
    if "stderr_json" in expect:
        lines = [line for line in done.stderr.decode("utf-8", "replace").splitlines() if line.strip()]
        try:
            actual = json.loads(lines[-1])
        except (IndexError, ValueError):
            return problems + [f"the last stderr line is not JSON: {done.stderr[-300:]!r}"]
        problems += matches(expect["stderr_json"], actual)
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bin", default=os.environ.get("GUIRO_BIN"), help="the guiro binary")
    parser.add_argument("--cases", default=os.path.join(HERE, "cases.json"))
    options = parser.parse_args()
    if not options.bin:
        raise SystemExit("pass --bin or set GUIRO_BIN")
    if os.path.exists(options.bin):
        options.bin = os.path.abspath(options.bin)
    with open(options.cases, encoding="utf-8") as file:
        suite = json.load(file)
    fixture = os.path.join(os.path.dirname(os.path.abspath(options.cases)), suite["fixture"])

    server = Server(options.bin, fixture)
    failed = 0
    total = 0
    started = time.monotonic()
    try:
        _, _, health, _ = server.send({"method": "GET", "path": "/v1/health", "auth": False})
        protocol = json.loads(health)["protocol"]
        if protocol != suite["protocol"]:
            raise SystemExit(f"server protocol {protocol}, suite protocol {suite['protocol']}")
        for case in suite["cases"]:
            missing = [need for need in case.get("needs", []) if not has(options.bin, need)]
            if missing:
                print(f"SKIP  {case['name']} (needs {', '.join(missing)})")
                continue
            total += 1
            status, _, data, _ = server.send({"method": "POST", "path": "/v1/fixture/reset"})
            problems = [] if status == 200 else [f"reset answered {status}: {data!r}"]
            for index, step in enumerate(case["steps"]):
                if problems:
                    break
                problems = [f"step {index + 1}: {p}" for p in check_step(server, step)]
            report(case["name"], problems)
            failed += bool(problems)
        for check in suite.get("processes", []):
            total += 1
            problems = check_process(options.bin, check, server.port, fixture)
            report(check["name"], problems)
            failed += bool(problems)
    finally:
        total += 1
        problems = server.stop()
        report("shutdown stops the server and removes the state file", problems)
        failed += bool(problems)
    print(f"{total - failed}/{total} passed in {time.monotonic() - started:.1f} s")
    return 1 if failed else 0


def report(name, problems):
    print(("PASS  " if not problems else "FAIL  ") + name)
    for problem in problems:
        print("      " + problem)


if __name__ == "__main__":
    sys.exit(main())
