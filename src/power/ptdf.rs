//! DC sensitivity factors, ported from PYPOWER 5.1.19 (https://github.com/rwl/PYPOWER) makePTDF and makeLODF on `pf::make_bdc`.
//! PTDF: the flow change on a branch per MW injected at a bus and taken out at the slack. LODF: the share of a branch's flow
//! that moves onto another branch when the first one goes out. Lossless, VM = 1, phase shift injections left out, one slack
//! (the bus `bustypes` picks), the reference island only.
//!
//! Copyright (c) 1996-2015, Power System Engineering Research Center (PSERC). All rights reserved.
//! PYPOWER is BSD 3-clause licensed; the full notice is in the NOTICE file at the repository root.
//! Port copyright (c) 2026 Ryan Adams, MIT.

use super::analyze;
use super::case::*;
use super::lu;
use super::pf::{bustypes, ext2int, make_bdc, reachable};
use super::{runpf_retry, Snapshot};
use serde::Serialize;

/// The most items a list of `Sens` holds.
pub const SENS_TOP: usize = 10;
pub const FEEDER_DC: &str =
    "PTDF and LODF cover balanced cases. A feeder report has voltage and current only.";

/// The factors of the reference island of a case. All methods take case rows; a row outside the island has no factor.
pub struct Dc {
    /// Case bus row of the slack: its PTDF column is 0.
    pub slack: usize,
    /// Case bus row -> island bus.
    bus: Vec<Option<usize>>,
    /// Case branch row -> island branch.
    branch: Vec<Option<usize>>,
    /// Island branch -> (from, to) island buses.
    ends: Vec<(usize, usize)>,
    /// PTDF, one row per island branch, one column per island bus.
    h: Vec<Vec<f64>>,
}

/// makePTDF for the reference island: factor the reduced B once, then one solve per branch.
pub fn dc_factors(case: &Case) -> Result<Dc, String> {
    let mut off = vec![false; case.bus.len()];
    let whole = ext2int(case, &off)?;
    let seen = reachable(&whole, &bustypes(&whole)?.0[..1]);
    for (i, s) in seen.into_iter().enumerate() {
        off[whole.bus_ext[i]] = !s;
    }
    let net = ext2int(case, &off)?;
    let slack = bustypes(&net)?.0[0];
    let (nb, d) = (net.bus.len(), make_bdc(&net));
    let keep: Vec<usize> = (0..nb).filter(|&i| i != slack).collect();
    let bm = &d.bm;
    let a: Vec<f64> = (keep.iter())
        .flat_map(|&r| keep.iter().map(move |&c| bm[r * nb + c]))
        .collect();
    let csc = lu::Csc::from_dense(&a, keep.len());
    let f = lu::refactor(&lu::order(&csc), &csc)
        .map_err(|_| "DC factors: the network matrix is singular".to_string())?;
    // ponytail: dense rows (branches x buses), about 2000 buses as pf.rs; sparse rows when bigger cases come
    let h = (0..net.br.len())
        .map(|k| {
            // B is symmetric, so row k of Bf B^-1 is B^-1 times row k of Bf (b_k at the from bus, -b_k at the to bus)
            let rhs = keep
                .iter()
                .map(|&i| d.b[k] * (f64::from(i == net.fb[k]) - f64::from(i == net.tb[k])));
            let mut row = vec![0.0; nb];
            for (x, &i) in f.solve(rhs.collect()).into_iter().zip(&keep) {
                row[i] = x;
            }
            row
        })
        .collect();
    let mut bus = vec![None; case.bus.len()];
    net.bus_ext
        .iter()
        .enumerate()
        .for_each(|(i, &r)| bus[r] = Some(i));
    let mut branch = vec![None; case.branch.len()];
    net.br_ext
        .iter()
        .enumerate()
        .for_each(|(k, &r)| branch[r] = Some(k));
    Ok(Dc {
        slack: net.bus_ext[slack],
        bus,
        branch,
        ends: net.fb.iter().copied().zip(net.tb.iter().copied()).collect(),
        h,
    })
}

impl Dc {
    /// Flow change on island branch `l` per unit moved from the from bus to the to bus of island branch `k`.
    fn across(&self, l: usize, k: usize) -> f64 {
        let (f, t) = self.ends[k];
        self.h[l][f] - self.h[l][t]
    }

    /// 1 - h_kk of island branch `k`; `None` when its outage splits the grid.
    fn rest(&self, k: usize) -> Option<f64> {
        let d = 1.0 - self.across(k, k);
        (d.abs() >= 1e-10).then_some(d)
    }

    pub fn ptdf(&self, branch_row: usize, bus_row: usize) -> Option<f64> {
        Some(self.h[self.branch[branch_row]?][self.bus[bus_row]?])
    }

    /// The share of the flow of `outage_row` that moves onto `branch_row` when `outage_row` goes out (-1 for itself).
    pub fn lodf(&self, branch_row: usize, outage_row: usize) -> Option<f64> {
        let (l, k) = (self.branch[branch_row]?, self.branch[outage_row]?);
        let d = self.rest(k)?;
        Some(if l == k { -1.0 } else { self.across(l, k) / d })
    }

    /// Whether the outage of `outage_row` splits the island; `None` outside it.
    pub fn splits(&self, outage_row: usize) -> Option<bool> {
        Some(self.rest(self.branch[outage_row]?).is_none())
    }

    /// The island's branch rows, in case order.
    pub fn branches(&self) -> impl Iterator<Item = usize> + '_ {
        (self.branch.iter().enumerate()).filter_map(|(r, k)| k.map(|_| r))
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ScreenRow {
    pub element: String,
    pub splits: bool,
    /// The other island branch with the highest estimated loading (percent).
    pub worst: Option<(String, f64)>,
    /// Branches above 100 percent.
    pub overloads: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Screen {
    pub rows: Vec<ScreenRow>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OutageShare {
    pub element: String,
    /// MW moved onto the branch per MW that `element` carried.
    pub lodf: f64,
    /// The estimated flow of the branch after the outage.
    pub flow_mw: f64,
    /// Percent of the rating at that flow; `None` with no rating.
    pub loading: Option<f64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Sens {
    pub branch: String,
    /// The base AC flow, positive from the from bus.
    pub flow_mw: f64,
    /// PTDF of buses and generators: MW on the branch per MW injected there.
    pub buses: Vec<(String, f64)>,
    pub gens: Vec<(String, f64)>,
    pub outages: Vec<OutageShare>,
}

/// The branch rows of one base solve (signed AC flows) and the factors of its island.
fn base(
    s: &Snapshot,
    check: impl Fn(&Dc) -> Result<(), String>,
) -> Result<(Vec<BranchRow>, Dc), String> {
    let dc = dc_factors(&s.case)?;
    check(&dc)?;
    let solved = runpf_retry(&s.case, &analyze::opts(s), s.split)?;
    if !solved.success {
        return Err("Power flow did not converge".into());
    }
    Ok((solved.case.branch, dc))
}

/// Estimated loading (percent) of a branch at signed flow `pf`: against RATE_C when set, else RATE_A.
fn loading(b: &BranchRow, pf: f64) -> Option<f64> {
    let r = if b[RATE_C] > 0.0 {
        b[RATE_C]
    } else {
        b[RATE_A]
    };
    (r > 0.0).then(|| 100.0 * pf.hypot(b[QF]) / r)
}

/// Sort by `|x|`, highest first; the sort is stable, so ties keep case order. At most `SENS_TOP`.
fn top<T>(mut v: Vec<T>, key: impl Fn(&T) -> f64) -> Vec<T> {
    v.sort_by(|a, b| key(b).abs().total_cmp(&key(a).abs()));
    v.truncate(SENS_TOP);
    v
}

/// Every island branch out in turn, estimated by LODF from one base solve.
pub fn screen(s: &Snapshot) -> Result<Screen, String> {
    let (br, dc) = base(s, |_| Ok(()))?;
    let island: Vec<usize> = dc.branches().collect();
    let mut rows: Vec<ScreenRow> = island
        .iter()
        .map(|&k| {
            let mut row = ScreenRow {
                element: s.branch_dev[k].clone(),
                splits: dc.splits(k) == Some(true),
                worst: None,
                overloads: 0,
            };
            for &l in island.iter().filter(|&&l| !row.splits && l != k) {
                let x = dc.lodf(l, k).map(|d| br[l][PF] + d * br[k][PF]);
                let Some(x) = x.and_then(|x| loading(&br[l], x)) else {
                    continue;
                };
                row.overloads += usize::from(x > 100.0);
                if row.worst.as_ref().is_none_or(|w| x > w.1) {
                    row.worst = Some((s.branch_dev[l].clone(), x));
                }
            }
            row
        })
        .collect();
    // worst first, then the rows with no rated branch, then the splits
    let x = |r: &ScreenRow| r.worst.as_ref().map_or(f64::NEG_INFINITY, |w| w.1);
    rows.sort_by(|a, b| (a.splits.cmp(&b.splits)).then(x(b).total_cmp(&x(a))));
    Ok(Screen { rows })
}

/// Which buses, generators and outages move the flow of one branch most.
pub fn sensitivity(s: &Snapshot, branch: &str) -> Result<Sens, String> {
    let l = (s.branch_dev.iter().position(|d| d == branch))
        .ok_or_else(|| format!("No branch `{branch}` in this power model"))?;
    let (br, dc) = base(s, |dc| {
        dc.splits(l).map(drop).ok_or(format!(
            "`{branch}` is out of service or not connected to the reference bus"
        ))
    })?;
    let bus_row = |n: f64| s.case.bus.iter().position(|b| b[BUS_I] == n);
    let h = |b: usize| dc.ptdf(l, b).filter(|h| h.abs() > 1e-9);
    let buses = (s.case.bus.iter().enumerate())
        .filter_map(|(i, b)| Some((format!("bus-{}", b[BUS_I] as i64), h(i)?)))
        .collect();
    let gens = (s.case.gen.iter().zip(&s.gen_dev))
        .filter(|(g, _)| g[GEN_STATUS] > 0.0)
        .filter_map(|(g, d)| Some((d.clone(), h(bus_row(g[GEN_BUS])?)?)))
        .collect();
    let outages = (dc.branches().filter(|&k| k != l))
        .filter_map(|k| {
            let lodf = dc.lodf(l, k)?;
            let flow_mw = br[l][PF] + lodf * br[k][PF];
            Some(OutageShare {
                element: s.branch_dev[k].clone(),
                lodf,
                flow_mw,
                loading: loading(&br[l], flow_mw),
            })
        })
        .collect();
    Ok(Sens {
        branch: branch.into(),
        flow_mw: br[l][PF],
        buses: top(buses, |b: &(String, f64)| b.1),
        gens: top(gens, |b: &(String, f64)| b.1),
        outages: top(outages, |o: &OutageShare| o.flow_mw),
    })
}
