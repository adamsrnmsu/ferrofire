#!/bin/sh
# export34.sh [OUT]: the IEEE 34 node feeder file (load model 1), tests/fixtures/feeder/ieee34.feeder.json by default (committed).
# Master: 34Bus/ieee34Mod2.dss of dss-extensions/electricdss-tst at the commit qa/bench/ieee8500/fetch.sh pins; the case is cloned
# into target/ieee34 (git-ignored). Mod2 puts each distributed load at the middle of its line.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-tests/fixtures/feeder/ieee34.feeder.json}
sha=$(sed -n 's/^SHA=//p' "$root/qa/bench/ieee8500/fetch.sh")
url=$(sed -n 's/^URL=//p' "$root/qa/bench/ieee8500/fetch.sh")
cases=Version8/Distrib/IEEETestCases
tst=$root/target/ieee34/tst
if [ "$(git -C "$tst" rev-parse HEAD 2>/dev/null)" != "$sha" ]; then
  rm -rf "$tst"
  git clone --quiet --filter=blob:none --no-checkout "$url" "$tst"
  git -C "$tst" sparse-checkout set --no-cone "/$cases/34Bus" "/$cases/IEEELineCodes.DSS"
  git -C "$tst" checkout --quiet "$sha"
fi
docker run --rm --platform linux/arm64 -v "$root:/src" -w /src ff-physics:22.04 \
  python3 tools/dss-export/export.py "target/ieee34/tst/$cases/34Bus/ieee34Mod2.dss" "$out" --load-model1
