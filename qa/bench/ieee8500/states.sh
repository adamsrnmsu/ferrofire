#!/bin/sh
# states.sh: make ieee8500-states. ferrofire's 8500 after 600 s with controls on (release build, ff-rust), then states.py
# (ff-physics) sets it beside stock-controls OpenDSS and the fixture state. Needs make ieee8500-export.
# env: TARGET_VOLUME (1; 0 = bind-mounted target-linux) CARGO_JOBS (4) MD (docs/bench/results/ieee8500-states-<today>.md)
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd); cd "$root"
DATE=$(date +%Y-%m-%d); MD=${MD:-docs/bench/results/ieee8500-states-$DATE.md}
vol=""; [ "${TARGET_VOLUME:-1}" = 0 ] || vol="-v $(tools/target-volume.sh):/src/target-linux"
mkdir -p target/ieee8500-out
docker run --rm --platform linux/arm64 -v "$root:/src" $vol -w /src -e CARGO_TARGET_DIR=/src/target-linux \
  -e CARGO_BUILD_JOBS="${CARGO_JOBS:-4}" ff-rust:22.04 sh -c 'cargo build --release --bin ferrofire &&
  ./target-linux/release/ferrofire check data/models/ieee8500.yaml --steps 12000 > target/ieee8500-out/states-ferrofire.txt'
docker run --rm --platform linux/arm64 -v "$root:/src" -w /src -e DATE="$DATE" -e SHA="$(cat target/ieee8500/.sha)" \
  ff-physics:22.04 python3 -B qa/bench/ieee8500/states.py "$MD"
