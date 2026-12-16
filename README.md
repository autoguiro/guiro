# guiro

guiro reads and drives the user interface of any desktop application — Linux,
Windows and macOS — from one small binary. It builds a map of the window
(buttons, fields, lists, with names and states), finds elements by
[selector](docs/selectors.md) and acts on them, choosing for each application
the best source it has:

- **a11y** — the accessibility API of the OS (AT-SPI, UI Automation, AX);
- **probe** — a library inside a Qt application that serves its own object
  tree, for applications whose accessibility is missing or poor;
- **cdp** — the DevTools protocol of Electron and Chromium applications;
- **vision** — the pixels: text read by OCR and boxes found by colour, for
  anything else.

The same map is available from the command line, to AI agents over
[MCP](docs/mcp.md), and to tests through a local HTTP API and SDKs for
Python, Go, TypeScript and .NET.

## Install

Download the installer for your OS from the
[latest release](https://github.com/autoguiro/guiro/releases/latest) (from 0.3.0
on):

| OS | Installer | How |
|---|---|---|
| Debian, Ubuntu | `guiro-<version>-linux-x86_64.deb` / `-linux-arm64.deb` | `sudo apt install ./guiro-*.deb` |
| Fedora, RHEL | `guiro-<version>-linux-x86_64.rpm` / `-linux-arm64.rpm` | `sudo dnf install ./guiro-*.rpm` |
| Windows | `guiro-<version>-windows-x86_64-setup.exe` / `-windows-arm64-setup.exe` | run it; no administrator rights needed |
| macOS | `guiro-<version>-macos-arm64.dmg` / `-macos-x86_64.dmg` | open it, then the `.pkg` inside |

The installers are not signed with a certificate. Windows SmartScreen asks:
"More info", then "Run anyway". macOS refuses the first time: allow it in System
Settings → Privacy & Security. [SECURITY.md](SECURITY.md) says how to check
that a file comes from this repository.

There is nothing else to install: the Qt probes are inside the binary, and the
OCR models and the video codec are downloaded on first use (or ahead of time
with `guiro fetch ocr` and `guiro fetch video`). `GUIRO_DOWNLOAD=0` forbids
every download.

### The config and the access token

The installer creates a config for you with a random access token. Clients of
the HTTP API (`guiro serve`) present it:

```sh
guiro config path        # where the config is
guiro token              # the token
guiro token --rotate     # a new one; the old one stops working at once
guiro serve &
curl -H "Authorization: Bearer $(guiro token)" http://127.0.0.1:7357/v1/apps
```

The config also sets the port, the address and `read_only`. Another user of the
same computer, or an installation without the installer, gets a config with
`guiro config init`. The SDKs need none of this: they start a server of their
own. The token gives full control of your desktop, see
[SECURITY.md](SECURITY.md).

### Without an installer

Put one file on your `PATH`, then run `guiro config init` if you need the HTTP
API:

| OS | File |
|---|---|
| Linux x86_64 / arm64 (glibc 2.17+) | `guiro-<version>-linux-x86_64.tar.gz` / `-linux-arm64.tar.gz` |
| Windows x86_64 / arm64 | `guiro-<version>-windows-x86_64.zip` / `-windows-arm64.zip` |
| macOS Apple silicon / Intel | `guiro-<version>-macos-arm64.tar.gz` / `-macos-x86_64.tar.gz` |

```sh
tar -xzf guiro-*-linux-x86_64.tar.gz
sudo install guiro-*-linux-x86_64/guiro /usr/local/bin/   # or anywhere on PATH
```

`SHA256SUMS` in the release lists the sum of every file.

## Check the environment

```sh
guiro doctor
```

`doctor` says what works on this machine and how to fix what does not: the
accessibility bus on Linux, the Accessibility and Screen Recording
permissions on macOS, probe builds, OCR models. `guiro doctor <app>` says
which sources one application has.

## Six examples

```sh
# 1. What is running, and the map of one application.
guiro apps
guiro tree 'application[name="gnome-calculator"]' --depth 4

# 2. Find elements: every match, with its path.
guiro find 'application[name="gnome-calculator"] >> button[name~="7"]'

# 3. Act on exactly one element (several matches are an error that lists them).
guiro do invoke 'application[name="gnome-calculator"] >> button[name="7"]'
guiro do set_value '*[id="nameEdit"]' --value "Alice"

# 4. Start a Qt application with the probe, then read its own object tree.
guiro launch -- /opt/kaspersky/kesl-gui/bin/kesl-gui
guiro tree 'application[name="kesl-gui"]' --source probe

# 5. Wait for a state, type and press keys, take a picture.
guiro wait 'dialog[name="Scan complete"]' --timeout 60000
guiro type "17*23" && guiro key enter
guiro screenshot --app gnome-calculator -o calc.png

# 6. Record a window to MP4, with guiro's clicks and keys drawn in.
guiro record --app gnome-calculator -o calc.mp4 --duration 10
```

The reading commands (`apps`, `tree`, `find`, `inspect`, `doctor`, `version`)
take `--format json`; actions print one result line. Exit codes, error codes
and the JSON shapes are fixed by the [contracts](docs/plan/contracts.md)
(§5, §6).

## Documentation

- [Writing a GUI test](docs/testing.md) — explore with MCP, then a test in
  Python, Go, TypeScript or C# that runs without the AI, with a video of every
  failed test.
- [Selectors](docs/selectors.md) — how to name an element.
- [MCP server](docs/mcp.md) — guiro for Claude Code and other MCP clients.
- [Linux support matrix](docs/linux-matrix.md) — which desktop shells and
  applications were checked, with the source, reading, actions and input.
- [Security](SECURITY.md) — the access token, whom guiro keeps out and whom it
  does not, how to report a hole.
- [Releasing](docs/releasing.md) — how guiro and its SDKs are published.
- [Development plan](docs/plan/README.md) and its
  [contracts](docs/plan/contracts.md).

## SDKs

| Language | Package | Repository |
|---|---|---|
| Python | `pip install guiro` | [autoguiro/guiro-py](https://github.com/autoguiro/guiro-py) |
| Go | `go get github.com/autoguiro/guiro-go` | [autoguiro/guiro-go](https://github.com/autoguiro/guiro-go) |
| TypeScript | `npm i -D @autoguiro/guiro` | [autoguiro/guiro-ts](https://github.com/autoguiro/guiro-ts) |
| .NET | `dotnet add package Guiro` | [autoguiro/guiro-dotnet](https://github.com/autoguiro/guiro-dotnet) |

Each SDK downloads the guiro binary of its own version, checks its sha256
and starts `guiro serve` for the tests. [`llms.txt`](llms.txt) points an AI
agent at all of this.

## Third-party software

**OpenH264 Video Codec provided by Cisco Systems, Inc.** Recording uses Cisco's
OpenH264 library. guiro neither contains nor redistributes it: the first
recording (or `guiro fetch video`) downloads Cisco's own binary from
`ciscobinary.openh264.org`, checks its sha256 and keeps it in the guiro cache.
It is licensed by Cisco under the
[OpenH264 binary license](THIRD-PARTY.txt). Its H.264 patent licence covers
that binary only, and not every commercial use of the videos: read it before you
sell or broadcast them. To go without it, do not record;
`GUIRO_DOWNLOAD=0` forbids the download, and deleting `codecs/` in the guiro
cache removes it.
