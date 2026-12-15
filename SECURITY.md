# Security

guiro reads and drives every application of the user who runs it. Whoever
controls guiro controls that user's desktop: it can start programs, type into
them and see the screen. This page says whom guiro keeps out, whom it does
not, and how to report a hole.

## Reporting a vulnerability

Use [a private report on GitHub](https://github.com/autoguiro/guiro/security/advisories/new),
not a public issue. Say which version (`guiro version`), which OS, and what an
attacker gets. Only the latest release gets fixes.

## The access token of `guiro serve`

- Every request but `GET /v1/health` needs `Authorization: Bearer <token>`.
- The token is in `config.toml` of one user (`guiro config path`). On Linux and
  macOS the file has to belong to that user and be closed to everyone else
  (`0600`), or guiro does not start. On Windows it is in `%APPDATA%`, which other
  users cannot open.
- It is 192 random bits. guiro refuses a token of your own that is shorter than
  24 characters or repeats a few, and answers a wrong one after a pause.
- `guiro token` prints it, `guiro token --rotate` replaces it. A running server
  refuses the old one from the next request on.
- Each start also makes a random token of its own, written to the state file
  that only the user can read. The SDKs use it; it ends with the server.
- Do not pass a token on the command line: every user of the computer sees it.
  `GUIRO_TOKEN` is the variable for it. Applications that guiro launches do not
  inherit it.

**The token means everything.** It allows starting any program with any
arguments. Treat it like your password. `read_only = true` in the config, or
`--read-only`, leaves only the requests that look.

## Other computers

`guiro serve` listens on `127.0.0.1`. It speaks HTTP without encryption, so on
any other address it starts only with `--insecure-http`. Use an SSH tunnel
instead: `ssh -L 7357:127.0.0.1:7357 <computer>`.

## Whom guiro keeps out

| Who | How |
|---|---|
| A web page in the browser | Requests with `Origin` are refused, and so is a `Host` that is not this server (DNS rebinding). |
| Another user of the computer | Token; private directories for state files, sockets, logs, recordings and downloads; on Windows a probe's pipe has to be served by the process in its name. |
| Someone who connects without a token | Their request is refused before its body is read; headers have 10 s; 64 connections at a time. |
| An application that guiro reads | Its texts cannot send commands to the terminal. A tree without end is cut at 200 levels and 200 000 elements. The text of password fields is not reported. |
| Someone who changes a download | The codec and the OCR models are checked against sums built into the binary. |

## Whom it does not keep out

- **Programs of the same user.** They can read the config and the state file, and
  they can drive the desktop without guiro. Windows, macOS and X11 have no
  boundary there.
- **Root and administrators.**
- **Other users, while an application started with `--cdp` runs.** The DevTools
  port of Electron and Chromium has no password, and every user of the computer
  can connect to it. guiro warns at every such start.
- **Another local user who only wants to disturb.** Someone who keeps opening
  connections can slow `guiro serve` down.
- **Text that talks to an AI agent.** `guiro mcp` tells the model that texts from
  applications are data. That is a warning, not a barrier. See
  [docs/mcp.md](docs/mcp.md).

## Where the files come from

The installers and binaries are **not signed** with a Windows or Apple
certificate, so Windows SmartScreen and macOS Gatekeeper warn about them. What
proves their origin, from 0.3.0 on, is a build attestation of GitHub:

```sh
gh attestation verify guiro-<version>-windows-x86_64-setup.exe -R autoguiro/guiro
```

`SHA256SUMS` in the release lists the sum of every file.
