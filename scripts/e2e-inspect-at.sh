#!/usr/bin/env bash
# Acceptance: `inspect --at` on the web page of an Electron application.
#
#   GUIRO=target/debug/guiro ELECTRON=~/apps/electron/electron scripts/e2e-inspect-at.sh
#
# Starts tests/apps/electron-sample (`launch --cdp`, renderer accessibility
# on), takes the centre of its "Greet" button from the a11y bounds and asks
# `inspect --at` for that point without `--source`, with `--source a11y` and
# with `--source cdp`, twice each (Chromium answers a first hit-test roughly
# and a later one exactly). Every answer must be `button "Greet"`: Chromium's
# own answer is an empty pane laid over the page, or the text inside the
# button, which its tree leaves out (platform-notes, "hit-test Chromium").
# Run it at every scale of the session (`gdctl set … --scale 2` on GNOME
# Wayland). The window of the sample must not be covered by another one.
set -uo pipefail

GUIRO="${GUIRO:-guiro}"
ELECTRON="${ELECTRON:-electron}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
failed=0
pid=

say() { printf '   %s\n' "$*"; }
fail() {
    say "FAILED: $*"
    failed=1
}
cleanup() { [ -n "$pid" ] && kill "$pid" 2>/dev/null; }
trap cleanup EXIT

printf '== launch the Electron sample\n'
out="$(ACCESSIBILITY_ENABLED=1 "$GUIRO" launch --cdp --format json -- "$ELECTRON" \
    --no-sandbox --ozone-platform=x11 --force-renderer-accessibility \
    "$HERE/tests/apps/electron-sample" 2>&1)" || {
    echo "$out"
    echo "launch failed"
    exit 1
}
pid="$(printf '%s' "$out" | grep -o '"pid": *[0-9]*' | head -1 | grep -o '[0-9]*$')"
selector="application[pid=\"$pid\"] >> button[name=\"Greet\"]"

printf '\n== the centre of "Greet"\n'
bounds=
for _ in $(seq 1 40); do
    bounds="$("$GUIRO" inspect --source a11y "$selector" 2>/dev/null | sed -n 's/^ *bounds *//p')" && [ -n "$bounds" ] && break
    sleep 0.5
done
if [ -z "$bounds" ]; then
    echo "   no a11y bounds for $selector: renderer accessibility is off, or the session has no screen coordinates"
    exit 1
fi
x="$(printf '%s' "$bounds" | sed 's/.*x=\([-0-9]*\).*/\1/')"
y="$(printf '%s' "$bounds" | sed 's/.*y=\([-0-9]*\).*/\1/')"
w="$(printf '%s' "$bounds" | sed 's/.*w=\([0-9]*\).*/\1/')"
h="$(printf '%s' "$bounds" | sed 's/.*h=\([0-9]*\).*/\1/')"
at="$((x + w / 2)),$((y + h / 2))"
say "bounds $bounds, point $at"

printf '\n== inspect --at %s\n' "$at"
for source in "" "" "--source a11y" "--source a11y" "--source cdp" "--source cdp"; do
    # shellcheck disable=SC2086
    answer="$("$GUIRO" inspect --at "$at" $source 2>&1 | head -1)"
    say "inspect --at $at $source -> $answer"
    case "$answer" in
    'button "Greet"'*) ;;
    *) fail "expected button \"Greet\", got: $answer" ;;
    esac
done

if [ "$failed" -eq 0 ]; then
    printf '\nPASS\n'
else
    printf '\nFAIL\n'
    exit 1
fi
