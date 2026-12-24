//! Pump and motor blocks (ferrofire-0wo): the pump curve, its check valve and power, the motor's ramp and trip.
use ferrofire::model::diagram::parse;
use ferrofire::model::{Model, Value};

fn load_at(dt: f64, blocks: &[&str], wires: &[&str]) -> Result<Model, String> {
    Model::load(&format!(
        "version: 2\ndt: {dt}\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    ))
}
fn load(blocks: &[&str], wires: &[&str]) -> Model {
    load_at(0.1, blocks, wires).unwrap()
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
fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "got {got}, want {want}");
}

/// 40 m at shutoff, 30 m at 0.5 m3/s, so `k` is 40.
const CURVE: &str = "shutoff_head: 40, rated_head: 30, rated_flow: 0.5";
const WIRES: [&str; 3] = [
    "{from: p.a, to: lo.w}",
    "{from: p.b, to: hi.w}",
    "{from: spd.out, to: p.speed}",
];

/// A pump between two reservoirs: a fixed static head `hb - ha`.
fn static_head(ha: f64, hb: f64, n: f64) -> Model {
    let lo = format!("{{id: lo, type: reservoir, params: {{head: {ha}}}}}");
    let hi = format!("{{id: hi, type: reservoir, params: {{head: {hb}}}}}");
    let p = format!("{{id: p, type: pump, params: {{{CURVE}}}}}");
    load(&[&lo, &hi, &p, &input("spd", n)], &WIRES)
}

#[test]
fn operating_point_against_static_head_and_a_valve() {
    // pump -> tank -> valve -> reservoir at 10 m: h0 - k Q^2 = 10 + (Q / cv)^2
    let mut m = load(
        &[
            "{id: lo, type: reservoir, params: {head: 0}}",
            "{id: t, type: tank, params: {area: 1, depth: 100, init: 10}}",
            "{id: out, type: reservoir, params: {head: 10}}",
            &format!("{{id: p, type: pump, params: {{{CURVE}}}}}"),
            "{id: v, type: valve, params: {cv: 0.2, init: 1}}",
            &input("spd", 1.0),
            &input("cmd", 1.0),
        ],
        &[
            "{from: p.a, to: lo.w}",
            "{from: p.b, to: t.w}",
            "{from: spd.out, to: p.speed}",
            "{from: v.a, to: t.w}",
            "{from: v.b, to: out.w}",
            "{from: cmd.out, to: v.cmd}",
        ],
    );
    run(&mut m, 5000);
    let q = (30.0f64 / (40.0 + 25.0)).sqrt();
    near(peek(&m, "p.flow"), q, 1e-9);
    near(peek(&m, "v.flow"), q, 1e-9);
    near(peek(&m, "t.level"), 10.0 + q * q * 25.0, 1e-9);
}

#[test]
fn rated_point_and_affinity_at_half_and_point_eight_speed() {
    near(peek(&static_head(0.0, 30.0, 1.0), "p.flow"), 0.5, 1e-12);
    let m = static_head(0.0, 20.0, 1.0);
    let (full, full_mw) = (peek(&m, "p.flow"), peek(&m, "p.p_mw"));
    near(full, 0.5f64.sqrt(), 1e-12);
    for n in [0.5, 0.8] {
        // flow goes with n while the head goes with n^2
        let m = static_head(0.0, 20.0 * n * n, n);
        near(peek(&m, "p.flow"), n * full, 1e-12);
        near(peek(&m, "p.p_mw"), n * n * n * full_mw, 1e-12);
    }
}

#[test]
fn check_valve_blocks_reverse_flow() {
    // past shutoff (h0 n^2 = 10 at half speed), running and stopped
    for (hb, n, status) in [(50.0, 1.0, 2.0), (12.0, 0.5, 2.0), (12.0, 0.0, 0.0)] {
        let m = static_head(0.0, hb, n);
        assert_eq!(peek(&m, "p.flow"), 0.0, "hb {hb} n {n}");
        assert_eq!(peek(&m, "p.p_mw"), 0.0);
        assert_eq!(peek(&m, "p.status"), status);
        assert_eq!(peek(&m, "p.running"), f64::from(u8::from(n > 0.0)));
    }
    assert_eq!(peek(&static_head(0.0, 20.0, 1.0), "p.status"), 1.0);
    // a negative speed is a stopped pump, not its square
    assert_eq!(peek(&static_head(0.0, 20.0, -1.0), "p.flow"), 0.0);
    // forward, a stopped pump passes a gravity flow and draws nothing
    let m = static_head(10.0, 0.0, 0.0);
    near(peek(&m, "p.flow"), 0.5, 1e-12);
    assert_eq!(peek(&m, "p.p_mw"), 0.0);
}

#[test]
fn volume_is_conserved_and_a_dry_tank_stops_the_pump() {
    let mut m = load(
        &[
            "{id: lo, type: tank, params: {area: 20, depth: 10, init: 3}}",
            "{id: hi, type: tank, params: {area: 50, depth: 10, init: 1, elev: 5}}",
            &format!("{{id: p, type: pump, params: {{{CURVE}}}}}"),
            &input("spd", 1.0),
        ],
        &WIRES,
    );
    let volume = |m: &Model| 20.0 * peek(m, "lo.level") + 50.0 * peek(m, "hi.level");
    while peek(&m, "lo.level") > 0.1 {
        m.step(0.1);
        near(volume(&m), 110.0, 1e-9 * 110.0);
    }
    run(&mut m, 100);
    assert_eq!(peek(&m, "lo.level"), 0.0);
    assert_eq!(peek(&m, "p.flow"), 0.0);
    // the step that empties the tank is clamped at 0, so it can gain at most one step of flow
    near(volume(&m), 110.0, 0.5f64.sqrt() * 0.1);
}

#[test]
fn energy_per_cubic_metre_includes_both_efficiencies() {
    for (motor, pump, eta) in [("", "", 0.8), (", eta: 0.9", ", eta: 0.75", 0.675)] {
        let mut m = load(
            &[
                "{id: lo, type: reservoir, params: {head: 2}}",
                "{id: hi, type: reservoir, params: {head: 22}}",
                &format!("{{id: p, type: pump, params: {{{CURVE}{pump}}}}}"),
                &format!("{{id: m, type: motor, params: {{start_s: 0.1{motor}}}}}"),
                &input("spd", 1.0),
            ],
            &[
                WIRES[0],
                WIRES[1],
                "{from: spd.out, to: m.run}",
                "{from: m.speed, to: p.speed}",
            ],
        );
        run(&mut m, 5);
        let joules = peek(&m, "p.p_mw") * 1e6 / peek(&m, "p.flow");
        near(joules, 1000.0 * 9.81 * 20.0 / eta, 1e-6);
    }
}

#[test]
fn a_motor_that_does_not_feed_the_pump_costs_it_nothing() {
    let p = format!("{{id: p, type: pump, params: {{{CURVE}}}}}");
    let mut m = load(
        &[
            "{id: other, type: motor, params: {eta: 0.5}}",
            "{id: lo, type: reservoir, params: {head: 0}}",
            "{id: hi, type: reservoir, params: {head: 20}}",
            &p,
            &input("spd", 1.0),
        ],
        &[
            WIRES[0],
            WIRES[1],
            WIRES[2],
            "{from: spd.out, to: other.run}",
        ],
    );
    run(&mut m, 1);
    let joules = peek(&m, "p.p_mw") * 1e6 / peek(&m, "p.flow");
    near(joules, 1000.0 * 9.81 * 20.0 / 0.8, 1e-6);
}

fn motor(params: &str, extra: &[&str]) -> Model {
    let m = format!("{{id: m, type: motor, params: {{{params}}}}}");
    let (r, v, t) = (input("r", 0.0), input("v", 1.0), input("t", 0.0));
    let mut blocks = vec![m.as_str(), &r, &v, &t];
    let s = input("s", 0.5);
    blocks.push(&s);
    let mut wires = vec!["{from: r.out, to: m.run}"];
    wires.extend(extra);
    load(&blocks, &wires)
}
const VOLTS: &str = "{from: v.out, to: m.voltage}";
const TRIP: &str = "{from: t.out, to: m.trip}";

#[test]
fn motor_ramps_up_and_down() {
    let mut m = motor("start_s: 10, stop_s: 5", &[]);
    run(&mut m, 50);
    assert_eq!(peek(&m, "m.speed"), 0.0);
    assert_eq!(peek(&m, "m.running"), 0.0);
    write(&mut m, "r", 1.0);
    run(&mut m, 50);
    near(peek(&m, "m.speed"), 0.5, 1e-9);
    assert_eq!(peek(&m, "m.running"), 1.0);
    run(&mut m, 100);
    near(peek(&m, "m.speed"), 1.0, 1e-12);
    write(&mut m, "r", 0.0);
    run(&mut m, 25);
    near(peek(&m, "m.speed"), 0.5, 1e-9);
}

#[test]
fn drive_clamps_its_set_point() {
    let wire = ["{from: s.out, to: m.speed_set}"];
    let mut m = motor("start_s: 1, min_speed: 0.3, max_speed: 0.9", &wire);
    write(&mut m, "r", 1.0);
    for (set, want) in [(0.5, 0.5), (0.1, 0.3), (1.5, 0.9)] {
        write(&mut m, "s", set);
        run(&mut m, 200);
        near(peek(&m, "m.speed"), want, 1e-12);
    }
}

#[test]
fn undervoltage_trips_until_run_is_cycled() {
    let mut m = motor("start_s: 1, stop_s: 1", &[VOLTS, TRIP]);
    // low voltage on a motor that is not commanded trips nothing
    write(&mut m, "v", 0.0);
    run(&mut m, 5);
    assert_eq!(peek(&m, "m.tripped"), 0.0);
    write(&mut m, "v", 0.9);
    write(&mut m, "r", 1.0);
    run(&mut m, 20);
    near(peek(&m, "m.speed"), 1.0, 1e-12);
    write(&mut m, "v", 0.89);
    run(&mut m, 5);
    near(peek(&m, "m.speed"), 0.5, 1e-9);
    assert_eq!(peek(&m, "m.tripped"), 1.0);
    // the voltage returning does not restart it
    write(&mut m, "v", 1.0);
    run(&mut m, 20);
    assert_eq!(peek(&m, "m.speed"), 0.0);
    assert_eq!(peek(&m, "m.tripped"), 1.0);
    write(&mut m, "r", 0.0);
    run(&mut m, 2);
    assert_eq!(peek(&m, "m.tripped"), 0.0);
    write(&mut m, "r", 1.0);
    run(&mut m, 20);
    near(peek(&m, "m.speed"), 1.0, 1e-12);
    write(&mut m, "t", 1.0);
    run(&mut m, 20);
    assert_eq!(peek(&m, "m.speed"), 0.0);
    assert_eq!(peek(&m, "m.tripped"), 1.0);
}

#[test]
fn trip_voltage_is_a_parameter() {
    let mut m = motor("v_min: 0.5, start_s: 1", &[VOLTS]);
    write(&mut m, "r", 1.0);
    write(&mut m, "v", 0.6);
    run(&mut m, 20);
    near(peek(&m, "m.speed"), 1.0, 1e-12);
}

#[test]
fn bad_params_are_refused() {
    let pools = [
        "{id: lo, type: reservoir, params: {head: 0}}",
        "{id: hi, type: reservoir, params: {head: 1}}",
    ];
    let n = input("spd", 1.0);
    for (params, want) in [
        (
            "shutoff_head: 30, rated_head: 30, rated_flow: 1",
            "rated_head",
        ),
        (
            "shutoff_head: 0, rated_head: 30, rated_flow: 1",
            "shutoff_head",
        ),
        (
            "shutoff_head: 40, rated_head: 0, rated_flow: 1",
            "rated_head",
        ),
        (
            "shutoff_head: 40, rated_head: 30, rated_flow: 0",
            "rated_flow",
        ),
        (
            "shutoff_head: 40, rated_head: 30, rated_flow: 1, eta: 1.1",
            "eta",
        ),
    ] {
        let p = format!("{{id: p, type: pump, params: {{{params}}}}}");
        let e = load_at(0.1, &[pools[0], pools[1], &p, &n], &WIRES)
            .err()
            .unwrap_or_else(|| panic!("{params}: loaded"));
        assert!(e.contains(want), "{params}: {e}");
    }
    for (params, want) in [
        ("min_speed: -0.1", "min_speed"),
        ("min_speed: 0.8, max_speed: 0.5", "max_speed"),
        ("max_speed: 0", "max_speed"),
        ("v_min: -1", "v_min"),
        ("eta: 0", "eta"),
        ("eta: 1.5", "eta"),
        ("start_s: 0", "start_s"),
        ("stop_s: 0", "stop_s"),
    ] {
        let m = format!("{{id: m, type: motor, params: {{{params}}}}}");
        let e = load_at(0.1, &[&m, &n], &["{from: spd.out, to: m.run}"])
            .err()
            .unwrap_or_else(|| panic!("{params}: loaded"));
        assert!(e.contains(want), "{params}: {e}");
    }
    // the limits themselves are allowed
    let ok = "{id: m, type: motor, params: {min_speed: 0.5, max_speed: 0.5, v_min: 0, eta: 1}}";
    load(&[ok, &n], &["{from: spd.out, to: m.run}"]);
}

#[test]
fn a_flat_curve_needs_substeps() {
    // k = 0.01, so the slope bound is 1 / (0.1 * 0.1) = 100 m2/s against 1 m2 of tank
    let e = load_at(
        0.1,
        &[
            "{id: lo, type: reservoir, params: {head: 0}}",
            "{id: hi, type: tank, params: {area: 1, depth: 10, init: 1}}",
            "{id: p, type: pump, params: {shutoff_head: 2, rated_head: 1.99, rated_flow: 1}}",
            &input("spd", 1.0),
        ],
        &WIRES,
    )
    .err()
    .expect("refused");
    assert!(e.contains("tank hi needs substeps >= 10"), "{e}");
}

/// The pump-station template as blocks: the same feeder, tank and drain, the pump's lift set to the template's 30 m.
const STATION: &str = "version: 2
dt: 0.1
blocks:
  - {id: src, type: reservoir, params: {head: 0}}
  - {id: tank, type: tank, params: {area: 50, depth: 10, init: 2, elev: 28}}
  - {id: sink, type: reservoir, params: {head: 28}}
  - {id: pump, type: pump, params: {shutoff_head: 40, rated_head: 30, rated_flow: 0.5}}
  - {id: valve, type: valve, params: {cv: 0.3, init: 0.5}}
  - {id: open, type: input, params: {tag: valve.open, default: 0.5}}
  - {id: run, type: input, params: {tag: pump.run, default: 0}}
  - {id: mtr, type: motor, params: {start_s: 0.1, stop_s: 0.1}}
  - {id: b1, type: bus, params: {number: 1, type: slack, vm: 1.0, base_kv: 13.8}}
  - {id: b2, type: bus, params: {number: 2, type: pq, base_kv: 13.8}}
  - {id: b3, type: bus, params: {number: 3, type: pq, base_kv: 13.8}}
  - {id: l12, type: line, params: {r: 0.01, x: 0.05, rate: 10}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08, rate: 10}}
  - {id: grid, type: generator, params: {vg: 1.0, qmax: 50, qmin: -50, pmax: 50, pmin: 0}}
  - {id: load, type: load}
  - {id: q, type: gain, params: {gain: 0.62}}
wires:
  - {from: pump.a, to: src.w}
  - {from: pump.b, to: tank.w}
  - {from: valve.a, to: tank.w}
  - {from: valve.b, to: sink.w}
  - {from: open.out, to: valve.cmd}
  - {from: run.out, to: mtr.run}
  - {from: b3.voltage, to: mtr.voltage}
  - {from: mtr.speed, to: pump.speed}
  - {from: grid.t, to: b1.t}
  - {from: l12.a, to: b1.t}
  - {from: l12.b, to: b2.t}
  - {from: l23.a, to: b2.t}
  - {from: l23.b, to: b3.t}
  - {from: load.t, to: b3.t}
  - {from: pump.p_mw, to: load.p}
  - {from: pump.p_mw, to: q.in}
  - {from: q.out, to: load.q}
";

#[test]
fn matches_the_pump_station_template() {
    parse(STATION).unwrap();
    let mut a = Model::load(include_str!("../data/models/pump-station.yaml")).unwrap();
    let mut b = Model::load(STATION).unwrap();
    for m in [&mut a, &mut b] {
        write(m, "pump.run", 1.0);
        run(m, 5);
    }
    // the motor takes one step to start, so the block tank is up to two steps of flow (1 mm each) behind
    for (tag, tol) in [
        ("pump.flow", 1e-4),
        ("tank.level", 2e-3),
        ("bus-3.voltage", 1e-6),
        ("load-1_bus-3.mw", 1e-4),
    ] {
        near(peek(&b, tag), peek(&a, tag), tol);
    }
    for m in [&mut a, &mut b] {
        write(m, "branch-1_2-3.active", 0.0);
        run(m, 5);
    }
    assert_eq!(peek(&a, "pump.flow"), 0.0);
    assert_eq!(peek(&b, "pump.flow"), 0.0);
    assert_eq!(peek(&b, "mtr.tripped"), 1.0);
}
