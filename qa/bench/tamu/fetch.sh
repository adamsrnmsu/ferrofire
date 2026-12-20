#!/bin/sh
# ACTIVSg200 (Birchfield et al., IEEE Trans. Power Syst. 32(4), 2017, doi 10.1109/TPWRS.2016.2616385) -> target/tamu/.
# The TAMU download page sits behind a form, so this takes the same file from the MATPOWER 8.1 release (data/case_ACTIVSg200.m,
# CC BY 4.0: "Created from ACTIV_SG_200.pwb, saved by PowerWorld Simulator", solved state stored in bus Vm/Va and gen Pg/Qg).
# Never committed: the data stays out of the repo, like the 8500 feeder.
set -eu
cd "$(dirname "$0")/../../.."
out=target/tamu; f=$out/case_ACTIVSg200.m
want=579a07884b01e71a90a6ebf4cb28ef7c4a4f3f93032a9910de0f74903a54dd38
mkdir -p "$out"
[ -f "$f" ] || curl -fsSL -o "$f" https://raw.githubusercontent.com/MATPOWER/matpower/8.1/data/case_ACTIVSg200.m
got=$(shasum -a 256 "$f" | cut -d' ' -f1)
[ "$got" = "$want" ] || { echo "$f: sha256 $got, want $want" >&2; exit 1; }
