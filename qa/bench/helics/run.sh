#!/bin/sh
# ferrofire's own engine as a HELICS federate next to a second federate (ww-7mw.4): sh qa/bench/helics/run.sh
# Scenario 1, one container: helics_broker -f 2, `ferrofire run example.yaml` (the federate "tank") and controller.py (the federate
# "ctl", a bang-bang level controller). controller.py prints the exchange and judges it; this script keeps the transcripts.
# Scenarios 2, 3 and 4 (plain, rtu1 behind a 0.5 s delay filter, then `<pace>latest</pace>` with the physics several times real time), one fresh container each: helics_broker -f 3, the physics
# `ferrofire run tank-fed.yaml` (physics.json; physics-rt.json for delay) and two `ferrofire field-device` RTUs (rtu.xml with rtu1.json and rtu2.json), real time.
# rtu1 writes its command messages as text and rtu2 as JSON, so the physics takes both forms on one endpoint.
# fdcheck.py reads and writes the RTUs over Modbus/TCP and judges; then the physics is stopped (SIGSTOP) so the RTUs block waiting for
# a grant, and SIGTERM must end an RTU within 5 s.
# Scenario "behind": the delay bench again; all three engines are stopped (SIGSTOP) for 3 s, 12 times, and each command written right
# after SIGCONT must be read back within 5 s (fdcheck.py tells late from lost). "delay" and "behind" run the physics in real time
# (physics-rt.json): with physics.json the physics got its next grant about 10 s late, or never, after real-time RTUs fell behind
# (a HELICS bug that needs the filter, HELICS issue 2924; stall_repro.py shows it without ferrofire).
# Scenarios 5 and 6: the same bench with the physics in real time too (physics-rt.json); rtu1 is stopped (SIGSTOP), then, in a fresh
# container, killed (kill -9). rtu2 must still get new values and its command must still reach the physics. The stall uses the
# zmq core, the kill the tcp core: with zmq a killed RTU blocks the broker's sends (CORE=zmq shows it, docs/helics.md "A dead RTU").
# env: FF_BIN (default target-linux/debug/ferrofire: `make dut`), IMAGE (ff-physics:22.04: HELICS 3.6.1 Python wheel, helics_broker,
#      pyzmq; built from qa/bench/physics/Dockerfile when missing), OUT (target/helics), PFX (container name prefix, ff-helics),
#      GRANTS (600), CORE (one core for both scenarios 5 and 6). Only the containers <PFX>-run and <PFX>-fd are created and removed.
set -eu
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..
FF_BIN=${FF_BIN:-$root/target-linux/debug/ferrofire}; IMAGE=${IMAGE:-ff-physics:22.04}; OUT=${OUT:-$root/target/helics}
C=${PFX:-ff-helics}-run
[ -x "$FF_BIN" ] || { echo "no $FF_BIN: run make dut or set FF_BIN" >&2; exit 2; }
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$here/../physics"
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)

docker rm -f "$C" >/dev/null 2>&1 || true
docker run -d --name "$C" "$IMAGE" sleep 300 >/dev/null
docker cp "$here/." "$C:/helics"; docker cp "$FF_BIN" "$C:/usr/local/bin/ferrofire"
docker exec -d "$C" sh -c 'helics_broker -f 2 --local_interface=127.0.0.1 > /tmp/broker.out 2>&1'; sleep 1
docker exec -d "$C" sh -c 'cd /helics && FERROFIRE_HELICS_LIB=/usr/local/lib/libhelics.so ferrofire run example.yaml --server tcp://127.0.0.1:5555 --publish "udp://*;127.0.0.1:45999" > /tmp/ferrofire.out 2>&1'
rc=0; docker exec -e LD_LIBRARY_PATH=/usr/local/lib "$C" python3 /helics/controller.py "${GRANTS:-600}" > "$OUT/controller.txt" 2>&1 || rc=$?
# HELICS does not tell a lone federate its peers have left: stop ferrofire ourselves (SIGTERM, a clean exit)
docker exec "$C" sh -c 'pkill -TERM ferrofire; sleep 1; pgrep ferrofire' >/dev/null 2>&1 && { echo "FAIL: ferrofire did not stop on SIGTERM"; rc=1; }
for f in ferrofire broker; do docker exec "$C" cat /tmp/$f.out > "$OUT/$f.out" 2>/dev/null || true; done
docker rm -f "$C" >/dev/null
grep -E '^(ok|FAIL):' "$OUT/controller.txt" || true
sed -n '1,3p;$p' "$OUT/controller.txt" | grep '^t=' || true

# up RTU1_JSON RTU2_JSON PACE [PHYSICS_JSON [CORE]]: physics plus two RTUs in container $D, all real federates of one broker
# (-f 3 counts the physics and both devices)
D=${PFX:-ff-helics}-fd
up() {
  pace=$3; phys=${4:-physics.json}; core=${5:-zmq}
  docker rm -f "$D" >/dev/null 2>&1 || true
  docker run -d --name "$D" "$IMAGE" sleep 300 >/dev/null
  docker cp "$here/." "$D:/helics"; docker cp "$FF_BIN" "$D:/usr/local/bin/ferrofire"
  docker exec -d "$D" sh -c 'helics_broker -t '"$core"' -f 3 --local_interface=127.0.0.1 > /tmp/broker.out 2>&1'; sleep 1
  [ "$phys" = physics.json ] || docker exec "$D" cp "/helics/$phys" /helics/physics.json
  docker exec "$D" sh -c "cd /helics
    sed -i 's/\"coreType\":\"zmq\"/\"coreType\":\"$core\"/' *.json
    sed -e 's/@RTU@/rtu1/g;s/@PACE@/$pace/;s/@JSON@/$1/;s/@PORT@/5021/;s/@CMD@/valve.open/;s/@FORMAT@/text/' rtu.xml > rtu1.xml
    sed -e 's/@RTU@/rtu2/g;s/@PACE@/$pace/;s/@JSON@/$2/;s/@PORT@/5022/;s/@CMD@/drain.open/;s/@FORMAT@/json/' rtu.xml > rtu2.xml"
  for p in 'run tank-fed.yaml --server tcp://127.0.0.1:5555' 'field-device --file /helics/rtu1.xml' 'field-device --file /helics/rtu2.xml'; do
    n=$(echo "$p" | sed -e 's/.*rtu\([12]\).xml/rtu\1/;s/^run.*/physics/')
    docker exec -d "$D" sh -c "cd /helics && FERROFIRE_HELICS_LIB=/usr/local/lib/libhelics.so ferrofire $p > /tmp/$n.out 2>&1"
  done
}
# down MODE: keep the logs, remove the container
down() {
  for f in physics rtu1 rtu2 broker; do docker exec "$D" cat /tmp/$f.out > "$OUT/fd-$1-$f.out" 2>/dev/null || true; done
  docker rm -f "$D" >/dev/null
}
# judge MODE: fdcheck.py prints the verdict
judge() {
  mode=$1
  docker exec "$D" python3 /helics/fdcheck.py "$mode" > "$OUT/fd-$mode.txt" 2>&1 || rc=1
  grep -E '^(ok|FAIL|data):' "$OUT/fd-$mode.txt" || { echo "FAIL: $mode: fdcheck printed no verdict"; rc=1; }
}
# fd MODE RTU1_JSON RTU2_JSON PACE [PHYSICS_JSON]
fd() {
  up "$2" "$3" "$4" "${5:-physics.json}"; judge "$1"
  # the physics stalls (SIGSTOP), so both RTUs block waiting for a grant: SIGTERM of one must end it within 5 s
  docker exec "$D" pkill -STOP -f 'ferrofire run'; sleep 1
  docker exec "$D" pkill -TERM -f 'rtu1.xml'
  gone=0; for _ in 1 2 3 4 5 6 7 8 9 10; do docker exec "$D" pgrep -f 'rtu1.xml' >/dev/null 2>&1 || { gone=1; break; }; sleep 0.5; done
  [ $gone = 1 ] && echo "ok:   $mode: SIGTERM ended an RTU blocked waiting for a grant" || { echo "FAIL: $mode: an RTU blocked waiting for a grant ignored SIGTERM for 5 s"; rc=1; }
  docker exec "$D" sh -c 'pkill -CONT -f "ferrofire run"; pkill -TERM ferrofire; sleep 1; pkill -KILL ferrofire' >/dev/null 2>&1 || true
  down "$mode"
}
# dead MODE CORE: the physics in real time (physics-rt.json); fdcheck.py then stops (stall) or kill -9s (kill) rtu1
dead() {
  up rtu1.json rtu2.json realtime physics-rt.json "${CORE:-$2}"; judge "$1"; down "$1"
}
fd plain rtu1.json rtu2.json realtime
fd delay rtu1-delay.json rtu2.json realtime physics-rt.json
# RTUs that fall behind the wall clock must not lose a command or hold it back (ferrofire-o2so)
fd behind rtu1-delay.json rtu2.json realtime physics-rt.json
# pace latest: the RTUs must not hold the physics back (spec, "Spike result": event triggered, an input delay ferrofire sets itself)
fd latest rtu1-latest.json rtu2-latest.json latest
# a dead RTU must not stop a real-time physics (ferrofire-k9n)
dead stall zmq
dead kill tcp
[ $rc = 0 ] && echo "HELICS PASS" || { echo "HELICS FAIL (see $OUT)"; exit 1; }
