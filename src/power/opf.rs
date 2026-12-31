//! DC optimal power flow (OPF): the generator dispatch with the lowest cost that meets the load inside the generator,
//! branch flow and branch angle limits. A port of the MATPOWER 8.1 legacy DC OPF (`opf_setup`, `dcopf_solver`,
//! `makeAang`, `opf_execute`, https://github.com/MATPOWER/matpower, commit 1a828c7af590714499284e36ee9c81273388c594),
//! BSD 3-clause, notice in NOTICE. It solves the island of the reference generators with `mips::qps_mips`. The AC OPF is
//! in `opf/ac.rs`.
mod ac;

pub use ac::ac_opf;

use super::case::*;
use super::mips::{kkt_side, qps_mips, Exit, Lin, Opts, Solution, MAX_IT};
use super::pf::{make_bdc, Bdc, Net};
use super::sc::{bus_name, island};
use super::{analyze::opts, runpf_retry, Snapshot, DENSE_LIMIT_BYTES};
use serde::Serialize;
use std::f64::consts::PI;

/// MATPOWER `opf.violation`: the MIPS `feastol` of the OPF.
pub const VIOLATION: f64 = 5e-6;
/// A limit binds when its multiplier is above this (MATPOWER `printpf`).
pub const PTOL: f64 = 1e-4;
pub const FEEDER_OPF: &str =
    "OPF covers balanced cases. A feeder report has voltage and current only.";
/// A flow limit at or above this is no limit.
const BIG: f64 = 1e10;
const INF: f64 = f64::INFINITY;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OpfBus {
    pub name: String,
    pub va_deg: f64,
    pub lmp: f64,
    #[serde(flatten)]
    pub ac: Option<AcBus>,
}

/// What only the AC OPF gives for a bus. `lmp_q` in $/MVArh, the voltage `mu` in $/h per p.u.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AcBus {
    pub vm_pu: f64,
    pub vmin_pu: f64,
    pub vmax_pu: f64,
    pub lmp_q: f64,
    pub mu_vmin: f64,
    pub mu_vmax: f64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OpfGen {
    pub name: String,
    pub bus: String,
    pub pg_mw: f64,
    pub pmin_mw: f64,
    pub pmax_mw: f64,
    pub mu_pmin: f64,
    pub mu_pmax: f64,
    #[serde(flatten)]
    pub ac: Option<AcGen>,
}

/// What only the AC OPF gives for a generator. A Q limit that is infinite is no limit.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AcGen {
    pub qg_mvar: f64,
    pub qmin_mvar: f64,
    pub qmax_mvar: f64,
    pub mu_qmin: f64,
    pub mu_qmax: f64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OpfBranch {
    pub name: String,
    pub pf_mw: f64,
    pub rate_a_mw: Option<f64>,
    pub mu_sf: f64,
    pub mu_st: f64,
    pub mu_angmin: f64,
    pub mu_angmax: f64,
    #[serde(flatten)]
    pub ac: Option<AcBranch>,
}

/// What only the AC OPF gives for a branch. `rate_a_mw` is then an MVA limit, and `mu_sf`, `mu_st` are per MVA.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AcBranch {
    pub qf_mvar: f64,
    pub pt_mw: f64,
    pub qt_mvar: f64,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    Pmin,
    Pmax,
    Qmin,
    Qmax,
    Vmin,
    Vmax,
    FlowFrom,
    FlowTo,
    AngMin,
    AngMax,
}

/// A limit that binds. `mu` in $/MWh (MVArh, MVAh), $/h per degree for an angle limit, $/h per p.u. for a voltage limit.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Binding {
    pub name: String,
    pub limit: Limit,
    pub mu: f64,
}

/// `converged` is true in every `Ok`: a run that does not converge is an `Err` with its reason.
#[derive(Serialize, Clone, Debug)]
pub struct OpfResult {
    pub converged: bool,
    pub iterations: usize,
    pub cost: f64,
    pub buses: Vec<OpfBus>,
    pub gens: Vec<OpfGen>,
    pub branches: Vec<OpfBranch>,
    pub binding: Vec<Binding>,
    pub unreached: Vec<String>,
}

/// `opf_setup`: the polynomial cost `[c2, c1, c0]` (P in MW) of one generator. Leading zeros above degree 1 are dropped.
fn cost(row: &[f64], who: &str) -> Result<[f64; 3], String> {
    let none = || format!("OPF needs a cost for every generator in service. {who} has none.");
    let n = *row.get(NCOST).ok_or_else(none)? as usize;
    let mut c = row.get(COST..).and_then(|r| r.get(..n)).ok_or_else(none)?;
    while c.len() > 2 && c[0] == 0.0 {
        c = &c[1..];
    }
    if row[MODEL] != POLYNOMIAL || c.is_empty() || c.len() > 3 {
        return Err("OPF supports polynomial costs of degree 2 or less.".into());
    }
    if !c.iter().all(|x| x.is_finite()) {
        return Err(format!(
            "OPF needs finite cost coefficients. {who} has one that is not."
        ));
    }
    let mut out = [0.0; 3];
    out[3 - c.len()..].copy_from_slice(c);
    Ok(out)
}

/// The cost of each generator of `n`, after a check of its limits.
fn costs(case: &Case, n: &Net, gen_dev: &[String]) -> Result<Vec<[f64; 3]>, String> {
    let mut out = vec![];
    for (g, &r) in n.gen.iter().zip(&n.gen_ext) {
        let who = &gen_dev[r];
        if case.pmax_unset.get(r) == Some(&true) {
            return Err(format!(
                "OPF needs PMAX for every generator in service. {who} has none."
            ));
        }
        if !(g[PMIN].is_finite() && g[PMAX].is_finite()) {
            let which = if g[PMIN].is_finite() { "PMAX" } else { "PMIN" };
            return Err(format!(
                "OPF needs finite PMIN and PMAX for every generator in service. {who} has no finite {which}."
            ));
        }
        out.push(cost(case.gencost.get(r).map_or(&[], Vec::as_slice), who)?);
    }
    Ok(out)
}

/// The present dispatch, to hold an OPF next to it: what each generator gives now, in case row order, and the cost of that.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Present {
    pub cost: f64,
    pub gens: Vec<PresentGen>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PresentGen {
    pub name: String,
    pub pg_mw: f64,
}

/// [`Present`] of the solved power flow of `s`. `None` when it does not solve, or for a grid that an OPF refuses.
pub fn present(s: &Snapshot) -> Option<Present> {
    let r = runpf_retry(&s.case, &opts(s), s.split).ok()?;
    let (n, _) = island(&r.case, "OPF").ok().filter(|_| r.success)?;
    let c = costs(&r.case, &n, &s.gen_dev).ok()?;
    let mut order: Vec<usize> = (0..n.gen.len()).collect();
    order.sort_by_key(|&k| n.gen_ext[k]);
    let gens = order.iter().map(|&k| PresentGen {
        name: s.gen_dev[n.gen_ext[k]].clone(),
        pg_mw: n.gen[k][PG],
    });
    let cost = (n.gen.iter().zip(&c)).map(|(g, [c2, c1, c0])| (c2 * g[PG] + c1) * g[PG] + c0);
    Some(Present {
        cost: cost.sum(),
        gens: gens.collect(),
    })
}

/// `opf_setup` DC: the power balance rows `[B, -Cg] x = -(PD + GS) / baseMVA - Pbusinj`.
fn pmis_rows(n: &Net, d: &Bdc, lin: &mut Lin) {
    let nb = n.bus.len();
    for (i, bus) in n.bus.iter().enumerate() {
        let b = &d.bm[i * nb..(i + 1) * nb];
        let mut row: Vec<(usize, f64)> = (0..nb)
            .filter(|&j| b[j] != 0.0)
            .map(|j| (j, b[j]))
            .collect();
        row.extend(
            (0..n.gen.len())
                .filter(|&k| n.gbus[k] == i)
                .map(|k| (nb + k, -1.0)),
        );
        let v = -(bus[PD] + bus[GS]) / n.base - d.pbusinj[i];
        lin.a.push(row);
        lin.l.push(v);
        lin.u.push(v);
    }
}

/// The branches with a flow limit: `RATE_A` not 0, below 1e10.
fn limited(n: &Net) -> Vec<usize> {
    (0..n.br.len())
        .filter(|&k| n.br[k][RATE_A] != 0.0 && n.br[k][RATE_A] < BIG)
        .collect()
}

/// `opf_setup` DC: the flow rows `Bf(il, :)` of the branches `il` with a flow limit (`RATE_A` not 0, below 1e10).
fn flow_rows(n: &Net, d: &Bdc, lin: &mut Lin) -> Vec<usize> {
    let il = limited(n);
    for &k in &il {
        let r = n.br[k][RATE_A] / n.base;
        lin.a.push(vec![(n.fb[k], d.b[k]), (n.tb[k], -d.b[k])]);
        lin.l.push(-(r + d.pfinj[k]));
        lin.u.push(r - d.pfinj[k]);
    }
    il
}

/// `makeAang`: whether a branch has an angle limit. One zero limit with a non-zero other is a limit of 0 degrees.
fn has_angle(br: &BranchRow) -> bool {
    let (lo, hi) = (br[ANGMIN], br[ANGMAX]);
    (lo != 0.0 && lo > -360.0) || (hi != 0.0 && hi < 360.0) || ((lo == 0.0) != (hi == 0.0))
}

/// `makeAang`: the rows `Va_f - Va_t` of the branches `iang` with an angle limit, in radians.
fn angle_rows(n: &Net, lin: &mut Lin) -> Vec<usize> {
    let iang: Vec<usize> = (0..n.br.len()).filter(|&k| has_angle(&n.br[k])).collect();
    for &k in &iang {
        let (lo, hi) = (n.br[k][ANGMIN], n.br[k][ANGMAX]);
        lin.a.push(vec![(n.fb[k], 1.0), (n.tb[k], -1.0)]);
        lin.l.push(if lo < -360.0 { -INF } else { lo * PI / 180.0 });
        lin.u.push(if hi > 360.0 { INF } else { hi * PI / 180.0 });
    }
    iang
}

/// The angle bounds of both OPFs: free, but fixed on every REF bus. Every angle starts at the first REF angle.
fn angle_bounds(n: &Net, lin: &mut Lin) {
    let va = |b: &BusRow| b[VA] * (PI / 180.0);
    let va0 = n.bus.iter().find(|b| b[BUS_TYPE] == REF).map_or(0.0, va);
    for b in &n.bus {
        let fixed = b[BUS_TYPE] == REF;
        lin.xmin.push(if fixed { va(b) } else { -INF });
        lin.xmax.push(if fixed { va(b) } else { INF });
        lin.x0.push(va0);
    }
}

/// The Pg bounds of both OPFs: `[PMIN, PMAX]`, starting in the middle.
fn pg_bounds(n: &Net, lin: &mut Lin) {
    for g in &n.gen {
        let (lo, hi) = (g[PMIN] / n.base, g[PMAX] / n.base);
        lin.xmin.push(lo);
        lin.xmax.push(hi);
        lin.x0.push((lo + hi) / 2.0);
    }
}

/// `dcopf_solver` and `opf_execute`: the result of a converged run, in case row order, binding limits largest first.
struct Out<'a> {
    case: &'a Case,
    n: &'a Net,
    s: &'a Solution,
    /// The column of the first Pg in `x`.
    pg: usize,
    binding: Vec<Binding>,
}

impl Out<'_> {
    fn bind(&mut self, name: &str, limit: Limit, mu: f64) {
        if mu > PTOL {
            self.binding.push(Binding {
                name: name.to_string(),
                limit,
                mu,
            });
        }
    }

    fn buses(&self) -> Vec<OpfBus> {
        let (l, base) = (&self.s.lambda, self.n.base);
        (self.n.bus_ext.iter().enumerate())
            .map(|(i, &r)| OpfBus {
                name: bus_name(self.case, r),
                va_deg: self.s.x[i] * 180.0 / PI,
                lmp: (l.mu_u[i] - l.mu_l[i]) / base,
                ac: None,
            })
            .collect()
    }

    /// The generators in case row order, each with its number in the network.
    fn gens(&mut self, gen_dev: &[String]) -> Vec<(usize, OpfGen)> {
        let (n, nb) = (self.n, self.pg);
        let mut order: Vec<usize> = (0..n.gen.len()).collect();
        order.sort_by_key(|&k| n.gen_ext[k]);
        let mut out = vec![];
        for k in order {
            let l = &self.s.lambda;
            let g = OpfGen {
                name: gen_dev[n.gen_ext[k]].clone(),
                bus: bus_name(self.case, n.bus_ext[n.gbus[k]]),
                pg_mw: self.s.x[nb + k] * n.base,
                pmin_mw: n.gen[k][PMIN],
                pmax_mw: n.gen[k][PMAX],
                mu_pmin: l.lower[nb + k] / n.base,
                mu_pmax: l.upper[nb + k] / n.base,
                ac: None,
            };
            self.bind(&g.name, Limit::Pmin, g.mu_pmin);
            self.bind(&g.name, Limit::Pmax, g.mu_pmax);
            out.push((k, g));
        }
        out
    }

    /// The angle multipliers from row `ang` of `a` (if any), and the branch's binding limits.
    fn branch(&mut self, mut b: OpfBranch, ang: Option<usize>) -> OpfBranch {
        let l = &self.s.lambda;
        b.mu_angmin = ang.map_or(0.0, |i| l.mu_l[i]) * PI / 180.0;
        b.mu_angmax = ang.map_or(0.0, |i| l.mu_u[i]) * PI / 180.0;
        self.bind(&b.name, Limit::FlowFrom, b.mu_sf);
        self.bind(&b.name, Limit::FlowTo, b.mu_st);
        self.bind(&b.name, Limit::AngMin, b.mu_angmin);
        self.bind(&b.name, Limit::AngMax, b.mu_angmax);
        b
    }

    /// The result with the binding limits largest first.
    fn result(
        self,
        cost: f64,
        buses: Vec<OpfBus>,
        gens: Vec<OpfGen>,
        branches: Vec<OpfBranch>,
        unreached: Vec<String>,
    ) -> OpfResult {
        let mut binding = self.binding;
        binding.sort_by(|a, b| b.mu.total_cmp(&a.mu).then_with(|| a.name.cmp(&b.name)));
        OpfResult {
            converged: true,
            iterations: self.s.iterations,
            cost,
            buses,
            gens,
            branches,
            binding,
            unreached,
        }
    }
}

/// An `Err` with its reason unless MIPS converged.
fn converged(s: &Solution, tail: &str) -> Result<(), String> {
    match s.exit {
        Exit::Converged => Ok(()),
        Exit::MaxIterations => Err(format!(
            "OPF did not converge in {MAX_IT} iterations. {tail}"
        )),
        Exit::NumericallyFailed => Err(format!(
            "OPF stopped after {} iterations on a numerical failure. {tail}",
            s.iterations
        )),
    }
}

/// `Err` when a dense KKT matrix of `side` rows is past [`DENSE_LIMIT_BYTES`].
fn kkt_guard(nb: usize, side: usize) -> Result<(), String> {
    let side = side as u64;
    if 8 * side * side > DENSE_LIMIT_BYTES {
        return Err(format!(
            "OPF of {nb} buses needs about {:.1} GB in the dense solver (limit {:.1} GB)",
            (8 * side * side) as f64 / 1e9,
            DENSE_LIMIT_BYTES as f64 / 1e9
        ));
    }
    Ok(())
}

/// The DC OPF of the island of `case`. Generator and branch names come from `gen_dev` and `branch_dev` by case row.
pub fn dc_opf(case: &Case, gen_dev: &[String], branch_dev: &[String]) -> Result<OpfResult, String> {
    let (n, unreached) = island(case, "OPF")?;
    let c = costs(case, &n, gen_dev)?;
    // the KKT matrix is singular when every Pg is fixed: the Pmis rows sum to the Pg rows
    if (n.gen.iter()).all(|g| (g[PMAX] / n.base - g[PMIN] / n.base).abs() <= super::mips::EPS) {
        return Err("OPF needs a generator in service with PMIN below PMAX.".into());
    }
    let d = make_bdc(&n);
    let (nb, ng) = (n.bus.len(), n.gen.len());
    let mut lin = Lin {
        a: vec![],
        l: vec![],
        u: vec![],
        xmin: vec![],
        xmax: vec![],
        x0: vec![],
    };
    pmis_rows(&n, &d, &mut lin);
    let il = flow_rows(&n, &d, &mut lin);
    let iang = angle_rows(&n, &mut lin);
    angle_bounds(&n, &mut lin);
    pg_bounds(&n, &mut lin);
    kkt_guard(nb, kkt_side(&lin))?;
    let nx = nb + ng;
    let (mut h, mut lc) = (vec![0.0; nx * nx], vec![0.0; nx]);
    for (k, [c2, c1, _]) in c.iter().enumerate() {
        h[(nb + k) * nx + nb + k] = 2.0 * c2 * n.base.powi(2);
        lc[nb + k] = c1 * n.base;
    }
    let o = Opts {
        feastol: VIOLATION,
        ..Default::default()
    };
    let s = qps_mips(&h, &lc, lin, &o);
    converged(
        &s,
        "Make sure that the generators can meet the load inside their limits.",
    )?;
    let mut out = Out {
        case,
        n: &n,
        s: &s,
        pg: nb,
        binding: vec![],
    };
    let buses = out.buses();
    let gens = out.gens(gen_dev).into_iter().map(|g| g.1).collect();
    let find =
        |v: &[usize], k: usize, off: usize| v.iter().position(|&j| j == k).map(|i| nb + off + i);
    let branches = (0..n.br.len())
        .map(|k| {
            let flow = find(&il, k, 0);
            let at = |v: &[f64]| flow.map_or(0.0, |i| v[i]) / n.base;
            let b = OpfBranch {
                name: branch_dev[n.br_ext[k]].clone(),
                pf_mw: (d.b[k] * s.x[n.fb[k]] - d.b[k] * s.x[n.tb[k]] + d.pfinj[k]) * n.base,
                rate_a_mw: flow.map(|_| n.br[k][RATE_A]),
                mu_sf: at(&s.lambda.mu_u),
                mu_st: at(&s.lambda.mu_l),
                mu_angmin: 0.0,
                mu_angmax: 0.0,
                ac: None,
            };
            out.branch(b, find(&iang, k, il.len()))
        })
        .collect();
    let cost = s.f + c.iter().map(|x| x[2]).sum::<f64>();
    Ok(out.result(cost, buses, gens, branches, unreached))
}
