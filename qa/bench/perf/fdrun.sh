#!/bin/bash
# fdrun.sh CFGDIR [SECS] [BIN]: provider (ferrofire run) + field device (ferrofire field-device) in this container, real-time paced.
# prints CPU seconds of each over SECS wall seconds after a 4 s warm-up, and the device's UDP datagrams in / rcvbuf errors.
D=$1; S=${2:-12}; F=${3:-target-linux/release/ferrofire}; T=$(mktemp -d)
$F run $D/model.yaml --server tcp://0.0.0.0:5555 >$T/prov.log 2>&1 & P=$!
sleep 1
$F field-device --file $D/rtu-1.xml >$T/fd.log 2>&1 & Q=$!
sleep 4
HZ=$(getconf CLK_TCK)
cpu() { awk -v hz="$HZ" '{print ($14+$15)/hz}' /proc/"$1"/stat; }
udp() { awk '/^Udp:/ && !h {h=1; next} /^Udp:/ {print $2, $6}' /proc/net/snmp; }
p0=$(cpu $P); q0=$(cpu $Q); read -ra u0 <<<"$(udp)"
sleep $S
p1=$(cpu $P); q1=$(cpu $Q); read -ra u1 <<<"$(udp)"
kill -0 $P $Q || { echo DEAD; tail -5 $T/prov.log $T/fd.log; }
echo "$D secs=$S provider_cpu_s=$(echo "$p1 $p0" | awk '{print $1-$2}') device_cpu_s=$(echo "$q1 $q0" | awk '{print $1-$2}') dgrams_in=$((${u1[0]}-${u0[0]})) rcvbuf_err=$((${u1[1]}-${u0[1]}))"
kill $P $Q; wait 2>/dev/null
