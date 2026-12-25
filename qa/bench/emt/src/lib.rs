//! Nodal electromagnetic-transient (EMT) spike: trapezoidal companion models and lossless travelling-wave (Bergeron)
//! lines. Design and formulas: `docs/superpowers/specs/2026-12-24-emt-spike-design.md`.

// The product sparse LU, by path: it uses nothing else from ferrofire.
#[path = "../../../../src/power/lu.rs"]
#[allow(dead_code)]
mod lu;

pub mod run;

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

/// The ground node.
pub const GND: usize = usize::MAX;

/// An element between two nodes.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    R(f64),
    L(f64),
    C(f64),
    /// Series R-L as one branch.
    Rl {
        r: f64,
        l: f64,
    },
    /// `amp * cos(2 pi hz t)` behind `rs`; `hz = 0` is DC. The first solve is at `t = 0`.
    Source {
        rs: f64,
        amp: f64,
        hz: f64,
    },
}

/// Companion model `i_n = g v_n + h_n` with `h_n = hv v_{n-1} + hi i_{n-1} - g e(t_n)`.
struct Element {
    a: usize,
    b: usize,
    g: f64,
    hv: f64,
    hi: f64,
    amp: f64,
    hz: f64,
    h: f64,
    v: f64,
    i: f64,
}

fn positive(name: &str, x: f64) -> Result<f64, String> {
    if x.is_finite() && x > 0.0 {
        Ok(x)
    } else {
        Err(format!("{name} must be finite and positive, not {x}"))
    }
}

/// `(g, hv, hi, amp, hz)`.
type Coefficients = (f64, f64, f64, f64, f64);

fn companion(kind: Kind, dt: f64) -> Result<Coefficients, String> {
    match kind {
        Kind::R(r) => Ok((1.0 / positive("R", r)?, 0.0, 0.0, 0.0, 0.0)),
        Kind::L(l) => inductor(l, dt),
        Kind::C(c) => capacitor(c, dt),
        Kind::Rl { r, l } => series_rl(r, l, dt),
        Kind::Source { rs, amp, hz } => source(rs, amp, hz),
    }
}

fn inductor(l: f64, dt: f64) -> Result<Coefficients, String> {
    let g = dt / (2.0 * positive("L", l)?);
    Ok((g, g, 1.0, 0.0, 0.0))
}

fn capacitor(c: f64, dt: f64) -> Result<Coefficients, String> {
    let g = 2.0 * positive("C", c)? / dt;
    Ok((g, -g, -1.0, 0.0, 0.0))
}

fn series_rl(r: f64, l: f64, dt: f64) -> Result<Coefficients, String> {
    let (r, x) = (positive("R", r)?, 2.0 * positive("L", l)? / dt);
    let g = 1.0 / (r + x);
    Ok((g, g, g * (x - r), 0.0, 0.0))
}

fn source(rs: f64, amp: f64, hz: f64) -> Result<Coefficients, String> {
    let g = 1.0 / positive("rs", rs)?;
    if !(amp.is_finite() && hz.is_finite() && hz >= 0.0) {
        return Err(format!("bad source: amp {amp}, hz {hz}"));
    }
    Ok((g, 0.0, 0.0, amp, hz))
}

/// One direction of a line: at step `n` the sender writes slot `n % len`, the receiver reads `(n + 1) % len`, which
/// holds step `n - m` (`len = m + 1`). The two slots differ, and a step barrier orders the steps between threads.
type Ring = Arc<[AtomicU64]>;

/// One end of a lossless line; attach it to a node.
pub struct End {
    z: f64,
    dt: f64,
    tx: Ring,
    rx: Ring,
}

/// A lossless line with surge impedance `z` and delay `tau`, a whole number (1 to 1e6) of steps `dt`.
pub fn line(z: f64, tau: f64, dt: f64) -> Result<(End, End), String> {
    let (z, dt) = (positive("z", z)?, positive("dt", dt)?);
    let steps = positive("delay", tau)? / dt;
    let m = steps.round();
    // The cap also rejects an infinite quotient, which would pass the second test.
    if !(1.0..=1e6).contains(&m) || (steps - m).abs() > 1e-9 * m {
        return Err(format!(
            "delay {tau} s is not a whole number of steps from 1 to 1e6"
        ));
    }
    let ring = || -> Ring { (0..=m as usize).map(|_| AtomicU64::new(0)).collect() };
    let (p, q) = (ring(), ring());
    let a = End {
        z,
        dt,
        tx: p.clone(),
        rx: q.clone(),
    };
    Ok((
        a,
        End {
            z,
            dt,
            tx: q,
            rx: p,
        },
    ))
}

struct Port {
    node: usize,
    end: End,
    /// History current `I_k,n` of this step.
    hist: f64,
}

/// A subsystem under construction.
pub struct Circuit {
    nodes: usize,
    dt: f64,
    elements: Vec<Element>,
    ports: Vec<Port>,
}

impl Circuit {
    pub fn new(nodes: usize, dt: f64) -> Result<Circuit, String> {
        Ok(Circuit {
            nodes,
            dt: positive("dt", dt)?,
            elements: vec![],
            ports: vec![],
        })
    }

    fn node(&self, n: usize) -> Result<usize, String> {
        if n < self.nodes || n == GND {
            Ok(n)
        } else {
            Err(format!("no node {n}"))
        }
    }

    /// Add an element from node `a` to node `b`; returns its index. Its voltage is `v_a - v_b`, its current flows
    /// from `a` to `b` through it.
    pub fn add(&mut self, a: usize, b: usize, kind: Kind) -> Result<usize, String> {
        let (g, hv, hi, amp, hz) = companion(kind, self.dt)?;
        let (a, b) = (self.node(a)?, self.node(b)?);
        self.elements.push(Element {
            a,
            b,
            g,
            hv,
            hi,
            amp,
            hz,
            h: 0.0,
            v: 0.0,
            i: 0.0,
        });
        Ok(self.elements.len() - 1)
    }

    /// Voltage and current of element `k` before the first solve (both zero if not set).
    pub fn set_state(&mut self, k: usize, v: f64, i: f64) -> Result<(), String> {
        let e = self.elements.get_mut(k).ok_or(format!("no element {k}"))?;
        if !(v.is_finite() && i.is_finite()) {
            return Err(format!("state must be finite, not ({v}, {i})"));
        }
        (e.v, e.i) = (v, i);
        Ok(())
    }

    /// Connect a line end between `node` and ground.
    pub fn attach(&mut self, node: usize, end: End) -> Result<(), String> {
        if node >= self.nodes {
            return Err(format!("no node {node}"));
        }
        if end.dt != self.dt {
            return Err("line and circuit have different steps".into());
        }
        self.ports.push(Port {
            node,
            end,
            hist: 0.0,
        });
        Ok(())
    }

    /// The nodal conductance matrix, built sparse: repeated `(row, col)` entries add.
    fn matrix(&self) -> lu::Csc {
        let n = self.nodes;
        let mut t: Vec<(usize, usize, f64)> = vec![];
        for e in &self.elements {
            t.extend([(e.a, e.a, e.g), (e.b, e.b, e.g)]);
            t.extend([(e.a, e.b, -e.g), (e.b, e.a, -e.g)]);
        }
        for p in &self.ports {
            t.push((p.node, p.node, 1.0 / p.end.z));
        }
        t.retain(|&(r, c, _)| r != GND && c != GND);
        t.sort_by_key(|&(r, c, _)| (c, r));
        t.dedup_by(|next, kept| {
            let same = (next.0, next.1) == (kept.0, kept.1);
            if same {
                kept.2 += next.2;
            }
            same
        });
        let mut ptr = vec![0; n + 1];
        for &(_, c, _) in &t {
            ptr[c + 1] += 1;
        }
        for c in 0..n {
            ptr[c + 1] += ptr[c];
        }
        lu::Csc {
            n,
            ptr,
            idx: t.iter().map(|x| x.0).collect(),
            val: t.iter().map(|x| x.2).collect(),
        }
    }

    /// Factor the matrix. Err when it is singular.
    pub fn build(self) -> Result<Subsystem, String> {
        let a = self.matrix();
        let factors = lu::refactor(&lu::order(&a), &a)?;
        Ok(Subsystem {
            x: vec![0.0; self.nodes],
            c: self,
            factors,
            n: 0,
        })
    }
}

/// A factored subsystem that steps in time.
pub struct Subsystem {
    c: Circuit,
    factors: lu::Factors,
    x: Vec<f64>,
    n: usize,
}

fn add(rhs: &mut [f64], node: usize, x: f64) {
    if let Some(r) = rhs.get_mut(node) {
        *r += x; // ground has no row
    }
}

fn at(x: &[f64], node: usize) -> f64 {
    x.get(node).copied().unwrap_or(0.0)
}

impl Subsystem {
    /// History terms of step `n` as a right hand side.
    fn rhs(&mut self) -> Vec<f64> {
        let mut rhs = vec![0.0; self.c.nodes];
        let t = self.n as f64 * self.c.dt;
        for e in &mut self.c.elements {
            e.h = e.hv * e.v + e.hi * e.i;
            if e.amp != 0.0 {
                e.h -= e.g * e.amp * (TAU * e.hz * t).cos();
            }
            add(&mut rhs, e.a, -e.h);
            add(&mut rhs, e.b, e.h);
        }
        for p in &mut self.c.ports {
            let slot = (self.n + 1) % p.end.rx.len();
            p.hist = -f64::from_bits(p.end.rx[slot].load(Relaxed));
            add(&mut rhs, p.node, -p.hist);
        }
        rhs
    }

    /// Solve one step and send this step's waves into the lines.
    pub fn step(&mut self) {
        let rhs = self.rhs();
        self.x = self.factors.solve(rhs);
        for e in &mut self.c.elements {
            e.v = at(&self.x, e.a) - at(&self.x, e.b);
            e.i = e.g * e.v + e.h;
        }
        for p in &self.c.ports {
            let wave = 2.0 * self.x[p.node] / p.end.z + p.hist;
            p.end.tx[self.n % p.end.tx.len()].store(wave.to_bits(), Relaxed);
        }
        self.n += 1;
    }

    /// Node voltages of the last solve.
    pub fn voltages(&self) -> &[f64] {
        &self.x
    }

    /// Voltage and current of element `k` after the last solve.
    pub fn state(&self, k: usize) -> (f64, f64) {
        (self.c.elements[k].v, self.c.elements[k].i)
    }
}

/// One step of every subsystem on this thread. Any order gives the same result: a line holds at least one step.
pub fn step_all(subs: &mut [Subsystem]) {
    subs.iter_mut().for_each(Subsystem::step);
}

/// One feeder of the benchmark network, without its lines. The constants are those of the spec; they are chosen for
/// the spike and do not describe a real feeder.
fn feeder(n: usize, dt: f64) -> Result<Circuit, String> {
    let mut c = Circuit::new(n, dt)?;
    let source = Kind::Source {
        rs: 1.0,
        amp: 1.0,
        hz: 60.0,
    };
    c.add(0, GND, source)?;
    for k in 0..n {
        if k + 1 < n {
            c.add(k, k + 1, Kind::Rl { r: 0.1, l: 1e-3 })?;
        }
        c.add(k, GND, Kind::C(1e-6))?;
        if k % 10 == 9 {
            c.add(k, GND, Kind::R(1000.0))?;
        }
    }
    Ok(c)
}

/// The benchmark network: `subsystems` feeders of `n` nodes in a ring, the last node of each tied to node 0 of the
/// next by a 400 ohm line of one step.
pub fn feeder_ring(subsystems: usize, n: usize, dt: f64) -> Result<Vec<Subsystem>, String> {
    if subsystems == 0 || n == 0 {
        return Err("the ring needs at least one subsystem and one node".into());
    }
    let mut feeders = (0..subsystems)
        .map(|_| feeder(n, dt))
        .collect::<Result<Vec<_>, _>>()?;
    for k in 0..subsystems {
        let (a, b) = line(400.0, dt, dt)?;
        feeders[k].attach(n - 1, a)?;
        feeders[(k + 1) % subsystems].attach(0, b)?;
    }
    feeders.into_iter().map(Circuit::build).collect()
}
