#!/usr/bin/env bash
# Mutate only the src/*.rs and third_party/*/src/*.rs lines changed since <base>, with coverage off (ferrofire-typi).
# Only code where a wrong operator gives a wrong number and no error is mutated (ferrofire-892k): the `case` below is the one list.
# The coverage step (instrumented build plus the whole suite) was ~530 s of a ~550 s run on four mutants; the changed lines are
# already the selection, and a changed line no test reaches should survive, not be skipped.
# Usage (make mutate-changed sets these): IN='<docker run ... image>' MUTATE_TIMEOUT=<s> tools/mutate-changed.sh <base> [integration test ...]
# Each file runs `cargo test --lib <module>::` plus the integration test files named (tools/test-target.sh finds the binary of each). Lines come from
# `git diff -U0 <base>` against the working tree, so commit or stage new files first (untracked ones are not seen).
# A third_party file runs the unit tests of its own crate in place of ferrofire's (one reads a file that the published
# crate lacks: skipped).
set -euo pipefail
base=$1; shift
rc=0
skipped=
for f in $(git diff --name-only --diff-filter=AM "$base" -- 'src/*.rs' 'third_party/*/src/*.rs'); do
  case $f in
    src/model.rs|src/model/*|src/power/*|src/expr.rs|src/simulink/*|src/datagram.rs|src/bennu.rs) ;;
    src/fd/*|src/scpi/*|src/opc/*|src/helics/*|src/transport/*|src/hw/*|third_party/*) ;;
    *) skipped+=" $f"; continue ;;
  esac
  lines=$(git diff -U0 "$base" -- "$f" \
    | sed -nE 's/^@@ -[0-9,]+ \+([0-9]+)(,([0-9]+))? @@.*/\1 \3/p' \
    | while read -r s c; do c=${c:-1}; if [ "$c" -gt 0 ]; then seq "$s" $((s + c - 1)); fi; done | paste -sd, -)
  [ -n "$lines" ] || continue
  case $f in
    third_party/*)
      cmd="timeout -k 10 $MUTATE_TIMEOUT cargo test --manifest-path ${f%%/src/*}/Cargo.toml --lib -- --skip server_conf_limits_match_struct_field_names" ;;
    *)
      m=${f#src/}; m=${m%.rs}; m=${m%/mod}; m=${m//\//::}
      case $m in lib|main) filt= ;; *) filt="$m::" ;; esac
      cmd="timeout -k 10 $MUTATE_TIMEOUT cargo test --lib $filt" ;;
  esac
  for t in "$@"; do cmd+=" && timeout -k 10 $MUTATE_TIMEOUT cargo test $(tools/test-target.sh "$t")"; done
  echo "== $f ($lines): $cmd"
  # One worker: parallel workers gave false SURVIVED and false KILLED verdicts (ferrofire-yvgt). The test command has its own
  # timeout, so mutator's timeout factor is set high enough that a slow cached baseline never counts a mutant as killed.
  # shellcheck disable=SC2086  # IN is a command line
  $IN mutator --no-coverage --max-workers 1 --timeout-factor 1000 --lines "$lines" --test-command "$cmd" "$f" || rc=$?
done
[ -z "$skipped" ] || echo "skipped, not in mutation scope:$skipped"
exit $rc
