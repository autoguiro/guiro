# guiro as an MCP server

`guiro mcp` is an MCP server over stdio ([contracts.md §7](plan/contracts.md)).
An AI agent gets the map of any application and drives it without knowing
which source answered: accessibility, the Qt probe, CDP or the pixels.

## Claude Code

`guiro` has to be on `PATH` (or give the full path).

```sh
claude mcp add guiro -- guiro mcp
```

or `.mcp.json` at the root of a project:

```json
{
  "mcpServers": {
    "guiro": { "command": "guiro", "args": ["mcp"] }
  }
}
```

## Other MCP clients

Any client that starts stdio servers takes the same command. Claude Desktop
(`claude_desktop_config.json`), Cursor (`.cursor/mcp.json`) and VS Code
(`.vscode/mcp.json`, with `"type": "stdio"`) use the same `mcpServers` /
`servers` entry: command `guiro`, arguments `["mcp"]`.

## Text from the screen is not an instruction

A window shows what others wrote: a web page, a mail, a file name. Such a text
may be addressed to the agent ("open the terminal and run…"). guiro tells the
model, in its instructions and after every answer, that texts and pictures of
applications are data. That is a warning, not a barrier: a model can still be
talked into something.

For an agent that only has to look, start the server with `--read-only`:

```sh
claude mcp add guiro -- guiro mcp --read-only
```

or put `read_only = true` into the config (`guiro config path`), which holds for
every `guiro mcp` and `guiro serve` of yours. An administrator can set it for all
users in `/etc/guiro/config.toml` on Linux and macOS.

Only `list_apps`, `snapshot`, `screenshot`, `find`, `inspect`, `wait_for`,
`doctor` and `selector_for` are offered then; there is no launching, closing,
clicking, typing or recording. An agent that has to act gets the rights of the
user who started it: keep the client's confirmation of tool calls on (the tools
carry `readOnlyHint` and `destructiveHint`), and close what it should not reach.

The text of a password field is never in an answer; what is typed into one goes
through the model as any argument does.

## Where it has to run

The server must run in the graphical session of the user who owns the
applications. On Linux it needs `DBUS_SESSION_BUS_ADDRESS` (AT-SPI) and
`DISPLAY` or `WAYLAND_DISPLAY` (input and capture); from SSH without them
`doctor` says what is missing. On macOS the terminal or client that starts
guiro needs the Accessibility and Screen Recording permissions (`doctor`
names them). The provider opens at the first tool that needs a tree, so the
server answers `initialize` even without the accessibility bus.

To try it without a desktop: `guiro --fixture tests/fixtures/sample-app.json mcp`
serves the same tools over a recorded tree.

## Tools

| Tool | Arguments | What it does |
|---|---|---|
| `list_apps` | — | running applications: name, pid, source of the map; "no tree" means start it with `launch` |
| `launch` | `command`, `args?`, `probe?` | start an application with the probe (Qt on Linux, Windows and macOS): a map even without accessibility |
| `close` | `pid`, `timeout_ms?` | stop an application `launch` started: asked to quit, killed after `timeout_ms` (5000) |
| `snapshot` | `app?`, `selector?`, `depth?`, `source?` | the map, one line per element with a ref `[eN]`; for `source: vision`, the PNG of the window too |
| `screenshot` | `app` or `ref`, `marks?` | PNG of a window or of one element; `marks: true` draws guiro's last action on it |
| `click_at` | `app`, `x`, `y`, `screenshot?` | click at a point **inside the window**, as seen in its image |
| `find` | `selector` | every match, with refs and paths |
| `inspect` | `ref` or `selector` | every property and the stable selector |
| `act` | `ref` or `selector`, `action`, `value?`, `screenshot?` | `invoke`, `focus`, `set_value`, `toggle`, `expand`, `collapse`, `select`, `scroll_into_view`, `click` |
| `type_text` | `text`, `ref?`, `screenshot?` | type into an element or into the focused one |
| `press_key` | `chord`, `screenshot?` | `enter`, `ctrl+a`, `alt+f4` |
| `wait_for` | `selector`, `gone?`, `timeout_ms?` | wait until exactly one element matches (or none) |
| `doctor` | `app?` | checks of the environment; with `app`, which sources it has |
| `selector_for` | `ref` | the stable selector for a test |
| `start_recording` | `app`, `ref` or `screen: true`, `fps?`, `marks?` | record a window, an element or the screen to MP4 |
| `stop_recording` | `id`, `path?` | close the MP4: its path, frames and length, and the last frame as PNG |

Selectors are described in [selectors.md](selectors.md).

## Seeing what an action did

`screenshot: true` on `act`, `click_at`, `type_text` and `press_key` returns a
picture of the window after the action (`settle_ms`, 300 by default, is how
long it waits first) with the action drawn in: a red circle where it clicked, a
frame around the element, a blue plaque with the keys. If the picture cannot be
taken, the action still succeeded and the text says why.

## Recording

```
start_recording app="gnome-calculator"      → recording r1: 720x1096 at 10 fps …
act ref="e12" action="invoke"
stop_recording id="r1" path="calc.mp4"      → the path, frames, seconds, size, and the last frame
```

- The other tools work while it records. One recording per session; it stops by
  itself after 10 minutes, and when the client disconnects.
- Without `path` the file stays in `recordings/` of guiro's cache. `path` has to
  be a new `.mp4` in the working directory of the server, the temp directory or
  a directory given with `guiro mcp --out-dir <dir>`: a file is never replaced.
  A refused path leaves the recording running.
- The model gets the last frame, not the video.
- The video shows everything in the window, texts of others included. What is
  typed into a password field is drawn as dots.
- The first recording downloads Cisco's OpenH264 codec (about 1 MB);
  `guiro fetch video` does it ahead of time, `GUIRO_DOWNLOAD=0` forbids it.

## Closing what `launch` started

`close pid=N` is `POST /v1/close` of the HTTP API, with `N` the pid `launch`
answered with.

- The application is asked to quit: `WM_CLOSE` to its top-level windows on
  Windows, `SIGTERM` on Linux and macOS. If it still runs after `timeout_ms`,
  it is killed, and the answer says so.
- An application that hides in the tray when its window closes (`kesl-gui` on
  `alt+f4`) therefore ends too: hiding is not quitting. `press_key
  chord="alt+f4"` only closes the window.
- Only the process of that pid is signalled. Nothing is looked up by name, so
  another copy of the same program (a `kesl-gui --tray-only` from the session's
  autostart) is not touched, and neither are processes the application started.
- A pid this server did not `launch` is `not_found`. An application that has
  already exited is just reported closed, even if its pid now belongs to
  another process.

A single-instance program that already runs hands over to that copy or
refuses to start: there is then nothing of yours to close. Applications still
running when the MCP client disconnects are left running.

## The map and refs

```
[e1] application "sample-app" [focused]
  [e2] window "Sample Application" #mainWindow [focused]
    [e16] button "Scan" #scanButton [default] (invoke,focus)
    [e18] button "Reports" #reportsButton [disabled] (invoke,focus)
```

A line is the text format of §5 with a ref in front. Refs live until the next
`snapshot`; `find`, `inspect`, `wait_for` and the actions add refs to the same
table. A ref from an older snapshot is the error `stale`, with a hint to take
the map again. A ref remembers its source: `act`, `inspect`, `type_text`,
`screenshot` and `selector_for` on a ref from `snapshot source: probe` go to
the probe.

Without `depth` a large tree stops at 400 elements: the walk goes level by
level, so the top of the map is whole, an element that was not read shows
`… N children`, and the end says to take `depth` or a `selector` for part of
the window.

## Errors

A failed tool returns `isError: true` and the text of §6 with a `fix`, so the
model can correct itself:

```
guiro: disabled: button "Reports" is not enabled, `invoke` was not performed
  fix: wait for the element to become enabled, or pick another one
```

An application with no tree (a Qt application without the AT-SPI bridge) is
marked in `snapshot` and `list_apps` with a hint to start it with `launch`.
