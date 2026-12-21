#!/bin/bash
# suite.sh BIN_DIR: one pass over every bench. Prints "B name seconds" and "FD cfg ..." lines.
# BIN_DIR holds perfbench and ferrofire. Run it in the ff-rust container from the repo root (make perf does this).
# PERF_DATA (default target/perf) holds the cases and configs made by prep.sh.
set -u
BIN=$1; D=${PERF_DATA:-target/perf}; HERE=$(cd "$(dirname "$0")" && pwd)
H=$BIN/perfbench; C=$D/cases; M=data/models
run() {
  name=$1; shift; f=$2
  [ -e "$f" ] || [ "$1" = ring ] || [ "$1" = ringsf ] || [ "$1" = fdrecv ] || { echo "B $name skipped (no $f)"; return; }
  out=$($H "$@" 2>&1 | grep -E "^(pf|pfq|dcpf|dcopf|n1|n1x|report|pv|ptdf|tick|ring|ringsf|pub|fdrecv) " | tail -1)
  [ -n "$out" ] || { echo "B $name FAILED (run $H $* by hand)"; return; }
  echo "B $name $(echo "$out" | sed -E 's/.* total ([0-9.]+)s.*/\1/')"
}
run pf300        pf     $C/case300.py 1000
run pfq300       pfq    $C/case300.py 300
run dcpf300      dcpf   $C/case300.py 6000
run dcopf300     dcopf  $C/case300.py 500
run report300    report $C/case300.py 300
run ptdf300      ptdf   $C/case300.py 3000
run pv300        pv     $C/case300.py 8
run n1_300_1thr  n1     $C/case300.py 1
run n1_300_all   n1x    $C/case300.py 8
run ring200      ring   x 12000
run ring200sf    ringsf x 4000
run pub8500      pub    $M/ieee8500.yaml 1500
run pubsoap300   pub    $M/soap.yaml 2000
run pubgrid250   pub    $D/grid/R1/model.yaml 1500
run pubieee9     pub    $M/ieee9.yaml 60000
run publockdam   pub    $M/lock-and-dam.yaml 200000
run fdrecv       fdrecv x 20000
for c in M L G; do $HERE/fdrun.sh $D/fd/$c 20 $BIN/ferrofire | sed "s#^#FD #"; done
