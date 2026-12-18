//! DC sensitivity factors (`ptdf::Dc`) against PYPOWER 5.1.19 makePTDF and makeLODF. The goldens come from `tests/golden/gen_ptdf.py`:
//! `make golden` writes all six cases to target/golden, `make golden-analyze-committed` the two offline ones to tests/golden/committed.
//! A missing golden is a failure, not a skip.
use ferrofire::power::case::*;
use ferrofire::power::pf;
use ferrofire::power::ptdf::dc_factors;
use serde_json::Value;
use std::path::PathBuf;

const CASES: [&str; 6] = ["case9", "case14", "case30", "case57", "case118", "case300"];
const COMMITTED: [&str; 2] = ["case9", "case14"];
/// Gates: 10x the largest difference measured over CASES, floor 1e-9.
const PTDF_GATE: f64 = 1e-9; // measured 2.4e-13 (case300), 10x is under the floor
const LODF_GATE: f64 = 1e-9; // measured 1.1e-13 (case300), 10x is under the floor
/// The DC estimate against a DC re-solve, in MW: the bound of the plan, not a measured gate.
const RESOLVE_GATE: f64 = 1e-8; // measured 8.9e-12 (case300)

fn dir(committed: bool) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if committed {
        root.join("tests/golden/committed")
    } else {
        root.join("target/golden")
    }
}
fn golden(committed: bool, c: &str) -> Value {
    let p = dir(committed).join(format!("ptdf_{c}.json"));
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
/// Every case: the six in target/golden, then the two committed ones.
fn all() -> impl Iterator<Item = (bool, &'static str)> {
    (CASES.iter().map(|c| (false, *c))).chain(COMMITTED.iter().map(|c| (true, *c)))
}
fn bus_row(case: &Case, n: u64) -> usize {
    case.bus
        .iter()
        .position(|b| b[BUS_I] == n as f64)
        .unwrap_or_else(|| panic!("no bus {n}"))
}
fn branch_row(case: &Case, f: f64, t: f64) -> usize {
    case.branch
        .iter()
        .position(|b| b[F_BUS] == f && b[T_BUS] == t)
        .unwrap_or_else(|| panic!("no branch {f}-{t}"))
}
fn rows(g: &Value, k: &str) -> Vec<u64> {
    g[k].as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap())
        .collect()
}
/// The golden's branch rows and bus rows, as case rows.
fn golden_rows(case: &Case, g: &Value) -> (Vec<usize>, Vec<usize>) {
    let br = rows(g, "branches").iter().map(|&r| r as usize).collect();
    let bus = rows(g, "buses").iter().map(|&n| bus_row(case, n)).collect();
    (br, bus)
}

/// Largest |ferrofire - PYPOWER| over the PTDF of one case.
fn ptdf_spread(committed: bool, c: &str) -> f64 {
    let (case, g) = (case_of(committed, c), golden(committed, c));
    let dc = dc_factors(&case).unwrap();
    let (br, bus) = golden_rows(&case, &g);
    assert_eq!(
        dc.slack,
        bus_row(&case, g["slack"].as_u64().unwrap()),
        "{c}: slack"
    );
    assert_eq!(dc.branches().collect::<Vec<_>>(), br, "{c}: branches");
    let mut worst = 0.0f64;
    for (i, &l) in br.iter().enumerate() {
        for (j, &b) in bus.iter().enumerate() {
            let want = g["ptdf"][i][j].as_f64().unwrap();
            let got = dc
                .ptdf(l, b)
                .unwrap_or_else(|| panic!("{c}: no PTDF at ({l}, {b})"));
            worst = worst.max((got - want).abs());
        }
    }
    worst
}

#[test]
fn ptdf_matches_pypower() {
    for (k, c) in all() {
        let s = ptdf_spread(k, c);
        eprintln!("ptdf {c} committed={k}: {s:e}");
        assert!(s <= PTDF_GATE, "{c}: PTDF off by {s:e}");
    }
}

/// Largest |ferrofire - PYPOWER| over the finite LODF of one case; a null entry must be `None` and the other way round.
fn lodf_spread(committed: bool, c: &str) -> f64 {
    let (case, g) = (case_of(committed, c), golden(committed, c));
    let dc = dc_factors(&case).unwrap();
    let (br, _) = golden_rows(&case, &g);
    let mut worst = 0.0f64;
    for (i, &l) in br.iter().enumerate() {
        for (j, &k) in br.iter().enumerate() {
            match (dc.lodf(l, k), g["lodf"][i][j].as_f64()) {
                (Some(got), Some(want)) => worst = worst.max((got - want).abs()),
                (None, None) => {}
                (got, want) => panic!("{c}: LODF ({l}, {k}) is {got:?}, PYPOWER {want:?}"),
            }
        }
    }
    worst
}

#[test]
fn lodf_matches_pypower() {
    for (k, c) in all() {
        let s = lodf_spread(k, c);
        eprintln!("lodf {c} committed={k}: {s:e}");
        assert!(s <= LODF_GATE, "{c}: LODF off by {s:e}");
    }
}

fn dc_flows(case: &Case) -> Vec<f64> {
    let o = pf::Opts {
        dc: true,
        ..Default::default()
    };
    let s = pf::runpf(case, &o).unwrap();
    s.case.branch.iter().map(|b| b[PF]).collect()
}

#[test]
fn lodf_equals_a_dc_resolve_with_the_branch_out() {
    for c in CASES {
        let case = case_of(false, c);
        let dc = dc_factors(&case).unwrap();
        let base = dc_flows(&case);
        // every 10th outage on the two big cases, so the test stays fast in a debug build
        let step = if matches!(c, "case118" | "case300") {
            10
        } else {
            1
        };
        let mut worst = 0.0f64;
        let outages: Vec<usize> = dc
            .branches()
            .filter(|&k| k % step == 0 && dc.splits(k) == Some(false))
            .collect();
        assert!(!outages.is_empty(), "{c}: no outage checked");
        for &k in &outages {
            let mut out = case.clone();
            out.branch[k][BR_STATUS] = 0.0;
            let after = dc_flows(&out);
            for l in dc.branches().filter(|&l| l != k) {
                let est = base[l] + dc.lodf(l, k).unwrap() * base[k];
                worst = worst.max((est - after[l]).abs());
            }
        }
        eprintln!("resolve {c}: {} outages, {worst:e} MW", outages.len());
        assert!(worst <= RESOLVE_GATE, "{c}: off by {worst:e} MW");
    }
}

#[test]
fn the_slack_column_is_zero_and_a_bridge_splits() {
    let case = case_of(true, "case9");
    let dc = dc_factors(&case).unwrap();
    assert_eq!(dc.slack, bus_row(&case, 1));
    assert_eq!(dc.branches().count(), case.branch.len());
    for l in dc.branches() {
        assert_eq!(dc.ptdf(l, dc.slack), Some(0.0), "branch row {l}");
    }
    let step_up = branch_row(&case, 1.0, 4.0);
    assert_eq!(dc.splits(step_up), Some(true));
    for l in dc.branches() {
        assert_eq!(dc.lodf(l, step_up), None, "branch row {l}");
    }
    let line = branch_row(&case, 4.0, 5.0);
    assert_eq!(dc.splits(line), Some(false));
    assert_eq!(dc.lodf(line, line), Some(-1.0));
}

#[test]
fn only_the_reference_island_has_factors() {
    let mut case = case_of(true, "case9");
    let (r45, r56) = (branch_row(&case, 4.0, 5.0), branch_row(&case, 5.0, 6.0));
    case.branch[r45][BR_STATUS] = 0.0;
    case.branch[r56][BR_STATUS] = 0.0;
    let dc = dc_factors(&case).unwrap();
    let b5 = bus_row(&case, 5);
    let line = branch_row(&case, 6.0, 7.0);
    for l in 0..case.branch.len() {
        assert_eq!(dc.ptdf(l, b5), None, "bus 5, branch row {l}");
    }
    for b in 0..case.bus.len() {
        assert_eq!(dc.ptdf(r45, b), None, "branch 4-5, bus row {b}");
    }
    assert_eq!(dc.splits(r45), None);
    assert_eq!(dc.lodf(r45, line), None);
    assert_eq!(dc.lodf(line, r45), None);
    let island: Vec<usize> = dc.branches().collect();
    assert_eq!(island.len(), case.branch.len() - 2);
    assert!(!island.contains(&r45) && !island.contains(&r56));
    for &l in &island {
        for b in (0..case.bus.len()).filter(|&b| b != b5) {
            assert!(dc.ptdf(l, b).is_some(), "branch row {l}, bus row {b}");
        }
    }
    // without 4-5 and 5-6 the island is a tree: every branch in it is a bridge
    assert_eq!(dc.splits(line), Some(true));
}
