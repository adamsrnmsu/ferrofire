//! Studio Analyze, power: fix suggestions solved on a copy of the live model.
use ferrofire::power::analyze::{self, Violation, ViolationKind};
use ferrofire::power::case::{
    self, BranchRow, Case, GenRow, BR_STATUS, BUS_I, BUS_TYPE, F_BUS, GEN_BUS, GEN_STATUS, PD, PF,
    PG, PMAX, PMIN, QMAX, QMIN, RATE_A, REF, T_BUS, VM, VMAX, VMIN,
};
use ferrofire::power::fixes::{self, Fix, FixClass, FixEdit, Fixes, Problem, MIN_RELIEF, NEAREST};
use ferrofire::power::ptdf::dc_factors;
use ferrofire::power::{Islands, Power};
use std::time::Duration;

const BUDGET: Duration = Duration::from_secs(60);
/// How far past its solved VM a test moves a bus limit.
const LOW: f64 = 0.005;

fn load(name: &str) -> Case {
    case::load_file(std::path::Path::new(&format!(
        "tests/golden/committed/{name}.py"
    )))
    .unwrap()
}

fn power(c: Case, writes: &[(&str, f64)]) -> Power {
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    for (t, x) in writes {
        p.set(p.tag_index(t).unwrap(), *x);
    }
    p.solve();
    p
}

fn row(c: &Case, bus: i64) -> usize {
    c.bus.iter().position(|b| b[BUS_I] as i64 == bus).unwrap()
}

/// `name` with every VMAX at least 1.1 pu (case14 has high voltages).
fn wide(name: &str) -> Case {
    let mut c = load(name);
    c.bus.iter_mut().for_each(|b| b[VMAX] = b[VMAX].max(1.1));
    c
}

/// `name` after `writes`, every VMAX at least 1.1 pu, and bus `bus`'s limit set `by` pu from its solved VM: VMIN above it when
/// `by` > 0, else VMAX below it.
fn squeezed(name: &str, bus: i64, by: f64, writes: &[(&str, f64)]) -> Power {
    let mut c = wide(name);
    let r = row(&c, bus);
    let vm = power(c.clone(), writes).case.bus[r][VM];
    c.bus[r][if by > 0.0 { VMIN } else { VMAX }] = vm + by;
    power(c, writes)
}

/// The base report's first violation, checked to be `(kind, element)`.
fn first(p: &Power, kind: ViolationKind, element: &str) -> Violation {
    let r = analyze::report(&p.snapshot());
    let v = r.violations[0].clone();
    assert_eq!(
        (v.kind, v.element.as_str()),
        (kind, element),
        "{:?}",
        r.violations
    );
    v
}

fn suggest(p: &Power) -> Fixes {
    fixes::suggest(p, &[], BUDGET, 2)
}

fn writes(f: &Fix, tag: &str) -> Option<f64> {
    f.edits.iter().find(|e| e.tag == tag).map(|e| e.value)
}

fn value(p: &Power, tag: &str) -> f64 {
    p.get(p.tag_index(tag).unwrap())
}

fn is(f: &Fix, v: &Violation) -> bool {
    f.removes
        .iter()
        .any(|r| (r.kind, &r.element) == (v.kind, &v.element))
}

fn target(l: &fixes::FixList) -> &Violation {
    match &l.problem {
        Problem::Violation { violation } => violation,
        p => panic!("{p:?}"),
    }
}

#[test]
fn nearest_counts_branches_from_a_bus() {
    let c = load("case9");
    let got: Vec<(i64, usize)> = fixes::nearest(&c, row(&c, 5))
        .into_iter()
        .map(|(r, d)| (c.bus[r][BUS_I] as i64, d))
        .collect();
    let want = [
        (5, 0),
        (4, 1),
        (6, 1),
        (1, 2),
        (3, 2),
        (7, 2),
        (9, 2),
        (8, 3),
        (2, 4),
    ];
    assert_eq!(got, want);
}

fn fix(class: FixClass, removes: usize, size: f64, action: &str, edit: f64) -> Fix {
    let v = Violation {
        kind: ViolationKind::LowVoltage,
        element: "bus-5".into(),
        value: 0.9,
        limit: 0.95,
        tags: vec![],
    };
    Fix {
        class,
        action: action.into(),
        size,
        edits: vec![FixEdit {
            tag: "bus-5.load_mw".into(),
            value: edit,
        }],
        removes: vec![v; removes],
        violations: 0,
        worst_vm: None,
        worst_loading: None,
    }
}

#[test]
fn rank_orders_by_removed_then_class_then_size() {
    use FixClass::*;
    let mut f = vec![
        fix(Switching, 1, 1.0, "c", 1.0),
        fix(Setpoint, 1, 0.02, "d", 2.0),
        fix(Setpoint, 1, 0.01, "b", 3.0),
        fix(Shed, 1, 0.5, "e", 4.0),
        fix(Setpoint, 1, 0.01, "c", 3.0), // the edits of "b" again
        fix(Shed, 2, 5.0, "a", 5.0),
        fix(Setpoint, 1, 0.01, "a", 6.0),
        fix(Redispatch, 1, 0.1, "f", 7.0),
    ];
    fixes::rank(&mut f);
    let got: Vec<&str> = f.iter().map(|f| f.action.as_str()).collect();
    assert_eq!(got, ["a", "a", "b", "d", "c"]);
    assert_eq!(f[0].class, Shed);
    assert_eq!(f[1].edits[0].value, 6.0);
}

#[test]
fn low_voltage_on_case9_gets_a_setpoint_first() {
    let p = squeezed("case9", 5, LOW, &[]);
    let v = first(&p, ViolationKind::LowVoltage, "bus-5");
    let r = suggest(&p);
    assert!(r.converged);
    assert_eq!(r.not_run, 0);
    assert_eq!(r.lists.len(), 1);
    assert_eq!(target(&r.lists[0]), &v);
    let f = &r.lists[0].fixes;
    assert!(!f.is_empty());
    assert_eq!(f[0].class, FixClass::Setpoint);
    assert!(f.iter().all(|f| is(f, &v)), "{f:?}");
}

#[test]
fn every_fix_clears_its_problem_through_the_scenario_path() {
    let p = squeezed("case9", 5, LOW, &[]);
    let v = first(&p, ViolationKind::LowVoltage, "bus-5");
    let base = analyze::report(&p.scenario(&[]).1);
    let r = suggest(&p);
    for f in &r.lists[0].fixes {
        let w: Vec<(usize, f64)> = (f.edits.iter())
            .map(|e| (p.tag_index(&e.tag).unwrap(), e.value))
            .collect();
        let s = analyze::report(&p.scenario(&w).1);
        assert!(s.converged, "{f:?}");
        assert!(!s
            .violations
            .iter()
            .any(|x| (x.kind, &x.element) == (v.kind, &v.element)));
        for x in &s.violations {
            assert!(base
                .violations
                .iter()
                .any(|b| (b.kind, &b.element) == (x.kind, &x.element)));
        }
        assert_eq!(f.violations, s.violations.len());
        assert_eq!(
            f.worst_vm.as_ref().map(|w| &w.0),
            Some(&"bus-5".to_string()),
            "{f:?}"
        );
        let (dev, l) = f.worst_loading.clone().unwrap();
        let most = s
            .branches
            .iter()
            .map(|b| b.loading.unwrap())
            .fold(0.0, f64::max);
        assert_eq!((dev.is_empty(), l), (false, most));
    }
}

#[test]
fn high_voltage_never_sheds_and_an_empty_bus_never_sheds() {
    for (bus, by) in [(5, -LOW), (4, LOW)] {
        let p = squeezed("case9", bus, by, &[]);
        // three generator setpoints and new shunt capacity: no shed ladder at all
        assert_eq!(fixes::suggest(&p, &[], Duration::ZERO, 2).not_run, 4);
        let r = suggest(&p);
        let f = &r.lists[0].fixes;
        assert!(!f.is_empty(), "bus {bus}");
        assert!(f.iter().all(|f| f.class != FixClass::Shed), "{f:?}");
    }
}

#[test]
fn an_off_shunt_near_a_low_bus_is_switched_on() {
    let off = [("shunt-1_bus-9.active", 0.0)];
    let p = squeezed("case14", 9, LOW, &off);
    let v = first(&p, ViolationKind::LowVoltage, "bus-9");
    let r = suggest(&p);
    let f = &r.lists[0].fixes;
    let on = f
        .iter()
        .find(|f| writes(f, "shunt-1_bus-9.active") == Some(1.0));
    let on = on.unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(on.class, FixClass::Switching);
    assert_eq!(on.size, 19.0);
    assert!(is(on, &v));
}

#[test]
fn new_capacity_is_offered_and_named_as_new() {
    let p = squeezed("case9", 5, LOW, &[]);
    let r = suggest(&p);
    let f = &r.lists[0].fixes;
    let new = f
        .iter()
        .find_map(|f| Some((f, writes(f, "bus-5.shunt_mvar")?)));
    let (f, mvar) = new.unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(f.class, FixClass::Switching);
    assert!((1..=5).any(|k| mvar == 10.0 * k as f64), "{mvar}");
    assert_eq!(f.size, mvar);
    assert!(f.action.contains("not in the model"), "{}", f.action);
}

#[test]
fn a_tap_moves_down_for_a_low_to_bus() {
    // branch 4-9 is a transformer (TAP 0.969): bus 9 is its to bus, bus 4 its from bus
    let tag = "branch-1_4-9.turns_ratio";
    // a tap moves bus 4 less than 0.005 pu in its steps
    for (bus, down, by) in [(9, true, LOW), (4, false, 0.002)] {
        let p = squeezed("case14", bus, by, &[]);
        first(&p, ViolationKind::LowVoltage, &format!("bus-{bus}"));
        let was = value(&p, tag);
        let r = suggest(&p);
        let taps: Vec<f64> = r.lists[0]
            .fixes
            .iter()
            .filter_map(|f| writes(f, tag))
            .collect();
        assert!(!taps.is_empty(), "bus {bus}: {:?}", r.lists[0].fixes);
        assert!(taps.iter().all(|&t| (t < was) == down), "{taps:?}");
    }
}

#[test]
fn a_q_limit_gets_its_own_setpoint_moved() {
    let g = "generator-1_bus-2";
    let q = value(&power(load("case9"), &[]), &format!("{g}.mvar"));
    // at QMAX the bus needs vars: VG of g down, new capacitor; at QMIN the other way
    for (limit, by, down) in [("mvar_max", -5.0, true), ("mvar_min", 5.0, false)] {
        let p = power(load("case9"), &[(&format!("{g}.{limit}"), q + by)]);
        let v = first(&p, ViolationKind::QLimit, g);
        let was = value(&p, &format!("{g}.voltage"));
        let r = suggest(&p);
        let f = &r.lists[0].fixes;
        let vg = f.iter().filter_map(|f| writes(f, &format!("{g}.voltage")));
        assert!(vg.into_iter().any(|x| (x < was) == down), "{limit}: {f:?}");
        let new = f.iter().find_map(|f| writes(f, "bus-2.shunt_mvar"));
        assert_eq!(new.map(|m| m > 0.0), Some(down), "{limit}: {f:?}");
        assert!(f.iter().all(|f| is(f, &v)), "{f:?}");
    }
}

#[test]
fn a_step_onto_the_end_of_the_range_is_tried() {
    // VG 1.09 (0.91): one step reaches 1.1 (0.9), an end of the range, and only that step clears bus 2
    let g = "generator-1_bus-2.voltage";
    for (from, by, kind, to) in [
        (1.09, LOW, ViolationKind::LowVoltage, 1.1),
        (0.91, -LOW, ViolationKind::HighVoltage, 0.9),
    ] {
        let p = squeezed("case9", 2, by, &[(g, from)]);
        first(&p, kind, "bus-2");
        let r = suggest(&p);
        let f = &r.lists[0].fixes;
        let vg = f.iter().find_map(|f| writes(f, g));
        assert!(vg.is_some_and(|v| (v - to).abs() < 1e-9), "{f:?}");
    }
}

#[test]
fn a_unit_out_of_service_gets_no_setpoint() {
    let p = squeezed("case9", 5, LOW, &[("generator-1_bus-2.active", 0.0)]);
    first(&p, ViolationKind::LowVoltage, "bus-5");
    // the setpoints of the two units in service, new shunt capacity and a shed
    assert_eq!(fixes::suggest(&p, &[], Duration::ZERO, 2).not_run, 4);
}

#[test]
fn a_zero_budget_lists_every_problem_and_runs_nothing() {
    let p = squeezed("case9", 5, LOW, &[]);
    let base = analyze::report(&p.snapshot());
    let r = fixes::suggest(&p, &[], Duration::ZERO, 2);
    assert_eq!(r.lists.len(), base.violations.len());
    assert!(r.lists.iter().all(|l| l.fixes.is_empty()));
    // three generator setpoints, new shunt capacity and a shed
    assert_eq!(r.not_run, 5);
}

#[test]
fn a_low_voltage_at_a_loaded_bus_sheds_p_and_q_alike() {
    let p = squeezed("case9", 5, LOW, &[]);
    let r = suggest(&p);
    let f = &r.lists[0].fixes;
    let shed = f.iter().find(|f| f.class == FixClass::Shed);
    let shed = shed.unwrap_or_else(|| panic!("{f:?}"));
    let (pd, qd) = (
        writes(shed, "bus-5.load_mw").unwrap(),
        writes(shed, "bus-5.load_mvar").unwrap(),
    );
    assert!(pd < 90.0, "{pd}");
    assert!((pd / 90.0 - qd / 30.0).abs() < 1e-9, "{pd} {qd}");
    assert!((shed.size - (90.0 - pd)).abs() < 1e-9, "{shed:?}");
}

#[test]
fn ladders_start_from_the_base_writes_and_leave_their_tags_alone() {
    let p = squeezed("case9", 5, LOW, &[]);
    let vg = p.tag_index("generator-1_bus-1.voltage").unwrap();
    let load = p.tag_index("load-1_bus-5.mw").unwrap();
    let base = [(vg, 1.0), (load, 100.0)];
    // one generator setpoint ladder fewer than on the live model
    assert_eq!(fixes::suggest(&p, &base, Duration::ZERO, 2).not_run, 4);
    let r = fixes::suggest(&p, &base, BUDGET, 2);
    let f = &r.lists[0].fixes;
    assert!(!f.is_empty());
    for f in f {
        let head: Vec<_> = f.edits[..2]
            .iter()
            .map(|e| (e.tag.as_str(), e.value))
            .collect();
        assert_eq!(
            head,
            [
                ("generator-1_bus-1.voltage", 1.0),
                ("load-1_bus-5.mw", 100.0)
            ]
        );
        assert!(
            f.edits[2..]
                .iter()
                .all(|e| e.tag != "generator-1_bus-1.voltage"),
            "{f:?}"
        );
    }
    // the shed starts from the base load (100 MW), not the live one (90 MW)
    let shed = f.iter().find_map(|f| writes(f, "bus-5.load_mw"));
    let pd = shed.unwrap_or_else(|| panic!("{f:?}"));
    assert!(
        (1..10).any(|k| (pd - 100.0 + 10.0 * k as f64).abs() < 1e-9),
        "{pd}"
    );
}

/// `name` with no limit that can be broken, for a test that adds one problem of its own.
fn calm(name: &str) -> Case {
    let mut c = load(name);
    (c.bus.iter_mut()).for_each(|b| (b[VMIN], b[VMAX]) = (0.5, 1.5));
    (c.gen.iter_mut()).for_each(|g| (g[QMIN], g[QMAX]) = (-999.0, 999.0));
    (c.branch.iter_mut()).for_each(|b| b[RATE_A] = 0.0);
    c
}

#[test]
fn a_load_or_a_shunt_that_is_off_gets_no_ladder() {
    let ladders = |name, bus, off: &[(&str, f64)]| {
        let mut c = calm(name);
        let r = row(&c, bus);
        c.bus[r][VMIN] = power(c.clone(), off).case.bus[r][VM] + LOW;
        let r = fixes::suggest(&power(c, off), &[], Duration::ZERO, 2);
        assert_eq!(r.lists.len(), 1, "{r:?}");
        r.not_run
    };
    let all = ladders("case9", 5, &[]);
    assert_eq!(
        ladders("case9", 5, &[("load-1_bus-5.active", 0.0)]),
        all - 1
    );
    let all = ladders("case14", 9, &[]);
    assert_eq!(
        ladders("case14", 9, &[("load-1_bus-9.active", 0.0)]),
        all - 1
    );
    // "Switch on" takes the place of new capacity on the shunt that is off
    assert_eq!(ladders("case14", 9, &[("shunt-1_bus-9.active", 0.0)]), all);
}

#[test]
fn a_unit_the_solver_uses_as_the_slack_is_called_the_slack() {
    // no unit on the REF bus 1: the unit at bus 2 takes the balance, whatever its `mw` tag says
    let off = ("generator-1_bus-1.active", 0.0);
    let dev = "branch-1_3-6";
    let base = analyze::report(&power(calm("case9"), &[off]).snapshot());
    let mva = base.branches.iter().find(|b| b.device == dev).unwrap().mva;
    let limit = format!("{dev}.mva_max");
    let r = suggest(&power(calm("case9"), &[off, (&limit, 0.98 * mva)]));
    let f = list(&r, ViolationKind::Thermal, dev);
    let moves: Vec<_> = (f.iter())
        .filter(|f| f.class == FixClass::Redispatch)
        .collect();
    assert!(!moves.is_empty(), "{r:?}");
    for m in moves {
        assert_eq!(writes(m, "generator-1_bus-2.mw"), None, "{m:?}");
        assert!(m.action.ends_with("to the slack"), "{m:?}");
    }
}

#[test]
fn suggest_leaves_the_live_power_model_as_it_was() {
    let p = squeezed("case9", 5, LOW, &[]);
    let before = p.snapshot();
    suggest(&p);
    let after = p.snapshot();
    assert_eq!(
        (before.case.bus, before.case.gen, before.case.branch),
        (after.case.bus, after.case.gen, after.case.branch)
    );
}

/// `name` after `writes`, every VMAX at least 1.1 pu, and branch `dev` rated 2 % under its solved flow.
fn overloaded(name: &str, dev: &str, writes: &[(&str, f64)]) -> Power {
    let r = analyze::report(&power(wide(name), writes).snapshot());
    let mva = r.branches.iter().find(|b| b.device == dev).unwrap().mva;
    let tag = format!("{dev}.mva_max");
    let mut w = writes.to_vec();
    w.push((&tag, 0.98 * mva));
    power(wide(name), &w)
}

/// The list of problem `v` (by kind and element).
fn list<'a>(r: &'a Fixes, kind: ViolationKind, element: &str) -> &'a [Fix] {
    let l = r.lists.iter().find(|l| {
        matches!(&l.problem, Problem::Violation { violation: v } if (v.kind, v.element.as_str()) == (kind, element))
    });
    &l.unwrap_or_else(|| panic!("{r:?}")).fixes
}

/// case9 with the units at buses 2 and 3 at PMIN: the slack sends about 300 MW over branch 1-4 (rated 250).
const AT_PMIN: [(&str, f64); 2] = [
    ("generator-1_bus-2.mw", 10.0),
    ("generator-1_bus-3.mw", 10.0),
];

fn units_at_pmin() -> Power {
    power(load("case9"), &AT_PMIN)
}

#[test]
fn a_unit_at_pmax_is_not_moved_up() {
    let mut w = AT_PMIN.to_vec();
    w.push(("generator-1_bus-3.mw_max", 10.0));
    let p = power(load("case9"), &w);
    first(&p, ViolationKind::Thermal, "branch-1_1-4");
    // generator-1_bus-2 up alone, and a shed at the three loaded buses nearest bus 4
    let r = fixes::suggest(&p, &[], Duration::ZERO, 2);
    assert_eq!((r.lists.len(), r.not_run), (1, 4));
}

#[test]
fn an_overload_gets_redispatch_or_a_shed() {
    let p = overloaded("case9", "branch-1_8-2", &[]);
    let v = first(&p, ViolationKind::Thermal, "branch-1_8-2");
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    let pair = f.iter().find(|f| f.class == FixClass::Redispatch);
    let pair = pair.unwrap_or_else(|| panic!("{f:?}"));
    // a step is 10 % of the 163 MW that unit 2 sends over 8-2
    let steps = pair.size / 16.3;
    assert!((steps - steps.round()).abs() < 1e-6, "{pair:?}");
    assert!(f.iter().all(|f| is(f, &v)), "{f:?}");
    // branch 1-4 from the slack: no unit near bus 1 can go down, so the units near bus 4 go up alone, or a load near bus 4 is shed
    let p = units_at_pmin();
    let v = first(&p, ViolationKind::Thermal, "branch-1_1-4");
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    let lone = f.iter().find(|f| f.class == FixClass::Redispatch);
    let lone = lone.unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(lone.edits.len(), 1, "{lone:?}");
    assert!(
        lone.action.ends_with("to generator-1_bus-2")
            || lone.action.ends_with("to generator-1_bus-3"),
        "{lone:?}"
    );
    assert!(lone.action.contains("from the slack"), "{lone:?}");
    let shed = f.iter().find(|f| f.class == FixClass::Shed);
    let shed = shed.unwrap_or_else(|| panic!("{f:?}"));
    assert!(
        ["bus-5.load_mw", "bus-9.load_mw"].contains(&shed.edits[0].tag.as_str()),
        "{shed:?}"
    );
    assert!(f.iter().all(|f| is(f, &v)), "{f:?}");
}

#[test]
fn redispatch_skips_the_slack_and_keeps_pg_in_range() {
    for (p, dev) in [
        (overloaded("case9", "branch-1_8-2", &[]), "branch-1_8-2"),
        (units_at_pmin(), "branch-1_1-4"),
    ] {
        let c = p.snapshot().case;
        let slack: Vec<_> = (0..c.gen.len())
            .filter(|&g| c.bus[row(&c, c.gen[g][GEN_BUS] as i64)][BUS_TYPE] == REF)
            .collect();
        assert_eq!(slack, [0]);
        let r = suggest(&p);
        let f = list(&r, ViolationKind::Thermal, dev);
        let moves: Vec<_> = f
            .iter()
            .filter(|f| f.class == FixClass::Redispatch)
            .collect();
        assert!(!moves.is_empty(), "{f:?}");
        for m in moves {
            let mut sum = 0.0;
            for e in &m.edits {
                let g = p
                    .snapshot()
                    .gen_dev
                    .iter()
                    .position(|d| format!("{d}.mw") == e.tag);
                let g = g.unwrap_or_else(|| panic!("{m:?}"));
                assert_ne!(g, 0, "{m:?}");
                assert!(
                    (c.gen[g][PMIN]..=c.gen[g][PMAX]).contains(&e.value),
                    "{m:?}"
                );
                sum += e.value - value(&p, &e.tag);
            }
            assert!(m.size > 0.0, "{m:?}");
            if m.edits.len() == 2 {
                assert!(sum.abs() < 1e-9, "{m:?}");
            }
        }
    }
}

#[test]
fn an_open_parallel_branch_is_closed_for_an_overload() {
    let open = [("branch-1_1-5.active", 0.0)];
    let p = overloaded("case14", "branch-1_1-2", &open);
    let v = first(&p, ViolationKind::Thermal, "branch-1_1-2");
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    let close = f
        .iter()
        .find(|f| writes(f, "branch-1_1-5.active") == Some(1.0));
    let close = close.unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!((close.class, close.size), (FixClass::Switching, 1.0));
    assert!(close.action.contains("branch-1_1-5"), "{close:?}");
    assert!(is(close, &v));
}

/// case9 with branches 4-5 and 5-6 open: bus 5 is dead. Bus 2 would not do: it has a unit, so it solves as an island of its own.
const BUS_5_OFF: [(&str, f64); 2] = [("branch-1_4-5.active", 0.0), ("branch-1_5-6.active", 0.0)];

#[test]
fn an_island_gets_its_branch_closed() {
    let p = power(load("case9"), &BUS_5_OFF);
    let r = suggest(&p);
    assert!(r.converged);
    let l = r.lists.last().unwrap();
    assert_eq!(l.problem, Problem::Island { buses: vec![5] });
    for (dev, _) in BUS_5_OFF {
        let close = l.fixes.iter().find(|f| writes(f, dev) == Some(1.0));
        let close = close.unwrap_or_else(|| panic!("{dev}: {:?}", l.fixes));
        assert_eq!((close.class, close.size), (FixClass::Switching, 1.0));
    }
    // both closes, and nothing else: no out-of-service branch has both ends dead
    assert_eq!(fixes::suggest(&p, &[], Duration::ZERO, 2).not_run, 2);
    // the grid in one piece has no island list
    assert_eq!(suggest(&power(load("case9"), &[])).lists, []);
}

#[test]
fn a_close_that_leaves_the_bus_dead_is_no_fix() {
    // bus 6 is switched off: closing 5-6 tries, but leaves bus 5 dead
    let mut w = BUS_5_OFF.to_vec();
    w.push(("bus-6.active", 0.0));
    let p = power(load("case9"), &w);
    assert_eq!(fixes::suggest(&p, &[], Duration::ZERO, 2).not_run, 2);
    let r = suggest(&p);
    let l = r.lists.last().unwrap();
    assert_eq!(l.problem, Problem::Island { buses: vec![5] });
    let closes: Vec<_> = l.fixes.iter().flat_map(|f| &f.edits).collect();
    assert_eq!(
        closes,
        [&FixEdit {
            tag: BUS_5_OFF[0].0.into(),
            value: 1.0
        }]
    );
}

#[test]
fn a_fix_never_writes_a_tag_the_base_edits_write() {
    // 5-6 is out on the live model, 4-5 only in the base (an N-1 row)
    let p = power(load("case9"), &BUS_5_OFF[1..]);
    let (out, _) = BUS_5_OFF[0];
    let base = [(p.tag_index(out).unwrap(), 0.0)];
    assert_eq!(fixes::suggest(&p, &base, Duration::ZERO, 2).not_run, 1);
    let r = fixes::suggest(&p, &base, BUDGET, 2);
    let l = r.lists.last().unwrap();
    assert_eq!(l.problem, Problem::Island { buses: vec![5] });
    assert!(!l.fixes.is_empty());
    for f in r.lists.iter().flat_map(|l| &l.fixes) {
        assert_eq!(
            f.edits[0],
            FixEdit {
                tag: out.into(),
                value: 0.0
            },
            "{f:?}"
        );
        assert!(f.edits[1..].iter().all(|e| e.tag != out), "{f:?}");
    }
}

#[test]
fn a_base_that_does_not_converge_gets_one_list() {
    // bus 5 fed over 4-5 alone: the first load that does not solve; 5-6 closed carries it
    let open = BUS_5_OFF[1];
    let bad = |mw: f64| {
        let mut p = power(load("case9"), &[open]);
        p.set(p.tag_index("bus-5.load_mw").unwrap(), mw);
        p
    };
    let k = (1..40).find(|&k| !analyze::report(&bad(50.0 * k as f64).snapshot()).converged);
    let p = bad(50.0 * k.unwrap() as f64);
    let r = suggest(&p);
    assert!(!r.converged);
    assert_eq!(r.lists.len(), 1, "{r:?}");
    assert_eq!(r.lists[0].problem, Problem::NotConverged);
    let f = &r.lists[0].fixes;
    let close = f.iter().find(|f| writes(f, open.0) == Some(1.0));
    let close = close.unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!((close.class, close.size), (FixClass::Switching, 1.0));
    assert!(close.removes.is_empty());
    // case14 without 1-2 (branch row 0) does not solve; closing it does
    let mut p = power(load("case14"), &[]);
    p.set(p.tag_index("branch-1_1-2.active").unwrap(), 0.0);
    let r = suggest(&p);
    assert!(!r.converged);
    let f = &r.lists[0].fixes;
    let close = f.iter().find_map(|f| writes(f, "branch-1_1-2.active"));
    assert_eq!(close, Some(1.0), "{f:?}");
    // no open branch: nothing to try
    let mut p = power(load("case9"), &[]);
    p.set(
        p.tag_index("bus-5.load_mw").unwrap(),
        50.0 * k.unwrap() as f64 * 4.0,
    );
    let r = suggest(&p);
    assert_eq!((r.converged, r.lists.len(), r.not_run), (false, 1, 0));
    assert!(r.lists[0].fixes.is_empty());
}

#[test]
fn rank_puts_fewer_violations_first_when_none_are_removed() {
    let mut f: Vec<Fix> = [
        (FixClass::Setpoint, 2),
        (FixClass::Shed, 0),
        (FixClass::Switching, 1),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (c, n))| Fix {
        violations: n,
        ..fix(c, 0, 1.0, "a", i as f64)
    })
    .collect();
    fixes::rank(&mut f);
    let got: Vec<usize> = f.iter().map(|f| f.violations).collect();
    assert_eq!(got, [0, 1, 2]);
}

/// The ladders `fixes::suggest` makes for the overload of `p` alone: its `not_run` with no budget less that of `plain`, the
/// same model without the overload.
fn ladders(p: &Power, plain: &Power) -> usize {
    let zero = |p| fixes::suggest(p, &[], Duration::ZERO, 2);
    let (a, b) = (zero(p), zero(plain));
    assert_eq!(a.lists.len(), b.lists.len() + 1, "{a:?}");
    a.not_run - b.not_run
}

/// The relief of each bus row for an overload on branch row `k` of `p`: the flow cut per MW injected there, `-sign(PF) * PTDF`
/// with `PF` the base AC flow. `None` outside the reference island.
fn relief(p: &Power, k: usize) -> Vec<Option<f64>> {
    let c = p.snapshot().case;
    let dc = dc_factors(&c).unwrap();
    let dir = if p.case.branch[k][PF] < 0.0 {
        1.0
    } else {
        -1.0
    };
    (0..c.bus.len())
        .map(|b| Some(dir * dc.ptdf(k, b)?))
        .collect()
}

fn bus_of(c: &Case, g: usize) -> usize {
    row(c, c.gen[g][GEN_BUS] as i64)
}

const DOWN: fn(&GenRow) -> bool = |g| g[PG] > g[PMIN];
const UP: fn(&GenRow) -> bool = |g| g[PG] < g[PMAX];

/// The in-service generators of `c`, not on a reference bus, that `can` move.
fn movable(c: &Case, can: fn(&GenRow) -> bool) -> Vec<usize> {
    (0..c.gen.len())
        .filter(|&g| c.gen[g][GEN_STATUS] > 0.0 && c.bus[bus_of(c, g)][BUS_TYPE] != REF)
        .filter(|&g| can(&c.gen[g]))
        .collect()
}

/// (sending, receiving) bus rows of branch row `k` by its base AC flow.
fn sending(p: &Power, k: usize) -> (usize, usize) {
    let c = &p.case;
    let (f, t) = (
        row(c, c.branch[k][F_BUS] as i64),
        row(c, c.branch[k][T_BUS] as i64),
    );
    if c.branch[k][PF] < 0.0 {
        (t, f)
    } else {
        (f, t)
    }
}

/// The `NEAREST` generators the branch count rule moves at bus row `b`, nearest first.
fn by_count(c: &Case, b: usize, can: fn(&GenRow) -> bool) -> Vec<usize> {
    let m = movable(c, can);
    (fixes::nearest(c, b).into_iter())
        .flat_map(|(b, _)| m.iter().copied().filter(move |&g| bus_of(c, g) == b))
        .take(NEAREST)
        .collect()
}

/// The generators the relief rules move for an overload on branch row `k`: `NEAREST` downs, lowest relief first, and `NEAREST`
/// ups, highest relief first.
fn relief_sides(p: &Power, k: usize) -> (Vec<usize>, Vec<usize>) {
    let (c, rel) = (p.snapshot().case, relief(p, k));
    let side = |can, up: f64| {
        let mut g: Vec<(usize, f64)> = (movable(&c, can).into_iter())
            .filter_map(|g| Some((g, up * rel[bus_of(&c, g)]?)))
            .collect();
        g.sort_by(|a, b| b.1.total_cmp(&a.1));
        g.into_iter().take(NEAREST).map(|g| g.0).collect::<Vec<_>>()
    };
    (side(DOWN, -1.0), side(UP, 1.0))
}

/// A side with no generator moves the slack: `None`.
fn or_slack(g: Vec<usize>) -> Vec<Option<usize>> {
    if g.is_empty() {
        vec![None]
    } else {
        g.into_iter().map(Some).collect()
    }
}

/// The redispatch ladders of the relief rules: pairs, or one side against the slack (relief 0), above `MIN_RELIEF`.
fn relief_pairs(p: &Power, k: usize) -> usize {
    let (c, rel) = (p.snapshot().case, relief(p, k));
    let gain = |g: Option<usize>| g.map_or(0.0, |g| rel[bus_of(&c, g)].unwrap());
    let (downs, ups) = relief_sides(p, k);
    let (downs, ups) = (or_slack(downs), or_slack(ups));
    (downs.iter())
        .map(|&d| {
            ups.iter()
                .filter(|&&u| gain(u) - gain(d) > MIN_RELIEF)
                .count()
        })
        .sum()
}

/// The out-of-service branches the close rule tries for an overload on branch row `k`: both ends within 1 branch of its ends.
fn closes(c: &Case, k: usize) -> usize {
    let near: Vec<usize> = [F_BUS, T_BUS]
        .iter()
        .flat_map(|&e| fixes::nearest(c, row(c, c.branch[k][e] as i64)))
        .filter(|d| d.1 <= 1)
        .map(|d| d.0)
        .collect();
    let both = |b: &&BranchRow| {
        [F_BUS, T_BUS]
            .iter()
            .all(|&e| near.contains(&row(c, b[e] as i64)))
    };
    (c.branch.iter())
        .filter(|b| b[BR_STATUS] <= 0.0)
        .filter(both)
        .count()
}

/// The ladders the relief rules give an overload on branch row `k` of `p`: redispatch, closes, and the loaded buses with
/// relief above `MIN_RELIEF`.
fn relief_ladders(p: &Power, k: usize) -> usize {
    let (c, rel) = (p.snapshot().case, relief(p, k));
    let sheds = (0..c.bus.len())
        .filter(|&b| c.bus[b][PD] > 0.0 && rel[b].is_some_and(|r| r > MIN_RELIEF))
        .count();
    relief_pairs(p, k) + closes(&c, k) + sheds.min(NEAREST)
}

/// The ladders the 18h3.8 rules (branch count) give an overload on branch row `k` of `p`.
fn nearest_ladders(p: &Power, k: usize) -> usize {
    let c = p.snapshot().case;
    let (s, r) = sending(p, k);
    let (downs, ups) = (
        or_slack(by_count(&c, s, DOWN)),
        or_slack(by_count(&c, r, UP)),
    );
    let pairs: usize = (downs.iter())
        .map(|d| ups.iter().filter(|&u| u != d).count())
        .sum();
    let sheds = (fixes::nearest(&c, r).into_iter())
        .filter(|d| c.bus[d.0][PD] > 0.0)
        .take(NEAREST)
        .count();
    pairs + closes(&c, k) + sheds
}

/// (raised, lowered) generator rows of redispatch `m`; `None` is the slack.
fn moved(p: &Power, m: &Fix) -> (Option<usize>, Option<usize>) {
    let s = p.snapshot();
    let (mut up, mut down) = (None, None);
    for e in &m.edits {
        let g = s.gen_dev.iter().position(|d| format!("{d}.mw") == e.tag);
        if e.value > value(p, &e.tag) {
            up = g;
        } else {
            down = g;
        }
    }
    (up, down)
}

/// Every redispatch of `f` raises a unit with more relief than the unit it lowers (the slack has 0), by more than
/// `MIN_RELIEF`, and every shed is at a bus with relief above `MIN_RELIEF`.
fn relieves(p: &Power, k: usize, f: &[Fix]) {
    let (c, rel) = (p.snapshot().case, relief(p, k));
    let gain = |g: Option<usize>| g.map_or(0.0, |g| rel[bus_of(&c, g)].unwrap());
    for m in f {
        match m.class {
            FixClass::Redispatch => {
                let (up, down) = moved(p, m);
                assert!(gain(up) - gain(down) > MIN_RELIEF, "{m:?}");
            }
            FixClass::Shed => {
                let n = m.edits[0].tag.trim_start_matches("bus-");
                let b = row(&c, n.trim_end_matches(".load_mw").parse().unwrap());
                assert!(rel[b].unwrap() > MIN_RELIEF, "{m:?}");
            }
            _ => {}
        }
    }
}

/// case14 (the units at buses 3, 6 and 8 at PG = PMIN = 0 can only go up) and the first branch whose 3 "up" units by relief
/// differ from the 3 by branch count and that the relief rules can redispatch, overloaded; its row and violation.
fn ptdf_overload() -> (Power, usize, Violation) {
    let p = power(wide("case14"), &[]);
    let s = p.snapshot();
    let differs = |k: usize| {
        let (mut a, mut b) = (
            relief_sides(&p, k).1,
            by_count(&s.case, sending(&p, k).1, UP),
        );
        a.sort_unstable();
        b.sort_unstable();
        a != b && relief_pairs(&p, k) > 0
    };
    let k = (0..s.case.branch.len()).find(|&k| differs(k));
    let k = k.expect("a branch where relief and branch count pick other units");
    let dev = s.branch_dev[k].clone();
    let p = overloaded("case14", &dev, &[]);
    let v = first(&p, ViolationKind::Thermal, &dev);
    (p, k, v)
}

#[test]
fn ptdf_picks_other_generators_than_branch_count() {
    let (p, k, v) = ptdf_overload();
    let plain = power(wide("case14"), &[]);
    assert_eq!(ladders(&p, &plain), relief_ladders(&p, k));
    let top = relief_sides(&p, k).1;
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    let raised: Vec<_> = (f.iter())
        .filter(|f| f.class == FixClass::Redispatch)
        .filter_map(|m| moved(&p, m).0)
        .collect();
    assert!(!raised.is_empty(), "{f:?}");
    assert!(raised.iter().all(|g| top.contains(g)), "{top:?} {f:?}");
}

#[test]
fn redispatch_and_shed_relieve_the_branch() {
    let (p, k, v) = ptdf_overload();
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    let moves = [FixClass::Redispatch, FixClass::Shed];
    assert!(f.iter().any(|f| moves.contains(&f.class)), "{f:?}");
    relieves(&p, k, f);
}

/// case14 with the units at buses 3, 6 and 8 at 20 MW: each can go down and up, so each side has 4 units, cut to 3.
const MID: [(&str, f64); 3] = [
    ("generator-1_bus-3.mw", 20.0),
    ("generator-1_bus-6.mw", 20.0),
    ("generator-1_bus-8.mw", 20.0),
];

#[test]
fn relief_follows_the_flow_direction() {
    let p = power(wide("case14"), &MID);
    let k = (0..p.case.branch.len()).find(|&k| p.case.branch[k][PF] < -1.0);
    let k = k.expect("a branch whose flow runs from its to bus");
    let dev = p.snapshot().branch_dev[k].clone();
    let p = overloaded("case14", &dev, &MID);
    let v = first(&p, ViolationKind::Thermal, &dev);
    let plain = power(wide("case14"), &MID);
    assert_eq!(ladders(&p, &plain), relief_ladders(&p, k));
    let r = suggest(&p);
    let f = list(&r, v.kind, &v.element);
    assert!(f.iter().any(|f| f.class == FixClass::Redispatch), "{f:?}");
    assert!(f.iter().all(|f| is(f, &v)), "{f:?}");
    relieves(&p, k, f);
}

/// case14 without 4-7, 4-9 and 5-6, islands de-energized: buses 6 to 14 run as an island of their own on the units at buses
/// 6 and 8 (at 20 MW, so they can go down and up), outside the reference island of bus 1.
fn split(writes: &[(&str, f64)]) -> Power {
    let cut = [
        ("branch-1_4-7.active", 0.0),
        ("branch-1_4-9.active", 0.0),
        ("branch-1_5-6.active", 0.0),
        ("generator-1_bus-6.mw", 20.0),
        ("generator-1_bus-8.mw", 20.0),
    ];
    let mut p =
        Power::new_with(wide("case14"), Islands::Deenergize, (false, true), &[], &[]).unwrap();
    for (t, x) in cut.iter().chain(writes) {
        p.set(p.tag_index(t).unwrap(), *x);
    }
    p.solve();
    p
}

#[test]
fn a_branch_without_factors_falls_back_to_nearest() {
    let p = split(&[]);
    let s = p.snapshot();
    let dc = dc_factors(&s.case).unwrap();
    let carries = |k: usize| s.case.branch[k][BR_STATUS] > 0.0 && p.case.branch[k][PF].abs() > 1.0;
    let k = (0..s.case.branch.len()).find(|&k| carries(k) && dc.ptdf(k, dc.slack).is_none());
    let k = k.expect("a branch outside the reference island that carries load");
    let dev = s.branch_dev[k].clone();
    let rep = analyze::report(&s);
    let mva = rep.branches.iter().find(|b| b.device == dev).unwrap().mva;
    let tag = format!("{dev}.mva_max");
    let p = split(&[(&tag, 0.98 * mva)]);
    first(&p, ViolationKind::Thermal, &dev);
    let n = ladders(&p, &split(&[]));
    let c = p.snapshot().case;
    assert!(
        n > closes(&c, k),
        "the branch count rules redispatch or shed"
    );
    assert_eq!(n, nearest_ladders(&p, k));
}
