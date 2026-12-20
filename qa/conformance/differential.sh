#!/bin/sh
# SPEC 8 differential: one probe against the stock oracle (ffc-stock-2026.11.03:22.04) or ours, transcript to stdout.
# usage: qa/conformance/differential.sh PROTO stock|rust [diff|big|...]     (qa/conformance/<PROTO>/probe_diff.py, diff-server.xml)
#   rust: FF_BIN=path to a linux ferrofire binary (default target-linux/debug/ferrofire); it is docker-cp'd into a stock-image container.
# TRACE=file also saves the probe trace. Compare: differential.sh dnp3 stock > stock.txt; differential.sh dnp3 rust > rust.txt; diff stock.txt rust.txt  (or: make diff-dnp3)
# Containers ff-diff-$set-dut and ff-diff-$set-peers only; they are the only ones removed.
set -eu
proto=${1:?usage: differential.sh PROTO stock|rust}; who=${2:?stock|rust}; set=${3:-diff}   # set: diff (probe_diff.py, diff-server.xml) or big (probe_big.py, diff-big-server.xml)
cfg=diff-server.xml; [ "$set" = diff ] || cfg=diff-$set-server.xml
here=$(cd "$(dirname "$0")" && pwd)
[ -f "$here/$proto/$cfg" ] || cfg=diff-server.xml   # a set without a config of its own uses the protocol default
[ "$proto/$set" != modbus/q4 ] || cfg=diff-edges-server.xml
case $proto/$set in dnp3/nack|dnp3/nopv) cfg=diff-prov-server.xml ;; esac
root=$(cd "$here/../.." && pwd)
DOCKER_HOST=${DOCKER_HOST:-unix://$HOME/.docker/run/docker.sock}; export DOCKER_HOST
STOCK_IMAGE=${STOCK_IMAGE:-ffc-stock-2026.11.03:22.04}
cleanup() { docker rm -f ff-diff-$set-dut ff-diff-$set-peers >/dev/null 2>&1 || true; }
cleanup; trap cleanup EXIT
docker run -d --name ff-diff-$set-dut $STOCK_IMAGE sleep 900 >/dev/null   # removed on exit; a serial run is slower than 300 s
docker cp "$here/$proto/$cfg" ff-diff-$set-dut:/tmp/cfg.xml
# SERIAL=listen:PORT (a server DUT) or connect:PORT (a client DUT): the DUT's <endpoint> tcp://127.0.0.1:PORT becomes the serial port
# /tmp/ttyFF, a pty that stock/ptyrelay.py joins to TCP PORT, so the peers and the capture are those of the TCP run (ww-8k4). The relay
# models a line of SERIAL_LINE (default 9600-8N1): paced, and corrupted when the device's port settings differ; the transcript ends
# with the device's settings, `# serial line: 9600 8N1 flow=none raw` (ww-y51).
if [ -n "${SERIAL:-}" ]; then
  docker cp "$here/stock/ptyrelay.py" ff-diff-$set-dut:/tmp/ptyrelay.py
  docker exec -d ff-diff-$set-dut sh -c "python3 /tmp/ptyrelay.py ${SERIAL%%:*} ${SERIAL#*:} /tmp/ttyFF ${SERIAL_LINE:-9600-8N1} > /tmp/ptyrelay.out 2>&1"
  docker exec ff-diff-$set-dut sh -c 'for i in $(seq 50); do [ -e /tmp/ttyFF ] && exit 0; sleep 0.1; done; echo "no /tmp/ttyFF" >&2; exit 1'
  docker exec ff-diff-$set-dut sed -i "s|tcp://127.0.0.1:${SERIAL#*:}<|/tmp/ttyFF<|" /tmp/cfg.xml
fi
# UDP=PORT (DNP3, ww-8l7): the DUT's <endpoint> tcp://127.0.0.1:PORT becomes udp://127.0.0.1:PORT and the probe sends datagrams.
# Ours only: stock bennu has no UDP endpoint, so the comparison is with the stock TCP transcript.
if [ -n "${UDP:-}" ]; then
  docker exec ff-diff-$set-dut sed -i "s|tcp://127.0.0.1:${UDP}<|udp://127.0.0.1:${UDP}<|" /tmp/cfg.xml
fi
case $who in
  stock) docker exec -d ff-diff-$set-dut sh -c 'cd /tmp && LD_LIBRARY_PATH=/usr/local/lib bennu-field-device --f /tmp/cfg.xml > /tmp/dut.out 2>&1' ;;
  rust)  docker cp "${FF_BIN:-$root/target-linux/debug/ferrofire}" ff-diff-$set-dut:/usr/local/bin/ferrofire
         docker exec -d ff-diff-$set-dut sh -c 'cd /tmp && ferrofire field-device --compat-startup --file /tmp/cfg.xml > /tmp/dut.out 2>&1' ;;
  *) echo "stock|rust" >&2; exit 2 ;;
esac
sleep 6
docker create --name ff-diff-$set-peers --network container:ff-diff-$set-dut -e SERIAL="${SERIAL:-}" -e SERIAL_LINE="${SERIAL_LINE:-}" -e UDP="${UDP:-}" ferrofire-testpeers python3 /conformance/probe_$set.py >/dev/null
docker cp "$here/$proto" ff-diff-$set-peers:/conformance
# probe lines starting "#T " are the machine-readable trace (replayed by the Rust golden test); the rest is the transcript
docker start -a ff-diff-$set-peers | awk -v t="${TRACE:-/dev/null}" '/^#T /{print substr($0,4) > t; next} {print}'
# a serial run ends the transcript with the device's port settings, and prints what the relay said (match or mismatch) to stderr
if [ -n "${SERIAL:-}" ]; then
  echo "# serial line: $(docker exec ff-diff-$set-dut cat /tmp/ptyrelay.line 2>/dev/null)"
  docker exec ff-diff-$set-dut cat /tmp/ptyrelay.out >&2
fi
# LOGS=file also saves the device's event log (the *.log files in its cwd)
if [ -n "${LOGS:-}" ]; then
  docker exec ff-diff-$set-dut sh -c 'cat /tmp/*.log' >"$LOGS" 2>&1 || true
fi
# NOTE: runs must not overlap (not even the diff and big sets): both devices join the multicast group 239.0.0.1:40000 on the
# same bridge, so one probe's publishes land on the other device.
