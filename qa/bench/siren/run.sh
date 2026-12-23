#!/bin/sh
# make siren-check: bennu's pybennu-siren, unchanged, against ferrofire as its power provider (docs/siren.md).
# env: FF_BIN (target-linux/release/ferrofire), IMAGE (ff-physics:22.04), OUT (target/siren), SAMPLES (30; 300 for the numbers in docs/siren.md),
#      POLL (0.5; Siren's device_polling_time in s),
#      PFX (container name prefix, ff-siren). Only the container <PFX>-run is created.
set -eu
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..
FF_BIN=${FF_BIN:-$root/target-linux/release/ferrofire}; IMAGE=${IMAGE:-ff-physics:22.04}; OUT=${OUT:-$root/target/siren}
[ -x "$FF_BIN" ] || { echo "no $FF_BIN: cargo build --release --bin ferrofire (make siren-check does it)" >&2; exit 2; }
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$root/qa/bench/physics"
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd); rm -f "$OUT"/*
docker rm -f "${PFX:-ff-siren}-run" >/dev/null 2>&1 || true
rc=0
docker run --rm --name "${PFX:-ff-siren}-run" -e SAMPLES="${SAMPLES:-30}" -e POLL="${POLL:-0.5}" -e PYTHONDONTWRITEBYTECODE=1 \
  -v "$here:/siren:ro" -v "$root/data/models:/models:ro" -v "$FF_BIN:/usr/local/bin/ferrofire:ro" -v "$OUT:/out" \
  "$IMAGE" sh /siren/inside.sh > "$OUT/check.txt" 2>&1 || rc=$?
cat "$OUT/check.txt"
[ $rc = 0 ] && echo "SIREN PASS" || { echo "SIREN FAIL (see $OUT)"; exit 1; }
