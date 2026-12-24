"""Golden IEC 60909 short circuit currents for src/power/sc.rs (never committed except the two offline cases; see the Makefile).

  uv run ... --with pandapower==3.5.6 ... python -I -W ignore tests/golden/gen_sc.py pandapower <dir> <case>...

Reads <dir>/<case>.py with gen_pandapower.load (a case without baseKV gets 100 kV) and converts it with from_ppc. It does not
use the end swap of gen_pandapower.run: calc_sc ignores the tap, so the swap would only scale r and x by the tap squared.
Sets the defaults of sc.rs on the net:
  ext_grid s_sc_max_mva 10000, rx_max 0.1, x0x_max 1, r0x0_max 0.1;
  gen vn_kv = bus vn_kv, sn_mva = MBASE (baseMVA when MBASE is 0), xdss_pu 0.2, rdss_ohm = 0.05 xdss vn^2 / sn, cos_phi 0.85;
  line r0 = 3 r, x0 = 3 x, c0 = c;
  trafo sn_mva = baseMVA (vk_percent and vkr_percent rescaled to it), vk0 = vk, vkr0 = vkr, mag0_percent 100, mag0_rx 0,
  si0_hv_partial 0.9, vector_group YNyn.
Every sgen is set out of service. An impedance element (a branch with TAP 0 between two base voltages) becomes a transformer,
as in sc.rs. A case with two generators on one bus or a generator on a PQ bus is
skipped with a printed line. Runs calc_sc(case="max", fault="3ph") and fault="1ph" for four variants:
  default; dyn (every transformer Dyn); ynd (every transformer YNd);
  custom (grid 5000 MVA, rx 0.2, x0x 2, r0x0 0.2; the generator on the lowest bus number: xdss 0.15, rdss 0.01 pu, sn 250 MVA,
  cos_phi 0.9; the first line in case order: r0 0.05, x0 0.3, b0 0.1 system per unit; the first transformer, if any: Dyn, sn 200 MVA).
Writes <dir>/sc_<case>.json: {case, tools.pandapower, variants: {name: {buses: bus numbers, ik3_pu, ik1_pu, z1: [[re, im]],
z0: [[re, im]]}}}, per unit on baseMVA and the bus vn_kv. A NaN or infinite value is null. z0 and ik1_pu are null where |Z0kk|
is above 1e9 per unit (a group with no path to ground: pandapower keeps an open transformer as a 1e20 branch).
"""
import importlib.util, json, math, os, sys

mode, out, cases = sys.argv[1], sys.argv[2], sys.argv[3:]
assert mode == "pandapower", mode
sys.argv = [sys.argv[0], out]  # gen_pandapower.py reads its output directory from argv[1]
spec = importlib.util.spec_from_file_location("gen_pandapower", os.path.join(os.path.dirname(os.path.abspath(__file__)), "gen_pandapower.py"))
gp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gp)
np, pp = gp.np, gp.pp
from pandapower.shortcircuit import calc_sc

GEN_BUS, MBASE, BUS_TYPE, PQ = 0, 6, 1, 1


def num(x):
    return float(x) if math.isfinite(x) else None


def impedance_to_trafo(net, ppc):
    """from_ppc makes an impedance element of a branch with TAP 0 between two base voltages. For sc.rs, as in IEC 60909, such
    a branch is a transformer (ratio 1, K_T, a vector group), so it becomes one here. Its charging is dropped: neither side
    uses it in a transformer."""
    lb = net._from_ppc_lookups["branch"]
    vn = net.bus.vn_kv
    for row in np.flatnonzero((lb.element_type == "impedance").values):
        f, t, r, x = ppc["branch"][row, :4]
        hv, lv = (int(t), int(f)) if vn[int(t)] > vn[int(f)] else (int(f), int(t))
        e = pp.create_transformer_from_parameters(
            net, hv, lv, sn_mva=ppc["baseMVA"], vn_hv_kv=vn[hv], vn_lv_kv=vn[lv], vkr_percent=100 * r,
            vk_percent=100 * math.copysign(math.hypot(r, x), x), pfe_kw=0.0, i0_percent=0.0)
        lb.loc[lb.index[row], ["element_type", "element"]] = "trafo", e
    net.impedance.drop(net.impedance.index, inplace=True)


def prepare(ppc, variant):
    """The net of one variant, with every short circuit parameter set; None when the case is outside the port's roles."""
    net = gp.from_ppc(ppc, f_hz=60)
    S = ppc["baseMVA"]
    gb = ppc["gen"][:, GEN_BUS].astype(int)
    types = dict(zip(ppc["bus"][:, 0].astype(int), ppc["bus"][:, BUS_TYPE]))
    if len(set(gb)) < len(gb) or any(types[b] == PQ for b in gb):
        return None
    impedance_to_trafo(net, ppc)
    net.sgen["in_service"] = False
    eg = net.ext_grid
    eg["s_sc_max_mva"], eg["rx_max"], eg["x0x_max"], eg["r0x0_max"] = 10000.0, 0.1, 1.0, 0.1
    if variant == "custom":
        eg["s_sc_max_mva"], eg["rx_max"], eg["x0x_max"], eg["r0x0_max"] = 5000.0, 0.2, 2.0, 0.2
    vn = net.bus.vn_kv
    lk = net._from_ppc_lookups["gen"]
    for row, (t, e) in enumerate(zip(lk.element_type, lk.element.astype(int))):
        if t != "gen":
            continue
        g = net.gen
        g.at[e, "vn_kv"] = vn[g.at[e, "bus"]]
        sn = ppc["gen"][row, MBASE] if ppc["gen"][row, MBASE] > 0 else S
        g.at[e, "sn_mva"], g.at[e, "xdss_pu"], g.at[e, "cos_phi"] = sn, 0.2, 0.85
        g.at[e, "rdss_ohm"] = 0.05 * 0.2 * g.at[e, "vn_kv"] ** 2 / sn
    if variant == "custom" and len(net.gen):
        e = net.gen.bus.idxmin()
        v = net.gen.at[e, "vn_kv"]
        net.gen.loc[e, ["xdss_pu", "rdss_ohm", "sn_mva", "cos_phi"]] = 0.15, 0.01 * v ** 2 / 250, 250.0, 0.9
    ln = net.line
    ln["r0_ohm_per_km"], ln["x0_ohm_per_km"], ln["c0_nf_per_km"] = 3 * ln.r_ohm_per_km, 3 * ln.x_ohm_per_km, ln.c_nf_per_km
    tr = net.trafo
    tr["vk_percent"] *= S / tr.sn_mva
    tr["vkr_percent"] *= S / tr.sn_mva
    tr["sn_mva"] = S
    tr["vector_group"] = {"dyn": "Dyn", "ynd": "YNd"}.get(variant, "YNyn")
    tr["mag0_percent"], tr["mag0_rx"], tr["si0_hv_partial"] = 100.0, 0.0, 0.9
    if variant == "custom":
        lb = net._from_ppc_lookups["branch"]
        kinds = list(zip(lb.element_type, lb.element.astype(int)))
        lines = [e for t, e in kinds if t == "line"]
        trafos = [e for t, e in kinds if t == "trafo"]
        if lines:
            e = lines[0]
            z = vn[ln.at[e, "from_bus"]] ** 2 / S / ln.at[e, "length_km"]
            ln.loc[e, ["r0_ohm_per_km", "x0_ohm_per_km"]] = 0.05 * z, 0.3 * z
            ln.at[e, "c0_nf_per_km"] = 0.1 / (2 * math.pi * net.f_hz * 1e-9 * z)
        if trafos:
            e = trafos[0]
            tr.loc[e, ["vk_percent", "vkr_percent"]] = tr.loc[e, ["vk_percent", "vkr_percent"]] * 200 / S
            tr.at[e, "sn_mva"], tr.at[e, "vector_group"] = 200.0, "Dyn"
    tr["vk0_percent"], tr["vkr0_percent"] = tr.vk_percent, tr.vkr_percent
    return net


for name in cases:
    ppc = gp.load(name)
    ids = ppc["bus"][:, 0].astype(int)
    variants = {}
    for variant in ("default", "dyn", "ynd", "custom"):
        net = prepare(ppc, variant)
        if net is None:
            break
        vn, S = net.bus.vn_kv.loc[ids].values, ppc["baseMVA"]
        ibase, zbase = S / (math.sqrt(3) * vn), vn ** 2 / S
        calc_sc(net, case="max", fault="3ph")
        r3 = net.res_bus_sc.loc[ids]
        calc_sc(net, case="max", fault="1ph")
        r1 = net.res_bus_sc.loc[ids]
        z1 = (r3.rk_ohm.values + 1j * r3.xk_ohm.values) / zbase
        z0 = (r1.rk0_ohm.values + 1j * r1.xk0_ohm.values) / zbase
        grounded = np.abs(z0) <= 1e9  # NaN compares False
        variants[variant] = {
            "buses": [int(b) for b in ids],
            "ik3_pu": [num(x) for x in r3.ikss_ka.values / ibase],
            "ik1_pu": [num(x) if g else None for x, g in zip(r1.ikss_ka.values / ibase, grounded)],
            "z1": [[num(z.real), num(z.imag)] if np.isfinite(z) else None for z in z1],
            "z0": [[num(z.real), num(z.imag)] if g else None for z, g in zip(z0, grounded)],
        }
    if not variants:
        print("sc golden: skipped", name, "(two generators on a bus or a generator on a PQ bus)")
        continue
    json.dump({"case": name, "tools": {"pandapower": gp.TOOL}, "variants": variants}, open(os.path.join(out, "sc_" + name + ".json"), "w"))
    print("sc golden (pandapower) written for", name, "to", out)
