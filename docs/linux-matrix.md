# Linux support matrix

What guiro did with each application in each desktop shell, measured on
2026-12-10 and 2026-12-12 by [`scripts/matrix.sh`](../scripts/matrix.sh)
(batch 10). Every cell is what the command did, never what it should do.

**Stand.** Debian 13 (trixie), kernel 6.12, AT-SPI 2.56, guiro built from
this repository (debug build). Applications: mousepad 0.6.3 (GTK3),
gnome-text-editor 48.3 (GTK 4.18), kwrite 25.04.3 (Qt6, KF6), VLC 3.0.24
(Qt5), Firefox ESR 153.5.1, Electron 45.7.0 (the sample in
`tests/apps/electron-sample`), VS Code 1.150.0 (portable build).

**Sessions.** Rows marked "login" ran in a session entered through the login
screen. On 2026-12-10 that was Cinnamon 6.4.10 on Wayland only, and the other
shells ran *nested*: an X11 session started inside `Xephyr :2` with its own
session bus (`dbus-run-session`), every toolkit told to use X11
(`GDK_BACKEND=x11`, `MOZ_ENABLE_WAYLAND=0`,
`ELECTRON_OZONE_PLATFORM_HINT=x11`). A nested session is a real window
manager, panel and accessibility bus, but focus rules and notification
pop-ups differ from a login session, so its rows are marked "Xephyr". On
2026-12-12 KDE Plasma (Wayland and X11) and the X11 sessions of GNOME, XFCE,
MATE and Cinnamon were entered through the login screen.

## Columns

- **rung** — the source of the first node of `guiro tree --depth 4`:
  `a11y` (AT-SPI), `cdp` (Chrome DevTools Protocol, `guiro launch --cdp`),
  `probe` (Qt probe), `vision` (OCR).
- **read** — nodes and named nodes in that tree.
- **action** — `guiro do invoke` of a harmless button, and how it was done
  (`via semantic`: the toolkit's own action; `via in_process`: CDP input
  inside the page; `via input`: OS input).
- **input** — `guiro type "guiro 10" --into <field>`, then the field is read
  back. "text not in the field" means the input backend said `ok` but the
  text did not arrive.
- `—` — the step failed; the cause is in the notes under the table.

## Results

The login rows of KDE Plasma and of the X11 sessions were measured on
2026-12-12 (build 8f65eb7), all others on 2026-12-10.

| Shell (session) | Application | rung | read | action | input |
|-----------------|-------------|------|------|--------|-------|
| Cinnamon 6.4.10 (Wayland, login) | mousepad 0.6.3 (GTK3) | a11y | 17 nodes, 6 named | via semantic | — [1] |
| Cinnamon 6.4.10 (Wayland, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | — [2] |
| Cinnamon 6.4.10 (Wayland, login) | Electron 45.7 sample, `--cdp` | cdp | 16 nodes, 15 named | via semantic | via in_process |
| Cinnamon 6.4.10 (Wayland, login) | Electron 45.7 sample | a11y | 8 nodes, 5 named | via semantic | — [2] |
| Cinnamon 6.4.10 (Wayland, login) | VS Code 1.150.0, `--cdp` | cdp | 88 nodes, 76 named | via semantic | via in_process |
| Cinnamon 6.4.10 (Wayland, login) | Firefox ESR 153.5.1 | a11y | 45 nodes, 31 named | via semantic | — [1] |
| KDE Plasma 6.3.6 (Wayland, login) | kwrite 25.04.3 (Qt6, KF6) | a11y | 23 nodes, 13 named | via semantic | via input |
| KDE Plasma 6.3.6 (Wayland, login) | VLC 3.0.24 (Qt5) | a11y | 31 nodes, 12 named | via semantic | via input, text not in the field [7] |
| KDE Plasma 6.3.6 (Wayland, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | — [2] |
| KDE Plasma 6.3.6 (Wayland, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| KDE Plasma 6.3.6 (X11, login) | kwrite 25.04.3 (Qt6, KF6) | a11y | 23 nodes, 13 named | via semantic | via input |
| KDE Plasma 6.3.6 (X11, login) | VLC 3.0.24 (Qt5) | a11y | 31 nodes, 12 named | via semantic | via input |
| KDE Plasma 6.3.6 (X11, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input |
| KDE Plasma 6.3.6 (X11, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| GNOME 48 (X11, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input |
| GNOME 48 (X11, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| GNOME 48 (X11, Xephyr) | mousepad 0.6.3 (GTK3) | — [3] | — | — | — |
| GNOME 48 (X11, Xephyr) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| GNOME 48 (X11, Xephyr) | Electron 45.7 sample, `--cdp` | cdp | 16 nodes, 15 named | via semantic | via in_process |
| GNOME 48 (X11, Xephyr) | Electron 45.7 sample | a11y | 5 nodes, 2 named | via semantic | via input |
| GNOME 48 (X11, Xephyr) | VS Code 1.150.0, `--cdp` | cdp | 2 nodes, 2 named [4] | — [4] | — [4] |
| GNOME 48 (X11, Xephyr) | Firefox ESR 153.5.1 | a11y | 45 nodes, 31 named | via semantic | via input |
| XFCE 4.20 (X11, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input |
| XFCE 4.20 (X11, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| XFCE 4.20 (X11, Xephyr) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | — [5] |
| XFCE 4.20 (X11, Xephyr) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| XFCE 4.20 (X11, Xephyr) | Electron 45.7 sample, `--cdp` | cdp | 16 nodes, 15 named | via semantic | via in_process |
| XFCE 4.20 (X11, Xephyr) | Electron 45.7 sample | a11y | 5 nodes, 2 named | via semantic | via input |
| XFCE 4.20 (X11, Xephyr) | VS Code 1.150.0, `--cdp` | cdp | 88 nodes, 76 named | via semantic | via in_process |
| XFCE 4.20 (X11, Xephyr) | Firefox ESR 153.5.1 | a11y | 45 nodes, 31 named | via semantic | via input |
| MATE 1.26 (X11, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input |
| MATE 1.26 (X11, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| MATE 1.26 (X11, Xephyr) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | — [5] |
| MATE 1.26 (X11, Xephyr) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input, text not in the field [6] |
| MATE 1.26 (X11, Xephyr) | Electron 45.7 sample, `--cdp` | cdp | 16 nodes, 15 named | via semantic | via in_process |
| MATE 1.26 (X11, Xephyr) | Electron 45.7 sample | a11y | 5 nodes, 2 named | via semantic | via input |
| MATE 1.26 (X11, Xephyr) | VS Code 1.150.0, `--cdp` | cdp | 89 nodes, 77 named | via semantic | via in_process |
| MATE 1.26 (X11, Xephyr) | Firefox ESR 153.5.1 | a11y | 45 nodes, 31 named | via semantic | via input |
| Cinnamon 6.4.10 (X11, login) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input |
| Cinnamon 6.4.10 (X11, login) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input |
| Cinnamon 6.4.10 (X11, Xephyr) | mousepad 0.6.3 (GTK3) | a11y | 8 nodes, 2 named | via semantic | via input, text not in the field [6] |
| Cinnamon 6.4.10 (X11, Xephyr) | gnome-text-editor 48.3 (GTK4) | a11y | 5 nodes, 2 named | via semantic | via input, text not in the field [6] |
| Cinnamon 6.4.10 (X11, Xephyr) | Electron 45.7 sample, `--cdp` | cdp | 16 nodes, 15 named | via semantic | via in_process |
| Cinnamon 6.4.10 (X11, Xephyr) | Electron 45.7 sample | a11y | 5 nodes, 2 named | via semantic | via input, text not in the field [6] |
| Cinnamon 6.4.10 (X11, Xephyr) | VS Code 1.150.0, `--cdp` | cdp | 89 nodes, 77 named | via semantic | via in_process |
| Cinnamon 6.4.10 (X11, Xephyr) | Firefox ESR 153.5.1 | a11y | 45 nodes, 31 named | via semantic | via input |

The selectors, per application: mousepad — invoke `menu[name="Help"]`, type
into `edit` (on 2026-12-10, before GTK text fields got the `edit` role:
`tab:selected >> text`); gnome-text-editor — `button[name="Maximize"]`,
`edit` (then: `pane[name="New Document"] >> text`); kwrite —
`button[name="New"]`, `edit[name="Untitled"]`; VLC —
`button[description="Toggle playlist"]`, `edit`; Electron sample —
`button[name="Greet"]`, `edit[name="Name"]`; VS Code — `toggle_button[name^="Toggle Panel"]`, then
`tab[name^="Search"]` opens the view and the text goes into
`edit[name^="Search"]`; Firefox — `button[name="List all tabs"]`,
`*[id="urlbar-input"]`.

VS Code, the batch's own check: `tree` shows the menu bar items (File, Edit,
Selection, …) and the activity-bar tabs (Explorer, Search, Source Control, …);
`invoke` of "Toggle Panel" opens the panel with its Problems/Output tabs.

## GNOME 48 on Wayland (login, by hand)

`scripts/matrix.sh` was not run on this desktop, so it has no rows in the
table above. The session was entered through the login screen and checked by
hand, answering the RemoteDesktop portal's consent dialog myself:

- **2026-12-12, debug build:** `scripts/e2e-input.sh` ×3 PASS on
  `tests/apps/gtk3-sample.py` under XWayland — a click by selector and by
  coordinates, `key`, `type` — with input through the RemoteDesktop portal
  (v2, the consent token saved). Cyrillic on the `us` layout → exit 5
  `unsupported`.
- **2026-12-13, the 0.2.2 release binary:** `doctor` — every check ok.
  kwrite 25.04.3 (Qt6, KF6): `tree` 27 lines in 0.09 s, `invoke` of "New",
  `type "guiro 022" --into` → the field reads back `guiro 022`.
  gnome-calculator 48.1 (GTK4) under XWayland: `click` on 7 5 + 2 = →
  "75+2 = 77" on screen; element screenshots without the shadow.
  kesl-gui with the Qt probe: `scripts/e2e-http.sh` ×3 PASS.

Not measured here: mousepad, gnome-text-editor, VLC, Electron, VS Code and
Firefox; the node and named counts of the `read` column.

## Not checked

I closed this row without a measurement on 2026-12-12.

| Shell | Why |
|-------|-----|
| XFCE 4.20 on Wayland | the session does not stay up: labwc 0.8.3 crashed by itself about 6 s after login (SIGSEGV in `wl_event_loop_dispatch`, 2026-12-12 16:14:53), guiro was not running then |

| Application | Why |
|-------------|-----|
| kesl-gui (own Qt 5.9.5) | not a matrix row: it needs the Qt probe or vision, and is covered by the acceptance of batch 15 (`docs/plan/PROGRESS.md`) |

## Notes

1. Cinnamon on Wayland has no RemoteDesktop portal, and XTest through
   XWayland reaches X11 clients only: `type` answers `ok` for a native
   Wayland window, but nothing arrives. `doctor` says so (`input` warning).
   An X11 client in the same session takes the input
   (`GDK_BACKEND=x11 mousepad`: `type --into` wrote the text, checked by hand).
   CDP input never leaves the page, so it works in any session.
2. The field has no focus, and to give it focus guiro would click it, but a
   native Wayland window has no screen coordinates (§1): `unsupported` with
   that explanation.
3. GNOME nested with `gnome-session --builtin`: mousepad's window was there,
   but mousepad never appeared on the accessibility bus (`doctor`: "the
   toolkit publishes no AT-SPI tree"). The cause was not found; GTK4 and
   Electron did appear in the same session. Nested only: in a login session
   on X11 mousepad is on the bus.
4. The VS Code workbench was not loaded after `wait` (15 s) plus 3 s; in the
   previous run in the same session it was (88 nodes). Startup time under a
   nested GNOME, not a reading failure.
5. In the nested sessions mousepad's tab was not marked `selected`, so
   `tab:selected >> text` found nothing: the selector, not the input.
6. Nested sessions only: the window manager in Xephyr did not hand the X
   focus to the window, so XTest typed elsewhere. `type --into` asks the
   window manager to activate the window (`_NET_ACTIVE_WINDOW`) first. In
   the login sessions of 2026-12-12 the text reached the field.
7. The input backend said `ok`, but VLC's search field stayed empty. The
   cause was not found; under X11 the same input arrives.

Other findings of the run:

- **Electron and Chromium over AT-SPI** give a thin tree (5–8 nodes for the
  sample, against 16 over CDP); `--force-renderer-accessibility` does not
  change it. Use `guiro launch --cdp` for them.
- **VS Code** re-renders its title-bar buttons after every toggle; guiro
  treats the redrawn node as the same element. The `checked` state read back
  right after a toggle may still be the old one (the AX tree lags).
- **Escape through XTest** in a nested Xephyr session ended Electron 45 (the
  process exited without an error in its log); not reproduced on Wayland.
  `scripts/matrix.sh` presses Escape only with `MATRIX_ESCAPE=1`.
- **Cinnamon 6.4 on Wayland** ran out of file descriptors in the compositor
  after about 23 hours and a few hundred application starts
  (`WL: failed to accept: Too many open files`); the session restarted
  `cinnamon --replace`, and clients connected at that moment lost their
  display.
- A crash dialog after an unclean exit replaces the window: mousepad asks to
  restore the session (`MATRIX_DISMISS='button[name="No"]'`), Firefox offers
  Troubleshoot Mode (`MOZ_DISABLE_AUTO_SAFE_MODE=1`).
- **guiro 0.2.0 crashes Qt 6.8 applications** over the accessibility bus
  (SIGSEGV in libQt6Gui, `QVariant::toString`; under Plasma X11 `doctor` took
  down `ksmserver` and with it the session). Fixed in 0.2.1 (99d1f89):
  proxies read single properties.
- **The Plasma desktop** is a full-screen `plasmashell` window on the bus, and
  `inspect --at` picked it under every window. Fixed in 8f65eb7: the window
  highest on screen wins (`_NET_CLIENT_LIST_STACKING`).

## Reproducing a row

```sh
# in the graphical session, from the repository
MATRIX_DE="XFCE 4.20 (X11)" scripts/matrix.sh mousepad \
    'menu[name="Help"]' edit -- mousepad
MATRIX_LAUNCH="--cdp --timeout 30000" MATRIX_OPEN='tab[name^="Search"]' \
    scripts/matrix.sh code 'toggle_button[name^="Toggle Panel"]' \
    'edit[name^="Search"]' -- code --user-data-dir="$(mktemp -d)" \
    --password-store=basic
```

The log of every command is printed at the end (`log: …`).
