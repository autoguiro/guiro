#!/usr/bin/env bash
# Acceptance for batch 25: `guiro record` keeps 10 fps for a minute, draws
# every click where it was made (within 4 px) and never shows a password.
#
#   scripts/e2e-record.sh [calculator|kesl|xephyr]...      (all by default)
#
#   calculator  gnome-calculator under XWayland on a Wayland session,
#               `record --screen` (the portal's stream), clicks 7 + 5 =.
#   kesl        kesl-gui with the Qt probe (GUIRO_PROBE_DIR),
#               `record --app kesl-gui`, clicks Scan, Update and View.
#   xephyr      an X11 session in a nested Xephyr: tests/apps/gtk3-sample.py,
#               clicks, typed text and a password, `record --app guiro-sample`.
#
# Run it inside the graphical session (or with its DISPLAY, XAUTHORITY,
# WAYLAND_DISPLAY, XDG_RUNTIME_DIR, DBUS_SESSION_BUS_ADDRESS and
# XDG_SESSION_TYPE). GUIRO=path of the binary, SECONDS_EACH=60, OUT=directory
# for the videos and the checked frames, KESL_GUI=path of kesl-gui.
set -uo pipefail

GUIRO="${GUIRO:-guiro}"
SECONDS_EACH="${SECONDS_EACH:-60}"
OUT="${OUT:-$(mktemp -d)}"
KESL_GUI="${KESL_GUI:-/opt/kaspersky/kesl/libexec/kesl-gui}"
HERE="$(cd "$(dirname "$0")" && pwd)"
failed=0
pids=()
mkdir -p "$OUT"

step() { printf '\n== %s\n' "$*"; }
say() { printf '   %s\n' "$*"; }
fail() { say "FAILED: $*"; failed=1; }
now_ms() { date +%s%3N; }

stop_started() {
    for pid in "${pids[@]:-}"; do
        [ -n "$pid" ] && kill "$pid" 2>/dev/null
    done
    pids=()
}
trap stop_started EXIT
# A compositor that keeps an fd per client (Cinnamon) stops serving during a
# long recording.
. "$HERE/compositor-fds.sh"
compositor_fds_start

# The centre of the one element SELECTOR names, in screen coordinates.
centre() {
    "$GUIRO" find "$@" --format json | python3 -c '
import json, sys
b = json.load(sys.stdin)["nodes"][0]["bounds"]
print(b["x"] + b["w"] // 2, b["y"] + b["h"] // 2)'
}

# Where the X11 window of WM_CLASS $1 starts on the screen (its largest one).
window_origin() {
    xwininfo -root -tree | grep -F "(\"$1\"" | python3 -c '
import re, sys
found = []
for line in sys.stdin:
    m = re.search(r"(\d+)x(\d+)\+-?\d+\+-?\d+\s+\+(-?\d+)\+(-?\d+)", line)
    if m:
        w, h, x, y = map(int, m.groups())
        found.append((w * h, x, y))
if found:
    print(*max(found)[1:])'
}

# start_record NAME ARGS...: records in the background and sets T0 to the
# moment the first frame was in.
start_record() {
    VIDEO="$OUT/$1.mp4"
    shift
    "$GUIRO" record "$@" -o "$VIDEO" --duration "$SECONDS_EACH" --format json \
        >"$OUT/record.json" 2>"$OUT/record.err" &
    REC=$!
    pids+=("$REC")
    until grep -q "recording " "$OUT/record.err" 2>/dev/null; do
        if ! kill -0 "$REC" 2>/dev/null; then
            cat "$OUT/record.err"
            return 1
        fi
        sleep 0.02
    done
    T0=$(now_ms)
    : >"$OUT/clicks"
}

# click SELECTOR [--source probe]: clicks and notes when and where. The Qt
# probe has no `click`, so its elements are clicked by their centre.
click() {
    local point before after target
    point=$(centre "$@") || { fail "no element $1"; return; }
    if [ "$#" -gt 1 ]; then target=(--at "${point/ /,}"); else target=("$1"); fi
    before=$(now_ms)
    "$GUIRO" click "${target[@]}" >"$OUT/click.out" 2>&1 || { fail "click $1: $(head -3 "$OUT/click.out")"; return; }
    after=$(now_ms)
    echo "$((before - T0)) $((after - T0)) $point" >>"$OUT/clicks"
}

# Sleeps until the recording is $1 seconds old.
at_second() {
    local left=$(($1 * 1000 - ($(now_ms) - T0)))
    [ "$left" -gt 0 ] && sleep "$((left / 1000)).$(printf '%03d' $((left % 1000)))"
}

# Waits for the recording, checks its rate and the marks against ORIGIN_X ORIGIN_Y.
finish() {
    wait "$REC" || { fail "record exited $?"; cat "$OUT/record.err"; return; }
    say "$(tr -d ' \n' <"$OUT/record.json")"
    say "size $(stat -c %s "$VIDEO") bytes"
    python3 -I "$HERE/e2e-record-check.py" "$GUIRO" "$VIDEO" "$OUT/record.json" \
        "$OUT/clicks" "$1" "$2" | sed 's/^/   /'
    [ "${PIPESTATUS[0]}" -eq 0 ] || failed=1
}

# Every click twice: near the start and near the end of the recording.
clicks_twice() {
    local second=3 selector
    for selector in "$@"; do
        at_second "$second"
        click "$selector"
        second=$((second + 3))
    done
    second=$((SECONDS_EACH - 3 * $# - 3))
    for selector in "$@"; do
        at_second "$second"
        click "$selector"
        second=$((second + 3))
    done
}

calculator() {
    step "gnome-calculator under XWayland, record --screen"
    GDK_BACKEND=x11 gnome-calculator >"$OUT/calculator.log" 2>&1 &
    pids+=($!)
    local app='application[name="gnome-calculator"]'
    "$GUIRO" wait "$app >> button[name=\"7\"]" --timeout 15000 >/dev/null || { fail "no calculator"; return; }
    sleep 1
    start_record calculator --screen || { fail "record did not start"; return; }
    clicks_twice "$app >> button[name=\"7\"]" "$app >> button[name=\"+\"]" \
        "$app >> button[name=\"5\"]" "$app >> button[name=\"=\"]"
    finish 0 0
}

kesl() {
    step "kesl-gui with the Qt probe, record --app kesl-gui"
    FONTCONFIG_FILE="${KESL_GUI%/libexec/*}/resource/fonts.conf" QT_QPA_PLATFORM=xcb \
        "$GUIRO" launch -- "$KESL_GUI" >"$OUT/kesl.log" 2>&1 || { fail "launch: $(cat "$OUT/kesl.log")"; return; }
    sed -n 's/^/   /;1,2p' "$OUT/kesl.log"
    local launched
    launched=$(sed -n 's/.*(pid \([0-9]*\)).*/\1/p' "$OUT/kesl.log" | head -1)
    pids+=("$launched")
    local app='application[name="kesl-gui"]'
    "$GUIRO" wait "$app >> *[name=\"View\"]" --timeout 20000 >/dev/null || { fail "no kesl-gui"; return; }
    sleep 2
    local origin
    origin=$(window_origin kesl-gui)
    [ -n "$origin" ] || { fail "no kesl-gui window"; return; }
    start_record kesl --app kesl-gui || { fail "record did not start"; return; }
    # «View» once, at the very end: it slides to another page and takes the
    # other two off the screen.
    local round
    for round in 3 $((SECONDS_EACH - 12)); do
        at_second "$round"
        click "$app >> *[name=\"Scan\"]" --source probe
        at_second $((round + 3))
        click "$app >> *[name=\"Update\"]" --source probe
    done
    at_second $((SECONDS_EACH - 6))
    click "$app >> button[name=\"View\"]" --source probe
    # shellcheck disable=SC2086
    finish $origin
}

xephyr() {
    step "an X11 session in Xephyr, gtk3-sample.py with text and a password"
    Xephyr :7 -screen 1280x800 -ac >"$OUT/xephyr.log" 2>&1 &
    pids+=($!)
    sleep 2
    local saved_display="${DISPLAY:-}" saved_wayland="${WAYLAND_DISPLAY:-}"
    local saved_type="${XDG_SESSION_TYPE:-}" saved_xauthority="${XAUTHORITY:-}"
    export DISPLAY=:7 XDG_SESSION_TYPE=x11
    unset WAYLAND_DISPLAY XAUTHORITY
    xephyr_run
    export DISPLAY="$saved_display" XDG_SESSION_TYPE="$saved_type"
    [ -n "$saved_wayland" ] && export WAYLAND_DISPLAY="$saved_wayland"
    [ -n "$saved_xauthority" ] && export XAUTHORITY="$saved_xauthority"
}

xephyr_run() {
    GDK_BACKEND=x11 python3 "$HERE/../tests/apps/gtk3-sample.py" --password >"$OUT/sample.log" 2>&1 &
    pids+=($!)
    local app='application[name="guiro-sample"]'
    "$GUIRO" wait "$app >> *[name=\"password\"]" --timeout 15000 >/dev/null || { fail "no sample"; return; }
    sleep 1
    local origin
    origin=$(window_origin guiro-sample)
    [ -n "$origin" ] || { fail "no sample window"; return; }
    start_record xephyr --app guiro-sample || { fail "record did not start"; return; }
    local second=3 key
    for key in 7 + 5 =; do
        at_second "$second"
        click "$app >> button[name=\"$key\"]"
        second=$((second + 3))
    done
    # Synthetic values: the second one must not reach the video or the marks.
    local secret="sw0rdf1sh-record" journal="$XDG_RUNTIME_DIR/guiro/marks.jsonl"
    at_second 18
    "$GUIRO" type "hello" --into "$app >> *[name=\"display\"]" >/dev/null || fail "type"
    at_second 24
    "$GUIRO" type "$secret" --into "$app >> *[name=\"password\"]" >/dev/null || fail "type password"
    # The plaque is in the frames of the next 1.5 s.
    local typed=$(($(now_ms) - T0 + 500))
    sleep 0.3
    cp "$journal" "$OUT/marks.jsonl" 2>/dev/null
    if grep -q "$secret" "$OUT/marks.jsonl"; then
        fail "the password is in the marks journal"
    elif ! grep -q '•' "$OUT/marks.jsonl"; then
        fail "the journal holds no masked text for the password"
    else
        say "password: masked in the marks journal"
    fi
    at_second $((SECONDS_EACH > 34 ? SECONDS_EACH - 6 : 28))
    click "$app >> button[name=\"C\"]"
    # shellcheck disable=SC2086
    finish $origin
    "$GUIRO" frame "$VIDEO" --at "$typed" -o "$OUT/password.png" >/dev/null 2>&1 &&
        say "look at $OUT/password.png: the field and the plaque show bullets"
}

for target in "${@:-calculator kesl xephyr}"; do
    for name in $target; do
        "$name"
        stop_started
    done
done

step "result"
compositor_fds_check || failed=1
if [ "$failed" -eq 0 ]; then
    say "PASS ($OUT)"
else
    say "FAIL ($OUT)"
fi
exit "$failed"
