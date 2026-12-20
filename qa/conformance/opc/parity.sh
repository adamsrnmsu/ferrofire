#!/bin/sh
# make opc-parity: the pinned Python gateway (opcua_gateway.py) and `ferrofire opc` read and write the same fake RTUs with the two real range
# configs (tests/fixtures/opc/, copies of injects/opc_gateway.json), and an asyncua client compares every node (docs/opc-gateway-parity.md).
# Two containers, one for each gateway, each with its own copy of the fake RTUs (ferrofire field-devices) on the config's addresses
# 10.1.1.101 and .102 (loopback aliases: the configs run unchanged). No network is created: nothing is shared, and a docker network on
# 10.1.1.0/24 would clash with any other 10.1.x network on the host. Both containers are removed on exit, also on failure.
# The Python gateway is not part of this repository (other licence). Give it with PY_GATEWAY=<opcua_gateway.py>, or RANGE=<phenix-waterway-range
# checkout> and the script reads it from commit 7d63f66^ (the last one before the range swapped to ferrofire opc).
# env: PY_GATEWAY or RANGE (one is required), FF_BIN (default target-linux/debug/ferrofire, built by make dut),
#      CLIENT_IMAGE (default python:3.12-slim), PAR_SECS (the read window, default 60), PAR_CONFIGS (default both fixtures), PAR_OUT=<dir> keeps the raw samples
set -eu
here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
CLI=${CLIENT_IMAGE:-python:3.12-slim}
PIN_SHA=${PIN_SHA:-}   # sha256 of the pinned file, printed below; set it to make a different file an error
tmp=$(mktemp -d)
rmc() { docker rm -f ff-par-py ff-par-ff >/dev/null 2>&1 || true; }
trap 'rmc; rm -rf "$tmp"' EXIT
if [ -z "${PY_GATEWAY:-}" ]; then
  [ -n "${RANGE:-}" ] || { echo "opc-parity: set PY_GATEWAY=<opcua_gateway.py> or RANGE=<phenix-waterway-range checkout>" >&2; exit 2; }
  git -C "$RANGE" show 7d63f66^:images/overlays/opc-arm64/opt/opcua-gateway/opcua_gateway.py > "$tmp/opcua_gateway.py" ||
    { echo "opc-parity: cannot read opcua_gateway.py at 7d63f66^ in $RANGE" >&2; exit 2; }
  PY_GATEWAY=$tmp/opcua_gateway.py
fi
[ -f "$PY_GATEWAY" ] || { echo "opc-parity: no such file: $PY_GATEWAY" >&2; exit 2; }
[ -f "$FF_BIN" ] || { echo "opc-parity: no ferrofire binary at $FF_BIN (make dut)" >&2; exit 2; }
sha=$(shasum -a 256 "$PY_GATEWAY" | cut -d' ' -f1)
echo "python gateway: $PY_GATEWAY sha256 $sha"
[ -z "$PIN_SHA" ] || [ "$PIN_SHA" = "$sha" ] || { echo "opc-parity: sha256 differs from PIN_SHA" >&2; exit 2; }
rmc
for c in py ff; do
  opc_box ff-par-$c "$CLI" --cap-add NET_ADMIN
  docker exec ff-par-$c sh -c 'mkdir /w && export DEBIAN_FRONTEND=noninteractive && apt-get update -qq && apt-get install -y -qq iproute2' >/dev/null 2>&1
  for f in rtu.sh inner.sh parity.py; do docker cp "$here/$f" ff-par-$c:/w/$f; done
done
docker cp "$PY_GATEWAY" ff-par-py:/w/opcua_gateway.py
opc_pip ff-par-py asyncua==2.1.0 pymodbus==3.16.2 dnp3py==0.6.0
opc_pip ff-par-ff asyncua==2.1.0
rc=0
for name in ${PAR_CONFIGS:-waterway-dnp3 pump-station-modbus}; do
  echo "=== $name"
  cfg=$here/../../../tests/fixtures/opc/$name.json
  mkdir -p "$tmp/$name"
  python3 -I "$here/parity.py" rtu "$cfg" "$tmp/$name"
  for c in py ff; do
    docker cp "$cfg" ff-par-$c:/w/cfg.json
    for x in "$tmp/$name"/*.xml; do docker cp "$x" ff-par-$c:/w/; done
  done
  docker exec -e PAR_SECS="${PAR_SECS:-60}" ff-par-py sh /w/inner.sh py > "$tmp/$name.py.log" 2>&1 & p1=$!
  docker exec -e PAR_SECS="${PAR_SECS:-60}" ff-par-ff sh /w/inner.sh ff > "$tmp/$name.ff.log" 2>&1 & p2=$!
  ok=1
  wait $p1 || ok=0
  wait $p2 || ok=0
  if [ $ok = 0 ]; then echo "--- python side"; cat "$tmp/$name.py.log"; echo "--- ferrofire side"; cat "$tmp/$name.ff.log"; rc=1; continue; fi
  docker cp ff-par-py:/w/out.json "$tmp/$name/py.json"
  docker cp ff-par-ff:/w/out.json "$tmp/$name/ff.json"
  [ -z "${PAR_OUT:-}" ] || { mkdir -p "$PAR_OUT"; cp "$tmp/$name/py.json" "$PAR_OUT/$name.py.json"; cp "$tmp/$name/ff.json" "$PAR_OUT/$name.ff.json"; }
  python3 -I "$here/parity.py" compare "$cfg" "$tmp/$name/py.json" "$tmp/$name/ff.json" || rc=1
done
exit $rc
