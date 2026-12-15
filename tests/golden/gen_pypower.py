"""Golden power-flow results from the installed PYPOWER 5.1.19 (never committed; generated at test time).

  uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_pypower.py target/golden

Needs numpy<2 (PYPOWER 5.1.19 imports numpy.in1d, removed in numpy 2.x) and so Python <= 3.13.
Writes <outdir>/<case>.json (VM VA PG QG PF QF PT QT success, external order) and a copy of the case's .py file,
so the Rust tests (which only see the repo directory inside the container) can parse the same input.
"""
import importlib, inspect, json, os, shutil, sys
from numpy import array
from pypower.api import ppoption, runpf

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
opt = ppoption(VERBOSE=0, OUT_ALL=0)
VM, VA, PG, QG, PF, QF, PT, QT, BR_STATUS = 7, 8, 1, 2, 13, 14, 15, 16, 10

def dump(name, ppc, opt=opt, run=runpf, extra={}):
    # case9's gen array is all integer literals -> an int64 array, and runpf then truncates Pg/Qg to integers.
    # Compare against the float result (the maths), not that dtype accident.
    for k in ("bus", "gen", "branch"):
        ppc[k] = ppc[k].astype(float)
    r, ok = run(ppc, opt)
    json.dump({
        **extra,
        "success": int(ok),
        "VM": r["bus"][:, VM].tolist(), "VA": r["bus"][:, VA].tolist(),
        "PG": r["gen"][:, PG].tolist(), "QG": r["gen"][:, QG].tolist(),
        "PF": r["branch"][:, PF].tolist(), "QF": r["branch"][:, QF].tolist(),
        "PT": r["branch"][:, PT].tolist(), "QT": r["branch"][:, QT].tolist(),
    }, open(os.path.join(out, name + ".json"), "w"))

for name in ["case9", "case14", "case30", "case57", "case118", "case300"]:
    mod = importlib.import_module("pypower." + name)
    shutil.copy(inspect.getfile(mod), os.path.join(out, name + ".py"))
    dump(name, getattr(mod, name)())
    # tightest stop, the reference the pandapower comparison and the solver-agreement gates use
    dump(name + ".tight", getattr(mod, name)(), ppoption(VERBOSE=0, OUT_ALL=0, PF_TOL=1e-12, PF_MAX_IT=30), extra={"tool": "PYPOWER 5.1.19"})

# branch 4-5 out of service (spec 6.2); the Rust side writes branch-1_4-5.active=false
from pypower.case9 import case9
ppc = case9()
row = [i for i, b in enumerate(ppc["branch"]) if int(b[0]) == 4 and int(b[1]) == 5][0]
ppc["branch"][row, BR_STATUS] = 0
dump("case9_br45off", ppc)
# case14 with its bus shunts (gs, bs) zeroed: the diagram importer drops them (ferrofire-38t), so the ieee14 template
# is compared against the network it actually models. The only stock shunt is bus 9, bs = 19 MVAr.
from pypower.case14 import case14
ppc = case14()
ppc["bus"][:, 4:6] = 0
dump("case14_noshunt", ppc)
# DC power flow (makeBdc/dcpf)
for name in ["case9", "case30"]:
    dump(name + "_dc", getattr(importlib.import_module("pypower." + name), name)(), ppoption(VERBOSE=0, OUT_ALL=0, PF_DC=1))

# ENFORCE_Q_LIMS=1. PYPOWER 5.1.19's Q-limit branch cannot run as shipped: it indexes arrays with float bus numbers (IndexError on the
# first violation), writes `bus[pv, BUS_TYPE] = pv` (a bus index as a bus type) when the slack bus is converted, and parses
# `a == PV | b == REF` as a chained comparison. The reference is runpf with exactly those lines repaired (index casts, parentheses,
# PV for pv); the algorithm (violation test with OPF_VIOLATION, PQ conversion, load adjust, restart from the same V0, slack
# promotion, angle shift) is PYPOWER's own.
def runpf_qlim():
    import pypower.runpf as m
    src = inspect.getsource(m)
    for old, new in [
        ("(bus[gen[:, GEN_BUS], BUS_TYPE] == PV | ", "((bus[gen[:, GEN_BUS].astype(int), BUS_TYPE] == PV) | "),
        ("bus[gen[:, GEN_BUS], BUS_TYPE] == REF))", "(bus[gen[:, GEN_BUS].astype(int), BUS_TYPE] == REF)))"),
        ("if len(infeas) == len(remaining) or all(infeas == remaining):", "if len(infeas) == len(remaining):"),
        ("any(bus[gen[mx, GEN_BUS], BUS_TYPE] == REF)", "any(bus[gen[mx, GEN_BUS].astype(int), BUS_TYPE] == REF)"),
        ("bus[pv, BUS_TYPE] = pv", "bus[pv, BUS_TYPE] = PV"),
        ("bi = gen[limited[i], GEN_BUS]  ", "bi = gen[limited[i], GEN_BUS].astype(int)  "),
    ]:
        assert old in src, old
        src = src.replace(old, new)
    ns = dict(m.__dict__)
    exec(compile(src, "runpf_qlim", "exec"), ns)
    return ns["runpf"]

QMAX, QMIN = 3, 4
# name -> (case, {gen row: (QMAX, QMIN)}); the limits go into the golden so the Rust test applies the very same ones.
QLIM = {
    "case9_qlim": ("case9", {1: (10.0, None), 2: (None, -1.0)}),           # two PV gens bind, one at each limit
    "case9_qlim_slack": ("case9", {0: (10.0, None), 1: (10.0, None)}),     # the slack gen binds: first PV bus becomes slack
    "case14_qlim": ("case14", {}),                                          # the stock limits already bind
    "case30_qlim": ("case30", {0: (None, 5.0), 1: (20.0, None), 3: (None, -2.0)}),
}
qrun, qopt = runpf_qlim(), ppoption(VERBOSE=0, OUT_ALL=0, ENFORCE_Q_LIMS=1)
for name, (cname, lim) in QLIM.items():
    ppc = getattr(importlib.import_module("pypower." + cname), cname)()
    ppc["gen"] = ppc["gen"].astype(float)
    for row, (mx, mn) in lim.items():
        if mx is not None: ppc["gen"][row, QMAX] = mx
        if mn is not None: ppc["gen"][row, QMIN] = mn
    dump(name, ppc, qopt, qrun, {"case": cname, "QMAX": ppc["gen"][:, QMAX].tolist(), "QMIN": ppc["gen"][:, QMIN].tolist()})

# Phase shifters and off-nominal ratios (no stock golden has a nonzero shift). The patch [[branch_row, RATIO, SHIFT_deg], ...] goes into
# the JSON so the Rust side and gen_pandapower.py apply the very same one to the same base case. Rows are chosen by (from, to).
# 8-2, not 9-4: 9-4 has line charging (b 0.176) and a pandapower transformer cannot carry positive b; 8-2 has b = 0
# case9_shift_b shifts 9-4 anyway: PYPOWER only (no .pp golden), checked by shifter_with_line_charging_matches_pypower
RATIO, SHIFT = 8, 9
SHIFTERS = {  # name -> (case, {(from, to): (ratio, shift deg)}, dc)
    "case9_shift": ("case9", {(3, 6): (1.0, 5.0), (8, 2): (0.98, -7.0)}, False),
    "case9_shift_dc": ("case9", {(3, 6): (1.0, 5.0), (8, 2): (0.98, -7.0)}, True),
    "case9_shift_b": ("case9", {(3, 6): (1.0, 5.0), (9, 4): (0.98, -7.0)}, False),
    "case14_shift": ("case14", {(4, 7): (0.978, 3.0)}, False),  # the stock 4-7 transformer ratio, plus a 3 degree shift
}
for name, (cname, shifts, dc) in SHIFTERS.items():
    ppc = getattr(importlib.import_module("pypower." + cname), cname)()
    ppc["branch"] = ppc["branch"].astype(float)
    patch = []
    for (f, t), (ratio, shift) in shifts.items():
        row = [i for i, b in enumerate(ppc["branch"]) if (int(b[0]), int(b[1])) == (f, t)][0]
        ppc["branch"][row, RATIO], ppc["branch"][row, SHIFT] = ratio, shift
        patch.append([row, ratio, shift])
    dump(name + ".tight", ppc, ppoption(VERBOSE=0, OUT_ALL=0, PF_TOL=1e-12, PF_MAX_IT=30, PF_DC=int(dc)),
         extra={"tool": "PYPOWER 5.1.19", "case": cname, "patch": patch, "dc": dc})
# Island splits (Task 11): the island rules of docs/studio.md written a third time, in Python. Each split opens some branch rows of a case;
# every energized island (it holds a unit: an in-service gen on a REF or PV bus) becomes its own PYPOWER case, solved alone with the
# reference bus the rule picks. Islands are listed in rank order (island 1 first); `gen` and `branch` are the original rows each island
# holds, so the Rust test maps its columns back. Dead islands (no unit) are listed by `dead`.
SPLITS = {  # name -> (case, [branch rows to open], load scale)
    "case14_split_0": ("case14", [8, 9, 10, 14], 0.7),          # two energized islands of 7 buses (PYPOWER does not converge on the second at scale 0.8 or more)
    "case14_split_1": ("case14", [2, 7, 8, 9, 14], 0.8),        # three energized islands
    "case14_split_2": ("case14", [8, 9, 10, 15, 19], 1.1),      # two energized islands and a dead one
    "case30_split_0": ("case30", [14, 18, 24, 30, 31], 1.0),
    "case30_split_1": ("case30", [25, 28, 32, 39, 40], 1.2),
    "case30_split_2": ("case30", [14, 26, 27, 30, 33], 0.9),    # two energized islands and two dead ones
}
def components(n, edges):
    adj = [[] for _ in range(n)]
    for f, t in edges:
        adj[f].append(t); adj[t].append(f)
    seen, out = [False] * n, []
    for s in range(n):
        if seen[s]: continue
        comp, stack, seen[s] = [], [s], True
        while stack:
            x = stack.pop(); comp.append(x)
            for y in adj[x]:
                if not seen[y]: seen[y] = True; stack.append(y)
        out.append(sorted(comp))
    return out
PMAX = 8
for name, (cname, opened, scale) in SPLITS.items():
    ppc = getattr(importlib.import_module("pypower." + cname), cname)()
    for k in ("bus", "gen", "branch"):
        ppc[k] = ppc[k].astype(float)
    ppc["bus"][:, 2:4] *= scale
    row = {int(b[0]): i for i, b in enumerate(ppc["bus"])}
    live = [i for i, b in enumerate(ppc["bus"]) if b[1] != 4]
    pos = {r: k for k, r in enumerate(live)}
    brs = [i for i, b in enumerate(ppc["branch"]) if b[BR_STATUS] > 0 and i not in opened]
    comps = [[live[k] for k in c] for c in components(len(live), [(pos[row[int(ppc["branch"][i][0])]], pos[row[int(ppc["branch"][i][1])]]) for i in brs])]
    gens = sorted((i for i, g in enumerate(ppc["gen"]) if g[7] > 0), key=lambda i: row[int(ppc["gen"][i][0])])  # by bus row, then gen row
    def units(c): return [i for i in gens if row[int(ppc["gen"][i][0])] in c and ppc["bus"][row[int(ppc["gen"][i][0])]][1] in (2, 3)]
    def key(c): return (sum(ppc["bus"][r][2] for r in c), sum(ppc["gen"][i][PMAX] for i in gens if row[int(ppc["gen"][i][0])] in c), -c[0])
    energized = [c for c in comps if units(c)]
    first = max(energized, key=key)
    ordered = [first] + [c for c in energized if c is not first]
    islands = []
    for c in ordered:
        u = units(c)
        slack = [i for i in u if ppc["bus"][row[int(ppc["gen"][i][0])]][1] == 3]
        refgen = slack[0] if slack else max(u, key=lambda i: (ppc["gen"][i][PMAX], -u.index(i)))
        refbus = int(ppc["gen"][refgen][0])
        gi = [i for i in gens if row[int(ppc["gen"][i][0])] in c]
        bi = [i for i in brs if row[int(ppc["branch"][i][0])] in c]
        sub = {"version": "2", "baseMVA": ppc["baseMVA"], "bus": ppc["bus"][c].copy(), "gen": ppc["gen"][gi].copy(), "branch": ppc["branch"][bi].copy()}
        for r, b in zip(c, sub["bus"]):
            b[1] = 3 if int(b[0]) == refbus else (2 if any(int(ppc["gen"][i][0]) == int(b[0]) for i in u) else 1)
        r, ok = runpf(sub, ppoption(VERBOSE=0, OUT_ALL=0, PF_TOL=1e-12, PF_MAX_IT=30))
        islands.append({"buses": [int(ppc["bus"][r_][0]) for r_ in c], "ref": refbus, "gen": gi, "branch": bi, "success": int(ok),
            "VM": r["bus"][:, VM].tolist(), "VA": r["bus"][:, VA].tolist(), "PG": r["gen"][:, PG].tolist(), "QG": r["gen"][:, QG].tolist(),
            "PF": r["branch"][:, PF].tolist(), "QF": r["branch"][:, QF].tolist(), "PT": r["branch"][:, PT].tolist(), "QT": r["branch"][:, QT].tolist()})
    json.dump({"tool": "PYPOWER 5.1.19", "case": cname, "open": opened, "scale": scale, "islands": islands,
               "dead": [[int(ppc["bus"][r_][0]) for r_ in c] for c in comps if not units(c)]}, open(os.path.join(out, name + ".json"), "w"))
    print(name, [(len(i["buses"]), i["ref"], i["success"]) for i in islands], "dead", [len(c) for c in comps if not units(c)])
print("golden written to", out)
