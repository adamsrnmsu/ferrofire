"""Golden DC sensitivity factors (PTDF and LODF) for src/power/ptdf.rs (never committed except the two offline cases; see the Makefile).

  uv run ... --with PYPOWER==5.1.19 ... python -I -W ignore tests/golden/gen_ptdf.py pypower <dir> <case>...

Reads the case from the pypower package, runs PYPOWER ext2int, makePTDF(baseMVA, bus, branch) with the default slack (the first
reference bus) and makeLODF(branch, PTDF), and writes <dir>/ptdf_<case>.json:
  {case, tools.pypower, slack: bus number, buses: bus numbers in internal order, branches: case branch rows in internal order,
   ptdf: [[..]] (branch x bus), lodf: [[..]] (branch l x outage k)}.
A bridge k (its outage splits the grid: |1 - h_kk| < 1e-10, h_kk = PTDF[k, f_k] - PTDF[k, t_k]) has its whole LODF column null,
the diagonal included. PYPOWER gives huge finite numbers there, not infinity.
"""
import importlib, importlib.metadata, json, os, sys

mode, out, cases = sys.argv[1], sys.argv[2], sys.argv[3:]
assert mode == "pypower", mode
from numpy import arange, flatnonzero
from pypower.ext2int import ext2int
from pypower.makeLODF import makeLODF
from pypower.makePTDF import makePTDF
from pypower.idx_bus import BUS_I, BUS_TYPE, REF
from pypower.idx_brch import F_BUS, T_BUS

for name in cases:
    ppc = getattr(importlib.import_module("pypower." + name), name)()
    for k in ("bus", "gen", "branch"):
        ppc[k] = ppc[k].astype(float)
    i = ext2int(ppc)
    bus, branch = i["bus"], i["branch"]
    H = makePTDF(i["baseMVA"], bus, branch)
    L = makeLODF(branch, H)
    f, t = branch[:, F_BUS].astype(int), branch[:, T_BUS].astype(int)
    bridge = [abs(1 - (H[k, f[k]] - H[k, t[k]])) < 1e-10 for k in range(len(branch))]
    lodf = [[None if bridge[k] else float(L[l, k]) for k in range(len(branch))] for l in range(len(branch))]
    e2i = i["order"]
    json.dump({"case": name, "tools": {"pypower": "PYPOWER " + importlib.metadata.version("PYPOWER")},
               "slack": int(e2i["bus"]["i2e"][flatnonzero(bus[:, BUS_TYPE] == REF)[0]]),
               "buses": [int(e2i["bus"]["i2e"][b]) for b in bus[:, BUS_I].astype(int)],
               "branches": [int(r) for r in e2i["branch"]["status"]["on"]],
               "ptdf": H.tolist(), "lodf": lodf}, open(os.path.join(out, "ptdf_" + name + ".json"), "w"))
print("ptdf goldens (pypower) written to", out)
