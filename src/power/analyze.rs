//! Studio Analyze, power: limits, loading, losses and violations of a solved grid, worked out from a `Snapshot`.
//! Violation tags are the names the run's pybennu provider publishes, so a violation can be traced on the wire.

use super::case::*;
use super::feeder::FeederReport;
use super::{pf, runpf_retry, Snapshot};
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Report {
    pub converged: bool,
    pub error: Option<String>,
    pub buses: Vec<BusRes>,
    pub branches: Vec<BranchRes>,
    pub totals: Totals,
    pub violations: Vec<Violation>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BusStatus {
    Ok,
    Low,
    High,
    Dead,
    NoLimit,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct BusRes {
    pub bus: i64,
    pub tag: String,
    pub vm: f64,
    pub va: f64,
    pub vmin: Option<f64>,
    pub vmax: Option<f64>,
    pub status: BusStatus,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct BranchRes {
    pub device: String,
    pub from: i64,
    pub to: i64,
    pub on: bool,
    pub mva: f64,
    pub rate_a: Option<f64>,
    pub rate_c: Option<f64>,
    pub loading: Option<f64>,
    pub loss_mw: f64,
    pub loss_mvar: f64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub gen_mw: f64,
    pub gen_mvar: f64,
    pub load_mw: f64,
    pub load_mvar: f64,
    pub loss_mw: f64,
    pub loss_mvar: f64,
    /// Bus shunts of the energized buses at their solved voltage: MW taken by GS, MVAr taken by BS (negative for a capacitor).
    pub shunt_mw: f64,
    pub shunt_mvar: f64,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ViolationKind {
    LowVoltage,
    HighVoltage,
    Thermal,
    QLimit,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Violation {
    pub kind: ViolationKind,
    pub element: String,
    pub value: f64,
    pub limit: f64,
    pub tags: Vec<String>,
}

/// Every analysis solve: Q limits on, tol 1e-8, 10 iterations, the live reference island kept as island 1.
pub(crate) fn opts(s: &Snapshot) -> pf::Opts {
    pf::Opts {
        enforce_q_lims: true,
        deenergize: s.deenergize,
        blackout: s.blackout,
        prefer: s.prefer,
        ..Default::default()
    }
}

/// A limit is set when the bus has VMAX above VMIN; otherwise there is none.
fn limit(b: &BusRow) -> Option<(f64, f64)> {
    (b[VMAX] > b[VMIN]).then_some((b[VMIN], b[VMAX]))
}

/// Re-solve the snapshot and report. A solve that fails reports the snapshot's own numbers and no violations.
pub fn report(s: &Snapshot) -> Report {
    let (solved, error) = match runpf_retry(&s.case, &opts(s), s.split) {
        Ok(r) if r.success => (Some(r), None),
        Ok(_) => (None, Some("Power flow did not converge".to_string())),
        Err(e) => (None, Some(e)),
    };
    let converged = solved.is_some();
    let (case, island) = match solved {
        Some(r) => (r.case, r.island),
        None => {
            // totals here use the scheduled PG (the snapshot's), as nothing was solved
            // heuristic: dead means VM == 0, so a type-4 bus with a stale VM can read live
            let live = |b: &BusRow| usize::from(b[VM] > 0.0);
            (s.case.clone(), s.case.bus.iter().map(live).collect())
        }
    };
    let buses = bus_results(&case, &island);
    let branches = branch_results(s, &case, false);
    let mut violations = vec![];
    if converged {
        violations = find_violations(s, &case, &island, &buses, &branches);
    }
    Report {
        converged,
        error,
        totals: totals(&case, &island, &branches),
        buses,
        branches,
        violations,
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct BusDelta {
    pub bus: i64,
    pub vm: f64,
    pub va: f64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct BranchDelta {
    pub device: String,
    pub mva: f64,
    /// `None` when either side has no loading.
    pub loading: Option<f64>,
    pub loss_mw: f64,
}

/// Scenario less base, row by row.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Delta {
    pub buses: Vec<BusDelta>,
    pub branches: Vec<BranchDelta>,
    pub totals: Totals,
    /// Scenario violations the base has no violation of the same `(kind, element)` for, and the other way round.
    pub added: Vec<Violation>,
    pub removed: Vec<Violation>,
}

pub const CASE_EDITS_OFFLINE: &str = "Outage and load growth work on a balanced power model only. Check the element name, and do not mix them with a write to a tag outside the power model.";

/// Multiply the load of every bus.
pub fn scale_loads(s: &mut Snapshot, factor: f64) {
    for b in &mut s.case.bus {
        b[PD] *= factor;
        b[QD] *= factor;
    }
}

/// `scen` less `base`; `None` unless both converged.
pub fn delta(base: &Report, scen: &Report) -> Option<Delta> {
    if !(base.converged && scen.converged) {
        return None;
    }
    let only = |a: &[Violation], b: &[Violation]| -> Vec<Violation> {
        let has = |v: &Violation| {
            b.iter()
                .any(|w| (w.kind, &w.element) == (v.kind, &v.element))
        };
        a.iter().filter(|v| !has(v)).cloned().collect()
    };
    let (b, s) = (&base.totals, &scen.totals);
    Some(Delta {
        buses: (base.buses.iter().zip(&scen.buses))
            .map(|(b, s)| BusDelta {
                bus: s.bus,
                vm: s.vm - b.vm,
                va: s.va - b.va,
            })
            .collect(),
        branches: (base.branches.iter().zip(&scen.branches))
            .map(|(b, s)| BranchDelta {
                device: s.device.clone(),
                mva: s.mva - b.mva,
                loading: b.loading.zip(s.loading).map(|(b, s)| s - b),
                loss_mw: s.loss_mw - b.loss_mw,
            })
            .collect(),
        totals: Totals {
            gen_mw: s.gen_mw - b.gen_mw,
            gen_mvar: s.gen_mvar - b.gen_mvar,
            load_mw: s.load_mw - b.load_mw,
            load_mvar: s.load_mvar - b.load_mvar,
            loss_mw: s.loss_mw - b.loss_mw,
            loss_mvar: s.loss_mvar - b.loss_mvar,
            shunt_mw: s.shunt_mw - b.shunt_mw,
            shunt_mvar: s.shunt_mvar - b.shunt_mvar,
        },
        added: only(&scen.violations, &base.violations),
        removed: only(&base.violations, &scen.violations),
    })
}

fn bus_results(case: &Case, island: &[usize]) -> Vec<BusRes> {
    case.bus
        .iter()
        .zip(island)
        .map(|(b, &k)| {
            let lim = limit(b);
            let status = match lim {
                _ if k == 0 => BusStatus::Dead,
                None => BusStatus::NoLimit,
                Some((lo, _)) if b[VM] < lo => BusStatus::Low,
                Some((_, hi)) if b[VM] > hi => BusStatus::High,
                Some(_) => BusStatus::Ok,
            };
            BusRes {
                bus: b[BUS_I] as i64,
                tag: format!("bus-{}.voltage", b[BUS_I] as i64),
                vm: b[VM],
                va: b[VA],
                vmin: lim.map(|l| l.0),
                vmax: lim.map(|l| l.1),
                status,
            }
        })
        .collect()
}

/// Loading is against RATE_A; with `emergency` (N-1) against RATE_C when that is set.
fn branch_results(s: &Snapshot, case: &Case, emergency: bool) -> Vec<BranchRes> {
    let rating = |x: f64| (x > 0.0).then_some(x);
    case.branch
        .iter()
        .zip(&s.branch_dev)
        .map(|(b, dev)| {
            let mva = b[PF].hypot(b[QF]).max(b[PT].hypot(b[QT]));
            let rate_a = rating(b[RATE_A]);
            let rated = rating(b[RATE_C]).filter(|_| emergency).or(rate_a);
            BranchRes {
                device: dev.clone(),
                from: b[F_BUS] as i64,
                to: b[T_BUS] as i64,
                on: b[BR_STATUS] > 0.0,
                mva,
                rate_a,
                rate_c: rating(b[RATE_C]),
                loading: rated.map(|r| 100.0 * mva / r),
                loss_mw: b[PF] + b[PT],
                loss_mvar: b[QF] + b[QT],
            }
        })
        .collect()
}

/// In-service generators, the loads and shunts of the energized buses; losses over the branches.
fn totals(case: &Case, island: &[usize], branches: &[BranchRes]) -> Totals {
    let row = |bus: f64| case.bus.iter().position(|b| b[BUS_I] == bus);
    let mut t = Totals::default();
    for (b, _) in case.bus.iter().zip(island).filter(|(_, &k)| k > 0) {
        t.load_mw += b[PD];
        t.load_mvar += b[QD];
        t.shunt_mw += b[GS] * b[VM] * b[VM];
        t.shunt_mvar -= b[BS] * b[VM] * b[VM];
    }
    for g in case.gen.iter().filter(|g| g[GEN_STATUS] > 0.0) {
        if row(g[GEN_BUS]).is_some_and(|r| island[r] > 0) {
            t.gen_mw += g[PG];
            t.gen_mvar += g[QG];
        }
    }
    for b in branches {
        t.loss_mw += b.loss_mw;
        t.loss_mvar += b.loss_mvar;
    }
    t
}

fn find_violations(
    s: &Snapshot,
    case: &Case,
    island: &[usize],
    buses: &[BusRes],
    branches: &[BranchRes],
) -> Vec<Violation> {
    let mut v = voltage_violations(buses);
    v.extend(thermal_violations(branches));
    v.extend(q_violations(s, case, island));
    v.sort_by(|a, b| (a.kind, &a.element).cmp(&(b.kind, &b.element)));
    v
}

fn voltage_violations(buses: &[BusRes]) -> Vec<Violation> {
    let mut v = vec![];
    for b in buses {
        let (kind, limit) = match (b.status, b.vmin, b.vmax) {
            (BusStatus::Low, Some(lo), _) => (ViolationKind::LowVoltage, lo),
            (BusStatus::High, _, Some(hi)) => (ViolationKind::HighVoltage, hi),
            _ => continue,
        };
        v.push(Violation {
            kind,
            element: format!("bus-{}", b.bus),
            value: b.vm,
            limit,
            tags: vec![b.tag.clone()],
        });
    }
    v
}

fn thermal_violations(branches: &[BranchRes]) -> Vec<Violation> {
    let mut v = vec![];
    for b in branches.iter().filter(|b| b.on) {
        if let Some(l) = b.loading.filter(|&l| l > 100.0) {
            v.push(Violation {
                kind: ViolationKind::Thermal,
                element: b.device.clone(),
                value: l,
                limit: 100.0,
                tags: vec![
                    format!("{}.current", b.device),
                    format!("{}.source_mw", b.device),
                ],
            });
        }
    }
    v
}

fn q_violations(s: &Snapshot, case: &Case, island: &[usize]) -> Vec<Violation> {
    let mut v = vec![];
    for (g, dev) in case.gen.iter().zip(&s.gen_dev) {
        let row = case.bus.iter().position(|b| b[BUS_I] == g[GEN_BUS]);
        if g[GEN_STATUS] <= 0.0 || g[QMAX] <= g[QMIN] || !row.is_some_and(|r| island[r] > 0) {
            continue;
        }
        if let Some(&at) = [g[QMAX], g[QMIN]]
            .iter()
            .find(|&&q| (g[QG] - q).abs() <= 1e-6)
        {
            v.push(Violation {
                kind: ViolationKind::QLimit,
                element: dev.clone(),
                value: at,
                limit: at,
                tags: vec![format!("{dev}.mvar")],
            });
        }
    }
    v
}

/// Why a diagram has no power snapshot: it has no power block.
pub const NO_POWER: &str = "No power model in this diagram";
/// What the analyze route replies: a balanced report or a feeder report, tagged with its `kind`.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnyReport {
    Balanced(Report),
    Feeder(FeederReport),
}

/// Why a feeder run refuses `n1`.
pub const FEEDER_N1: &str =
    "N-1 covers balanced cases. A feeder report has voltage and current only.";

/// One thread fewer than the machine has, at least one: the live run keeps a core.
pub fn free_threads() -> usize {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    n.saturating_sub(1).max(1)
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutageKind {
    Branch,
    Generator,
}

/// One outage, re-solved. `worst_vm` is the energized bus with the least margin to its voltage limits, min(vm - vmin, vmax - vm),
/// buses with no limit left out; when no energized bus has a limit it is the bus farthest from 1 pu. `worst_loading` is the most
/// loaded branch in service (percent of RATE_C when set, else RATE_A). `islands` is the number of energized islands: above 1 the
/// grid split and an island without the reference bus is solved on a local reference, which ignores PMAX. `violations` counts all;
/// `new_violations` only those the base report does not have, or has with a smaller excess.
/// A solve that fails has `converged` false and nothing else.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OutageRow {
    pub element: String,
    pub kind: OutageKind,
    pub converged: bool,
    pub dead_buses: usize,
    pub worst_vm: Option<(String, f64)>,
    pub worst_loading: Option<(String, f64)>,
    pub islands: usize,
    pub violations: usize,
    pub new_violations: usize,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct NMinus1 {
    /// In outage order: branches in case order, then generators.
    pub rows: Vec<OutageRow>,
    /// Outages left unsolved when the budget ran out.
    pub not_run: usize,
    pub skipped: Vec<String>,
}

/// Take every in-service branch, then every in-service generator off the reference bus, out one at a time, until `budget` runs out.
/// Each solve warm-starts from the snapshot and always de-energizes, so a radial outage reports its dead buses.
pub fn n_minus_1(s: &Snapshot, budget: Duration, threads: usize) -> NMinus1 {
    let base = report(s);
    let ref_bus = |g: &GenRow| {
        s.case
            .bus
            .iter()
            .any(|b| b[BUS_I] == g[GEN_BUS] && b[BUS_TYPE] == REF)
    };
    let mut skipped = vec![];
    let outages: Vec<(OutageKind, usize)> = s
        .case
        .branch
        .iter()
        .enumerate()
        .filter(|(_, b)| b[BR_STATUS] > 0.0)
        .map(|(i, _)| (OutageKind::Branch, i))
        .chain(
            s.case
                .gen
                .iter()
                .enumerate()
                .filter(|(_, g)| g[GEN_STATUS] > 0.0)
                .filter(|(i, g)| {
                    let slack = ref_bus(g);
                    if slack {
                        skipped.push(format!("{} (slack)", s.gen_dev[*i]));
                    }
                    !slack
                })
                .map(|(i, _)| (OutageKind::Generator, i)),
        )
        .collect();
    let done = pool(outages.len(), budget, threads, |at| {
        let (kind, i) = outages[at];
        solve_outage(s, &base, kind, i)
    });
    NMinus1 {
        not_run: outages.len() - done.len(),
        rows: done.into_iter().map(|d| d.1).collect(),
        skipped,
    }
}

/// Run `f(0..n)` on `threads` scoped threads until `budget` runs out. Results are sorted by index; an index that did not start is absent.
pub fn pool<T: Send>(
    n: usize,
    budget: Duration,
    threads: usize,
    f: impl Fn(usize) -> T + Sync,
) -> Vec<(usize, T)> {
    let deadline = Instant::now() + budget;
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut done = vec![];
        while Instant::now() < deadline {
            let at = next.fetch_add(1, Ordering::Relaxed);
            if at >= n {
                break;
            }
            done.push((at, f(at)));
        }
        done
    };
    let mut done: Vec<_> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads.max(1)).map(|_| sc.spawn(worker)).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    done.sort_by_key(|d| d.0);
    done
}

fn solve_outage(s: &Snapshot, base: &Report, kind: OutageKind, i: usize) -> OutageRow {
    let mut case = s.case.clone();
    let element = match kind {
        OutageKind::Branch => {
            case.branch[i][BR_STATUS] = 0.0;
            s.branch_dev[i].clone()
        }
        OutageKind::Generator => {
            case.gen[i][GEN_STATUS] = 0.0;
            s.gen_dev[i].clone()
        }
    };
    let mut row = OutageRow {
        element,
        kind,
        converged: false,
        dead_buses: 0,
        worst_vm: None,
        worst_loading: None,
        islands: 0,
        violations: 0,
        new_violations: 0,
    };
    let o = pf::Opts {
        deenergize: true,
        ..opts(s)
    };
    let r = match runpf_retry(&case, &o, s.split) {
        Ok(r) if r.success => r,
        _ => return row,
    };
    let (buses, branches) = (
        bus_results(&r.case, &r.island),
        branch_results(s, &r.case, true),
    );
    row.converged = true;
    row.dead_buses = r.island.iter().filter(|&&k| k == 0).count();
    row.islands = r.island.iter().copied().max().unwrap_or(0);
    row.worst_vm = worst_vm(&buses);
    row.worst_loading = worst_loading(&branches);
    let found = find_violations(s, &r.case, &r.island, &buses, &branches);
    row.violations = found.len();
    row.new_violations = found.iter().filter(|v| is_new(v, base, &branches)).count();
    row
}

/// The most loaded branch in service, by its `loading`.
pub(crate) fn worst_loading(branches: &[BranchRes]) -> Option<(String, f64)> {
    branches
        .iter()
        .filter(|b| b.on)
        .filter_map(|b| Some((b.device.clone(), b.loading?)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// The energized bus with the least margin to its limits; with no limit on any of them, the one farthest from 1 pu. The first of equals.
pub(crate) fn worst_vm(buses: &[BusRes]) -> Option<(String, f64)> {
    let live = || buses.iter().filter(|b| b.status != BusStatus::Dead);
    let margin = |b: &BusRes| Some((b.vm - b.vmin?).min(b.vmax? - b.vm));
    let limited = live().any(|b| b.vmin.is_some());
    let score = |b: &BusRes| {
        if limited {
            margin(b)
        } else {
            Some(-(b.vm - 1.0).abs())
        }
    };
    live()
        .filter_map(|b| Some((b, score(b)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(b, _)| (format!("bus-{}", b.bus), b.vm))
}

/// A violation is new when the base report has none for the same (kind, element), or the outage value is worse by more than the
/// solver noise: lower for a low voltage, higher for the others. A thermal violation compares the MVA flow, not the percent,
/// because the base rates on RATE_A and an outage on RATE_C when set. A Q limit compares the limit hit: the other side is new.
pub(crate) fn is_new(v: &Violation, base: &Report, branches: &[BranchRes]) -> bool {
    const NOISE: f64 = 1e-6;
    let Some(b) = base
        .violations
        .iter()
        .find(|b| (b.kind, &b.element) == (v.kind, &v.element))
    else {
        return true;
    };
    let mva = |bs: &[BranchRes]| bs.iter().find(|r| r.device == v.element).map(|r| r.mva);
    match v.kind {
        ViolationKind::LowVoltage => v.value < b.value - NOISE,
        ViolationKind::Thermal => mva(branches) > mva(&base.branches).map(|m| m + NOISE),
        ViolationKind::QLimit => (v.value - b.value).abs() > NOISE,
        ViolationKind::HighVoltage => v.value > b.value + NOISE,
    }
}
