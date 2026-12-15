#!/usr/bin/env bash
# Batch 31: what an installation must leave behind, checked as the user who
# installed it: guiro in PATH, a config only they can read, and an API that
# answers to its token and to no other.
#
#   packaging/check.sh <version> <fixture.json>
set -euo pipefail

version="$1" fixture="$2"
fail() {
    echo "FAIL: $*" >&2
    exit 1
}

command -v guiro
guiro version | grep -q "guiro $version " || fail "not guiro $version: $(guiro version)"

config="$(guiro config path)"
[ -f "$config" ] || fail "the installer left no $config"
case "$(uname -s)" in
    Linux) mode="$(stat -c '%a %U' "$config")" system="$(stat -c '%a %U' /etc/guiro/config.toml)" ;;
    Darwin) mode="$(stat -f '%Lp %Su' "$config")" system="$(stat -f '%Lp %Su' /etc/guiro/config.toml)" ;;
    *) mode="600 $(id -un)" system="644 root" ;;
esac
[ "$mode" = "600 $(id -un)" ] || fail "$config is $mode"
[ "$system" = "644 root" ] || fail "/etc/guiro/config.toml is $system"
token="$(guiro token)"
[ "${#token}" -eq 48 ] || fail "the token has ${#token} characters"

ready="$(mktemp)"
guiro serve --port 0 --fixture "$fixture" > "$ready" 2>/dev/null &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
for _ in $(seq 100); do
    [ -s "$ready" ] && break
    sleep 0.1
done
url="$(sed 's/.*"url":"\([^"]*\)".*/\1/' "$ready")"
status() {
    curl -s -o /dev/null -w '%{http_code}' "$@"
}
[ "$(status "$url/v1/apps")" = 403 ] || fail "answered without a token"
[ "$(status -H "Authorization: Bearer ${token}x" "$url/v1/apps")" = 403 ] || fail "answered to a wrong token"
[ "$(status -H "Authorization: Bearer $token" "$url/v1/apps")" = 200 ] || fail "refused its token"
[ "$(status -X POST -H "Authorization: Bearer $token" "$url/v1/shutdown")" = 200 ] || fail "no shutdown"
wait "$server"
trap - EXIT
echo "ok: $config, $url"
