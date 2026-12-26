//! The network solve: the feeder's complex Y on the sparse LU (ordered once, refactored when a restamp changes it) and the
//! panel's fixed-point current injection, `V = Y^-1 (I_src + comp(V))`, with OpenDSS load model 1 as `comp`.
//! `Y` carries every load piece as its constant-impedance `Yeq`; `comp` replaces that by the model's real current.

use super::file::{yeq, Element, FeederFile, LoadPiece};
use crate::power::lu::{lu_solve, order, refactor, Csc, Factors, Order};
use num_complex::Complex64 as C;

/// Iterations per `solve_step`, and the stopping rule `max |dV| / max(|V|, 1 V) < TOL`. The hardest switch step of the
/// IEEE 8500 needed 26 before `Anderson`.
pub const ITER_CAP: usize = 30;
pub const TOL: f64 = 1e-4;
/// `TOL` for a feeder with controls: they compare a voltage with a band edge, and the error `TOL` leaves can move the
/// crossing by seconds (8500, `vreg4_b`, 2 s), and over many load steps end taps apart.
/// No schedule in the repo needs it: all six of `tests/feeder.rs` also match at 1e-5 with `CONTROL_ITER_CAP`.
pub const CONTROL_TOL: f64 = 1e-7;
/// `ITER_CAP` for a feeder with controls. At `CONTROL_TOL` the 8500 reached 50 in one solve step (`ferrofire bench`,
/// 2026-12-24) and 37 in the OpenDSS schedules of `tests/feeder.rs`; twice the larger. Both were counted before `Anderson`.
pub const CONTROL_ITER_CAP: usize = 100;

/// One complex entry `(i, j)` of a stamp: `rc` its conductor pair inside the element, `pq` where its real expansion sits
/// in the Csc values (column `2j` from `p`, column `2j + 1` from `q`, two rows each).
struct Ent {
    rc: (usize, usize),
    ij: (usize, usize),
    y: C,
    pq: (usize, usize),
}

/// An element's stamp and its state: switched, with conductors opened (`open`) and rows/columns scaled (`scale`).
struct Elem {
    on: bool,
    phase: Vec<u8>,
    open: Vec<bool>,
    scale: Vec<f64>,
    ents: Vec<Ent>,
}

impl Elem {
    /// What the stamp of entry `t` is scaled by: 0 while its rows or columns are open, else the tap scales.
    fn stamp(&self, t: &Ent) -> f64 {
        if self.open[t.rc.0] || self.open[t.rc.1] {
            0.0
        } else {
            self.scale[t.rc.0] * self.scale[t.rc.1]
        }
    }
}

struct Load {
    on: bool,
    spec: LoadPiece,
    ents: Vec<Ent>,
}

/// A regulator's winding: its transformer element, the winding's conductors and the tap the stamp was exported at.
struct Reg {
    elem: usize,
    conductors: std::ops::Range<usize>,
    base: f64,
}

pub struct Network {
    csc: Csc,
    order: Order,
    factors: Option<Factors>,
    elems: Vec<Elem>,
    loads: Vec<Load>,
    regs: Vec<Reg>,
    diag: Vec<(usize, usize)>,
    source: Vec<usize>,
    /// Nodes no energised element or load joins to a source node: held at 0 V, identity row, no injection.
    dead: Vec<bool>,
    /// A restamp changed what is connected: the dead nodes are searched again at the next `commit`.
    topo: bool,
    isrc: Vec<f64>,
    v: Vec<C>,
    converged: bool,
    /// The stopping rule of `solve_step`: `TOL` and `ITER_CAP`, or `CONTROL_TOL` and `CONTROL_ITER_CAP`.
    pub tol: f64,
    pub cap: usize,
    dirty: bool,
    refactors: u64,
}

/// How many past iterations `Anderson` mixes. On the 8500 with controls the most iterations in one solve step of
/// `ferrofire bench` are 50 with none, then 27, 19 and 15 with 1, 2 and 3; 5 gives 15 again (2026-12-25).
const DEPTH: usize = 3;

fn minus(a: &[C], b: &[C]) -> Vec<C> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

/// Anderson acceleration of the fixed point `V = g(V)`: the next `V` mixes the last iterations' `g` with the weights that
/// make the mixed step `g - V` smallest, each node relative to its own voltage as in the stopping rule. The fixed point
/// and the stopping rule stay the same; only the way there is shorter.
#[derive(Default)]
struct Anderson {
    /// The last iteration's step `g - V`, and its `g`.
    last: Option<(Vec<C>, Vec<C>)>,
    /// The change of the step and of `g` over each of the last `DEPTH` iterations, oldest first.
    past: Vec<(Vec<C>, Vec<C>)>,
}

impl Anderson {
    /// The next `V`, after `g` came out of `v`.
    fn next(&mut self, v: &[C], g: Vec<C>) -> Vec<C> {
        let step = minus(&g, v);
        if let Some((step0, g0)) = self.last.take() {
            if self.past.len() == DEPTH {
                self.past.remove(0);
            }
            self.past.push((minus(&step, &step0), minus(&g, &g0)));
        }
        let mut next = g.clone();
        for (w, (_, dg)) in self.weights(&step, &g).iter().zip(&self.past) {
            for (x, d) in next.iter_mut().zip(dg) {
                *x -= d * w;
            }
        }
        self.last = Some((step, g));
        next
    }

    /// Least squares on `past` (normal equations): what of each past change to take out of `step`. None of it when the
    /// changes do not tell the weights apart.
    fn weights(&self, step: &[C], g: &[C]) -> Vec<f64> {
        let scale: Vec<f64> = g.iter().map(|g| 1.0 / g.norm_sqr().max(1.0)).collect();
        let dot = |a: &[C], b: &[C]| -> f64 {
            let terms = a.iter().zip(b).zip(&scale);
            terms
                .map(|((a, b), s)| s * (a.re * b.re + a.im * b.im))
                .sum()
        };
        let gram: Vec<f64> = (self.past.iter())
            .flat_map(|(a, _)| self.past.iter().map(move |(b, _)| (a, b)))
            .map(|(a, b)| dot(a, b))
            .collect();
        let rhs = self.past.iter().map(|(d, _)| dot(d, step)).collect();
        lu_solve(&gram, self.past.len(), rhs).unwrap_or_default()
    }
}

fn put(val: &mut [f64], (p, q): (usize, usize), y: C) {
    val[p] += y.re;
    val[p + 1] += y.im;
    val[q] -= y.im;
    val[q + 1] += y.re;
}

fn locate(a: &Csc, row: usize, col: usize) -> usize {
    let r = a.ptr[col]..a.ptr[col + 1];
    r.start + a.idx[r].binary_search(&row).expect("in the pattern")
}

fn element_ents(e: &Element) -> Vec<Ent> {
    let n = e.nodes.len();
    let mut out = vec![];
    for (k, p) in e.yprim.iter().enumerate() {
        let (r, c) = (k / n, k % n);
        if e.nodes[r] >= 0 && e.nodes[c] >= 0 {
            out.push(Ent {
                rc: (r, c),
                ij: (e.nodes[r] as usize, e.nodes[c] as usize),
                y: C::new(p[0], p[1]),
                pq: (0, 0),
            });
        }
    }
    out
}

fn load_ents(l: &LoadPiece) -> Vec<Ent> {
    let q = yeq(l);
    let mut out = vec![];
    for (i, j, s) in [
        (l.a, l.a, 1.0),
        (l.b, l.b, 1.0),
        (l.a, l.b, -1.0),
        (l.b, l.a, -1.0),
    ] {
        if i >= 0 && j >= 0 {
            let ij = (i as usize, j as usize);
            out.push(Ent {
                rc: (0, 0),
                ij,
                y: q * s,
                pq: (0, 0),
            });
        }
    }
    out
}

/// The nodes' phase angle from the name's `.N` suffix; magnitude 0 for a node without a phase 1 to 3.
fn flat(name: &str, kv: f64) -> C {
    let deg = match name.rsplit('.').next() {
        Some("1") => 0.0,
        Some("2") => -120.0,
        Some("3") => 120.0,
        _ => return C::new(0.0, 0.0),
    };
    C::from_polar(kv * 1e3, f64::to_radians(deg))
}

/// OpenDSS load model 1 current for a piece at voltage `v`: constant power inside `[Vminpu, Vmaxpu]`, linear current
/// between `Vlowpu` and `Vminpu`, constant impedance below `Vlowpu` and above `Vmaxpu` (`Yeq / Vmaxpu^2`).
pub fn load_current(l: &LoadPiece, v: C) -> C {
    let (y, vn) = (yeq(l), l.kv * 1e3);
    let m = v.norm() / vn;
    if m <= l.vlowpu {
        y * v
    } else if m < l.vminpu {
        let lo = y * (l.vlowpu * vn);
        let hi = y * vn / l.vminpu;
        let slope = (hi - lo) / ((l.vminpu - l.vlowpu) * vn);
        let vm = v.norm();
        (lo + slope * (vm - l.vlowpu * vn)) / vm * v
    } else if m > l.vmaxpu {
        y * v / l.vmaxpu.powi(2)
    } else {
        (C::new(l.kw * 1e3, l.kvar * 1e3) / v).conj()
    }
}

fn regs(f: &FeederFile) -> Result<Vec<Reg>, String> {
    f.regulators
        .iter()
        .map(|r| {
            let bad =
                |why: &str| format!("feeder {}: regulator on {}: {why}", f.name, r.transformer);
            let elem = f
                .elements
                .iter()
                .position(|e| e.name == r.transformer)
                .ok_or_else(|| bad("no such transformer"))?;
            let e = &f.elements[elem];
            let nt = *e
                .static_fields
                .get("num_windings")
                .ok_or_else(|| bad("transformer has no num_windings"))?
                as usize;
            let nc = e.nodes.len() / nt.max(1);
            let w = usize::from(r.winding).wrapping_sub(1);
            if w >= nt {
                return Err(bad("winding out of range"));
            }
            Ok(Reg {
                elem,
                conductors: w * nc..(w + 1) * nc,
                base: r.tap,
            })
        })
        .collect()
}

/// Every node's diagonal in the pattern, then the pattern of every element (closed) and load piece.
fn pattern(n: usize, elems: &[Elem], loads: &[Load]) -> Csc {
    let ents = elems
        .iter()
        .flat_map(|e| &e.ents)
        .chain(loads.iter().flat_map(|l| &l.ents));
    let mut pat: Vec<(usize, usize, f64, f64)> = (0..n).map(|i| (i, i, 0.0, 0.0)).collect();
    pat.extend(ents.map(|t| (t.ij.0, t.ij.1, 0.0, 0.0)));
    Csc::from_complex(n, &pat)
}

impl Network {
    /// Order once on the full pattern (every element closed), find each stamp's place, factor, and start from the flat
    /// profile (every node at its base voltage and phase angle, floating nodes at 0).
    pub fn new(f: &FeederFile) -> Result<Network, String> {
        let n = f.nodes.len();
        let elems: Vec<Elem> = f
            .elements
            .iter()
            .map(|e| Elem {
                on: e.enabled,
                phase: e.phase.clone(),
                open: vec![false; e.nodes.len()],
                scale: vec![1.0; e.nodes.len()],
                ents: element_ents(e),
            })
            .collect();
        let loads: Vec<Load> = f
            .loads
            .iter()
            .map(|l| Load {
                on: true,
                spec: l.clone(),
                ents: load_ents(l),
            })
            .collect();
        let csc = pattern(n, &elems, &loads);
        let mut me = Network {
            order: order(&csc),
            source: f.source.nodes.clone(),
            dead: vec![false; n],
            topo: true,
            diag: (0..n)
                .map(|i| (locate(&csc, 2 * i, 2 * i), locate(&csc, 2 * i, 2 * i + 1)))
                .collect(),
            regs: regs(f)?,
            elems,
            loads,
            csc,
            factors: None,
            isrc: vec![0.0; 2 * n],
            v: (0..n).map(|i| flat(&f.nodes[i], f.node_kv[i])).collect(),
            converged: false,
            tol: TOL,
            cap: ITER_CAP,
            dirty: true,
            refactors: 0,
        };
        me.locate_all();
        for (&i, s) in f.source.nodes.iter().zip(&f.source.inj) {
            me.isrc[2 * i] += s[0];
            me.isrc[2 * i + 1] += s[1];
        }
        me.commit().map_err(|e| format!("feeder {}: {e}", f.name))?;
        Ok(me)
    }

    fn locate_all(&mut self) {
        let a = &self.csc;
        let ents = self
            .elems
            .iter_mut()
            .flat_map(|e| &mut e.ents)
            .chain(self.loads.iter_mut().flat_map(|l| &mut l.ents));
        for t in ents {
            t.pq = (
                locate(a, 2 * t.ij.0, 2 * t.ij.1),
                locate(a, 2 * t.ij.0, 2 * t.ij.1 + 1),
            );
        }
    }

    /// The nodes joined to a source node through stamped (non-zero, off-diagonal) entries of closed elements and loads;
    /// every other node is dead. Union-find over the entries, one pass.
    fn find_dead(&mut self) {
        fn root(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        let mut p: Vec<usize> = (0..self.v.len()).collect();
        let elems = self
            .elems
            .iter()
            .filter(|e| e.on)
            .flat_map(|e| e.ents.iter().map(move |t| (t, t.y * e.stamp(t))));
        let loads = self
            .loads
            .iter()
            .filter(|l| l.on)
            .flat_map(|l| l.ents.iter().map(|t| (t, t.y)));
        for (t, y) in elems.chain(loads) {
            if t.ij.0 != t.ij.1 && y != C::new(0.0, 0.0) {
                let (a, b) = (root(&mut p, t.ij.0), root(&mut p, t.ij.1));
                p[a] = b;
            }
        }
        let live: Vec<usize> = self.source.iter().map(|&i| root(&mut p, i)).collect();
        for i in 0..p.len() {
            self.dead[i] = !live.contains(&root(&mut p, i));
            if self.dead[i] {
                self.v[i] = C::new(0.0, 0.0);
            }
        }
        self.topo = false;
    }

    /// The matrix values from the stamps in their current state; a dead node gets an identity row (V = 0).
    fn rebuild(&mut self) {
        let val = &mut self.csc.val;
        val.fill(0.0);
        for e in self.elems.iter().filter(|e| e.on) {
            for t in e.ents.iter().filter(|t| !self.dead[t.ij.0]) {
                put(val, t.pq, t.y * e.stamp(t));
            }
        }
        for t in self.loads.iter().filter(|l| l.on).flat_map(|l| &l.ents) {
            if !self.dead[t.ij.0] {
                put(val, t.pq, t.y);
            }
        }
        for (&(p, q), _) in self.diag.iter().zip(&self.dead).filter(|(_, &d)| d) {
            val[p] = 1.0;
            val[q + 1] = 1.0;
        }
    }

    /// Refactor once if a restamp is pending; dead sections are searched first if the topology changed.
    pub fn commit(&mut self) -> Result<(), String> {
        if self.dirty {
            if self.topo {
                self.find_dead();
            }
            self.rebuild();
            self.factors = Some(refactor(&self.order, &self.csc)?);
            self.refactors += 1;
            self.dirty = false;
        }
        Ok(())
    }

    /// Refactor now, restamps pending or not (for timing it).
    pub fn refactor_now(&mut self) -> Result<(), String> {
        self.dirty = true;
        self.commit()
    }

    /// `Y^-1 (I_src + comp(V))` for the current `V`.
    fn rhs(&self) -> Vec<f64> {
        let at = |i: isize| {
            if i < 0 {
                C::new(0.0, 0.0)
            } else {
                self.v[i as usize]
            }
        };
        let mut b = self.isrc.clone();
        for l in self.loads.iter().filter(|l| l.on) {
            let v = at(l.spec.a) - at(l.spec.b);
            let ic = yeq(&l.spec) * v - load_current(&l.spec, v);
            for (i, s) in [(l.spec.a, 1.0), (l.spec.b, -1.0)] {
                if i >= 0 {
                    b[2 * i as usize] += s * ic.re;
                    b[2 * i as usize + 1] += s * ic.im;
                }
            }
        }
        b
    }

    /// One fixed-point step from the current `V`: where it lands, and how far that is, relative as the stopping rule says.
    fn step(&self) -> (Vec<C>, f64) {
        let x = self
            .factors
            .as_ref()
            .expect("factored in new")
            .solve(self.rhs());
        let new: Vec<C> = x.chunks(2).map(|x| C::new(x[0], x[1])).collect();
        let mut err = 0.0f64;
        for (v, new) in self.v.iter().zip(&new) {
            let e = (new - v).norm() / new.norm().max(1.0);
            // f64::max drops a NaN: a diverged step must stay an error
            err = if e.is_finite() {
                err.max(e)
            } else {
                f64::INFINITY
            };
        }
        (new, err)
    }

    /// From the current `V`, at most `cap` iterations; stops under `tol`. Returns the iterations used and sets
    /// `converged`. A step that hits the cap carries on from where it stopped on the next call. Restamps must be
    /// `commit`ted first.
    pub fn solve_step(&mut self) -> usize {
        let mut mix = Anderson::default();
        for k in 1..=self.cap {
            let (new, err) = self.step();
            if err < self.tol {
                self.v = new;
                self.converged = true;
                return k;
            }
            self.v = if err.is_finite() {
                mix.next(&self.v, new)
            } else {
                new
            };
        }
        self.converged = false;
        self.cap
    }

    pub fn voltages(&self) -> &[C] {
        &self.v
    }

    /// Start the next `solve_step` from `v` (one per node).
    pub fn set_voltages(&mut self, v: &[C]) {
        assert_eq!(v.len(), self.v.len(), "one voltage per node");
        self.v.copy_from_slice(v);
        self.converged = false;
    }

    pub fn converged(&self) -> bool {
        self.converged
    }

    pub fn refactors(&self) -> u64 {
        self.refactors
    }

    /// One flag per node: true while no source reaches it (a floating node is dead too). Refreshed by `commit`.
    pub fn dead(&self) -> &[bool] {
        &self.dead
    }

    /// Element `e` (an index into the file's elements) is closed.
    pub fn element_on(&self, e: usize) -> bool {
        self.elems[e].on
    }

    /// Load piece `piece` (an index into the file's loads) is switched in.
    pub fn load_on(&self, piece: usize) -> bool {
        self.loads[piece].on
    }

    /// What conductor `c` of element `e` contributes to its stamp: 0 while the element or the conductor is open, else
    /// its tap scale. Entry `(r, c)` of the stamped Yprim is the exported one times `conductor_scale(r) * conductor_scale(c)`.
    pub fn conductor_scale(&self, e: usize, c: usize) -> f64 {
        let el = &self.elems[e];
        if el.on && !el.open[c] {
            el.scale[c]
        } else {
            0.0
        }
    }

    /// A restamp: `change` reports whether it changed anything; only then is the old solution void.
    fn restamp(&mut self, topo: bool, change: impl FnOnce(&mut Self) -> bool) {
        if change(self) {
            self.dirty = true;
            self.converged = false;
            self.topo |= topo;
        }
    }

    /// Close or open element `e` (an index into the file's elements).
    pub fn set_element(&mut self, e: usize, on: bool) {
        self.restamp(true, |n| replace(&mut n.elems[e].on, on));
    }

    /// Switch load piece `load` (an index into the file's loads) in or out.
    pub fn set_load(&mut self, load: usize, on: bool) {
        self.restamp(true, |n| replace(&mut n.loads[load].on, on));
    }

    /// Regulator `reg` (an index into the file's regulators) at `tap`: its winding's rows and columns of the transformer's
    /// exported Yprim scaled by `t_base / t`. Only its own conductors change, so regulators sharing a transformer
    /// element keep each other's scale. `tap` must be positive and finite.
    pub fn set_tap(&mut self, reg: usize, tap: f64) {
        assert!(tap > 0.0 && tap.is_finite(), "tap {tap} must be positive");
        self.restamp(false, |n| {
            let r = &n.regs[reg];
            let scale = &mut n.elems[r.elem].scale[r.conductors.clone()];
            let new = r.base / tap;
            let changed = scale.iter().any(|&s| s != new);
            scale.fill(new);
            changed
        });
    }

    /// Open or close phase `phase` (the OpenDSS node number) of element `e`: its rows and columns on every terminal.
    pub fn set_phase(&mut self, e: usize, phase: usize, on: bool) {
        self.restamp(true, |n| {
            let e = &mut n.elems[e];
            let mut changed = false;
            for (open, &p) in e.open.iter_mut().zip(&e.phase) {
                if usize::from(p) == phase {
                    changed |= replace(open, !on);
                }
            }
            changed
        });
    }

    /// Phase `phase` (the OpenDSS node number) of element `e` is closed: the element is, and no conductor of that phase is open.
    pub fn phase_on(&self, e: usize, phase: usize) -> bool {
        let e = &self.elems[e];
        e.on && !e
            .open
            .iter()
            .zip(&e.phase)
            .any(|(&o, &p)| o && usize::from(p) == phase)
    }
}

/// Store `new`; whether it differs from what was there.
fn replace<T: PartialEq>(slot: &mut T, new: T) -> bool {
    let changed = *slot != new;
    *slot = new;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixing_drops_the_oldest_change_first() {
        let mut mix = Anderson::default();
        let one = |x: f64| vec![C::new(x, 0.0)];
        for g in [0.0, 1.0, 3.0, 7.0, 15.0] {
            mix.next(&one(0.0), one(g));
        }
        let kept: Vec<f64> = mix.past.iter().map(|(_, dg)| dg[0].re).collect();
        assert_eq!(kept, [2.0, 4.0, 8.0]);
    }

    #[test]
    fn a_change_equal_to_the_tolerance_is_not_converged() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feeder/ieee13.feeder.json");
        let mut net = Network::new(&crate::power::feeder::read(&p).unwrap()).unwrap();
        (net.cap, net.tol) = (1, net.step().1);
        net.solve_step();
        assert!(!net.converged());
    }
}
