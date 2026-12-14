#!/bin/sh
# make opc-e2e: ferrofire opc (the DUT) over a fake RTU (ferrofire Modbus server), driven by asyncua 2.1.0 (the range pin) in python:3.12-slim.
# Three containers on one private network, all removed on exit (also on failure). Phase 1 of client.py runs the checks, then the RTU
# stops, then phase 2 checks that the nodes turn Bad. Exit 0 only if every check printed PASS.
# env: FF_BIN (default target-linux/debug/ferrofire, built by make dut), RTU_IMAGE (default ubuntu:22.04, glibc of the build image),
#      CLIENT_IMAGE (default python:3.12-slim)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
IMG=${RTU_IMAGE:-ubuntu:22.04}; CLI=${CLIENT_IMAGE:-python:3.12-slim}
tmp=$(mktemp -d)
cleanup() { docker rm -f ff-opc-rtu ff-opc-dut ff-opc-client >/dev/null 2>&1; docker network rm ff-opc-net >/dev/null 2>&1 || true; }
cleanup; trap 'cleanup; rm -rf "$tmp"' EXIT
docker network create ff-opc-net >/dev/null
for c in rtu dut; do opc_box ff-opc-$c "$IMG" --network ff-opc-net; done
docker run -d --name ff-opc-client --network ff-opc-net "$CLI" sleep 900 >/dev/null
docker cp "$here/rtu.xml" ff-opc-rtu:/tmp/rtu.xml
# the modbus client wants an address, not a name: RTU_IP in gateway.json becomes the RTU's
rtu_ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "ff-opc-net").IPAddress}}' ff-opc-rtu)
sed "s/RTU_IP/$rtu_ip/" "$here/gateway.json" > "$tmp/gateway.json"
docker cp "$tmp/gateway.json" ff-opc-dut:/tmp/gateway.json
docker exec -d ff-opc-rtu sh -c 'ferrofire field-device --file /tmp/rtu.xml > /tmp/rtu.out 2>&1'
docker exec -d ff-opc-dut sh -c 'ferrofire opc --config /tmp/gateway.json > /tmp/opc.out 2>&1'
opc_pip ff-opc-client asyncua==2.1.0
docker cp "$here/client.py" ff-opc-client:/tmp/client.py
docker cp "$tmp/gateway.json" ff-opc-client:/tmp/gateway.json
rc=0
docker exec ff-opc-client python /tmp/client.py 1 || rc=1
docker stop -t 1 ff-opc-rtu >/dev/null
docker exec ff-opc-client python /tmp/client.py 2 || rc=1
if [ "$rc" != 0 ]; then echo "--- dut log"; docker exec ff-opc-dut tail -30 /tmp/opc.out; echo "--- rtu log"; docker cp ff-opc-rtu:/tmp/rtu.out - | tail -10; fi
exit $rc
