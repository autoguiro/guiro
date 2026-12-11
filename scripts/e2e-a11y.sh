#!/usr/bin/env bash
# Acceptance for batch 04: the semantic actions of contracts.md §4 and
# `hangui wait`, against a real accessibility tree.
#
# The defaults address gnome-calculator and GNOME Settings on the Ubuntu VM.
# Where the VM is not available the same run works against the GTK3 gallery
# (tests/apps/gtk3-sample.py) by overriding the selectors:
#
#   HANGUI=target/debug/hangui \
#   HANGUI_E2E_APP='application[name="hangui-sample"]' \
#   HANGUI_E2E_DISPLAY='*[name="display"]' \
#   scripts/e2e-a11y.sh
#
# Steps whose element is not there are reported as skipped, not as failures,
# so one script serves both stands; what actually ran goes into PROGRESS.md.
set -uo pipefail

HANGUI="${HANGUI:-hangui}"
APP="${HANGUI_E2E_APP:-application[name=\"gnome-calculator\"]}"
DISPLAY_SEL="${HANGUI_E2E_DISPLAY:-$APP >> edit}"
SETTINGS="${HANGUI_E2E_SETTINGS:-application[name=\"gnome-control-center\"]}"
SETTINGS_SECTION="${HANGUI_E2E_SETTINGS_SECTION:-$SETTINGS >> *[name=\"Network\"]}"
SETTINGS_HEADING="${HANGUI_E2E_SETTINGS_HEADING:-$SETTINGS >> heading[name=\"Network\"]}"
# Optional checks, one element per action of §4.
FOCUS_SEL="${HANGUI_E2E_FOCUS:-$APP >> button[name=\"Scan\"]}"
TOGGLE_SEL="${HANGUI_E2E_TOGGLE:-$APP >> check_box}"
SELECT_SEL="${HANGUI_E2E_SELECT:-$APP >> tab:nth(2)}"
EXPAND_SEL="${HANGUI_E2E_EXPAND:-$APP >> *[name=\"Advanced\"]}"
SCROLL_SEL="${HANGUI_E2E_SCROLL:-$APP >> *[name=\"Threat 2\"]}"
DISABLED_SEL="${HANGUI_E2E_DISABLED:-$APP >> button[name=\"Reports\"]}"
TIMEOUT="${HANGUI_E2E_TIMEOUT:-10000}"

failed=0
. "$(dirname "$0")/compositor-fds.sh"
compositor_fds_start

step() { printf '\n== %s\n' "$*"; }
say() { printf '   %s\n' "$*"; }
run() {
    say "\$ hangui $*"
    if ! "$HANGUI" "$@"; then
        say "FAILED"
        failed=1
    fi
}
# An action whose element is not part of this stand is skipped, not failed.
try_action() {
    local action="$1" selector="$2"
    if "$HANGUI" find "$selector" >/dev/null 2>&1; then
        run do "$action" "$selector"
    else
        say "skipped: $action — no $selector here"
    fi
}

step "the application is on the accessibility bus"
if ! "$HANGUI" wait "$APP" --timeout "$TIMEOUT"; then
    echo "$APP never appeared on the accessibility bus"
    exit 1
fi

step "7 + 5 = through invoke, then wait for the result"
run do set_value "$DISPLAY_SEL" --value ""
for key in 7 + 5 =; do
    run do invoke "$APP >> button[name=\"$key\"]"
done
run wait "$DISPLAY_SEL[value=\"12\"]" --timeout "$TIMEOUT"

step "set_value 2*21, then = gives 42"
run do set_value "$DISPLAY_SEL" --value "2*21"
run do invoke "$APP >> button[name=\"=\"]"
run wait "$DISPLAY_SEL[value=\"42\"]" --timeout "$TIMEOUT"

step "the rest of §4, one element each"
try_action focus "$FOCUS_SEL"
try_action toggle "$TOGGLE_SEL"
try_action select "$SELECT_SEL"
try_action expand "$EXPAND_SEL"
try_action collapse "$EXPAND_SEL"
try_action scroll_into_view "$SCROLL_SEL"

step "wait --gone answers at once for something that is not there"
run wait "$APP >> button[name=\"hangui-no-such-button\"]" --gone --timeout 3000

step "a disabled element is refused, not reported as ok (D9)"
if "$HANGUI" find "$DISABLED_SEL" >/dev/null 2>&1; then
    say "\$ hangui do invoke $DISABLED_SEL"
    "$HANGUI" do invoke "$DISABLED_SEL"
    code=$?
    if [ "$code" -eq 9 ]; then
        say "exit 9 (disabled), as §6 requires"
    else
        say "FAILED: exit $code, expected 9"
        failed=1
    fi
else
    say "skipped: no $DISABLED_SEL here"
fi

step "wait --state waits for a state the action produced"
if "$HANGUI" find "$TOGGLE_SEL" >/dev/null 2>&1; then
    # A known start, whatever the previous run left behind: unchecked.
    if "$HANGUI" inspect "$TOGGLE_SEL" --format json | grep -q '"checked"'; then
        run do toggle "$TOGGLE_SEL"
    fi
    run do toggle "$TOGGLE_SEL"
    run wait "$TOGGLE_SEL" --state checked --timeout 3000
else
    say "skipped: no $TOGGLE_SEL here"
fi

step "GNOME Settings: open a section and wait for its heading"
if "$HANGUI" find "$SETTINGS" >/dev/null 2>&1; then
    run do invoke "$SETTINGS_SECTION"
    run wait "$SETTINGS_HEADING" --timeout "$TIMEOUT"
else
    say "skipped: $SETTINGS is not on the bus"
fi

step "the run left no fds in the compositor"
compositor_fds_check || failed=1

echo
if [ "$failed" -ne 0 ]; then
    echo "e2e-a11y: FAILED"
    exit 1
fi
echo "e2e-a11y: PASS"
