//! Studio Analyze (power) against PYPOWER 5.1.19 and pandapower 3.5.6 with Q limits on. The goldens come from `tests/golden/gen_analyze.py`:
//! `make golden` writes all six cases to target/golden, `make golden-analyze-committed` the two offline ones to tests/golden/committed.
//! A missing golden is a failure, not a skip.
//!
//! Two comparisons per case. (a) The solver: `pf::runpf` with Q limits at tol 1e-12, all eight golden columns, as `verify_power` does.
//! (b) The report itself (`analyze::report`, fixed at tol 1e-8 and warm start): VM, VA, branch MVA and branch losses.
use ferrofire::power::analyze::{self, Report};
use ferrofire::power::case::*;
use ferrofire::power::{pf, Islands, Power, Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

const CASES: [&str; 6] = ["case9", "case14", "case30", "case57", "case118", "case300"];
const COMMITTED: [&str; 2] = ["case9", "case14"];
/// Column gates: 10x the largest spread measured over CASES (against PYPOWER, and against pandapower where it holds the same
/// generators at their limits). Spec floor: VM 1e-6 pu, flows 1e-4 MW. The first eight are the solver columns, the `r.` ones the report's (its solve stops at 1e-8, so case30 leaves the most: 1e-8 degrees in VA).
const GATES: [(&str, f64); 13] = [
    ("VM", 2.5e-11),       // measured 2.2e-12 (case57, pandapower)
    ("VA", 1.2e-9),        // measured 1.2e-10 (case57, pandapower), degrees
    ("PG", 2e-9),          // measured 1.8e-10 (case57, pandapower)
    ("QG", 2e-9),          // measured 1.7e-10 (case57, pandapower)
    ("PF", 2e-9),          // measured 1.6e-10 (case57, pandapower)
    ("QF", 2e-9),          // measured 1.7e-10 (case57, pandapower)
    ("PT", 2e-9),          // measured 1.6e-10 (case57, pandapower)
    ("QT", 2e-9),          // measured 1.7e-10 (case57, pandapower)
    ("r.VM", 1e-9),        // measured 9.7e-11 (case30)
    ("r.VA", 1.2e-7),      // measured 1.1e-8 (case30), degrees
    ("r.MVA", 8e-7),       // measured 7.4e-8 (case30)
    ("r.LOSS_MW", 1.3e-8), // measured 1.3e-9 (case30)
    ("r.LOSS_MVAR", 4e-8), // measured 3.9e-9 (case30)
];
/// (case, the generators and the cause seen): pandapower holds a different set of generators at a Q limit than PYPOWER, so the case
/// is compared with PYPOWER only.
const Q_LIMIT_SET_DIFFERS: &[(&str, &str)] = &[
    ("case14", "gen row 0 (slack, bus 1) is at QMIN for PYPOWER and free for pandapower; pandapower does not apply a Q limit to its ext_grid, so the slack keeps VM 1.06 and no PV bus moves to the limit"),
    ("case300", "PYPOWER holds 21 generators at a limit, pandapower 10 (rows 0 3 4 11 12 16 50 54 55 57 60 are PYPOWER only); row 55 is the slack: pandapower leaves its ext_grid at QG 38.8 against QMAX 10, and the other PV buses then settle 0.002 to 2 MVAr inside their limits"),
];

fn dir(committed: bool) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if committed {
        root.join("tests/golden/committed")
    } else {
        root.join("target/golden")
    }
}
fn golden(committed: bool, c: &str) -> Value {
    let p = dir(committed).join(format!("analyze_{c}.json"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (run `make golden` or `make golden-analyze-committed`)",
            p.display()
        )
    }))
    .unwrap()
}
fn case_of(committed: bool, c: &str) -> Case {
    load_file(&dir(committed).join(format!("{c}.py"))).unwrap()
}
fn col(g: &Value, k: &str) -> Vec<f64> {
    g[k].as_array()
        .unwrap_or_else(|| panic!("no column {k}"))
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}
fn spread(a: &Value, b: &Value, k: &str) -> f64 {
    let (x, y) = (col(a, k), col(b, k));
    assert_eq!(x.len(), y.len(), "{k} length");
    x.iter()
        .zip(&y)
        .map(|(p, q)| (p - q).abs())
        .fold(0.0, f64::max)
}

/// The solver at the tightest stop the references use, with Q limits on.
fn tight(c: &Case) -> Case {
    let o = pf::Opts {
        tol: 1e-12,
        max_it: 30,
        enforce_q_lims: true,
        ..Default::default()
    };
    let s = pf::runpf(c, &o).unwrap();
    assert!(s.success, "ferrofire did not converge at 1e-12");
    s.case
}
fn cols(s: &Case) -> Value {
    json!({
        "VM": s.bus.iter().map(|b| b[VM]).collect::<Vec<_>>(),
        "VA": s.bus.iter().map(|b| b[VA]).collect::<Vec<_>>(),
        "PG": s.gen.iter().map(|g| g[PG]).collect::<Vec<_>>(),
        "QG": s.gen.iter().map(|g| g[QG]).collect::<Vec<_>>(),
        "PF": s.branch.iter().map(|b| b[PF]).collect::<Vec<_>>(),
        "QF": s.branch.iter().map(|b| b[QF]).collect::<Vec<_>>(),
        "PT": s.branch.iter().map(|b| b[PT]).collect::<Vec<_>>(),
        "QT": s.branch.iter().map(|b| b[QT]).collect::<Vec<_>>(),
    })
}
/// The report of the case as the references got it. `Power` supplies the device names and the schedule: its snapshot starts from the
/// scheduled PG, so the solve inside `Power::new_with` does not change what the report solves from.
fn snapshot_of(c: &Case) -> Snapshot {
    Power::new_with(c.clone(), Islands::Fail, (false, true), &[], &[])
        .unwrap()
        .snapshot()
}
fn report_of(c: &Case) -> Report {
    analyze::report(&snapshot_of(c))
}
/// The report's columns.
fn report_cols(r: &Report) -> Value {
    json!({
        "r.VM": r.buses.iter().map(|b| b.vm).collect::<Vec<_>>(),
        "r.VA": r.buses.iter().map(|b| b.va).collect::<Vec<_>>(),
        "r.MVA": r.branches.iter().map(|b| b.mva).collect::<Vec<_>>(),
        "r.LOSS_MW": r.branches.iter().map(|b| b.loss_mw).collect::<Vec<_>>(),
        "r.LOSS_MVAR": r.branches.iter().map(|b| b.loss_mvar).collect::<Vec<_>>(),
    })
}
/// The same five columns worked out from a reference's flows.
fn ref_report_cols(g: &Value) -> Value {
    let [pf, qf, pt, qt] = ["PF", "QF", "PT", "QT"].map(|k| col(g, k));
    let n = pf.len();
    json!({
        "r.VM": g["VM"], "r.VA": g["VA"],
        "r.MVA": (0..n).map(|i| pf[i].hypot(qf[i]).max(pt[i].hypot(qt[i]))).collect::<Vec<_>>(),
        "r.LOSS_MW": (0..n).map(|i| pf[i] + pt[i]).collect::<Vec<_>>(),
        "r.LOSS_MVAR": (0..n).map(|i| qf[i] + qt[i]).collect::<Vec<_>>(),
    })
}
/// Generators in service with a Q range whose QG sits on QMAX or QMIN.
fn at_limit(c: &Case, qg: &[f64]) -> BTreeSet<usize> {
    (0..c.gen.len())
        .filter(|&i| {
            let g = &c.gen[i];
            g[GEN_STATUS] > 0.0
                && g[QMAX] > g[QMIN]
                && [g[QMAX], g[QMIN]].iter().any(|q| (qg[i] - q).abs() <= 1e-6)
        })
        .collect()
}

/// One case: print the spread per column and return the cells over their gates.
fn compare(committed: bool, c: &str) -> Vec<String> {
    let g = golden(committed, c);
    let case = case_of(committed, c);
    let (py, pp) = (&g["pypower"], &g["pandapower"]);
    let ff = cols(&tight(&case));
    let r = report_of(&case);
    assert!(r.converged, "{c}: {:?}", r.error);
    let rc = report_cols(&r);
    let sets = [&ff, py, pp].map(|v| at_limit(&case, &col(v, "QG")));
    assert_eq!(
        sets[0], sets[1],
        "{c}: ferrofire and PYPOWER hold different generators at a Q limit"
    );
    let differs = sets[1] != sets[2];
    assert_eq!(
        differs,
        Q_LIMIT_SET_DIFFERS.iter().any(|d| d.0 == c),
        "{c}: pandapower at-limit set {:?} vs PYPOWER {:?}; Q_LIMIT_SET_DIFFERS must list exactly the cases that differ",
        sets[2],
        sets[1]
    );
    let (rpy, rpp) = (ref_report_cols(py), ref_report_cols(pp));
    let mut over = vec![];
    for (k, gate) in GATES {
        let (a, rpy, rpp) = if k.starts_with("r.") {
            (&rc, &rpy, &rpp)
        } else {
            (&ff, py, pp)
        };
        let s_py = spread(a, rpy, k);
        let s_pp = if differs { f64::NAN } else { spread(a, rpp, k) };
        println!("{c} {k} ff-py {s_py:.2e} ff-pp {s_pp:.2e} gate {gate:.0e}");
        if s_py >= gate || s_pp >= gate {
            over.push(format!("{c} {k}: {s_py:e} / {s_pp:e} >= {gate:e}"));
        }
    }
    over
}

#[test]
fn q_limited_solutions_match_both_references() {
    let over: Vec<_> = CASES.iter().flat_map(|c| compare(false, c)).collect();
    assert!(over.is_empty(), "{over:#?}");
}

/// loading and loss_mw within 1e-4 of the reference rules, and the violations as a set of (kind, element).
fn check_rules(committed: bool, c: &str) {
    let g = golden(committed, c);
    let r = report_of(&case_of(committed, c));
    assert!(r.converged, "{c}: {:?}", r.error);
    let want = g["loading"].as_array().unwrap();
    assert_eq!(r.branches.len(), want.len(), "{c} branches");
    let mut worst = 0.0f64;
    for (b, w) in r.branches.iter().zip(want) {
        match (b.loading, w.as_f64()) {
            (None, None) => {}
            (Some(a), Some(w)) => worst = worst.max((a - w).abs()),
            (a, w) => panic!("{c} {}: loading {a:?} vs golden {w:?}", b.device),
        }
    }
    let loss = col(&g, "loss_mw");
    let worst_loss = (r.branches.iter().zip(&loss))
        .map(|(b, w)| (b.loss_mw - w).abs())
        .fold(0.0, f64::max);
    println!(
        "{c}: loading {worst:.2e} percent, loss_mw {worst_loss:.2e} MW, violations {}",
        r.violations.len()
    );
    assert!(worst < 1e-4, "{c} loading {worst:e}");
    assert!(worst_loss < 1e-4, "{c} loss_mw {worst_loss:e}");
    let got: BTreeSet<(String, String)> = r
        .violations
        .iter()
        .map(|v| {
            let kind = serde_json::to_value(v.kind).unwrap();
            (kind.as_str().unwrap().to_string(), v.element.clone())
        })
        .collect();
    let want: BTreeSet<(String, String)> = g["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v[0].as_str().unwrap().into(), v[1].as_str().unwrap().into()))
        .collect();
    assert_eq!(got, want, "{c}: violations");
    assert_eq!(
        r.violations.len(),
        want.len(),
        "{c}: a violation listed twice"
    );
}

#[test]
fn loading_losses_and_violations_match_the_reference_rules() {
    CASES.iter().for_each(|c| check_rules(false, c));
}

#[test]
fn committed_analyze_goldens_match_without_make_golden() {
    for c in COMMITTED {
        let over = compare(true, c);
        assert!(over.is_empty(), "{over:#?}");
        check_rules(true, c);
    }
}

#[test]
fn goldens_record_their_pinned_versions() {
    // a tool's minor release fails here instead of moving a gate; the pins are the ones `make golden` installs
    let want = json!({"pypower": "PYPOWER 5.1.19", "pandapower": "pandapower 3.5.6"});
    for (committed, c) in
        (CASES.iter().map(|c| (false, c))).chain(COMMITTED.iter().map(|c| (true, c)))
    {
        assert_eq!(golden(committed, c)["tools"], want, "{c}");
    }
}

/// (case, outage, the cause seen): the outage cuts off a bus that has a generator and no reference. ferrofire keeps that island
/// energized on a local reference, pandapower drops every island without an ext_grid, so the dead buses and the worst VM differ.
/// These outages are checked for convergence, for fewer dead buses in ferrofire and for more than one island (the split result); the VM and loading are not compared.
const N1_ISLAND_WITH_GENERATOR: &[(&str, &str, &str)] = &[
    ("case9", "branch-1_1-4", "the reference bus 1 is left alone and the 8 buses with generators 2 and 3 have no reference: ferrofire keeps them, pandapower drops all 8"),
    ("case9", "branch-1_3-6", "bus 3 (a generator) is left on its own: ferrofire keeps it, pandapower has 1 dead bus"),
    ("case9", "branch-1_8-2", "bus 2 (a generator) is left on its own: ferrofire keeps it, pandapower has 1 dead bus"),
    ("case14", "branch-1_7-8", "bus 8 (a generator) is left on its own: ferrofire keeps it, pandapower has 1 dead bus"),
    ("case30", "branch-1_12-13", "bus 13 (a generator) is left on its own: ferrofire keeps it, pandapower has 1 dead bus"),
];

/// Branch outages against pandapower: converged flag, dead buses, worst VM (1e-6 pu) and worst loading (1e-3 percent). Returns the
/// outages that differ. A case in `Q_LIMIT_SET_DIFFERS` has its VM and loading printed but not gated (its slack holds a Q limit
/// in PYPOWER and ferrofire only: case14 loading moves by up to 0.02 percent); an outage in `N1_ISLAND_WITH_GENERATOR` is checked as above.
fn check_n1(committed: bool, c: &str) -> Vec<String> {
    let g = golden(committed, c);
    let s = snapshot_of(&case_of(committed, c));
    let n = analyze::n_minus_1(&s, Duration::from_secs(600), 2);
    let want = g["n1"]
        .as_array()
        .expect("n1 missing: add the case to N1_CASES in tests/golden/gen_analyze.py");
    let branch_rows: Vec<_> = n
        .rows
        .iter()
        .filter(|r| r.kind == analyze::OutageKind::Branch)
        .collect();
    assert_eq!(
        branch_rows.len(),
        want.len(),
        "{c}: one row per in-service branch"
    );
    let mut bad = vec![];
    let mut worst = (0.0f64, 0.0f64);
    for (r, w) in branch_rows.iter().zip(want) {
        let dev = &s.branch_dev[w["branch"].as_u64().unwrap() as usize];
        assert_eq!(&r.element, dev, "{c}: outage order");
        let mut why = vec![];
        let island = N1_ISLAND_WITH_GENERATOR
            .iter()
            .any(|d| (d.0, d.1) == (c, dev.as_str()));
        let loose = Q_LIMIT_SET_DIFFERS.iter().any(|d| d.0 == c);
        if island {
            let dead = w["dead_buses"].as_u64().unwrap();
            if !r.converged || (r.dead_buses as u64) >= dead || dead == 0 || r.islands < 2 {
                why.push(format!(
                    "island outage: converged {}, dead {} vs {dead}, islands {}",
                    r.converged, r.dead_buses, r.islands
                ));
            }
        } else if r.converged != w["converged"].as_bool().unwrap() {
            why.push(format!("converged {} vs {}", r.converged, w["converged"]));
        } else if r.converged {
            if r.dead_buses as u64 != w["dead_buses"].as_u64().unwrap() {
                why.push(format!(
                    "dead buses {} vs {}",
                    r.dead_buses, w["dead_buses"]
                ));
            }
            match (&r.worst_vm, w["worst_vm"].as_array()) {
                (None, None) => {}
                (Some((b, vm)), Some(g)) => {
                    let d = (vm - g[1].as_f64().unwrap()).abs();
                    worst.0 = worst.0.max(d);
                    if !loose && (*b != format!("bus-{}", g[0]) || d >= 1e-6) {
                        why.push(format!("worst vm {b} {vm} vs {g:?}"));
                    }
                }
                (a, b) => why.push(format!("worst vm {a:?} vs {b:?}")),
            }
            match (&r.worst_loading, w["worst_loading"].as_array()) {
                (None, None) => {}
                (Some((b, l)), Some(g)) => {
                    let d = (l - g[1].as_f64().unwrap()).abs();
                    worst.1 = worst.1.max(d);
                    if !loose && (*b != s.branch_dev[g[0].as_u64().unwrap() as usize] || d >= 1e-3)
                    {
                        why.push(format!("worst loading {b} {l} vs {g:?}"));
                    }
                }
                (a, b) => why.push(format!("worst loading {a:?} vs {b:?}")),
            }
        }
        if !why.is_empty() {
            bad.push(format!("{c} {}: {}", r.element, why.join("; ")));
        }
    }
    println!(
        "{c}: {} outages, worst VM {:.2e} pu, worst loading {:.2e} percent, {} differ",
        branch_rows.len(),
        worst.0,
        worst.1,
        bad.len()
    );
    bad
}

// The n1 goldens exist only for the cases in N1_CASES of tests/golden/gen_analyze.py: COMMITTED plus case30. Keep them the same.
#[test]
fn branch_outages_match_pandapower() {
    let bad: Vec<_> = COMMITTED
        .iter()
        .map(|c| (true, c))
        .chain([(false, &"case30")])
        .flat_map(|(committed, c)| check_n1(committed, c))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// kqtm: case14 with Q limits holds its slack at QMIN, so the balancing PG lands on a PV gen. Each solve must start from the
/// schedule, not from the PG the last solve wrote back: every solve gives the same VM and flows as a fresh one. Newton stops at 1e-8 pu
/// from a warm start, so the gate is 1e-6 (the drift was 1e-1 MVA).
#[test]
fn resolving_with_q_limits_does_not_drift() {
    let mut p = Power::new_with(
        case_of(true, "case14"),
        Islands::Fail,
        (false, true),
        &[],
        &[],
    )
    .unwrap();
    let state = |p: &Power| {
        let c = p.snapshot().case;
        let vm = c.bus.iter().map(|b| b[VM]);
        let fl = c.branch.iter().flat_map(|b| [b[PF], b[QF], b[PT], b[QT]]);
        vm.chain(fl).collect::<Vec<f64>>()
    };
    let fresh = state(&p);
    for n in 1..=4 {
        p.solve();
        let worst = (state(&p).iter().zip(&fresh))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-6, "solve {n} moved VM or a flow by {worst:e}");
    }
}
