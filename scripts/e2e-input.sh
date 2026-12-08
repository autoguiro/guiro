#!/usr/bin/env bash
# Acceptance for batch 06: OS input (`click`, `type`, `key`, the `via: input`
# fallback) and `screenshot`, against a real application.
#
# The defaults address gnome-calculator on the Ubuntu VM (Wayland session:
# input goes through the RemoteDesktop portal, the first run shows its
# dialog, the second must not). Under WSLg the GTK3 gallery stands in:
#
#   GDK_BACKEND=x11 python3 tests/apps/gtk3-sample.py &
#   HANGUI=target/debug/hangui \
#   HANGUI_E2E_APP_NAME=hangui-sample \
#   HANGUI_E2E_DISPLAY='*[name="display"]' \
#   HANGUI_E2E_SECOND=5 \n#   HANGUI_E2E_LABEL='application[name="hangui-sample"] >> status_bar' \
#   scripts/e2e-input.sh
#
# Steps whose element is not there are reported as skipped, not as failures.
set -uo pipefail
HANGUI="${HANGUI:-hangui}"
NAME="${HANGUI_E2E_APP_NAME:-gnome-calculator}"
APP="application[name=\"$NAME\"]"
DISPLAY_SEL="${HANGUI_E2E_DISPLAY:-$APP >> edit}"
SEVEN="${HANGUI_E2E_SEVEN:-$APP >> button[name=\"7\"]}"
SECOND="${HANGUI_E2E_SECOND:-8}"
EIGHT="$APP >> button[name=\"$SECOND\"]"
# An element with bounds and no semantic action, for the `via: input` fallback.
LABEL="${HANGUI_E2E_LABEL:-}"
TEXT="${HANGUI_E2E_TEXT:-Hello, мир 123}"
OUT="${HANGUI_E2E_OUT:-${TMPDIR:-/tmp}/hangui-e2e-input}"
mkdir -p "$OUT"
failed=0

step() { printf '\n== %s\n' "$*"; }
say() { printf '   %s\n' "$*"; }
run() {
    say "\$ hangui $*"
    if ! "$HANGUI" "$@"; then
        say "FAILED"
        failed=1
    fi
}
value() {
    "$HANGUI" inspect "$DISPLAY_SEL" --format json 2>/dev/null |
        python3 -c 'import json,sys; print(json.load(sys.stdin).get("value",""))'
}
center() {
    "$HANGUI" inspect "$1" --format json |
        python3 -c 'import json,sys; b=json.load(sys.stdin)["bounds"]; print(f"{b["x"]+b["w"]//2},{b["y"]+b["h"]//2}")'
}
expect_value() {
    local want="$1" got
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        got="$(value)"
        [ "$got" = "$want" ] && { say "display = $got"; return; }
        sleep 0.2
    done
    say "FAILED: display = ${got@Q}, expected ${want@Q}"
    failed=1
}
png_ok() {
    python3 - "$1" <<'EOF'
import struct, sys, zlib
data = open(sys.argv[1], "rb").read()
assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
w, h = struct.unpack(">II", data[16:24])
print(f"   {sys.argv[1]}: {w}x{h}, {len(data)} bytes")
EOF
}

step "doctor: session, input path, token, capture"
"$HANGUI" doctor | grep -E "session_type|input|portal_token|capture" | sed 's/^/   /'

step "the application is on the accessibility bus"
if ! "$HANGUI" wait "$APP" --timeout 10000 >/dev/null; then
    echo "$APP never appeared on the accessibility bus"
    exit 1
fi

step "screenshot of the application window and of one element"
run screenshot --app "$NAME" -o "$OUT/app.png" && png_ok "$OUT/app.png"
run screenshot "$SEVEN" -o "$OUT/seven.png" && png_ok "$OUT/seven.png"

step "click on \"7\" by selector, on \"$SECOND\" by its screen coordinates"
run do set_value "$DISPLAY_SEL" --value ""
run click "$SEVEN"
expect_value "7"
at="$(center "$EIGHT")"
run click --at "$at"
expect_value "7$SECOND"

step "key ctrl+a, then type ${TEXT@Q} into the display"
run type "$TEXT" --into "$DISPLAY_SEL"
# `type --into` gives the focus first; the old text is replaced only if
# the toolkit selects it on focus, so select it explicitly and type again.
run key ctrl+a
run type "$TEXT"
expect_value "$TEXT"

step "the via: input fallback, and --no-fallback refusing it"
if [ -n "$LABEL" ] && "$HANGUI" find "$LABEL" >/dev/null 2>&1; then
    say "\$ hangui do invoke $LABEL --no-fallback  (expect exit 5)"
    "$HANGUI" do invoke "$LABEL" --no-fallback
    code=$?
    if [ "$code" -ne 5 ]; then say "FAILED: exit $code"; failed=1; fi
    run do invoke "$LABEL"
else
    say "skipped: no element without a semantic action (HANGUI_E2E_LABEL)"
fi

if [ "$failed" -ne 0 ]; then
    printf '\nFAIL\n'
    exit 1
fi
printf '\nPASS\n'
