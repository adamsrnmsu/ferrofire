//! AC optimal power flow: polar voltages and power balance, on MIPS. A port of the MATPOWER 8.1 legacy core
//! (`opf_setup`, `nlpopf_solver`, `opf_power_balance_fcn`/`_hess`, `opf_branch_flow_fcn`/`_hess`, `opf_gen_cost_fcn`,
//! `makeAvl`, the commit of `opf.rs`), BSD 3-clause, notice in NOTICE. `dSbr_dV`, `d2Sbr_dV2`, `dAbr_dV`, `d2Abr_dV2`
//! and `d2Sbus_dV2` are written here as one closed form for a single port (`port`).
//! Not covered: piecewise costs, PQ capability curves (both refused), and flow limits on current or P. A generator
//! with any `PC1` or `PC2` counts as a curve, also where MATPOWER (`hasPQcap`) would find it not binding and drop it.
use super::super::mips::{mips, Nlp, Opts, Rows};
use super::super::pf::{branch_y, jacobian, make_ybus, mismatch, Ybus};
use super::*;
use num_complex::Complex64 as C;

/// MIPS `cost_mult` of an AC OPF (`mpopt2nlpopt.m`): the cost the solver sees is the cost times this.
const COST_MULT: f64 = 1e-4;
/// `PC1`, `PC2` of a generator row: they differ on a unit with a PQ capability curve.
const PC1: usize = 10;
const PC2: usize = 11;

/// The port `S = Va conj(yaa Va + yab Vb)` with its first and second derivatives by (angle a, angle b, |Va|, |Vb|).
struct Port {
    s: C,
    d: [C; 4],
    h: [[C; 4]; 4],
}

fn port(yaa: C, yab: C, va: C, vb: C) -> Port {
    let (a, b) = (va.norm(), vb.norm());
    let t = yab.conj() * va * vb.conj();
    let y = yaa.conj();
    let (jt, o) = (C::i() * t, C::new(0.0, 0.0));
    let (ta, tb, tab) = (jt / a, jt / b, t / (a * b));
    Port {
        s: y * a * a + t,
        d: [jt, -jt, y * 2.0 * a + t / a, t / b],
        h: [
            [-t, t, ta, tb],
            [t, -t, -ta, -tb],
            [ta, -ta, y * 2.0, tab],
            [tb, -tb, tab, o],
        ],
    }
}

/// The problem in `x = [Va, Vm, Pg, Qg]` (radians and p.u.).
struct Ac<'a> {
    n: &'a Net,
    y: Vec<[C; 4]>,
    ybus: Ybus,
    /// The branches with a flow limit.
    il: Vec<usize>,
    /// `[c2, c1, c0]` of P, then of Q, per generator, in MW and MVAr.
    cost: Vec<[f64; 3]>,
}

impl Ac<'_> {
    fn nx(&self) -> usize {
        2 * (self.n.bus.len() + self.n.gen.len())
    }

    fn volts(&self, x: &[f64]) -> Vec<C> {
        let nb = self.n.bus.len();
        (0..nb)
            .map(|i| C::from_polar(1.0, x[i]) * x[nb + i])
            .collect()
    }

    /// Both ends of every limited branch, all from ends first: the port and its columns of `x`.
    fn ports(&self, v: &[C]) -> Vec<(Port, [usize; 4])> {
        let nb = self.n.bus.len();
        let end = |k: usize, to: bool| {
            let (y, f, t) = (&self.y[k], self.n.fb[k], self.n.tb[k]);
            let (yaa, yab, a, b) = if to {
                (y[3], y[2], t, f)
            } else {
                (y[0], y[1], f, t)
            };
            (port(yaa, yab, v[a], v[b]), [a, b, nb + a, nb + b])
        };
        let from = self.il.iter().map(|&k| end(k, false));
        from.chain(self.il.iter().map(|&k| end(k, true))).collect()
    }

    /// `opf_gen_cost_fcn` over P and Q: the cost and its gradient.
    fn cost(&self, x: &[f64]) -> (f64, Vec<f64>) {
        let (base, off) = (self.n.base, 2 * self.n.bus.len());
        let (mut f, mut df) = (0.0, vec![0.0; self.nx()]);
        for (k, [c2, c1, c0]) in self.cost.iter().enumerate() {
            let p = x[off + k] * base;
            f += c2 * p * p + c1 * p + c0;
            df[off + k] = (2.0 * c2 * p + c1) * base;
        }
        (f, df)
    }

    /// `opf_power_balance_fcn` and its gradient rows: P then Q of every bus.
    fn balance(&self, x: &[f64], v: &[C]) -> (Vec<f64>, Rows) {
        let (n, nb, ng) = (self.n, self.n.bus.len(), self.n.gen.len());
        let mut sbus: Vec<C> = (n.bus.iter())
            .map(|b| -C::new(b[PD], b[QD]) / n.base)
            .collect();
        for (k, &b) in n.gbus.iter().enumerate() {
            sbus[b] += C::new(x[2 * nb + k], x[2 * nb + ng + k]);
        }
        let all: Vec<usize> = (0..nb).collect();
        let g = mismatch(&self.ybus, &sbus, v, &[], &all);
        // every bus as PQ: the Newton Jacobian is then all of dSbus_dVa and dSbus_dVm
        let j = jacobian(&self.ybus, v, &[], &all);
        let mut dg: Rows = vec![vec![]; 2 * nb];
        for c in 0..2 * nb {
            for e in j.ptr[c]..j.ptr[c + 1] {
                dg[j.idx[e]].push((c, j.val[e]));
            }
        }
        for (k, &b) in n.gbus.iter().enumerate() {
            dg[b].push((2 * nb + k, -1.0));
            dg[nb + b].push((2 * nb + ng + k, -1.0));
        }
        (g, dg)
    }

    /// `opf_branch_flow_fcn` for apparent power: `|S|^2 - rate^2` at both ends, and its gradient rows.
    fn flows(&self, v: &[C]) -> (Vec<f64>, Rows) {
        let rates = self.il.iter().chain(&self.il);
        (self.ports(v).into_iter().zip(rates))
            .map(|((p, col), &k)| {
                let max = self.n.br[k][RATE_A] / self.n.base;
                let row = (0..4)
                    .map(|i| (col[i], 2.0 * (p.s.conj() * p.d[i]).re))
                    .collect();
                (p.s.norm_sqr() - max * max, row)
            })
            .unzip()
    }

    /// The cost part of the Hessian plus `opf_power_balance_hess` (`lam`) plus `opf_branch_flow_hess` (`mu`).
    fn hess(&self, x: &[f64], lam: &[f64], mu: &[f64]) -> Vec<f64> {
        let (nx, nb, base) = (self.nx(), self.n.bus.len(), self.n.base);
        let v = self.volts(x);
        let mut h = vec![0.0; nx * nx];
        for (k, c) in self.cost.iter().enumerate() {
            h[(2 * nb + k) * (nx + 1)] = 2.0 * c[0] * base * base * COST_MULT;
        }
        for (i, j, y) in self.ybus.entries() {
            let w = C::new(lam[i], -lam[nb + i]);
            if i == j {
                h[(nb + i) * (nx + 1)] += (w * y.conj() * 2.0).re;
                continue;
            }
            let p = port(C::new(0.0, 0.0), y, v[i], v[j]);
            let col = [i, j, nb + i, nb + j];
            add4(&mut h, nx, col, |a, b| (w * p.h[a][b]).re);
        }
        for ((p, col), m) in self.ports(&v).into_iter().zip(mu) {
            add4(&mut h, nx, col, |a, b| {
                2.0 * m * (p.s.conj() * p.h[a][b] + p.d[a] * p.d[b].conj()).re
            });
        }
        h
    }
}

/// Add the 4 x 4 block `f` at the rows and columns `col` of the row-major `h`.
fn add4(h: &mut [f64], n: usize, col: [usize; 4], f: impl Fn(usize, usize) -> f64) {
    for a in 0..4 {
        for b in 0..4 {
            h[col[a] * n + col[b]] += f(a, b);
        }
    }
}

/// `nlpopf_solver` start (`opf.start` 0): the middle of the bounds, 1 inside a bound that has no partner.
fn start(lo: f64, hi: f64) -> f64 {
    if lo == -INF && hi < INF {
        return hi - 1.0;
    }
    if lo > -INF && hi == INF {
        return lo + 1.0;
    }
    if lo == -INF {
        return 0.0; // no upper bound either: the middle of -1e10 and 1e10
    }
    (lo + hi) / 2.0
}

/// The variable bounds and start of `[Va, Vm, Pg, Qg]`.
fn ac_bounds(n: &Net, lin: &mut Lin) {
    angle_bounds(n, lin);
    for b in &n.bus {
        lin.xmin.push(b[VMIN]);
        lin.xmax.push(b[VMAX]);
        lin.x0.push((b[VMAX].min(1.5) + b[VMIN].max(0.5)) / 2.0);
    }
    pg_bounds(n, lin);
    for g in &n.gen {
        let (lo, hi) = (g[QMIN] / n.base, g[QMAX] / n.base);
        lin.xmin.push(lo);
        lin.xmax.push(hi);
        lin.x0.push(start(lo, hi));
    }
}

/// `makeAvl`: the constant power factor row of each dispatchable load (PMIN < 0, PMAX 0) with a Q limit.
fn load_rows(n: &Net, gen_dev: &[String], lin: &mut Lin) -> Result<(), String> {
    let (nb, ng) = (n.bus.len(), n.gen.len());
    for (k, g) in n.gen.iter().enumerate() {
        let (pmin, qmin, qmax) = (g[PMIN] / n.base, g[QMIN] / n.base, g[QMAX] / n.base);
        if !(pmin < 0.0 && g[PMAX] == 0.0) || (qmin == 0.0 && qmax == 0.0) {
            continue;
        }
        let who = &gen_dev[n.gen_ext[k]];
        if qmin != 0.0 && qmax != 0.0 {
            return Err(format!(
                "OPF needs QMIN or QMAX equal to 0 for a dispatchable load. {who} has neither."
            ));
        }
        let qlim = qmin + qmax;
        if (g[QG] / n.base - g[PG] / n.base * qlim / pmin).abs() > 1e-6 {
            return Err(format!(
                "OPF needs PG and QG of a dispatchable load at its power factor. {who} is not."
            ));
        }
        let theta = qlim.atan2(pmin);
        lin.a.push(vec![
            (2 * nb + k, theta.sin()),
            (2 * nb + ng + k, -theta.cos()),
        ]);
        lin.l.push(0.0);
        lin.u.push(0.0);
    }
    Ok(())
}

/// The P cost of each generator, then the Q cost: the second half of a gencost with two rows per generator, else 0.
fn pq_costs(case: &Case, n: &Net, gen_dev: &[String]) -> Result<Vec<[f64; 3]>, String> {
    let mut out = costs(case, n, gen_dev)?;
    if let Some(&r) = (n.gen_ext.iter()).find(|&&r| {
        let g = &case.gen[r];
        g[PC1] != 0.0 || g[PC2] != 0.0
    }) {
        return Err(format!(
            "OPF does not cover PQ capability curves. {} has one.",
            gen_dev[r]
        ));
    }
    let ng = case.gen.len();
    if case.gencost.len() == 2 * ng {
        for &r in &n.gen_ext {
            out.push(cost(&case.gencost[ng + r], &gen_dev[r])?);
        }
    }
    Ok(out)
}

/// MIPS on the problem, with `cost_mult`: the multipliers and `f` of the result are of the real cost.
fn solve(ac: &Ac, lin: Lin) -> Solution {
    let f = |x: &[f64]| {
        let (f, df) = ac.cost(x);
        (f * COST_MULT, df.iter().map(|d| d * COST_MULT).collect())
    };
    let gh = |x: &[f64]| {
        let v = ac.volts(x);
        let ((g, dg), (h, dh)) = (ac.balance(x, &v), ac.flows(&v));
        (h, g, dh, dg)
    };
    let hess = |x: &[f64], lam: &[f64], mu: &[f64]| ac.hess(x, lam, mu);
    let o = Opts {
        feastol: VIOLATION,
        ..Default::default()
    };
    let p = Nlp {
        f: &f,
        hess: &hess,
        gh: Some(&gh),
        lin,
    };
    let mut s = mips(&p, &o);
    let l = &mut s.lambda;
    for v in [
        &mut l.mu_l,
        &mut l.mu_u,
        &mut l.lower,
        &mut l.upper,
        &mut l.eqnonlin,
        &mut l.ineqnonlin,
    ] {
        v.iter_mut().for_each(|m| *m /= COST_MULT);
    }
    s.f /= COST_MULT;
    s
}

impl Out<'_> {
    fn ac_buses(&mut self) -> Vec<OpfBus> {
        let (n, nb) = (self.n, self.n.bus.len());
        let mut out = vec![];
        for (i, &r) in n.bus_ext.iter().enumerate() {
            let (x, l) = (&self.s.x, &self.s.lambda);
            let ac = AcBus {
                vm_pu: x[nb + i],
                vmin_pu: n.bus[i][VMIN],
                vmax_pu: n.bus[i][VMAX],
                lmp_q: l.eqnonlin[nb + i] / n.base,
                mu_vmin: l.lower[nb + i],
                mu_vmax: l.upper[nb + i],
            };
            let name = bus_name(self.case, r);
            let (va_deg, lmp) = (x[i] * 180.0 / PI, l.eqnonlin[i] / n.base);
            self.bind(&name, Limit::Vmin, ac.mu_vmin);
            self.bind(&name, Limit::Vmax, ac.mu_vmax);
            out.push(OpfBus {
                name,
                va_deg,
                lmp,
                ac: Some(ac),
            });
        }
        out
    }

    fn ac_gens(&mut self, gen_dev: &[String]) -> Vec<OpfGen> {
        let (n, qg) = (self.n, self.pg + self.n.gen.len());
        let mut out = vec![];
        for (k, mut g) in self.gens(gen_dev) {
            let l = &self.s.lambda;
            let ac = AcGen {
                qg_mvar: self.s.x[qg + k] * n.base,
                qmin_mvar: n.gen[k][QMIN],
                qmax_mvar: n.gen[k][QMAX],
                mu_qmin: l.lower[qg + k] / n.base,
                mu_qmax: l.upper[qg + k] / n.base,
            };
            self.bind(&g.name, Limit::Qmin, ac.mu_qmin);
            self.bind(&g.name, Limit::Qmax, ac.mu_qmax);
            g.ac = Some(ac);
            out.push(g);
        }
        out
    }

    /// The flows of every branch. `ang` is the first angle row of `a`, `iang` the branches with one.
    fn ac_branches(
        &mut self,
        ac: &Ac,
        iang: &[usize],
        ang: usize,
        branch_dev: &[String],
    ) -> Vec<OpfBranch> {
        let n = self.n;
        let v = ac.volts(&self.s.x);
        let mut out = vec![];
        for (k, y) in ac.y.iter().enumerate() {
            let (vf, vt) = (v[n.fb[k]], v[n.tb[k]]);
            let sf = port(y[0], y[1], vf, vt).s * n.base;
            let st = port(y[3], y[2], vt, vf).s * n.base;
            let flow = ac.il.iter().position(|&j| j == k);
            // the multiplier of |S|^2 <= rate^2 (p.u.) as one of |S| <= rate, per MVA
            let mu = |end: usize| {
                flow.map_or(0.0, |i| {
                    let m = self.s.lambda.ineqnonlin[end * ac.il.len() + i];
                    2.0 * m * n.br[k][RATE_A] / n.base / n.base
                })
            };
            let b = OpfBranch {
                name: branch_dev[n.br_ext[k]].clone(),
                pf_mw: sf.re,
                rate_a_mw: flow.map(|_| n.br[k][RATE_A]),
                mu_sf: mu(0),
                mu_st: mu(1),
                mu_angmin: 0.0,
                mu_angmax: 0.0,
                ac: Some(AcBranch {
                    qf_mvar: sf.im,
                    pt_mw: st.re,
                    qt_mvar: st.im,
                }),
            };
            let row = iang.iter().position(|&j| j == k).map(|i| ang + i);
            out.push(self.branch(b, row));
        }
        out
    }
}

/// The AC OPF of the island of `case`. Generator and branch names come from `gen_dev` and `branch_dev` by case row.
pub fn ac_opf(case: &Case, gen_dev: &[String], branch_dev: &[String]) -> Result<OpfResult, String> {
    let (n, unreached) = island(case, "OPF")?;
    let cost = pq_costs(case, &n, gen_dev)?;
    let y = branch_y(&n);
    let ac = Ac {
        ybus: make_ybus(&n, &y),
        y,
        il: limited(&n),
        cost,
        n: &n,
    };
    let mut lin = Lin {
        a: vec![],
        l: vec![],
        u: vec![],
        xmin: vec![],
        xmax: vec![],
        x0: vec![],
    };
    load_rows(&n, gen_dev, &mut lin)?;
    let ang = lin.a.len();
    let iang = angle_rows(&n, &mut lin);
    ac_bounds(&n, &mut lin);
    kkt_guard(n.bus.len(), kkt_side(&lin) + 2 * n.bus.len())?;
    let s = solve(&ac, lin);
    converged(
        &s,
        "Make sure that the generators can meet the load inside the generator, voltage and branch limits.",
    )?;
    let mut out = Out {
        case,
        n: &n,
        s: &s,
        pg: 2 * n.bus.len(),
        binding: vec![],
    };
    let buses = out.ac_buses();
    let gens = out.ac_gens(gen_dev);
    let branches = out.ac_branches(&ac, &iang, ang, branch_dev);
    Ok(out.result(s.f, buses, gens, branches, unreached))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// case9 with a tap, a phase shifter, a shunt, one branch with no limit and a cost for Qg.
    fn case() -> Case {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/golden/committed/case9.py"
        );
        let mut case = load_file(std::path::Path::new(path)).unwrap();
        (case.branch[1][TAP], case.branch[2][SHIFT]) = (0.95, 5.0);
        (case.bus[4][GS], case.bus[4][BS]) = (10.0, 20.0);
        case.branch[0][RATE_A] = 0.0;
        let q = vec![2.0, 0.0, 0.0, 3.0, 0.02, 0.5, 2.0];
        case.gencost.extend(vec![q; 3]);
        case
    }

    /// A linear congruential generator: numbers in [-1, 1) from a fixed seed.
    fn random(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (*seed >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }

    fn dense(rows: &Rows, nx: usize) -> Vec<Vec<f64>> {
        let row = |r: &Vec<(usize, f64)>| {
            let mut out = vec![0.0; nx];
            r.iter().for_each(|&(j, v)| out[j] += v);
            out
        };
        rows.iter().map(row).collect()
    }

    /// f, g, h and the gradient of the Lagrangian the solver sees.
    fn at(ac: &Ac, x: &[f64], lam: &[f64], mu: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let v = ac.volts(x);
        let ((f, df), (g, dg), (h, dh)) = (ac.cost(x), ac.balance(x, &v), ac.flows(&v));
        let mut lx: Vec<f64> = df.iter().map(|d| d * COST_MULT).collect();
        for (rows, w) in [(&dg, lam), (&dh, mu)] {
            for (r, w) in rows.iter().zip(w) {
                r.iter().for_each(|&(j, a)| lx[j] += a * w);
            }
        }
        ([vec![f], g, h].concat(), lx)
    }

    /// Central differences at a random point: the Jacobian of f, g and h, and the Hessian of the Lagrangian.
    #[test]
    fn derivatives_equal_finite_differences() {
        let case = case();
        let (n, _) = island(&case, "OPF").unwrap();
        let devs = vec![String::new(); 3];
        let y = branch_y(&n);
        let ac = Ac {
            ybus: make_ybus(&n, &y),
            y,
            il: limited(&n),
            cost: pq_costs(&case, &n, &devs).unwrap(),
            n: &n,
        };
        let (nb, nx) = (n.bus.len(), ac.nx());
        let seed = &mut 7u64;
        let mut x: Vec<f64> = (0..nx).map(|_| 0.3 * random(seed)).collect();
        x[nb..2 * nb].iter_mut().for_each(|v| *v += 1.0);
        let lam: Vec<f64> = (0..2 * nb).map(|_| 5.0 * random(seed)).collect();
        let mu: Vec<f64> = (0..2 * ac.il.len()).map(|_| 5.0 * random(seed)).collect();
        let v = ac.volts(&x);
        let ((_, df), (_, dg), (_, dh)) = (ac.cost(&x), ac.balance(&x, &v), ac.flows(&v));
        let jac = [vec![df], dense(&dg, nx), dense(&dh, nx)].concat();
        let hess = ac.hess(&x, &lam, &mu);
        let step = 1e-6;
        for j in 0..nx {
            let (mut up, mut dn) = (x.clone(), x.clone());
            up[j] += step;
            dn[j] -= step;
            let ((vu, lu), (vd, ld)) = (at(&ac, &up, &lam, &mu), at(&ac, &dn, &lam, &mu));
            let close = |got: f64, u: f64, d: f64| {
                let want = (u - d) / (2.0 * step);
                (got - want).abs() <= 1e-6 * want.abs().max(1.0)
            };
            for (i, row) in jac.iter().enumerate() {
                assert!(close(row[j], vu[i], vd[i]), "row {i} by {j}: {}", row[j]);
            }
            for i in 0..nx {
                let got = hess[i * nx + j];
                assert!(close(got, lu[i], ld[i]), "hessian {i} {j}: {got}");
            }
        }
    }

    /// 8192 rows are 512 MiB, the limit. Every fixed variable and every linear equality is one more row.
    #[test]
    fn the_newton_matrix_has_a_size_limit() {
        let mut lin = Lin {
            a: vec![vec![(0, 1.0)]],
            l: vec![0.0],
            u: vec![1.0],
            xmin: vec![0.0; 4192],
            xmax: vec![1.0; 4192],
            x0: vec![0.5; 4192],
        };
        assert!(kkt_guard(2000, kkt_side(&lin) + 4000).is_ok());
        let e = "OPF of 2000 buses needs about 0.5 GB in the dense solver (limit 0.5 GB)";
        assert_eq!(kkt_guard(2000, kkt_side(&lin) + 4001).unwrap_err(), e);
        lin.u[0] = 0.0;
        assert_eq!(kkt_guard(2000, kkt_side(&lin) + 4000).unwrap_err(), e);
        lin.u[0] = 1.0;
        lin.xmax[7] = 0.0;
        assert_eq!(kkt_guard(2000, kkt_side(&lin) + 4000).unwrap_err(), e);
    }

    /// `nlpopf_solver`: the middle of the bounds, 1 inside a lone bound. Only an infinite bound counts as 1e10.
    #[test]
    fn the_start_is_the_middle_or_one_inside_a_lone_bound() {
        assert_eq!(start(1.0, 4.0), 2.5);
        assert_eq!(start(-INF, 4.0), 3.0);
        assert_eq!(start(4.0, INF), 5.0);
        assert_eq!(start(-INF, INF), 0.0);
        assert_eq!(start(-4e10, 2.0), -(4e10 - 2.0) / 2.0);
        assert_eq!(start(2.0, 4e10), (4e10 + 2.0) / 2.0);
    }

    /// The start of `[Va, Vm, Pg, Qg]`: the first REF angle, Vm in the middle of its limits clipped to [0.5, 1.5].
    #[test]
    fn the_start_clips_the_voltage_limits() {
        let mut case = case();
        case.bus[0][VA] = 90.0;
        (case.bus[1][VMIN], case.bus[1][VMAX]) = (0.0, 4.0);
        let (n, _) = island(&case, "OPF").unwrap();
        let mut lin = Lin {
            a: vec![],
            l: vec![],
            u: vec![],
            xmin: vec![],
            xmax: vec![],
            x0: vec![],
        };
        ac_bounds(&n, &mut lin);
        assert_eq!(lin.x0[1], PI / 2.0);
        assert_eq!((lin.x0[10], lin.xmin[10], lin.xmax[10]), (1.0, 0.0, 4.0));
        assert_eq!((lin.x0[18 + 1], lin.x0[21 + 1]), (1.55, 0.0));
        assert_eq!((lin.xmin[21], lin.xmax[21]), (-3.0, 3.0));
    }
}
