//! Studio Analyze, power: the base report of a snapshot (limits, loading, losses, violations).
use ferrofire::power::analyze::{self, BusStatus, OutageKind, ViolationKind};
use ferrofire::power::case;
use ferrofire::power::{Islands, Power};
use std::time::Duration;

fn grid(m: &str, islands: Islands) -> Power {
    let mut p =
        Power::new_with(case::parse_m(m).unwrap(), islands, (false, true), &[], &[]).unwrap();
    p.solve();
    p
}

/// Two buses, bus 1 slack. `bus2` is the bus-2 row tail after PD QD, `gen` any extra generator rows, `rate` RATE_A.
fn two_bus(pd: f64, vmin: f64, rate: f64, gens: &str, bus2_type: u8) -> String {
    format!(
        "mpc.baseMVA = 100;\n\
         mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 {vmin};\n 2 {bus2_type} {pd} 0 0 0 1 1 0 13.8 1 1.1 {vmin};\n];\n\
         mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n{gens}];\n\
         mpc.branch = [\n 1 2 0 0.1 0 {rate} 0 0 0 0 1 -360 360;\n];\n"
    )
}

#[test]
fn case9_report_has_every_bus_and_branch_and_balances() {
    let c = case::load_file(std::path::Path::new("tests/golden/committed/case9.py")).unwrap();
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    p.solve();
    let r = analyze::report(&p.snapshot());
    assert!(r.converged);
    assert_eq!((r.buses.len(), r.branches.len()), (9, 9));
    let t = &r.totals;
    assert!((t.gen_mw - t.load_mw - t.loss_mw).abs() < 1e-6, "{t:?}");
    for b in &r.branches {
        let ra = b.rate_a.unwrap();
        assert!((b.loading.unwrap() - 100.0 * b.mva / ra).abs() < 1e-9);
    }
}

#[test]
fn low_voltage_bus_is_a_violation_naming_its_voltage_tag() {
    let p = grid(&two_bus(300.0, 0.95, 0.0, "", 1), Islands::Fail);
    let r = analyze::report(&p.snapshot());
    assert!(r.converged, "{:?}", r.error);
    assert_eq!(r.violations.len(), 1, "{:?}", r.violations);
    let v = &r.violations[0];
    assert_eq!(v.kind, ViolationKind::LowVoltage);
    assert_eq!(v.element, "bus-2");
    assert_eq!(v.tags, ["bus-2.voltage"]);
    assert_eq!(v.limit, 0.95);
    assert!(v.value < 0.95);
    assert_eq!(r.buses[1].status, BusStatus::Low);
    assert_eq!(r.buses[0].status, BusStatus::Ok);
    assert_eq!(r.buses[1].vmin, Some(0.95));
}

#[test]
fn a_high_voltage_bus_is_a_violation_with_the_vmax_limit() {
    // a generator at bus 2 holds 1.08 pu while the limit is lowered to 1.05
    let g = " 2 0 0 1000 -1000 1.08 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n";
    let m = two_bus(0.0, 0.9, 0.0, g, 2).replace("1.1 0.9", "1.05 0.9");
    let r = analyze::report(&grid(&m, Islands::Fail).snapshot());
    assert!(r.converged, "{:?}", r.error);
    assert_eq!(r.violations.len(), 1, "{:?}", r.violations);
    let v = &r.violations[0];
    assert_eq!(v.kind, ViolationKind::HighVoltage);
    assert_eq!((v.element.as_str(), v.limit), ("bus-2", 1.05));
    assert_eq!(r.buses[1].status, BusStatus::High);
}

#[test]
fn overloaded_branch_is_a_thermal_violation() {
    let p = grid(&two_bus(300.0, 0.0, 100.0, "", 1), Islands::Fail);
    let r = analyze::report(&p.snapshot());
    let v = &r.violations[0];
    assert_eq!(v.kind, ViolationKind::Thermal);
    assert_eq!(v.element, "branch-1_1-2");
    assert_eq!(v.tags, ["branch-1_1-2.current", "branch-1_1-2.source_mw"]);
    assert_eq!(v.limit, 100.0);
    assert!((v.value - r.branches[0].loading.unwrap()).abs() < 1e-12);
    assert!(v.value > 100.0);
}

#[test]
fn a_branch_at_its_rating_is_not_a_violation() {
    let p = grid(&two_bus(100.0, 0.0, 1000.0, "", 1), Islands::Fail);
    let r = analyze::report(&p.snapshot());
    assert!(r.violations.is_empty());
    assert!(r.branches[0].loading.unwrap() < 100.0);
}

#[test]
fn a_generator_held_at_its_q_limit_is_a_violation() {
    // PV generator at bus 2 holds 1.0 pu behind x 0.1 with 300 MW load: it needs far more than QMAX 5.
    let g = " 2 0 0 5 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n";
    let r = analyze::report(&grid(&two_bus(300.0, 0.0, 0.0, g, 2), Islands::Fail).snapshot());
    assert!(r.converged, "{:?}", r.error);
    let v = r
        .violations
        .iter()
        .find(|v| v.kind == ViolationKind::QLimit)
        .unwrap();
    assert_eq!(v.element, "generator-1_bus-2");
    assert_eq!(v.tags, ["generator-1_bus-2.mvar"]);
    assert_eq!((v.value, v.limit), (5.0, 5.0));
}

#[test]
fn a_generator_held_at_its_qmin_is_a_violation_at_qmin() {
    // light load and a high set point: the generator must absorb, and QMIN -3 stops it
    let g = " 2 0 0 1000 -3 0.92 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n";
    let r = analyze::report(&grid(&two_bus(0.0, 0.0, 0.0, g, 2), Islands::Fail).snapshot());
    let v = r
        .violations
        .iter()
        .find(|v| v.kind == ViolationKind::QLimit)
        .unwrap();
    assert_eq!((v.value, v.limit), (-3.0, -3.0));
}

#[test]
fn a_generator_with_equal_q_limits_is_not_a_q_violation() {
    let g = " 2 0 0 0 0 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n";
    let r = analyze::report(&grid(&two_bus(0.0, 0.0, 0.0, g, 2), Islands::Fail).snapshot());
    assert!(r.violations.iter().all(|v| v.kind != ViolationKind::QLimit));
}

#[test]
fn a_case_without_limits_has_no_violations() {
    let m = "mpc.baseMVA = 100;\n\
        mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8;\n 2 1 300 0 0 0 1 1 0 13.8;\n];\n\
        mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0;\n];\n\
        mpc.branch = [\n 1 2 0 0.1 0 0 0 0 0 0 1;\n];\n";
    let r = analyze::report(&grid(m, Islands::Fail).snapshot());
    assert!(r.converged);
    assert!(r.violations.is_empty());
    assert!(r
        .buses
        .iter()
        .all(|b| b.status == BusStatus::NoLimit && b.vmin.is_none() && b.vmax.is_none()));
    assert!(r
        .branches
        .iter()
        .all(|b| b.loading.is_none() && b.rate_a.is_none() && b.rate_c.is_none()));
}

const THREE: &str = "mpc.baseMVA = 100;\n\
    mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 3 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n];\n\
    mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
    mpc.branch = [\n 1 2 0 0.1 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.1 0 0 0 0 0 0 BR2 -360 360;\n];\n";

#[test]
fn dead_buses_are_dead_not_low_voltage() {
    let p = grid(&THREE.replace("BR2", "0"), Islands::Deenergize);
    let r = analyze::report(&p.snapshot());
    assert!(r.converged, "{:?}", r.error);
    assert_eq!(r.buses[2].status, BusStatus::Dead);
    assert_eq!(r.buses[2].vm, 0.0);
    assert!(r.violations.iter().all(|v| v.element != "bus-3"));
    // bus 3's 20 MW load is not served, so it is not in the balance
    assert!((r.totals.load_mw - 20.0).abs() < 1e-9);
    assert!(!r.branches[1].on);
}

#[test]
fn a_case_that_does_not_converge_reports_it_and_no_violations() {
    let r = analyze::report(&grid(&two_bus(1e5, 0.95, 100.0, "", 1), Islands::Fail).snapshot());
    assert!(!r.converged);
    assert_eq!(r.error.as_deref(), Some("Power flow did not converge"));
    assert!(r.violations.is_empty());
    assert_eq!(r.buses.len(), 2);
}

#[test]
fn a_split_grid_keeps_the_live_island_numbers() {
    // buses 1-2 | 3-4 once branch 2-3 opens, each side with a generator; bus 5 has no branch, so it is dead
    let m = "mpc.baseMVA = 100;\n\
        mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 3 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 4 2 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 5 1 5 0 0 0 1 1 0 13.8 1 1.1 0.9;\n];\n\
        mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 4 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
        mpc.branch = [\n 1 2 0 0.1 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.1 0 0 0 0 0 0 1 -360 360;\n 3 4 0 0.1 0 0 0 0 0 0 1 -360 360;\n];\n";
    let mut p = grid(m, Islands::Deenergize);
    assert!(!p.snapshot().split);
    let br = p.tag_index("branch-1_2-3.active").unwrap();
    p.set(br, 0.0);
    p.solve();
    let s = p.snapshot();
    assert!(s.split);
    // island 1 is the more loaded side (buses 3-4), so its first row is bus 3
    assert_eq!(s.prefer, Some(2));
    assert_eq!(p.bus_island(2), 1);
    let r = analyze::report(&s);
    assert!(r.converged, "{:?}", r.error);
    for (i, b) in r.buses.iter().enumerate() {
        assert_eq!(
            b.status == BusStatus::Dead,
            p.bus_island(i) == 0,
            "bus {}",
            b.bus
        );
    }
    assert_eq!(r.buses[4].status, BusStatus::Dead);
    assert_ne!(r.buses[3].status, BusStatus::Dead);
}

/// serde_json writes NaN and infinity as `null`, so a plain f64 field must serialize as a number: a bare null is a NaN.
/// Rule: every plain f64 is finite, a dead bus and a branch to it included (VM 0, flows 0). Only Option fields may be null.
fn assert_plain_numbers(r: &analyze::Report) {
    let v = serde_json::to_value(r).unwrap();
    let num = |o: &serde_json::Value, keys: &[&str], what: &str| {
        for k in keys {
            assert!(o[k].is_f64() || o[k].is_i64(), "{what}.{k} = {}", o[k]);
        }
    };
    num(
        &v["totals"],
        &[
            "gen_mw",
            "gen_mvar",
            "load_mw",
            "load_mvar",
            "loss_mw",
            "loss_mvar",
        ],
        "totals",
    );
    for b in v["buses"].as_array().unwrap() {
        num(b, &["vm", "va"], "bus");
    }
    for b in v["branches"].as_array().unwrap() {
        num(b, &["mva", "loss_mw", "loss_mvar"], "branch");
    }
    for x in v["violations"].as_array().unwrap() {
        num(x, &["value", "limit"], "violation");
    }
}

#[test]
fn the_report_serializes_without_nan() {
    // dead bus 3 and a branch out of service; a case that does not converge; a plain solved case
    let dead = grid(&THREE.replace("BR2", "0"), Islands::Deenergize);
    let bad = grid(&two_bus(1e5, 0.95, 100.0, "", 1), Islands::Fail);
    let good = grid(&two_bus(300.0, 0.95, 100.0, "", 1), Islands::Fail);
    for p in [dead, bad, good] {
        assert_plain_numbers(&analyze::report(&p.snapshot()));
    }
}

#[test]
fn the_snapshot_names_devices_as_the_tags_do() {
    let s = grid(&two_bus(10.0, 0.0, 0.0, "", 1), Islands::Fail).snapshot();
    assert_eq!(s.gen_dev, ["generator-1_bus-1"]);
    assert_eq!(s.branch_dev, ["branch-1_1-2"]);
    assert!(!s.deenergize && !s.split && s.prefer.is_none());
}

#[test]
fn a_branch_at_exactly_its_rating_is_not_a_violation() {
    let mut s = grid(&two_bus(100.0, 0.0, 1000.0, "", 1), Islands::Fail).snapshot();
    let mva = analyze::report(&s).branches[0].mva;
    s.case.branch[0][case::RATE_A] = mva;
    let r = analyze::report(&s);
    assert_eq!(r.branches[0].loading, Some(100.0));
    assert!(r.violations.is_empty(), "{:?}", r.violations);
}

#[test]
fn units_that_are_off_or_on_dead_buses_count_for_nothing() {
    // bus 2 holds a unit that is out of service, bus 3 (type 4, dead) a live one; both sit at QMAX 0 with QG 0
    let m = "mpc.baseMVA = 100;\n\
        mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 3 4 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n];\n\
        mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 2 50 0 0 -1000 1 100 0 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 3 40 0 0 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
        mpc.branch = [\n 1 2 0 0.1 0 0 0 0 0 0 1 -360 360;\n];\n";
    let r = analyze::report(&grid(m, Islands::Deenergize).snapshot());
    assert!(r.converged, "{:?}", r.error);
    let t = &r.totals;
    assert!((t.gen_mw - 20.0 - t.loss_mw).abs() < 1e-6, "{t:?}");
    assert!(r.violations.is_empty(), "{:?}", r.violations);
}

const MINUTE: Duration = Duration::from_secs(60);

fn committed(name: &str) -> Power {
    let c = case::load_file(std::path::Path::new(&format!(
        "tests/golden/committed/{name}.py"
    )))
    .unwrap();
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    p.solve();
    p
}

#[test]
fn each_in_service_branch_and_generator_gets_one_row() {
    let s = committed("case14").snapshot();
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    let want: Vec<_> = s.branch_dev.iter().chain(&s.gen_dev[1..]).collect();
    assert_eq!(n.rows.iter().map(|r| &r.element).collect::<Vec<_>>(), want);
    assert_eq!(n.rows.len(), 20 + 4);
    assert_eq!(n.rows[0].kind, OutageKind::Branch);
    assert_eq!(n.rows[20].kind, OutageKind::Generator);
    assert_eq!(
        (n.not_run, n.skipped),
        (0, vec!["generator-1_bus-1 (slack)".to_string()])
    );
    assert!(
        !n.rows[0].converged,
        "case14 loses its slack link and diverges, as in pandapower"
    );
    assert!(n.rows[1..].iter().all(|r| r.converged));
}

#[test]
fn a_generator_outage_changes_the_result() {
    let p = committed("case14");
    let s = p.snapshot();
    let base = analyze::report(&s);
    let base_load = base
        .branches
        .iter()
        .filter_map(|b| b.loading)
        .fold(f64::MIN, f64::max);
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    let g = n
        .rows
        .iter()
        .find(|r| r.kind == OutageKind::Generator)
        .unwrap();
    assert!(g.converged);
    let (_, load) = g.worst_loading.clone().unwrap();
    assert!(
        (load - base_load).abs() > 1e-3,
        "outage loading {load} equals base {base_load}"
    );
}

#[test]
fn out_of_service_elements_get_no_row() {
    let mut s = committed("case14").snapshot();
    s.case.branch[0][case::BR_STATUS] = 0.0;
    s.case.gen[1][case::GEN_STATUS] = 0.0;
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    assert_eq!(n.rows.len(), 19 + 3);
    assert!(n
        .rows
        .iter()
        .all(|r| r.element != "branch-1_1-2" && r.element != "generator-1_bus-2"));
}

#[test]
fn a_radial_branch_outage_shows_dead_buses() {
    // the grid is solved with islands refused; N-1 still de-energizes
    let p = grid(&THREE.replace("BR2", "1"), Islands::Fail);
    let n = analyze::n_minus_1(&p.snapshot(), MINUTE, 1);
    let row = |e: &str| n.rows.iter().find(|r| r.element == e).unwrap();
    let r = row("branch-1_2-3");
    assert!(r.converged);
    assert_eq!(r.dead_buses, 1);
    assert_eq!(row("branch-1_1-2").dead_buses, 2);
    assert!(n.skipped.len() == 1 && n.rows.len() == 2);
}

#[test]
fn a_zero_budget_runs_no_outage_and_counts_them_all() {
    let n = analyze::n_minus_1(&committed("case14").snapshot(), Duration::ZERO, 2);
    assert!(n.rows.is_empty());
    assert_eq!(n.not_run, 24);
}

#[test]
fn n1_loading_uses_rate_c_when_it_is_set() {
    // two parallel branches; branch 1 goes out, branch 2 (RATE_A 100, RATE_C 150) carries 100 MW
    let m = "mpc.baseMVA = 100;\n\
        mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 100 0 0 0 1 1 0 13.8 1 1.1 0.9;\n];\n\
        mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
        mpc.branch = [\n 1 2 0 0.2 0 100 0 150 0 0 1 -360 360;\n 1 2 0 0.2 0 100 0 150 0 0 1 -360 360;\n];\n";
    let mut s = grid(m, Islands::Fail).snapshot();
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    let (name, loading) = n.rows[0].worst_loading.clone().unwrap();
    assert_eq!(
        (n.rows[0].element.as_str(), name.as_str()),
        ("branch-1_1-2", "branch-2_1-2")
    );
    s.case.branch[0][case::BR_STATUS] = 0.0;
    let mva = analyze::report(&s).branches[1].mva;
    assert!(
        (loading - 100.0 * mva / 150.0).abs() < 1e-9,
        "{loading} vs {mva}"
    );
    // no RATE_C: falls back to RATE_A
    s.case.branch[0][case::BR_STATUS] = 1.0;
    s.case.branch[1][case::RATE_C] = 0.0;
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    assert!((n.rows[0].worst_loading.clone().unwrap().1 - 100.0 * mva / 100.0).abs() < 1e-9);
}

#[test]
fn rows_come_back_in_case_order_whatever_the_thread_count() {
    let c = case::load_file(std::path::Path::new("target/golden/case30.py")).unwrap();
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    p.solve();
    let s = p.snapshot();
    let one = analyze::n_minus_1(&s, MINUTE, 1);
    assert_eq!(one.rows.len(), s.branch_dev.len() + s.gen_dev.len() - 1);
    assert_eq!(one.rows, analyze::n_minus_1(&s, MINUTE, 4).rows);
}

#[test]
fn n1_rows_serialize_as_numbers_or_null() {
    let n = analyze::n_minus_1(&committed("case9").snapshot(), MINUTE, 2);
    let v = serde_json::to_value(&n).unwrap();
    assert_eq!(v["rows"][0]["kind"], "branch");
    assert!(v["rows"][0]["worst_vm"][1].is_f64());
    assert!(analyze::free_threads() >= 1);
}

/// `make test-one T=analyze_power ARGS="--ignored --nocapture"`: how long a whole N-1 takes on case300 (needs `make golden`).
#[test]
#[ignore]
fn case300_n1_time() {
    let c = case::load_file(std::path::Path::new("target/golden/case300.py")).unwrap();
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    p.solve();
    let t = std::time::Instant::now();
    let n = analyze::n_minus_1(&p.snapshot(), MINUTE, analyze::free_threads());
    println!(
        "case300 N-1: {} outages in {:.2?} on {} threads, {} not run",
        n.rows.len(),
        t.elapsed(),
        analyze::free_threads(),
        n.not_run
    );
}
