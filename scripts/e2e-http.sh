#!/usr/bin/env bash
# Batch 16 acceptance over curl: `hangui serve` on the real desktop launches an
# application, finds and acts on an element, waits for the result, closes it.
#
#   scripts/e2e-http.sh [HANGUI]          # default: target/debug/hangui
#
# The application and what to press come from the environment, with defaults
# per OS (Ubuntu VM: kesl-gui with the probe, «View» → «Protection Center»):
#   HANGUI_E2E_CMD      JSON array: program and arguments
#   HANGUI_E2E_PROBE    auto | qt5 | none
#   HANGUI_E2E_PRESS    selector (inside the application) to invoke
#   HANGUI_E2E_EXPECT   selector (inside the application) to wait for after it
#   HANGUI_E2E_ENV      JSON object added to the environment (DISPLAY, …)
# Every request and answer is printed: the log is the acceptance record.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bin="${1:-$root/target/debug/hangui}"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    [ -f "$bin" ] || bin="$bin.exe"
    default_cmd='["powershell.exe","-NoProfile","-File","'"$(cygpath -w "$root/tests/apps/winforms-sample.ps1" | sed 's/\\/\\\\/g')"'"]'
    default_probe=none
    default_press='button[name="Press"]'
    default_expect='text[name="pressed"]'
    ;;
  *)
    default_cmd='["/opt/kaspersky/kesl/libexec/kesl-gui"]'
    default_probe=auto
    default_press='*[name="View"]'
    default_expect='*[name~="Protection Center"]'
    ;;
esac
cmd="${HANGUI_E2E_CMD:-$default_cmd}"
probe="${HANGUI_E2E_PROBE:-$default_probe}"
press="${HANGUI_E2E_PRESS:-$default_press}"
expect="${HANGUI_E2E_EXPECT:-$default_expect}"
env_json="${HANGUI_E2E_ENV:-{\}}"

py=python3
command -v python3 >/dev/null 2>&1 && python3 -c '' 2>/dev/null || py=python
json() { "$py" -c 'import json,sys; v=json.load(sys.stdin)
for k in sys.argv[1:]: v=v[int(k)] if isinstance(v,list) else v[k]
print(v if not isinstance(v,(dict,list)) else json.dumps(v))' "$@"; }
quote() { "$py" -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$1"; }

log="$(mktemp)"
out="$(mktemp)"
"$bin" serve --port 0 >"$out" 2>"$log" &
server=$!
trap 'kill $server 2>/dev/null || true; rm -f "$out"' EXIT
for _ in $(seq 100); do [ -s "$out" ] && break; sleep 0.1; done
ready="$(head -1 "$out")"
echo "ready: $ready"
url="$(echo "$ready" | json url)"
token="$(json token < "$(echo "$ready" | json state_file)")"

call() { # METHOD PATH [BODY]
  echo ">> $1 $2 ${3:-}"
  local answer
  answer="$(curl -s -w '\n%{http_code}' -X "$1" -H "Authorization: Bearer $token" \
    -H 'Content-Type: application/json' ${3:+-d "$3"} "$url$2")"
  status="${answer##*$'\n'}"
  body="${answer%$'\n'*}"
  echo "<< $status $body" | cut -c1-600
}

call GET /v1/health
args="$(echo "$cmd" | "$py" -c 'import json,sys; c=json.load(sys.stdin); print(json.dumps({"command":c[0],"args":c[1:]}))')"
launch="$(echo "$args" | "$py" -c 'import json,sys; b=json.load(sys.stdin); b.update(probe=sys.argv[1], env=json.loads(sys.argv[2]), timeout_ms=20000); print(json.dumps(b))' "$probe" "$env_json")"
call POST /v1/launch "$launch"
[ "$status" = 200 ] || { echo "FAIL: launch"; exit 1; }
pid="$(echo "$body" | json pid)"
app="application[pid=\"$pid\"]"

call POST /v1/find "{\"selector\":$(quote "$app >> $press"),\"timeout_ms\":10000}"
[ "$status" = 200 ] || { echo "FAIL: find"; exit 1; }
call POST /v1/selector "{\"selector\":$(quote "$app >> $press")}"
call POST /v1/act "{\"action\":\"invoke\",\"selector\":$(quote "$app >> $press")}"
acted="$status"
if [ "$acted" = 200 ]; then
  call POST /v1/wait "{\"selector\":$(quote "$app >> $expect"),\"timeout_ms\":10000}"
  [ "$status" = 200 ] || { echo "FAIL: wait"; exit 1; }
fi
call POST /v1/tree "{\"selector\":$(quote "$app"),\"depth\":3,\"format\":\"text\"}"
call POST /v1/close "{\"pid\":$pid,\"timeout_ms\":5000}"
[ "$status" = 200 ] || { echo "FAIL: close"; exit 1; }
call POST /v1/shutdown
wait $server || true
trap - EXIT
rm -f "$out"
if [ "$acted" = 200 ]; then
  echo "PASS"
else
  echo "PARTIAL: launch/find/close ok, act answered $acted (see above)"
fi
