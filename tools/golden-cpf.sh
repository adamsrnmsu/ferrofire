#!/bin/sh
# PV and QV goldens from MATPOWER 8.1 runcpf in GNU Octave -> tests/golden/committed/cpf_case*.json (case9 to case300).
# Fetches MATPOWER at a fixed commit into target/matpower-src (the commit hash verifies the content), builds the ff-octave
# image if missing, and runs tests/golden/gen_cpf.m in one container. Needs docker and network. Commit only the JSON.
set -eu
cd "$(dirname "$0")/.."
. tools/matpower-cases.sh
docker run --rm -v "$PWD/$SRC:/mp:ro" -v "$PWD/tests/golden:/job:ro" -v "$PWD/target/cpf-cases:/cases:ro" -v "$PWD/tests/golden/committed:/out" \
  -e COMMIT="$COMMIT" -e IMAGE_FROM="$(sed -n 's/^FROM //p' infra/docker/octave/Dockerfile)" "$IMAGE" octave-cli --no-gui --eval 'run("/job/gen_cpf.m")'
