#!/usr/bin/env python3
"""gen_bennu_pv.py OUTDIR: what a write does to the PV buses in stock bennu's PyPower provider (docs/verification.md, known
difference 2) -> OUTDIR/bennu_pv_write_case14.json. Runs in the stock image (bennu v2026.11.03): make golden-pv-committed.

`stock` is bennu's own PyPower.write and PyPower.read, unchanged; only Provider.__init__ (the sockets) is skipped.
`pypower_pv` is plain PYPOWER runpf on the same case and load with bus 2 left PV: the reference for a PV bus that stays PV.

Not case9: its gen matrix is all integers, so stock PYPOWER truncates the solved Qg it then holds.
"""
import json
import os
import sys

from pypower.api import loadcase, ppoption, runpf
from pybennu.distributed.provider import Provider
from pybennu.providers.power.solvers.python_power import PyPower

out = sys.argv[1]
case = os.path.join(out, "case14.py")
TAG, VALUE = "bus-2.load_mvar", 0.0
Provider.__init__ = lambda self, *args: None
p = PyPower(None, None, case)


def read():
    def one(tag):
        reply = p.read(tag)
        assert reply.startswith("ACK="), reply
        return float(reply.rsplit(":", 1)[1])

    return {"voltage": one("bus-2.voltage"), "mvar": one("generator-1_bus-2.mvar"), "pv_bus_types": [int(p.system["bus"][n - 1][1]) for n in (2, 3, 6, 8)]}


before = read()
reply = p.write({TAG: str(VALUE)})
assert reply.startswith("ACK="), reply
assert p.read("bus-alert.active").endswith(":false")
after = read()

ppc = loadcase(case)
ppc["bus"][1][3] = VALUE
solved, ok = runpf(ppc, ppoption(OUT_ALL=0, VERBOSE=0))
assert ok
pv = {"voltage": float(solved["bus"][1][7]), "mvar": float(solved["gen"][1][2])}

with open(os.path.join(out, "bennu_pv_write_case14.json"), "w") as f:
    json.dump({"tag": TAG, "value": VALUE, "stock": {"before": before, "after": after}, "pypower_pv": pv}, f, indent=1)
    f.write("\n")
