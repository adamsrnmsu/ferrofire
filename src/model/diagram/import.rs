//! Import of a MATPOWER/PYPOWER case as a version 2 diagram of power blocks: one bus block per bus, a line or
//! transformer per branch with a breaker on it, a generator and a load per device, wired and laid out on a grid.
// ponytail: offline branches or generators and isolated buses are not carried over; `warnings` reports them. Bus
// shunts (`gs`, `bs`) and a transformer's charging `b` are bus and transformer params; a baseMVA other than 100 is
// rescaled (r, x times 100/base, b times base/100), which is exact: MW and Mvar values do not depend on the base.
// The import emits no `system_frequency`, so no swing `base_mva` exists to tie to the case base; the first one a user adds
// defaults to 100 and is theirs to set.

use super::{Block, Diagram, Param, Wire};
use crate::power::case::{self, Case};
use std::collections::{BTreeMap, HashMap};

const GRID: f64 = 240.0;

fn block(id: &str, ty: &str, at: [f64; 2], params: &[(&str, Param)]) -> Block {
    Block {
        id: id.to_string(),
        ty: ty.to_string(),
        params: (params.iter())
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
        at: Some(at),
        disabled: false,
    }
}

fn wire(a: &str, b: &str) -> Wire {
    Wire {
        from: a.to_string(),
        to: b.to_string(),
    }
}

fn n(x: f64) -> Param {
    Param::Num(x)
}

/// Only the parameters that differ from the block's default.
fn nonzero<'a>(p: &[(&'a str, f64)]) -> Vec<(&'a str, Param)> {
    (p.iter().filter(|(_, v)| *v != 0.0))
        .map(|(k, v)| (*k, n(*v)))
        .collect()
}

/// `base`, then `base_2`, `base_3`, ... for repeats (parallel branches, a second generator on a bus).
fn unique(seen: &mut HashMap<String, usize>, base: String) -> String {
    let c = seen.entry(base.clone()).or_insert(0);
    *c += 1;
    if *c == 1 {
        base
    } else {
        format!("{base}_{c}")
    }
}

fn bus_type(t: f64) -> &'static str {
    match t {
        case::REF => "slack",
        case::PV => "pv",
        _ => "pq",
    }
}

type Pos = HashMap<i64, [f64; 2]>;

#[derive(Default)]
struct Out {
    blocks: Vec<Block>,
    wires: Vec<Wire>,
    seen: HashMap<String, usize>,
}

impl Out {
    fn add(&mut self, b: Block, wire_to_bus: Option<(i64, &str)>) {
        if let Some((bus, port)) = wire_to_bus {
            self.wires
                .push(wire(&format!("bus_{bus}.t"), &format!("{}.{port}", b.id)));
        }
        self.blocks.push(b);
    }
}

/// Start angles (degrees) that follow the transformer phase shifts down from the reference buses, for a case whose
/// bus angles are all zero (a case with no solved angles). Newton from a flat start does not converge through
/// several 30 degree shifts (MATPOWER's own Banshee run uses fast-decoupled for that reason), but from these it does.
/// Empty when the case has no shift or carries its own angles. A branch's far side lags its near side by `shift`.
fn start_angles(case: &Case) -> HashMap<i64, f64> {
    let brs: Vec<&case::BranchRow> = (case.branch.iter())
        .filter(|r| r[case::BR_STATUS] > 0.0)
        .collect();
    let own = (case.bus.iter()).any(|b| b[case::BUS_TYPE] != case::REF && b[case::VA] != 0.0);
    if own || brs.iter().all(|r| r[case::SHIFT] == 0.0) {
        return HashMap::new();
    }
    let mut va: HashMap<i64, f64> = (case.bus.iter())
        .filter(|b| b[case::BUS_TYPE] == case::REF)
        .map(|b| (b[case::BUS_I] as i64, b[case::VA]))
        .collect();
    while spread(&brs, &mut va) {}
    va
}

/// One pass over the branches: a bus next to a known one gets its angle. True when it learnt a bus.
fn spread(brs: &[&case::BranchRow], va: &mut HashMap<i64, f64>) -> bool {
    let before = va.len();
    for r in brs {
        let (f, t) = (r[case::F_BUS] as i64, r[case::T_BUS] as i64);
        if let Some(a) = va.get(&f).copied() {
            va.entry(t).or_insert(a - r[case::SHIFT]);
        } else if let Some(a) = va.get(&t).copied() {
            va.insert(f, a + r[case::SHIFT]);
        }
    }
    va.len() > before
}

/// A bus block per live bus, and a load block where it has demand; returns their grid positions.
fn buses(case: &Case, out: &mut Out) -> Pos {
    let live: Vec<_> = (case.bus.iter())
        .filter(|b| b[case::BUS_TYPE] != case::NONE)
        .collect();
    let cols = (live.len() as f64).sqrt().ceil().max(1.0) as usize;
    let mut pos = Pos::new();
    let start = start_angles(case);
    for (i, b) in live.iter().enumerate() {
        let num = b[case::BUS_I] as i64;
        let va = start.get(&num).copied().unwrap_or(b[case::VA]);
        let at = [(i % cols) as f64 * GRID, (i / cols) as f64 * GRID];
        pos.insert(num, at);
        let mut p = nonzero(&[
            ("base_kv", b[case::BASE_KV]),
            ("va", va),
            ("gs", b[case::GS]),
            ("bs", b[case::BS]),
        ]);
        p.extend([
            ("number", n(num as f64)),
            ("type", Param::Text(bus_type(b[case::BUS_TYPE]).into())),
            ("vm", n(b[case::VM])),
            // MATPOWER bus columns 12 and 13: VMAX, VMIN
            ("vmax", n(b[11])),
            ("vmin", n(b[12])),
        ]);
        out.add(block(&format!("bus_{num}"), "bus", at, &p), None);
        if b[case::PD] != 0.0 || b[case::QD] != 0.0 {
            let p = nonzero(&[("p_mw", b[case::PD]), ("q_mvar", b[case::QD])]);
            let l = block(
                &format!("load_{num}"),
                "load",
                [at[0] + 80.0, at[1] + 90.0],
                &p,
            );
            out.add(l, Some((num, "t")));
        }
    }
    pos
}

fn generators(case: &Case, pos: &Pos, out: &mut Out) {
    for (i, g) in case
        .gen
        .iter()
        .enumerate()
        .filter(|g| g.1[case::GEN_STATUS] > 0.0)
    {
        let bus = g[case::GEN_BUS] as i64;
        let Some(at) = pos.get(&bus) else { continue };
        let id = unique(&mut out.seen, format!("gen_{bus}"));
        let mut p = nonzero(&[
            ("pg", g[case::PG]),
            ("qg", g[case::QG]),
            ("pmin", g[case::PMIN]),
            ("qmin", g[case::QMIN]),
            ("qmax", g[case::QMAX]),
        ]);
        // a zero PMAX is a real limit (a condenser), so it is always written
        p.push(("pmax", n(g[case::PMAX])));
        p.push(("vg", n(g[case::VG])));
        // a polynomial cost row: [MODEL, STARTUP, SHUTDOWN, NCOST, c(n-1) .. c0]
        // MATPOWER pads short rows with zeros, so only NCOST coefficients are kept
        let cost = (case.gencost.get(i))
            .filter(|c| c.len() > case::COST && c[case::MODEL] == case::POLYNOMIAL)
            .and_then(|c| c.get(case::COST..case::COST + c[case::NCOST] as usize));
        if let Some(c) = cost {
            p.push(("cost", Param::List(c.to_vec())));
        }
        let b = block(&id, "generator", [at[0] - 80.0, at[1] + 90.0], &p);
        out.add(b, Some((bus, "t")));
    }
}

fn branches(case: &Case, pos: &Pos, out: &mut Out) {
    for r in case.branch.iter().filter(|r| r[case::BR_STATUS] > 0.0) {
        let (f, t) = (r[case::F_BUS] as i64, r[case::T_BUS] as i64);
        let (Some(pf), Some(pt)) = (pos.get(&f), pos.get(&t)) else {
            continue;
        };
        let xfmr = r[case::TAP] != 0.0 || r[case::SHIFT] != 0.0;
        let kind = if xfmr { "transformer" } else { "line" };
        let key = unique(&mut out.seen, format!("{f}_{t}"));
        let id = format!("{kind}_{key}");
        let mid = [(pf[0] + pt[0]) / 2.0, (pf[1] + pt[1]) / 2.0 + 40.0];
        let k = 100.0 / case.base_mva;
        let mut p = vec![("r", n(r[case::BR_R] * k)), ("x", n(r[case::BR_X] * k))];
        p.extend(nonzero(&[
            ("rate", r[case::RATE_A]),
            ("b", r[case::BR_B] / k),
        ]));
        if xfmr {
            p.extend(nonzero(&[("tap", r[case::TAP]), ("shift", r[case::SHIFT])]));
        }
        out.add(block(&id, kind, mid, &p), None);
        out.wires
            .push(wire(&format!("bus_{f}.t"), &format!("{id}.a")));
        out.wires
            .push(wire(&format!("{id}.b"), &format!("bus_{t}.t")));
        let br = block(
            &format!("breaker_{key}"),
            "breaker",
            [mid[0], mid[1] - 80.0],
            &[("on", Param::Text(id))],
        );
        out.add(br, None);
    }
}

/// What `import_case` leaves out of this case, one line each; empty when the diagram is the same network.
pub fn warnings(case: &Case) -> Vec<String> {
    let mut w = vec![];
    let mut add = |n: usize, what: &str| {
        if n > 0 {
            w.push(format!("warning: import-case drops {n} {what}"));
        }
    };
    add(
        case.bus
            .iter()
            .filter(|b| b[case::BUS_TYPE] == case::NONE)
            .count(),
        "isolated bus(es)",
    );
    add(
        case.gen
            .iter()
            .filter(|g| g[case::GEN_STATUS] <= 0.0)
            .count(),
        "offline generator(s)",
    );
    add(
        case.branch
            .iter()
            .filter(|r| r[case::BR_STATUS] <= 0.0)
            .count(),
        "offline branch(es)",
    );
    w
}

pub fn import_case(case: &Case) -> Diagram {
    let mut out = Out::default();
    let pos = buses(case, &mut out);
    generators(case, &pos, &mut out);
    branches(case, &pos, &mut out);
    Diagram {
        version: 2,
        dt: 0.1,
        substeps: None,
        params: vec![],
        blocks: out.blocks,
        wires: out.wires,
        publish: None,
        programs: Default::default(),
    }
}
