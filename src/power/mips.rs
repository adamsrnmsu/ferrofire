//! MATPOWER Interior Point Solver (MIPS), ported from MATPOWER 8.1 (`mips/lib/mips.m`, `mips/lib/qps_mips.m`,
//! https://github.com/MATPOWER/matpower, commit 1a828c7af590714499284e36ee9c81273388c594), BSD 3-clause, notice in NOTICE.
//! A primal-dual interior point method for min f(x) subject to g(x) = 0, h(x) <= 0, l <= A x <= u and xmin <= x <= xmax.
//! Not ported: step control, `cost_mult`, the history, `verbose` and PARDISO. The Newton step is a dense LU, as `pf.rs`.
use super::lu::lu_solve_exact;
use super::pf::norm_inf;

pub const GRADTOL: f64 = 1e-6;
pub const COSTTOL: f64 = 1e-6;
pub const MAX_IT: usize = 150;
const XI: f64 = 0.99995;
const SIGMA: f64 = 0.1;
const Z0: f64 = 1.0;
const ALPHA_MIN: f64 = 1e-8;
const MU_THRESHOLD: f64 = 1e-5;
const MAX_STEPSIZE: f64 = 1e10;
/// A bound at or past this size is no bound.
const BIG: f64 = 1e10;
pub(super) const EPS: f64 = f64::EPSILON;

/// One sparse row `(column, value)` for each constraint.
pub type Rows = Vec<Vec<(usize, f64)>>;

/// The tolerances a caller can change (MATPOWER defaults).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opts {
    pub feastol: f64,
    pub comptol: f64,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            feastol: 1e-6,
            comptol: 1e-6,
        }
    }
}

/// `l <= a x <= u`, `xmin <= x <= xmax` (infinite bounds as `f64::INFINITY`) and the start point `x0`.
pub struct Lin {
    pub a: Rows,
    pub l: Vec<f64>,
    pub u: Vec<f64>,
    pub xmin: Vec<f64>,
    pub xmax: Vec<f64>,
    pub x0: Vec<f64>,
}

/// `(h, g, dh, dg)` at x: `h(x) <= 0`, `g(x) = 0` and their gradient rows.
pub type Gh<'a> = &'a dyn Fn(&[f64]) -> (Vec<f64>, Vec<f64>, Rows, Rows);
/// The cost and its gradient at x.
pub type Cost<'a> = &'a dyn Fn(&[f64]) -> (f64, Vec<f64>);
/// `hess(x, lam_nln, mu_nln)`: the dense row-major Hessian of the Lagrangian.
pub type Hess<'a> = &'a dyn Fn(&[f64], &[f64], &[f64]) -> Vec<f64>;

/// The problem: cost, Hessian of the Lagrangian, nonlinear constraints (if any) and the linear part.
pub struct Nlp<'a> {
    pub f: Cost<'a>,
    pub hess: Hess<'a>,
    pub gh: Option<Gh<'a>>,
    pub lin: Lin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Converged,
    MaxIterations,
    NumericallyFailed,
}

/// Multipliers: `mu_l`, `mu_u` of the rows of `a`, `lower`, `upper` of the bounds on x, and of the nonlinear constraints.
#[derive(Clone, Debug, PartialEq)]
pub struct Lambda {
    pub mu_l: Vec<f64>,
    pub mu_u: Vec<f64>,
    pub lower: Vec<f64>,
    pub upper: Vec<f64>,
    pub eqnonlin: Vec<f64>,
    pub ineqnonlin: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct Solution {
    pub x: Vec<f64>,
    pub f: f64,
    pub exit: Exit,
    pub iterations: usize,
    pub lambda: Lambda,
}

/// A variable or linear row with these bounds is an equality row of the KKT matrix.
fn is_equality(l: f64, u: f64) -> bool {
    (u - l).abs() <= EPS
}

/// The side of the dense KKT matrix of a problem with no nonlinear equalities (each is one more row).
pub(super) fn kkt_side(lin: &Lin) -> usize {
    let lower = lin.xmin.iter().chain(&lin.l);
    let fixed = lower.zip(lin.xmax.iter().chain(&lin.u));
    lin.x0.len() + fixed.filter(|(&l, &u)| is_equality(l, u)).count()
}

/// The rows of `AA = [I; a]` by bound class (`mips.m`, "set up problem"): `n` rows, equality rows `ae x = be` and
/// inequality rows `ai x <= bi` in the order `[ilt; -igt; ibx; -ibx]`.
struct Sets {
    nx: usize,
    n: usize,
    ieq: Vec<usize>,
    igt: Vec<usize>,
    ilt: Vec<usize>,
    ibx: Vec<usize>,
    ae: Rows,
    be: Vec<f64>,
    ai: Rows,
    bi: Vec<f64>,
}

fn classify(lin: &Lin) -> Sets {
    let nx = lin.x0.len();
    // no finite l and no finite u: no linear rows
    let keep =
        lin.l.iter().any(|&v| v != -f64::INFINITY) || lin.u.iter().any(|&v| v != f64::INFINITY);
    let na = if keep { lin.a.len() } else { 0 };
    let ll: Vec<f64> = lin.xmin.iter().chain(&lin.l[..na]).copied().collect();
    let uu: Vec<f64> = lin.xmax.iter().chain(&lin.u[..na]).copied().collect();
    let row = |k: usize, s: f64| -> Vec<(usize, f64)> {
        match k.checked_sub(nx) {
            None => vec![(k, s)],
            Some(r) => lin.a[r].iter().map(|&(j, v)| (j, s * v)).collect(),
        }
    };
    let pick = |t: fn(f64, f64) -> bool| -> Vec<usize> {
        (0..nx + na).filter(|&k| t(ll[k], uu[k])).collect()
    };
    let ieq = pick(is_equality);
    let igt = pick(|l, u| u >= BIG && l > -BIG);
    let ilt = pick(|l, u| l <= -BIG && u < BIG);
    let ibx = pick(|l, u| (u - l).abs() > EPS && u < BIG && l > -BIG);
    let signed = [
        (&ilt, &uu, 1.0),
        (&igt, &ll, -1.0),
        (&ibx, &uu, 1.0),
        (&ibx, &ll, -1.0),
    ];
    let ai = signed
        .iter()
        .flat_map(|&(k, _, s)| k.iter().map(move |&k| row(k, s)))
        .collect();
    let bi = signed
        .iter()
        .flat_map(|&(k, b, s)| k.iter().map(move |&k| s * b[k]))
        .collect();
    Sets {
        nx,
        n: nx + na,
        ae: ieq.iter().map(|&k| row(k, 1.0)).collect(),
        be: ieq.iter().map(|&k| uu[k]).collect(),
        ai,
        bi,
        ieq,
        igt,
        ilt,
        ibx,
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn mul(rows: &Rows, x: &[f64]) -> Vec<f64> {
    rows.iter()
        .map(|r| r.iter().map(|&(j, v)| v * x[j]).sum())
        .collect()
}
/// `v += sum_i w_i rows_i`.
fn add_rows(v: &mut [f64], rows: &Rows, w: &[f64]) {
    for (r, wi) in rows.iter().zip(w) {
        for &(j, a) in r {
            v[j] += a * wi;
        }
    }
}
fn axpy(v: &mut [f64], a: f64, d: &[f64]) {
    v.iter_mut().zip(d).for_each(|(v, d)| *v += a * d);
}

/// Cost, constraints and their gradient rows at x (`mips.m`, "evaluate cost f(x0) and constraints g(x0), h(x0)").
struct Point {
    f: f64,
    df: Vec<f64>,
    h: Vec<f64>,
    g: Vec<f64>,
    dh: Rows,
    dg: Rows,
}

fn eval(p: &Nlp, s: &Sets, x: &[f64]) -> Point {
    let (f, df) = (p.f)(x);
    let (mut h, mut g, mut dh, mut dg) = p.gh.map(|gh| gh(x)).unwrap_or_default();
    h.extend(mul(&s.ai, x).iter().zip(&s.bi).map(|(a, b)| a - b));
    g.extend(mul(&s.ae, x).iter().zip(&s.be).map(|(a, b)| a - b));
    dh.extend(s.ai.iter().cloned());
    dg.extend(s.ae.iter().cloned());
    Point {
        f,
        df,
        h,
        g,
        dh,
        dg,
    }
}

/// The iterate: primal x and slacks z, multipliers lam (equalities) and mu (inequalities), the barrier `gamma`, the cost
/// of the last iterate `f0`, the point at x and the gradient of the Lagrangian `lx`. `ne`, `ni`: nonlinear rows first.
struct State {
    x: Vec<f64>,
    z: Vec<f64>,
    lam: Vec<f64>,
    mu: Vec<f64>,
    gamma: f64,
    f0: f64,
    pt: Point,
    lx: Vec<f64>,
    ne: usize,
    ni: usize,
}

/// `df + dg' lam + dh' mu`.
fn grad(pt: &Point, lam: &[f64], mu: &[f64]) -> Vec<f64> {
    let mut lx = pt.df.clone();
    add_rows(&mut lx, &pt.dg, lam);
    add_rows(&mut lx, &pt.dh, mu);
    lx
}

/// The convergence test of `mips.m` on (feascond, gradcond, compcond, costcond).
fn converged(c: &[f64; 4], o: &Opts) -> bool {
    c[0] < o.feastol && c[1] < GRADTOL && c[2] < o.comptol && c[3] < COSTTOL
}

/// The failure test of `mips.m` after a step that did not converge: a NaN in x, a step length below `ALPHA_MIN`, or the
/// barrier `gamma` outside [EPS, 1 / EPS] (here also a NaN `gamma`, which `mips.m` lets run to `MAX_IT`).
fn failed(x: &[f64], ap: f64, ad: f64, gamma: f64) -> bool {
    x.iter().any(|v| v.is_nan()) || ap.min(ad) < ALPHA_MIN || !(EPS..=1.0 / EPS).contains(&gamma)
}

/// `min(XI min(v_k / -dv_k over dv_k < 0), 1)`: the step length that keeps v positive (`alphap`, `alphad` of `mips.m`).
fn step_len(v: &[f64], dv: &[f64]) -> f64 {
    v.iter()
        .zip(dv)
        .filter(|(_, d)| **d < 0.0)
        .fold(1.0, |m: f64, (v, d)| m.min(XI * (v / -d)))
}

impl State {
    /// `mips.m`, "initialize gamma, lam, mu, z, e": z = max(-h, 1), mu = 1, lam = 0, gamma = 1.
    fn start(p: &Nlp, s: &Sets) -> State {
        let x = p.lin.x0.clone();
        let pt = eval(p, s, &x);
        let z: Vec<f64> = pt.h.iter().map(|h| (-h).max(Z0)).collect();
        let mu = vec![Z0; z.len()];
        let lam = vec![0.0; pt.g.len()];
        State {
            lx: grad(&pt, &lam, &mu),
            ne: pt.g.len() - s.ae.len(),
            ni: pt.h.len() - s.ai.len(),
            x,
            z,
            lam,
            mu,
            gamma: 1.0,
            f0: pt.f,
            pt,
        }
    }

    /// feascond, gradcond, compcond, costcond (`mips.m`).
    fn conditions(&self) -> [f64; 4] {
        let (pt, x, z) = (&self.pt, &self.x, &self.z);
        let feas = pt.h.iter().fold(norm_inf(&pt.g), |m, &v| m.max(v));
        [
            feas / (1.0 + norm_inf(x).max(norm_inf(z))),
            norm_inf(&self.lx) / (1.0 + norm_inf(&self.lam).max(norm_inf(&self.mu))),
            dot(z, &self.mu) / (1.0 + norm_inf(x)),
            (pt.f - self.f0).abs() / (1.0 + self.f0.abs()),
        ]
    }

    /// The KKT system `[M dg'; dg 0] [dx; dlam] = [-N; -g]`, `M = Lxx + sum_i (mu_i / z_i) a_i a_i'`,
    /// `N = Lx + sum_i a_i (mu_i h_i + gamma) / z_i` (`mips.m`, "compute update step"), dense row-major.
    fn kkt(&self, lxx: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let (nx, pt) = (self.x.len(), &self.pt);
        let n = nx + pt.g.len();
        let mut a = vec![0.0; n * n];
        let mut b = vec![0.0; n];
        for j in 0..nx {
            a[j * n..j * n + nx].copy_from_slice(&lxx[j * nx..(j + 1) * nx]);
            b[j] = -self.lx[j];
        }
        for (i, r) in pt.dh.iter().enumerate() {
            let zinv = 1.0 / self.z[i];
            let (w, v) = (
                zinv * self.mu[i],
                zinv * (self.mu[i] * pt.h[i] + self.gamma),
            );
            for &(j, aj) in r {
                b[j] -= aj * v;
                r.iter().for_each(|&(k, ak)| a[j * n + k] += aj * w * ak);
            }
        }
        for (e, r) in pt.dg.iter().enumerate() {
            for &(j, v) in r {
                a[j * n + nx + e] += v;
                a[(nx + e) * n + j] += v;
            }
            b[nx + e] = -pt.g[e];
        }
        (a, b)
    }

    /// `(dx, dlam)`, or `None` on an LU failure, a NaN or a step above `MAX_STEPSIZE` (`mips.m`, "Numerically Failed").
    fn newton_step(&self, lxx: &[f64]) -> Option<(Vec<f64>, Vec<f64>)> {
        let (a, b) = self.kkt(lxx);
        let mut d = lu_solve_exact(&a, b.len(), b).ok()?;
        let norm = dot(&d, &d).sqrt();
        if norm.is_nan() || norm > MAX_STEPSIZE {
            return None;
        }
        let dlam = d.split_off(self.x.len());
        Some((d, dlam))
    }

    /// One pass of the main loop of `mips.m` with step control off: Newton step, step lengths, update, then the stop
    /// tests. `MaxIterations` here means "go on".
    fn step(&mut self, p: &Nlp, s: &Sets, o: &Opts) -> Exit {
        let lxx = (p.hess)(&self.x, &self.lam[..self.ne], &self.mu[..self.ni]);
        let Some((dx, dlam)) = self.newton_step(&lxx) else {
            return Exit::NumericallyFailed;
        };
        let dhdx = mul(&self.pt.dh, &dx);
        let (z, mu, h, gamma) = (&self.z, &self.mu, &self.pt.h, self.gamma);
        let dz: Vec<f64> = (0..z.len()).map(|i| -h[i] - z[i] - dhdx[i]).collect();
        let dmu: Vec<f64> = (0..z.len())
            .map(|i| -mu[i] + (1.0 / z[i]) * (gamma - mu[i] * dz[i]))
            .collect();
        let (ap, ad) = (step_len(z, &dz), step_len(mu, &dmu));
        axpy(&mut self.x, ap, &dx);
        axpy(&mut self.z, ap, &dz);
        axpy(&mut self.lam, ad, &dlam);
        axpy(&mut self.mu, ad, &dmu);
        if !self.z.is_empty() {
            self.gamma = SIGMA * dot(&self.z, &self.mu) / self.z.len() as f64;
        }
        self.pt = eval(p, s, &self.x);
        self.lx = grad(&self.pt, &self.lam, &self.mu);
        if converged(&self.conditions(), o) {
            return Exit::Converged;
        }
        if failed(&self.x, ap, ad, self.gamma) {
            return Exit::NumericallyFailed;
        }
        self.f0 = self.pt.f;
        Exit::MaxIterations
    }
}

/// The end of `mips.m`: mu below `MU_THRESHOLD` on an inequality slack by more than `feastol` is 0, then the linear
/// multipliers go back to the rows of `AA` they came from.
fn multipliers(s: &Sets, st: &State, o: &Opts) -> Lambda {
    let mut mu = st.mu.clone();
    for (m, &h) in mu.iter_mut().zip(&st.pt.h) {
        if h < -o.feastol && *m < MU_THRESHOLD {
            *m = 0.0;
        }
    }
    let (lam, ml) = (&st.lam[st.ne..], &mu[st.ni..]);
    let (nlt, ngt, nbx) = (s.ilt.len(), s.igt.len(), s.ibx.len());
    let mut lo = vec![0.0; s.n];
    let mut up = vec![0.0; s.n];
    for (k, &r) in s.ieq.iter().enumerate() {
        lo[r] = (-lam[k]).max(0.0);
        up[r] = lam[k].max(0.0);
    }
    s.ilt.iter().enumerate().for_each(|(k, &r)| up[r] = ml[k]);
    s.igt
        .iter()
        .enumerate()
        .for_each(|(k, &r)| lo[r] = ml[nlt + k]);
    for (k, &r) in s.ibx.iter().enumerate() {
        up[r] = ml[nlt + ngt + k];
        lo[r] = ml[nlt + ngt + nbx + k];
    }
    Lambda {
        mu_l: lo.split_off(s.nx),
        mu_u: up.split_off(s.nx),
        lower: lo,
        upper: up,
        eqnonlin: st.lam[..st.ne].to_vec(),
        ineqnonlin: mu[..st.ni].to_vec(),
    }
}

/// `mips.m`: min f(x) subject to the constraints of `p`, from `p.lin.x0`.
pub fn mips(p: &Nlp, o: &Opts) -> Solution {
    let s = classify(&p.lin);
    let mut st = State::start(p, &s);
    let mut exit = if converged(&st.conditions(), o) {
        Exit::Converged
    } else {
        Exit::MaxIterations
    };
    let mut i = 0;
    while exit == Exit::MaxIterations && i < MAX_IT {
        i += 1;
        exit = st.step(p, &s, o);
    }
    Solution {
        lambda: multipliers(&s, &st, o),
        x: st.x,
        f: st.pt.f,
        exit,
        iterations: i,
    }
}

/// `qps_mips.m`: min x'hx/2 + c'x subject to `lin`, by `mips`. `h` dense row-major `nx * nx`, empty for an LP.
pub fn qps_mips(h: &[f64], c: &[f64], lin: Lin, o: &Opts) -> Solution {
    let n = lin.x0.len();
    let hm = if h.is_empty() {
        vec![0.0; n * n]
    } else {
        h.to_vec()
    };
    let f = |x: &[f64]| {
        let hx: Vec<f64> = (0..n).map(|i| dot(&hm[i * n..(i + 1) * n], x)).collect();
        let df = hx.iter().zip(c).map(|(a, b)| a + b).collect();
        (0.5 * dot(x, &hx) + dot(c, x), df)
    };
    let hess = |_: &[f64], _: &[f64], _: &[f64]| hm.clone();
    mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin,
        },
        o,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const INF: f64 = f64::INFINITY;

    fn bounds(xmin: Vec<f64>, xmax: Vec<f64>, x0: Vec<f64>) -> Lin {
        Lin {
            a: vec![],
            l: vec![],
            u: vec![],
            xmin,
            xmax,
            x0,
        }
    }
    /// Sets and the start state of a problem with a zero cost.
    fn state(lin: Lin) -> (Sets, State) {
        let n = lin.x0.len();
        let f = |_: &[f64]| (0.0, vec![0.0; n]);
        let hess = |_: &[f64], _: &[f64], _: &[f64]| vec![0.0; n * n];
        let p = Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin,
        };
        let s = classify(&p.lin);
        let st = State::start(&p, &s);
        (s, st)
    }

    #[test]
    fn bounds_fall_in_the_classes_of_mips_m() {
        let (lo, hi) = (
            vec![1.0, 2.0, -BIG, -BIG, 4.0, -INF],
            vec![1.0 + EPS, BIG, 3.0, BIG, 5.0, INF],
        );
        let s = classify(&bounds(lo, hi, vec![0.0; 6]));
        assert_eq!(
            (s.ieq, s.igt, s.ilt, s.ibx, s.n),
            (vec![0], vec![1], vec![2], vec![4], 6)
        );
        assert_eq!(s.be, [1.0 + EPS]);
        assert_eq!(
            s.ai,
            [
                vec![(2, 1.0)],
                vec![(1, -1.0)],
                vec![(4, 1.0)],
                vec![(4, -1.0)]
            ]
        );
        assert_eq!(s.bi, [3.0, -2.0, 5.0, -4.0]);
        // a row with no finite limit is no row
        let mut lin = bounds(vec![-INF], vec![INF], vec![0.0]);
        (lin.a, lin.l, lin.u) = (vec![vec![(0, 1.0)]], vec![-INF], vec![INF]);
        assert_eq!(classify(&lin).n, 1);
    }

    #[test]
    fn a_condition_at_its_tolerance_is_not_met() {
        let o = Opts {
            feastol: 1e-6,
            comptol: 1e-8,
        };
        assert!(converged(&[0.0; 4], &o));
        for (k, t) in [1e-6, GRADTOL, 1e-8, COSTTOL].into_iter().enumerate() {
            let mut c = [0.0; 4];
            c[k] = t;
            assert!(!converged(&c, &o), "{k}");
        }
    }

    #[test]
    fn failure_limits_are_inclusive() {
        assert!(!failed(&[0.0], ALPHA_MIN, ALPHA_MIN, EPS));
        assert!(!failed(&[0.0], 1.0, 1.0, 1.0 / EPS));
        assert!(failed(&[f64::NAN], 1.0, 1.0, 1.0));
        assert!(failed(&[0.0], ALPHA_MIN / 2.0, 1.0, 1.0));
        assert!(failed(&[0.0], 1.0, ALPHA_MIN / 2.0, 1.0));
        assert!(failed(&[0.0], 1.0, 1.0, EPS / 2.0));
        assert!(failed(&[0.0], 1.0, 1.0, 2.0 / EPS));
    }

    #[test]
    fn step_len_ignores_a_zero_step() {
        assert_eq!(step_len(&[1.0, 2.0], &[0.0, -4.0]), XI * 0.5);
        assert_eq!(step_len(&[1.0], &[1.0]), 1.0);
    }

    #[test]
    fn conditions_are_scaled_as_in_mips_m() {
        // x = (3, 4) >= 0, x0 + x1 = 1: g = 6, h = -x, z = (3, 4), mu = (1, 1), Lx = (-1, -1)
        let mut lin = bounds(vec![0.0; 2], vec![INF; 2], vec![3.0, 4.0]);
        (lin.a, lin.l, lin.u) = (vec![vec![(0, 1.0), (1, 1.0)]], vec![1.0], vec![1.0]);
        let (_, mut st) = state(lin);
        st.f0 = 1.0;
        assert_eq!(st.conditions(), [6.0 / 5.0, 0.5, 7.0 / 5.0, 0.5]);
    }

    #[test]
    fn kkt_holds_two_equalities() {
        // x0 + x1 = 1 and x0 - x1 = 2 from x = 0: g = (-1, -2)
        let mut lin = bounds(vec![-INF; 2], vec![INF; 2], vec![0.0; 2]);
        lin.a = vec![vec![(0, 1.0), (1, 1.0)], vec![(0, 1.0), (1, -1.0)]];
        (lin.l, lin.u) = (vec![1.0, 2.0], vec![1.0, 2.0]);
        let (_, st) = state(lin);
        let (a, b) = st.kkt(&[1.0, 0.0, 0.0, 1.0]);
        let want = [
            1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, -1.0, 1.0, 1.0, 0.0, 0.0, 1.0, -1.0, 0.0, 0.0,
        ];
        assert_eq!((a, b), (want.to_vec(), vec![0.0, 0.0, 1.0, 2.0]));
    }

    #[test]
    fn multipliers_go_back_to_their_rows() {
        // x0 < 1 (ilt), x1 > 0 (igt), 0 < x2, x3 < 1 (ibx), x0 + x1 = 1 (ieq)
        let mut lin = bounds(
            vec![-INF, 0.0, 0.0, 0.0],
            vec![1.0, INF, 1.0, 1.0],
            vec![0.5; 4],
        );
        (lin.a, lin.l, lin.u) = (vec![vec![(0, 1.0), (1, 1.0)]], vec![1.0], vec![1.0]);
        let (s, mut st) = state(lin);
        (st.mu, st.lam) = (vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0], vec![-5.0]);
        let l = multipliers(&s, &st, &Opts::default());
        assert_eq!(
            (l.lower, l.upper),
            (vec![0.0, 2.0, 5.0, 6.0], vec![1.0, 0.0, 3.0, 4.0])
        );
        assert_eq!((l.mu_l, l.mu_u), (vec![5.0], vec![0.0]));
    }

    #[test]
    fn small_mu_on_a_slack_inequality_is_zero() {
        // h = -x: at -feastol, inside feastol, slack with mu at the threshold, slack with mu below it
        let (s, mut st) = state(bounds(
            vec![0.0; 4],
            vec![INF; 4],
            vec![1e-6, 1e-7, 1.0, 1.0],
        ));
        st.mu = vec![1e-6, 1e-6, MU_THRESHOLD, 1e-6];
        let l = multipliers(&s, &st, &Opts::default());
        assert_eq!(l.lower, [1e-6, 1e-6, MU_THRESHOLD, 0.0]);
    }
}
