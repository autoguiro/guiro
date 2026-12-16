#!/usr/bin/env bash
# Acceptance for batches 25 (Linux) and 27 (macOS): `guiro record` keeps 10 fps
# for a minute, draws every click where it was made (within 4 px) and never
# shows a password.
#
#   scripts/e2e-record.sh [target]...      (all of the OS by default)
#
# Linux:
#   calculator  gnome-calculator under XWayland on a Wayland session,
#               `record --screen` (the portal's stream), clicks 7 + 5 =.
#   kesl        kesl-gui with the Qt probe (GUIRO_PROBE_DIR),
#               `record --app kesl-gui`, clicks Scan, Update and View.
#   xephyr      an X11 session in a nested Xephyr: tests/apps/gtk3-sample.py,
#               clicks, typed text and a password, `record --app guiro-sample`.
# macOS (over SSH the shell needs Screen Recording and Accessibility, i.e.
# `/usr/libexec/sshd-keygen-wrapper`; `guiro doctor` says):
#   textedit    TextEdit with a file of its own: `record --app TextEdit`,
#               clicks, typed text, cmd+s.
#   maccalc     Calculator, `record --app Calculator`, clicks 7 + 5 =.
#   macqt       the Qt 5 test application with the probe (QT_APP, GUIRO_PROBE_DIR),
#               `record --app` of it, clicks Greet and Remember.
#   macsample   tests/apps/macos-sample.swift (built with swiftc): clicks, typed
#               text and a password in an NSSecureTextField.
#
# Run it inside the graphical session (or with its DISPLAY, XAUTHORITY,
# WAYLAND_DISPLAY, XDG_RUNTIME_DIR, DBUS_SESSION_BUS_ADDRESS and
# XDG_SESSION_TYPE; on a Mac over SSH nothing is needed). GUIRO=path of the
# binary, SECONDS_EACH=60, OUT=directory for the videos and the checked frames,
# KESL_GUI=path of kesl-gui, QT_APP=path of the Qt 5 test application (macOS).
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
if [ "$(uname -s)" = Darwin ]; then
    # BSD date has no %N.
    now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
    file_size() { stat -f %z "$1"; }
    run_journal() {
        if [ -n "${XDG_RUNTIME_DIR:-}" ]; then
            echo "$XDG_RUNTIME_DIR/guiro/marks.jsonl"
        else
            echo "${TMPDIR:-/tmp}/guiro-$(id -u)/marks.jsonl"
        fi
    }
else
    now_ms() { date +%s%3N; }
    file_size() { stat -c %s "$1"; }
    run_journal() { echo "$XDG_RUNTIME_DIR/guiro/marks.jsonl"; }
fi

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
# The centre of the first match. On macOS a `find` takes a picture (OCR), and a
# second process asking ScreenCaptureKit while `record` runs stalled both until
# the 10 s timeout on the VM without Metal (batch 27, platform-notes): the
# centres are asked for before the recording (`prime`) and read from OUT/centres
# during it.
centre() {
    if [ "$(uname -s)" = Darwin ]; then
        local cache
        cache="$OUT/centres/$(printf '%s' "$*" | cksum | tr -d ' ')"
        if [ ! -s "$cache" ]; then
            mkdir -p "$OUT/centres"
            "$GUIRO" find "$@" --format json | python3 -c '
import json, sys
b = json.load(sys.stdin)["nodes"][0]["bounds"]
print(b["x"] + b["w"] // 2, b["y"] + b["h"] // 2)' >"$cache" 2>/dev/null || { rm -f "$cache"; return 1; }
        fi
        cat "$cache"
        return
    fi
    "$GUIRO" find "$@" --format json | python3 -c '
import json, sys
b = json.load(sys.stdin)["nodes"][0]["bounds"]
print(b["x"] + b["w"] // 2, b["y"] + b["h"] // 2)'
}
prime() {
    local selector
    for selector in "$@"; do
        centre "$selector" >/dev/null || { fail "no element $selector"; return 1; }
    done
}
# Gives the element the focus by a click at its centre, then types (macOS: no
# lookup during the recording); elsewhere `type --into`.
type_into() {
    if [ "$(uname -s)" = Darwin ]; then
        click "$1" && "$GUIRO" type "$2" >/dev/null
    else
        "$GUIRO" type "$2" --into "$1" >/dev/null
    fi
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

# click SELECTOR [--source probe]: clicks and notes when and where. Elements of
# the Qt probe, and all of them on macOS, are clicked by their centre.
click() {
    local point before after target
    point=$(centre "$@") || { fail "no element $1"; return; }
    if [ "$#" -gt 1 ] || [ "$(uname -s)" = Darwin ]; then target=(--at "${point/ /,}"); else target=("$1"); fi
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
    say "size $(file_size "$VIDEO") bytes"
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

# Text typed into "display" is there afterwards: `typed_text APP`.
typed_text() {
    local field="$1 >> *[name=\"display\"]"
    "$GUIRO" type "guiro typed" --into "$field" >/dev/null || fail "type into the display"
    sleep 0.5
    if "$GUIRO" find "$field" --format json | grep -q "guiro typed"; then
        say "typed text: in the field"
    else
        fail "the typed text is not in the field"
    fi
}

# A password set through the accessibility API (no input) succeeds, and neither the
# answer nor the tree shows it: `set_password APP SECRET`.
set_password() {
    local field="$1 >> *[name=\"password\"]"
    "$GUIRO" do set_value "$field" --value "$2" >"$OUT/set.out" 2>&1 || fail "set_value on the password field"
    "$GUIRO" tree "$1" --all --format json >"$OUT/tree.json" 2>&1 || fail "tree"
    if grep -qF "$2" "$OUT/set.out" "$OUT/tree.json"; then
        fail "guiro shows the password"
    else
        say "password: set by set_value, not in the answer or the tree"
    fi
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
    local secret="sw0rdf1sh-record" journal
    journal=$(run_journal)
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
    typed_text "$app"
    set_password "$app" "$secret"
}

# ---- macOS (batch 27) ----

# Where the window of the application APP (a selector) starts, in points from
# the top-left of the main display: the origin of a `record --app` picture.
# Where a window's picture starts on the screen: `mac_origin APP` of its first
# window, `mac_window_origin WINDOW_SELECTOR` of a given one.
mac_window_origin() {
    "$GUIRO" find "$1" --format json | python3 -c '
import json, sys
b = json.load(sys.stdin)["nodes"][0]["bounds"]
print(b["x"], b["y"])'
}
mac_origin() { mac_window_origin "$1 > window:nth(1)"; }

textedit() {
    step "TextEdit, record --app TextEdit, text typed and saved with cmd+s"
    local file="guiro-e2e-note-$$.txt"
    local note="$OUT/$file"
    printf 'guiro\n' >"$note"
    open -a TextEdit "$note"
    local app='application[name="TextEdit"]'
    # The text view is not in its tree: the window's centre is inside it.
    local text="$app >> window[name=\"$file\"]"
    "$GUIRO" wait "$text" --timeout 15000 >/dev/null || { fail "no TextEdit window of the note"; return; }
    sleep 1
    local origin
    origin=$(mac_window_origin "$text")
    [ -n "$origin" ] || { fail "no TextEdit window"; return; }
    prime "$text" || return
    start_record textedit --app TextEdit || { fail "record did not start"; return; }
    at_second 3
    click "$text"
    at_second 9
    type_into "$text" " hello from guiro" || fail "type"
    at_second 15
    "$GUIRO" key cmd+s >/dev/null || fail "cmd+s"
    at_second 21
    click "$text"
    at_second $((SECONDS_EACH - 6))
    click "$text"
    # shellcheck disable=SC2086
    finish $origin
    # TextEdit may capitalize the first letter by itself.
    if grep -qi "hello from guiro" "$note"; then
        say "typed text: in the saved file"
    else
        fail "the typed text is not in the saved file"
    fi
    "$GUIRO" key cmd+w >/dev/null 2>&1
    rm -f "$note"
}

maccalc() {
    step "Calculator, record --app Calculator"
    open -a Calculator
    local app='application[name="Calculator"]'
    "$GUIRO" wait "$app >> *[name=\"AC\"]" --timeout 15000 >/dev/null 2>&1 ||
        "$GUIRO" wait "$app >> *[name=\"C\"]" --timeout 5000 >/dev/null || { fail "no Calculator"; return; }
    # An empty display: a typed 7 would be a second node named "7".
    "$GUIRO" click "$app >> *[name=\"AC\"]" >/dev/null 2>&1 || "$GUIRO" click "$app >> *[name=\"C\"]" >/dev/null 2>&1
    sleep 1
    local origin
    origin=$(mac_origin "$app")
    [ -n "$origin" ] || { fail "no Calculator window"; return; }
    prime "$app >> *[name=\"7\"]" "$app >> *[name=\"+\"]" "$app >> *[name=\"5\"]" "$app >> *[name=\"=\"]" || return
    start_record maccalc --app Calculator || { fail "record did not start"; return; }
    clicks_twice "$app >> *[name=\"7\"]" "$app >> *[name=\"+\"]" \
        "$app >> *[name=\"5\"]" "$app >> *[name=\"=\"]"
    # shellcheck disable=SC2086
    finish $origin
}

macqt() {
    step "the Qt 5 test application with the probe, record --app"
    local qt="${QT_APP:-$HOME/guiro_qt5_testapp}"
    [ -x "$qt" ] || { fail "no Qt test application: QT_APP=$qt"; return; }
    "$GUIRO" launch -- "$qt" >"$OUT/qt.log" 2>&1 || { fail "launch: $(cat "$OUT/qt.log")"; return; }
    sed -n 's/^/   /;1,2p' "$OUT/qt.log"
    local name app
    name=$(basename "$qt")
    app="application[name=\"$name\"]"
    pids+=("$(pgrep -x "$name" | head -1)")
    "$GUIRO" wait "$app >> button[name=\"Greet\"]" --timeout 20000 >/dev/null || { fail "no Qt window"; return; }
    sleep 1
    local origin
    origin=$(mac_origin "$app")
    [ -n "$origin" ] || { fail "no Qt window"; return; }
    prime "$app >> *[name=\"Greet\"]" "$app >> *[name=\"Remember\"]" || return
    start_record macqt --app "$name" || { fail "record did not start"; return; }
    at_second 3
    click "$app >> *[name=\"Greet\"]"
    at_second 6
    click "$app >> *[name=\"Remember\"]"
    # The probe's own action (in process): a frame around Greet, no position to measure.
    at_second 12
    "$GUIRO" do invoke "application[name=\"${QT_PROBE_APP:-guiro-qt5-testapp}\"] >> button[name=\"Greet\"]" --source probe >/dev/null ||
        say "no invoke through the probe (not checked)"
    at_second 18
    click "$app >> *[name=\"Greet\"]"
    at_second $((SECONDS_EACH - 6))
    click "$app >> *[name=\"Remember\"]"
    # shellcheck disable=SC2086
    finish $origin
}

macsample() {
    step "tests/apps/macos-sample.swift with text and a password"
    # Started from an SSH shell it does not become the active application while
    # another one is: guiro then refuses to type, and this target fails
    # (platform-notes, batch 29). `textedit` covers typed text there.
    local exe="$OUT/guiro-sample-mac"
    swiftc -O "$HERE/../tests/apps/macos-sample.swift" -o "$exe" 2>"$OUT/swiftc.log" || { fail "swiftc: $(head -5 "$OUT/swiftc.log")"; return; }
    "$exe" >"$OUT/sample.log" 2>&1 &
    pids+=($!)
    local app='application[name="guiro-sample-mac"]'
    "$GUIRO" wait "$app >> *[name=\"password\"]" --timeout 15000 >/dev/null || { fail "no sample"; return; }
    sleep 1
    local origin
    origin=$(mac_origin "$app")
    [ -n "$origin" ] || { fail "no sample window"; return; }
    if "$GUIRO" find "$app >> *[name=\"password\"]" --format json | grep -q protected; then
        say "the password field is protected"
    else
        fail "the password field is not protected"
    fi
    prime "$app >> *[name=\"7\"]" "$app >> *[name=\"+\"]" "$app >> *[name=\"5\"]" "$app >> *[name=\"=\"]" \
        "$app >> *[name=\"C\"]" "$app >> *[name=\"display\"]" "$app >> *[name=\"password\"]" || return
    start_record macsample --app guiro-sample-mac || { fail "record did not start"; return; }
    local second=3 key
    for key in 7 + 5 =; do
        at_second "$second"
        click "$app >> *[name=\"$key\"]"
        second=$((second + 3))
    done
    # Synthetic values: the second one must not reach the video or the marks.
    local secret="sw0rdf1sh-record" journal
    journal=$(run_journal)
    at_second 18
    type_into "$app >> *[name=\"display\"]" "hello" || fail "type"
    at_second 24
    "$GUIRO" type "$secret" --into "$app >> *[name=\"password\"]" >/dev/null || fail "type password"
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
    click "$app >> *[name=\"C\"]"
    # shellcheck disable=SC2086
    finish $origin
    "$GUIRO" frame "$VIDEO" --at "$typed" -o "$OUT/password.png" >/dev/null 2>&1 &&
        say "look at $OUT/password.png: the field and the plaque show bullets"
    typed_text "$app"
    set_password "$app" "$secret"
}

if [ "$(uname -s)" = Darwin ]; then
    default_targets="textedit maccalc macqt macsample"
else
    default_targets="calculator kesl xephyr"
fi
for target in "${@:-$default_targets}"; do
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
