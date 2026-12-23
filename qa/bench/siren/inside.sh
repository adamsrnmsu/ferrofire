#!/bin/sh
# Runs in the ff-physics container (run.sh): ferrofire on data/models/soap.yaml, bennu's own pybennu-siren on a software LabJack, check.py.
set -u
IP=$(hostname -i | awk '{print $1}')
mkdir -p /tmp/siren /tmp/hil /out; cd /tmp/siren || exit 1
sed "s/@IP@/$IP/; /device_polling_time/s/0\.5/${POLL:-0.5}/" /siren/siren.json > siren.json; cp /siren/s7-labjack.json .
echo 1 > /tmp/hil/FIO6; echo 4.2 > /tmp/hil/AIN0   # breaker closed, 84 MW: the first poll writes both, so start where the model is
ferrofire run /models/soap.yaml --server tcp://127.0.0.1:5555 --publish "udp://$IP;239.0.0.1:40000" --stamp-writes > /out/ferrofire.log 2>&1 &
sleep 2
PYTHONPATH=/siren/ljm_shim LJM_SHIM_DIR=/tmp/hil pybennu-siren -c siren.json > /out/siren.log 2>&1 &
IP=$IP python3 /siren/check.py; rc=$?
pkill -TERM pybennu-siren; pkill -TERM ferrofire; sleep 1
cp /tmp/hil/writes.log /out/writes.log 2>/dev/null
exit $rc
