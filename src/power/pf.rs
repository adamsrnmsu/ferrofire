//! AC (Newton-Raphson) and DC power flow. Ported function by function from PYPOWER 5.1.19
//! (https://github.com/rwl/PYPOWER): runpf, ext2int/int2ext, bustypes, makeYbus, makeSbus, dSbus_dV, newtonpf,
//! pfsoln, makeBdc, dcpf. Sparse Ybus and Jacobian with sparse LU.
//!
//! Copyright (c) 1996-2015, Power System Engineering Research Center (PSERC). All rights reserved.
//! PYPOWER is BSD 3-clause licensed; the full notice is in the NOTICE file at the repository root.
//! Port copyright (c) 2026 Ryan Adams, MIT.

use super::case::*;
use super::lu::Csc;
use num_complex::Complex64 as C;
use std::collections::HashMap;
use std::f64::consts::PI;

pub struct Opts {
    pub tol: f64,
    pub max_it: usize,
    pub dc: bool,
    /// Drop buses the reference buses cannot reach (and type-4 buses) and publish VM = VA = 0 for them.
    pub deenergize: bool,
    /// With `deenergize`: no unit left is not an error, every bus reads dead.
    pub blackout: bool,
    /// PYPOWER's ENFORCE_Q_LIMS = 1: a PV/slack gen whose Qg leaves [Qmin, Qmax] is held at the limit as a PQ injection and the flow re-run.
    pub enforce_q_lims: bool,
    /// A case bus row of the previous solve's reference island: while that island is still energized it stays island 1
    /// (the most-loaded rule only picks when it is gone or this is `None`), so a load change does not swap the numbers.
    pub prefer: Option<usize>,
}
impl Default for Opts {
    fn default() -> Self {
        Opts {
            tol: 1e-8,
            max_it: 10,
            dc: false,
            deenergize: false,
            blackout: false,
            enforce_q_lims: false,
            prefer: None,
        }
    } // ppoption PF_TOL, PF_MAX_IT
}

pub struct Solved {
    pub case: Case,
    pub success: bool,
    /// Island of every case bus row: 0 dead (not solved), 1 the reference island, 2, 3, ... the other energized ones.
    pub island: Vec<usize>,
}

/// ext2int result: only in-service parts, consecutive internal bus numbers, gens sorted by bus.
pub(super) struct Net {
    pub(super) base: f64,
    pub(super) bus_ext: Vec<usize>,
    pub(super) bus: Vec<BusRow>,
    pub(super) gen_ext: Vec<usize>,
    pub(super) gbus: Vec<usize>,
    pub(super) gen: Vec<GenRow>,
    pub(super) br_ext: Vec<usize>,
    pub(super) fb: Vec<usize>,
    pub(super) tb: Vec<usize>,
    pub(super) br: Vec<BranchRow>,
}

type Index = HashMap<i64, usize>;

/// In-service buses with consecutive internal numbers: (external number -> internal, external rows, rows).
fn index_buses(case: &Case, off: &[bool]) -> Result<(Index, Vec<usize>, Vec<BusRow>), String> {
    let mut e2i = Index::new();
    let (mut bus_ext, mut bus) = (vec![], vec![]);
    for (r, b) in case.bus.iter().enumerate() {
        if b[BUS_TYPE] == NONE || off[r] {
            continue;
        }
        if e2i.insert(b[BUS_I] as i64, bus.len()).is_some() {
            return Err(format!("duplicate bus number {}", b[BUS_I]));
        }
        bus_ext.push(r);
        bus.push(*b);
    }
    Ok((e2i, bus_ext, bus))
}

/// In-service gens on in-service buses as (internal bus, external row), sorted by bus.
fn index_gens(case: &Case, e2i: &Index) -> Result<Vec<(usize, usize)>, String> {
    let known: std::collections::HashSet<i64> = case.bus.iter().map(|b| b[BUS_I] as i64).collect();
    let mut gens: Vec<(usize, usize)> = vec![];
    for (r, g) in case.gen.iter().enumerate() {
        if !known.contains(&(g[GEN_BUS] as i64)) {
            return Err(format!(
                "gen row {} sits on unknown bus {}",
                r + 1,
                g[GEN_BUS]
            ));
        }
        let internal = e2i.get(&(g[GEN_BUS] as i64));
        if let (true, Some(&i)) = (g[GEN_STATUS] > 0.0, internal) {
            gens.push((i, r));
        }
    }
    gens.sort_by_key(|g| g.0); // stable, like argsort on integer bus numbers
    Ok(gens)
}

/// In-service branches between in-service buses as (external row, from, to).
fn index_branches(case: &Case, e2i: &Index) -> Result<Vec<(usize, usize, usize)>, String> {
    let known: std::collections::HashSet<i64> = case.bus.iter().map(|b| b[BUS_I] as i64).collect();
    let mut out = vec![];
    for (r, b) in case.branch.iter().enumerate() {
        if let Some(e) = [b[F_BUS], b[T_BUS]]
            .into_iter()
            .find(|e| !known.contains(&(*e as i64)))
        {
            return Err(format!("branch row {} touches unknown bus {e}", r + 1));
        }
        let ends = (e2i.get(&(b[F_BUS] as i64)), e2i.get(&(b[T_BUS] as i64)));
        if let (true, (Some(&f), Some(&t))) = (b[BR_STATUS] > 0.0, ends) {
            out.push((r, f, t));
        }
    }
    Ok(out)
}

pub(super) fn ext2int(case: &Case, off: &[bool]) -> Result<Net, String> {
    let (e2i, bus_ext, bus) = index_buses(case, off)?;
    let gens = index_gens(case, &e2i)?;
    let brs = index_branches(case, &e2i)?;
    Ok(Net {
        base: case.base_mva,
        bus_ext,
        bus,
        gen_ext: gens.iter().map(|g| g.1).collect(),
        gbus: gens.iter().map(|g| g.0).collect(),
        gen: gens.iter().map(|g| case.gen[g.1]).collect(),
        br_ext: brs.iter().map(|b| b.0).collect(),
        fb: brs.iter().map(|b| b.1).collect(),
        tb: brs.iter().map(|b| b.2).collect(),
        br: brs.iter().map(|b| case.branch[b.0]).collect(),
    })
}

/// (ref, pv, pq).
type BusSets = (Vec<usize>, Vec<usize>, Vec<usize>);

/// A gen the Q-limit loop has not switched off (all of them, outside that loop).
fn on(g: &GenRow) -> bool {
    g[GEN_STATUS] > 0.0
}

pub(super) fn bustypes(n: &Net) -> Result<BusSets, String> {
    let mut has = vec![false; n.bus.len()];
    for (g, &b) in n.gen.iter().zip(&n.gbus) {
        has[b] |= on(g);
    }
    let pick = |f: &dyn Fn(usize) -> bool| (0..n.bus.len()).filter(|&i| f(i)).collect::<Vec<_>>();
    let mut r = pick(&|i| n.bus[i][BUS_TYPE] == REF && has[i]);
    let mut pv = pick(&|i| n.bus[i][BUS_TYPE] == PV && has[i]);
    let pq = pick(&|i| n.bus[i][BUS_TYPE] == PQ || !has[i]);
    if r.is_empty() {
        if pv.is_empty() {
            return Err("no reference or PV bus with an in-service generator".into());
        }
        r = vec![pv.remove(0)]; // promote the first PV bus
    }
    Ok((r, pv, pq))
}

pub(super) fn reachable(n: &Net, ref_: &[usize]) -> Vec<bool> {
    let mut adj = vec![vec![]; n.bus.len()];
    for (&f, &t) in n.fb.iter().zip(&n.tb) {
        adj[f].push(t);
        adj[t].push(f);
    }
    let mut seen = vec![false; n.bus.len()];
    let mut q: Vec<usize> = ref_.to_vec();
    for &r in ref_ {
        seen[r] = true;
    }
    while let Some(x) = q.pop() {
        for &y in &adj[x] {
            if !seen[y] {
                seen[y] = true;
                q.push(y);
            }
        }
    }
    seen
}

/// Per-branch admittances (makeYbus): (yff, yft, ytf, ytt).
pub(super) fn branch_y(n: &Net) -> Vec<[C; 4]> {
    n.br.iter()
        .map(|b| {
            let ys = C::new(1.0, 0.0) / C::new(b[BR_R], b[BR_X]);
            let bc = b[BR_B];
            let ratio = if b[TAP] != 0.0 { b[TAP] } else { 1.0 };
            let tap = C::from_polar(ratio, PI / 180.0 * b[SHIFT]);
            let ytt = ys + C::new(0.0, bc / 2.0);
            [ytt / (tap * tap.conj()), -ys / tap.conj(), -ys / tap, ytt]
        })
        .collect()
}

/// The bus admittance matrix by columns: column `c` is `row[ptr[c]..ptr[c + 1]]` (ascending) with the values `val[..]`.
/// Every diagonal entry is stored, even when it is zero.
pub(super) struct Ybus {
    n: usize,
    ptr: Vec<usize>,
    row: Vec<usize>,
    val: Vec<C>,
}

impl Ybus {
    fn col(&self, c: usize) -> std::ops::Range<usize> {
        self.ptr[c]..self.ptr[c + 1]
    }

    /// Every stored entry as (row, column, value).
    pub(super) fn entries(&self) -> impl Iterator<Item = (usize, usize, C)> + '_ {
        (0..self.n).flat_map(move |c| self.col(c).map(move |e| (self.row[e], c, self.val[e])))
    }
}

pub(super) fn make_ybus(n: &Net, y: &[[C; 4]]) -> Ybus {
    let nb = n.bus.len();
    let mut e: Vec<(usize, usize, C)> = Vec::with_capacity(4 * y.len() + nb);
    for (k, a) in y.iter().enumerate() {
        let (f, t) = (n.fb[k], n.tb[k]);
        e.extend([(f, f, a[0]), (t, f, a[1]), (f, t, a[2]), (t, t, a[3])]);
    }
    e.extend(
        n.bus
            .iter()
            .enumerate()
            .map(|(i, b)| (i, i, C::new(b[GS], b[BS]) / n.base)),
    );
    // stable: the entries of one cell add in the order they were pushed, as in a dense matrix
    e.sort_by_key(|&(c, r, _)| (c, r));
    let mut m = Ybus {
        n: nb,
        ptr: vec![0; nb + 1],
        row: vec![],
        val: vec![],
    };
    let mut last = (usize::MAX, usize::MAX);
    for (c, r, v) in e {
        if (c, r) == last {
            *m.val.last_mut().unwrap() += v;
        } else {
            m.row.push(r);
            m.val.push(v);
            m.ptr[c + 1] += 1;
            last = (c, r);
        }
    }
    for c in 0..nb {
        m.ptr[c + 1] += m.ptr[c];
    }
    m
}

pub(super) fn make_sbus(n: &Net) -> Vec<C> {
    let mut s: Vec<C> = n
        .bus
        .iter()
        .map(|b| -C::new(b[PD], b[QD]) / n.base)
        .collect();
    for (g, &b) in n.gen.iter().zip(&n.gbus) {
        if on(g) {
            s[b] += C::new(g[PG], g[QG]) / n.base;
        }
    }
    s
}

/// Y v.
pub(super) fn matvec(y: &Ybus, v: &[C]) -> Vec<C> {
    let mut out = vec![C::new(0.0, 0.0); y.n];
    for (c, vc) in v.iter().enumerate() {
        for e in y.col(c) {
            out[y.row[e]] += y.val[e] * vc;
        }
    }
    out
}

/// Solve A x = b (sparse LU with partial pivoting, see `lu`); Err when singular.
pub use super::lu::{lu_solve, lu_solve_csc};

/// Power mismatch at the unknowns: P of pv+pq, then Q of pq.
pub(super) fn mismatch(ybus: &Ybus, sbus: &[C], v: &[C], pv: &[usize], pq: &[usize]) -> Vec<f64> {
    let ib = matvec(ybus, v);
    let m: Vec<C> = (0..v.len())
        .map(|i| v[i] * ib[i].conj() - sbus[i])
        .collect();
    pv.iter()
        .chain(pq)
        .map(|&i| m[i].re)
        .chain(pq.iter().map(|&i| m[i].im))
        .collect()
}

/// Infinity norm; any non-finite entry makes it infinite.
pub(super) fn norm_inf(f: &[f64]) -> f64 {
    f.iter().fold(0.0f64, |m, x| {
        if x.is_finite() {
            m.max(x.abs())
        } else {
            f64::INFINITY
        }
    })
}

/// Jacobian [dP/dVa dP/dVm; dQ/dVa dQ/dVm] from dSbus_dV, evaluated only for the entries of the Ybus pattern. The
/// pattern depends on the network and the bus types alone, so each Newton step has the same one.
pub(super) fn jacobian(ybus: &Ybus, v: &[C], pv: &[usize], pq: &[usize]) -> Csc {
    let ib = matvec(ybus, v);
    let vn: Vec<C> = v.iter().map(|x| x / x.norm()).collect();
    let pvpq: Vec<usize> = pv.iter().chain(pq).copied().collect();
    let (np, n) = (pvpq.len(), pvpq.len() + pq.len());
    // row of the Jacobian that holds P (or Q) of a bus; usize::MAX when it has none
    let (mut prow, mut qrow) = (vec![usize::MAX; v.len()], vec![usize::MAX; v.len()]);
    pvpq.iter().enumerate().for_each(|(k, &b)| prow[b] = k);
    pq.iter().enumerate().for_each(|(k, &b)| qrow[b] = np + k);
    let mut j = Csc {
        n,
        ptr: vec![0],
        idx: vec![],
        val: vec![],
    };
    let mut col: Vec<(usize, f64)> = vec![];
    // the columns are Va of pv+pq, then Vm of pq; `ang` picks dVa or dVm
    for (c, ang) in pvpq
        .iter()
        .map(|&c| (c, true))
        .chain(pq.iter().map(|&c| (c, false)))
    {
        col.clear();
        for e in ybus.col(c) {
            let (r, y) = (ybus.row[e], ybus.val[e]);
            let d = if ang {
                C::new(0.0, 1.0)
                    * v[r]
                    * ((if r == c { ib[r] } else { C::new(0.0, 0.0) }) - y * v[c]).conj()
            } else {
                v[r] * (y * vn[c]).conj()
                    + if r == c {
                        ib[r].conj() * vn[r]
                    } else {
                        C::new(0.0, 0.0)
                    }
            };
            if prow[r] != usize::MAX {
                col.push((prow[r], d.re));
            }
            if qrow[r] != usize::MAX {
                col.push((qrow[r], d.im));
            }
        }
        col.sort_unstable_by_key(|x| x.0);
        j.idx.extend(col.iter().map(|x| x.0));
        j.val.extend(col.iter().map(|x| x.1));
        j.ptr.push(j.idx.len());
    }
    j
}

/// Apply the Newton step `dx` (Va of pv+pq, then Vm of pq) to the voltage vector.
pub(super) fn step_voltages(v: &[C], dx: &[f64], pv: &[usize], pq: &[usize]) -> Vec<C> {
    let (npv, npq) = (pv.len(), pq.len());
    let mut va: Vec<f64> = v.iter().map(|x| x.arg()).collect();
    let mut vm: Vec<f64> = v.iter().map(|x| x.norm()).collect();
    for (k, &b) in pv.iter().enumerate() {
        va[b] += dx[k];
    }
    for (k, &b) in pq.iter().enumerate() {
        va[b] += dx[npv + k];
        vm[b] += dx[npv + npq + k];
    }
    (0..v.len()).map(|k| C::from_polar(vm[k], va[k])).collect()
}

/// Newton's method (newtonpf). Returns (V, converged).
pub(super) fn newtonpf(
    ybus: &Ybus,
    sbus: &[C],
    v0: &[C],
    (pv, pq): (&[usize], &[usize]),
    o: &Opts,
) -> Result<(Vec<C>, bool), String> {
    let mut v = v0.to_vec();
    let mut f = mismatch(ybus, sbus, &v, pv, pq);
    let mut converged = norm_inf(&f) < o.tol;
    let mut i = 0;
    while !converged && i < o.max_it && norm_inf(&f).is_finite() {
        i += 1;
        let j = jacobian(ybus, &v, pv, pq);
        let dx = lu_solve_csc(&j, f.iter().map(|x| -x).collect())?;
        v = step_voltages(&v, &dx, pv, pq);
        f = mismatch(ybus, sbus, &v, pv, pq);
        converged = norm_inf(&f) < o.tol;
    }
    Ok((v, converged))
}

/// pfsoln, bus part: VM/VA of every bus.
fn bus_results(n: &mut Net, v: &[C]) {
    for (i, b) in n.bus.iter_mut().enumerate() {
        b[VM] = v[i].norm();
        b[VA] = v[i].arg() * 180.0 / PI;
    }
}

/// Gens on one bus share its reactive output in proportion to their Q ranges.
fn share_reactive(n: &mut Net) {
    let (nb, ng) = (n.bus.len(), n.gen.len());
    let live: Vec<usize> = (0..ng).filter(|&k| on(&n.gen[k])).collect();
    let mut cnt = vec![0.0; nb];
    for &k in &live {
        cnt[n.gbus[k]] += 1.0;
    }
    for &k in &live {
        n.gen[k][QG] /= cnt[n.gbus[k]];
    }
    let (mut tot, mut mn, mut mx) = (vec![0.0; nb], vec![0.0; nb], vec![0.0; nb]);
    for &k in &live {
        let b = n.gbus[k];
        tot[b] += n.gen[k][QG];
        mn[b] += n.gen[k][QMIN];
        mx[b] += n.gen[k][QMAX];
    }
    let eps = f64::EPSILON;
    let saved: Vec<f64> = (0..ng).map(|k| n.gen[k][QG]).collect();
    for &k in &live {
        let (sv, b) = (saved[k], n.gbus[k]);
        n.gen[k][QG] = if mn[b] == mx[b] {
            sv
        } else {
            n.gen[k][QMIN]
                + (tot[b] - mn[b]) / (mx[b] - mn[b] + eps) * (n.gen[k][QMAX] - n.gen[k][QMIN])
        };
    }
}

/// The reference bus's first gen picks up the slack: its Pg is what the bus needs minus the other gens there.
fn slack_pg(n: &mut Net, sg: &[C], ref_: &[usize]) {
    for &r in ref_ {
        let rg: Vec<usize> = (0..n.gen.len())
            .filter(|&k| n.gbus[k] == r && on(&n.gen[k]))
            .collect();
        if let Some(&g0) = rg.first() {
            let mut pg = sg[g0].re * n.base + n.bus[r][PD];
            for &g in &rg[1..] {
                pg -= n.gen[g][PG];
            }
            n.gen[g0][PG] = pg;
        }
    }
}

fn branch_flows(n: &mut Net, y: &[[C; 4]], v: &[C]) {
    for (k, a) in y.iter().enumerate() {
        let (vf, vt) = (v[n.fb[k]], v[n.tb[k]]);
        let sf = vf * (a[0] * vf + a[1] * vt).conj() * n.base;
        let st = vt * (a[2] * vf + a[3] * vt).conj() * n.base;
        n.br[k][PF] = sf.re;
        n.br[k][QF] = sf.im;
        n.br[k][PT] = st.re;
        n.br[k][QT] = st.im;
    }
}

/// pfsoln: update VM/VA, Qg of all gens, Pg of the slack gen(s) and branch flows.
fn pfsoln(n: &mut Net, ybus: &Ybus, y: &[[C; 4]], v: &[C], ref_: &[usize]) {
    bus_results(n, v);
    let ib = matvec(ybus, v);
    let sg: Vec<C> = n.gbus.iter().map(|&b| v[b] * ib[b].conj()).collect();
    for (k, s) in sg.iter().enumerate() {
        if on(&n.gen[k]) {
            n.gen[k][QG] = s.im * n.base + n.bus[n.gbus[k]][QD];
        }
    }
    if n.gen.len() > 1 {
        share_reactive(n);
    }
    slack_pg(n, &sg, ref_);
    branch_flows(n, y, v);
}

/// makeBdc: branch susceptance matrix Bbus, per-branch b, and the phase-shifter injections.
pub(super) struct Bdc {
    pub(super) bm: Vec<f64>,
    pub(super) b: Vec<f64>,
    pub(super) pfinj: Vec<f64>,
    pub(super) pbusinj: Vec<f64>,
}

pub(super) fn make_bdc(n: &Net) -> Bdc {
    let nb = n.bus.len();
    let mut bm = vec![0.0; nb * nb];
    let (mut b, mut pfinj, mut pbusinj) = (vec![], vec![], vec![0.0; nb]);
    for (k, br) in n.br.iter().enumerate() {
        let tap = if br[TAP] != 0.0 { br[TAP] } else { 1.0 };
        let bk = 1.0 / br[BR_X] / tap;
        let pj = bk * (-br[SHIFT] * PI / 180.0);
        let (f, t) = (n.fb[k], n.tb[k]);
        bm[f * nb + f] += bk;
        bm[f * nb + t] -= bk;
        bm[t * nb + f] -= bk;
        bm[t * nb + t] += bk;
        pbusinj[f] += pj;
        pbusinj[t] -= pj;
        b.push(bk);
        pfinj.push(pj);
    }
    Bdc {
        bm,
        b,
        pfinj,
        pbusinj,
    }
}

/// dcpf: bus angles (radians) from the reduced B matrix; reference angles stay as given.
fn dc_angles(
    n: &Net,
    d: &Bdc,
    pbus: &[f64],
    ref_: &[usize],
    pvpq: &[usize],
) -> Result<Vec<f64>, String> {
    let nb = n.bus.len();
    let va0: Vec<f64> = n.bus.iter().map(|x| x[VA] * PI / 180.0).collect();
    let m = pvpq.len();
    let mut a = vec![0.0; m * m];
    for (i, &r) in pvpq.iter().enumerate() {
        for (j, &c) in pvpq.iter().enumerate() {
            a[i * m + j] = d.bm[r * nb + c];
        }
    }
    let rhs: Vec<f64> = pvpq
        .iter()
        .map(|&r| pbus[r] - ref_.iter().map(|&c| d.bm[r * nb + c] * va0[c]).sum::<f64>())
        .collect();
    let x = lu_solve(&a, m, rhs)?;
    let mut va = va0.clone();
    for (i, &r) in pvpq.iter().enumerate() {
        va[r] = x[i];
    }
    Ok(va)
}

/// DC results: branch flows, VM = 1, VA in degrees.
fn dc_flows(n: &mut Net, d: &Bdc, va: &[f64]) {
    for k in 0..n.br.len() {
        let pf = (d.b[k] * (va[n.fb[k]] - va[n.tb[k]]) + d.pfinj[k]) * n.base;
        n.br[k][PF] = pf;
        n.br[k][PT] = -pf;
        n.br[k][QF] = 0.0;
        n.br[k][QT] = 0.0;
    }
    for (i, bus) in n.bus.iter_mut().enumerate() {
        bus[VM] = 1.0;
        bus[VA] = va[i] * 180.0 / PI;
    }
}

/// The first gen on each reference bus makes up the DC injection mismatch.
fn dc_slack(n: &mut Net, d: &Bdc, va: &[f64], pbus: &[f64], ref_: &[usize]) {
    let nb = n.bus.len();
    for &r in ref_ {
        if let Some(g) = (0..n.gen.len()).find(|&g| n.gbus[g] == r) {
            let inj: f64 = (0..nb).map(|c| d.bm[r * nb + c] * va[c]).sum();
            n.gen[g][PG] += (inj - pbus[r]) * n.base;
        }
    }
}

/// DC power flow (makeBdc + dcpf + the runpf DC branch).
fn dc(n: &mut Net, (ref_, pv, pq): (&[usize], &[usize], &[usize])) -> Result<(), String> {
    let d = make_bdc(n);
    let sbus = make_sbus(n);
    let nb = n.bus.len();
    let pbus: Vec<f64> = (0..nb)
        .map(|i| sbus[i].re - d.pbusinj[i] - n.bus[i][GS] / n.base)
        .collect();
    let pvpq: Vec<usize> = pv.iter().chain(pq).copied().collect();
    let va = dc_angles(n, &d, &pbus, ref_, &pvpq)?;
    dc_flows(n, &d, &va);
    dc_slack(n, &d, &va, &pbus, ref_);
    Ok(())
}

/// The angle (degrees) each dead bus (VM = 0) restarts at: that of the live buses around it, turned by the phase shifts
/// between them. Empty when no bus is dead.
fn restart_angles(n: &Net) -> HashMap<i64, f64> {
    let live = |b: &&BusRow| b[VM] > 0.0;
    if n.bus.iter().all(|b| live(&b)) {
        return HashMap::new();
    }
    let mut va = (n.bus.iter().filter(live))
        .map(|b| (b[BUS_I] as i64, b[VA]))
        .collect();
    follow_shifts(&n.br.iter().collect::<Vec<_>>(), &mut va);
    va
}

/// Starting voltages from the stored VM/VA, with generator set points on non-PQ buses.
pub(super) fn initial_voltages(n: &Net, pq: &[usize]) -> Vec<C> {
    let restart = restart_angles(n);
    let mut v0: Vec<C> = n
        .bus
        .iter()
        .map(|b| {
            // a bus left at VM = 0 (de-energised earlier) restarts at 1 pu beside its neighbours: PYPOWER would hit a
            // singular Jacobian, and from an angle far off Newton can land on V = 0, which solves a bus with no load
            let (m, a) = if b[VM] > 0.0 {
                (b[VM], b[VA])
            } else {
                (1.0, restart.get(&(b[BUS_I] as i64)).copied().unwrap_or(0.0))
            };
            C::from_polar(m, PI / 180.0 * a)
        })
        .collect();
    let orig = v0.clone();
    let mut is_pq = vec![false; v0.len()];
    for &i in pq {
        is_pq[i] = true;
    }
    for (g, &b) in n.gen.iter().zip(&n.gbus) {
        if !is_pq[b] {
            v0[b] = g[VG] / orig[b].norm() * orig[b];
        }
    }
    v0
}

/// Give every bus the branches reach from a known one the angle (degrees) the phase shifts imply: a branch's far side
/// lags its near side by `shift`.
pub(crate) fn follow_shifts(brs: &[&BranchRow], va: &mut HashMap<i64, f64>) {
    while spread(brs, va) {}
}

/// One pass over the branches: a bus next to a known one gets its angle. True when it learnt a bus.
fn spread(brs: &[&BranchRow], va: &mut HashMap<i64, f64>) -> bool {
    let before = va.len();
    for r in brs {
        let (f, t) = (r[F_BUS] as i64, r[T_BUS] as i64);
        if let Some(a) = va.get(&f).copied() {
            va.entry(t).or_insert(a - r[SHIFT]);
        } else if let Some(a) = va.get(&t).copied() {
            va.insert(f, a + r[SHIFT]);
        }
    }
    va.len() > before
}

/// Start voltages for a second Newton try: the flat `v0` turned by the transformer shifts from the reference buses
/// (Newton from a flat start fails through several 30 degree shifts). `None` when there is no shift or `v0` carries
/// angles of its own.
fn shifted_start(n: &Net, v0: &[C], ref_: &[usize]) -> Option<Vec<C>> {
    let flat = (0..v0.len()).all(|i| v0[i].im == 0.0 || ref_.contains(&i));
    if !flat || n.br.iter().all(|r| r[SHIFT] == 0.0) {
        return None;
    }
    let bus = |i: usize| n.bus[i][BUS_I] as i64;
    let mut va = ref_
        .iter()
        .map(|&r| (bus(r), v0[r].arg().to_degrees()))
        .collect();
    follow_shifts(&n.br.iter().collect::<Vec<_>>(), &mut va);
    let turn = |(i, v): (usize, &C)| {
        va.get(&bus(i))
            .map_or(*v, |a| C::from_polar(v.norm(), a.to_radians()))
    };
    Some(v0.iter().enumerate().map(turn).collect())
}

/// `newtonpf` from `v0`; when that fails, once more from `shifted_start`. When that fails too, the first result stands.
pub(super) fn newton_retry(
    n: &Net,
    (ybus, sbus, v0): (&Ybus, &[C], &[C]),
    (ref_, pv, pq): (&[usize], &[usize], &[usize]),
    o: &Opts,
) -> Result<(Vec<C>, bool), String> {
    let solved = newtonpf(ybus, sbus, v0, (pv, pq), o);
    if matches!(solved, Ok((_, true))) {
        return solved;
    }
    let again = shifted_start(n, v0, ref_).map(|v| newtonpf(ybus, sbus, &v, (pv, pq), o));
    match again {
        Some(r @ Ok((_, true))) => r,
        _ => solved,
    }
}

/// Newton solve and pfsoln for the current bus types and gen statuses.
fn newton_pass(
    net: &mut Net,
    (ybus, y, v0): (&Ybus, &[[C; 4]], &[C]),
    (ref_, pv, pq): (&[usize], &[usize], &[usize]),
    o: &Opts,
) -> Result<bool, String> {
    let sbus = make_sbus(net);
    let (v, ok) = newton_retry(net, (ybus, &sbus, v0), (ref_, pv, pq), o)?;
    pfsoln(net, ybus, y, &v, ref_);
    Ok(ok)
}

/// In-service gens whose Qg is above Qmax (first) or below Qmin (second) by more than OPF_VIOLATION (1e-5).
fn q_violations(n: &Net) -> (Vec<usize>, Vec<usize>) {
    const TOL: f64 = 1e-5;
    let pick = |f: &dyn Fn(&GenRow) -> bool| {
        (0..n.gen.len())
            .filter(|&k| on(&n.gen[k]) && f(&n.gen[k]))
            .collect::<Vec<_>>()
    };
    (
        pick(&|g| g[QG] > g[QMAX] + TOL),
        pick(&|g| g[QG] < g[QMIN] - TOL),
    )
}

/// True when every in-service gen at a PV or reference bus violates its limit (PYPOWER then reports no solution).
fn all_remaining_violate(n: &Net, mx: &[usize], mn: &[usize]) -> bool {
    let live = (0..n.gen.len()).filter(|&k| {
        let t = n.bus[n.gbus[k]][BUS_TYPE];
        on(&n.gen[k]) && (t == PV || t == REF)
    });
    let mut bad: Vec<usize> = mx.iter().chain(mn).copied().collect();
    bad.sort_unstable();
    bad.dedup();
    live.count() == bad.len()
}

/// Hold gen `k` at the limit it hit: off as a generator, its P and fixed Q taken out of the bus load, the bus PQ.
fn pin_to_limit(n: &mut Net, k: usize, q: f64) {
    n.gen[k][QG] = q;
    n.gen[k][GEN_STATUS] = 0.0;
    let b = n.gbus[k];
    n.bus[b][PD] -= n.gen[k][PG];
    n.bus[b][QD] -= q;
}

/// Pin every violating gen (over-max then under-min, as PYPOWER orders them) and re-derive the bus sets; when the slack bus lost its
/// gen the first PV bus becomes the slack (and the bus types follow).
fn pin_violators(
    net: &mut Net,
    sets: &mut BusSets,
    (mx, mn): (&[usize], &[usize]),
) -> Result<(), String> {
    let bound: Vec<(usize, f64)> = mx
        .iter()
        .map(|&k| (k, net.gen[k][QMAX]))
        .chain(mn.iter().map(|&k| (k, net.gen[k][QMIN])))
        .collect();
    let slack_pinned = bound
        .iter()
        .any(|&(k, _)| net.bus[net.gbus[k]][BUS_TYPE] == REF);
    if sets.0.len() > 1 && slack_pinned {
        return Err(
            "cannot enforce Q limits for a slack bus in a system with multiple slacks".into(),
        );
    }
    for &(k, q) in &bound {
        pin_to_limit(net, k, q);
        let b = net.gbus[k];
        net.bus[b][BUS_TYPE] = PQ;
    }
    let before = std::mem::replace(sets, bustypes(net)?).0;
    if sets.0 != before {
        net.bus[sets.0[0]][BUS_TYPE] = REF;
        sets.1.iter().for_each(|&b| net.bus[b][BUS_TYPE] = PV);
    }
    Ok(())
}

/// The runpf ENFORCE_Q_LIMS loop around Newton: solve, pin the violators, solve again from the same starting voltages, until none
/// violates. A pinned gen stays off (the case reports its Pg and fixed Qg); if the slack moved, angles are shifted back to the
/// original slack bus's.
fn solve_with_q_limits(
    net: &mut Net,
    (ybus, y, v0): (&Ybus, &[[C; 4]], &[C]),
    mut sets: BusSets,
    o: &Opts,
) -> Result<bool, String> {
    let (ref0, va_ref0) = (sets.0.clone(), net.bus[sets.0[0]][VA]);
    let mut pinned = false;
    let ok = loop {
        let ok = newton_pass(net, (ybus, y, v0), (&sets.0, &sets.1, &sets.2), o)?;
        let (mx, mn) = q_violations(net);
        if mx.is_empty() && mn.is_empty() {
            break ok;
        }
        if all_remaining_violate(net, &mx, &mn) {
            break false;
        }
        pin_violators(net, &mut sets, (&mx, &mn))?;
        pinned = true;
    };
    if pinned && sets.0 != ref0 {
        let shift = va_ref0 - net.bus[ref0[0]][VA];
        net.bus.iter_mut().for_each(|b| b[VA] += shift);
    }
    Ok(ok)
}

/// AC solve of `net` in place; false when Newton did not converge.
fn solve_ac(net: &mut Net, sets: BusSets, o: &Opts) -> Result<bool, String> {
    let v0 = initial_voltages(net, &sets.2);
    let y = branch_y(net);
    let ybus = make_ybus(net, &y);
    let prep = (&ybus, &y[..], &v0[..]);
    if o.enforce_q_lims {
        solve_with_q_limits(net, prep, sets, o)
    } else {
        newton_pass(net, prep, (&sets.0, &sets.1, &sets.2), o)
    }
}

/// Connected components over the in-service branches, as bus flags, lowest bus first.
fn islands(n: &Net) -> Vec<Vec<bool>> {
    let mut out: Vec<Vec<bool>> = vec![];
    for i in 0..n.bus.len() {
        if !out.iter().any(|isl| isl[i]) {
            out.push(reachable(n, &[i]));
        }
    }
    out
}

/// (load, in-service capacity) of an island: what ranks it.
fn load_cap(n: &Net, isl: &[bool]) -> (f64, f64) {
    let load = (0..n.bus.len()).filter(|&k| isl[k]).map(|k| n.bus[k][PD]);
    let cap = (0..n.gen.len()).filter(|&g| isl[n.gbus[g]] && on(&n.gen[g]));
    (load.sum(), cap.map(|g| n.gen[g][PMAX]).sum())
}

/// The islands that hold a unit (a gen on a reference or PV bus), the reference island first (most load, ties: most
/// capacity, then lowest bus index), then the rest by lowest bus index.
fn energized_islands(n: &Net, sets: &BusSets, prefer: Option<usize>) -> Vec<Vec<bool>> {
    let mut out: Vec<Vec<bool>> = islands(n)
        .into_iter()
        .filter(|isl| sets.0.iter().chain(&sets.1).any(|&k| isl[k]))
        .collect();
    let mut best = (0, None);
    let kept = prefer.and_then(|r| n.bus_ext.iter().position(|&e| e == r));
    match kept.and_then(|k| out.iter().position(|isl| isl[k])) {
        Some(i) => best.0 = i,
        None => {
            for (i, isl) in out.iter().enumerate() {
                let key = load_cap(n, isl);
                if best.1.is_none_or(|b| key > b) {
                    best = (i, Some(key));
                }
            }
        }
    }
    if !out.is_empty() {
        let first = out.remove(best.0);
        out.insert(0, first);
    }
    out
}

/// Where the energized network grows from: the reference buses, unless the slack's island is not the reference island,
/// in which case that island's first PV bus.
fn seeds(sets: &BusSets, first: Option<&Vec<bool>>) -> Vec<usize> {
    match first {
        Some(isl) if !sets.0.iter().any(|&r| isl[r]) => {
            sets.1.iter().copied().filter(|&p| isl[p]).take(1).collect()
        }
        _ => sets.0.clone(),
    }
}

/// Switch off the buses the reference buses cannot reach and rebuild the network without them.
fn drop_unreachable(
    case: &Case,
    off: &mut [bool],
    net: Net,
    sets: BusSets,
    first: Option<&Vec<bool>>,
) -> Result<(Net, BusSets), String> {
    let seen = reachable(&net, &seeds(&sets, first));
    if seen.iter().all(|s| *s) {
        return Ok((net, sets));
    }
    for (i, s) in seen.iter().enumerate() {
        if !s {
            off[net.bus_ext[i]] = true;
        }
    }
    let net = ext2int(case, off)?;
    let sets = island_sets(&net)?;
    Ok((net, sets))
}

/// Zero `cols` of every row.
fn clear<const N: usize>(rows: &mut [[f64; N]], cols: &[usize]) {
    rows.iter_mut()
        .for_each(|r| cols.iter().for_each(|&c| r[c] = 0.0));
}

/// Copy `cols` of the solved internal rows `src` onto their external rows `ext` of `dst`.
fn put<const N: usize>(dst: &mut [[f64; N]], ext: &[usize], src: &[[f64; N]], cols: &[usize]) {
    for (&r, s) in ext.iter().zip(src) {
        cols.iter().for_each(|&c| dst[r][c] = s[c]);
    }
}

const BUS_OUT: [usize; 2] = [VM, VA];
const GEN_OUT: [usize; 2] = [PG, QG];
const BR_OUT: [usize; 4] = [PF, QF, PT, QT];

/// Put the solved parts of `net` onto `out`.
fn put_net(out: &mut Case, net: &Net) {
    put(&mut out.bus, &net.bus_ext, &net.bus, &BUS_OUT);
    put(&mut out.gen, &net.gen_ext, &net.gen, &GEN_OUT);
    put(&mut out.branch, &net.br_ext, &net.br, &BR_OUT);
}

/// int2ext: copy the solved internal rows back onto a copy of `case`; everything not solved reads zero.
fn int2ext(case: &Case, net: &Net, off: &[bool], deenergize: bool) -> Case {
    let mut out = case.clone();
    for (r, b) in out.bus.iter_mut().enumerate() {
        if off[r] || (deenergize && b[BUS_TYPE] == NONE) {
            b[VM] = 0.0;
            b[VA] = 0.0;
        }
    }
    clear(&mut out.gen, &GEN_OUT);
    clear(&mut out.branch, &BR_OUT);
    put_net(&mut out, net);
    out
}

/// The buses of an energized island solved alone: its reference buses, else the bus of its largest in-service unit (ties:
/// lowest bus) in place of `bustypes`' first PV bus.
fn island_sets(n: &Net) -> Result<BusSets, String> {
    let (r, pv, pq) = bustypes(n)?;
    if n.bus[r[0]][BUS_TYPE] == REF {
        return Ok((r, pv, pq));
    }
    let units: Vec<usize> = r.iter().chain(&pv).copied().collect();
    let mut best: Option<usize> = None;
    for g in (0..n.gen.len()).filter(|&g| on(&n.gen[g]) && units.contains(&n.gbus[g])) {
        if best.is_none_or(|b| n.gen[g][PMAX] > n.gen[b][PMAX]) {
            best = Some(g);
        }
    }
    let refbus = n.gbus[best.unwrap_or(0)];
    let pv = units.into_iter().filter(|&b| b != refbus).collect();
    Ok((vec![refbus], pv, pq))
}

fn solve_net(net: &mut Net, sets: BusSets, o: &Opts) -> Result<bool, String> {
    if o.dc {
        dc(net, (&sets.0, &sets.1, &sets.2))?;
        Ok(true)
    } else {
        solve_ac(net, sets, o)
    }
}

/// Several energized islands: each is solved alone (the other buses switched off) and the results merged.
fn solve_islands(case: &Case, net: &Net, isls: &[Vec<bool>], o: &Opts) -> Result<Solved, String> {
    let mut out = case.clone();
    clear(&mut out.bus, &BUS_OUT);
    clear(&mut out.gen, &GEN_OUT);
    clear(&mut out.branch, &BR_OUT);
    let mut island = vec![0; case.bus.len()];
    let mut success = true;
    for (k, isl) in isls.iter().enumerate() {
        let mut off = vec![false; case.bus.len()];
        for (i, &r) in net.bus_ext.iter().enumerate() {
            off[r] = !isl[i];
        }
        let mut sub = ext2int(case, &off)?;
        let sets = island_sets(&sub)?;
        success &= solve_net(&mut sub, sets, o)?;
        put_net(&mut out, &sub);
        sub.bus_ext.iter().for_each(|&r| island[r] = k + 1);
    }
    Ok(Solved {
        case: out,
        success,
        island,
    })
}

/// runpf: solve `case` (not modified) and return the case with VM/VA, Pg/Qg and branch flows filled in.
/// `Err` means the problem could not be set up or the Jacobian was singular; `success == false` means no convergence.
/// With `deenergize`, every island that holds a unit is solved with its own reference bus.
pub fn runpf(case: &Case, o: &Opts) -> Result<Solved, String> {
    let mut off = vec![false; case.bus.len()];
    let mut net = ext2int(case, &off)?;
    let sets = bustypes(&net);
    if o.blackout && sets.is_err() {
        return solve_islands(case, &net, &[], o);
    }
    let mut sets = sets?;
    if o.deenergize {
        let isls = energized_islands(&net, &sets, o.prefer);
        if isls.len() > 1 {
            return solve_islands(case, &net, &isls, o);
        }
        (net, sets) = drop_unreachable(case, &mut off, net, sets, isls.first())?;
    }
    let success = solve_net(&mut net, sets, o)?;
    let mut island = vec![0; case.bus.len()];
    net.bus_ext.iter().for_each(|&r| island[r] = 1);
    Ok(Solved {
        case: int2ext(case, &net, &off, o.deenergize),
        success,
        island,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn no_unit_left_is_an_error_unless_blackout() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut case = load_file(&dir.join("tests/golden/committed/case9.py")).unwrap();
        case.gen.iter_mut().for_each(|g| g[GEN_STATUS] = 0.0);
        let mut o = Opts {
            deenergize: true,
            ..Default::default()
        };
        assert!(runpf(&case, &o).is_err());
        o.blackout = true;
        let s = runpf(&case, &o).unwrap();
        assert!(s.success && s.island.iter().all(|&k| k == 0));
        assert!(s.case.bus.iter().all(|b| b[VM] == 0.0));
    }

    /// case9 with its generators and bus types: the network, branch admittances, bus sets and a start that is not flat.
    fn setup() -> (Net, Vec<[C; 4]>, BusSets, Vec<C>) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let case = load_file(&dir.join("tests/golden/committed/case9.py")).unwrap();
        let net = ext2int(&case, &vec![false; case.bus.len()]).unwrap();
        let (y, sets) = (branch_y(&net), bustypes(&net).unwrap());
        let v = (0..net.bus.len())
            .map(|k| C::from_polar(1.0 + 0.01 * k as f64, 0.05 * k as f64))
            .collect();
        (net, y, sets, v)
    }

    /// A breaker closes on a dead bus behind phase shifts. Started at 0 degrees Newton lands on V = 0, which also
    /// solves a bus with no load.
    #[test]
    fn a_dead_bus_restarts_at_the_angle_of_its_live_neighbours() {
        let mut case = shifted_feeder();
        (case.bus[5][PD], case.bus[2][PD]) = (0.0, 10.0);
        let o = Opts::default();
        let want = runpf(&case, &o).unwrap();
        assert!(want.success);
        let mut again = want.case.clone();
        for b in &mut again.bus[4..] {
            (b[VM], b[VA]) = (0.0, 0.0);
        }
        let net = ext2int(&again, &[false; 6]).unwrap();
        let v = initial_voltages(&net, &[1, 2, 3, 4, 5]);
        for (v, b) in v.iter().zip(&want.case.bus) {
            assert!((v.arg().to_degrees() - b[VA]).abs() < 1.0, "{v} {b:?}");
        }
        assert!((v[5].norm() - 1.0).abs() < 1e-12);
        let s = runpf(&again, &o).unwrap();
        for (b, w) in s.case.bus.iter().zip(&want.case.bus) {
            assert!((b[VM] - w[VM]).abs() < 1e-9, "{b:?} {w:?}");
            assert!((b[VA] - w[VA]).abs() < 1e-9, "{b:?} {w:?}");
        }
    }

    /// A radial feeder of six buses behind five 30 degree shifts, the reference at 10 degrees and one branch written
    /// from its far side.
    pub(crate) fn shifted_feeder() -> Case {
        let n = 6;
        let mut case = Case {
            base_mva: 100.0,
            ..Default::default()
        };
        for i in 1..=n {
            let mut b = [0.0; 13];
            (b[BUS_I], b[BUS_TYPE], b[VM]) = (i as f64, PQ, 1.0);
            case.bus.push(b);
        }
        (case.bus[0][BUS_TYPE], case.bus[0][VA]) = (REF, 10.0);
        case.bus[n - 1][PD] = 10.0;
        let mut g = [0.0; 21];
        (g[GEN_BUS], g[VG], g[GEN_STATUS]) = (1.0, 1.0, 1.0);
        case.gen.push(g);
        for i in 1..n {
            let mut r = [0.0; 17];
            (r[F_BUS], r[T_BUS], r[SHIFT]) = (i as f64, i as f64 + 1.0, 30.0);
            (r[BR_X], r[BR_STATUS]) = (0.05, 1.0);
            case.branch.push(r);
        }
        let r = &mut case.branch[2];
        (r[F_BUS], r[T_BUS], r[SHIFT]) = (4.0, 3.0, -30.0);
        case
    }

    /// Newton from the flat start fails on the shifted feeder, the shifted start converges.
    #[test]
    fn a_flat_start_behind_several_shifts_is_tried_again_from_the_shifts() {
        let case = shifted_feeder();
        let n = case.bus.len();
        let net = ext2int(&case, &vec![false; n]).unwrap();
        let (ref_, pv, pq) = bustypes(&net).unwrap();
        let ybus = make_ybus(&net, &branch_y(&net));
        let v0 = initial_voltages(&net, &pq);
        let flat = newtonpf(&ybus, &make_sbus(&net), &v0, (&pv, &pq), &Opts::default());
        assert!(!matches!(flat, Ok((_, true))), "{flat:?}");
        // the start follows the shifts from the reference angle, and keeps the magnitudes
        let start = shifted_start(&net, &v0, &ref_).unwrap();
        for (k, v) in start.iter().enumerate() {
            let want = C::from_polar(v0[k].norm(), (10.0 - 30.0 * k as f64).to_radians());
            assert!((v - want).norm() < 1e-12, "bus {k}: {v} vs {want}");
        }
        let s = runpf(&case, &Opts::default()).unwrap();
        assert!(s.success);
        for (k, b) in s.case.bus.iter().enumerate() {
            let lag = 10.0 - 30.0 * k as f64;
            let off = (b[VA] - lag + 180.0).rem_euclid(360.0) - 180.0;
            assert!(off <= 0.0 && off > -2.0, "bus {k}: {} vs {lag}", b[VA]);
        }
        // no second try for a start with angles of its own, or a case with no shift
        let mut own = v0.clone();
        own[1] = C::from_polar(1.0, 0.1);
        assert!(shifted_start(&net, &own, &ref_).is_none());
        // the first bus counts too: its 10 degrees are its own angle when it is not the reference
        assert!(shifted_start(&net, &v0, &[1]).is_none());
        let mut plain = case.clone();
        plain.branch.iter_mut().for_each(|r| r[SHIFT] = 0.0);
        let net = ext2int(&plain, &vec![false; n]).unwrap();
        assert!(shifted_start(&net, &v0, &ref_).is_none());
    }

    /// The dense Ybus, row-major: the reference the sparse one must equal.
    fn dense_ybus(n: &Net, y: &[[C; 4]]) -> Vec<C> {
        let nb = n.bus.len();
        let mut m = vec![C::new(0.0, 0.0); nb * nb];
        for (k, a) in y.iter().enumerate() {
            let (f, t) = (n.fb[k], n.tb[k]);
            m[f * nb + f] += a[0];
            m[f * nb + t] += a[1];
            m[t * nb + f] += a[2];
            m[t * nb + t] += a[3];
        }
        for (i, b) in n.bus.iter().enumerate() {
            m[i * nb + i] += C::new(b[GS], b[BS]) / n.base;
        }
        m
    }

    #[test]
    fn the_sparse_ybus_and_its_product_equal_the_dense_ones() {
        let (mut net, y, _, v) = setup();
        net.bus[4][BS] = 30.0; // a shunt adds to the diagonal
        let (ys, yd) = (make_ybus(&net, &y), dense_ybus(&net, &y));
        let nb = net.bus.len();
        for c in 0..nb {
            let col = ys.col(c);
            assert!(ys.row[col.clone()].windows(2).all(|w| w[0] < w[1]));
            for r in 0..nb {
                let at = col.clone().find(|&e| ys.row[e] == r);
                assert_eq!(at.map_or(C::new(0.0, 0.0), |e| ys.val[e]), yd[r * nb + c]);
            }
        }
        assert_eq!(
            ys.row.len(),
            nb + 2 * y.len(),
            "a diagonal and two off-diagonals each"
        );
        let want: Vec<C> = (0..nb)
            .map(|r| (0..nb).map(|c| yd[r * nb + c] * v[c]).sum())
            .collect();
        assert_eq!(matvec(&ys, &v), want);
    }

    #[test]
    fn the_sparse_jacobian_equals_the_dense_one_on_a_fixed_pattern() {
        let (net, y, (_, pv, pq), v) = setup();
        let (ys, yd) = (make_ybus(&net, &y), dense_ybus(&net, &y));
        let (nb, np, n) = (v.len(), pv.len() + pq.len(), pv.len() + 2 * pq.len());
        let ib: Vec<C> = (0..nb)
            .map(|r| (0..nb).map(|c| yd[r * nb + c] * v[c]).sum())
            .collect();
        let pvpq: Vec<usize> = pv.iter().chain(&pq).copied().collect();
        let j = jacobian(&ys, &v, &pv, &pq);
        assert_eq!(j.n, n);
        let mut dense = vec![0.0; n * n];
        for c in 0..n {
            assert!(j.idx[j.ptr[c]..j.ptr[c + 1]]
                .windows(2)
                .all(|w| w[0] < w[1]));
            for e in j.ptr[c]..j.ptr[c + 1] {
                dense[j.idx[e] * n + c] = j.val[e];
            }
        }
        for (a, &r) in pvpq.iter().enumerate() {
            for (b, &c) in pvpq.iter().enumerate() {
                let (d, i) = (
                    if r == c { ib[r] } else { C::new(0.0, 0.0) },
                    yd[r * nb + c],
                );
                let dva = C::new(0.0, 1.0) * v[r] * (d - i * v[c]).conj();
                assert_eq!(dense[a * n + b], dva.re, "dP/dVa {r} {c}");
            }
        }
        // the Vm columns and the Q rows: central difference of the injections
        let inj =
            |v: &[C]| -> Vec<C> { (0..nb).map(|r| v[r] * matvec(&ys, v)[r].conj()).collect() };
        let h = 1e-6;
        for (k, &c) in pq.iter().enumerate() {
            let (mut up, mut dn) = (v.clone(), v.clone());
            up[c] = C::from_polar(v[c].norm() + h, v[c].arg());
            dn[c] = C::from_polar(v[c].norm() - h, v[c].arg());
            let (su, sd) = (inj(&up), inj(&dn));
            for (a, &r) in pvpq.iter().enumerate() {
                let want = (su[r] - sd[r]).re / (2.0 * h);
                assert!(
                    (dense[a * n + np + k] - want).abs() < 1e-6,
                    "dP/dVm {r} {c}"
                );
            }
            for (a, &r) in pq.iter().enumerate() {
                let want = (su[r] - sd[r]).im / (2.0 * h);
                assert!(
                    (dense[(np + a) * n + np + k] - want).abs() < 1e-6,
                    "dQ/dVm {r} {c}"
                );
            }
        }
        // Q rows of the Va columns
        for (b, &c) in pvpq.iter().enumerate() {
            let (mut up, mut dn) = (v.clone(), v.clone());
            up[c] = C::from_polar(v[c].norm(), v[c].arg() + h);
            dn[c] = C::from_polar(v[c].norm(), v[c].arg() - h);
            let (su, sd) = (inj(&up), inj(&dn));
            for (a, &r) in pq.iter().enumerate() {
                let want = (su[r] - sd[r]).im / (2.0 * h);
                assert!(
                    (dense[(np + a) * n + b] - want).abs() < 1e-6,
                    "dQ/dVa {r} {c}"
                );
            }
        }
        // the pattern depends on the network, not the voltages, so the order cache hits on every Newton step
        let other: Vec<C> = v.iter().map(|x| x * C::from_polar(1.0, 0.1)).collect();
        let j2 = jacobian(&ys, &other, &pv, &pq);
        assert_eq!((&j.ptr, &j.idx), (&j2.ptr, &j2.idx));
    }
}
