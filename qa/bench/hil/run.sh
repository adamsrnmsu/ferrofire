#!/bin/sh
# make hil-arduino-fake: the loopback check against the software fake (qa/bench/hil/fake_unoq.py), all on 127.0.0.1 inside ff-hil-* containers.
#   0. the server's unit tests.
#   1. ferrofire (release build) and the check in one container with the fake: must pass.
#   2. ferrofire in its own container, the check in a third (--ferrofire-host): the Jetson's shape, must pass.
#   3. a fake whose DAC is 5 % or 3 % of span off: the check must fail with "A2 never came within" (negative controls).
#   4. the 3 % fake with --pwm (5 % band): must pass.
# env: FF_BIN (default target-linux/release/ferrofire) IMAGE (ff-physics:22.04, needs pyzmq) OUT (default target/hil-arduino)
set -eu
# a leg that fails must stop the run: tee would hide its exit status, so the legs write a file and print it
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..
FF_BIN=${FF_BIN:-$root/target-linux/release/ferrofire}; IMAGE=${IMAGE:-ff-physics:22.04}; OUT=${OUT:-$root/target/hil-arduino}
[ -x "$FF_BIN" ] || { echo "no $FF_BIN: build it (cargo build --release in ff-rust:22.04) or set FF_BIN" >&2; exit 2; }
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd); FF_BIN=$(cd "$(dirname "$FF_BIN")" && pwd)/$(basename "$FF_BIN")
mounts="-v $root:/src:ro -v $FF_BIN:/usr/local/bin/ferrofire:ro"
cleanup() { docker rm -f ff-hil-fake ff-hil-ff >/dev/null 2>&1 || true; }
trap cleanup EXIT; cleanup
fake() {
  docker run -d --name ff-hil-fake $mounts "$IMAGE" python3 -B /src/qa/bench/hil/fake_unoq.py "$@" >/dev/null
  for _ in $(seq 50); do  # poll the port rather than sleep
    docker exec ff-hil-fake python3 -c "import socket; socket.create_connection(('127.0.0.1', 5020), 1)" 2>/dev/null && return
    sleep 0.2
  done
  echo "the fake never listened on 5020" >&2; exit 1
}
check() { docker run --rm --network container:ff-hil-fake $mounts "$IMAGE" python3 -B /src/qa/bench/hil/arduino_check.py --uno 127.0.0.1:5020 --ferrofire-bin /usr/local/bin/ferrofire "$@"; }

echo "== 0. the server's map and watchdog (qa/bench/hil/test_unoq.py)"
docker run --rm $mounts "$IMAGE" sh -c 'cd /src && python3 -B -m unittest qa/bench/hil/test_unoq.py'
echo "== 1. ferrofire and the check in one container, fake on 127.0.0.1"
fake
docker run --rm --network container:ff-hil-fake $mounts "$IMAGE" python3 -B /src/qa/bench/hil/arduino_check.py --uno 127.0.0.1:5020 --ferrofire-bin /usr/local/bin/ferrofire > "$OUT/local.txt" || { cat "$OUT/local.txt"; exit 1; }
cat "$OUT/local.txt"
echo "== 2. ferrofire in another container, the check on its REP port"
docker run -d --name ff-hil-ff --network container:ff-hil-fake $mounts "$IMAGE" ferrofire run /src/data/models/hil-loopback.yaml >/dev/null  # the check waits up to 15 s for it
docker run --rm --network container:ff-hil-fake $mounts "$IMAGE" python3 -B /src/qa/bench/hil/arduino_check.py --uno 127.0.0.1:5020 --ferrofire-host 127.0.0.1 > "$OUT/remote.txt" || { cat "$OUT/remote.txt"; exit 1; }
cat "$OUT/remote.txt"
cleanup
# a control must fail for the stated reason: a ferrofire that never started also exits 1
control() {  # name, expected FAIL text, fake args
  name=$1; want=$2; shift 2
  cleanup; fake "$@"
  rc=0; check --reps 1 --toggles 10 > "$OUT/$name.txt" || rc=$?
  cat "$OUT/$name.txt"
  [ "$rc" = 1 ] && grep -q "FAIL: .*$want" "$OUT/$name.txt" || { echo "negative control $name: exit $rc, expected 1 with 'FAIL: $want'" >&2; exit 1; }
}
echo "== 3. negative controls: a DAC 5 % and 3 % of span off must fail the 2 % band"
control broken "A2 never came within" --dac-off-pct 5
control broken3 "A2 never came within" --dac-off-pct 3
echo "== 4. the same 3 % off passes the PWM fallback's 5 % band"
cleanup; fake --dac-off-pct 3
check --pwm --reps 1 --toggles 10 > "$OUT/pwm3.txt" || { cat "$OUT/pwm3.txt"; exit 1; }
cat "$OUT/pwm3.txt"
echo "negative controls failed the broken DACs for the right reason; the 5 % band passed the 3 % offset"
