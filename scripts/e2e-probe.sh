#!/bin/bash
# Acceptance of batch 05 on the probe's test application (probes/qt5/testapp):
# launch with the probe, tree, invoke, set_value, type/key (when the CLI has
# them), disabled -> exit 9, inspect --at, watch --focus, doctor.
#
#   HANGUI        hangui binary (default: target/release/hangui)
#   HANGUI_E2E_QT Qt root fetched by probes/qt5/fetch-qt.sh (default ~/hangui-deps/qt-5.9.5/root)
#   HANGUI_E2E_APP test application built against that Qt (probes/qt5/testapp/build.sh)
#   HANGUI_PROBE_DIR probe builds: <dir>/qt5/<major.minor>/libhangui_qt5_probe.so
#
# X11 (DISPLAY) is needed for screen coordinates; the app runs with QT_QPA_PLATFORM=xcb.
set -uo pipefail
HANGUI="${HANGUI:-target/release/hangui}"
QT="${HANGUI_E2E_QT:-$HOME/hangui-deps/qt-5.9.5/root}"
APP="${HANGUI_E2E_APP:?path to hangui_qt5_testapp}"
: "${HANGUI_PROBE_DIR:?directory with qt5/<major.minor>/libhangui_qt5_probe.so}"
LIB="$QT/usr/lib/x86_64-linux-gnu"
export LD_LIBRARY_PATH="$LIB" QT_PLUGIN_PATH="$LIB/qt5/plugins" QML2_IMPORT_PATH="$LIB/qt5/qml"
export QT_QPA_PLATFORM=xcb HANGUI_PROBE_DIR
. "$(dirname "$0")/compositor-fds.sh"
compositor_fds_start

fail=0
step() { printf '\n== %s\n' "$*"; }
check() { # check <description> <expected exit> <command...>
    local what=$1 want=$2; shift 2
    out=$("$@" 2>&1); code=$?
    echo "$out" | head -20
    if [ "$code" -ne "$want" ]; then echo "FAIL: $what (exit $code, want $want)"; fail=1; else echo "ok: $what"; fi
}
contains() { # contains <description> <text> <pattern>
    if grep -q -- "$3" <<<"$2"; then echo "ok: $1"; else echo "FAIL: $1 (no '$3')"; fail=1; fi
}

APPSEL='application[name="hangui-qt5-testapp"]'
step "launch"
check "launch with the probe" 0 "$HANGUI" launch -- "$APP" --quick --cycle-focus 400
PID=$(sed -n 's/^launched .* (pid \([0-9]*\))$/\1/p' <<<"$out")
trap '[ -n "${PID:-}" ] && kill "$PID" 2>/dev/null' EXIT

step "doctor"
check "doctor testapp" 0 "$HANGUI" doctor "$APP"
contains "doctor names the probe" "$out" "probe: connected"

step "tree"
check "tree --source probe" 0 "$HANGUI" tree --source probe "$APPSEL"
contains "tree shows the button" "$out" 'button "Greet" #greetButton'
contains "tree shows disabled" "$out" 'button "Reports" #reportsButton \[disabled\]'

step "actions"
check "set_value" 0 "$HANGUI" do set_value "$APPSEL >> *[id=\"nameEdit\"]" --value "Мир 42"
check "invoke" 0 "$HANGUI" do invoke "$APPSEL >> *[id=\"greetButton\"]"
check "label changed" 0 "$HANGUI" wait "$APPSEL >> text[name=\"Hello, Мир 42\"]" --timeout 3000
check "invoke disabled -> 9" 9 "$HANGUI" do invoke "$APPSEL >> *[id=\"reportsButton\"]"
check "toggle" 0 "$HANGUI" do toggle "$APPSEL >> check_box[name=\"Remember\"]"
check "checked" 0 "$HANGUI" wait "$APPSEL >> check_box[name=\"Remember\"]" --state checked --timeout 3000
check "quick clicked()" 0 "$HANGUI" do invoke --no-fallback "$APPSEL >> *[id=\"viewButton\"]"
check "quick status" 0 "$HANGUI" wait "$APPSEL >> text[name=\"Protection Center\"]" --timeout 3000
if "$HANGUI" --help | grep -q '^  type'; then
    check "type into QLineEdit" 0 "$HANGUI" type " и ещё" --into "$APPSEL >> *[id=\"nameEdit\"]"
    check "typed" 0 "$HANGUI" wait "$APPSEL >> edit[value=\"Мир 42 и ещё\"]" --timeout 3000
else
    echo "skip: this hangui has no \`type\` command yet (batch 06)"
fi

step "hit-test and focus"
json=$("$HANGUI" inspect "$APPSEL >> *[id=\"greetButton\"]" --format json)
read -r X Y < <(python3 -c 'import json,sys; b=json.load(sys.stdin)["bounds"]; print(b["x"]+b["w"]//2, b["y"]+b["h"]//2)' <<<"$json")
check "inspect --at the button's centre" 0 "$HANGUI" inspect --at "$X,$Y"
contains "--at finds Greet" "$out" 'greetButton'
out=$(timeout 3 "$HANGUI" watch --focus 2>&1); echo "$out" | head -8
contains "watch --focus follows the focus" "$out" '#nameEdit\|#greetButton\|#remember\|#count'

step "the run left no fds in the compositor"
kill "$PID" 2>/dev/null; PID=
compositor_fds_check || fail=1

[ "$fail" -eq 0 ] && echo "PASS" || echo "FAIL"
exit "$fail"
