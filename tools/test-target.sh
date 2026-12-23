#!/usr/bin/env bash
# Print the cargo arguments that run tests/<name>.rs: its own binary, or the tests/it_*/main.rs that holds it plus a filter.
# Usage: cargo test $(tools/test-target.sh <name> [first cargo argument])
# cargo test takes one filter, so a test name given as the next argument replaces the module filter.
set -euo pipefail
name=$1 next=${2:-}
group=$(grep -lx "mod $name;" tests/it_*/main.rs | cut -d/ -f2 || true)
[ -n "$group" ] || { echo "--test $name"; exit; }
case $next in
  '' | -*) echo "--test $group $name::" ;;
  *) echo "--test $group" ;;
esac
