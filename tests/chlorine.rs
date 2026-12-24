//! Chlorine dosing (ferrofire-0wo): well mixed tanks, mass carried by the links, first-order decay.
use ferrofire::model::{Model, Value};

fn load(blocks: &[&str], wires: &[&str]) -> Result<Model, String> {
    Model::load(&format!(
        "version: 2\ndt: 0.1\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    ))
}
fn peek(m: &Model, name: &str) -> f64 {
    m.peek(name).unwrap_or_else(|| panic!("no symbol {name}"))
}
fn run(m: &mut Model, steps: usize) {
    (0..steps).for_each(|_| m.step(0.1));
}
fn write(m: &mut Model, tag: &str, v: f64) {
    m.apply_writes(&[(tag.into(), Value::Analog(v))]);
}
fn input(id: &str, default: f64) -> String {
    format!("{{id: {id}, type: input, params: {{tag: {id}, kind: analog, default: {default}}}}}")
}
fn tank(id: &str, params: &str) -> String {
    format!("{{id: {id}, type: tank, params: {{{params}}}}}")
}
fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "got {got}, want {want}");
}
const DOSE: &str = "{id: d, type: dosing, params: {max_rate: 5}}";

/// One tank of 100 m3 (10 m2, 10 m of water) dosed at `dose` g/s, with an optional enable.
fn one_tank(tank_extra: &str, dose: f64) -> Model {
    load(
        &[
            &tank("t", &format!("area: 10, depth: 20, init: 10{tank_extra}")),
            DOSE,
            &input("dose", dose),
            &input("en", 1.0),
        ],
        &[
            "{from: d.w, to: t.w}",
            "{from: dose.out, to: d.dose}",
            "{from: en.out, to: d.enable}",
        ],
    )
    .unwrap()
}

#[test]
fn decay_is_exponential_and_enable_stops_the_dose() {
    let mut m = one_tank(", decay: 36", 2.0);
    run(&mut m, 1000);
    // 36 per hour is k = 0.01 per second: m = (r / k) (1 - e^(-k t))
    let charged = 200.0 * (1.0 - (-1.0f64).exp());
    near(peek(&m, "t.chlorine"), charged / 100.0, 1e-9);
    near(peek(&m, "d.total"), 200.0, 1e-9);
    write(&mut m, "en", 0.0);
    run(&mut m, 1000);
    assert_eq!(peek(&m, "d.rate"), 0.0);
    near(peek(&m, "d.total"), 200.0, 1e-9);
    near(
        peek(&m, "t.chlorine"),
        charged / 100.0 * (-1.0f64).exp(),
        1e-9,
    );
}

#[test]
fn dose_is_limited_to_zero_and_max_rate() {
    for (dose, rate) in [(9.0, 5.0), (-1.0, 0.0), (1.5, 1.5)] {
        let mut m = one_tank("", dose);
        run(&mut m, 10);
        near(peek(&m, "d.rate"), rate, 1e-12);
        near(peek(&m, "d.total"), rate, 1e-9);
        near(peek(&m, "t.chlorine"), rate / 100.0, 1e-9);
    }
}

#[test]
fn a_flow_through_tank_settles_at_dose_over_flow() {
    let mut m = load(
        &[
            "{id: hi, type: reservoir, params: {head: 30}}",
            "{id: lo, type: reservoir, params: {head: 0}}",
            "{id: a, type: valve, params: {cv: 0.2, init: 1}}",
            &tank("t", "area: 2, depth: 100, init: 15"),
            "{id: b, type: valve, params: {cv: 0.2, init: 1}}",
            DOSE,
            &input("dose", 1.5),
            &input("one", 1.0),
        ],
        &[
            "{from: a.a, to: hi.w}",
            "{from: a.b, to: t.w}",
            "{from: b.a, to: t.w}",
            "{from: b.b, to: lo.w}",
            "{from: d.w, to: t.w}",
            "{from: dose.out, to: d.dose}",
            "{from: one.out, to: a.cmd}",
            "{from: one.out, to: b.cmd}",
        ],
    )
    .unwrap();
    run(&mut m, 15_000);
    near(peek(&m, "t.chlorine"), 1.5 / peek(&m, "b.flow"), 1e-9);
}

/// Three tanks in a line, the higher end one dosed, `t2` fed by a reservoir with chlorine; the water runs either way.
#[test]
fn mass_balances_over_three_tanks_in_both_directions() {
    for (h1, h3, forward, dosed) in [(8.0, 2.0, true, "t1"), (2.0, 8.0, false, "t3")] {
        let mut m = load(
            &[
                "{id: src, type: reservoir, params: {head: 9, chlorine: 2}}",
                &tank("t1", &format!("area: 20, depth: 10, init: {h1}")),
                &tank("t2", "area: 30, depth: 10, init: 5"),
                &tank("t3", &format!("area: 40, depth: 10, init: {h3}")),
                "{id: v0, type: valve, params: {cv: 0.3, stroke_s: 0.1, init: 1}}",
                "{id: v1, type: valve, params: {cv: 0.3, init: 1}}",
                "{id: v2, type: valve, params: {cv: 0.3, init: 1}}",
                DOSE,
                &input("dose", 3.0),
                &input("one", 1.0),
                &input("feed", 1.0),
                &input("in3", 0.0),
            ],
            &[
                "{from: v0.a, to: src.w}",
                "{from: v0.b, to: t2.w}",
                "{from: v1.a, to: t1.w}",
                "{from: v1.b, to: t2.w}",
                "{from: v2.a, to: t2.w}",
                "{from: v2.b, to: t3.w}",
                &format!("{{from: d.w, to: {dosed}.w}}"),
                "{from: dose.out, to: d.dose}",
                "{from: feed.out, to: v0.cmd}",
                "{from: one.out, to: v1.cmd}",
                "{from: one.out, to: v2.cmd}",
                "{from: in3.out, to: t3.inflow}",
            ],
        )
        .unwrap();
        assert_eq!(peek(&m, "v1.flow") > 0.0, forward);
        assert_eq!(peek(&m, "v2.flow") > 0.0, forward);
        let mass = |m: &Model| {
            (["t1", "t2", "t3"].iter())
                .map(|t| peek(m, &format!("{t}.chlorine_mass")))
                .sum::<f64>()
        };
        // the reservoir only gives water while its head is above t2's
        let mut from_source = 0.0;
        for _ in 0..600 {
            let q = peek(&m, "v0.flow");
            assert!(q > 0.0);
            m.step(0.1);
            from_source += 2.0 * 0.05 * (q + peek(&m, "v0.flow"));
        }
        let total = peek(&m, "d.total");
        near(total, 180.0, 1e-9 * 180.0);
        near(mass(&m), total + from_source, 1e-3);
        // the reservoir shut off, nothing enters or leaves: exact balance
        write(&mut m, "feed", 0.0);
        run(&mut m, 5);
        assert_eq!(peek(&m, "v0.flow"), 0.0);
        let (held, fed) = (mass(&m), peek(&m, "d.total"));
        run(&mut m, 600);
        assert!(peek(&m, "v1.flow").abs() > 0.05, "still moving");
        near(mass(&m) - held, peek(&m, "d.total") - fed, 1e-9 * held);
        let far = if forward { "t3" } else { "t1" };
        assert!(peek(&m, &format!("{far}.chlorine")) > 0.0);
    }
}

#[test]
fn water_drawn_or_spilled_takes_its_chlorine() {
    // drawn: 10 g in 100 m3, then 0.5 m3/s out by a negative inflow leaves the concentration alone
    let mut m = load(
        &[
            &tank("t", "area: 10, depth: 20, init: 10"),
            DOSE,
            &input("dose", 5.0),
            &input("in", 0.0),
        ],
        &[
            "{from: d.w, to: t.w}",
            "{from: dose.out, to: d.dose}",
            "{from: in.out, to: t.inflow}",
        ],
    )
    .unwrap();
    run(&mut m, 20);
    write(&mut m, "dose", 0.0);
    run(&mut m, 1);
    let c = peek(&m, "t.chlorine");
    write(&mut m, "in", -0.5);
    run(&mut m, 500);
    near(peek(&m, "t.level"), 7.5, 1e-2);
    near(peek(&m, "t.chlorine"), c, 1e-9);
    // spilled: a full tank with clean water running through it at 1 m3/s washes out as e^(-Q t / V)
    write(&mut m, "in", 1.0);
    run(&mut m, 2000);
    assert_eq!(peek(&m, "t.level"), 20.0);
    let c = peek(&m, "t.chlorine");
    run(&mut m, 1000);
    near(peek(&m, "t.chlorine"), c * (-0.5f64).exp(), 1e-9);
}

#[test]
fn a_tank_drained_dry_stays_finite() {
    let mut m = load(
        &[
            &tank("t", "area: 1, depth: 10, init: 1, elev: 100"),
            "{id: lo, type: reservoir, params: {head: 0}}",
            "{id: v, type: valve, params: {cv: 0.009, init: 1}}",
            DOSE,
            &input("dose", 1.0),
            &input("one", 1.0),
        ],
        &[
            "{from: v.a, to: t.w}",
            "{from: v.b, to: lo.w}",
            "{from: d.w, to: t.w}",
            "{from: dose.out, to: d.dose}",
            "{from: one.out, to: v.cmd}",
        ],
    )
    .unwrap();
    run(&mut m, 5);
    write(&mut m, "dose", 0.0);
    for _ in 0..2000 {
        m.step(0.1);
        let (mass, c) = (peek(&m, "t.chlorine_mass"), peek(&m, "t.chlorine"));
        assert!((0.0..=0.6).contains(&mass), "mass {mass}");
        assert!((0.0..=60.0).contains(&c), "chlorine {c}");
    }
    assert_eq!(peek(&m, "t.level"), 0.0);
}

#[test]
fn only_a_dosing_block_brings_chlorine() {
    let t = tank("t", "area: 1, depth: 10, init: 1, decay: 1");
    let m = load(&[&t], &[]).unwrap();
    assert_eq!(m.peek("t.chlorine"), None);
    assert_eq!(m.peek("t.chlorine_mass"), None);
    let out = "{id: o, type: output, params: {tag: c}}";
    let e = load(&[&t, out], &["{from: t.chlorine, to: o.in}"]).err();
    assert!(e.expect("no chlorine to read").contains("t.chlorine"));
    // a disabled dosing block is no dosing block
    let off = "{id: d, type: dosing, params: {max_rate: 5}, disabled: true}";
    let m = load(&[&t, off], &[]).unwrap();
    assert_eq!(m.peek("t.chlorine"), None);
}

#[test]
fn bad_dosing_diagrams_are_refused() {
    let t = tank("t", "area: 1, depth: 10, init: 1");
    let res = "{id: r, type: reservoir, params: {head: 1}}";
    let (dose, wire) = (input("dose", 1.0), "{from: dose.out, to: d.dose}");
    let err = |blocks: &[&str], wires: &[&str]| match load(blocks, wires) {
        Ok(_) => panic!("loaded"),
        Err(e) => e,
    };
    let unwired = err(&[&t, DOSE, &dose], &[wire]);
    assert!(unwired.contains("must be wired to a tank"), "{unwired}");
    let on_reservoir = err(&[res, DOSE, &dose], &[wire, "{from: d.w, to: r.w}"]);
    assert!(
        on_reservoir.contains("must be wired to a tank"),
        "{on_reservoir}"
    );
    let zero = "{id: d, type: dosing, params: {max_rate: 0}}";
    let e = err(&[&t, zero, &dose], &[wire, "{from: d.w, to: t.w}"]);
    assert!(e.contains("`max_rate` must be greater than 0"), "{e}");
    let e = err(&[&tank("t", "area: 1, depth: 10, init: 1, decay: -1")], &[]);
    assert!(e.contains("`decay` must be at least 0"), "{e}");
    let e = err(
        &["{id: r, type: reservoir, params: {head: 1, chlorine: -1}}"],
        &[],
    );
    assert!(e.contains("`chlorine` must be at least 0"), "{e}");
}

/// Past a whole tank per step, the draw takes the chlorine at `mass / h` per second, `h` the substep: one RK4 substep
/// keeps 1 - 1 + 1/2 - 1/6 + 1/24 = 0.375 of the mass. A 0 `decay` is allowed.
#[test]
fn a_tank_never_gives_more_chlorine_than_it_holds_in_a_substep() {
    let mut m = Model::load(&format!(
        "version: 2\ndt: 0.1\nsubsteps: 4\nblocks: [{},{DOSE},{},{}]\nwires: [{}]\n",
        tank("t", "area: 1, depth: 10, init: 1, decay: 0"),
        input("dose", 5.0),
        input("in", 0.0),
        "{from: d.w, to: t.w},{from: dose.out, to: d.dose},{from: in.out, to: t.inflow}",
    ))
    .unwrap();
    run(&mut m, 1);
    write(&mut m, "dose", 0.0);
    write(&mut m, "in", -100.0);
    run(&mut m, 1);
    assert_eq!(peek(&m, "t.level"), 0.0);
    let held = peek(&m, "t.chlorine_mass");
    run(&mut m, 1);
    near(peek(&m, "t.chlorine_mass"), held * 0.375f64.powi(4), 1e-12);
}

/// A full tank of 1 m3 with 40 m3/s of clean water through it, four tank volumes a step: the spill counts in the limit.
#[test]
fn a_spill_never_takes_more_chlorine_than_the_tank_holds() {
    let mut m = load(
        &[
            &tank("t", "area: 1, depth: 1, init: 1"),
            DOSE,
            &input("dose", 5.0),
            &input("in", 0.0),
        ],
        &[
            "{from: d.w, to: t.w}",
            "{from: dose.out, to: d.dose}",
            "{from: in.out, to: t.inflow}",
        ],
    )
    .unwrap();
    run(&mut m, 1);
    write(&mut m, "dose", 0.0);
    write(&mut m, "in", 40.0);
    run(&mut m, 1);
    let held = peek(&m, "t.chlorine_mass");
    run(&mut m, 3);
    near(peek(&m, "t.chlorine_mass"), held * 0.375f64.powi(3), 1e-12);
}

/// 36000 per hour is 10 per second, one whole mass in a step of 0.1 s.
#[test]
fn a_decay_too_fast_for_the_step_is_refused() {
    let t = |decay: u32| tank("t", &format!("area: 2, depth: 10, init: 1, decay: {decay}"));
    let e = load(&[&t(36_000)], &[]).err().expect("refused");
    assert!(e.contains("tank t needs substeps >= 2"), "{e}");
    assert!(load(&[&t(35_999)], &[]).is_ok());
}
