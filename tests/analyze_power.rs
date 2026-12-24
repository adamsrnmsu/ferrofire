//! Studio Analyze, power: the base report of a snapshot (limits, loading, losses, violations).
use ferrofire::model::Model;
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
/// For a test that compares results, not speed: a loaded host must not turn a slow run into a different row count.
const SLOW_HOST: Duration = Duration::from_secs(600);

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
fn the_loss_of_the_last_unit_is_a_dead_grid_only_with_blackout() {
    let run = |mode| {
        let mut p = grid(&THREE.replace("BR2", "1"), mode);
        p.set(p.tag_index("generator-1_bus-1.active").unwrap(), 0.0);
        p.solve();
        analyze::report(&p.snapshot())
    };
    let r = run(Islands::Blackout);
    assert!(r.converged && r.error.is_none(), "{:?}", r.error);
    assert!(r.buses.iter().all(|b| b.status == BusStatus::Dead));
    assert!(r.violations.is_empty() && r.totals.load_mw == 0.0);
    assert!(!run(Islands::Deenergize).converged);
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
    // fxst: every outage solve is deterministic (the snapshot is read-only, no state is shared), so the only way this
    // failed was the budget running out on a loaded host. Check that first, and give a slow host room.
    let one = analyze::n_minus_1(&s, SLOW_HOST, 1);
    assert_eq!(one.not_run, 0, "budget ran out: the host is too loaded");
    assert_eq!(one.rows.len(), s.branch_dev.len() + s.gen_dev.len() - 1);
    let four = analyze::n_minus_1(&s, SLOW_HOST, 4);
    assert_eq!(four.not_run, 0, "budget ran out: the host is too loaded");
    assert_eq!(one.rows, four.rows);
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
#[ignore = "manual measurement: make golden, then make test-one T=analyze_power ARGS=\"-- --ignored --nocapture\""]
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

/// Bus 1 slack, bus 2 a load, bus 3 a generator that has no reference of its own when a branch opens.
const SPLIT: &str = "mpc.baseMVA = 100;\n\
    mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 20 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 3 2 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n];\n\
    mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 3 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
    mpc.branch = [\n 1 2 0 0.1 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.1 0 0 0 0 0 0 1 -360 360;\n];\n";

#[test]
fn an_outage_that_splits_off_a_generator_counts_two_islands() {
    let n = analyze::n_minus_1(&grid(SPLIT, Islands::Fail).snapshot(), MINUTE, 1);
    let row = |e: &str| n.rows.iter().find(|r| r.element == e).unwrap();
    for e in ["branch-1_1-2", "branch-1_2-3"] {
        assert!(row(e).converged, "{e}");
        assert_eq!((row(e).dead_buses, row(e).islands), (0, 2), "{e}");
    }
    // a generator outage leaves the grid whole, and an outage that only kills a bus keeps one island
    assert_eq!(row("generator-1_bus-3").islands, 1);
    let r = grid(&THREE.replace("BR2", "1"), Islands::Fail);
    let n = analyze::n_minus_1(&r.snapshot(), MINUTE, 1);
    assert_eq!(n.rows.iter().map(|r| r.islands).collect::<Vec<_>>(), [1, 1]);
}

#[test]
fn a_row_that_did_not_converge_has_no_islands() {
    let n = analyze::n_minus_1(&committed("case14").snapshot(), MINUTE, 1);
    assert!(!n.rows[0].converged);
    assert_eq!(n.rows[0].islands, 0);
    assert_eq!(n.rows[1].islands, 1);
}

/// Two parallel branches 1-2 (x 0.2 each) feed bus 2, which sits below its 0.99 limit; bus 3 hangs off bus 2, has no load and no limit.
const PARALLEL: &str = "mpc.baseMVA = 100;\n\
    mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.99;\n 2 1 200 0 0 0 1 1 0 13.8 1 1.1 0.99;\n 3 1 0 0 0 0 1 1 0 13.8 1 0 0;\n];\n\
    mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
    mpc.branch = [\n 1 2 0 0.2 0 0 0 0 0 0 1 -360 360;\n 1 2 0 0.2 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.1 0 0 0 0 0 0 1 -360 360;\n];\n";

#[test]
fn new_violations_leave_out_what_the_base_case_already_has() {
    let n = analyze::n_minus_1(&grid(PARALLEL, Islands::Fail).snapshot(), MINUTE, 1);
    let row = |e: &str| n.rows.iter().find(|r| r.element == e).unwrap();
    // base: bus 2 is low. One parallel branch out makes it lower: still one violation, and it is worse.
    let r = row("branch-1_1-2");
    assert_eq!((r.violations, r.new_violations), (1, 1));
    // the dead end bus 3 goes dark: bus 2 is as low as before, so nothing is new
    let r = row("branch-1_2-3");
    assert_eq!((r.dead_buses, r.violations, r.new_violations), (1, 1, 0));
}

/// Two buses, bus 1 slack, a `load` MW at bus 2 and two parallel branches (`x1`, `x2`) that both have RATE_A `ra` and RATE_C `rc`.
fn parallel(load: f64, x1: f64, x2: f64, ra: f64, rc: f64) -> String {
    format!(
        "mpc.baseMVA = 100;\n\
         mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0;\n 2 1 {load} 0 0 0 1 1 0 13.8 1 1.1 0;\n];\n\
         mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
         mpc.branch = [\n 1 2 0 {x1} 0 {ra} 0 {rc} 0 0 1 -360 360;\n 1 2 0 {x2} 0 {ra} 0 {rc} 0 0 1 -360 360;\n];\n"
    )
}

#[test]
fn an_outage_that_makes_a_violation_in_a_clean_base_counts_it_as_new() {
    // each branch carries 75 MW of a 150 MW load: no violation; with one out, the other carries all of it
    let s = grid(&parallel(150.0, 0.1, 0.1, 100.0, 0.0), Islands::Fail).snapshot();
    assert!(analyze::report(&s).violations.is_empty());
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    assert_eq!(n.rows.len(), 2);
    for r in &n.rows {
        assert!(r.violations > 0, "{r:?}");
        assert_eq!(r.new_violations, r.violations, "{r:?}");
    }
}

#[test]
fn a_base_violation_that_an_outage_carries_over_is_not_new_and_a_bus_not_in_the_base_is_counted() {
    let n = analyze::n_minus_1(&committed("case14").snapshot(), MINUTE, 1);
    assert!(n.rows.iter().all(|r| r.new_violations <= r.violations));
    assert!(
        n.rows.iter().any(|r| r.violations > r.new_violations),
        "case14 has base violations that carry into its rows"
    );
}

#[test]
fn a_thermal_violation_compares_the_flow_in_mva_when_the_ratings_differ() {
    // branch 2 carries about 140 MVA in the base (140 % of RATE_A 100) and about 200 MVA with branch 1 out (133 % of RATE_C 150):
    // the percent is lower, the flow is higher, so it is new
    let s = grid(&parallel(200.0, 0.07, 0.03, 100.0, 150.0), Islands::Fail).snapshot();
    let base = analyze::report(&s);
    let (was, now) = (base.branches[1].loading.unwrap(), 100.0 * 200.0 / 150.0);
    assert!(was > now, "{was} {now}");
    assert!(base
        .violations
        .iter()
        .any(|v| v.element == base.branches[1].device));
    let n = analyze::n_minus_1(&s, MINUTE, 1);
    assert_eq!(
        (n.rows[0].violations, n.rows[0].new_violations),
        (1, 1),
        "{n:?}"
    );
    // branch 2 out: branch 1 goes from about 60 MVA to 200: also new
    assert_eq!(n.rows[1].new_violations, 1, "{n:?}");
}

/// Bus 1 slack at `v1`, gen 2 on bus 2 (Vg 1, Q -5..5) behind a strong branch to bus 1 and a weak one to bus 3, bus 3 a strong
/// source at `v3`. In the base gen 2 sits at the Q limit that the strong branch pulls it to; with that branch out it hits the other.
fn q_pair(v1: f64, v3: f64) -> String {
    format!(
        "mpc.baseMVA = 100;\n\
         mpc.bus = [\n 1 3 0 0 0 0 1 {v1} 0 13.8 1 1.2 0.8;\n 2 2 0 0 0 0 1 1 0 13.8 1 1.2 0.8;\n 3 2 0 0 0 0 1 {v3} 0 13.8 1 1.2 0.8;\n];\n\
         mpc.gen = [\n 1 0 0 1000 -1000 {v1} 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 2 0 0 5 -5 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n 3 0 0 1000 -1000 {v3} 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
         mpc.branch = [\n 1 2 0 0.02 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.1 0 0 0 0 0 0 1 -360 360;\n];\n"
    )
}

#[test]
fn a_q_limit_on_the_other_side_is_new_and_on_the_same_side_is_not() {
    for (v1, v3, base_at) in [(1.1, 0.9, -5.0), (0.9, 1.1, 5.0)] {
        let s = grid(&q_pair(v1, v3), Islands::Fail).snapshot();
        let base = analyze::report(&s);
        let q = |vs: &[analyze::Violation]| {
            vs.iter()
                .find(|v| v.kind == ViolationKind::QLimit && v.element.contains("2"))
                .map(|v| v.value)
        };
        assert_eq!(q(&base.violations), Some(base_at), "{v1} {v3}");
        let n = analyze::n_minus_1(&s, MINUTE, 1);
        // branch 1-2 out: gen 2 is pulled the other way, to the other limit: new
        assert_eq!(n.rows[0].new_violations, 1, "{v1} {v3} {n:?}");
        // branch 2-3 out: gen 2 stays at the same limit as in the base: not new
        assert_eq!(n.rows[1].violations, 1, "{v1} {v3} {n:?}");
        assert_eq!(n.rows[1].new_violations, 0, "{v1} {v3} {n:?}");
    }
}

/// Bus 1 slack at 1 pu, bus 2 a 20 MW load, bus 3 a 40 MW load at the end of a long branch. `lim` is the VMIN of bus 1 and 2
/// (VMAX 1.1); bus 3 has no limit when `lim3` is 0.
fn limits(lim: f64, lim3: f64) -> String {
    let (hi3, lo3) = if lim3 > 0.0 { (1.1, lim3) } else { (0.0, 0.0) };
    format!(
        "mpc.baseMVA = 100;\n\
         mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 {lim};\n 2 1 20 0 0 0 1 1 0 13.8 1 1.1 {lim};\n 3 1 40 0 0 0 1 1 0 13.8 1 {hi3} {lo3};\n];\n\
         mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
         mpc.branch = [\n 1 2 0 0.05 0 0 0 0 0 0 1 -360 360;\n 1 2 0 0.05 0 0 0 0 0 0 1 -360 360;\n 2 3 0 0.2 0 0 0 0 0 0 1 -360 360;\n];\n"
    )
}

#[test]
fn worst_vm_is_the_bus_with_the_least_margin_to_its_limits() {
    let outage = |m: String| {
        let n = analyze::n_minus_1(&grid(&m, Islands::Fail).snapshot(), MINUTE, 1);
        n.rows[0].worst_vm.clone().unwrap()
    };
    // bus 3 is the farthest from 1 pu but has no limit; bus 1 holds 1 pu (margin 0.1), bus 2 sags (margin below 0.1)
    assert_eq!(outage(limits(0.9, 0.0)).0, "bus-2");
    // with a limit on bus 3 as well it has the least margin
    assert_eq!(outage(limits(0.9, 0.9)).0, "bus-3");
    // no bus has a limit: the bus farthest from 1 pu
    let none = limits(0.0, 0.0).replace(" 1.1 0;", " 0 0;");
    assert_eq!(outage(none).0, "bus-3");
}

#[test]
fn totals_count_the_bus_shunts_and_balance() {
    // bus 2 has a 10 MW conductance and a 20 MVAr capacitor at 1 pu
    let m = two_bus(100.0, 0.9, 0.0, "", 1).replace(" 2 1 100 0 0 0 1 1", " 2 1 100 0 10 20 1 1");
    let r = analyze::report(&grid(&m, Islands::Fail).snapshot());
    assert!(r.converged, "{:?}", r.error);
    let t = &r.totals;
    assert!(t.shunt_mw > 9.0 && t.shunt_mw < 10.5, "{t:?}");
    assert!(t.shunt_mvar < -18.0, "a capacitor gives Mvar: {t:?}");
    assert!(
        (t.gen_mw - t.load_mw - t.loss_mw - t.shunt_mw).abs() < 1e-6,
        "{t:?}"
    );
    assert!(
        (t.gen_mvar - t.load_mvar - t.loss_mvar - t.shunt_mvar).abs() < 1e-6,
        "{t:?}"
    );
}

#[test]
fn a_dead_bus_shunt_counts_for_nothing() {
    let m = THREE
        .replace("BR2", "0")
        .replace(" 3 1 20 0 0 0", " 3 1 20 0 5 0");
    let r = analyze::report(&grid(&m, Islands::Deenergize).snapshot());
    assert_eq!(r.totals.shunt_mw, 0.0);
}

// ---- scenarios: a copy of the live model with writes, solved next to the base ----

fn case9() -> case::Case {
    case::load_file(std::path::Path::new("tests/golden/committed/case9.py")).unwrap()
}

/// Solve an edited raw case on its own (islands de-energized, as a scenario does) and report it.
fn direct(c: case::Case) -> analyze::Report {
    let mut p = Power::new_with(c, Islands::Deenergize, (false, true), &[], &[]).unwrap();
    p.solve();
    analyze::report(&p.snapshot())
}

fn scen(p: &Power, writes: &[(&str, f64)]) -> (analyze::Report, analyze::Report) {
    let w: Vec<_> = writes
        .iter()
        .map(|(t, x)| (p.tag_index(t).unwrap(), *x))
        .collect();
    let (b, s) = p.scenario(&w);
    (analyze::report(&b), analyze::report(&s))
}

fn same(a: &analyze::Report, b: &analyze::Report) {
    assert!(a.converged && b.converged, "{:?} {:?}", a.error, b.error);
    for (x, y) in a.buses.iter().zip(&b.buses) {
        assert!((x.vm - y.vm).abs() < 1e-6, "{x:?} {y:?}");
    }
    for (x, y) in a.branches.iter().zip(&b.branches) {
        assert!((x.mva - y.mva).abs() < 1e-4, "{x:?} {y:?}");
    }
    let key = |r: &analyze::Report| -> Vec<_> {
        r.violations
            .iter()
            .map(|v| (v.kind, v.element.clone()))
            .collect()
    };
    assert_eq!(key(a), key(b));
}

#[test]
fn a_branch_outage_scenario_matches_a_direct_solve_of_the_edited_case() {
    let mut c = case9();
    c.branch[1][case::BR_STATUS] = 0.0;
    let (_, s) = scen(&committed("case9"), &[("branch-1_4-5.active", 0.0)]);
    same(&s, &direct(c));
}

#[test]
fn a_generator_out_scenario_matches_a_direct_solve() {
    let mut c = case9();
    c.gen[1][case::GEN_STATUS] = 0.0;
    let (_, s) = scen(&committed("case9"), &[("generator-1_bus-2.active", 0.0)]);
    same(&s, &direct(c));
}

#[test]
fn setpoint_and_load_writes_match_a_direct_solve() {
    let mut c = case9();
    c.gen[2][case::VG] = 1.04;
    c.bus[4][case::PD] = 150.0;
    let w = [
        ("generator-1_bus-3.voltage", 1.04),
        ("bus-5.load_mw", 150.0),
    ];
    let (_, s) = scen(&committed("case9"), &w);
    same(&s, &direct(c));
}

#[test]
fn load_growth_matches_a_direct_solve() {
    let mut c = case9();
    c.bus.iter_mut().for_each(|b| {
        b[case::PD] *= 1.2;
        b[case::QD] *= 1.2;
    });
    let (_, mut e) = committed("case9").scenario(&[]);
    analyze::scale_loads(&mut e, 1.2);
    same(&analyze::report(&e), &direct(c));
}

#[test]
fn a_scenario_leaves_the_live_power_model_as_it_was() {
    let p = committed("case9");
    let tags = ["branch-1_4-5.active", "bus-5.load_mw"];
    let ix: Vec<_> = tags.iter().map(|t| p.tag_index(t).unwrap()).collect();
    let was: Vec<_> = ix.iter().map(|&i| p.get(i)).collect();
    let (b0, g0, r0) = {
        let s = p.snapshot().case;
        (s.bus, s.gen, s.branch)
    };
    p.scenario(&[(ix[0], 0.0), (ix[1], 150.0)]);
    let s = p.snapshot().case;
    assert_eq!((s.bus, s.gen, s.branch), (b0, g0, r0));
    assert_eq!(ix.iter().map(|&i| p.get(i)).collect::<Vec<_>>(), was);
}

#[test]
fn a_ramped_generator_write_takes_its_end_value_at_once() {
    let mut p = committed("case9");
    p.enable_ramp(Some(1.0), &[]).unwrap();
    let before = p.snapshot().case.gen[1][case::PG];
    let i = p.tag_index("generator-1_bus-2.mw").unwrap();
    let (_, e) = p.scenario(&[(i, 50.0)]);
    assert_eq!(e.case.gen[1][case::PG], 50.0);
    assert_eq!(p.snapshot().case.gen[1][case::PG], before);
}

#[test]
fn scenario_snapshots_de_energize_like_n1() {
    let p = grid(&THREE.replace("BR2", "1"), Islands::Fail);
    let i = p.tag_index("branch-1_2-3.active").unwrap();
    let (b, e) = p.scenario(&[(i, 0.0)]);
    assert!(b.deenergize && e.deenergize);
    let r = analyze::report(&e);
    assert!(r.converged, "{:?}", r.error);
    assert_eq!(r.buses[2].status, BusStatus::Dead);
}

#[test]
fn delta_is_scenario_less_base_field_by_field() {
    let p = committed("case9");
    let base_load = p.get(p.tag_index("bus-5.load_mw").unwrap());
    let (b, s) = scen(&p, &[("bus-5.load_mw", base_load + 50.0)]);
    let d = analyze::delta(&b, &s).unwrap();
    for ((d, b), s) in d.buses.iter().zip(&b.buses).zip(&s.buses) {
        assert_eq!((d.vm, d.va), (s.vm - b.vm, s.va - b.va));
    }
    for ((d, b), s) in d.branches.iter().zip(&b.branches).zip(&s.branches) {
        assert_eq!((d.mva, d.loss_mw), (s.mva - b.mva, s.loss_mw - b.loss_mw));
        assert_eq!(d.loading, Some(s.loading.unwrap() - b.loading.unwrap()));
    }
    assert!(d.buses[4].vm < 0.0);
    assert!((d.totals.load_mw - 50.0).abs() < 1e-9);
    assert!(d.totals.loss_mw > 0.0);
    let q = grid(&two_bus(100.0, 0.95, 0.0, "", 1), Islands::Fail);
    let (b, mut e) = q.scenario(&[]);
    analyze::scale_loads(&mut e, 1.1);
    let d = analyze::delta(&analyze::report(&b), &analyze::report(&e)).unwrap();
    assert_eq!(d.branches[0].loading, None);
}

#[test]
fn delta_subtracts_every_total() {
    let m = "mpc.baseMVA = 100;\n\
        mpc.bus = [\n 1 3 0 0 0 0 1 1 0 13.8 1 1.1 0.9;\n 2 1 50 20 5 10 1 1 0 13.8 1 1.1 0.9;\n];\n\
        mpc.gen = [\n 1 0 0 1000 -1000 1 100 1 1000 0 0 0 0 0 0 0 0 0 0 0 0;\n];\n\
        mpc.branch = [\n 1 2 0.01 0.1 0 0 0 0 0 0 1 -360 360;\n];\n";
    let (b, mut e) = grid(m, Islands::Fail).scenario(&[]);
    analyze::scale_loads(&mut e, 1.2);
    let (b, s) = (analyze::report(&b), analyze::report(&e));
    let (d, bt, st) = (analyze::delta(&b, &s).unwrap().totals, &b.totals, &s.totals);
    let want = [
        (d.gen_mw, st.gen_mw - bt.gen_mw),
        (d.gen_mvar, st.gen_mvar - bt.gen_mvar),
        (d.load_mw, st.load_mw - bt.load_mw),
        (d.load_mvar, st.load_mvar - bt.load_mvar),
        (d.loss_mw, st.loss_mw - bt.loss_mw),
        (d.loss_mvar, st.loss_mvar - bt.loss_mvar),
        (d.shunt_mw, st.shunt_mw - bt.shunt_mw),
        (d.shunt_mvar, st.shunt_mvar - bt.shunt_mvar),
    ];
    for (got, w) in want {
        assert!(w != 0.0 && got == w, "{got} {w}");
    }
}

#[test]
fn delta_lists_added_and_removed_violations() {
    let run = |pd: f64, k: f64| {
        let (b, mut e) = grid(&two_bus(pd, 0.95, 0.0, "", 1), Islands::Fail).scenario(&[]);
        analyze::scale_loads(&mut e, k);
        analyze::delta(&analyze::report(&b), &analyze::report(&e)).unwrap()
    };
    let d = run(300.0, 0.5);
    assert!(d.added.is_empty());
    assert_eq!(d.removed.len(), 1);
    assert_eq!(d.removed[0].kind, ViolationKind::LowVoltage);
    assert_eq!(d.removed[0].element, "bus-2");
    let d = run(100.0, 3.0);
    assert!(d.removed.is_empty());
    assert_eq!(d.added.len(), 1);
    assert_eq!(d.added[0].kind, ViolationKind::LowVoltage);
    assert_eq!(d.added[0].element, "bus-2");
}

#[test]
fn no_delta_when_a_side_does_not_converge() {
    let (b, mut e) = grid(&two_bus(300.0, 0.95, 0.0, "", 1), Islands::Fail).scenario(&[]);
    analyze::scale_loads(&mut e, 100.0);
    let (b, s) = (analyze::report(&b), analyze::report(&e));
    assert!(b.converged && !s.converged);
    assert!(analyze::delta(&b, &s).is_none());
    assert!(analyze::delta(&s, &b).is_none());
}

#[test]
fn pool_runs_every_index_once_in_order() {
    let r = analyze::pool(20, Duration::from_secs(10), 4, |i| i * 2);
    assert_eq!(r, (0..20).map(|i| (i, i * 2)).collect::<Vec<_>>());
}

#[test]
fn pool_with_no_budget_runs_nothing() {
    assert!(analyze::pool(20, Duration::ZERO, 4, |i| i).is_empty());
}

fn sc_model(block: &str) -> Result<Model, String> {
    let case = "tests/golden/committed/case14.py";
    Model::load(&format!(
        "version: 1\ndt: 0.1\npower:\n  case: {case}\n  short_circuit:\n{block}"
    ))
}

#[test]
fn short_circuit_overrides_are_checked() {
    let ok = [
        "    grid: {s_sc_mva: 5000, rx: 0, x0x: 2.0, r0x0: 0}\n",
        "    gens: {generator-1_bus-2: {xdss: 0.15, rdss: 0, sn_mva: 250, cos_phi: 1}}\n",
        "    branches: {branch-1_1-2: {r0: 0, x0: 0.3, b0: -0.1}, branch-1_4-7: {vector_group: Dyn, sn_mva: 200}}\n",
        "    branches: {branch-1_1-2: {r0: 0.1, x0: 0}}\n",
    ];
    for b in ok {
        assert!(sc_model(b).is_ok(), "{b}: {:?}", sc_model(b).err());
    }
    let bad = [
        (
            "    gens: {generator-9_bus-9: {xdss: 0.1}}\n",
            "generator-9_bus-9",
        ),
        ("    branches: {branch-1_9-9: {r0: 0.1}}\n", "branch-1_9-9"),
        (
            "    branches: {branch-1_1-2: {vector_group: Dyn}}\n",
            "vector_group",
        ),
        ("    branches: {branch-1_1-2: {sn_mva: 5}}\n", "sn_mva"),
        ("    branches: {branch-1_4-7: {r0: 0.1}}\n", "r0"),
        ("    branches: {branch-1_4-7: {x0: 0.1}}\n", "x0"),
        ("    branches: {branch-1_4-7: {b0: 0.1}}\n", "b0"),
        ("    gens: {generator-1_bus-2: {cos_phi: 1.5}}\n", "cos_phi"),
        ("    gens: {generator-1_bus-2: {cos_phi: 0}}\n", "cos_phi"),
        ("    gens: {generator-1_bus-2: {xdss: 0}}\n", "xdss"),
        ("    gens: {generator-1_bus-2: {rdss: -1}}\n", "rdss"),
        ("    gens: {generator-1_bus-2: {sn_mva: 0}}\n", "sn_mva"),
        ("    grid: {s_sc_mva: 0}\n", "s_sc_mva"),
        ("    grid: {rx: -1}\n", "grid rx"),
        ("    grid: {x0x: 0}\n", "x0x"),
        ("    grid: {r0x0: -1}\n", "r0x0"),
        ("    grid: {rx: .nan}\n", "grid rx"),
        ("    branches: {branch-1_1-2: {r0: 0, x0: 0}}\n", "both 0"),
        ("    branches: {branch-1_7-9: {x0: 0}}\n", "both 0"),
        ("    branches: {branch-1_1-2: {r0: -1}}\n", "r0"),
        ("    branches: {branch-1_1-2: {x0: -1}}\n", "x0"),
        ("    branches: {branch-1_1-2: {b0: .inf}}\n", "b0"),
        ("    branches: {branch-1_4-7: {sn_mva: 0}}\n", "sn_mva"),
        ("    grid: {typo: 1}\n", "typo"),
        ("    typo: {}\n", "typo"),
    ];
    for (b, what) in bad {
        let e = sc_model(b).err().unwrap_or_else(|| panic!("{b} loaded"));
        assert!(e.contains(what), "{b}: {e}");
        if !b.contains("typo") {
            assert!(e.starts_with("power.short_circuit:"), "{b}: {e}");
        }
    }
}

#[test]
fn a_feeder_refuses_short_circuit() {
    let f = "tests/fixtures/feeder/ieee13.feeder.json";
    let e = Model::load(&format!(
        "version: 1\ndt: 0.1\npower:\n  feeder: {f}\n  short_circuit: {{grid: {{rx: 0.1}}}}\n"
    ))
    .err()
    .unwrap();
    assert_eq!(e, "power.short_circuit does not apply to a feeder");
}
