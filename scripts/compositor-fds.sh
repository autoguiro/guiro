# Sourced by the Linux e2e scripts (bash): the compositor's open file
# descriptors before and after a run.
#
# A compositor that keeps an fd per finished client runs out at its soft
# limit (1024): it stops accepting clients and AT-SPI calls hang. On the
# debian stand Cinnamon kept 3 pidfds per hangui process while hangui opened
# peer-to-peer AT-SPI connections (PROGRESS.md, «Стенды», 2026-12-11). So:
#   compositor_fds_start  — refuses to run past 80 % of the limit (exit 2);
#   compositor_fds_check  — fails when the run left more than K fds behind.
#
#   HANGUI_E2E_COMPOSITOR  pid of the compositor (default: the first of
#                          cinnamon, gnome-shell, kwin_wayland, kwin_x11,
#                          mutter, muffin, xfwm4, marco, openbox owned by $USER)
#   HANGUI_E2E_FD_GROWTH   K, fds a run may leave behind (default 5)
#
# Without a compositor, or without /proc, both report "skipped" and pass.

compositor_fds_pid() {
    if [ -n "${HANGUI_E2E_COMPOSITOR:-}" ]; then
        echo "$HANGUI_E2E_COMPOSITOR"
        return
    fi
    local name pid
    for name in cinnamon gnome-shell kwin_wayland kwin_x11 mutter muffin xfwm4 marco openbox; do
        pid=$(pgrep -u "$(id -u)" -x "$name" 2>/dev/null | head -1)
        if [ -n "$pid" ]; then
            echo "$pid"
            return
        fi
    done
}

# Prints "<open fds> <soft limit> <pidfds>", or nothing when unreadable.
compositor_fds_read() {
    local pid=$1 open limit pidfds
    [ -r "/proc/$pid/limits" ] && [ -d "/proc/$pid/fd" ] || return 0
    open=$(find "/proc/$pid/fd" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l)
    limit=$(awk '/^Max open files/ {print $4}' "/proc/$pid/limits")
    pidfds=$(find "/proc/$pid/fd" -mindepth 1 -maxdepth 1 -lname 'anon_inode:\[pidfd\]' 2>/dev/null | wc -l)
    echo "$open $limit $pidfds"
}

compositor_fds_start() {
    COMPOSITOR_FDS_PID=$(compositor_fds_pid)
    COMPOSITOR_FDS_BEFORE=
    if [ -z "$COMPOSITOR_FDS_PID" ]; then
        echo "compositor fds: skipped (no compositor process of this user)"
        return 0
    fi
    local open limit pidfds
    read -r open limit pidfds < <(compositor_fds_read "$COMPOSITOR_FDS_PID")
    if [ -z "${open:-}" ]; then
        echo "compositor fds: skipped (cannot read /proc/$COMPOSITOR_FDS_PID)"
        return 0
    fi
    echo "compositor fds before: $open of $limit (pidfd $pidfds), pid $COMPOSITOR_FDS_PID"
    if [ "$limit" != unlimited ] && [ $((open * 100)) -ge $((limit * 80)) ]; then
        echo "compositor fds: $open of $limit is past 80 % — not running;" \
            "restart the desktop shell (Cinnamon: Alt+F2 r) or log in again"
        exit 2
    fi
    COMPOSITOR_FDS_BEFORE=$open
}

# Returns 1 when the run left more than K fds in the compositor.
compositor_fds_check() {
    [ -n "${COMPOSITOR_FDS_BEFORE:-}" ] || return 0
    local open limit pidfds growth max=${HANGUI_E2E_FD_GROWTH:-5}
    # Let the compositor see the last clients go.
    sleep 1
    read -r open limit pidfds < <(compositor_fds_read "$COMPOSITOR_FDS_PID")
    if [ -z "${open:-}" ]; then
        echo "FAIL: compositor $COMPOSITOR_FDS_PID is gone (it had $COMPOSITOR_FDS_BEFORE fds)"
        return 1
    fi
    growth=$((open - COMPOSITOR_FDS_BEFORE))
    echo "compositor fds after: $open of $limit (pidfd $pidfds), $growth since the start"
    if [ "$growth" -gt "$max" ]; then
        echo "FAIL: the run left $growth fds in the compositor (more than $max)"
        return 1
    fi
    return 0
}
