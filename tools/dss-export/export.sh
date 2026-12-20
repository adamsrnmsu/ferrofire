#!/bin/sh
# export.sh [8500|13|123|fixtures]: fetch the feeder data, then have OpenDSS (ff-physics:22.04) write the feeder and events files.
#   8500 (default): target/ieee8500/ieee8500.{feeder,events}.json from Master-unbal.dss (git-ignored; never committed)
#   13, 123:        target/ieee13/ieee13.{feeder,events}.json, target/ieee123/... (git-ignored; --load-model1; the template data)
#   fixtures:       tests/fixtures/feeder/{ieee13,ieee123}.{feeder,events}.json (committed; both with --load-model1)
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
sh "$root/qa/bench/ieee8500/fetch.sh" "$root/target/ieee8500"
cases=target/ieee8500/IEEETestCases
phys() { docker run --rm --platform linux/arm64 -v "$root:/src" -w /src ff-physics:22.04 python3 "$@"; }
export_one() { # master out-prefix flags...
  m=$1 o=$2; shift 2
  phys tools/dss-export/export.py "$m" "$o.feeder.json" "$@"
  phys tools/dss-export/events.py "$m" "$o.feeder.json" "$o.events.json" "$@"
}
case ${1:-8500} in
  8500) export_one $cases/8500-Node/Master-unbal.dss target/ieee8500/ieee8500 ;;
  13) mkdir -p "$root/target/ieee13"; export_one $cases/13Bus/IEEE13Nodeckt.dss target/ieee13/ieee13 --load-model1 ;;
  123) mkdir -p "$root/target/ieee123"; export_one $cases/123Bus/IEEE123Master.dss target/ieee123/ieee123 --load-model1 ;;
  fixtures)
    mkdir -p "$root/tests/fixtures/feeder"
    export_one $cases/13Bus/IEEE13Nodeckt.dss tests/fixtures/feeder/ieee13 --load-model1
    export_one $cases/123Bus/IEEE123Master.dss tests/fixtures/feeder/ieee123 --load-model1 ;;
  *) echo "usage: export.sh [8500|13|123|fixtures]" >&2; exit 2 ;;
esac
