//! PV and QV curves: the voltage stability margin of the grid island. The PV curve is a port of MATPOWER 8.1 `runcpf`
//! (the legacy loop, commit 1a828c7a) and its `cpf_*` helpers with the default options: pseudo arc length, a fixed step,
//! stop at the nose, no generator, voltage or flow limits. Every load (at constant power factor) and every generator not
//! on a reference bus grow together, and the reference bus takes up the rest. The QV curve is a sweep of Newton power
//! flows with one load bus held at each voltage by a source with no reactive limit.
//!
//! Copyright (c) 1996-2025, Power Systems Engineering Research Center (PSERC) and individual contributors.
//! All rights reserved. MATPOWER is BSD 3-clause licensed; the full notice is in the NOTICE file at the repository root.
//! Port copyright (c) 2026 Ryan Adams, MIT.

use super::case::*;
use super::lu::Csc;
use super::pf::{
    branch_y, bustypes, initial_voltages, jacobian, lu_solve_csc, make_sbus, make_ybus, matvec,
    mismatch, newton_retry, newtonpf, norm_inf, step_voltages, Net, Opts, Ybus,
};
use super::sc::{bus_name, island};
use num_complex::Complex64 as C;
use serde::Serialize;

/// The target load and non-reference generation, as a multiple of the base: lambda 1 is the target.
pub const GROWTH: f64 = 2.0;
/// mpoption cpf.step: the fixed pseudo arc length step.
pub const STEP: f64 = 0.05;
/// mpoption cpf.nose_tol: the nose is where the lambda part of the unit tangent is this small.
pub const NOSE_TOL: f64 = 1e-5;
pub const MAX_STEPS: usize = 2000;
pub const QV_VMIN: f64 = 0.5;
pub const QV_VMAX: f64 = 1.2;
/// QV grid points per pu.
pub const QV_STEPS: f64 = 100.0;
pub const FEEDER_STAB: &str =
    "PV and QV curves cover balanced cases. A feeder report has voltage and current only.";

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PvBus {
    pub name: String,
    /// No generator in service at the bus.
    pub load_bus: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct PvCurve {
    /// The island buses, in case order.
    pub buses: Vec<PvBus>,
    pub lam: Vec<f64>,
    pub load_mw: Vec<f64>,
    /// `vm[point][bus]`, in the order of `buses`.
    pub vm: Vec<Vec<f64>>,
    pub base_load_mw: f64,
    pub max_lam: f64,
    pub margin_mw: f64,
    pub nose: bool,
    pub weakest: Option<String>,
    pub stop: Option<String>,
    pub unreached: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct QvCurve {
    pub bus: String,
    pub v0: f64,
    pub v: Vec<f64>,
    pub q_mvar: Vec<f64>,
    pub q_min_mvar: f64,
    pub v_at_q_min: f64,
    pub min_found: bool,
    pub stop: Option<String>,
}

/// The island of a case with its base case solved.
struct Grid {
    net: Net,
    unreached: Vec<String>,
    ybus: Ybus,
    sbus: Vec<C>,
    pv: Vec<usize>,
    pq: Vec<usize>,
    v: Vec<C>,
}

/// Newton (tol 1e-8, 10 iterations); `None` when it does not converge or the Jacobian is singular.
fn solve(g: &Grid, v0: &[C], (pv, pq): (&[usize], &[usize])) -> Option<Vec<C>> {
    match newtonpf(&g.ybus, &g.sbus, v0, (pv, pq), &Opts::default()) {
        Ok((v, true)) => Some(v),
        _ => None,
    }
}

/// The island of `case` and its base case solved by Newton from the case VM and VA, generator buses at VG,
/// with the shifted retry of the power flow.
fn base(case: &Case, what: &str) -> Result<Grid, String> {
    let (net, unreached) = island(case, what)?;
    let (ref_, pv, pq) = bustypes(&net)?;
    let ybus = make_ybus(&net, &branch_y(&net));
    let sbus = make_sbus(&net);
    let v0 = initial_voltages(&net, &pq);
    let mut g = Grid {
        net,
        unreached,
        ybus,
        sbus,
        pv,
        pq,
        v: vec![],
    };
    let sets = (&ref_[..], &g.pv[..], &g.pq[..]);
    g.v = match newton_retry(&g.net, (&g.ybus, &g.sbus, &v0), sets, &Opts::default()) {
        Ok((v, true)) => v,
        _ => return Err(format!("{what}: the base case does not converge")),
    };
    Ok(g)
}

fn load_bus(n: &Net, i: usize) -> bool {
    !n.gbus.contains(&i)
}

/// A continuation point: the voltages, lambda, and the unit tangent over x = [Va(pv); Va(pq); Vm(pq); lam].
struct Point {
    v: Vec<C>,
    lam: f64,
    z: Vec<f64>,
}

/// The continuation problem: the base, the transfer `sxfr` = target injection - base injection, and dF/dlam.
struct Cpf {
    g: Grid,
    sxfr: Vec<C>,
    dfdl: Vec<f64>,
}

impl Cpf {
    /// runcpf's target: loads and non-reference generation times GROWTH. Sxfr = (GROWTH - 1) (Cg PG - (PD + j QD)) / baseMVA.
    fn new(g: Grid) -> Cpf {
        let n = &g.net;
        let k = (GROWTH - 1.0) / n.base;
        let mut sxfr: Vec<C> = n.bus.iter().map(|b| -C::new(b[PD], b[QD]) * k).collect();
        for (gen, &b) in n.gen.iter().zip(&n.gbus) {
            if n.bus[b][BUS_TYPE] != REF {
                sxfr[b] += gen[PG] * k;
            }
        }
        let dfdl = (g.pv.iter().chain(&g.pq).map(|&i| -sxfr[i].re))
            .chain(g.pq.iter().map(|&i| -sxfr[i].im))
            .collect();
        Cpf { g, sxfr, dfdl }
    }

    /// The bus injections at `lam`: S = Sbase + lam Sxfr.
    fn sbus(&self, lam: f64) -> Vec<C> {
        (self.g.sbus.iter().zip(&self.sxfr))
            .map(|(b, x)| b + lam * x)
            .collect()
    }

    /// x = [Va(pv); Va(pq); Vm(pq); lam], angles in radians.
    fn state(&self, v: &[C], lam: f64) -> Vec<f64> {
        let (pv, pq) = (&self.g.pv, &self.g.pq);
        (pv.iter().chain(pq).map(|&i| v[i].arg()))
            .chain(pq.iter().map(|&i| v[i].norm()))
            .chain([lam])
            .collect()
    }

    /// cpf_corrector and cpf_tangent's Jacobian: the power flow Jacobian, the column dF/dlam, and the row `last`
    /// (cpf_p_jac, pseudo arc length: the previous tangent). The new row and column are stored in full, zeros too,
    /// so the pattern stays the same from step to step.
    fn augmented(&self, v: &[C], last: &[f64]) -> Csc {
        let n = self.dfdl.len();
        let j = jacobian(&self.g.ybus, v, &self.g.pv, &self.g.pq);
        let mut a = Csc {
            n: n + 1,
            ptr: vec![0],
            idx: vec![],
            val: vec![],
        };
        for (c, &lc) in last.iter().enumerate().take(n) {
            let r = j.ptr[c]..j.ptr[c + 1];
            a.idx.extend_from_slice(&j.idx[r.clone()]);
            a.val.extend_from_slice(&j.val[r]);
            a.idx.push(n);
            a.val.push(lc);
            a.ptr.push(a.idx.len());
        }
        a.idx.extend(0..n + 1);
        a.val.extend(self.dfdl.iter().chain(&last[n..]));
        a.ptr.push(a.idx.len());
        a
    }

    /// cpf_tangent: the unit tangent at `v`, `prev` the previous tangent (e_last at the base: the natural first step).
    fn tangent(&self, v: &[C], prev: &[f64]) -> Result<Vec<f64>, String> {
        let m = prev.len();
        let mut e = vec![0.0; m];
        e[m - 1] = 1.0;
        let w = lu_solve_csc(&self.augmented(v, prev), e)?;
        let norm = w.iter().map(|x| x * x).sum::<f64>().sqrt();
        Ok(w.iter().map(|x| x / norm).collect())
    }

    /// [F; P]: the power mismatch at `lam` and cpf_p (pseudo arc length) P = z' (x - x0) - step.
    fn residual(&self, (v, lam): (&[C], f64), z: &[f64], x0: &[f64], step: f64) -> Vec<f64> {
        let mut f = mismatch(&self.g.ybus, &self.sbus(lam), v, &self.g.pv, &self.g.pq);
        let x = self.state(v, lam);
        let p: f64 = (z.iter().zip(x.iter().zip(x0)))
            .map(|(z, (a, b))| z * (a - b))
            .sum();
        f.push(p - step);
        f
    }

    /// cpf_predictor and cpf_corrector: `step` along the tangent of `p`, then Newton on [F; P] (tol 1e-8 on the
    /// inf-norm, 10 iterations). `None` when it does not converge.
    fn correct(&self, p: &Point, step: f64) -> Option<(Vec<C>, f64)> {
        let o = Opts::default();
        let (m, x0) = (p.z.len(), self.state(&p.v, p.lam));
        let dz: Vec<f64> = p.z.iter().map(|z| z * step).collect();
        let mut v = step_voltages(&p.v, &dz, &self.g.pv, &self.g.pq);
        let mut lam = p.lam + dz[m - 1];
        // the check before each of the max_it updates and after the last one (the extra update after it is unused)
        for _ in 0..=o.max_it {
            let f = self.residual((&v, lam), &p.z, &x0, step);
            if norm_inf(&f) < o.tol {
                return Some((v, lam));
            }
            let dx =
                lu_solve_csc(&self.augmented(&v, &p.z), f.iter().map(|x| -x).collect()).ok()?;
            v = step_voltages(&v, &dx, &self.g.pv, &self.g.pq);
            lam += dx[m - 1];
        }
        None
    }
}

/// The step, the step budget and the rollbacks in a row a PV trace allows: the constants, other values only in tests.
struct Limits {
    step: f64,
    steps: usize,
    rollbacks: usize,
}

/// runcpf's limit of 26 rollbacks in a row (cpf_detect_events) to locate the nose.
const LIMITS: Limits = Limits {
    step: STEP,
    steps: MAX_STEPS,
    rollbacks: 26,
};

/// The accepted points, whether the last one is the nose, and why the curve stopped short of it.
type Trace = (Vec<Point>, bool, Option<String>);

fn singular(lam: f64) -> String {
    let grew = lam * 100.0;
    format!("PV curve: the equations are singular after a load growth of {grew:.1} percent")
}

/// The runcpf loop: predict, correct, the tangent at the new point, then the nose event on its lambda part
/// (cpf_nose_event). A sign change rolls back and retries a secant step; a retry that undershoots is kept and the next
/// step is the secant of what is left (cpf_detect_events and the runcpf locating logic).
fn trace(c: &Cpf, start: Point, l: &Limits) -> Result<Trace, String> {
    let mut pts = vec![start];
    let (mut step, mut over, mut rollbacks) = (l.step, None, 0);
    for _ in 0..l.steps {
        let cx = &pts[pts.len() - 1];
        let Some((v, lam)) = c.correct(cx, step) else {
            let grew = format!("{:.1}", cx.lam * 100.0);
            let why = format!("The power flow did not converge after a load growth of {grew} percent. The curve ends there.");
            return Ok((pts, false, Some(why)));
        };
        let z = c.tangent(&v, &cx.z).map_err(|_| singular(lam))?;
        let (ef, cef) = (z[z.len() - 1], cx.z[cx.z.len() - 1]);
        let nose = ef.abs() <= NOSE_TOL;
        if ef.signum() != cef.signum() && !nose {
            rollbacks += 1;
            if rollbacks > l.rollbacks {
                return Err("PV curve: could not locate the nose".into());
            }
            over = Some((step, ef));
            step *= cef / (cef - ef);
            continue;
        }
        // `over` stays set, as in runcpf: from here on each step is a secant step to the nose
        step = match over {
            Some((s, oef)) => ef / (ef - oef) * (s - step),
            None => l.step,
        };
        rollbacks = 0;
        pts.push(Point { v, lam, z });
        if nose {
            return Ok((pts, true, None));
        }
    }
    let why = format!("No nose in {} steps. The curve ends there.", l.steps);
    Ok((pts, false, Some(why)))
}

/// The PV curve of the grid island: every load and every non-reference generator grow together until the voltage
/// collapses (the nose), as MATPOWER `runcpf(base, target)` with the default options.
pub fn pv_curve(case: &Case) -> Result<PvCurve, String> {
    pv_with(case, &LIMITS)
}

fn pv_with(case: &Case, l: &Limits) -> Result<PvCurve, String> {
    let c = Cpf::new(base(case, "PV curve")?);
    if c.dfdl.iter().all(|&x| x == 0.0) {
        return Err("PV curve needs load or generation to grow on the island".into());
    }
    let n = &c.g.net;
    let base_load_mw: f64 = n.bus.iter().map(|b| b[PD]).sum();
    if base_load_mw <= 0.0 {
        return Err("PV curve needs load on the island".into());
    }
    let mut e = vec![0.0; c.dfdl.len() + 1];
    e[c.dfdl.len()] = 1.0;
    let z = c.tangent(&c.g.v, &e).map_err(|_| singular(0.0))?;
    let start = Point {
        v: c.g.v.clone(),
        lam: 0.0,
        z,
    };
    let (pts, nose, stop) = trace(&c, start, l)?;
    let lam: Vec<f64> = pts.iter().map(|p| p.lam).collect();
    let vm: Vec<Vec<f64>> = (pts.iter())
        .map(|p| p.v.iter().map(|x| x.norm()).collect())
        .collect();
    let max_lam = lam.iter().copied().fold(0.0, f64::max);
    let last = &vm[vm.len() - 1];
    let weakest = (last.iter().enumerate())
        .filter(|&(i, _)| load_bus(n, i))
        .min_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| bus_name(case, n.bus_ext[i]));
    Ok(PvCurve {
        buses: (0..n.bus.len())
            .map(|i| PvBus {
                name: bus_name(case, n.bus_ext[i]),
                load_bus: load_bus(n, i),
            })
            .collect(),
        load_mw: lam.iter().map(|l| base_load_mw * (1.0 + l)).collect(),
        lam,
        vm,
        base_load_mw,
        max_lam,
        margin_mw: max_lam * base_load_mw,
        nose,
        weakest,
        stop,
        unreached: c.g.unreached.clone(),
    })
}

/// Newton at each voltage of `pts` in turn with bus `k` held there as a PV bus, warm from the previous point (`v` for
/// the first): the (voltage, Mvar a source at `k` must inject) of each, up to the first that does not converge.
fn sweep(g: &Grid, k: usize, v: &[C], pts: &[f64]) -> Vec<(f64, f64)> {
    let mut pv = g.pv.clone();
    pv.push(k);
    pv.sort_unstable();
    let pq: Vec<usize> = g.pq.iter().copied().filter(|&i| i != k).collect();
    let mut v = v.to_vec();
    let mut out = vec![];
    for &x in pts {
        v[k] = v[k] * (x / v[k].norm());
        let Some(s) = solve(g, &v, (&pv, &pq)) else {
            break;
        };
        v = s;
        let q = (v[k] * matvec(&g.ybus, &v)[k].conj()).im * g.net.base + g.net.bus[k][QD];
        out.push((x, q));
    }
    out
}

/// The QV curve of load bus `bus`: the reactive power a source there must inject to hold each voltage of the grid
/// QV_VMIN..=QV_VMAX (QV_STEPS points per pu) and the base voltage, swept up and down from the base.
pub fn qv_curve(case: &Case, bus: &str) -> Result<QvCurve, String> {
    let row = (0..case.bus.len())
        .find(|&r| bus_name(case, r) == bus)
        .ok_or_else(|| format!("QV curve: no bus {bus}"))?;
    let g = base(case, "QV curve")?;
    let k = (g.net.bus_ext.iter().position(|&r| r == row))
        .ok_or_else(|| format!("QV curve: {bus} is not connected to a reference bus"))?;
    if !load_bus(&g.net, k) {
        return Err(format!(
            "QV curve needs a load bus. {bus} has a generator in service."
        ));
    }
    let v0 = g.v[k].norm();
    let lo = (QV_VMIN * QV_STEPS).round() as i64;
    let hi = (QV_VMAX * QV_STEPS).round() as i64;
    // the grid points more than 1e-6 above the base voltage, ascending, and below it, descending
    let grid: Vec<f64> = (lo..=hi).map(|i| i as f64 / QV_STEPS).collect();
    let up: Vec<f64> = grid.iter().copied().filter(|&x| x - v0 > 1e-6).collect();
    let down: Vec<f64> = grid
        .iter()
        .rev()
        .copied()
        .filter(|&x| v0 - x > 1e-6)
        .collect();
    let mut rows = sweep(&g, k, &g.v, &[v0]);
    let below = sweep(&g, k, &g.v, &down);
    let stop = (below.len() < down.len()).then(|| {
        let last = below.last().map_or(v0, |r| r.0);
        format!("The power flow did not converge below {last:.2} pu.")
    });
    rows.extend(below);
    rows.extend(sweep(&g, k, &g.v, &up));
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let low = (0..rows.len())
        .min_by(|&a, &b| rows[a].1.total_cmp(&rows[b].1))
        .expect("rows holds the base point");
    Ok(QvCurve {
        bus: bus.to_string(),
        v0,
        q_min_mvar: rows[low].1,
        v_at_q_min: rows[low].0,
        min_found: low > 0,
        v: rows.iter().map(|r| r.0).collect(),
        q_mvar: rows.iter().map(|r| r.1).collect(),
        stop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case9() -> Case {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        load_file(&dir.join("tests/golden/committed/case9.py")).unwrap()
    }

    fn limits(step: f64, steps: usize, rollbacks: usize) -> Limits {
        Limits {
            step,
            steps,
            rollbacks,
        }
    }

    #[test]
    fn a_flat_case_behind_several_shifts_has_a_base_case() {
        let pv = pv_curve(&crate::power::pf::tests::shifted_feeder()).unwrap();
        assert!(pv.lam.len() > 1);
    }

    #[test]
    fn a_corrector_failure_ends_the_curve() {
        // from lam 1.36 a 0.5 step is more than the corrector can reach
        let pv = pv_with(&case9(), &limits(0.5, MAX_STEPS, 26)).unwrap();
        assert!(!pv.nose);
        assert_eq!(pv.lam.len(), 4);
        let want = "The power flow did not converge after a load growth of 136.0 percent. The curve ends there.";
        assert_eq!(pv.stop.as_deref(), Some(want));
        assert_eq!(format!("{:.1}", pv.max_lam * 100.0), "136.0");
    }

    #[test]
    fn the_step_budget_ends_the_curve() {
        let pv = pv_with(&case9(), &limits(STEP, 3, 26)).unwrap();
        assert!(!pv.nose);
        assert_eq!(pv.lam.len(), 4);
        let want = "No nose in 3 steps. The curve ends there.";
        assert_eq!(pv.stop.as_deref(), Some(want));
    }

    #[test]
    fn a_singular_point_names_the_growth() {
        assert_eq!(
            singular(0.5),
            "PV curve: the equations are singular after a load growth of 50.0 percent"
        );
    }

    #[test]
    fn the_nose_takes_one_rollback_on_case9() {
        let e = pv_with(&case9(), &limits(STEP, MAX_STEPS, 0)).unwrap_err();
        assert_eq!(e, "PV curve: could not locate the nose");
        let pv = pv_with(&case9(), &limits(STEP, MAX_STEPS, 1)).unwrap();
        assert!(pv.nose);
        assert_eq!(pv.lam.len(), 39);
    }
}
