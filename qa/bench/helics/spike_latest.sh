#!/bin/sh
# The `latest` spike (Task 6, bead ferrofire-rjf.6): which HELICS federate shape lets a field device send commands and read values
# without holding a lockstep physics federate (period 0.1) back to real time? sh qa/bench/helics/spike_latest.sh [CANDIDATE...]
# Candidates: realtime (the baseline, must FAIL the speed check), evt (1: event_triggered, requests HELICS_TIME_MAXTIME), evtin and
# evtout (3: evt plus input_delay or output_delay 0.1), pair (2: observer plus source-only). Each runs broker -f 3 (pair: 5), physics, rtu1 (with a 0.5 s delay filter), rtu2 in
# the ff-physics image (HELICS 3.6.1 wheel). env: IMAGE (ff-physics:22.04), SIM (simulated seconds, 20), FACTOR (speed needed, 3),
# OUT (target/helics-spike), PFX (ff-spike-<pid>, so two runs never share a container). Exit 1 if a candidate other than realtime and evt fails (realtime and evt are expected to, see the spec).
set -u
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..
IMAGE=${IMAGE:-ff-physics:22.04}; SIM=${SIM:-20}; FACTOR=${FACTOR:-3}; OUT=${OUT:-$root/target/helics-spike}
C=${PFX:-ff-spike-$$}-run
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
X() { docker exec -e LD_LIBRARY_PATH=/usr/local/lib "$C" "$@"; }
rc=0
[ $# -gt 0 ] || set -- realtime evt evtin evtout pair
for cand in "$@"; do
  case $cand in
    realtime) d1="period /helics/spike-rt-rtu1.json"; d2="period /helics/spike-rt-rtu2.json"; limit=$((SIM * 2 + 30)); n=3 ;;
    evt|evtin|evtout) d1="maxtime /helics/spike-$cand-rtu1.json"; d2="maxtime /helics/spike-$cand-rtu2.json"; limit=40; n=3 ;;
    pair)     d1="maxtime /helics/spike-obs-rtu1.json /helics/spike-out-rtu1.json"; d2="maxtime /helics/spike-obs-rtu2.json /helics/spike-out-rtu2.json"; limit=40; n=5 ;;
    *) echo "unknown candidate $cand" >&2; exit 2 ;;
  esac
  f=$OUT/$cand.txt; : > "$f"
  docker rm -f "$C" >/dev/null 2>&1 || true   # a fresh container (and broker) per candidate: a stale broker keeps old federates
  docker run -d --name "$C" "$IMAGE" sleep 900 >/dev/null; docker cp "$here/." "$C:/helics"
  docker exec -d "$C" sh -c "helics_broker -f $n --local_interface=127.0.0.1 > /tmp/broker.out 2>&1"; sleep 1
  X sh -c "timeout $limit python3 /helics/spike_latest.py device $d1 > /tmp/d1.txt 2>&1 &
           timeout $limit python3 /helics/spike_latest.py device $d2 > /tmp/d2.txt 2>&1 &
           timeout $limit python3 /helics/spike_latest.py physics $SIM > /tmp/p.txt 2>&1; wait" >/dev/null 2>&1
  for g in p d1 d2; do docker exec "$C" cat /tmp/$g.txt >> "$f" 2>/dev/null; done
  if docker exec -i -e LD_LIBRARY_PATH=/usr/local/lib "$C" python3 /helics/spike_latest.py judge "$cand" /dev/stdin $FACTOR < "$f"; then :; else case $cand in realtime|evt) ;; *) rc=1 ;; esac; fi
done
docker rm -f "$C" >/dev/null 2>&1
[ $rc = 0 ] && echo "SPIKE: every candidate other than realtime and evt passed" || echo "SPIKE: a candidate failed (see $OUT)"
exit $rc
