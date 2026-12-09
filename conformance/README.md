# hangui conformance suite

A language-neutral description of how `hangui serve` (contracts.md §10)
answers, as requests and expected responses. Every hangui SDK runs it in its
CI against the release binary of the hangui version it targets (contracts.md
§11.5). You can write a runner from this file alone; `run.py` is a reference
runner in Python (standard library only), and hangui's own Rust test
(`apps/hangui/tests/conformance.rs`) applies the same rules.

Files:

| File | What |
|---|---|
| `cases.json` | the suite |
| `fixtures/sample-app.json` | the recorded tree the server answers from |
| `run.py` | reference runner: `python3 run.py --bin /path/to/hangui` |

The release archive `hangui-conformance-<version>.tar.gz` holds exactly this
folder (`hangui-conformance-<version>/…`).

## Starting the server

1. Run `<hangui> serve --port 0 --fixture <this folder>/<cases.fixture>`
   with stdin closed. Send its stderr to a file or discard it (it logs one
   line per request; a pipe nobody reads fills up and blocks the server).
2. Read the first line of stdout (wait at most 10 s). It is JSON:
   `{"event":"listening","url":"http://127.0.0.1:PORT","port":PORT,"pid":…,"state_file":"…"}`.
3. Read `token` from the JSON file named by `state_file`.
4. `GET /v1/health` must answer `protocol` equal to `cases.protocol`;
   otherwise stop: the binary and the suite are from different versions.

## Running a case

`cases` is a list of `{ "name", "steps": [ { "request", "expect" } ] }`.
Before each case, send `POST /v1/fixture/reset` (with the token); it must
answer 200. Then run the steps in order; stop the case at the first step that
fails.

### `request`

| Field | Meaning |
|---|---|
| `method` | `GET` or `POST` |
| `path` | path and query, sent as is (`/v1/doctor?app=sample-app`) |
| `body` | JSON value: send it serialized, with `Content-Type: application/json` |
| `raw_body` | a string: send these bytes as the body instead (malformed JSON) |
| `auth` | `false`: send no `Authorization` header. Default: `Authorization: Bearer <token>` |
| `token` | send this token instead of the real one |
| `headers` | extra headers; they replace defaults of the same name (case-insensitive). `{port}` in a value is the server's port |

Always send `Host: 127.0.0.1:<port>` unless `headers` replaces it. Without a
`body`/`raw_body`, send no body (`Content-Length: 0` is fine).

### `expect`

| Field | Check |
|---|---|
| `status` | the HTTP status, exactly |
| `content_type` | the `Content-Type` starts with this |
| `json` | the body parses as JSON and matches by the rule below |
| `png` | the body starts with the PNG signature; `{"width","height"}` are read from the IHDR chunk (big-endian `u32` at bytes 16..20 and 20..24) and matched by the rule below |

### Matching rule for `json`

- An **object** matches when every key of the expected object matches the
  same key of the actual one. Extra keys in the actual object are allowed
  (a newer server may add fields).
- An **array** matches when it has the same length and each item matches
  the item at the same index.
- The string `"$any"` matches any value, but the key must be present.
- The string `"$absent"` as a value means the key must **not** be present.
- Anything else must be equal (numbers compare as numbers).

## Process checks

`processes` is a list of `{ "name", "args", "expect" }`, run while the
server from above is still up. Run `<hangui> <args…>` with `{port}` replaced
by that server's port and `{fixture}` by the absolute path of the fixture;
wait at most 10 s.

| `expect` | Check |
|---|---|
| `exit` | the exit code |
| `stderr_json` | the last non-empty line of stderr is JSON and matches by the rule above |

## Finishing

Send `POST /v1/shutdown` (with the token). The server must answer 200, exit
with code 0 within 10 s, and the state file must be gone.

## What the suite covers, and what it cannot

Every endpoint of §10.3, the security checks of §10.2 (token, `Origin`,
`Host`), auto-wait of §10.4 (`timeout` with `cause`), `fixture/reset`, and
these error codes of §6: `usage`, `forbidden`, `not_found`, `ambiguous`,
`unsupported`, `timeout`, `disabled`, `port_in_use`.

Not reachable on a fixture server, so not in the suite: `stale` (an element
that vanishes between two reads), `permission_denied` (the OS refusing),
`internal`. A runner must still map them (contracts.md §11.4).

Facts the cases pin down that a client relies on:

- `POST /v1/find` with nothing matching is `404 not_found`, not an empty
  list (as `hangui find`); a client's `count()` turns that into 0.
- `POST /v1/tree` with one root answers the node; with several roots (no
  selector and several applications) an array of nodes.
- A node cut by `depth` has `children: []` and its real `child_count`.
- `act` with input that needs no element (`key`, `type` without a selector,
  `click` with `at`) answers `{"ok":true,"action":…,"via":"input"}`
  without `target`.
- The fixture server has no screen or keyboard: `at`, `screen` and input
  without an element are `501 unsupported`; `screenshot` of an element or an
  application is a plain grey PNG of its `bounds`.
