#!/bin/sh
# fetch.sh [DEST]: copy the IEEE 8500, 13 and 123 feeders from dss-extensions/electricdss-tst at a pinned commit into DEST
# (default target/ieee8500, git-ignored). The data is never committed. Re-running with the data in place is a no-op.
# Layout under DEST: IEEETestCases/{8500-Node,13Bus,123Bus,IEEELineCodes.DSS}; the 8500 entry point is
# IEEETestCases/8500-Node/Master.dss. Needs git and network on the first run.
set -eu
SHA=3b208397160213cae4a9e2d0a7d1aa3528ce26e1
URL=https://github.com/dss-extensions/electricdss-tst.git
DEST=${1:-$(cd "$(dirname "$0")/../../.." && pwd)/target/ieee8500}
STAMP=$DEST/.sha
[ "$(cat "$STAMP" 2>/dev/null)" = "$SHA" ] && [ -f "$DEST/IEEETestCases/8500-Node/Master.dss" ] && { echo "ieee8500 data present at $DEST ($SHA)"; exit 0; }
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
git clone --quiet --filter=blob:none --no-checkout "$URL" "$tmp/tst"
git -C "$tmp/tst" sparse-checkout set --no-cone /Version8/Distrib/IEEETestCases/8500-Node /Version8/Distrib/IEEETestCases/13Bus /Version8/Distrib/IEEETestCases/123Bus /Version8/Distrib/IEEETestCases/IEEELineCodes.DSS
git -C "$tmp/tst" checkout --quiet "$SHA"
mkdir -p "$DEST/IEEETestCases"
cp -R "$tmp/tst/Version8/Distrib/IEEETestCases/." "$DEST/IEEETestCases/"
echo "$SHA" > "$STAMP"
echo "fetched $SHA into $DEST"
