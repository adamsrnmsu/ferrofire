#!/bin/sh
# export_y.sh [OUT]: fetch the 8500 data, then have OpenDSS (in ff-physics:22.04) write its Y matrix to OUT
# (default target/ieee8500/Y.txt, git-ignored). `FF_Y8500=$PWD/target/ieee8500/Y.txt cargo test --release --test it_misc -- --ignored lu_feeder_scale`
# then runs the real-8500 row of docs/bench/results/lu-sparse-trial.md.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
sh "$root/qa/bench/ieee8500/fetch.sh" "$root/target/ieee8500"
out=${1:-$root/target/ieee8500/Y.txt}
docker run --rm --platform linux/arm64 -v "$root:/src" ff-physics:22.04 python3 /src/qa/bench/ieee8500/export_y.py \
  /src/target/ieee8500/IEEETestCases/8500-Node/Master-unbal.dss "/src/${out#"$root"/}"
echo "wrote $out"
