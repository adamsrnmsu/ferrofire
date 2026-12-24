# shellcheck shell=sh
# Sourced by tools/golden-cpf.sh and tools/golden-opf.sh: MATPOWER at a fixed commit in target/matpower-src (the commit
# hash verifies the content), the committed cases as MATPOWER m-files in target/cpf-cases, and the ff-octave image.
COMMIT=1a828c7af590714499284e36ee9c81273388c594
IMAGE=ff-octave:trixie
SRC=target/matpower-src
if [ "$(git -C "$SRC" rev-parse HEAD 2>/dev/null)" != "$COMMIT" ]; then
  rm -rf "$SRC" && mkdir -p "$SRC"
  git -C "$SRC" init -q
  git -C "$SRC" fetch -q --depth 1 https://github.com/MATPOWER/matpower.git "$COMMIT"
  git -C "$SRC" checkout -q FETCH_HEAD
fi
# ferrofire's own cases, not MATPOWER's (its case9 has other generator voltages), as MATPOWER m-files ff_<case>.m: case9
# and case14 as committed, the others as `make golden` copies them from PYPOWER.
mkdir -p target/cpf-cases
for c in case9 case14 case30 case57 case118 case300; do
  d=target/golden
  case $c in case9 | case14) d=tests/golden/committed ;; esac
  uv run -q --python 3.11 --with 'numpy<2' python -I -c '
import runpy, sys
c, d = sys.argv[1:]
p = runpy.run_path("%s/%s.py" % (d, c))[c]()
mat = lambda a: "[\n" + ";\n".join("\t".join(repr(float(x)) for x in r) for r in a) + "\n]"
with open("target/cpf-cases/ff_%s.m" % c, "w") as f:
    f.write("function mpc = ff_%s\nmpc.version = \x272\x27;\nmpc.baseMVA = %r;\n" % (c, float(p["baseMVA"])))
    for k in ("bus", "gen", "branch", "gencost"):
        f.write("mpc.%s = %s;\n" % (k, mat(p[k])))
' "$c" "$d"
done
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" infra/docker/octave
