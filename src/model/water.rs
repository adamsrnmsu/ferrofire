//! Pressurized pipe network: junction heads and link (pipe, pump, valve) flows by the global gradient algorithm (Todini and Pilati).
//! The solver holds no state: it starts from the flows passed in. See docs/studio.md, Water blocks.

use crate::expr::Node;
use crate::power::lu::{lu_solve_csc_exact, Csc};
use std::collections::{BTreeMap, HashMap};

/// Exponent of the flow in the Hazen-Williams head loss.
const EXP: f64 = 1.852;
/// The Hazen-Williams constant in SI units, from EPANET 2.2 (src/hydcoeffs.c): `h = 4.727 L q^1.852 / (c^1.852
/// d^4.871)` in ft and cfs. With `h`, `L`, `d` in m and `q` in m3/s (1 ft = 0.3048 m) the constant is
/// `4.727 * 0.3048^(4.871 - 3 * 1.852) = 4.727 * 0.3048^-0.685`.
const HW: f64 = 10.666_829_488_930_048;
/// The least `dh/dq` (s/m2) of a link: below it the loss is a straight line from zero.
const MIN_GRAD: f64 = 1e-2;
/// Newton iterations in one pass.
const LIMIT: usize = 100;
/// The most (m3/s) a tank may give above what it holds.
const DRAW: f64 = 1e-6;
/// The most (m3/s) a pump may run backwards before its check valve closes it.
const BACK: f64 = 1e-6;
/// The position at or below which a valve is closed.
const SHUT: f64 = 1e-6;
const NO_SOLUTION: &str = "water network: no solution after 100 iterations";

/// Hazen-Williams `r` in `h = r q |q|^0.852`, SI units.
pub(super) fn resistance(length: f64, diameter: f64, c: f64) -> f64 {
    HW * length / (c.powf(EXP) * diameter.powf(4.871))
}

/// A link from node `a` to node `b` (indices into the node list) as one solve sees it:
/// `h(a) - h(b) = r q |q|^(exp - 1) - lift`.
#[derive(Debug, Clone, Copy)]
struct Link {
    a: usize,
    b: usize,
    r: f64,
    exp: f64,
    lift: f64,
    /// Closed before the solve starts: a stopped pump or a closed valve.
    shut: bool,
    /// A pump's check valve: no flow from `b` to `a`.
    check: bool,
}

/// What a link is; `E` is its input, an expression or its compiled form.
#[derive(Debug, Clone)]
pub(super) enum Law<E> {
    /// Hazen-Williams with `r`.
    Pipe(f64),
    /// `h(a) - h(b) = k q |q| - shutoff * n^2`, `n = max(speed, 0)`.
    Pump { k: f64, shutoff: f64, speed: E },
    /// `h(a) - h(b) = q |q| / (cv * position)^2`.
    Valve { cv: f64, position: E },
}

impl<E> Law<E> {
    fn try_map<F>(&self, f: impl Fn(&E) -> Result<F, String>) -> Result<Law<F>, String> {
        Ok(match *self {
            Law::Pipe(r) => Law::Pipe(r),
            Law::Pump {
                k,
                shutoff,
                ref speed,
            } => Law::Pump {
                k,
                shutoff,
                speed: f(speed)?,
            },
            Law::Valve { cv, ref position } => Law::Valve {
                cv,
                position: f(position)?,
            },
        })
    }
}

impl Law<Node> {
    /// The link from `a` to `b` at the values `v`.
    fn link(&self, a: usize, b: usize, v: &[f64]) -> Link {
        let pipe = |r| Link {
            a,
            b,
            r,
            exp: EXP,
            lift: 0.0,
            shut: false,
            check: false,
        };
        match self {
            Law::Pipe(r) => pipe(*r),
            Law::Pump { k, shutoff, speed } => {
                let n = speed.eval(v).max(0.0);
                Link {
                    exp: 2.0,
                    lift: shutoff * n * n,
                    shut: n == 0.0,
                    check: true,
                    ..pipe(*k)
                }
            }
            Law::Valve { cv, position } => {
                let x = position.eval(v);
                Link {
                    exp: 2.0,
                    shut: x <= SHUT,
                    ..pipe((cv * x).powi(-2))
                }
            }
        }
    }
}

/// A node as one solve sees it.
#[derive(Debug, Clone, Copy)]
enum At {
    Junction {
        elev: f64,
        demand: f64,
    },
    /// `limit` is the largest net outflow (m3/s) for one step: infinite for a reservoir.
    Fixed {
        head: f64,
        limit: f64,
    },
}

/// Head drop of link `l` at flow `q` and its slope.
fn loss(l: &Link, q: f64) -> (f64, f64) {
    let line = MIN_GRAD / l.exp;
    let secant = l.r * q.abs().powf(l.exp - 1.0);
    let (h, g) = if secant < line {
        (line * q, line)
    } else {
        (secant * q, l.exp * secant)
    };
    (h - l.lift, g)
}

/// The nodes reached from the ones marked in `wet` over the links `ends`.
pub(super) fn reach(mut wet: Vec<bool>, ends: impl Iterator<Item = (usize, usize)>) -> Vec<bool> {
    let mut next = vec![vec![]; wet.len()];
    for (a, b) in ends {
        next[a].push(b);
        next[b].push(a);
    }
    let mut todo: Vec<usize> = (0..wet.len()).filter(|&i| wet[i]).collect();
    while let Some(i) = todo.pop() {
        for &j in &next[i] {
            if !std::mem::replace(&mut wet[j], true) {
                todo.push(j);
            }
        }
    }
    wet
}

/// The open links of the wet network of one pass, and each wet junction's column in the matrix.
struct Pass<'a> {
    links: &'a [Link],
    active: Vec<usize>,
    col: Vec<Option<usize>>,
    demand: Vec<f64>,
}

impl<'a> Pass<'a> {
    fn new(nodes: &[At], links: &'a [Link], closed: &[bool]) -> Self {
        let open = || (0..links.len()).filter(|&k| !closed[k]);
        let fixed = nodes
            .iter()
            .map(|n| matches!(n, At::Fixed { .. }))
            .collect();
        let wet = reach(fixed, open().map(|k| (links[k].a, links[k].b)));
        let (mut col, mut demand) = (vec![None; nodes.len()], vec![]);
        for (i, n) in nodes.iter().enumerate() {
            if let (At::Junction { demand: d, .. }, true) = (n, wet[i]) {
                col[i] = Some(demand.len());
                demand.push(*d);
            }
        }
        let active = open().filter(|&k| wet[links[k].a]).collect();
        Pass {
            links,
            active,
            col,
            demand,
        }
    }

    /// The new junction heads: the linear network around the flows `q`.
    fn heads(&self, head: &[f64], q: &[f64]) -> Result<Vec<f64>, String> {
        let n = self.demand.len();
        let mut cols = vec![BTreeMap::<usize, f64>::new(); n];
        let mut rhs: Vec<f64> = self.demand.iter().map(|d| -d).collect();
        for &k in &self.active {
            let l = self.links[k];
            let (h, g) = loss(&l, q[k]);
            let (p, c) = (1.0 / g, q[k] - h / g);
            for (i, j, sign) in [(l.a, l.b, -1.0), (l.b, l.a, 1.0)] {
                let Some(x) = self.col[i] else { continue };
                *cols[x].entry(x).or_default() += p;
                rhs[x] += sign * c;
                match self.col[j] {
                    Some(y) => *cols[y].entry(x).or_default() -= p,
                    None => rhs[x] += p * head[j],
                }
            }
        }
        let mut a = Csc {
            n,
            ptr: vec![0],
            idx: vec![],
            val: vec![],
        };
        for col in cols {
            for (i, v) in col {
                a.idx.push(i);
                a.val.push(v);
            }
            a.ptr.push(a.idx.len());
        }
        lu_solve_csc_exact(&a, rhs).map_err(|_| NO_SOLUTION.into())
    }

    /// One Newton step: `head` and `q` move; true when the flows have settled.
    fn step(&self, head: &mut [f64], q: &mut [f64]) -> Result<bool, String> {
        let x = self.heads(head, q)?;
        for (i, c) in self.col.iter().enumerate() {
            if let Some(c) = c {
                head[i] = x[*c];
            }
        }
        let (mut moved, mut total) = (0.0, 0.0);
        for &k in &self.active {
            let l = self.links[k];
            let (h, g) = loss(&l, q[k]);
            let new = q[k] + (head[l.a] - head[l.b] - h) / g;
            moved += (new - q[k]).abs();
            total += new.abs();
            q[k] = new;
        }
        // an infinite total would pass the relative test
        Ok(total.is_finite() && moved <= 1e-6 * total + 1e-6)
    }

    fn converge(&self, head: &mut [f64], q: &mut [f64]) -> Result<(), String> {
        for _ in 0..LIMIT {
            if self.step(head, q)? {
                return Ok(());
            }
        }
        Err(NO_SOLUTION.into())
    }

    /// The open link breaking a rule by the most: a pump running backwards, or a draw from a tank that would give
    /// more in one step than it holds.
    fn worst(&self, nodes: &[At], q: &[f64]) -> Option<usize> {
        let mut out = vec![0.0; nodes.len()];
        for &k in &self.active {
            out[self.links[k].a] += q[k];
            out[self.links[k].b] -= q[k];
        }
        let back = |k: usize| match self.links[k].check && q[k] < -BACK {
            true => -q[k],
            false => 0.0,
        };
        let drawn = |k: usize| {
            let from = |n: usize, q: f64| match nodes[n] {
                At::Fixed { limit, .. } if out[n] > limit + DRAW => q,
                _ => 0.0,
            };
            (from(self.links[k].a, q[k]).max(from(self.links[k].b, -q[k]))).max(back(k))
        };
        (self.active.iter().copied())
            .filter(|&k| drawn(k) > 0.0)
            .max_by(|&i, &j| drawn(i).total_cmp(&drawn(j)))
    }
}

/// Solve the network: `q` holds the starting flows and takes the result; returns the head of every node. A junction
/// with no open path to a fixed head is left at its elevation and its links at 0.
fn solve(nodes: &[At], links: &[Link], q: &mut [f64]) -> Result<Vec<f64>, String> {
    let start: Vec<f64> = (nodes.iter())
        .map(|n| match *n {
            At::Junction { elev, .. } => elev,
            At::Fixed { head, .. } => head,
        })
        .collect();
    let mut closed: Vec<bool> = links.iter().map(|l| l.shut).collect();
    loop {
        let pass = Pass::new(nodes, links, &closed);
        let mut was = vec![0.0; q.len()];
        for &k in &pass.active {
            was[k] = q[k];
        }
        q.copy_from_slice(&was);
        let mut head = start.clone();
        pass.converge(&mut head, q)?;
        let Some(k) = pass.worst(nodes, q) else {
            return Ok(head);
        };
        closed[k] = true;
    }
}

/// A node of the lowered diagram: a junction (demand expression, elevation) or a tank or reservoir.
#[derive(Debug)]
pub(super) struct NodeDef {
    pub id: String,
    pub junction: Option<(String, f64)>,
    /// A tank's area.
    pub tank: Option<f64>,
}

/// The network of a diagram, by block id.
#[derive(Debug, Default)]
pub(super) struct Def {
    pub nodes: Vec<NodeDef>,
    /// The solved links: id, the nodes at `a` and `b`, and the law.
    pub links: Vec<(String, (usize, usize), Law<String>)>,
}

impl Def {
    /// The symbols the solver writes: junction heads and link flows.
    pub(super) fn symbols(&self) -> impl Iterator<Item = String> + '_ {
        let heads = self.nodes.iter().filter(|n| n.junction.is_some());
        (heads.map(|n| format!("{}.head", n.id)))
            .chain(self.links.iter().map(|l| format!("{}.flow", l.0)))
    }
}

/// A node at run time: its slots.
struct NodeRt {
    head: usize,
    /// A junction's demand expression and elevation.
    junction: Option<(Node, f64)>,
    /// A tank's level and area.
    tank: Option<(usize, f64)>,
}

/// The compiled network.
pub(super) struct Rt {
    nodes: Vec<NodeRt>,
    links: Vec<(usize, usize, Law<Node>)>,
    flow: Vec<usize>,
    warned: bool,
}

impl Rt {
    pub(super) fn new(
        def: &Def,
        syms: &HashMap<String, usize>,
        comp: impl Fn(&str, &str) -> Result<Node, String>,
    ) -> Result<Rt, String> {
        let nodes = (def.nodes.iter())
            .map(|n| {
                let junction = match &n.junction {
                    Some((d, elev)) => Some((comp(d, &format!("block {}: demand", n.id))?, *elev)),
                    None => None,
                };
                Ok(NodeRt {
                    head: syms[&format!("{}.head", n.id)],
                    junction,
                    tank: n.tank.map(|area| (syms[&format!("{}.level", n.id)], area)),
                })
            })
            .collect::<Result<_, String>>()?;
        let links = (def.links.iter())
            .map(|(id, (a, b), law)| {
                let input = |e: &String| comp(e, &format!("block {id}: input"));
                Ok((*a, *b, law.try_map(input)?))
            })
            .collect::<Result<_, String>>()?;
        Ok(Rt {
            nodes,
            links,
            flow: (def.links.iter())
                .map(|p| syms[&format!("{}.flow", p.0)])
                .collect(),
            warned: false,
        })
    }

    /// Solve from the values in `v`, for flows held over a step of `dt`, and write the heads and flows there; on an
    /// error `v` is left as it was.
    pub(super) fn solve(&self, v: &mut [f64], dt: f64) -> Result<(), String> {
        let nodes: Vec<At> = (self.nodes.iter())
            .map(|n| match &n.junction {
                Some((d, elev)) => At::Junction {
                    elev: *elev,
                    demand: d.eval(v),
                },
                None => At::Fixed {
                    head: v[n.head],
                    limit: n.tank.map_or(f64::INFINITY, |(s, area)| v[s] * area / dt),
                },
            })
            .collect();
        let mut q: Vec<f64> = self.flow.iter().map(|&s| v[s]).collect();
        let links: Vec<Link> = (self.links.iter())
            .map(|(a, b, law)| law.link(*a, *b, v))
            .collect();
        let head = solve(&nodes, &links, &mut q)?;
        for (n, h) in self.nodes.iter().zip(head) {
            if n.junction.is_some() {
                v[n.head] = h;
            }
        }
        for (&s, q) in self.flow.iter().zip(q) {
            v[s] = q;
        }
        Ok(())
    }

    /// The slots a solve reads and the slots it writes, for `Model::deps`.
    pub(super) fn slots(&self) -> (Vec<usize>, Vec<usize>) {
        let (mut from, mut to) = (self.flow.clone(), self.flow.clone());
        for n in &self.nodes {
            match &n.junction {
                Some((demand, _)) => {
                    demand.vars(&mut from);
                    to.push(n.head);
                }
                None => from.extend([n.head].into_iter().chain(n.tank.map(|t| t.0))),
            }
        }
        for (_, _, law) in &self.links {
            match law {
                Law::Pipe(_) => {}
                Law::Pump { speed: e, .. } | Law::Valve { position: e, .. } => e.vars(&mut from),
            }
        }
        (from, to)
    }

    /// `solve` on a running model: a failure keeps the last values and is logged once.
    pub(super) fn solve_or_keep(&mut self, v: &mut [f64], dt: f64) {
        if let Err(e) = self.solve(v, dt) {
            if !std::mem::replace(&mut self.warned, true) {
                tracing::warn!("{e}; the last values are kept");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(head: f64) -> At {
        At::Fixed {
            head,
            limit: f64::INFINITY,
        }
    }
    fn junction(demand: f64) -> At {
        At::Junction { elev: 3.0, demand }
    }
    fn link(a: usize, b: usize, r: f64) -> Link {
        Law::Pipe(r).link(a, b, &[])
    }
    fn pump(a: usize, b: usize, speed: f64) -> Link {
        let speed = Node::Num(speed);
        let (k, shutoff) = (2.0, 8.0);
        Law::Pump { k, shutoff, speed }.link(a, b, &[])
    }
    fn valve(position: f64) -> Link {
        let position = Node::Num(position);
        Law::Valve { cv: 3.0, position }.link(0, 1, &[])
    }

    #[test]
    fn resistance_is_hazen_williams() {
        let r = resistance(100.0, 0.3, 120.0);
        let epanet = 4.727 * 0.3048f64.powf(4.871 - 3.0 * 1.852);
        assert!((HW - epanet).abs() < 1e-14, "{epanet}");
        let want = HW * 100.0 / (120f64.powf(1.852) * 0.3f64.powf(4.871));
        assert_eq!(r, want);
    }

    #[test]
    fn loss_is_a_line_below_the_least_slope_and_continuous() {
        let r: f64 = 2.0;
        let loss = |r, q| super::loss(&link(0, 1, r), q);
        let q0 = (MIN_GRAD / EXP / r).powf(1.0 / (EXP - 1.0));
        let (lo, hi) = (loss(r, q0 * 0.999_999), loss(r, q0 * 1.000_001));
        assert!((lo.0 - hi.0).abs() < 1e-5 * lo.0, "{lo:?} {hi:?}");
        assert_eq!(loss(r, 0.0), (0.0, MIN_GRAD / EXP));
        assert_eq!(loss(r, q0 / 2.0).0, MIN_GRAD / EXP * q0 / 2.0);
        // exactly at the least slope the loss is the curve, not the line
        let line = MIN_GRAD / EXP;
        assert_eq!(loss(line, 1.0).1, EXP * line);
        let (h, g) = loss(r, -2.0);
        assert!((h + r * 2f64.powf(EXP)).abs() < 1e-12);
        assert!((g - EXP * r * 2f64.powf(EXP - 1.0)).abs() < 1e-12);
    }

    #[test]
    fn a_pump_and_a_valve_are_square_laws() {
        // speed 0.5: lift 8 / 4; below the least slope the curve is still the line, less the lift
        assert_eq!(loss(&pump(0, 1, 0.5), 3.0), (2.0 * 9.0 - 2.0, 12.0));
        assert_eq!(
            loss(&pump(0, 1, 0.5), 1e-4),
            (MIN_GRAD / 2.0 * 1e-4 - 2.0, MIN_GRAD / 2.0)
        );
        let (h, g) = loss(&valve(0.5), -3.0);
        assert!((h + 4.0).abs() < 1e-12 && (g - 8.0 / 3.0).abs() < 1e-12);
        assert!(pump(0, 1, 0.0).shut && pump(0, 1, -1.0).shut && !pump(0, 1, 1e-3).shut);
        assert!(valve(SHUT).shut && !valve(2.0 * SHUT).shut);
    }

    #[test]
    fn only_a_pump_running_backwards_closes_its_check_valve() {
        let nodes = [fixed(1.0), fixed(0.0)];
        for (l, shuts) in [(pump(0, 1, 1.0), true), (link(0, 1, 1.0), false)] {
            let links = [l];
            let pass = Pass::new(&nodes, &links, &[false]);
            assert_eq!(pass.worst(&nodes, &[-BACK]), None);
            assert_eq!(pass.worst(&nodes, &[-2.0 * BACK]), shuts.then_some(0));
            assert_eq!(pass.worst(&nodes, &[1.0]), None);
        }
        // the one running back the fastest goes first
        let links = [pump(0, 1, 1.0), pump(0, 1, 1.0), pump(0, 1, 1.0)];
        let pass = Pass::new(&nodes, &links, &[false; 3]);
        assert_eq!(pass.worst(&nodes, &[-1.0, -3.0, -2.0]), Some(1));
    }

    #[test]
    fn a_junction_behind_a_closed_link_is_dry() {
        // fixed 0 - junction 1 - junction 2
        let nodes = [fixed(10.0), junction(0.0), junction(0.5)];
        let links = [link(0, 1, 1.0), link(1, 2, 1.0)];
        let pass = Pass::new(&nodes, &links, &[false, true]);
        assert_eq!(pass.active, vec![0]);
        assert_eq!(pass.col, vec![None, Some(0), None]);
        let pass = Pass::new(&nodes, &links, &[true, false]);
        assert!(pass.active.is_empty() && pass.demand.is_empty());
    }

    /// Junction 2 hangs on a very thin pipe through junction 1: its pivot is far below 1e-13 of the largest entry.
    #[test]
    fn a_pivot_far_below_the_largest_entry_is_not_singular() {
        let nodes = [fixed(0.0), junction(0.0), junction(1e-4)];
        let links = [link(0, 1, 2e14), link(1, 2, 1e-3)];
        let mut q = [0.0; 2];
        let head = solve(&nodes, &links, &mut q).unwrap();
        assert!(
            (q[0] - 1e-4).abs() < 1e-6 && (q[1] - 1e-4).abs() < 1e-6,
            "{q:?}"
        );
        let want = -2e14 * 1e-4f64.powf(EXP);
        assert!((head[1] - want).abs() < 1e-3 * want.abs(), "{head:?}");
    }

    #[test]
    fn an_empty_tank_gives_no_water_from_either_end() {
        let empty = At::Fixed {
            head: 10.0,
            limit: 0.0,
        };
        // the empty tank is `a` of one link and `b` of the other
        let nodes = [empty, junction(0.1), fixed(5.0)];
        for first in [link(0, 1, 1.0), link(1, 0, 1.0)] {
            let mut q = [0.0; 2];
            let head = solve(&nodes, &[first, link(2, 1, 1.0)], &mut q).unwrap();
            assert_eq!(q[0], 0.0);
            assert!((q[1] - 0.1).abs() < 1e-9, "{q:?}");
            assert!(head[1] < 5.0, "{head:?}");
        }
    }

    #[test]
    fn a_value_that_is_not_finite_is_no_solution() {
        for bad in [f64::NAN, f64::INFINITY] {
            let nodes = [fixed(10.0), junction(bad)];
            let err = solve(&nodes, &[link(0, 1, 1.0)], &mut [0.0]).unwrap_err();
            assert_eq!(err, NO_SOLUTION);
        }
        let nodes = [fixed(f64::INFINITY), fixed(0.0)];
        assert!(solve(&nodes, &[link(0, 1, 1.0)], &mut [0.0]).is_err());
    }

    #[test]
    fn a_pass_takes_up_to_the_limit_of_iterations() {
        let nodes = [fixed(1.0), fixed(0.0)];
        let links = [link(0, 1, 1.0)];
        let pass = Pass::new(&nodes, &links, &[false]);
        // a start far above the root comes down by about the same factor each step
        let steps = |q0: f64| {
            let (mut head, mut q) = ([1.0, 0.0], [q0]);
            (1..=2 * LIMIT)
                .find(|_| pass.step(&mut head, &mut q).unwrap())
                .unwrap()
        };
        let start = |n: usize| {
            (1..=3000)
                .map(|i| 10f64.powf(f64::from(i) / 10.0))
                .find(|&q0| steps(q0) == n)
                .unwrap()
        };
        let converge = |q0: f64| pass.converge(&mut [1.0, 0.0], &mut [q0]);
        assert_eq!(converge(start(LIMIT)), Ok(()));
        assert_eq!(converge(start(LIMIT + 1)), Err(NO_SOLUTION.into()));
    }

    #[test]
    fn a_change_of_exactly_the_tolerance_has_settled() {
        // equal heads: one step takes the flow from 1e-6 to 0, so the change is the whole tolerance
        let nodes = [fixed(0.0), fixed(0.0)];
        let links = [link(0, 1, 1.0)];
        let pass = Pass::new(&nodes, &links, &[false]);
        let mut q = [1e-6];
        assert_eq!(pass.step(&mut [0.0; 2], &mut q), Ok(true));
        assert_eq!(q, [0.0]);
    }

    #[test]
    fn only_a_flow_above_the_limit_closes_an_outlet() {
        let empty = At::Fixed {
            head: 1.0,
            limit: 0.0,
        };
        let nodes = [empty, fixed(0.0)];
        let links = [link(0, 1, 1.0)];
        let pass = Pass::new(&nodes, &links, &[false]);
        assert_eq!(pass.worst(&nodes, &[DRAW]), None);
        assert_eq!(pass.worst(&nodes, &[2.0 * DRAW]), Some(0));
    }

    /// What `tracing` writes while a test runs.
    #[derive(Clone, Default)]
    struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_running_network_with_no_solution_warns_once() {
        let node = |id: &str, junction: bool| NodeDef {
            id: id.into(),
            junction: junction.then(|| ("d".into(), 0.0)),
            tank: None,
        };
        let def = Def {
            nodes: vec![node("r", false), node("j", true)],
            links: vec![("p".into(), (0, 1), Law::Pipe(1.0))],
        };
        let syms = [("r.head", 0), ("j.head", 1), ("p.flow", 2)];
        let syms = syms.map(|(n, s)| (n.to_string(), s)).into();
        let mut rt = Rt::new(&def, &syms, |_, _| Ok(Node::Num(f64::NAN))).unwrap();
        let log = Log::default();
        let writer = log.clone();
        let sub = tracing_subscriber::fmt().with_writer(move || writer.clone());
        let mut v = [10.0, 7.0, 0.5];
        let warnings = || {
            let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
            text.matches("the last values are kept").count()
        };
        tracing::subscriber::with_default(sub.finish(), || {
            rt.solve_or_keep(&mut v, 1.0);
            assert_eq!(warnings(), 1);
            rt.solve_or_keep(&mut v, 1.0);
            assert_eq!(warnings(), 1);
        });
        assert_eq!(v, [10.0, 7.0, 0.5]);
    }
}
