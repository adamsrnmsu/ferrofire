"""export.py MASTER_DSS OUT.feeder.json [--load-model1] [--no-controls]: have OpenDSS solve a feeder and write the ferrofire feeder file.

Authoring-time only (not shipped); run in ff-physics:22.04 via export.sh. The file's fields are described in README.md.
events.py imports the helpers below, so both scripts compile and solve the feeder the same way.
"""
import json
import math
import os
import sys

import numpy as np
import opendssdirect as d

FORMAT, VERSION = "ferrofire-feeder", 2
CLASSES = ("line", "transformer", "capacitor", "reactor", "vsource")
PHASES = ("p1", "p2", "p3", "pn")
SRC_TOL = 1e-9  # the residual outside the source nodes, relative to the largest nodal current (float noise is about 1e-11 of it)
Y_TOL = 1e-9  # relative to max |Y|


def cmd(text):
    d.Text.Command(text)
    err = d.Error.Description()
    assert not err, f"OpenDSS: {text}: {err}"


def solve():
    d.Solution.Solve()
    assert d.Solution.Converged(), "OpenDSS did not converge"


def prepare(master, load_model1):
    """Compile, let the controls set the regulated base, then freeze them: tolerance 1e-8, controls off."""
    master = os.path.abspath(master)
    os.chdir(os.path.dirname(master))
    cmd("compile " + os.path.basename(master))
    if load_model1:
        cmd("batchedit load..* model=1")
    for k in range(1, 11):  # a default Solve may stop before the controls settle (the 8500 needs a few)
        d.Solution.Solve()
        if d.Solution.Converged():
            break
    assert d.Solution.Converged(), "the default solve with controls on did not converge in 10 tries"
    print(f"regulated base: default Solve converged after {k} call(s)")
    cmd("set controlmode=off tolerance=1e-8 maxiterations=2000")
    solve()


def cplx(flat):
    a = np.asarray(flat, dtype=float)
    return a[0::2] + 1j * a[1::2]


def node_order():
    return [s.upper() for s in d.Circuit.YNodeOrder()]


def node_voltages():
    return cplx(d.Circuit.YNodeVArray())


def pairs(c):
    return [[float(x.real), float(x.imag)] for x in c]


def select(cls, name):
    """Make `cls.name` the active element, for the CktElement calls and for the class interface (Lines, Loads, ...)."""
    d.Circuit.SetActiveElement(f"{cls}.{name}")
    iface = {"line": d.Lines, "transformer": d.Transformers, "capacitor": d.Capacitors, "load": d.Loads}.get(cls)
    if iface is not None:
        iface.Name(name)


def element_names(cls):
    return [n.split(".", 1)[1].lower() for n in d.Circuit.AllElementNames() if n.split(".")[0].lower() == cls]


def conductor_nodes(ix):
    """(global node index or -1 per conductor, terminal-major; node number per conductor) of the active element."""
    nc = d.CktElement.NumConductors()
    no = [int(k) for k in d.CktElement.NodeOrder()]
    bus = [b.split(".")[0].upper() for b in d.CktElement.BusNames()]
    g = [ix[f"{bus[k // nc]}.{n}"] if n else -1 for k, n in enumerate(no)]
    return g, no


def yprim():
    n = d.CktElement.NumTerminals() * d.CktElement.NumConductors()
    y = cplx(d.CktElement.YPrim())
    assert len(y) == n * n, f"{d.CktElement.Name()}: YPrim has {len(y)} entries, expected {n * n}"
    return y


def assert_no_phase_coupling(name, no, y):
    n = len(no)
    m = y.reshape(n, n)
    top = np.abs(m).max()
    for i in range(n):
        for j in range(n):
            if no[i] != no[j] and abs(m[i, j]) > Y_TOL * top:
                raise AssertionError(f"switch {name}: conductors {i} and {j} (phases {no[i]}, {no[j]}) are coupled")


def line_static():
    return {"resistance": d.Lines.R1(), "reactance": d.Lines.X1(), "charging": d.Lines.C1()}


def transformer_static():
    s = {"num_windings": d.Transformers.NumWindings()}
    for w in (1, 2):
        d.Transformers.Wdg(w)
        s.update({f"kva_rating_wdg{w}": d.Transformers.kVA(), f"num_taps_wdg{w}": d.Transformers.NumTaps(),
                  f"min_tap_wdg{w}": d.Transformers.MinTap(), f"max_tap_wdg{w}": d.Transformers.MaxTap(),
                  f"wdg{w}_resistance": d.Transformers.R()})
    if s["num_windings"] > 2:
        d.Transformers.Wdg(3)
        s.update({"wdg3_resistance": d.Transformers.R(), "reactance_wdg1_wdg3": d.Transformers.Xht(),
                  "reactance_wdg2_wdg3": d.Transformers.Xlt()})
    else:
        s.update({"wdg3_resistance": 0.0, "reactance_wdg1_wdg3": 0.0, "reactance_wdg2_wdg3": 0.0})
    return s


def static_fields(cls):
    return {"line": line_static, "transformer": transformer_static,
            "capacitor": lambda: {"rated_reactive_power": d.Capacitors.kvar()}}.get(cls, dict)()


def element_record(cls, name, ix):
    select(cls, name)
    switch = bool(d.Lines.IsSwitch()) if cls == "line" else False
    rec = {"class": cls, "name": name, "switch": switch, "enabled": bool(d.CktElement.Enabled()), "nodes": [],
           "phase": [], "static": static_fields(cls)}
    if cls in ("line", "transformer"):  # amperes, as OpenDSS reports them (a default rating counts); 0 is no rating
        rec["norm_amps"], rec["emerg_amps"] = float(d.CktElement.NormalAmps()), float(d.CktElement.EmergAmps())
    if rec["enabled"]:
        fill_nodes(rec, ix)
    return rec


def fill_nodes(rec, ix):
    rec["nodes"], rec["phase"] = conductor_nodes(ix)
    y = yprim()
    rec["yprim"] = pairs(y)
    if rec["switch"]:
        assert_no_phase_coupling(rec["name"], rec["phase"], y)


def bus_kv(node):
    d.Circuit.SetActiveBus(node.split(".")[0].lower())
    return d.Bus.kVBase()


def fill_disabled(rec, order, ix, kv, floating):
    """A disabled element has no nodes or Yprim in the circuit: enable it briefly (after the base was captured). Nodes
    only it touches (a switch that joins another phase of a bus) are appended to `order` and listed in `floating`."""
    base = order[: len(order) - len(floating)]
    select(rec["class"], rec["name"])
    d.CktElement.Enabled(True)
    solve()
    now = node_order()
    assert set(base) <= set(now), "enabling an element removed nodes"
    for name in now:
        if name not in ix:
            ix[name] = len(order)
            floating.append(len(order))
            order.append(name)
            kv.append(bus_kv(name))
    select(rec["class"], rec["name"])
    fill_nodes(rec, ix)
    d.CktElement.Enabled(False)
    solve()


def load_pieces(ix):
    rows = []
    d.Loads.First()
    while True:
        name = d.Loads.Name().lower()
        select("load", name)
        assert d.CktElement.Enabled(), f"load {name} is disabled: not supported"
        rows += pieces_of(name, ix)
        if not d.Loads.Next() > 0:
            break
    return rows


def pieces_of(name, ix):
    g, no = conductor_nodes(ix)
    ph, delta = d.CktElement.NumPhases(), bool(d.Loads.IsDelta())
    kv = d.Loads.kV()
    if delta and ph == 1:
        ab = [(g[0], g[1])]
    elif delta and ph == 3:
        ab = [(g[0], g[1]), (g[1], g[2]), (g[2], g[0])]
    elif not delta:
        neutral = g[ph] if len(g) > ph else -1
        ab = [(g[i], neutral) for i in range(ph)]
        kv = kv / math.sqrt(3) if ph > 1 else kv
    else:
        raise AssertionError(f"load {name}: {ph}-phase delta is not supported")
    n = len(ab)
    return [{"load": name, "piece": k, "a": a, "b": b, "kw": d.Loads.kW() / n, "kvar": d.Loads.kvar() / n, "kv": kv,
             "vminpu": d.Loads.Vminpu(), "vmaxpu": d.Loads.Vmaxpu(), "vlowpu": float(d.Properties.Value("Vlowpu")),
             "model": d.Loads.Model()} for k, (a, b) in enumerate(ab)]


def yeq(p):
    return np.conj(complex(p["kw"], p["kvar"]) * 1e3) / (p["kv"] * 1e3) ** 2


def assemble(elements, loads):
    """The Rust `assemble`: every enabled element's Yprim plus every load piece's Yeq, ground dropped, duplicates summed, exact zeros dropped."""
    y = {}

    def add(r, c, v):
        if r >= 0 and c >= 0:
            y[(r, c)] = y.get((r, c), 0) + v

    for e in elements:
        if not e["enabled"]:
            continue
        n = len(e["nodes"])
        for i in range(n):
            for j in range(n):
                v = complex(*e["yprim"][i * n + j])
                add(e["nodes"][i], e["nodes"][j], v)
    for p in loads:
        q, a, b = yeq(p), p["a"], p["b"]
        add(a, a, q), add(b, b, q), add(a, b, -q), add(b, a, -q)
    return {k: v for k, v in y.items() if v != 0}  # OpenDSS stores no structural zeros


def system_y():
    data, idx, ptr = d.YMatrix.getYsparse()
    cols = np.repeat(np.arange(len(ptr) - 1), np.diff(ptr))
    return {(int(r), int(c)): complex(v) for r, c, v in zip(idx, cols, data)}


def check_y(mine, theirs):
    top = max(abs(v) for v in theirs.values())
    worst = max(abs(mine.get(k, 0) - theirs.get(k, 0)) for k in set(mine) | set(theirs))
    assert worst <= Y_TOL * top, f"assembled Y differs from OpenDSS's: {worst:.3e} (max |Y| {top:.3e})"
    assert set(mine) == set(theirs), f"assembled Y pattern differs: {len(set(mine) ^ set(theirs))} entries"
    return worst / top


def load_current(p_rows, v):
    """OpenDSS load model 1 (see reference/parity_p1.py): the compensation current each piece injects at a, -b."""
    a = np.array([p["a"] for p in p_rows])
    b = np.array([p["b"] for p in p_rows])
    s = np.array([complex(p["kw"], p["kvar"]) * 1e3 for p in p_rows])
    vn = np.array([p["kv"] * 1e3 for p in p_rows])
    vmin, vmax, vlow = (np.array([p[k] for p in p_rows]) for k in ("vminpu", "vmaxpu", "vlowpu"))
    ye = np.conj(s) / vn**2
    vv = np.where(a >= 0, v[a], 0) - np.where(b >= 0, v[b], 0)
    m = np.abs(vv) / vn
    il = np.conj(s / np.where(vv == 0, 1, vv))
    vm = np.maximum(np.abs(vv), 1e-9)
    ilow = ye * (vlow * vn)
    i95 = ye / vmin**2 * (vmin * vn)
    slope = (i95 - ilow) / (vmin * vn - vlow * vn)
    il = np.where(m < vmin, (ilow + slope * (vm - vlow * vn)) / vm * vv, il)
    il = np.where(m <= vlow, ye * vv, il)
    il = np.where(m > vmax, ye / vmax**2 * vv, il)
    ic = ye * vv - il
    i = np.zeros(len(v), dtype=complex)
    np.add.at(i, a[a >= 0], ic[a >= 0])
    np.add.at(i, b[b >= 0], -ic[b >= 0])
    return i


def source_record(elements, loads, y, v):
    src = next((e for e in elements if e["class"] == "vsource" and e["enabled"]), None)
    assert src, "feeder has no enabled vsource"
    nc = len(src["nodes"]) // 2
    nodes = [g for g in src["nodes"][:nc] if g >= 0]
    res = -load_current(loads, v)
    for (r, c), val in y.items():
        res[r] += val * v[c]
    rest = np.delete(np.abs(res), nodes)
    top = np.abs(res).max()
    assert rest.max() < SRC_TOL * top, f"residual outside the source nodes: {rest.max():.3e} A of {top:.3e} A"
    print(f"source nodes {nodes}, residual elsewhere {rest.max():.2e} A of {top:.2e} A")
    return {"nodes": nodes, "inj": pairs(res[nodes])}


def regulators():
    out = []
    d.RegControls.First()
    while d.RegControls.Count() > 0:
        tr, w = d.RegControls.Transformer().lower(), d.RegControls.Winding()
        select("transformer", tr)
        d.Transformers.Wdg(w)
        nt = d.Transformers.NumTaps()
        lo, hi = d.Transformers.MinTap(), d.Transformers.MaxTap()
        d.Circuit.SetActiveElement("RegControl." + d.RegControls.Name())
        control = {k: d.Properties.Value(k) for k in d.Element.AllPropertyNames()}
        out.append({"transformer": tr, "winding": w, "tap": round(d.Transformers.Tap(), 10), "min": lo, "max": hi,
                    "step": round((hi - lo) / nt, 10), "control": control})
        if not d.RegControls.Next() > 0:
            break
    return out


def skip(kind, name, why):
    print(f"warning: {kind} {name}: {why}; no control exported, it stays manual", file=sys.stderr)


def reg_controls():
    """The RegControls ferrofire can run in time mode (README.md, "Controls"); the rest are warned about."""
    out = []
    ok = d.RegControls.First()
    while ok:
        name, tr, w = d.RegControls.Name(), d.RegControls.Transformer().lower(), d.RegControls.Winding()
        d.Circuit.SetActiveElement("RegControl." + name)
        phase = d.Properties.Value("PTphase") or "1"  # empty is the default, phase 1
        c = {"transformer": tr, "winding": w, "vreg": d.RegControls.ForwardVreg(), "band": d.RegControls.ForwardBand(),
             "ptratio": d.RegControls.PTRatio(), "delay": d.RegControls.Delay(), "tapdelay": d.RegControls.TapDelay(),
             "maxtapchange": d.RegControls.MaxTapChange()}
        unsupported = [why for why, is_set in (
            ("a remote regulated bus", d.RegControls.MonitoredBus()), ("reversible", d.RegControls.IsReversible()),
            ("vlimit", d.RegControls.VoltageLimit()), ("another tap winding", d.RegControls.TapWinding() != w),
            ("inversetime", d.Properties.Value("inversetime").lower()[:1] in ("y", "t")),
            (f"PTphase {phase}", not phase.isdigit())) if is_set]
        if d.RegControls.ForwardR() or d.RegControls.ForwardX():
            print(f"warning: regcontrol {name}: line-drop compensation (R, X) is not modelled and is ignored", file=sys.stderr)
        select("transformer", tr)
        d.Transformers.Wdg(w)
        phases = d.CktElement.NumPhases()
        if d.Transformers.IsDelta():
            unsupported.append("a delta winding")
        c["ptphase"] = int(phase) if phase.isdigit() else 1
        c["base_volts"] = d.Transformers.kV() * 1e3 / (math.sqrt(3) if phases > 1 else 1)
        if unsupported:
            skip("regcontrol", name, ", ".join(unsupported))
        else:
            out.append(c)
        d.RegControls.Name(name)
        ok = d.RegControls.Next()
    return out


def cap_controls():
    """The CapControls of type kvar on a one-step capacitor (README.md, "Controls"); the rest are warned about."""
    out = []
    for name in [n for n in d.CapControls.AllNames() if n.lower() != "none"]:
        d.CapControls.Name(name)
        cap, element = d.CapControls.Capacitor().lower(), d.CapControls.MonitoredObj().lower()
        d.Circuit.SetActiveElement("CapControl." + name)
        kind, phase = d.Properties.Value("type").lower(), d.Properties.Value("PTPhase") or "1"
        c = {"capacitor": cap, "element": element, "terminal": d.CapControls.MonitoredTerm(),
             "on_kvar": d.CapControls.ONSetting(), "off_kvar": d.CapControls.OFFSetting(),
             "volt_override": bool(d.CapControls.UseVoltOverride()), "vmin": d.CapControls.Vmin(),
             "vmax": d.CapControls.Vmax(), "ptratio": d.CapControls.PTRatio(), "delay": d.CapControls.Delay(),
             "delayoff": d.CapControls.DelayOff(), "deadtime": d.CapControls.DeadTime(),
             "ptphase": int(phase) if phase.isdigit() else 1}
        select("capacitor", cap)
        if kind != "kvar":
            skip("capcontrol", name, f"type {kind}")
        elif d.Capacitors.NumSteps() != 1 or list(d.Capacitors.States()) != [1]:
            skip("capcontrol", name, "the capacitor has several steps or is open at the base state")
        elif not phase.isdigit():
            skip("capcontrol", name, f"PTPhase {phase}")
        else:
            out.append(c)
    return out


def pu_pairs(flat):
    return [flat[i : i + 2] for i in range(0, len(flat), 2)]


def side(no, v, c, p):
    out = {}
    for k, a, b, w in zip(no, v, c, p):
        out["p" + str(k).replace("0", "n")] = list(a) + list(b) + list(w)
    return out


def sides():
    """pybennu's `__get_voltcurpow_2_terminal` (one terminal for loads and capacitors): the first and last
    `NumConductors` entries, keyed by node number, as (voltage mag/ang, current mag/ang, power) six-lists."""
    nc = d.CktElement.NumConductors()
    no = d.CktElement.NodeOrder()
    v, c, p = (pu_pairs(f()) for f in (d.CktElement.VoltagesMagAng, d.CktElement.CurrentsMagAng, d.CktElement.Powers))
    return [side(no[s], v[s], c[s], p[s]) for s in (slice(None, nc), slice(-nc, None))]


def put(tags, prefix, fields, vals):
    tags.update({f"{prefix}.{f}": float(x) for f, x in zip(fields, vals)})


def zero(prefix, names):
    return {f"{prefix}.{n}": 0.0 for n in names}


QUANT = ("voltage_mag", "voltage_ang", "current_mag", "current_ang", "real_power", "reactive_power")


def bus_tags(tags):
    for name in d.Circuit.AllBusNames():
        pre = f"bus_{name}"
        tags.update(zero(pre, [f"voltage_{q}_p{k}" for k in (1, 2, 3) for q in ("mag", "ang")]))
        d.Circuit.SetActiveBus(name)
        vals = d.Bus.puVmagAngle()
        for k in range(min(3, len(vals) // 2)):
            put(tags, pre, (f"voltage_mag_p{k + 1}", f"voltage_ang_p{k + 1}"), vals[2 * k : 2 * k + 2])


def one_terminal_tags(tags, cls, prefix, extra):
    for name in element_names(cls):
        pre = f"{prefix}_{name}"
        select(cls, name)
        names = ["active"] + list(extra) + [f"{q}_{k}" for k in PHASES for q in QUANT]
        tags.update(zero(pre, names))
        tags[f"{pre}.active"] = float(d.CktElement.Enabled())
        tags.update({f"{pre}.{k}": float(v) for k, v in static_fields(cls).items()})
        if d.CktElement.Enabled():
            for k, vals in sides()[0].items():
                put(tags, pre, [f"{q}_{k}" for q in QUANT], vals)


def branch_tags(tags):
    for name in element_names("line"):
        pre = f"branch_{name}"
        select("line", name)
        tags.update(zero(pre, ["active", "resistance", "reactance", "charging"] + [
            f"{q}_{s}_{k}" for k in PHASES for s in ("src", "dst") for q in QUANT]))
        tags[f"{pre}.active"] = float(d.CktElement.Enabled())
        tags.update({f"{pre}.{k}": float(v) for k, v in line_static().items()})
        if not d.CktElement.Enabled():
            continue
        src, dst = sides()
        for k, vals in src.items():
            # pybennu bug kept: the neutral's source-side power goes to `real_power_pn`, which is not a published field
            keep = QUANT if k != "pn" else QUANT[:4]
            put(tags, pre, [f"{q}_src_{k}" for q in keep], vals[: len(keep)])
            put(tags, pre, [f"{q}_dst_{k}" for q in QUANT], dst.get(k, [0.0] * 6))


def transformer_tags(tags):
    for name in element_names("transformer"):
        pre = f"transformer_{name}"
        select("transformer", name)
        names = ["active", "num_windings", "tap_setting_wdg1", "tap_setting_wdg2"]
        names += [f"{n}_wdg{w}" for w in (1, 2) for n in ("kva_rating", "num_taps", "min_tap", "max_tap")]
        names += [f"wdg{w}_resistance" for w in (1, 2, 3)] + ["reactance_wdg1_wdg3", "reactance_wdg2_wdg3"]
        names += [f"{q}_wdg{w}_{k}" for k in PHASES for w in (1, 2, 3) for q in QUANT[:4]]
        names += [f"{q}_{k}" for k in PHASES for q in QUANT[4:]]
        tags.update(zero(pre, names))
        tags[f"{pre}.active"] = float(d.CktElement.Enabled())
        tags.update({f"{pre}.{k}": float(v) for k, v in transformer_static().items()})
        for w in (1, 2):
            d.Transformers.Wdg(w)
            tags[f"{pre}.tap_setting_wdg{w}"] = float(d.Transformers.Tap())
        if not d.CktElement.Enabled():
            continue
        w1, w2 = sides()
        for k, vals in w1.items():  # pybennu keys on winding 1's phases and pads winding 2's missing ones with zeros
            put(tags, pre, [f"{q}_wdg1_{k}" for q in QUANT[:4]], vals[:4])
            put(tags, pre, [f"{q}_wdg2_{k}" for q in QUANT[:4]], w2.get(k, [0.0] * 6)[:4])
            put(tags, pre, [f"real_power_{k}", f"reactive_power_{k}"], vals[4:6])


def reference_tags():
    tags = {}
    bus_tags(tags)
    one_terminal_tags(tags, "load", "load", [])
    one_terminal_tags(tags, "capacitor", "shunt", ["rated_reactive_power"])
    branch_tags(tags)
    transformer_tags(tags)
    assert all(math.isfinite(x) for x in tags.values()), "a reference tag is not finite"
    return tags


VMIN, VMAX = 0.95, 1.05


def phase_current():
    """The largest phase current at terminal 1 of the active element, in amperes (the first `NumConductors` entries of
    `CurrentsMagAng`, phase nodes 1 to 3 only)."""
    nc = d.CktElement.NumConductors()
    mags = d.CktElement.CurrentsMagAng()[0 : 2 * nc : 2]
    return max([m for m, k in zip(mags, d.CktElement.NodeOrder()[:nc]) if k in (1, 2, 3)], default=0.0)


def reference_report(elements, regs, order, v, kv):
    """What the Rust feeder report must reproduce: per-unit voltage of every phase node, loading (percent of NormAmps) of
    every rated element, and the violations. Rated: not a switch, not a regulator, norm_amps above 0, enabled."""
    nodes = {}
    for name, volt, base in zip(order, v, kv):
        bus, num = name.split(".")
        if int(num) in (1, 2, 3) and abs(volt) > 0:
            nodes[f"bus_{bus.lower()}.{num}"] = float(abs(volt) / (base * 1000))
    loading = {}
    regulated = {r["transformer"] for r in regs}
    for e in elements:
        rated = e["class"] in ("line", "transformer") and not e["switch"] and e["enabled"] and e["norm_amps"] > 0
        if rated and not (e["class"] == "transformer" and e["name"] in regulated):
            select(e["class"], e["name"])
            device = ("branch_" if e["class"] == "line" else "transformer_") + e["name"]
            loading[device] = 100 * phase_current() / e["norm_amps"]
    low = [["low_voltage", n] for n, x in sorted(nodes.items()) if x < VMIN]
    high = [["high_voltage", n] for n, x in sorted(nodes.items()) if x > VMAX]
    hot = [["thermal", n] for n, x in sorted(loading.items()) if x > 100]
    return {"vmin": VMIN, "vmax": VMAX, "nodes": nodes, "loading": loading, "violations": low + high + hot}


def buses(ix):
    out = []
    for name in d.Circuit.AllBusNames():
        d.Circuit.SetActiveBus(name)
        ph = [int(k) for k in d.Bus.Nodes() if k]
        out.append({"name": name, "nodes": [ix[f"{name.upper()}.{k}"] for k in ph], "phases": ph})
    return out


def node_kv(order):
    kv = {}
    for name in d.Circuit.AllBusNames():
        d.Circuit.SetActiveBus(name)
        kv[name.upper()] = d.Bus.kVBase()
    return [kv[n.split(".")[0]] for n in order]


def export(master, out, load_model1, controls=True):
    out = os.path.abspath(out)  # prepare() changes directory
    prepare(master, load_model1)
    order = node_order()
    ix = {s: i for i, s in enumerate(order)}
    v = node_voltages()
    elements = [element_record(c, n, ix) for c in CLASSES for n in element_names(c)]
    loads = load_pieces(ix)
    y = system_y()
    assert len(order) == len(v) and max(r for r, _ in y) < len(order)
    err = check_y(assemble(elements, loads), y)
    doc = {"format": FORMAT, "version": VERSION, "name": d.Circuit.Name().lower(), "master": os.path.basename(master),
           "opendss": d.Basic.Version().split(";")[0], "load_model1": bool(load_model1)}
    kv = node_kv(order)
    doc.update({"buses": buses(ix), "elements": elements, "loads": loads, "regulators": regulators(),
                "source": source_record(elements, loads, y, v),
                "y": [[r, c, val.real, val.imag] for (r, c), val in sorted(y.items())]})
    for key, rows in (("reg_controls", reg_controls()), ("cap_controls", cap_controls())) if controls else ():
        if rows:  # an optional section: a file without one has no controls and every tap and capacitor is manual
            doc[key] = rows
    tags = reference_tags()
    report = reference_report(elements, doc["regulators"], order, v, kv)
    floating = []
    for rec in elements:
        if not rec["enabled"]:
            fill_disabled(rec, order, ix, kv, floating)
    doc.update({"nodes": order, "node_kv": kv, "floating": floating,
                "reference": {"v": pairs(v) + [[0.0, 0.0]] * len(floating), "tags": tags, "report": report}})
    with open(out, "w") as f:
        json.dump(doc, f, separators=(",", ":"), allow_nan=False)
    print(f"{out}: {len(order)} nodes ({len(floating)} floating), {len(elements)} elements, {len(loads)} load pieces, "
          f"{len(y)} Y entries, assembled-Y error {err:.2e} (relative), {len(tags)} reference tags")


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    assert len(args) == 2, __doc__
    export(args[0], args[1], "--load-model1" in sys.argv, "--no-controls" not in sys.argv)
