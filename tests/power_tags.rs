//! Every tag of a case, written and read back through the public `Power` interface: a writable tag returns what was
//! written (booleans as 0/1), a read-only tag ignores writes and keeps its value.
use ferrofire::power::case::{load_file, RATE_A, RATE_C};
use ferrofire::power::{Islands, Power};
use std::path::PathBuf;

fn case30() -> ferrofire::power::case::Case {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/golden/case30.py");
    load_file(&p).unwrap_or_else(|e| panic!("{e} (run `make golden` first)"))
}

#[test]
fn writable_tags_read_back_and_read_only_tags_do_not_move() {
    let mut p = Power::new(case30(), Islands::Fail, false, &[1], &[1]).unwrap();
    assert!(
        p.tag_index("load-1_bus-1.mw").is_some() && p.tag_index("shunt-1_bus-1.active").is_some()
    );
    let mut checked = (0, 0);
    for i in 0..p.n_tags() {
        let before = p.get(i);
        for x in [0.0, 1.0] {
            p.set(i, x);
            if p.writable(i) {
                assert_eq!(p.get(i), x, "{} after writing {x}", p.tag_name(i));
                checked.0 += 1;
            } else {
                assert_eq!(p.get(i), before, "{} is read-only", p.tag_name(i));
                checked.1 += 1;
            }
        }
    }
    assert!(checked.0 > 400 && checked.1 > 100, "{checked:?}");
}

#[test]
fn nonzero_is_true_for_binary_fields_and_a_shunt_switched_off_reads_zero() {
    let mut p = Power::new(case30(), Islands::Fail, false, &[], &[]).unwrap();
    let on = p.tag_index("shunt-1_bus-5.active").unwrap();
    let mvar = p.tag_index("shunt-1_bus-5.actual_mvar").unwrap();
    let nominal = p.tag_index("shunt-1_bus-5.nominal_mvar").unwrap();
    let q = p.get(mvar);
    assert!(q != 0.0 && p.get(nominal) == q);
    p.set(on, 7.0);
    assert_eq!(p.get(on), 1.0);
    p.set(on, 0.0);
    assert_eq!((p.get(mvar), p.get(nominal)), (0.0, q));
    let g = p.tag_index("generator-1_bus-2.active").unwrap();
    p.set(g, -3.0);
    assert_eq!(p.get(g), 1.0); // status is stored as 0/1, any nonzero is "in service"
    p.set(g, 0.0);
    assert_eq!(p.get(g), 0.0);
}

#[test]
fn a_branch_rating_write_sets_all_three_rating_columns() {
    let mut p = Power::new(case30(), Islands::Fail, false, &[], &[]).unwrap();
    let i = p.tag_index("branch-1_1-2.mva_max").unwrap();
    p.set(i, 42.0);
    assert!((RATE_A..=RATE_C).all(|c| p.case.branch[0][c] == 42.0));
}

#[test]
fn drive_targets_on_missing_buses_are_refused() {
    let e = |l: &[i64], s: &[i64]| {
        Power::new(case30(), Islands::Fail, false, l, s)
            .err()
            .expect("should fail")
    };
    assert!(e(&[999], &[]).contains("load-1_bus-999: no bus 999"));
    assert!(e(&[], &[998]).contains("shunt-1_bus-998: no bus 998"));
}

const COMMITTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/committed");

fn committed(name: &str) -> ferrofire::power::case::Case {
    load_file(&PathBuf::from(COMMITTED).join(name)).unwrap()
}

fn read(p: &Power, tag: &str) -> f64 {
    p.get(p.tag_index(tag).unwrap_or_else(|| panic!("no tag {tag}")))
}

const FLOWS: [&str; 6] = [
    "current_from",
    "current",
    "source_mw",
    "source_mvar",
    "target_mw",
    "target_mvar",
];

/// What bennu's PyPower provider (fork branch fix/pypower-branch-flows, 4025a43) serves for case9, read from its
/// `elements["branch"]` after the first solve: (branch, source_mw, source_mvar, target_mw, target_mvar, current_from, current).
const BENNU_CASE9: [(&str, [f64; 6]); 9] = [
    (
        "1_1-4",
        [
            71.95470158922198,
            24.068957772759347,
            -71.95470158922198,
            -20.753044538740294,
            126.972776065124,
            126.97277606512398,
        ],
    ),
    (
        "1_4-5",
        [
            30.728280279736847,
            -0.5858508226421099,
            -30.554685558054484,
            -13.687950499421412,
            52.109545188635764,
            57.43786370015164,
        ],
    ),
    (
        "1_5-6",
        [
            -59.445314441944795,
            -16.312049500578674,
            60.893865832766615,
            -12.427469531088287,
            105.7517057510359,
            103.6552573173918,
        ],
    ),
    (
        "1_3-6",
        [
            85.0,
            -3.649025534209892,
            -84.99999999999999,
            7.8906783511965894,
            142.37673475730546,
            142.37673475730546,
        ],
    ),
    (
        "1_6-7",
        [
            24.10613416723336,
            4.5367911798919645,
            -24.01064777894155,
            -24.400762440777317,
            40.9112314498663,
            58.122815395201016,
        ],
    ),
    (
        "1_7-8",
        [
            -75.98935222105757,
            -10.599237559222669,
            76.49556434279413,
            0.25623946972220907,
            130.26768597410307,
            128.50465553941376,
        ],
    ),
    (
        "1_8-2",
        [
            -162.9999999999997,
            2.276189879408285,
            162.9999999999997,
            14.460119531125681,
            273.848342724594,
            273.8483427245939,
        ],
    ),
    (
        "1_8-9",
        [
            86.50443565720312,
            -2.532429349130213,
            -84.0398868653504,
            -14.281982987799221,
            145.379969140309,
            148.9685342987595,
        ],
    ),
    (
        "1_9-4",
        [
            -40.960113134644175,
            -35.718017012198594,
            41.22642130948189,
            21.33889536138412,
            94.97201333896346,
            78.70826662275842,
        ],
    ),
];

#[test]
fn branch_flows_match_bennu_on_case9() {
    let p = Power::new(committed("case9.py"), Islands::Fail, false, &[], &[]).unwrap();
    for (br, want) in BENNU_CASE9 {
        // bennu's order: source_mw, source_mvar, target_mw, target_mvar, current_from, current
        for (field, w) in [
            "source_mw",
            "source_mvar",
            "target_mw",
            "target_mvar",
            "current_from",
            "current",
        ]
        .into_iter()
        .zip(want)
        {
            let got = read(&p, &format!("branch-{br}.{field}"));
            assert!(
                (got - w).abs() <= 1e-9 * w.abs().max(1.0),
                "{br}.{field}: {got} vs {w}"
            );
        }
    }
}

#[test]
fn branch_flow_tags_follow_the_other_branch_fields_and_ignore_writes() {
    let mut p = Power::new(committed("case9.py"), Islands::Fail, false, &[], &[]).unwrap();
    let names: Vec<_> = (0..p.n_tags()).map(|i| p.tag_name(i).to_string()).collect();
    let at = names
        .iter()
        .position(|n| n == "branch-1_1-4.active")
        .unwrap();
    assert_eq!(
        &names[at + 1..at + 7],
        FLOWS.map(|f| format!("branch-1_1-4.{f}"))
    );
    for f in FLOWS {
        let i = p.tag_index(&format!("branch-1_1-4.{f}")).unwrap();
        let before = p.get(i);
        assert!(!p.writable(i));
        p.set(i, 5.0);
        p.solve();
        assert!((p.get(i) - before).abs() < 1e-6, "{f}"); // the re-solve moves it a little, the write does not
    }
}

#[test]
fn an_out_of_service_branch_reads_zero_and_the_others_stay_live() {
    // case9 does not converge with a line out of service, case14 does
    let mut p = Power::new(committed("case14.py"), Islands::Fail, false, &[], &[]).unwrap();
    // case14 has base kV 0 on every bus: no voltage, so no amps (bennu reads 0 there too)
    assert!(read(&p, "branch-1_9-10.source_mw") != 0.0);
    assert_eq!(read(&p, "branch-1_9-10.current"), 0.0);
    let t = p.tag_index("branch-1_9-10.active").unwrap();
    p.set(t, 0.0);
    // zero at once, before the next solve
    assert!(FLOWS
        .iter()
        .all(|f| read(&p, &format!("branch-1_9-10.{f}")) == 0.0));
    p.solve();
    assert!(!p.alert);
    assert!(FLOWS
        .iter()
        .all(|f| read(&p, &format!("branch-1_9-10.{f}")) == 0.0));
    assert!(read(&p, "branch-1_1-2.source_mw") != 0.0);
}

#[test]
fn a_failed_solve_keeps_the_last_good_flows_and_a_failed_first_solve_reads_zero() {
    let mut p = Power::new(committed("case9.py"), Islands::Fail, false, &[], &[]).unwrap();
    let live: Vec<f64> = FLOWS
        .iter()
        .map(|f| read(&p, &format!("branch-1_4-5.{f}")))
        .collect();
    let t = p.tag_index("branch-1_1-4.active").unwrap();
    p.set(t, 0.0);
    p.solve();
    assert!(p.alert);
    let kept: Vec<f64> = FLOWS
        .iter()
        .map(|f| read(&p, &format!("branch-1_4-5.{f}")))
        .collect();
    assert_eq!(kept, live);
    assert!(FLOWS
        .iter()
        .all(|f| read(&p, &format!("branch-1_1-4.{f}")) == 0.0));
    // first solve fails: nothing was ever solved
    let mut c = committed("case9.py");
    c.branch[0][ferrofire::power::case::BR_STATUS] = 0.0;
    let p = Power::new(c, Islands::Fail, false, &[], &[]).unwrap();
    assert!(p.alert);
    assert!(FLOWS
        .iter()
        .all(|f| read(&p, &format!("branch-1_4-5.{f}")) == 0.0));
}

#[test]
fn branch_current_follows_the_solve_not_a_write_to_a_bus_voltage_or_base_kv() {
    let mut p = Power::new(committed("case9.py"), Islands::Fail, false, &[], &[]).unwrap();
    let amps = |p: &Power| {
        (
            read(p, "branch-1_1-4.current_from"),
            read(p, "branch-1_1-4.current"),
        )
    };
    let before = amps(&p);
    for (tag, x) in [
        ("bus-1.voltage", 2.0),
        ("bus-4.voltage", 2.0),
        ("bus-1.base_kv", 1.0),
        ("bus-4.base_kv", 1.0),
    ] {
        let i = p.tag_index(tag).unwrap();
        p.set(i, x);
    }
    // the flows are still those of the last solve, so the amps are too
    assert_eq!(amps(&p), before);
}

#[test]
fn the_dc_fallback_serves_mw_flows_but_no_amps() {
    let mut p = Power::new(committed("case9.py"), Islands::Fail, true, &[], &[]).unwrap();
    let load = p.tag_index("load-1_bus-5.mw").unwrap();
    p.set(load, 1e6); // absurd load: Newton diverges and the DC solution is published
    p.solve();
    assert!(p.alert);
    assert!(read(&p, "branch-1_4-5.source_mw") != 0.0);
    // a DC result has no volts and no vars: an amps figure from it would only look real
    assert_eq!(read(&p, "branch-1_4-5.current_from"), 0.0);
    assert_eq!(read(&p, "branch-1_4-5.current"), 0.0);
}

#[test]
fn a_branch_with_a_dangling_end_loads_with_the_alert_up_and_reads_zero() {
    let mut c = committed("case9.py");
    c.branch[0][ferrofire::power::case::F_BUS] = 99.0;
    let p = Power::new(c, Islands::Fail, true, &[], &[]).unwrap();
    assert!(p.alert);
    assert!(FLOWS
        .iter()
        .all(|f| read(&p, &format!("branch-1_99-4.{f}")) == 0.0));
}
