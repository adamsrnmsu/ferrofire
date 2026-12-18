//! Studio Analyze, power: fix suggestions. Each candidate is a list of power tag writes, solved through `Power::scenario` on a copy
//! of the live model, so a fix tried as a scenario shows the same result. Nothing here writes the live model.

use super::analyze::{self, delta, pool, report, BusStatus, Report, Violation, ViolationKind};
use super::case::*;
use super::{bus_rows, runpf_retry, Power, Snapshot};
use serde::Serialize;
use std::time::Duration;

/// Why a feeder gets no fixes.
pub const FEEDER_FIXES: &str =
    "Fix suggestions cover balanced cases. A feeder report has voltage and current only.";

/// Generators, shunt buses and loaded buses a rule looks at, nearest first.
pub const NEAREST: usize = 3;
/// Fixes kept per problem.
pub const MAX_FIXES: usize = 5;
/// Generator voltage setpoint step (pu) and steps.
pub const VG_STEP: f64 = 0.01;
pub const VG_STEPS: usize = 5;
/// Transformer tap step and steps.
pub const TAP_STEP: f64 = 0.00625;
pub const TAP_STEPS: usize = 8;
/// VG and TAP stay in this range.
pub const PU_RANGE: (f64, f64) = (0.9, 1.1);
/// New shunt capacity step (MVAr) and steps.
pub const NEW_MVAR_STEP: f64 = 10.0;
pub const NEW_MVAR_STEPS: usize = 5;
/// Load shed step (part of the bus load) and steps.
pub const SHED_STEP: f64 = 0.1;
pub const SHED_STEPS: usize = 10;
/// Redispatch step (part of the overloaded branch's |PF|) and steps.
pub const REDISPATCH_STEP: f64 = 0.1;
pub const REDISPATCH_STEPS: usize = 5;

const ANY: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FixClass {
    Setpoint,
    Switching,
    Redispatch,
    Shed,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FixEdit {
    pub tag: String,
    pub value: f64,
}

/// One kept candidate. `edits` are the base writes, then the fix writes, so a client posts them as they are.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Fix {
    pub class: FixClass,
    pub action: String,
    pub size: f64,
    pub edits: Vec<FixEdit>,
    pub removes: Vec<Violation>,
    pub violations: usize,
    pub worst_vm: Option<(String, f64)>,
    pub worst_loading: Option<(String, f64)>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum Problem {
    Violation { violation: Violation },
    Island { buses: Vec<i64> },
    NotConverged,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FixList {
    #[serde(flatten)]
    pub problem: Problem,
    pub fixes: Vec<Fix>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Fixes {
    pub converged: bool,
    pub lists: Vec<FixList>,
    /// Ladders not started when the budget ran out.
    pub not_run: usize,
}

/// One action on one element: step k (1 to `last`) writes `from + k * by` to each `(tag, from, by, range)`. A step out of its
/// `range` ends it.
struct Ladder {
    problem: usize,
    class: FixClass,
    writes: Vec<(usize, f64, f64, (f64, f64))>,
    last: usize,
    /// The size of one step.
    size: f64,
    /// The action text, from the first value a step writes.
    text: Box<dyn Fn(f64) -> String + Send + Sync>,
}

impl Ladder {
    fn step(&self, k: usize) -> Option<Vec<(usize, f64)>> {
        let w: Vec<_> = (self.writes.iter())
            .map(|&(i, from, by, _)| (i, from + by * k as f64))
            .collect();
        (self.writes.iter().zip(&w))
            .all(|(&(.., (lo, hi)), w)| (lo - 1e-9..=hi + 1e-9).contains(&w.1))
            .then_some(w)
    }
}

/// Fixes for every problem of the report of `p` with `base` written, each solved on a copy. Ladders run on `threads` until `budget` ends.
pub fn suggest(p: &Power, base: &[(usize, f64)], budget: Duration, threads: usize) -> Fixes {
    let snap = p.scenario(base).1;
    let rep = report(&snap);
    let mut q = p.clone();
    base.iter().for_each(|&(i, x)| q.set(i, x));
    let mut problems: Vec<Problem> = (rep.violations.iter())
        .map(|v| Problem::Violation {
            violation: v.clone(),
        })
        .collect();
    let buses = dead(&rep, &snap.case);
    if !rep.converged {
        problems.push(Problem::NotConverged);
    } else if !buses.is_empty() {
        problems.push(Problem::Island { buses });
    }
    // the signed branch flows, which the report does not keep
    let flows = runpf_retry(&snap.case, &analyze::opts(&snap), snap.split)
        .map_or_else(|_| snap.case.clone(), |r| r.case);
    let mut ladders = vec![];
    for (n, problem) in problems.iter().enumerate() {
        let r = Rule {
            q: &q,
            s: &snap,
            flows: &flows,
            problem: n,
        };
        r.rules(problem, &mut ladders);
    }
    ladders.retain(|l| l.writes.iter().all(|w| base.iter().all(|b| b.0 != w.0)));
    let done = pool(ladders.len(), budget, threads, |i| {
        let l = &ladders[i];
        climb(p, base, &rep, &snap.case, &problems[l.problem], l)
    });
    let mut lists: Vec<FixList> = (problems.into_iter())
        .map(|problem| FixList {
            problem,
            fixes: vec![],
        })
        .collect();
    for (i, f) in &done {
        lists[ladders[*i].problem].fixes.extend(f.clone());
    }
    lists.iter_mut().for_each(|l| rank(&mut l.fixes));
    Fixes {
        converged: rep.converged,
        lists,
        not_run: ladders.len() - done.len(),
    }
}

/// The buses of `r` that are dead but not switched off (bus type `NONE` in `c`).
fn dead(r: &Report, c: &Case) -> Vec<i64> {
    (r.buses.iter().zip(&c.bus))
        .filter(|(b, row)| b.status == BusStatus::Dead && row[BUS_TYPE] != NONE)
        .map(|(b, _)| b.bus)
        .collect()
}

/// What the rules of one problem read: `q` is the live model with the base written, `s` its snapshot, `flows` its solved case.
struct Rule<'a> {
    q: &'a Power,
    s: &'a Snapshot,
    flows: &'a Case,
    problem: usize,
}

fn verb(up: f64) -> &'static str {
    if up > 0.0 {
        "Raise"
    } else {
        "Lower"
    }
}

impl Rule<'_> {
    /// The ladders for `problem`.
    fn rules(&self, problem: &Problem, out: &mut Vec<Ladder>) {
        let c = &self.s.case;
        let open = (0..c.branch.len()).filter(|&k| c.branch[k][BR_STATUS] <= 0.0);
        match problem {
            Problem::Violation { violation } => self.violation(violation, open, out),
            Problem::Island { buses } => {
                let dead = |k: usize, end: usize| buses.contains(&(c.branch[k][end] as i64));
                let edge = open.filter(|&k| dead(k, F_BUS) != dead(k, T_BUS));
                out.extend(edge.filter_map(|k| self.close(k)));
            }
            Problem::NotConverged => out.extend(open.filter_map(|k| self.close(k))),
        }
    }

    /// The ladders for violation `v`; `open` are the out-of-service branch rows.
    fn violation(&self, v: &Violation, open: impl Iterator<Item = usize>, out: &mut Vec<Ladder>) {
        let c = &self.s.case;
        match v.kind {
            ViolationKind::LowVoltage | ViolationKind::HighVoltage => {
                let bus = v.element.trim_start_matches("bus-").parse().ok();
                let up = if v.kind == ViolationKind::LowVoltage {
                    1.0
                } else {
                    -1.0
                };
                if let Some(b) = bus.and_then(|b| self.row(b)) {
                    self.voltage(b, up, out);
                }
            }
            ViolationKind::QLimit => {
                let Some(g) = self.s.gen_dev.iter().position(|d| *d == v.element) else {
                    return;
                };
                // at QMAX the bus needs vars: the low-voltage actions, and less of them from g
                let up = if v.value == c.gen[g][QMAX] { 1.0 } else { -1.0 };
                if let Some(b) = self.row(c.gen[g][GEN_BUS]) {
                    self.voltage(b, up, out);
                }
                out.extend(self.vg(&v.element, -up));
            }
            ViolationKind::Thermal => {
                let Some(k) = self.s.branch_dev.iter().position(|d| *d == v.element) else {
                    return;
                };
                self.thermal(k, open, out);
            }
        }
    }

    /// The row of bus number `bus`.
    fn row(&self, bus: f64) -> Option<usize> {
        self.s.case.bus.iter().position(|b| b[BUS_I] == bus)
    }

    /// The in-service generators on the buses of `near`, in its order.
    fn gens_near<'a>(&'a self, near: &'a [(usize, usize)]) -> impl Iterator<Item = usize> + 'a {
        let c = &self.s.case;
        let on = move |r: usize, g: usize| {
            c.gen[g][GEN_BUS] == c.bus[r][BUS_I] && c.gen[g][GEN_STATUS] > 0.0
        };
        near.iter()
            .flat_map(move |&(r, _)| (0..c.gen.len()).filter(move |&g| on(r, g)))
    }

    /// Close branch row `k`.
    fn close(&self, k: usize) -> Option<Ladder> {
        let dev = self.s.branch_dev[k].clone();
        let (i, _) = self.at(&format!("{dev}.active"))?;
        let text = move |_| format!("Close {dev}");
        Some(self.ladder(
            FixClass::Switching,
            vec![(i, 0.0, 1.0, ANY)],
            (1, 1.0),
            text,
        ))
    }

    /// An overload on branch row `k`: redispatch from its sending end to the other, close an `open` branch with both ends within 1
    /// branch of it, shed load near the receiving end.
    fn thermal(&self, k: usize, open: impl Iterator<Item = usize>, out: &mut Vec<Ladder>) {
        let c = &self.s.case;
        let br = &c.branch[k];
        let (Some(f), Some(t)) = (self.row(br[F_BUS]), self.row(br[T_BUS])) else {
            return;
        };
        let pf = self.flows.branch[k][PF];
        // which end sends at PF 0 does not matter
        let (s, r) = if pf.is_sign_negative() {
            (t, f)
        } else {
            (f, t)
        };
        self.redispatch(s, r, REDISPATCH_STEP * pf.abs(), out);
        let near: Vec<usize> = [f, t]
            .into_iter()
            .flat_map(|b| nearest(c, b))
            .filter(|d| d.1 <= 1)
            .map(|d| d.0)
            .collect();
        let close = |k: usize| {
            [F_BUS, T_BUS]
                .iter()
                .all(|&e| self.row(c.branch[k][e]).is_some_and(|b| near.contains(&b)))
        };
        out.extend(open.filter(|&k| close(k)).filter_map(|k| self.close(k)));
        let loads = nearest(c, r).into_iter().filter_map(|(b, _)| self.shed(b));
        out.extend(loads.take(NEAREST));
    }

    /// Move `mw` a step from each of the nearest non-slack generators to bus row `s` that can go down to each of the nearest to
    /// `r` that can go up. With no generator on one side, the other side moves alone and the slack takes the rest.
    fn redispatch(&self, s: usize, r: usize, mw: f64, out: &mut Vec<Ladder>) {
        let c = &self.s.case;
        let slack = |g: usize| {
            self.row(c.gen[g][GEN_BUS])
                .is_some_and(|b| c.bus[b][BUS_TYPE] == REF)
        };
        let side = |b: usize, can: fn(&GenRow) -> bool| {
            let near = nearest(c, b);
            let g: Vec<_> = (self.gens_near(&near))
                .filter(|&g| !slack(g) && can(&c.gen[g]))
                .take(NEAREST)
                .map(Some)
                .collect();
            if g.is_empty() {
                vec![None]
            } else {
                g
            }
        };
        let downs = side(s, |g| g[PG] > g[PMIN]);
        let ups = side(r, |g| g[PG] < g[PMAX]);
        let name = |g: Option<usize>| g.map_or("the slack".into(), |g| self.s.gen_dev[g].clone());
        for (&d, &u) in downs.iter().flat_map(|d| ups.iter().map(move |u| (d, u))) {
            if d == u {
                continue;
            }
            let w: Vec<_> = [(d, -mw), (u, mw)]
                .into_iter()
                .filter_map(|(g, by)| {
                    let g = g?;
                    let (i, _) = self.at(&format!("{}.mw", self.s.gen_dev[g]))?;
                    Some((i, c.gen[g][PG], by, (c.gen[g][PMIN], c.gen[g][PMAX])))
                })
                .collect();
            let from = w[0].1;
            let (a, b) = (name(d), name(u));
            let text = move |v: f64| format!("Move {:.1} MW from {a} to {b}", (v - from).abs());
            out.push(self.ladder(FixClass::Redispatch, w, (REDISPATCH_STEPS, mw), text));
        }
    }

    /// Tag `name`'s index and value on `q`.
    fn at(&self, name: &str) -> Option<(usize, f64)> {
        let i = self.q.tag_index(name)?;
        Some((i, self.q.get(i)))
    }

    /// A ladder of `last` steps of `size` each.
    fn ladder(
        &self,
        class: FixClass,
        writes: Vec<(usize, f64, f64, (f64, f64))>,
        (last, size): (usize, f64),
        text: impl Fn(f64) -> String + Send + Sync + 'static,
    ) -> Ladder {
        Ladder {
            problem: self.problem,
            class,
            writes,
            last,
            size,
            text: Box::new(text),
        }
    }

    /// Move the voltage setpoint of generator `dev` up (`dir` > 0) or down.
    fn vg(&self, dev: &str, dir: f64) -> Option<Ladder> {
        let (i, from) = self.at(&format!("{dev}.voltage"))?;
        let dev = dev.to_string();
        let text = move |v| format!("{} the voltage setpoint of {dev} to {v:.3} pu", verb(dir));
        let w = vec![(i, from, dir * VG_STEP, PU_RANGE)];
        Some(self.ladder(FixClass::Setpoint, w, (VG_STEPS, VG_STEP), text))
    }

    /// The ladders that move the voltage at bus row `b` up (`up` > 0) or down.
    fn voltage(&self, b: usize, up: f64, out: &mut Vec<Ladder>) {
        let near = nearest(&self.s.case, b);
        self.setpoints(b, up, &near, out);
        self.shunts(b, up, &near, out);
        if up > 0.0 {
            out.extend(self.shed(b));
        }
    }

    /// VG of the nearest generators, and the taps of the transformers with an end at bus row `b`.
    fn setpoints(&self, b: usize, up: f64, near: &[(usize, usize)], out: &mut Vec<Ladder>) {
        let (c, bus) = (&self.s.case, self.s.case.bus[b][BUS_I]);
        for g in self.gens_near(near).take(NEAREST) {
            out.extend(self.vg(&self.s.gen_dev[g], up));
        }
        let taps =
            (c.branch.iter().enumerate()).filter(|(_, br)| br[BR_STATUS] > 0.0 && br[TAP] != 0.0);
        for (r, br) in taps {
            // V_to is about V_from / TAP, so the to bus follows the tap the other way
            let dir = match bus {
                x if x == br[F_BUS] => up,
                x if x == br[T_BUS] => -up,
                _ => continue,
            };
            let dev = self.s.branch_dev[r].clone();
            if let Some((i, from)) = self.at(&format!("{dev}.turns_ratio")) {
                let text = move |v| format!("{} the tap of {dev} to {v:.5}", verb(dir));
                let w = vec![(i, from, dir * TAP_STEP, PU_RANGE)];
                out.push(self.ladder(FixClass::Setpoint, w, (TAP_STEPS, TAP_STEP), text));
            }
        }
    }

    /// An off shunt of the right sign at bus row `b` or the nearest other buses, and new shunt capacity at `b`.
    fn shunts(&self, b: usize, up: f64, near: &[(usize, usize)], out: &mut Vec<Ladder>) {
        let c = &self.s.case;
        for &(r, _) in near.iter().take(NEAREST) {
            let dev = format!("shunt-1_bus-{}", c.bus[r][BUS_I] as i64);
            let off = self.at(&format!("{dev}.active")).filter(|a| a.1 == 0.0);
            let mvar = self.at(&format!("{dev}.nominal_mvar")).map(|m| m.1);
            if let (Some((i, _)), Some(mvar)) = (off, mvar.filter(|m| m * up > 0.0)) {
                let text = move |_| format!("Switch on {dev} ({mvar:.1} MVAr)");
                let w = vec![(i, 0.0, 1.0, ANY)];
                out.push(self.ladder(FixClass::Switching, w, (1, mvar.abs()), text));
            }
        }
        let n = c.bus[b][BUS_I] as i64;
        if let Some((i, bs)) = self.at(&format!("bus-{n}.shunt_mvar")) {
            let what = if up > 0.0 { "capacitor" } else { "reactor" };
            let text = move |v: f64| {
                format!(
                    "Add {:.0} MVAr at bus-{n} (new {what}, not in the model)",
                    (v - bs).abs()
                )
            };
            let w = vec![(i, bs, up * NEW_MVAR_STEP, ANY)];
            out.push(self.ladder(
                FixClass::Switching,
                w,
                (NEW_MVAR_STEPS, NEW_MVAR_STEP),
                text,
            ));
        }
    }

    /// Cut PD and QD at bus row `b` by the same part, when it has load.
    fn shed(&self, b: usize) -> Option<Ladder> {
        let n = self.s.case.bus[b][BUS_I] as i64;
        let (ip, pd) = self.at(&format!("bus-{n}.load_mw")).filter(|l| l.1 > 0.0)?;
        let (iq, qd) = self.at(&format!("bus-{n}.load_mvar"))?;
        let text = move |v| {
            format!(
                "Shed {:.1} MW of load at bus-{n}, and the same part of its MVAr",
                pd - v
            )
        };
        let w = vec![
            (ip, pd, -SHED_STEP * pd, ANY),
            (iq, qd, -SHED_STEP * qd, ANY),
        ];
        Some(self.ladder(FixClass::Shed, w, (SHED_STEPS, SHED_STEP * pd), text))
    }
}

/// The violations `cand` removes when it is kept for `problem`: it converges, and with a base that converged it clears the
/// violation or has fewer dead buses (bus types from `c`), and no violation is new.
fn kept(rep: &Report, cand: &Report, c: &Case, problem: &Problem) -> Option<Vec<Violation>> {
    let Some(d) = delta(rep, cand) else {
        return cand.converged.then(Vec::new);
    };
    let cleared = match problem {
        Problem::Violation { violation: t } => {
            (d.removed.iter()).any(|v| (v.kind, &v.element) == (t.kind, &t.element))
        }
        _ => dead(cand, c).len() < dead(rep, c).len(),
    };
    let new = (cand.violations.iter()).any(|v| analyze::is_new(v, rep, &cand.branches));
    (cleared && !new).then_some(d.removed)
}

/// Try `l` step by step on a copy; the first step that is `kept` for `problem` is the fix.
fn climb(
    p: &Power,
    base: &[(usize, f64)],
    rep: &Report,
    c: &Case,
    problem: &Problem,
    l: &Ladder,
) -> Option<Fix> {
    for k in 1..=l.last {
        let w = l.step(k)?;
        let all: Vec<_> = base.iter().chain(&w).copied().collect();
        let cand = report(&p.scenario(&all).1);
        if let Some(removes) = kept(rep, &cand, c, problem) {
            return Some(Fix {
                class: l.class,
                action: (l.text)(w[0].1),
                size: l.size * k as f64,
                edits: (all.iter())
                    .map(|&(i, value)| FixEdit {
                        tag: p.tag_name(i).to_string(),
                        value,
                    })
                    .collect(),
                removes,
                violations: cand.violations.len(),
                worst_vm: analyze::worst_vm(&cand.buses),
                worst_loading: analyze::worst_loading(&cand.branches),
            });
        }
    }
    None
}

/// `(bus row, branches away)` of every bus reachable from `from_row` over in-service branches, nearest first, ties in row order.
pub fn nearest(case: &Case, from_row: usize) -> Vec<(usize, usize)> {
    let rows = bus_rows(case);
    let ends: Vec<(usize, usize)> = (case.branch.iter())
        .filter(|b| b[BR_STATUS] > 0.0)
        .filter_map(|b| {
            Some((
                *rows.get(&(b[F_BUS] as i64))?,
                *rows.get(&(b[T_BUS] as i64))?,
            ))
        })
        .collect();
    let mut dist = vec![usize::MAX; case.bus.len()];
    dist[from_row] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        for &(f, t) in &ends {
            for (a, b) in [(f, t), (t, f)] {
                if dist[a].saturating_add(1) < dist[b] {
                    dist[b] = dist[a] + 1;
                    changed = true;
                }
            }
        }
    }
    let mut out: Vec<_> = (dist.into_iter().enumerate())
        .filter(|d| d.1 < usize::MAX)
        .collect();
    out.sort_by_key(|d| d.1);
    out
}

/// Sort by violations removed (more first), class, size, then action text; drop repeated `edits`; keep `MAX_FIXES`. Fewer
/// violations come first after the removed ones: with a base that converged every kept fix has the base's count less the
/// removed, so this orders only the fixes of a base that does not converge.
pub fn rank(fixes: &mut Vec<Fix>) {
    fixes.sort_by(|a, b| {
        (b.removes.len().cmp(&a.removes.len()))
            .then(a.violations.cmp(&b.violations))
            .then(a.class.cmp(&b.class))
            .then(a.size.total_cmp(&b.size))
            .then(a.action.cmp(&b.action))
    });
    let mut seen = vec![];
    fixes.retain(|f| {
        let fresh = !seen.contains(&f.edits);
        seen.push(f.edits.clone());
        fresh
    });
    fixes.truncate(MAX_FIXES);
}
