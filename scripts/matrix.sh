#!/usr/bin/env bash
# One row of docs/linux-matrix.md (batch 10): for one application in the
# current graphical session, `doctor <app>`, `tree --depth 4`, `invoke` of a
# harmless button and `type` into a field; prints the row as Markdown with
# the rung that answered.
#
#   scripts/matrix.sh <app> <invoke-selector> <type-selector> [-- <launch command>]
#
#   <app>              the application's name as `hangui apps` shows it
#   <invoke-selector>  a button whose `invoke` changes nothing for good
#   <type-selector>    a text field; "hangui 10" is typed into it
#   -- <command>       start it first (`hangui launch`, add MATRIX_LAUNCH="--cdp"
#                      for Chromium/Electron); it is closed at the end
#
# Environment: HANGUI (binary, default `hangui`), MATRIX_DE (shell and
# session, default `$XDG_CURRENT_DESKTOP $XDG_SESSION_TYPE`), MATRIX_VERSION
# (application version, default from dpkg for the launched binary),
# MATRIX_LAUNCH (extra `launch` flags), MATRIX_OPEN (a selector invoked
# before typing, to open the view that holds the field), MATRIX_ESCAPE
# (press Escape after the invoke, to close the menu it opened),
# MATRIX_DISMISS (a button invoked right after the launch if it is there,
# e.g. a "restore the session?" dialog), MATRIX_LOG
# (where the command output goes, default a temporary file whose path is
# printed).
#
# Each column is what the command did, never what it should do: `—` means
# the step failed (its error is in the log), `skipped` that no selector was
# given.
set -uo pipefail

HANGUI="${HANGUI:-hangui}"
if [ $# -lt 3 ]; then
    sed -n '2,28p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
fi
APP="$1" INVOKE="$2" TYPE="$3"
shift 3
LAUNCH=()
if [ "${1:-}" = "--" ]; then
    shift
    LAUNCH=("$@")
fi
DE="${MATRIX_DE:-${XDG_CURRENT_DESKTOP:-?} ${XDG_SESSION_TYPE:-?}}"
LOG="${MATRIX_LOG:-$(mktemp -t hangui-matrix.XXXXXX)}"
SEL="application[name=\"$APP\"]"
log() { printf '%s\n' "$*" >>"$LOG"; }
h() {
    log "\$ hangui $*"
    "$HANGUI" "$@" >>"$LOG.out" 2>&1
    local status=$?
    cat "$LOG.out" >>"$LOG"
    return $status
}

version="${MATRIX_VERSION:-}"
pid=""
if [ ${#LAUNCH[@]} -gt 0 ]; then
    if [ -z "$version" ] && command -v dpkg >/dev/null; then
        bin="$(readlink -f "$(command -v "${LAUNCH[0]}" 2>/dev/null || echo "${LAUNCH[0]}")")"
        pkg="$(dpkg -S "$bin" 2>/dev/null | head -1 | cut -d: -f1)"
        [ -n "$pkg" ] && version="$(dpkg-query -W -f '${Version}' "$pkg" 2>/dev/null)"
    fi
    : >"$LOG.out"
    # shellcheck disable=SC2086
    if h launch ${MATRIX_LAUNCH:-} --format json -- "${LAUNCH[@]}"; then
        pid="$(grep -o '"pid": *[0-9]*' "$LOG.out" | head -1 | grep -o '[0-9]*$')"
    fi
    : >"$LOG.out"
    h wait "$SEL" --timeout 15000 || true
    # A window that is still building itself replaces the elements found.
    sleep "${MATRIX_SETTLE:-3}"
    # The launched pid names the application unless it handed over to
    # another process (Firefox restarts itself after an unclean exit).
    if [ -n "$pid" ] && "$HANGUI" find "application[pid=\"$pid\"]" >/dev/null 2>&1; then
        SEL="application[pid=\"$pid\"]"
    fi
    if [ -n "${MATRIX_DISMISS:-}" ]; then
        h do invoke "$SEL >> $MATRIX_DISMISS" || true
        sleep 1
    fi
fi

# 1. doctor
: >"$LOG.out"
h doctor "$APP" || true

# 2. read: the rung of the application and how many nodes 4 levels show.
: >"$LOG.out"
rung="—" read="—"
if h tree "$SEL" --depth 4 --format json; then
    rung="$(grep -o '"source": *"[a-z0-9]*"' "$LOG.out" | head -1 | grep -o '[a-z0-9]*"$' | tr -d '"')"
    nodes="$(grep -c '"role"' "$LOG.out")"
    named="$(grep -c '"name"' "$LOG.out")"
    read="$nodes nodes, $named named"
fi

# 3. action: `invoke` of the button.
act="skipped"
if [ -n "$INVOKE" ]; then
    : >"$LOG.out"
    act="—"
    if h do invoke "$SEL >> $INVOKE"; then
        act="$(grep -o 'via [a-z_]*' "$LOG.out" | head -1)"
    fi
    # MATRIX_ESCAPE=1: a menu or popup the button opened would take the
    # typing of step 4, so Escape closes it (not by default: in a nested
    # Xephyr session Escape ended Electron 45, batch 10).
    if [ -n "${MATRIX_ESCAPE:-}" ]; then
        sleep 0.5
        h key Escape || true
    fi
fi

# 4. input: `type` into the field.
typ="skipped"
if [ -n "$TYPE" ]; then
    if [ -n "${MATRIX_OPEN:-}" ]; then
        h do invoke "$SEL >> $MATRIX_OPEN" || true
        sleep 1
    fi
    : >"$LOG.out"
    typ="—"
    if h type "hangui 10" --into "$SEL >> $TYPE"; then
        typ="$(grep -o 'via [a-z_]*' "$LOG.out" | head -1)"
        # "ok" is what the input backend said; the text in the field is
        # what happened (XTest reaches no native Wayland window).
        sleep 0.5
        : >"$LOG.out"
        if h find "$SEL >> $TYPE" --format json && ! grep -q 'hangui 10' "$LOG.out"; then
            typ="$typ, text not in the field"
        fi
    fi
fi

if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null
fi
rm -f "$LOG.out"
printf '| %s | %s %s | %s | %s | %s | %s | %s |\n' \
    "$DE" "$APP" "${version:-?}" "${rung:-—}" "$read" "$act" "$typ" "$(date +%F)"
echo "log: $LOG" >&2
