//! The IEEE 9-bus grid as a block diagram (plan task 4). Needs target/golden/case9.py from `make golden`.
use ferrofire::model::diagram::{import::import_case, to_yaml, Param};
use ferrofire::model::{Model, Value};
use ferrofire::power::{case, Islands, Power};

fn case9() -> case::Case {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden/case9.py");
    case::load_file(&p).unwrap()
}
fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}

#[test]
fn case9_import_matches_golden() {
    let d = import_case(&case9());
    let m = Model::load(&to_yaml(&d)).unwrap();
    let p = Power::new(case9(), Islands::Fail, false, &[], &[]).unwrap();
    for i in 1..=9 {
        for (f, tol) in [("voltage", 1e-4), ("angle", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let want = p.get(p.tag_index(&tag).unwrap());
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
}

#[test]
fn case9_import_has_a_breaker_per_branch_and_a_grid_layout() {
    let d = import_case(&case9());
    let count = |ty: &str| d.blocks.iter().filter(|b| b.ty == ty).count();
    assert_eq!(
        (
            count("bus"),
            count("line"),
            count("generator"),
            count("load")
        ),
        (9, 9, 3, 3)
    );
    assert_eq!(count("breaker"), 9);
    assert!(d.blocks.iter().all(|b| b.at.is_some()));
    assert!(d.blocks.iter().any(|b| b.id == "line_4_5"));
}

#[test]
fn transformers_and_repeats_are_imported() {
    let mut c = case9();
    c.branch[0][case::TAP] = 1.05;
    c.branch.push(c.branch[1]);
    c.gen[0][case::GEN_STATUS] = 0.0;
    let d = import_case(&c);
    let ids: Vec<_> = d.blocks.iter().map(|b| b.id.as_str()).collect();
    assert!(ids.contains(&"transformer_1_4") && ids.contains(&"line_4_5_2"));
    assert!(ids.contains(&"breaker_4_5_2") && !ids.contains(&"gen_1"));
    assert!(Model::load(&to_yaml(&d)).is_ok());
}

#[test]
fn import_case_subcommand_prints_a_loadable_diagram() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden/case9.py");
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .arg("import-case")
        .arg(&p)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(Model::load(&String::from_utf8(o.stdout).unwrap()).is_ok());
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["import-case", "nope.py"])
        .output()
        .unwrap();
    assert!(!o.status.success());
}

// ---- task 7: data/models/ieee9.yaml, the grid with governors and AGC ---------------------------------------------------

const MODEL: &str = include_str!("../data/models/ieee9.yaml");

fn step(m: &mut Model, seconds: f64) {
    (0..(seconds / 0.1).round() as usize).for_each(|_| m.step(0.1));
}
fn trip(m: &mut Model, branch: &str) {
    m.apply_writes(&[(format!("{branch}.active"), Value::Binary(false))]);
}

#[test]
fn ieee9_steady_state_matches_case9() {
    let mut m = Model::load(MODEL).unwrap();
    let p = Power::new(case9(), Islands::Fail, false, &[], &[]).unwrap();
    for i in 1..=9 {
        for (f, tol) in [("voltage", 1e-4), ("angle", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let want = p.get(p.tag_index(&tag).unwrap());
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
    for _ in 0..100 {
        m.step(0.1);
        assert!(analog(&m, "freq.df_hz").abs() < 1e-4);
    }
    assert!(analog(&m, "agc.z").abs() < 1e-3);
}

#[test]
fn ieee9_gen3_trip() {
    let mut m = Model::load(MODEL).unwrap();
    step(&mut m, 1.0);
    trip(&mut m, "branch-1_3-6");
    let mut low: f64 = 60.0;
    for _ in 0..50 {
        m.step(0.1);
        low = low.min(analog(&m, "freq.hz"));
    }
    assert!(low < 59.9, "{low}");
    step(&mut m, 120.0);
    assert!((analog(&m, "freq.hz") - 60.0).abs() < 0.01);
}

fn assert_finite(m: &Model) {
    m.tags().for_each(|t| {
        if let Some(Value::Analog(x)) = m.get(t.0) {
            assert!(x.is_finite(), "{}: {x}", t.0);
        }
    })
}

fn peek(m: &Model, n: &str) -> f64 {
    m.peek(n).unwrap_or_else(|| panic!("no symbol {n}"))
}

#[test]
fn islanding_the_slack_keeps_the_load_island_up() {
    let mut m = Model::load(MODEL).unwrap();
    step(&mut m, 1.0);
    trip(&mut m, "branch-1_1-4");
    let (mut low, mut high): (f64, f64) = (60.0, 60.0);
    for _ in 0..50 {
        m.step(0.1);
        assert_finite(&m);
        low = low.min(analog(&m, "freq.hz"));
        high = high.max(peek(&m, "gen_1.hz"));
    }
    assert!(low < 59.9, "{low}");
    // islands call 6: the slack's bus stays energized in its own island, unloaded, so its unit speeds up
    assert!(high > 60.0, "{high}");
    assert!(analog(&m, "bus-1.voltage") > 0.9);
    for i in 2..=9 {
        // sags with the slack's 71.6 MW gone (bus 9 reads 0.88, bus 4 0.90): energized, not dark
        assert!(analog(&m, &format!("bus-{i}.voltage")) > 0.85, "bus {i}");
    }
    // unit 1 sits in island 2 and delivers nothing
    assert_eq!(analog(&m, "generator-1_bus-1.mw"), 0.0);
    assert!(analog(&m, "bus-2.gen_mw") > 0.0 && analog(&m, "bus-3.gen_mw") > 0.0);
    // the internal island symbols: the load island is 1, the slack's is 2, and none is ever published
    let isl = |n: &str| m.peek(n).unwrap();
    assert_eq!(isl("bus-1.island"), 2.0);
    assert!((2..=9).all(|i| isl(&format!("bus-{i}.island")) == 1.0));
    assert_eq!(isl("generator-1_bus-1.island"), 2.0);
    assert_eq!(isl("generator-1_bus-2.island"), 1.0);
    assert!(m.snapshot().iter().all(|(n, _)| !n.ends_with(".island")));
    step(&mut m, 120.0);
    assert!((analog(&m, "freq.hz") - 60.0).abs() < 0.01);
    // the governor unloads unit 1 and it settles above 60 under droop
    let g1 = peek(&m, "gen_1.hz");
    step(&mut m, 20.0);
    let later = peek(&m, "gen_1.hz");
    assert!(g1 > 60.0 && (later - g1).abs() < 1e-3, "{g1} then {later}");
}

#[test]
fn tripping_every_generator_leaves_no_nan() {
    let mut m = Model::load(MODEL).unwrap();
    step(&mut m, 1.0);
    for b in ["branch-1_1-4", "branch-1_3-6", "branch-1_8-2"] {
        trip(&mut m, b);
    }
    for _ in 0..300 {
        m.step(0.1);
        assert_finite(&m);
    }
}

#[test]
fn ieee9_step_fits_dt() {
    let mut m = Model::load(MODEL).unwrap();
    let t = std::time::Instant::now();
    step(&mut m, 100.0);
    let el = t.elapsed();
    println!("mean step {:?}", el / 1000);
    assert!(el.as_secs_f64() < 1000.0 * 0.1);
}

#[test]
fn warnings_flag_what_the_import_drops() {
    use ferrofire::model::diagram::import::warnings;
    let mut c = case9();
    assert!(warnings(&c).is_empty());
    // carried over now: bus shunts, a transformer's charging b and a baseMVA other than 100
    c.bus[8][case::BS] = 19.0;
    c.branch[1][case::TAP] = 1.05;
    c.branch[1][case::BR_B] = 0.1;
    c.base_mva = 50.0;
    assert!(warnings(&c).is_empty());
    c.gen[0][case::GEN_STATUS] = 0.0;
    c.branch[0][case::BR_STATUS] = 0.0;
    assert_eq!(warnings(&c).len(), 2);
    c.bus[7][case::BUS_TYPE] = case::NONE;
    assert_eq!(warnings(&c).len(), 3);
}

#[test]
fn import_case_subcommand_warns_on_stderr() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let src = std::fs::read_to_string(dir.join("../../golden/case9.py"))
        .or_else(|_| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden/case9.py"),
            )
        })
        .unwrap();
    let p = dir.join("case9-offline-branch.py");
    // branch 9-4 out of service
    std::fs::write(
        &p,
        src.replace(
            "0.176, 250, 250, 250, 0, 0, 1,",
            "0.176, 250, 250, 250, 0, 0, 0,",
        ),
    )
    .unwrap();
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .arg("import-case")
        .arg(&p)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(String::from_utf8(o.stderr)
        .unwrap()
        .contains("offline branch"));
}

/// The diagram's solved voltages and angles against the solver on `want`, at the golden tolerances.
fn assert_import_solves_like(imported: &case::Case, want: &case::Case, tol: (f64, f64)) {
    let m = Model::load(&to_yaml(&import_case(imported))).unwrap();
    let p = Power::new(want.clone(), Islands::Fail, false, &[], &[]).unwrap();
    for b in &want.bus {
        let i = b[case::BUS_I] as i64;
        for (f, tol) in [("voltage", tol.0), ("angle", tol.1)] {
            let tag = format!("bus-{i}.{f}");
            let w = p.get(p.tag_index(&tag).unwrap());
            assert!((analog(&m, &tag) - w).abs() < tol, "{tag}");
        }
    }
}

#[test]
fn bus_shunts_are_carried_over_case14_matches_pypower_with_its_shunt() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden");
    let c = case::load_file(&root.join("case14.py")).unwrap();
    assert!(
        c.bus.iter().any(|b| b[case::BS] != 0.0),
        "case14 has a shunt"
    );
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("case14.json")).unwrap()).unwrap();
    let m = Model::load(&to_yaml(&import_case(&c))).unwrap();
    for i in 1..=14 {
        for (f, key, tol) in [("voltage", "VM", 1e-4), ("angle", "VA", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let want = golden[key][i - 1].as_f64().unwrap();
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
}

#[test]
fn a_transformers_charging_b_is_carried_over() {
    let mut c = case9();
    c.branch[1][case::TAP] = 1.05;
    c.branch[1][case::BR_B] = -0.2;
    let with_b = import_case(&c);
    assert!(with_b.blocks.iter().any(|b| b.id == "transformer_4_5"));
    assert_import_solves_like(&c, &c, (1e-6, 1e-4));
    // and it matters: dropping b moves a voltage by more than the tolerance
    let mut nob = c.clone();
    nob.branch[1][case::BR_B] = 0.0;
    let p = Power::new(nob, Islands::Fail, false, &[], &[]).unwrap();
    let m = Model::load(&to_yaml(&with_b)).unwrap();
    let d = (analog(&m, "bus-5.voltage") - p.get(p.tag_index("bus-5.voltage").unwrap())).abs();
    assert!(d > 1e-3, "{d}");
}

#[test]
fn a_base_mva_other_than_100_is_rescaled_exactly() {
    let c9 = case9();
    // the same network written on a 50 MVA base: per-unit impedances halve, susceptances double
    let mut c = c9.clone();
    c.base_mva = 50.0;
    for b in &mut c.branch {
        b[case::BR_R] *= 0.5;
        b[case::BR_X] *= 0.5;
        b[case::BR_B] *= 2.0;
    }
    assert_import_solves_like(&c, &c, (1e-6, 1e-4));
    assert_import_solves_like(&c, &c9, (1e-6, 1e-4));
    // and the imported diagram matches the committed PYPOWER result for case9, not only our own solver
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed/case9.json");
    let g: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root).unwrap()).unwrap();
    let m = Model::load(&to_yaml(&import_case(&c))).unwrap();
    for i in 1..=9 {
        for (f, key, tol) in [("voltage", "VM", 1e-4), ("angle", "VA", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let want = g[key][i - 1].as_f64().unwrap();
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
    let d = import_case(&c);
    let l = d.blocks.iter().find(|b| b.id == "line_4_5").unwrap();
    let r = match l.params["r"] {
        ferrofire::model::diagram::Param::Num(r) => r,
        _ => panic!(),
    };
    assert!((r - 0.017).abs() < 1e-12, "{r}");
}

fn start_va(c: &case::Case, bus: i64) -> Option<f64> {
    use ferrofire::model::diagram::Param;
    let d = import_case(c);
    let b = d
        .blocks
        .iter()
        .find(|b| b.id == format!("bus_{bus}"))
        .unwrap();
    match b.params.get("va") {
        Some(Param::Num(x)) => Some(*x),
        _ => None,
    }
}

#[test]
fn start_angles_follow_the_transformer_shifts_down_from_the_slack() {
    let mut c = case9();
    c.branch[0][case::SHIFT] = 30.0; // 1-4
    c.branch[3][case::SHIFT] = 30.0; // 3-6: bus 3 leads bus 6 by 30
    assert_eq!(start_va(&c, 1), None, "the slack keeps its own angle (0)");
    assert_eq!(start_va(&c, 4), Some(-30.0));
    assert_eq!(start_va(&c, 5), Some(-30.0));
    assert_eq!(start_va(&c, 9), Some(-30.0));
    assert_eq!(start_va(&c, 6), Some(-30.0));
    assert_eq!(
        start_va(&c, 3),
        None,
        "reached backwards from bus 6: -30 + 30 = 0, the default"
    );
    assert_eq!(start_va(&c, 7), Some(-30.0));
}

#[test]
fn start_angles_are_left_alone_without_shifts_or_with_the_cases_own_angles() {
    let mut c = case9();
    assert_eq!(start_va(&c, 4), None);
    c.branch[0][case::SHIFT] = 30.0;
    c.bus[4][case::VA] = -3.0;
    assert_eq!(
        start_va(&c, 4),
        None,
        "a case with its own angles keeps them"
    );
    assert_eq!(start_va(&c, 5), Some(-3.0));
    c.branch[0][case::BR_STATUS] = 0.0; // the shifted branch is out of service
    c.bus[4][case::VA] = 0.0;
    assert_eq!(start_va(&c, 4), None);
}

/// The diagram's branch p_from and q_from against the power-flow solver's own branch flows (PF, QF) on case 9 with taps,
/// shifts and charging, so a second copy of the pi-model equations cannot drift from the solver.
#[test]
fn branch_flow_ports_match_the_solver_with_taps_shifts_and_charging() {
    use ferrofire::model::diagram::{Block, Param, Wire};
    let mut c = case9();
    for (r, tap, shift, b) in [
        (0, 1.04, 5.0, 0.0),
        (3, 0.97, -7.0, 0.1),
        (5, 1.0, 0.0, 0.2),
    ] {
        c.branch[r][case::TAP] = tap;
        c.branch[r][case::SHIFT] = shift;
        c.branch[r][case::BR_B] = b;
    }
    let want = ferrofire::power::pf::runpf(&c, &Default::default())
        .unwrap()
        .case;
    let mut d = import_case(&c);
    let br: Vec<String> = d
        .blocks
        .iter()
        .filter(|b| b.ty == "line" || b.ty == "transformer")
        .map(|b| b.id.clone())
        .collect();
    assert_eq!(br.len(), 9);
    for id in &br {
        for port in ["p_from", "q_from"] {
            let out = format!("out_{id}_{port}");
            d.blocks.push(Block {
                id: out.clone(),
                ty: "output".into(),
                params: [("tag".to_string(), Param::Text(format!("{port}.{id}")))].into(),
                at: None,
                disabled: false,
                within: None,
            });
            d.wires.push(Wire {
                from: format!("{id}.{port}"),
                to: format!("{out}.in"),
            });
        }
    }
    let m = Model::load(&to_yaml(&d)).unwrap();
    for (r, br) in want.branch.iter().enumerate() {
        let (f, t) = (br[0] as i64, br[1] as i64);
        let id = if c.branch[r][case::TAP] != 0.0 {
            "transformer"
        } else {
            "line"
        };
        for (port, col) in [("p_from", case::PF), ("q_from", case::QF)] {
            let tag = format!("{port}.{id}_{f}_{t}");
            assert!((analog(&m, &tag) - br[col]).abs() < 1e-4, "{tag}");
        }
    }
}

#[test]
fn import_case_writes_the_cost() {
    let p =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed/case9.py");
    let d = import_case(&case::load_file(&p).unwrap());
    let g = d.blocks.iter().find(|b| b.id == "gen_1").unwrap();
    assert_eq!(
        g.params.get("cost"),
        Some(&ferrofire::model::diagram::Param::List(vec![
            0.11, 5.0, 150.0
        ]))
    );
}

#[test]
fn padded_cost_rows_and_zero_pmax_are_imported() {
    let mut c = case9();
    // MATPOWER pads a short row with zeros: NCOST 2 stays [c1, c0]
    c.gencost[0] = vec![2.0, 0.0, 0.0, 2.0, 24.0, -403.0, 0.0, 0.0, 0.0];
    c.gen[1][case::PMAX] = 0.0;
    let d = import_case(&c);
    let p = |id: &str, k: &str| {
        let b = d.blocks.iter().find(|b| b.id == id).unwrap();
        b.params.get(k).cloned()
    };
    assert_eq!(p("gen_1", "cost"), Some(Param::List(vec![24.0, -403.0])));
    assert_eq!(p("gen_2", "pmax"), Some(Param::Num(0.0)));
}

/// data/models/soap.yaml, as committed, against PYPOWER on case300 (the same bus, gen and branch rows as the SOAP range's
/// case300.py), shunts and transformer charging included: every voltage, angle and from-end branch flow at the start.
#[test]
fn soap_model_matches_pypower_case300() {
    use ferrofire::model::diagram::{self, Block, Wire};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden");
    let c = case::load_file(&root.join("case300.py")).unwrap();
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("case300.json")).unwrap()).unwrap();
    let want = |key: &str, i: usize| golden[key][i].as_f64().unwrap();
    let mut d = diagram::parse(include_str!("../data/models/soap.yaml")).unwrap();
    let br: Vec<String> = (d.blocks.iter())
        .filter(|b| b.ty == "line" || b.ty == "transformer")
        .map(|b| b.id.clone())
        .collect();
    for id in &br {
        for port in ["p_from", "q_from"] {
            let out = format!("out_{port}_{id}");
            d.blocks.push(Block {
                id: out.clone(),
                ty: "output".into(),
                params: [("tag".to_string(), Param::Text(format!("{port}.{id}")))].into(),
                at: None,
                disabled: false,
                within: None,
            });
            d.wires.push(Wire {
                from: format!("{id}.{port}"),
                to: format!("{out}.in"),
            });
        }
    }
    let m = Model::load(&to_yaml(&d)).unwrap();
    let mut bad = vec![];
    let mut check = |tag: String, want: f64, tol: f64| {
        let got = analog(&m, &tag);
        if (got - want).abs() >= tol {
            bad.push(format!("{tag}: {got} vs {want}"));
        }
    };
    assert_eq!((c.bus.len(), c.branch.len(), br.len()), (300, 411, 411));
    for (i, b) in c.bus.iter().enumerate() {
        let n = b[case::BUS_I] as i64;
        check(format!("bus-{n}.voltage"), want("VM", i), 1e-4);
        check(format!("bus-{n}.angle"), want("VA", i), 1e-3);
    }
    let mut seen = std::collections::HashMap::new();
    for (r, row) in c.branch.iter().enumerate() {
        let (f, t) = (row[case::F_BUS] as i64, row[case::T_BUS] as i64);
        let kind = if row[case::TAP] != 0.0 || row[case::SHIFT] != 0.0 {
            "transformer"
        } else {
            "line"
        };
        let k = seen.entry((f, t)).and_modify(|k| *k += 1).or_insert(1);
        let id = match *k {
            1 => format!("{kind}_{f}_{t}"),
            k => format!("{kind}_{f}_{t}_{k}"),
        };
        check(format!("p_from.{id}"), want("PF", r), 1e-2);
        check(format!("q_from.{id}"), want("QF", r), 1e-2);
    }
    assert!(
        bad.is_empty(),
        "{} off: {:?}",
        bad.len(),
        &bad[..bad.len().min(20)]
    );
}
