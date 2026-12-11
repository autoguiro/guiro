#!/bin/bash
# Minimal reproduction: an application with the at-spi2-atk bridge keeps
# pidfds of every client that opened a peer-to-peer AT-SPI connection to it,
# after the client has exited. No hangui involved; only gdbus and busctl.
#
#   docs/research/atspi-p2p-pidfd-repro.sh [N] [-- app command...]
#
# Default app: tests/apps/gtk3-sample.py (GTK3 + libatk-bridge). Needs a
# graphical session (DISPLAY or WAYLAND_DISPLAY) and the session bus.
set -u
N=${1:-20}
shift || true
[ "${1:-}" = -- ] && shift
if [ $# -eq 0 ]; then
    set -- python3 "$(dirname "$0")/../../tests/apps/gtk3-sample.py"
fi

"$@" >/dev/null 2>&1 &
APP=$!
trap 'kill $APP 2>/dev/null' EXIT
sleep 3

A11Y=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.a11y.Bus.GetAddress | sed -E "s/^\('(.*)',\)$/\1/")
NAME=$(busctl --address="$A11Y" list --no-legend --no-pager 2>/dev/null |
    awk -v pid="$APP" '$2 == pid && $1 ~ /^:/ {print $1; exit}')
[ -n "$NAME" ] || { echo "pid $APP is not on the accessibility bus"; exit 1; }
P2P=$(gdbus call --address "$A11Y" --dest "$NAME" --object-path /org/a11y/atspi/accessible/root \
    --method org.a11y.atspi.Application.GetApplicationBusAddress | sed -E "s/^\('(.*)',\)$/\1/")
echo "app pid $APP, bus name $NAME, p2p address $P2P"

pidfds() { find "/proc/$APP/fd" -mindepth 1 -lname 'anon_inode:\[pidfd\]' 2>/dev/null | wc -l; }
fds() { find "/proc/$APP/fd" -mindepth 1 2>/dev/null | wc -l; }

before=$(pidfds) before_all=$(fds)
for _ in $(seq "$N"); do
    # One short-lived client: connect, read one property, exit.
    gdbus call --address "$P2P" --dest "$NAME" --object-path /org/a11y/atspi/accessible/root \
        --method org.freedesktop.DBus.Properties.Get org.a11y.atspi.Accessible Name >/dev/null
done
sleep 1
after=$(pidfds) after_all=$(fds)
echo "$N clients: pidfd $before -> $after, all fds $before_all -> $after_all"
echo "dead pids behind the pidfds: $(for f in /proc/$APP/fdinfo/*; do
    awk '/^Pid:/ {print $2}' "$f"; done | grep -c -- '^-1$')"
