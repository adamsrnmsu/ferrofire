"""Golden Q-limited power flows for Studio Analyze (never committed except the two offline cases; see the Makefile).

  uv run ... --with PYPOWER==5.1.19 ... python -I -W ignore tests/golden/gen_analyze.py pypower <dir> <case>...
  uv run ... --with pandapower==3.5.6 ... python -I -W ignore tests/golden/gen_analyze.py pandapower <dir> <case>...

Two steps, because the two tools need different numpy. Both read <dir>/<case>.py (gen_pypower.py copies it for target/golden;
tests/golden/committed has case9 and case14) and write <dir>/analyze_<case>.json.
  pypower:    runs PYPOWER with ENFORCE_Q_LIMS=1 at PF_TOL 1e-12 (the Q-limit loop repaired as in gen_pypower.py), writes
              {case, tools.pypower, pypower: VM VA PG QG PF QF PT QT, loading, loss_mw, violations}.
  pandapower: runs runpp(enforce_q_lims=True) at tolerance 1e-12 MVA pu on the same case, adds {tools.pandapower, pandapower: columns}.
loading, loss_mw and violations are the analysis rules of docs (Studio Analyze) applied to the PYPOWER flows:
  loading = 100 max(|S_from|, |S_to|) / RATE_A, null when RATE_A is 0; loss_mw = PF + PT;
  violations: low_voltage / high_voltage (VMAX > VMIN and VM outside), thermal (branch in service, loading > 100),
  q_limit (generator in service, QMAX > QMIN, QG within 1e-6 of a limit). Elements: bus-N, branch-C_F-T, generator-N_bus-B.
  n1 (pandapower only, only for N1_CASES): one entry per in-service branch, that line or transformer set out of service, runpp(enforce_q_lims=True):
  {branch: row, converged, dead_buses: buses with no result, worst_vm: [bus number, vm] of the live bus with the least margin min(vm - VMIN, VMAX - vm) among those with a limit
  (VMAX > VMIN), else the live bus farthest from 1 pu,
  worst_loading: [branch row, percent] of the most loaded other branch, against RATE_C when above 0 else RATE_A}.
"""
import copy, importlib, importlib.metadata, importlib.util, inspect, json, math, os, sys

mode, out, cases = sys.argv[1], sys.argv[2], sys.argv[3:]
VM, VA, PG, QG, PF, QF, PT, QT = 7, 8, 1, 2, 13, 14, 15, 16
QMAX, QMIN, GEN_STATUS = 3, 4, 7
RATE_A, RATE_C, BR_STATUS, VMAX, VMIN = 5, 7, 10, 11, 12
# Cases whose n1 section is written: the ones tests/verify_analyze.rs reads (COMMITTED plus case30 in branch_outages_match_pandapower).
# Keep the two lists the same; the other cases get no n1 (about 600 outage solves saved).
N1_CASES = ("case9", "case14", "case30")
COLS = ("VM", "VA", "PG", "QG", "PF", "QF", "PT", "QT")

def path(name):
    return os.path.join(out, "analyze_" + name + ".json")

def runpf_qlim():
    """PYPOWER 5.1.19's runpf with the Q-limit lines repaired exactly as gen_pypower.py does (see the note there)."""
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

def rules(r):
    """loading, loss_mw and violations of a solved PYPOWER result."""
    bus, gen, br = r["bus"], r["gen"], r["branch"]
    loading, loss, viol, count = [], [], [], {}
    for b in br:
        f, t = int(b[0]), int(b[1])
        count[(f, t)] = count.get((f, t), 0) + 1
        mva = max(math.hypot(b[PF], b[QF]), math.hypot(b[PT], b[QT]))
        l = 100 * mva / b[RATE_A] if b[RATE_A] > 0 else None
        loading.append(l)
        loss.append(float(b[PF] + b[PT]))
        if b[BR_STATUS] > 0 and l is not None and l > 100:
            viol.append(["thermal", "branch-%d_%d-%d" % (count[(f, t)], f, t)])
    for b in bus:
        if b[VMAX] > b[VMIN]:
            if b[VM] < b[VMIN]: viol.append(["low_voltage", "bus-%d" % b[0]])
            elif b[VM] > b[VMAX]: viol.append(["high_voltage", "bus-%d" % b[0]])
    n = {}
    for g in gen:
        n[int(g[0])] = n.get(int(g[0]), 0) + 1
        if g[GEN_STATUS] > 0 and g[QMAX] > g[QMIN] and any(abs(g[QG] - q) <= 1e-6 for q in (g[QMAX], g[QMIN])):
            viol.append(["q_limit", "generator-%d_bus-%d" % (n[int(g[0])], g[0])])
    return {"loading": loading, "loss_mw": loss, "violations": sorted(viol)}

if mode == "pypower":
    from pypower.api import ppoption
    run = runpf_qlim()
    opt = ppoption(VERBOSE=0, OUT_ALL=0, ENFORCE_Q_LIMS=1, PF_TOL=1e-12, PF_MAX_IT=30)
    for name in cases:
        mod = importlib.import_module("pypower." + name)
        ppc = getattr(mod, name)()
        for k in ("bus", "gen", "branch"):
            ppc[k] = ppc[k].astype(float)  # an integer case9 gen array would truncate Pg/Qg
        r, ok = run(ppc, opt)
        assert ok, name + ": PYPOWER did not converge with Q limits"
        cols = dict(zip(COLS, (r["bus"][:, VM], r["bus"][:, VA], r["gen"][:, PG], r["gen"][:, QG],
                               r["branch"][:, PF], r["branch"][:, QF], r["branch"][:, PT], r["branch"][:, QT])))
        json.dump({"case": name, "tools": {"pypower": "PYPOWER " + importlib.metadata.version("PYPOWER")}, "pypower": {k: v.tolist() for k, v in cols.items()},
                   **rules(r)}, open(path(name), "w"))
    print("analyze goldens (pypower) written to", out)
else:
    sys.argv = [sys.argv[0], out]  # gen_pandapower.py reads its output directory from argv[1]
    spec = importlib.util.spec_from_file_location("gen_pandapower", os.path.join(os.path.dirname(os.path.abspath(__file__)), "gen_pandapower.py"))
    gp = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(gp)
    np = gp.np

    def n1(ppc, net, flipped):
        """The branch outages of the case, each solved by pandapower from a flat start."""
        lb = net._from_ppc_lookups["branch"]
        ids = ppc["bus"][:, 0].astype(int)
        rows = []
        for i, (t, e) in enumerate(zip(lb.element_type, lb.element.astype(int))):
            if ppc["branch"][i, BR_STATUS] <= 0:
                continue
            x = copy.deepcopy(net)
            x[t].at[e, "in_service"] = False
            row = {"branch": i, "converged": gp.solve(x, ppc, qlim=True), "dead_buses": 0, "worst_vm": None, "worst_loading": None}
            if row["converged"]:
                c = gp.collect(ppc, x, flipped)
                vm = np.array(c["VM"])
                row["dead_buses"] = int(np.isnan(vm).sum())
                if row["dead_buses"] < len(vm):
                    # least margin to the limits among the live buses that have one; none has one: the farthest from 1 pu
                    live = ~np.isnan(vm)
                    lim = live & (ppc["bus"][:, VMAX] > ppc["bus"][:, VMIN])
                    if lim.any():
                        score = np.where(lim, np.minimum(vm - ppc["bus"][:, VMIN], ppc["bus"][:, VMAX] - vm), np.inf)
                    else:
                        score = np.where(live, -np.abs(vm - 1), np.inf)
                    k = int(np.argmin(score))
                    row["worst_vm"] = [int(ids[k]), float(vm[k])]
                best = None
                for j, b in enumerate(ppc["branch"]):
                    if j == i or b[BR_STATUS] <= 0:
                        continue
                    rate = b[RATE_C] if b[RATE_C] > 0 else b[RATE_A]
                    mva = max(math.hypot(c["PF"][j], c["QF"][j]), math.hypot(c["PT"][j], c["QT"][j]))
                    if rate > 0 and not math.isnan(mva) and (best is None or 100 * mva / rate > best[1]):
                        best = [j, 100 * mva / rate]
                row["worst_loading"] = best
            rows.append(row)
        return rows

    for name in cases:
        net, ok, ppc, flipped = gp.run(gp.load(name), qlim=True)
        assert ok, name + ": pandapower did not converge with Q limits"
        gp.check_branches(ppc, net)
        g = json.load(open(path(name)))
        g["tools"]["pandapower"] = gp.TOOL
        g["pandapower"] = {k: [float(x) for x in v] for k, v in gp.collect(ppc, net, flipped).items()}
        if name in N1_CASES:
            g["n1"] = n1(ppc, net, flipped)
        json.dump(g, open(path(name), "w"))
    print("analyze goldens (pandapower) written to", out)
