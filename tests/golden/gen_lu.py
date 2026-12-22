"""Committed references for the sparse LU: the case300 Newton Jacobian and feeder admittance matrices, solved by scipy splu.

  uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_lu.py tests/golden/lu

Writes <outdir>/case300.json: n, triplets (row, col, val; the Jacobian assembled by PYPOWER's own dSbus_dV, [dP/dVa dP/dVm; dQ/dVa dQ/dVm]
over pv+pq angles and pq magnitudes), b (seeded numpy RandomState(300)), x = splu(J).solve(b), cond = numpy.linalg.cond(J).
  uv run --python 3.11 --with 'numpy<2' --with 'scipy<1.14' python -I tests/golden/gen_lu.py --feeder FEEDER.json OUT.json

The second form reads a feeder file (tests/fixtures/feeder/ieee{13,123}.feeder.json, outputs tests/golden/lu/ieee{13,123}.json;
target/ieee8500/ieee8500.feeder.json, output target/ieee8500/lu.json, not committed). The matrix is the real expansion
[[G, -B], [B, G]] of its complex `y`, rows 2i (re) and 2i+1 (im), as `Csc::from_complex` builds it, with 1 on the diagonal of each floating node; b_i = (7 i) % 13 - 6.
Writes only n, x and cond (a 1-norm estimate: ||A||_1 * onenormest(A^-1)); the matrix stays in the feeder file.
The committed case300 file came from the uv pins above; rerunning in ff-physics (scipy 1.15, numpy 2) gives the same n, nnz and index pattern but values that differ by about 1e-11 (PYPOWER solver noise).
"""
import json, os, sys
import numpy as np
import scipy, scipy.sparse as sp
from scipy.sparse.linalg import LinearOperator, onenormest, splu


def feeder(path, out):
    f = json.load(open(path))
    n = 2 * len(f["nodes"])
    i, j, g, b = (np.array(c) for c in zip(*f["y"]))
    i, j = i.astype(int), j.astype(int)
    fl = np.array(f["floating"], dtype=int)  # no Y entries: an identity row, as the feeder solver gives a dead node
    i, j, g, b = np.r_[i, fl], np.r_[j, fl], np.r_[g, np.ones(len(fl))], np.r_[b, np.zeros(len(fl))]
    rows = np.r_[2 * i, 2 * i, 2 * i + 1, 2 * i + 1]
    cols = np.r_[2 * j, 2 * j + 1, 2 * j, 2 * j + 1]
    a = sp.csc_matrix((np.r_[g, -b, b, g], (rows, cols)), shape=(n, n))
    lu = splu(a)
    inv = LinearOperator((n, n), matvec=lu.solve, rmatvec=lambda v: lu.solve(v, trans="T"))
    np.random.seed(0)  # onenormest draws random probes
    cond = float(abs(a).sum(axis=0).max()) * float(onenormest(inv))
    x = lu.solve((7 * np.arange(n) % 13 - 6).astype(float))
    json.dump({"tool": f"scipy {scipy.__version__}, numpy {np.__version__}", "n": n, "cond": cond, "x": x.tolist()}, open(out, "w"))


if sys.argv[1] == "--feeder":
    feeder(*sys.argv[2:4])
    sys.exit()

from pypower.api import ppoption, runpf, ext2int, makeYbus, makeSbus, bustypes, dSbus_dV
from pypower.case300 import case300
from pypower.idx_bus import VM, VA

r, ok = runpf(case300(), ppoption(VERBOSE=0, OUT_ALL=0, PF_TOL=1e-12, PF_MAX_IT=30))
assert ok
r = ext2int(r)
bus, gen, branch, base = r["bus"], r["gen"], r["branch"], r["baseMVA"]
Ybus, _, _ = makeYbus(base, bus, branch)
ref, pv, pq = bustypes(bus, gen)
V = bus[:, VM] * np.exp(1j * np.pi / 180 * bus[:, VA])
dS_dVm, dS_dVa = dSbus_dV(Ybus, V)
pvpq = np.r_[pv, pq]
J = sp.bmat([[dS_dVa[pvpq, :][:, pvpq].real, dS_dVm[pvpq, :][:, pq].real],
             [dS_dVa[pq, :][:, pvpq].imag, dS_dVm[pq, :][:, pq].imag]], format="csc")
n = J.shape[0]
b = np.random.RandomState(300).uniform(-1, 1, n)
x = splu(J).solve(b)
c = J.tocoo()
json.dump({
    "tool": f"PYPOWER 5.1.19, scipy {scipy.__version__}, numpy {np.__version__}", "n": n, "nnz": int(c.nnz),
    "rows": c.row.tolist(), "cols": c.col.tolist(), "vals": c.data.tolist(),
    "b": b.tolist(), "x": x.tolist(), "cond": float(np.linalg.cond(J.toarray())),
}, open(os.path.join(sys.argv[1], "case300.json"), "w"))
