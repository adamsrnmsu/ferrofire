#!/bin/sh
# run.sh: make ieee8500-baseline. Fetch the feeders, run baseline.py in a fresh ff-physics container, write the markdown.
# env: SECONDS_RUN (600, the 8500 loop; the smaller feeders run min(that, 60)) DT (0.05) IMAGE (ff-physics:22.04)
#      DATA (target/ieee8500) OUT (target/ieee8500-out) MD (docs/bench/results/ieee8500-baseline.md)
#      ONLY=name runs just that one (8500-stock, 8500, 8500-unbal, 123, 13) and keeps the others' json in OUT
set -eu
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..
SECONDS_RUN=${SECONDS_RUN:-600}; DT=${DT:-0.05}; IMAGE=${IMAGE:-ff-physics:22.04}
DATA=${DATA:-$root/target/ieee8500}; OUT=${OUT:-$root/target/ieee8500-out}; MD=${MD:-$root/docs/bench/results/ieee8500-baseline.md}
small=$SECONDS_RUN; if [ "$small" -gt 60 ]; then small=60; fi
sh "$here/fetch.sh" "$DATA"
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$root/qa/bench/physics"
mkdir -p "$OUT"; if [ -z "${ONLY:-}" ]; then rm -f "$OUT"/*.json; fi; DATA=$(cd "$DATA" && pwd); OUT=$(cd "$OUT" && pwd)
c=ff-ieee8500-baseline; docker rm -f $c >/dev/null 2>&1 || true
docker run -d --name $c "$IMAGE" sleep 7200 >/dev/null
trap 'docker rm -f $c >/dev/null 2>&1 || true' EXIT
docker cp "$DATA/IEEETestCases" $c:/feeder; docker cp "$here" $c:/b
run() {   # name master seconds [extra flags]
  n=$1; m=$2; s=$3; shift 3
  if [ -n "${ONLY:-}" ] && [ "$ONLY" != "$n" ]; then return 0; fi
  docker exec $c python3 /b/baseline.py --feeder "$m" --seconds "$s" --dt "$DT" --out "/out/$n.json" "$@" > "$OUT/$n.log" 2>&1 || true
  docker cp $c:/out/$n.json "$OUT/$n.json" 2>/dev/null || true
  tail -n 3 "$OUT/$n.log" | cut -c1-200
}
docker exec $c mkdir -p /out
run 8500-stock /feeder/8500-Node/Master.dss 1
run 8500 /feeder/8500-Node/Master.dss "$SECONDS_RUN" --shim
run 8500-unbal /feeder/8500-Node/Master-unbal.dss "$SECONDS_RUN" --shim   # the file ferrofire's feeder is exported from (2,354 load pieces)
run 123 /feeder/123Bus/IEEE123Master.dss "$small"
run 13 /feeder/13Bus/IEEE13Nodeckt.dss "$small"
cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
HOST="$cpu, $(sysctl -n hw.ncpu 2>/dev/null || echo ?) cores, macOS $(sw_vers -productVersion 2>/dev/null || uname -r); benchmark ran in a linux/arm64 container ($(docker info --format '{{.OperatingSystem}}, {{.NCPU}} CPUs, {{.MemTotal}} B' 2>/dev/null))" \
SHA=$(cat "$DATA/.sha") python3 "$here/report.py" "$OUT" "$MD"
