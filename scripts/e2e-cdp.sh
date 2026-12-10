#!/usr/bin/env bash
# Acceptance for batch 10: the CDP rung on an Electron application.
#
#   HANGUI=target/debug/hangui ELECTRON=~/apps/electron/electron scripts/e2e-cdp.sh
#
# Starts tests/apps/electron-sample with `hangui launch --cdp`, reads its
# map and drives every action the page offers: set_value, invoke, toggle,
# expand, select, focus, a menu that opens on mousedown, `type --into`, a
# disabled button (exit 9). The application is closed at the end.
# With VSCODE=<path to the code binary> it also opens VS Code's panel and
# File menu (batch 10 "Готово").
set -uo pipefail

HANGUI="${HANGUI:-hangui}"
ELECTRON="${ELECTRON:-electron}"
VSCODE="${VSCODE:-}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
failed=0
pids=()

step() { printf '\n== %s\n' "$*"; }
say() { printf '   %s\n' "$*"; }
fail() {
    say "FAILED: $*"
    failed=1
}
h() {
    say "\$ hangui $*"
    "$HANGUI" "$@"
}
# expect <text> <hangui args…>: the command succeeds and prints <text>.
expect() {
    local want="$1"
    shift
    local out
    out="$(h "$@" 2>&1)"
    printf '%s\n' "$out" | sed 's/^/   /'
    if ! printf '%s' "$out" | grep -qF -- "$want"; then
        fail "expected \"$want\""
    fi
}
cleanup() {
    for pid in "${pids[@]}"; do
        kill "$pid" 2>/dev/null
    done
}
trap cleanup EXIT

step "launch the Electron sample with a DevTools port"
out="$(h launch --cdp --format json -- "$ELECTRON" "$HERE/tests/apps/electron-sample")" || {
    echo "$out"
    echo "launch failed"
    exit 1
}
pid="$(printf '%s' "$out" | grep -o '"pid": *[0-9]*' | head -1 | grep -o '[0-9]*$')"
pids+=("$pid")
A="application[pid=\"$pid\"]"
expect '"source": "cdp"' find "$A" --format json

step "the map: menu bar, tabs, form"
expect 'menu_item "File" #menu-file' tree "$A"
expect 'tab "Lists" #tab-lists' tree "$A"
expect 'edit "Name" #name' tree "$A"

step "set_value + invoke"
expect 'via semantic' do set_value "$A >> edit[name=\"Name\"]" --value Tester
expect 'via semantic' do invoke "$A >> button[name=\"Greet\"]"
expect 'Hello, Tester' wait "$A >> text[name=\"Hello, Tester\"]" --timeout 3000

step "toggle, expand, select, focus"
expect '[checkable,checked]' do toggle "$A >> check_box[name=\"Remember\"]"
expect '[expandable,expanded]' do expand "$A >> button[name=\"Advanced\"]"
expect 'via semantic' do expand "$A >> button[name=\"Advanced\"]"
expect '[selected]' do select "$A >> tab[name=\"Lists\"]"
expect '[focused]' do focus "$A >> button[name=\"Greet\"]"

step "a menu that opens on mousedown"
expect 'via semantic' do invoke "$A >> menu_item[name=\"File\"]"
expect 'menu_item "New"' wait "$A >> menu >> menu_item[name=\"New\"]" --timeout 3000
expect 'via semantic' do invoke "$A >> menu_item[name=\"New\"]"
expect 'New document' wait "$A >> text[name=\"New document\"]" --timeout 3000

step "input into an element goes through the page"
expect 'via in_process' type " 2" --into "$A >> edit[name=\"Name\"]"
expect '"value": "Tester 2"' find "$A >> edit[name=\"Name\"]" --format json

step "a disabled button is not pressed"
h do invoke "$A >> button[name=\"Disabled\"]"
code=$?
[ "$code" = 9 ] || fail "disabled: exit $code, expected 9"

step "doctor knows the endpoint"
expect "listens for DevTools" doctor electron

if [ -n "$VSCODE" ]; then
    step "VS Code: menus and tabs in the map, invoke opens the panel"
    profile="$(mktemp -d -t hangui-vscode.XXXXXX)"
    out="$(h launch --cdp --timeout 30000 --format json -- "$VSCODE" \
        "--user-data-dir=$profile" --disable-workspace-trust "$HERE")" || fail "launch VS Code"
    vpid="$(printf '%s' "$out" | grep -o '"pid": *[0-9]*' | head -1 | grep -o '[0-9]*$')"
    pids+=("$vpid")
    V="application[pid=\"$vpid\"]"
    expect 'menu_item "File"' wait "$V >> menu_bar >> menu_item[name=\"File\"]" --timeout 30000
    expect 'tab "Explorer' tree "$V" --depth 4
    # The workbench rebuilds its parts while it starts: an element found
    # then may be gone a moment later (`stale`).
    sleep 3
    expect 'via semantic' do invoke "$V >> toggle_button[name^=\"Toggle Panel\"]"
    # Right after its start the workbench ignores a toggle (measured in
    # batch 10): the click arrives, the panel stays closed. Toggle again.
    for _ in 1 2; do
        h wait "$V >> tab[name^=\"Problems\"]" --timeout 3000 >/dev/null 2>&1 && break
        h do invoke "$V >> toggle_button[name^=\"Toggle Panel\"]" >/dev/null
    done
    expect 'tab "Problems' wait "$V >> tab[name^=\"Problems\"]" --timeout 5000
    expect 'via semantic' do invoke "$V >> menu_item[name=\"File\"]"
    expect 'menu_item "New Text File' wait "$V >> menu >> menu_item[name^=\"New Text File\"]" --timeout 5000
    expect 'via semantic' do invoke "$V >> menu_item[name=\"File\"]"
fi

echo
if [ "$failed" = 0 ]; then
    echo "PASS"
else
    echo "FAIL"
    exit 1
fi
