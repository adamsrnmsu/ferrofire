#!/bin/sh
# inner.sh ROLE: inside one parity container. Starts the fake RTUs of /w/cfg.json on their own addresses, then the gateway (ROLE py: the Python
# one, ff: ferrofire opc), then runs `parity.py run`, and stops all of them. Each container is its own network namespace with its own copy of
# the RTUs, so the two gateways run at the same time and DNP3's one-master limit does not matter.
set -eu
cd /w
ip route replace local 10.1.1.0/24 dev lo   # the config's RTU addresses (10.1.1.101, .102) are local to this container
python3 -I parity.py rtus cfg.json > rtus.txt
stop() { while read -r n ip; do sh rtu.sh stop "$n" 2>/dev/null || true; done < rtus.txt; kill "$(cat gw.pid)" 2>/dev/null || true; }
trap stop EXIT
while read -r n ip; do sh rtu.sh start "$n" "$ip"; done < rtus.txt
sleep 1
if [ "$1" = py ]; then setsid python3 -I opcua_gateway.py --config cfg.json >gw.out 2>&1 </dev/null & else setsid ferrofire opc --config cfg.json >gw.out 2>&1 </dev/null & fi
echo $! >gw.pid
rc=0
python3 -I parity.py run cfg.json out.json || rc=1
[ $rc = 0 ] || { echo "--- gateway log"; tail -20 gw.out; for f in rtu-*.out; do echo "--- $f"; tail -5 "$f"; done; }
exit $rc
