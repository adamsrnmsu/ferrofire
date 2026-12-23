#!/bin/sh
# feeder.sh: make ieee8500. Run the #[ignore] 8500 tests, `ferrofire check` and `ferrofire bench` on data/models/ieee8500.yaml in the
# ff-rust container (release build), then write docs/bench/results/ieee8500-feeder.md next to the bennu baseline.
# env: TARGET_VOLUME (1; 0 = bind-mounted target-linux) CARGO_JOBS (4, rustc jobs per container: ww-183) SECONDS_RUN (30, the bench's steady class) OUT (target/ieee8500-out) MD (docs/bench/results/ieee8500-feeder.md)
set -eu
here=$(cd "$(dirname "$0")" && pwd); root=$here/../../..; cd "$root"
SECONDS_RUN=${SECONDS_RUN:-30}; OUT=${OUT:-target/ieee8500-out}; MD=${MD:-docs/bench/results/ieee8500-feeder.md}
vol=""; [ "${TARGET_VOLUME:-1}" = 0 ] || vol="-v $(tools/target-volume.sh):/src/target-linux"  # ferrofire-649; the binary runs in the same container
IN="docker run --rm --platform linux/arm64 -v $PWD:/src $vol -w /src -e CARGO_TARGET_DIR=/src/target-linux -e CARGO_BUILD_JOBS=${CARGO_JOBS:-4} ff-rust:22.04"
mkdir -p "$OUT"
$IN cargo test --release --test it_misc feeder:: -- --ignored 8500 --nocapture > "$OUT/feeder-tests.txt" 2>&1 || { tail -30 "$OUT/feeder-tests.txt"; exit 1; }
$IN cargo build --release --bin ferrofire
$IN ./target-linux/release/ferrofire check data/models/ieee8500.yaml --steps 0 2> "$OUT/feeder-check.txt" > /dev/null
$IN ./target-linux/release/ferrofire bench data/models/ieee8500.yaml --seconds "$SECONDS_RUN" --json > "$OUT/feeder-bench.json" || true
cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
HOST="$cpu, $(sysctl -n hw.ncpu 2>/dev/null || echo ?) cores, macOS $(sw_vers -productVersion 2>/dev/null || uname -r); ferrofire ran in a linux/arm64 container ($(docker info --format '{{.OperatingSystem}}, {{.NCPU}} CPUs, {{.MemTotal}} B' 2>/dev/null))" \
LOADAVG="$(uptime | sed 's/.*load averages*: //')" SECONDS_RUN=$SECONDS_RUN python3 "$here/feeder_report.py" "$OUT" "$MD"
