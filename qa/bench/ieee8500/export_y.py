"""export_y.py MASTER_DSS OUT: have OpenDSS solve the feeder and write its complex Y matrix to OUT as text.

First line `n nnz`, then one `row col re im` line per entry (column-major). tests/lu.rs `lu_feeder_scale` reads it (FF_Y8500).
Run in ff-physics:22.04 via qa/bench/ieee8500/export_y.sh, which fetches the data first.
"""
import sys
import opendssdirect as dss
import scipy.sparse as sp

dss.Text.Command(f"Compile ({sys.argv[1]})")
dss.Text.Command("Set Maxiterations=30")
dss.Solution.Solve()
assert dss.Solution.Converged(), "feeder did not converge"
y = dss.YMatrix.getYsparse()
y = sp.csc_matrix((y[0], y[1], y[2])) if isinstance(y, tuple) else sp.csc_matrix(y)
c = y.tocoo()
with open(sys.argv[2], "w") as f:
    f.write(f"{y.shape[0]} {y.nnz}\n")
    for r, k, v in sorted(zip(c.row, c.col, c.data), key=lambda t: (t[1], t[0])):
        f.write(f"{r} {k} {float(v.real)!r} {float(v.imag)!r}\n")
