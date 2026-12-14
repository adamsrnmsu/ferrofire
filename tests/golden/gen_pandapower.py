"""Golden power-flow results from pandapower 3.5.6, the second power-flow reference beside PYPOWER (never committed; generated at test time).

  uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_pandapower.py target/golden

Run `gen_pypower.py` first: the cases are read from the <case>.py files it copies into <outdir>, so both tools see the same input.
Writes <outdir>/<case>.pp.json: VM VA PG QG PF QF PT QT success, in the case's external row order, and "tool".
Each case is converted with pandapower.converter.pypower.from_ppc and run at its tightest stop (tolerance_mva = 1e-12 * baseMVA)
with trafo_model="pi" (the MATPOWER branch model; pandapower defaults to the T model).
"""
import importlib.util, json, os, sys
import numpy as np
import pandapower as pp
from pandapower.converter.pypower import from_ppc
from pandapower.converter.pypower.from_ppc import _branch_to_which

TOOL = "pandapower " + pp.__version__
out = sys.argv[1]
CASES = ["case9", "case14", "case30", "case57", "case118", "case300"]

def load(name, patch=()):
    spec = importlib.util.spec_from_file_location(name, os.path.join(out, name + ".py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    ppc = getattr(mod, name)()
    for k in ("bus", "gen", "branch"):
        ppc[k] = np.asarray(ppc[k], dtype=float)
    for row, ratio, shift in patch:  # the phase-shifter cases: [branch row, RATIO, SHIFT deg] written by gen_pypower.py
        ppc["branch"][int(row), 8], ppc["branch"][int(row), 9] = ratio, shift
    # from_ppc scales impedances by baseKV^2, so a case without baseKV (zero, as case14 ships) has none: the solution
    # is per unit and independent of the base, so give such a case a uniform 100 kV
    if np.any(ppc["bus"][:, 9] <= 0):
        assert np.all(ppc["bus"][:, 9] <= 0), name
        ppc["bus"][:, 9] = 100.0
    return ppc

def run(ppc, dc=False, qlim=False):
    """Returns (net, converged, ppc as converted, flipped mask). A transformer whose from bus is the lower-voltage end has the
    MATPOWER tap on the LV side, which from_ppc cannot express (it always puts the ratio on the HV side), so such a branch is
    converted end-swapped: from <-> to, tap 1/t, shift -shift, r and x times t^2, b over t^2. That is the exact same 2-port
    (asserted below on the admittance matrix); the flow columns of those rows are swapped back in collect."""
    _, is_trafo, _, hv_is_from = _branch_to_which(ppc)
    flipped = np.zeros(len(ppc["branch"]), dtype=bool)
    flipped[np.where(is_trafo)[0][~hv_is_from]] = True
    orig = ppc["branch"].copy()
    br = ppc["branch"] = orig.copy()
    t = np.where(br[:, 8] == 0, 1.0, br[:, 8])
    f = flipped
    br[f, 0], br[f, 1] = orig[f, 1], orig[f, 0]
    br[f, 8], br[f, 9] = 1 / t[f], -orig[f, 9]
    br[f, 2], br[f, 3], br[f, 4] = orig[f, 2] * t[f] ** 2, orig[f, 3] * t[f] ** 2, orig[f, 4] / t[f] ** 2
    for i in np.where(f)[0]:
        want = pi_y(*orig[i, [2, 3, 4, 8, 9]])
        got = pi_y(*br[i, [2, 3, 4, 8, 9]])[::-1, ::-1]
        assert np.abs(got - want).max() < 1e-9 * np.abs(want).max(), ("flip", i)
    net = from_ppc(ppc, f_hz=60)  # carries the case's own R X B tap shift, asserted in check_branches
    return net, solve(net, ppc, dc, qlim), ppc, flipped

def solve(net, ppc, dc=False, qlim=False):
    """Run the power flow on net; True when it converged."""
    try:
        if dc:
            pp.rundcpp(net, calculate_voltage_angles=True, trafo_model="pi")
            return True
        pp.runpp(net, algorithm="nr", calculate_voltage_angles=True, init="flat", trafo_model="pi",
                 tolerance_mva=1e-12 * ppc["baseMVA"], max_iteration=30, enforce_q_lims=qlim)
        return bool(net.converged)
    except pp.LoadflowNotConverged:
        return False

def pi_y(r, x, b, tap, shift_deg):
    """MATPOWER branch model: [[Yff, Yft], [Ytf, Ytt]] in per unit (tap on the from side)."""
    ys = 1 / (r + 1j * x)
    t = (tap if tap != 0 else 1.0) * np.exp(1j * np.radians(shift_deg))
    return np.array([[(ys + 1j * b / 2) / (t * np.conj(t)), -ys / np.conj(t)], [-ys / t, ys + 1j * b / 2]])

def check_branches(ppc, net):
    """pandapower's internal branch must have the same 2x2 admittance matrix as the case's branch, end for end."""
    nb = net._ppc["branch"].real
    lk, fl = net._pd2ppc_lookups, net._from_ppc_lookups["branch"]
    bus = lk["bus"]
    for i, (t, e) in enumerate(zip(fl.element_type, fl.element.astype(int))):
        row, o = nb[lk["branch"][t][0] + e], ppc["branch"][i]
        want = pi_y(o[2], o[3], o[4], o[8], o[9])
        got = pi_y(row[2], row[3], row[4], row[8], row[9])
        if int(row[0]) != int(bus[int(o[0])]):
            got = got[::-1, ::-1]
            assert int(row[1]) == int(bus[int(o[0])]) and int(row[0]) == int(bus[int(o[1])]), (i, "ends")
        else:
            assert int(row[1]) == int(bus[int(o[1])]), (i, "ends")
        assert np.abs(got - want).max() < 1e-9 * max(1.0, np.abs(want).max()), (i, t, np.abs(got - want).max(), row[2:5], row[8], o[2:5], o[8])

def collect(ppc, net, flipped):
    n = len(ppc["bus"])
    ids = ppc["bus"][:, 0].astype(int)
    # buses: index is the external bus number
    vm = net.res_bus.loc[ids, "vm_pu"].tolist()
    va = net.res_bus.loc[ids, "va_degree"].tolist()
    # gens: ext_grid, gen and sgen results are all in the generator reference (generation positive), checked against PYPOWER
    lk = net._from_ppc_lookups["gen"]
    assert len(set(zip(lk.element_type, lk.element))) == len(lk), "gen mapping is not a bijection"
    pg, qg = [], []
    for t, e in zip(lk.element_type, lk.element.astype(int)):
        r = getattr(net, "res_" + t).loc[e]
        pg.append(r.p_mw); qg.append(r.q_mvar)
    lb = net._from_ppc_lookups["branch"]
    assert len(set(zip(lb.element_type, lb.element))) == len(lb), "branch mapping is not a bijection"
    pf, qf, pt, qt = [], [], [], []
    for i, (t, e) in enumerate(zip(lb.element_type, lb.element.astype(int))):
        assert t in ("line", "trafo", "impedance"), t
        if t != "trafo":
            r = getattr(net, "res_" + t).loc[e]
            a = (r.p_from_mw, r.q_from_mvar, r.p_to_mw, r.q_to_mvar)
        else:
            r = net.res_trafo.loc[e]
            hv_is_from = int(net.trafo.at[e, "hv_bus"]) == int(ppc["branch"][i, 0])
            a = (r.p_hv_mw, r.q_hv_mvar, r.p_lv_mw, r.q_lv_mvar) if hv_is_from else (r.p_lv_mw, r.q_lv_mvar, r.p_hv_mw, r.q_hv_mvar)
        if flipped[i]:
            a = (a[2], a[3], a[0], a[1])
        pf.append(a[0]); qf.append(a[1]); pt.append(a[2]); qt.append(a[3])
    return {"VM": vm, "VA": va, "PG": pg, "QG": qg, "PF": pf, "QF": qf, "PT": pt, "QT": qt}

SHIFTERS = ["case9_shift", "case9_shift_dc", "case14_shift"]  # defined, with their patches, by gen_pypower.py
for name in (CASES + SHIFTERS if __name__ == "__main__" else []):  # gen_analyze.py imports run, load and collect
    base, patch, dc = name, (), False
    if name in SHIFTERS:
        ref = json.load(open(os.path.join(out, name + ".tight.json")))
        base, patch, dc = ref["case"], ref["patch"], ref["dc"]
    ppc = load(base, patch)
    net, ok, ppc, flipped = run(ppc, dc)
    if ok:
        check_branches(ppc, net)
    d = collect(ppc, net, flipped) if ok else {}
    # a DC run has no reactive quantities: pandapower leaves res_*.q_mvar NaN for the generators, PYPOWER publishes 0
    d = {k: [0.0 if dc and np.isnan(x) else float(x) for x in v] for k, v in d.items()}
    json.dump({"tool": TOOL, "success": int(ok), **d}, open(os.path.join(out, name + ".pp.json"), "w"))
if __name__ == "__main__":
    print("pandapower golden written to", out)
