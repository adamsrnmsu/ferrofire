#!/bin/sh
# Studio range demo. `demo.sh` prints the steps. `demo.sh proof` runs them without a person: it connects Studio,
# does a scripted write on the rtu-2 control port (the same path as the TUI), and prints what Studio saw.
cd "$(dirname "$0")" || exit 1
URL=http://127.0.0.1:7654
H="Authorization: Bearer dev"
host=${HOST:-rtu-2}   # a write on rtu-2 turns generator 243 off, and the solver moves many tags
tag=${TAG:-var_rtu-2_O2}
provider=${PROVIDER:-power-provider}   # container of the provider
hosts=${HOSTS:-5}   # hosts Studio polls: the provider and four RTUs

if [ "$1" != proof ]; then
  cat <<TXT
1. Start the range (from the repo root, after make build):  docker compose -f infra/deploy/range-demo/docker-compose.yml up -d
2. Open Studio:  $URL/?token=dev   then pick Range and press Connect.
3. Write a tag from the terminal UI:  docker exec -it rtu-2 ferrofire top --fd tcp://127.0.0.1:1340 --write
   Select var_rtu-2_O2 (press / to filter), press w, type a value, press y. Studio shows the write and the tags that moved in about 1 second.
Stop with:  docker compose -f infra/deploy/range-demo/docker-compose.yml down
TXT
  exit 0
fi

now() { python3 -c 'import time;print(int(time.time()*1000))'; }
api() { curl -sf -H "$H" -H 'Content-Type: application/json' "$@"; }
# Press the TUI keys: filter to the tag, w, the value, Enter, y, q. This is the TUI write path, with a pty for the keys.
tui_write() {
  python3 - "$1" "$2" "$3" <<'PY'
import os, pty, sys, time
host, tag, val = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp("docker", ["docker", "exec", "-it", host, "ferrofire", "top", "--fd", "tcp://127.0.0.1:1340", "--write"])
def send(s):
    os.write(fd, s.encode()); time.sleep(0.4)
time.sleep(2)
for k in ["/", tag, "\r", "w", val, "\r", "y"]:
    send(k)
time.sleep(1.5)
send("q")
time.sleep(1)
os.kill(pid, 15)
os.waitpid(pid, 0)
PY
}

curl -sN "$URL/api/events?token=dev" >/dev/null 2>&1 &   # Connect needs one SSE client
sse=$!; trap 'kill $sse 2>/dev/null' EXIT
sleep 1
echo "== connect"; api -X POST -d '{}' "$URL/api/range/connect"; echo
# Every host the range polls (provider and four RTUs) must be ok; plain hosts are not polled. Poll up to 15 s.
echo "== health"
t0=$(now)
until api "$URL/api/range" | python3 -c '
import json, sys
h = json.load(sys.stdin)["health"]
print(h)
sys.exit(0 if len(h) == int(sys.argv[1]) and set(h.values()) == {"ok"} else 1)' "$hosts"; do
  [ $(( $(now) - t0 )) -lt 15000 ] || { echo "FAIL: not all hosts ok"; exit 1; }
  sleep 0.5
done
echo "== drift"
api "$URL/api/range/sync" | python3 -c '
import json, sys
g = json.load(sys.stdin)["groups"]
n = len(g["error"]) + len(g["warn"])
print("drift items:", n)
sys.exit(1 if n else 0)' || { echo "FAIL: drift"; exit 1; }
echo "== test rtu-1"; api -X POST -d '{}' "$URL/api/range/rtu-1/test"; echo
last=$(api "$URL/api/range/events?since=0" | python3 -c 'import json,sys;print(json.load(sys.stdin)["last"])')
cur=$(docker exec "$host" ferrofire probe --server tcp://127.0.0.1:1340 read "$tag" | cut -d= -f2)
prov() { docker exec "$provider" ferrofire probe --server tcp://127.0.0.1:5555 "$@"; }
mw=generator-1_bus-243.mw
mw0=${MW0:-84}   # the soap model starts generator 243 at 84 MW; a fixed value restores it even if an earlier run left 0
new=1; [ "$cur" = false ] || new=0
echo "== scripted TUI write on $host: $tag $cur -> $new"
t0=$(now)
tui_write "$host" "$tag" "$new"
# a tag counts as moved only when it changed by more than 0.1 % of its size: a float wobble is not a process change
real_move() {
  python3 -c '
import json, sys
ev = json.load(sys.stdin)["events"]
m = [e for e in ev if e.get("kind") == "moved" and abs(e["after"] - e["before"]) > 1e-3 * max(abs(e["before"]), 1)]
print(m[0]["tag"] if m else "")'
}
until [ -n "$(api "$URL/api/range/events?since=$last" | real_move)" ]; do
  [ $(( $(now) - t0 )) -lt 15000 ] || { echo "FAIL: no tag moved by a real amount in 15 s"; exit 1; }
  sleep 0.2
done
echo "== Studio logged the write and the moved tags (dt_ms is the time after Studio saw the write)"
api "$URL/api/range/events?since=$last" | python3 -m json.tool
# Put the range back: the tag first, then the output of the generator. Turning generator 243 on again does not bring its
# output back, because the solver read 0 MW after it went off (same as bennu), so the setpoint is written too.
echo "== reset: $tag back to $cur, $mw back to $mw0"
tui_write "$host" "$tag" "$([ "$cur" = false ] && echo 0 || echo 1)"
sleep 2
prov write "$mw=$mw0" --confirm
# The solver applies the write on its next step, so wait until the output reads back as $mw0 (up to 15 s).
t0=$(now)
# (a number compare: MW0 can have a fraction, and the read can show 84.00000001)
until python3 -c 'import sys; sys.exit(0 if abs(float(sys.argv[1]) - float(sys.argv[2])) < 0.5 else 1)' "$(prov read "$mw" | cut -d= -f2)" "$mw0"; do
  [ $(( $(now) - t0 )) -lt 15000 ] || { echo "FAIL: $mw not back to $mw0 in 15 s"; exit 1; }
  sleep 0.5
done
echo "== range restored: $mw=$mw0"
# the tag must be back too: the MW alone does not show it
back=$(docker exec "$host" ferrofire probe --server tcp://127.0.0.1:1340 read "$tag" | cut -d= -f2)
[ "$back" = "$cur" ] || { echo "FAIL: $tag is $back, not $cur"; exit 1; }
