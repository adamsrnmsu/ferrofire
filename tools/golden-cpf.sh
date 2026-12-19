#!/bin/sh
# PV and QV goldens from MATPOWER 8.1 runcpf in GNU Octave -> tests/golden/committed/cpf_case9.json, cpf_case14.json.
# Fetches MATPOWER at a fixed commit into target/matpower-src (the commit hash verifies the content), builds the ff-octave
# image if missing, and runs tests/golden/gen_cpf.m in one container. Needs docker and network. Commit only the JSON.
set -eu
cd "$(dirname "$0")/.."
COMMIT=1a828c7af590714499284e36ee9c81273388c594
IMAGE=ff-octave:trixie
SRC=target/matpower-src
if [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null)" != "$COMMIT" ]; then
  rm -rf "$SRC" && mkdir -p "$SRC"
  git -C "$SRC" init -q
  git -C "$SRC" fetch -q --depth 1 https://github.com/MATPOWER/matpower.git "$COMMIT"
  git -C "$SRC" checkout -q FETCH_HEAD
fi
# The committed cases, not MATPOWER's own (its case9 has other generator voltages), as MATPOWER m-files ff_<case>.m.
mkdir -p target/cpf-cases
for c in case9 case14; do
  uv run -q --python 3.11 --with 'numpy<2' python -I -c '
import runpy, sys
c = sys.argv[1]
p = runpy.run_path("tests/golden/committed/%s.py" % c)[c]()
mat = lambda a: "[\n" + ";\n".join("\t".join(repr(float(x)) for x in r) for r in a) + "\n]"
with open("target/cpf-cases/ff_%s.m" % c, "w") as f:
    f.write("function mpc = ff_%s\nmpc.version = \x272\x27;\nmpc.baseMVA = %r;\n" % (c, float(p["baseMVA"])))
    for k in ("bus", "gen", "branch", "gencost"):
        f.write("mpc.%s = %s;\n" % (k, mat(p[k])))
' "$c"
done
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" docker/octave
docker run --rm -v "$PWD/$SRC:/mp:ro" -v "$PWD/tests/golden:/job:ro" -v "$PWD/target/cpf-cases:/cases:ro" -v "$PWD/tests/golden/committed:/out" \
  -e COMMIT="$COMMIT" -e IMAGE_FROM="$(sed -n 's/^FROM //p' docker/octave/Dockerfile)" "$IMAGE" octave-cli --no-gui --eval 'run("/job/gen_cpf.m")'
