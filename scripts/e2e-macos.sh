#!/usr/bin/env bash
# Acceptance for batch 14 on macOS: actions over the AX API, CGEvent input,
# window capture (ScreenCaptureKit) and the vision source (Vision OCR),
# against TextEdit and System Settings.
#
# TextEdit: set_value, `type --into` (Unicode through CGEvent), key cmd+a, the
# Format menu opened by expand and closed again, "Select All" invoked from the
# Edit menu, the `via: input` fallback and --no-fallback refusing it (exit 5),
# screenshots of the window and of the editor, and the window read by
# `tree --source vision`. System Settings: two sections opened, each title read.
#
# Needs an unlocked session, Accessibility and Screen Recording for the program
# that runs guiro (`guiro doctor`). Opens TextEdit on a scratch file and
# System Settings with `open`; leaves both running. Exit 1 on any failed step.
#
#   GUIRO=target/debug/guiro scripts/e2e-macos.sh
#   for i in 1 2 3; do scripts/e2e-macos.sh -q || break; done
set -uo pipefail
GUIRO="${GUIRO:-guiro}"
OUT="${GUIRO_E2E_OUT:-${TMPDIR:-/tmp}/guiro-e2e-macos}"
QUIET=0
[ "${1:-}" = "-q" ] && QUIET=1
mkdir -p "$OUT"
failed=0

step() { printf '\n== %s\n' "$*"; }
say() { [ "$QUIET" = 1 ] && [[ "$1" != FAILED* ]] && return; printf '   %s\n' "$*"; }
fail() { say "FAILED: $*"; failed=1; }
# hg <args...>: runs guiro, shows the command and its output, returns its exit code.
hg() {
    say "\$ guiro $*"
    local out code
    out=$("$GUIRO" "$@" 2>&1)
    code=$?
    while IFS= read -r line; do say "  $line"; done <<<"$out"
    return $code
}
run() { hg "$@" || fail "exit $?"; }
expect_exit() {
    local want=$1 code
    shift
    hg "$@"
    code=$?
    [ "$code" -eq "$want" ] || fail "exit $code, expected $want"
}
field() { "$GUIRO" inspect "$1" --format json 2>/dev/null | jq -r ".$2 // empty"; }
expect_value() {
    local sel=$1 want=$2 got=
    for _ in $(seq 15); do
        got=$(field "$sel" value | tr '\r' '\n')
        [ "$got" = "$want" ] && { say "value = '$got'"; return; }
        sleep 0.2
    done
    fail "value = '$got', expected '$want'"
}
expect_png() {
    local path=$1
    [ -f "$path" ] || { fail "$path not written"; return; }
    [ "$(head -c 4 "$path" | od -An -tx1 | tr -d ' \n')" = 89504e47 ] || { fail "$path is not a PNG"; return; }
    local w h
    w=$(od -An -tu1 -j16 -N4 "$path" | awk 'NF{print $1*16777216+$2*65536+$3*256+$4}')
    h=$(od -An -tu1 -j20 -N4 "$path" | awk 'NF{print $1*16777216+$2*65536+$3*256+$4}')
    say "$path: ${w}x$h, $(wc -c <"$path" | tr -d ' ') bytes"
    { [ "$w" -ge 50 ] && [ "$h" -ge 50 ]; } || fail "$path is too small"
}

command -v jq >/dev/null || { echo "jq is needed (macOS 15+ ships /usr/bin/jq)"; exit 1; }

EDIT='application[name="TextEdit"]'
DOC_FILE="$OUT/guiro-e2e.txt"
WIN="$EDIT > window[name^=\"guiro-e2e\"]"
DOC="$WIN >> edit"
TEXT='Hello, мир 123'
SETTINGS='application[name="System Settings"]'
# General has no window title on macOS 26 (its heading is in the page).
SECTION_A="${GUIRO_E2E_SECTION_A:-Sound}"
SECTION_B="${GUIRO_E2E_SECTION_B:-Appearance}"
# The role of a sidebar entry (an AXRow of the sidebar outline on macOS 26).
ROW_ROLE="${GUIRO_E2E_ROW_ROLE:-tree_item}"

step 'doctor: accessibility, input, screen recording, ocr'
"$GUIRO" doctor 2>&1 | grep -E 'accessibility|screen_recording|session|ocr' | while IFS= read -r l; do say "$l"; done

step 'TextEdit is in the AX tree'
[ -f "$DOC_FILE" ] || : >"$DOC_FILE"
open -a TextEdit "$DOC_FILE"
hg wait "$DOC" --timeout 15000 || { echo "TextEdit never showed its editor"; exit 1; }

step 'set_value, then type Unicode text into the editor (CGEvent)'
run do set_value "$DOC" --value=
expect_value "$DOC" ''
run type "$TEXT" --into "$DOC"
expect_value "$DOC" "$TEXT"

step 'key cmd+a, then type over the selection'
run key cmd+a
run type 'Second'
expect_value "$DOC" 'Second'

step 'Format menu: expand, read an item, collapse'
FORMAT="$EDIT > menu_bar > menu_item[name=\"Format\"]"
run do expand "$FORMAT"
if hg wait "$FORMAT >> menu_item[name=\"Font\"]" --timeout 5000; then
    say 'the Format menu shows "Font"'
else
    fail 'the Format menu did not show "Font"'
fi
run do collapse "$FORMAT"

step 'Edit menu: invoke "Select All", type over the selection'
SELECT_ALL="$EDIT > menu_bar > menu_item[name=\"Edit\"] >> menu_item[name=\"Select All\"]"
run do invoke "$SELECT_ALL"
sleep 0.3
run type 'Third'
expect_value "$DOC" 'Third'

step 'the via: input fallback, and --no-fallback refusing it (exit 5)'
# The text area has no AXPress: invoke is a click through CGEvent.
expect_exit 5 do invoke "$DOC" --no-fallback
run do invoke "$DOC"

step 'screenshot of the window and of the editor (ScreenCaptureKit)'
run screenshot --app TextEdit -o "$OUT/textedit.png"
expect_png "$OUT/textedit.png"
run screenshot "$DOC" -o "$OUT/editor.png"
expect_png "$OUT/editor.png"

step 'the TextEdit window read by the vision source (Vision OCR)'
start=$(date +%s)
vision=$("$GUIRO" tree --source vision "$EDIT" 2>&1)
code=$?
say "tree --source vision: $(($(date +%s) - start)) s, $(wc -l <<<"$vision" | tr -d ' ') lines"
[ "$code" -eq 0 ] || fail "exit $code"
grep -q '"Third"' <<<"$vision" || fail 'vision did not read "Third"'
grep -q 'guiro-e2e' <<<"$vision" || fail 'vision did not read the window title'

step 'System Settings: open two sections and read each title'
open -a 'System Settings'
for section in "$SECTION_A" "$SECTION_B"; do
    ROW="$SETTINGS >> $ROW_ROLE[name=\"$section\"]"
    if ! hg wait "$ROW" --timeout 15000; then
        fail "System Settings never showed \"$section\""
        continue
    fi
    run do select "$ROW"
    title=
    for _ in $(seq 50); do
        title=$(field "$SETTINGS > window" name)
        [ "$title" = "$section" ] && break
        sleep 0.2
    done
    if [ "$title" = "$section" ]; then say "title = '$title'"; else fail "title = '$title', expected '$section'"; fi
done

echo
if [ "$failed" = 0 ]; then echo "e2e-macos: all steps passed"; else echo "e2e-macos: FAILED"; fi
exit "$failed"
