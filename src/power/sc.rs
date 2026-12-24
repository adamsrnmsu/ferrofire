//! IEC 60909 maximum short circuit currents (3-phase and line-to-ground) at every bus of the grid island. A port of
//! pandapower 3.5.6 `calc_sc(case="max")` for the elements a MATPOWER case has: `c = 1.1` at every bus, flat 1.0 pu before
//! the fault, no fault impedance. Loads, shunts, line charging (positive sequence), taps and phase shifts are not used.
//! Typical values fill the sequence data a case lacks; `Params` replaces them per grid, generator and branch.
//!
//! Copyright (c) 2016-2026 University of Kassel, Fraunhofer Institute for Energy Economics and Energy System Technology
//! (IEE) Kassel, and individual contributors. All rights reserved.
//! pandapower is BSD 3-clause licensed; the full notice is in the NOTICE file at the repository root.
//! Port copyright (c) 2026 Ryan Adams, MIT.

use super::case::*;
use super::lu;
use super::pf::{ext2int, reachable, Net};
use num_complex::Complex64 as C;
use serde::{Deserialize, Serialize};

pub const C_MAX: f64 = 1.1;
pub const S_SC_MVA: f64 = 10000.0;
pub const RX: f64 = 0.1;
pub const X0X: f64 = 1.0;
pub const R0X0: f64 = 0.1;
/// Subtransient reactance, per unit on the machine base.
pub const XDSS: f64 = 0.2;
/// R''d = 0.05 X''d: IEC 60909-0 for a generator of 100 MVA or more above 1 kV.
pub const RDSS_X: f64 = 0.05;
pub const COS_PHI: f64 = 0.85;
/// The HV share of the zero sequence leakage impedance of a YNyn transformer.
pub const SI0_HV: f64 = 0.9;
pub const FEEDER_SC: &str =
    "Short circuit covers balanced cases. A feeder report has voltage and current only.";
const MBASE: usize = 6;

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GridSc {
    pub s_sc_mva: Option<f64>,
    pub rx: Option<f64>,
    pub x0x: Option<f64>,
    pub r0x0: Option<f64>,
}

/// `xdss` and `rdss` per unit on `sn_mva`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GenSc {
    pub xdss: Option<f64>,
    pub rdss: Option<f64>,
    pub sn_mva: Option<f64>,
    pub cos_phi: Option<f64>,
}

/// A line takes `r0`, `x0`, `b0` (system per unit), a transformer `sn_mva` and `vector_group`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BranchSc {
    pub r0: Option<f64>,
    pub x0: Option<f64>,
    pub b0: Option<f64>,
    pub sn_mva: Option<f64>,
    pub vector_group: Option<Vg>,
}

type Rule = (&'static str, Option<f64>, &'static str, fn(f64) -> bool);

/// The first value of `rules` that is not finite or fails its test, as an error naming `who` and the field.
fn check(who: &str, rules: &[Rule]) -> Result<(), String> {
    for &(field, v, need, ok) in rules {
        if let Some(x) = v.filter(|&x| !x.is_finite() || !ok(x)) {
            return Err(format!(
                "power.short_circuit: {who} {field} is {x}, it must be {need}"
            ));
        }
    }
    Ok(())
}

fn above0(x: f64) -> bool {
    x > 0.0
}

fn from0(x: f64) -> bool {
    x >= 0.0
}

impl GridSc {
    pub fn check(&self) -> Result<(), String> {
        check(
            "grid",
            &[
                ("s_sc_mva", self.s_sc_mva, "above 0", above0),
                ("rx", self.rx, "0 or above", from0),
                ("x0x", self.x0x, "above 0", above0),
                ("r0x0", self.r0x0, "0 or above", from0),
            ],
        )
    }
}

impl GenSc {
    pub fn check(&self, who: &str) -> Result<(), String> {
        check(
            who,
            &[
                ("xdss", self.xdss, "above 0", above0),
                ("rdss", self.rdss, "0 or above", from0),
                ("sn_mva", self.sn_mva, "above 0", above0),
                ("cos_phi", self.cos_phi, "above 0 and at most 1", |x| {
                    0.0 < x && x <= 1.0
                }),
            ],
        )
    }
}

impl BranchSc {
    /// A line takes `r0`, `x0`, `b0`; a transformer takes `sn_mva`, `vector_group`. The other keys are refused.
    /// A line also needs an effective `r0` or `x0` above 0: a missing one is 3 times the line value.
    pub fn check(&self, who: &str, transformer: bool, row: &BranchRow) -> Result<(), String> {
        let wrong: [(&str, bool); 5] = [
            ("r0", self.r0.is_some()),
            ("x0", self.x0.is_some()),
            ("b0", self.b0.is_some()),
            ("sn_mva", self.sn_mva.is_some()),
            ("vector_group", self.vector_group.is_some()),
        ];
        let off = if transformer { 0..3 } else { 3..5 };
        if let Some((f, _)) = wrong[off].iter().find(|w| w.1) {
            let kind = if transformer {
                "a transformer"
            } else {
                "a line"
            };
            return Err(format!(
                "power.short_circuit: {who} is {kind}, it does not take {f}"
            ));
        }
        if !transformer
            && self.r0.unwrap_or(3.0 * row[BR_R]) == 0.0
            && self.x0.unwrap_or(3.0 * row[BR_X]) == 0.0
        {
            return Err(format!(
                "power.short_circuit: {who} r0 and x0 are both 0, one must be above 0"
            ));
        }
        check(
            who,
            &[
                ("r0", self.r0, "0 or above", from0),
                ("x0", self.x0, "0 or above", from0),
                ("b0", self.b0, "any finite number", |_| true),
                ("sn_mva", self.sn_mva, "above 0", above0),
            ],
        )
    }
}

/// Transformer vector group; the first letter is the HV winding.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Vg {
    YNyn,
    Dyn,
    YNd,
}

/// Overrides by case row (`gens` by generator row, `branches` by branch row); a missing row or field is the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params {
    pub grid: GridSc,
    pub gens: Vec<GenSc>,
    pub branches: Vec<BranchSc>,
}

/// One bus. `z1`, `z0` are `[re, im]` of the diagonal of the impedance matrices, system per unit.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ScRow {
    pub bus: String,
    pub kv: Option<f64>,
    pub ik3_pu: f64,
    pub ik3_ka: Option<f64>,
    pub sk3_mva: f64,
    pub ik1_pu: Option<f64>,
    pub ik1_ka: Option<f64>,
    pub z1: [f64; 2],
    pub z0: Option<[f64; 2]>,
}

/// What still uses a default: the grid (any field), the generator sources and branches with any default field.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Assumed {
    pub grid: bool,
    pub gens: Vec<String>,
    pub branches: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ShortCircuit {
    /// The buses reached from a grid bus, in case order.
    pub rows: Vec<ScRow>,
    pub unreached: Vec<String>,
    pub zero_seq: Option<String>,
    pub assumed: Assumed,
}

fn kv_of(case: &Case, n: f64) -> Option<f64> {
    case.bus.iter().find(|b| b[BUS_I] == n).map(|b| b[BASE_KV])
}

/// TAP not 0 and not 1, a phase shift, or two base voltages (pandapower `from_ppc` makes the last kind an impedance
/// when it has no tap or shift).
pub fn is_transformer(case: &Case, row: usize) -> bool {
    let b = &case.branch[row];
    (b[TAP] != 0.0 && b[TAP] != 1.0)
        || b[SHIFT] != 0.0
        || kv_of(case, b[F_BUS]) != kv_of(case, b[T_BUS])
}

type Entry = (usize, usize, f64, f64);

/// The two sequence networks of the island, built element by element.
struct Seq {
    base: f64,
    /// Series entries, then the shunts `y1`, `y0` go on the diagonal.
    e1: Vec<Entry>,
    e0: Vec<Entry>,
    y1: Vec<C>,
    y0: Vec<C>,
    /// Union-find parent over the zero sequence series paths.
    up: Vec<usize>,
}

fn series(e: &mut Vec<Entry>, f: usize, t: usize, y: C) {
    e.extend([
        (f, f, y.re, y.im),
        (t, t, y.re, y.im),
        (f, t, -y.re, -y.im),
        (t, f, -y.re, -y.im),
    ]);
}

fn top(up: &[usize], mut i: usize) -> usize {
    while up[i] != i {
        i = up[i];
    }
    i
}

impl Seq {
    fn series0(&mut self, f: usize, t: usize, y: C) {
        series(&mut self.e0, f, t, y);
        let (a, b) = (top(&self.up, f), top(&self.up, t));
        self.up[a] = b;
    }

    fn line(&mut self, b: &BranchRow, (f, t): (usize, usize), o: &BranchSc) {
        series(&mut self.e1, f, t, 1.0 / C::new(b[BR_R], b[BR_X]));
        let z0 = C::new(o.r0.unwrap_or(3.0 * b[BR_R]), o.x0.unwrap_or(3.0 * b[BR_X]));
        self.series0(f, t, 1.0 / z0);
        let half = C::new(0.0, o.b0.unwrap_or(b[BR_B]) / 2.0);
        self.y0[f] += half;
        self.y0[t] += half;
    }

    /// Ratio 1, no shift, impedance times K_T. Zero sequence by vector group (pandapower's pi model): YNyn the T model of
    /// the leakage split SI0_HV : 1 - SI0_HV and the magnetizing branch, Dyn a shunt at the LV bus, YNd one at the HV bus.
    fn transformer(&mut self, b: &BranchRow, (hv, lv): (usize, usize), o: &BranchSc) {
        let z = C::new(b[BR_R], b[BR_X]);
        let sn = o.sn_mva.unwrap_or(self.base);
        let zk = z * (0.95 * C_MAX / (1.0 + 0.6 * b[BR_X].abs() * sn / self.base));
        series(&mut self.e1, hv, lv, 1.0 / zk);
        match o.vector_group.unwrap_or(Vg::YNyn) {
            Vg::YNyn => {
                let (z1, z2) = (SI0_HV * zk, (1.0 - SI0_HV) * zk);
                // the magnetizing branch: 100 percent of |z|, pure reactance, no K_T (pandapower mag0_percent 100, mag0_rx 0;
                // it takes the sign of x there)
                let z3 = C::new(0.0, z.norm().copysign(b[BR_X]));
                let zt = z1 * z2 + z2 * z3 + z1 * z3;
                self.series0(hv, lv, z3 / zt);
                self.y0[hv] += z2 / zt;
                self.y0[lv] += z1 / zt;
            }
            Vg::Dyn => self.y0[lv] += 1.0 / zk,
            Vg::YNd => self.y0[hv] += 1.0 / zk,
        }
    }
}

/// The grid shunt (positive, zero) of a Thevenin source of `s_sc_mva` at `c = C_MAX`.
fn grid_y(g: &GridSc, base: f64) -> (C, C) {
    let rx = g.rx.unwrap_or(RX);
    let x = C_MAX / (g.s_sc_mva.unwrap_or(S_SC_MVA) / base) / rx.hypot(1.0);
    let x0 = g.x0x.unwrap_or(X0X) * x;
    (
        1.0 / C::new(rx * x, x),
        1.0 / C::new(g.r0x0.unwrap_or(R0X0) * x0, x0),
    )
}

/// A generator source's positive shunt: Z''d on the system base, times its own K_G.
fn gen_y(o: &GenSc, mbase: f64, base: f64) -> C {
    let xdss = o.xdss.unwrap_or(XDSS);
    let sn = o.sn_mva.unwrap_or(if mbase > 0.0 { mbase } else { base });
    let cos = o.cos_phi.unwrap_or(COS_PHI);
    let kg = C_MAX / (1.0 + xdss * (1.0 - cos * cos).max(0.0).sqrt());
    1.0 / (C::new(o.rdss.unwrap_or(RDSS_X * xdss), xdss) * (base / sn) * kg)
}

/// Generator rows of the island: the first on each REF bus is the grid, every other one a source.
fn grid_gens(n: &Net) -> Vec<bool> {
    (0..n.gen.len())
        .map(|k| n.bus[n.gbus[k]][BUS_TYPE] == REF && (k == 0 || n.gbus[k - 1] != n.gbus[k]))
        .collect()
}

/// The in-service buses a grid bus reaches: the island, and the names of the rest. `what` names the calculation in the error.
pub(super) fn island(case: &Case, what: &str) -> Result<(Net, Vec<String>), String> {
    let whole = ext2int(case, &vec![false; case.bus.len()])?;
    let grid = grid_gens(&whole);
    let roots: Vec<usize> = (0..whole.gen.len())
        .filter(|&k| grid[k])
        .map(|k| whole.gbus[k])
        .collect();
    if roots.is_empty() {
        return Err(format!(
            "{what} needs a reference bus with a generator in service"
        ));
    }
    let mut off = vec![true; case.bus.len()];
    let mut unreached = vec![];
    for (r, s) in whole.bus_ext.iter().zip(reachable(&whole, &roots)) {
        off[*r] = !s;
        if !s {
            unreached.push(bus_name(case, *r));
        }
    }
    Ok((ext2int(case, &off)?, unreached))
}

pub(super) fn bus_name(case: &Case, r: usize) -> String {
    format!("bus-{}", case.bus[r][BUS_I] as i64)
}

/// Diagonal of the inverse of a complex matrix.
fn inverse_diag(n: usize, e: &[Entry]) -> Result<Vec<C>, String> {
    let a = lu::Csc::from_complex(n, e);
    let f = lu::refactor(&lu::order(&a), &a)?;
    // ponytail: one sparse factorization, then one solve per bus (n solves of a 2n real system); selected inversion if large cases come
    Ok((0..n)
        .map(|k| {
            let mut b = vec![0.0; 2 * n];
            b[2 * k] = 1.0;
            let x = f.solve(b);
            C::new(x[2 * k], x[2 * k + 1])
        })
        .collect())
}

fn diag(e: &mut Vec<Entry>, y: &[C], keep: &[Option<usize>]) {
    for (i, v) in y.iter().enumerate() {
        if let Some(j) = keep[i] {
            e.push((j, j, v.re, v.im));
        }
    }
}

/// The sequence networks of the island and its generator sources (case rows).
fn build(case: &Case, n: &Net, p: &Params) -> (Seq, Vec<usize>) {
    let nb = n.bus.len();
    let (g1, g0) = grid_y(&p.grid, n.base);
    let gen_y0 = C::new(0.5e-3, -0.5e-3) / n.base;
    let mut s = Seq {
        base: n.base,
        e1: vec![],
        e0: vec![],
        y1: vec![C::default(); nb],
        y0: vec![C::default(); nb],
        up: (0..nb).collect(),
    };
    let mut sources = vec![];
    for (k, is_grid) in grid_gens(n).into_iter().enumerate() {
        let b = n.gbus[k];
        if is_grid {
            s.y1[b] += g1;
            s.y0[b] = g0;
            continue;
        }
        let r = n.gen_ext[k];
        sources.push(r);
        s.y1[b] += gen_y(
            &p.gens.get(r).cloned().unwrap_or_default(),
            n.gen[k][MBASE],
            n.base,
        );
        // pandapower's zero sequence shunt at a generator bus, 1 / (1e3 + 1e3 j) MW, once per bus and never on a grid bus:
        // it keeps the bus from floating, and the goldens need it
        if s.y0[b] == C::default() {
            s.y0[b] = gen_y0;
        }
    }
    for (k, b) in n.br.iter().enumerate() {
        let (r, f, t) = (n.br_ext[k], n.fb[k], n.tb[k]);
        let o = p.branches.get(r).cloned().unwrap_or_default();
        if !is_transformer(case, r) {
            s.line(b, (f, t), &o);
        } else if n.bus[t][BASE_KV] > n.bus[f][BASE_KV] {
            s.transformer(b, (t, f), &o);
        } else {
            s.transformer(b, (f, t), &o);
        }
    }
    sources.sort_unstable();
    (s, sources)
}

fn assumed(
    case: &Case,
    n: &Net,
    p: &Params,
    sources: &[usize],
    devs: (&[String], &[String]),
) -> Assumed {
    let g = &p.grid;
    let gens = sources.iter().filter(|&&r| {
        let o = p.gens.get(r).cloned().unwrap_or_default();
        [o.xdss, o.rdss, o.sn_mva, o.cos_phi].contains(&None)
    });
    let branches = n.br_ext.iter().filter(|&&r| {
        let o = p.branches.get(r).cloned().unwrap_or_default();
        if is_transformer(case, r) {
            o.sn_mva.is_none() || o.vector_group.is_none()
        } else {
            [o.r0, o.x0, o.b0].contains(&None)
        }
    });
    Assumed {
        grid: [g.s_sc_mva, g.rx, g.x0x, g.r0x0].contains(&None),
        gens: gens.map(|&r| devs.0[r].clone()).collect(),
        branches: branches.map(|&r| devs.1[r].clone()).collect(),
    }
}

/// The IEC 60909 maximum short circuit currents at every bus a grid bus reaches.
pub fn short_circuit(
    case: &Case,
    p: &Params,
    gen_dev: &[String],
    branch_dev: &[String],
) -> Result<ShortCircuit, String> {
    let (n, unreached) = island(case, "Short circuit")?;
    let nb = n.bus.len();
    let (mut s, sources) = build(case, &n, p);
    let all: Vec<Option<usize>> = (0..nb).map(Some).collect();
    diag(&mut s.e1, &s.y1, &all);
    let z1 = inverse_diag(nb, &s.e1)
        .map_err(|_| "Short circuit: the positive sequence network is singular".to_string())?;
    // a zero sequence group with no shunt to ground floats: decided from the structure, and only the grounded groups are factored
    let mut grounded = vec![false; nb];
    for i in (0..nb).filter(|&i| s.y0[i] != C::default()) {
        grounded[top(&s.up, i)] = true;
    }
    let mut m = 0;
    let keep: Vec<Option<usize>> = (0..nb)
        .map(|i| {
            grounded[top(&s.up, i)].then(|| {
                m += 1;
                m - 1
            })
        })
        .collect();
    let mut e0: Vec<Entry> = (s.e0.iter())
        .filter_map(|&(i, j, g, b)| Some((keep[i]?, keep[j]?, g, b)))
        .collect();
    diag(&mut e0, &s.y0, &keep);
    // a singular zero sequence network (a resonance) leaves the 3-phase results
    let z0 = inverse_diag(m, &e0).ok();
    let floating: Vec<String> = (0..nb)
        .filter(|&i| keep[i].is_none())
        .map(|i| bus_name(case, n.bus_ext[i]))
        .collect();
    let rows = (0..nb)
        .map(|i| {
            row(
                case,
                &n,
                i,
                z1[i],
                z0.as_ref().and_then(|z| Some(z[keep[i]?])),
            )
        })
        .collect();
    Ok(ShortCircuit {
        rows,
        unreached,
        zero_seq: if z0.is_none() {
            Some(
                "The zero sequence network is singular. There are no line-to-ground currents."
                    .into(),
            )
        } else {
            (!floating.is_empty()).then(|| format!(
                "No path to ground in the zero sequence network for: {}. Set a grounded vector group, such as YNyn, on the transformer that feeds them.",
                floating.join(", ")
            ))
        },
        assumed: assumed(case, &n, p, &sources, (gen_dev, branch_dev)),
    })
}

fn row(case: &Case, n: &Net, i: usize, z1: C, z0: Option<C>) -> ScRow {
    let kv = Some(n.bus[i][BASE_KV]).filter(|&v| v > 0.0);
    let ka = |pu: f64| kv.map(|v| pu * n.base / (3f64.sqrt() * v));
    let ik3 = C_MAX / z1.norm();
    let ik1 = z0.map(|z0| 3.0 * C_MAX / (2.0 * z1 + z0).norm());
    ScRow {
        bus: bus_name(case, n.bus_ext[i]),
        kv,
        ik3_pu: ik3,
        ik3_ka: ka(ik3),
        sk3_mva: ik3 * n.base,
        ik1_pu: ik1,
        ik1_ka: ik1.and_then(ka),
        z1: [z1.re, z1.im],
        z0: z0.map(|z| [z.re, z.im]),
    }
}
