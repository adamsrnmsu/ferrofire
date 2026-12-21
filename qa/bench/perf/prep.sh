#!/bin/sh
# prep.sh: make the bench data in $PERF_DATA (default target/perf). Run on the host (needs python3), once.
# case300.py comes from `make golden` (target/golden, or $GOLDEN). The field device configs talk to 127.0.0.1, so one container can run both sides.
set -eu
cd "$(dirname "$0")/../../.."
D=${PERF_DATA:-target/perf}
mkdir -p "$D/cases" "$D/fd"
cp "${GOLDEN:-target/golden}/case300.py" "$D/cases/"
python3 qa/bench/gen_grid.py "$D/grid" --rtus 1
python3 qa/bench/maxrate/gen.py M 1 10 10 "$D/fd/M"
python3 qa/bench/maxrate/gen.py L 1 100 100 "$D/fd/L"
python3 qa/bench/maxrate/gen.py G 1 50 50 "$D/fd/G"
for f in "$D"/fd/*/rtu-1.xml; do perl -pi -e 's#tcp://provider:5555#tcp://127.0.0.1:5555#' "$f"; done
