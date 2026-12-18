//! Studio Analyze, power: fix suggestions solved on a copy of the live model.
use ferrofire::power::analyze::{self, Violation, ViolationKind};
use ferrofire::power::case::{
    self, Case, BUS_I, BUS_TYPE, GEN_BUS, PMAX, PMIN, REF, VM, VMAX, VMIN,
};
use ferrofire::power::fixes::{self, Fix, FixClass, FixEdit, Fixes, Problem};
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
