#!/bin/sh
# DC OPF and MIPS goldens from MATPOWER 8.1 rundcopf, mips and qps_mips in GNU Octave -> tests/golden/committed/opf_*.json.
# Fetches MATPOWER at a fixed commit into target/matpower-src (the commit hash verifies the content), builds the ff-octave
# image if missing, and runs tests/golden/gen_opf.m in one container. Needs docker and network. Commit only the JSON.
set -eu
cd "$(dirname "$0")/.."
. tools/matpower-cases.sh
docker run --rm -v "$PWD/$SRC:/mp:ro" -v "$PWD/tests/golden:/job:ro" -v "$PWD/target/cpf-cases:/cases:ro" -v "$PWD/tests/golden/committed:/out" \
  -e COMMIT="$COMMIT" -e IMAGE_FROM="$(sed -n 's/^FROM //p' infra/docker/octave/Dockerfile)" "$IMAGE" octave-cli --no-gui --eval 'run("/job/gen_opf.m")'
