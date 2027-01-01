//! The `industrial` group: the `sensor` block (plan task 4 of studio-blocks-ux).
use ferrofire::expr::compile;
use ferrofire::model::diagram::registry;
use ferrofire::model::{Model, Value};
use std::collections::HashMap;

/// `u` (input tag `u`) -> `s.in`; `s.out` published as `y`, `s.ok` as `ok`.
fn yaml(params: &str) -> String {
    format!(
        "version: 2\ndt: 0.1\nblocks: [{{id: u, type: input, params: {{tag: u, default: 0}}}}, \
         {{id: s, type: sensor, params: {{{params}}}}}, {{id: o, type: output, params: {{tag: 'y'}}}}, \
         {{id: k, type: output, params: {{tag: ok}}}}]\n\
         wires: [{{from: u.out, to: s.in}}, {{from: s.out, to: o.in}}, {{from: s.ok, to: k.in}}]\n"
    )
}
const RANGE: &str = "min: 0, max: 10";
fn sensor(params: &str) -> Model {
    Model::load(&yaml(params)).unwrap_or_else(|e| panic!("{e}"))
}
fn err(params: &str) -> String {
    Model::load(&yaml(params)).err().expect("must be refused")
}
fn put(m: &mut Model, tag: &str, x: f64) {
    assert!(m.apply_writes(&[(tag.into(), Value::Analog(x))]).is_empty());
}
fn get(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        Some(Value::Binary(b)) => b as u8 as f64,
        None => panic!("no tag {tag}"),
    }
}
fn y(m: &Model) -> f64 {
    get(m, "y")
}
fn steps(m: &mut Model, n: usize) {
    (0..n).for_each(|_| m.step(0.1));
}
fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}");
}
fn gauss(seed: f64, n: f64) -> f64 {
    let (s, k) = (seed.to_string(), n.to_string());
    compile(&format!("gauss({s}, {k})"), &HashMap::new())
        .unwrap()
        .eval(&[])
}

#[test]
fn sensor_scale() {
    let mut m = sensor("min: -100, max: 100, gain: 2, offset: 1");
    put(&mut m, "u", 4.0);
    steps(&mut m, 1);
    assert_eq!(y(&m), 9.0);
}

#[test]
fn sensor_lag_632() {
    let mut m = sensor("min: 0, max: 10, t: 1");
    put(&mut m, "u", 1.0);
    steps(&mut m, 10);
    near(y(&m), 0.632, 1e-3);
    // `init` is where the lag starts
    let mut m = sensor("min: 0, max: 10, t: 1, init: 4");
    put(&mut m, "u", 4.0);
    steps(&mut m, 1);
    near(y(&m), 4.0, 1e-9);
}

#[test]
fn sensor_quantise() {
    let mut m = sensor("min: 0, max: 10, step: 0.5");
    for (x, want) in [(1.26, 1.5), (1.24, 1.0), (1.25, 1.5), (0.1, 0.0)] {
        put(&mut m, "u", x);
        steps(&mut m, 1);
        assert_eq!(y(&m), want, "{x}");
    }
}

#[test]
fn sensor_clamp() {
    let mut m = sensor("min: 2, max: 8");
    for (x, want) in [(50.0, 8.0), (-5.0, 2.0), (5.0, 5.0)] {
        put(&mut m, "u", x);
        steps(&mut m, 1);
        assert_eq!(y(&m), want);
    }
}

#[test]
fn sensor_jitter_formula_and_seed() {
    let p = |seed: f64| format!("min: 0, max: 10, noise: jitter, amplitude: 0.1, seed: {seed}");
    let run = |seed: f64| {
        let mut m = sensor(&p(seed));
        put(&mut m, "u", 5.0);
        steps(&mut m, 3);
        y(&m)
    };
    let t = 0.3_f64;
    near(
        run(0.0),
        5.0 + 0.05 * ((7.3 * t).sin() + (11.9 * t).sin()),
        1e-9,
    );
    assert_eq!(run(0.0).to_bits(), run(0.0).to_bits());
    assert_ne!(run(0.0), run(2.0));
    let s = 2.0_f64;
    near(
        run(s),
        5.0 + 0.05 * ((7.3 * t + s).sin() + (11.9 * t + 1.7 * s).sin()),
        1e-9,
    );
}

#[test]
fn sensor_gaussian_equals_gauss_of_step() {
    let p = "min: -100, max: 100, noise: gaussian, amplitude: 0.5, seed: 3";
    let mut m = sensor(p);
    put(&mut m, "u", 5.0);
    for k in 1..=1_000_000usize {
        m.step(0.1);
        if k <= 5 || k == 1000 || k == 999_999 || k == 1_000_000 {
            near(y(&m), 5.0 + 0.5 * gauss(3.0, k as f64), 1e-9);
        }
    }
    // two runs are identical
    let run = || {
        let mut m = sensor(p);
        put(&mut m, "u", 5.0);
        steps(&mut m, 50);
        y(&m).to_bits()
    };
    assert_eq!(run(), run());
}

#[test]
fn sensor_noise_none_has_no_clk_state() {
    let m = sensor(RANGE);
    assert!(m.peek("s.clk").is_none());
    assert!(m.peek("s.hold").is_some() && m.peek("s.d").is_some() && m.peek("s.x").is_none());
    let m = sensor("min: 0, max: 10, t: 1, noise: jitter");
    assert!(m.peek("s.clk").is_some() && m.peek("s.x").is_some());
}

/// A sensor reading `u`, one step run, then `mode` written.
fn faulted(mode: f64, extra: &str) -> Model {
    let mut m = sensor(&format!("min: 1, max: 9, drift_rate: 2{extra}"));
    put(&mut m, "u", 5.0);
    steps(&mut m, 2);
    put(&mut m, "s.fault", mode);
    m
}

#[test]
fn sensor_fault_stuck_holds_and_releases() {
    let mut m = faulted(1.0, "");
    steps(&mut m, 1);
    put(&mut m, "u", 7.0);
    steps(&mut m, 5);
    assert_eq!(y(&m), 5.0);
    put(&mut m, "s.fault", 0.0);
    steps(&mut m, 2);
    assert_eq!(y(&m), 7.0);
}

/// Spec 5.2 starts `hold` at `init` (else `min`): a sensor frozen before its first step reads that, not the input.
#[test]
fn sensor_fault_stuck_from_start_reads_init_or_min() {
    for (extra, want) in [("", 1.0), (", init: 4", 4.0)] {
        let mut m = sensor(&format!("min: 1, max: 9{extra}"));
        put(&mut m, "u", 7.0);
        put(&mut m, "s.fault", 1.0);
        steps(&mut m, 3);
        assert_eq!(y(&m), want);
    }
}

#[test]
fn sensor_fault_fail_high_and_low() {
    let mut m = faulted(2.0, "");
    steps(&mut m, 1);
    assert_eq!(y(&m), 9.0);
    put(&mut m, "s.fault", 3.0);
    steps(&mut m, 1);
    assert_eq!(y(&m), 1.0);
    put(&mut m, "s.fault", 0.0);
    steps(&mut m, 1);
    assert_eq!(y(&m), 5.0);
}

#[test]
fn sensor_fault_drift_moves_and_snaps_back() {
    let mut m = faulted(4.0, "");
    steps(&mut m, 5); // 0.5 s at 2 units/s
    near(y(&m), 5.0 + 1.0, 1e-9);
    steps(&mut m, 100); // drift is clamped to the range
    assert_eq!(y(&m), 9.0);
    put(&mut m, "s.fault", 0.0);
    steps(&mut m, 2);
    assert_eq!(y(&m), 5.0);
    // the default rate is (max - min) / 100 per second
    let mut m = sensor("min: 0, max: 10");
    put(&mut m, "u", 5.0);
    put(&mut m, "s.fault", 4.0);
    steps(&mut m, 100); // 10 s at 0.1 units/s
    near(y(&m), 6.0, 1e-9);
}

/// A repair: the sensor drifts, is taken out, and a good one goes in. While it is out the reading is the low end of the
/// range, a finite number, and the drift does not come back with the good sensor.
#[test]
fn sensor_fault_no_reading_reads_the_low_end_and_ends_the_drift() {
    let mut m = faulted(4.0, "");
    steps(&mut m, 5);
    near(y(&m), 6.0, 1e-9);
    put(&mut m, "s.fault", 5.0);
    steps(&mut m, 1);
    assert_eq!(y(&m), 1.0);
    put(&mut m, "u", 7.0);
    steps(&mut m, 20);
    assert_eq!(y(&m), 1.0);
    put(&mut m, "s.fault", 0.0);
    steps(&mut m, 1);
    assert_eq!(y(&m), 7.0);
}

#[test]
fn sensor_ok_output() {
    let mut m = sensor(RANGE);
    steps(&mut m, 1);
    assert_eq!(get(&m, "ok"), 1.0);
    for f in [1.0, 2.0, 3.0, 4.0, 5.0] {
        put(&mut m, "s.fault", f);
        steps(&mut m, 1);
        assert_eq!(get(&m, "ok"), 0.0, "{f}");
    }
    put(&mut m, "s.fault", 0.0);
    steps(&mut m, 1);
    assert_eq!(get(&m, "ok"), 1.0);
}

#[test]
fn sensor_fault_write_6_refused_fractional_acts_nearest() {
    let mut m = sensor("min: 0, max: 10");
    let s = m.write_spec("s.fault").unwrap();
    assert_eq!((s.min, s.max), (0.0, 5.0));
    for bad in [6.0, -1.0, f64::NAN, 5.4] {
        assert!(s.check("s.fault", Value::Analog(bad)).is_err(), "{bad}");
    }
    assert!(s.check("s.fault", Value::Analog(2.4)).is_ok());
    assert_eq!(
        m.input_modes("s.fault").unwrap(),
        [
            "ok",
            "stuck",
            "fail_high",
            "fail_low",
            "drift",
            "no_reading"
        ]
    );
    put(&mut m, "u", 5.0);
    put(&mut m, "s.fault", 2.4); // nearest mode is 2, fail_high
    steps(&mut m, 1);
    assert_eq!(y(&m), 10.0);
    assert_eq!(m.peek("s.fault"), Some(2.4));
    put(&mut m, "s.fault", 2.6); // nearest is 3, fail_low
    steps(&mut m, 1);
    assert_eq!(y(&m), 0.0);
}

#[test]
fn sensor_validation() {
    let cases = [
        ("max: 10", "missing required param `min`"),
        ("min: 0", "missing required param `max`"),
        ("min: 5, max: 5", "min"),
        ("min: 6, max: 5", "min"),
        ("min: 0, max: 10, t: 0", "`t` must be greater than 0"),
        ("min: 0, max: 10, step: -1", "`step` must be greater than 0"),
        (
            "min: 0, max: 10, drift_rate: 0",
            "`drift_rate` must be greater than 0",
        ),
        ("min: 0, max: 10, noise: gaussan", "did you mean `gaussian`"),
        ("min: 0, max: 10, noise: wild", "`noise`"),
        (
            "min: 0, max: 10, amplitude: 0.1",
            "`amplitude` has no effect with noise `none`",
        ),
    ];
    for (p, want) in cases {
        let e = err(p);
        assert!(e.contains("block s") && e.contains(want), "{p}: {e}");
    }
    // an unwired `in`
    let e = Model::load(
        "version: 2\ndt: 0.1\nblocks: [{id: s, type: sensor, params: {min: 0, max: 1}}]\nwires: []\n",
    )
    .err()
    .unwrap();
    assert!(e.contains("block s") && e.contains("`in`"), "{e}");
    // an input block of the same tag as the fault tag
    let both = yaml(RANGE).replace(
        "{id: o,",
        "{id: f, type: input, params: {tag: s.fault, default: 0}}, {id: o,",
    );
    let e = Model::load(&both).err().expect("duplicate tag");
    assert!(
        e.contains("block s") && e.contains("input block f") && e.contains("`s.fault`"),
        "{e}"
    );
}

#[test]
fn registry_has_industrial_sensor() {
    let s = registry().iter().find(|t| t.name == "sensor").unwrap();
    assert_eq!(s.group, "industrial");
    let ports: Vec<_> = s.ports.iter().map(|p| p.name).collect();
    assert_eq!(ports, ["in", "out", "ok", "fault"]);
    assert_eq!(registry().len(), 58);
}

#[test]
fn fault_tag_is_declared_in_every_compile_mode() {
    let y = yaml(RANGE);
    for m in [
        Model::load(&y).unwrap(),
        Model::load_for_run(&y, None).unwrap(),
    ] {
        assert!(m.input_tags().any(|t| t == "s.fault"));
    }
}

#[test]
fn existing_models_unchanged() {
    for (src, n, h) in [
        (
            include_str!("../data/templates/quadruple-tank/quadruple-tank.yaml"),
            6,
            0x16231437ebdb3e2f_u64,
        ),
        (
            include_str!("../data/models/tank-start-stop.yaml"),
            3,
            0xb4e767f27e93dddb_u64,
        ),
    ] {
        let mut m = Model::load(src).unwrap();
        for _ in 0..100 {
            m.step(m.dt);
        }
        let mut all: Vec<(String, f64)> = m
            .snapshot()
            .into_iter()
            .map(|(k, v)| {
                let x = match v {
                    Value::Analog(x) => x,
                    Value::Binary(b) => b as u8 as f64,
                };
                (k.to_string(), x)
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        let mut f = 0xcbf29ce484222325u64;
        for (k, v) in &all {
            for b in k.bytes().chain(v.to_le_bytes()) {
                f = (f ^ b as u64).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!((all.len(), f), (n, h));
    }
}

// ---- actuator (plan task 5) ----

/// `c` -> `a.cmd`, optional `p` -> `a.powered`; outputs `pos`, `err`, `lim`, `aok`.
fn act_yaml(params: &str, powered: bool) -> String {
    let (p_block, p_wire) = match powered {
        true => (
            "{id: p, type: input, params: {tag: p, default: 1}}, ",
            ", {from: p.out, to: a.powered}",
        ),
        false => ("", ""),
    };
    format!(
        "version: 2\ndt: 0.1\nblocks: [{{id: c, type: input, params: {{tag: c, default: 0}}}}, {p_block}\
         {{id: a, type: actuator, params: {{{params}}}}}, {{id: o1, type: output, params: {{tag: pos}}}}, \
         {{id: o2, type: output, params: {{tag: err}}}}, {{id: o3, type: output, params: {{tag: lim}}}}, \
         {{id: o4, type: output, params: {{tag: aok}}}}]\n\
         wires: [{{from: c.out, to: a.cmd}}, {{from: a.position, to: o1.in}}, {{from: a.error, to: o2.in}}, \
         {{from: a.at_limit, to: o3.in}}, {{from: a.ok, to: o4.in}}{p_wire}]\n"
    )
}
fn act(params: &str) -> Model {
    Model::load(&act_yaml(params, false)).unwrap_or_else(|e| panic!("{e}"))
}
fn pos(m: &Model) -> f64 {
    get(m, "pos")
}

#[test]
fn actuator_slew() {
    let mut m = act("stroke_s: 10");
    put(&mut m, "c", 1.0);
    steps(&mut m, 40);
    near(pos(&m), 0.4, 1e-9);
    steps(&mut m, 70);
    near(pos(&m), 1.0, 1e-9);
}

#[test]
fn actuator_scaled_span() {
    // span 6 over 10 s: 0.6 units/s, from init 2 toward 8
    let mut m = act("min: 2, max: 8, stroke_s: 10");
    put(&mut m, "c", 8.0);
    steps(&mut m, 50);
    near(pos(&m), 5.0, 1e-9);
    steps(&mut m, 100);
    near(pos(&m), 8.0, 1e-9);
}

#[test]
fn actuator_clamp_and_at_limit() {
    let mut m = act("stroke_s: 1");
    assert_eq!(get(&m, "lim"), 1.0); // at min
    put(&mut m, "c", 5.0); // clamped to 1
    steps(&mut m, 5);
    assert_eq!((pos(&m), get(&m, "lim"), get(&m, "err")), (0.5, 0.0, 0.5));
    steps(&mut m, 10);
    assert_eq!((pos(&m), get(&m, "lim"), get(&m, "err")), (1.0, 1.0, 0.0));
    put(&mut m, "c", -3.0);
    steps(&mut m, 20);
    assert_eq!((pos(&m), get(&m, "lim")), (0.0, 1.0));
}

#[test]
fn actuator_deadband() {
    let mut m = act("stroke_s: 1, deadband: 0.1");
    put(&mut m, "c", 0.1); // exactly at the band: ignored
    steps(&mut m, 5);
    assert_eq!(pos(&m), 0.0);
    near(get(&m, "err"), 0.1, 1e-12); // the error still shows the mismatch
    put(&mut m, "c", 0.5); // it stops once within the band of the command
    steps(&mut m, 10);
    near(pos(&m), 0.4, 1e-9);
}

#[test]
fn actuator_deadband_does_not_stop_short_of_an_end() {
    let mut m = act("stroke_s: 1, deadband: 0.25");
    put(&mut m, "c", 1.0);
    steps(&mut m, 20);
    assert_eq!((pos(&m), get(&m, "lim")), (1.0, 1.0));
}

#[test]
fn actuator_deadband_zero_and_init_at_either_end_are_accepted() {
    for p in [
        "deadband: 0",
        "init: 0",
        "init: 1",
        "min: -5, max: 5, init: -5",
    ] {
        Model::load(&act_yaml(p, false)).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
}

#[test]
fn actuator_negative_range() {
    // span 10 over 10 s from init -5 (the default is min)
    let mut m = act("min: -5, max: 5, stroke_s: 10");
    assert_eq!(pos(&m), -5.0);
    put(&mut m, "c", 5.0);
    steps(&mut m, 50);
    near(pos(&m), 0.0, 1e-9);
    put(&mut m, "c", -9.0);
    steps(&mut m, 100);
    assert_eq!((pos(&m), get(&m, "lim")), (-5.0, 1.0));
}

#[test]
fn actuator_powered_low_halts_midtravel() {
    let mut m = Model::load(&act_yaml("stroke_s: 10", true)).unwrap();
    put(&mut m, "c", 1.0);
    steps(&mut m, 20);
    near(pos(&m), 0.2, 1e-9);
    put(&mut m, "p", 0.0);
    steps(&mut m, 20);
    near(pos(&m), 0.2, 1e-9);
    put(&mut m, "p", 1.0);
    steps(&mut m, 10);
    near(pos(&m), 0.3, 1e-9);
}

#[test]
fn actuator_stuck_freezes_and_releases() {
    let mut m = act("stroke_s: 10");
    put(&mut m, "c", 1.0);
    steps(&mut m, 20);
    put(&mut m, "a.fault", 1.0);
    steps(&mut m, 30);
    near(pos(&m), 0.2, 1e-9);
    put(&mut m, "a.fault", 0.0);
    steps(&mut m, 10);
    near(pos(&m), 0.3, 1e-9);
    assert_eq!(get(&m, "aok"), 1.0);
}

#[test]
fn actuator_fail_min_and_fail_max_drive_to_ends_and_release() {
    let mut m = act("stroke_s: 10, init: 0.5");
    put(&mut m, "c", 0.5);
    put(&mut m, "a.fault", 3.0); // fail_max, at the normal rate
    steps(&mut m, 20);
    near(pos(&m), 0.7, 1e-9);
    assert_eq!(get(&m, "aok"), 0.0);
    steps(&mut m, 50);
    near(pos(&m), 1.0, 1e-9);
    put(&mut m, "a.fault", 2.0); // fail_min
    steps(&mut m, 100);
    near(pos(&m), 0.0, 1e-9);
    put(&mut m, "a.fault", 0.0); // released: back to the command
    steps(&mut m, 100);
    near(pos(&m), 0.5, 1e-9);
}

#[test]
fn actuator_error_each_step() {
    let mut m = act("stroke_s: 10");
    put(&mut m, "c", 0.8);
    steps(&mut m, 10);
    near(get(&m, "err"), 0.7, 1e-9);
    steps(&mut m, 30);
    near(get(&m, "err"), 0.4, 1e-9);
}

#[test]
fn actuator_fault_tag_range() {
    let mut m = act("");
    let s = m.write_spec("a.fault").unwrap();
    assert_eq!((s.min, s.max), (0.0, 3.0));
    for bad in [4.0, -1.0, f64::NAN, 3.4] {
        assert!(s.check("a.fault", Value::Analog(bad)).is_err(), "{bad}");
    }
    assert!(s.check("a.fault", Value::Analog(2.4)).is_ok());
    assert_eq!(
        m.input_modes("a.fault").unwrap(),
        ["ok", "stuck", "fail_min", "fail_max"]
    );
    put(&mut m, "c", 1.0);
    put(&mut m, "a.fault", 2.6); // nearest mode is 3, fail_max
    steps(&mut m, 200);
    assert_eq!(pos(&m), 1.0);
}

#[test]
fn actuator_validation() {
    let cases = [
        ("stroke_s: 0", "`stroke_s` must be greater than 0"),
        ("min: 1, max: 1", "min"),
        ("min: 2, max: 1", "min"),
        ("deadband: -0.1", "`deadband`"),
        ("init: 2", "`init`"),
        ("min: 1, max: 3, init: 0.5", "`init`"),
    ];
    for (p, want) in cases {
        let e = Model::load(&act_yaml(p, false)).err().expect("refused");
        assert!(e.contains("block a") && e.contains(want), "{p}: {e}");
    }
    let e = Model::load(
        "version: 2\ndt: 0.1\nblocks: [{id: a, type: actuator, params: {}}]\nwires: []\n",
    )
    .err()
    .unwrap();
    assert!(e.contains("block a") && e.contains("`cmd`"), "{e}");
    let both = act_yaml("", false).replace(
        "{id: o1,",
        "{id: f, type: input, params: {tag: a.fault, default: 0}}, {id: o1,",
    );
    let e = Model::load(&both).err().expect("duplicate tag");
    assert!(
        e.contains("input block f") && e.contains("`a.fault`"),
        "{e}"
    );
}

#[test]
fn registry_has_industrial_actuator() {
    let a = registry().iter().find(|t| t.name == "actuator").unwrap();
    assert_eq!(a.group, "industrial");
    let ports: Vec<_> = a.ports.iter().map(|p| p.name).collect();
    assert_eq!(
        ports,
        ["cmd", "powered", "position", "error", "at_limit", "ok", "fault"]
    );
}

// ---- belt (plan task 6) ----

const DT: f64 = 0.05;
/// `run` (tag `run`, default 1) and `feed` (tag `feed`, default 0) into belt `b`; every output published.
fn belt(params: &str) -> Model {
    let outs = [
        "speed",
        "travel",
        "eye",
        "exit",
        "count_in",
        "count_out",
        "on_belt",
        "blocked",
        "jammed",
        "tripped",
    ];
    let o: String = outs
        .iter()
        .map(|p| format!(", {{id: o_{p}, type: output, params: {{tag: {p}}}}}"))
        .collect();
    let w: String = outs
        .iter()
        .map(|p| format!(", {{from: b.{p}, to: o_{p}.in}}"))
        .collect();
    let y = format!(
        "version: 2\ndt: {DT}\nblocks: [{{id: r, type: input, params: {{tag: run, default: 1, min: -5, max: 5}}}}, \
         {{id: f, type: input, params: {{tag: feed, default: 0}}}}, \
         {{id: b, type: belt, params: {{{params}}}}}{o}]\n\
         wires: [{{from: r.out, to: b.run}}, {{from: f.out, to: b.feed}}{w}]\n"
    );
    Model::load(&y).unwrap_or_else(|e| panic!("{e}"))
}
fn bstep(m: &mut Model, n: usize) {
    (0..n).for_each(|_| m.step(DT));
}
/// One item: feed high for one step, then low.
fn feed_one(m: &mut Model) {
    put(m, "feed", 1.0);
    m.step(DT);
    put(m, "feed", 0.0);
}
/// Steps until `count_out` reaches `n`, returning the time at that step's end.
fn until_out(m: &mut Model, n: f64) -> f64 {
    for k in 1..=4000 {
        m.step(DT);
        if get(m, "count_out") >= n {
            return k as f64 * DT;
        }
    }
    panic!("never reached");
}

#[test]
fn belt_speed_and_travel_closed_form() {
    let mut m = belt("length: 100, max_speed: 2, accel_s: 2");
    bstep(&mut m, 20); // t = 1
    near(get(&m, "speed"), 1.0, 1e-9);
    // speed is sampled at the start of each step, so travel reads at most `max_speed * dt / 2` low
    near(get(&m, "travel"), 0.5, 0.5 * DT * 2.0);
    bstep(&mut m, 20); // t = 2: the ramp is done
    near(get(&m, "speed"), 2.0, 1e-9);
    near(get(&m, "travel"), 2.0, 0.5 * DT * 2.0);
    bstep(&mut m, 20); // t = 3 at full speed
    near(get(&m, "travel"), 4.0, 0.5 * DT * 2.0);
}

#[test]
fn belt_item_exit_time() {
    // ramp covers 2 m by t = 2, the other 8 m at 2 m/s: out at t = 6, never early, at most a step late
    let mut m = belt("length: 10, max_speed: 2, accel_s: 2");
    put(&mut m, "feed", 1.0);
    let t = until_out(&mut m, 1.0);
    assert!((6.0 - 1e-6..=6.0 + DT + 1e-6).contains(&t), "{t}");
}

#[test]
fn belt_two_puts_leave_pitch_over_speed_apart() {
    let mut m = belt("length: 3, max_speed: 1, accel_s: 0.1");
    bstep(&mut m, 40);
    feed_one(&mut m);
    bstep(&mut m, 39); // second put 2 s later at 1 m/s: 2 m apart
    feed_one(&mut m);
    let t1 = until_out(&mut m, 1.0);
    let t2 = until_out(&mut m, 2.0);
    assert!(t1 > 0.0);
    near(t2, 2.0, DT + 1e-6); // measured from the first exit
}

/// Time at which a lone item put on at t = 0 leaves a 10 m, 1 m/s belt (0.1 s ramp), after `stop` seconds of `run = 0`
/// beginning at t = 5 (0 for none), asserting that nothing moves while stopped.
fn exit_after_stop(stop: usize) -> f64 {
    let mut m = belt("length: 10, max_speed: 1, accel_s: 0.1");
    put(&mut m, "feed", 1.0);
    bstep(&mut m, 100); // t = 5
    put(&mut m, "run", 0.0);
    bstep(&mut m, 20); // the ramp down is over after 0.1 s
    if stop > 0 {
        let (tr, on) = (get(&m, "travel"), get(&m, "on_belt"));
        bstep(&mut m, stop * 20);
        assert_eq!((get(&m, "travel"), get(&m, "on_belt")), (tr, on));
        assert_eq!(on, 1.0);
    }
    put(&mut m, "run", 1.0);
    let t = until_out(&mut m, 1.0);
    t + (100 + 20 + stop * 20) as f64 * DT
}

#[test]
fn belt_stop_and_restart() {
    // a stop of S s (at zero speed) plus the ramp down and up delays the exit by S + accel_s
    let (base, stopped) = (exit_after_stop(0), exit_after_stop(10));
    near(stopped - base, 10.0, 2.0 * DT + 1e-6);
}

#[test]
fn belt_jam_stops_and_resumes_in_order() {
    let mut m = belt("length: 10, max_speed: 1, accel_s: 0.1");
    put(&mut m, "feed", 1.0);
    bstep(&mut m, 20);
    put(&mut m, "feed", 0.0);
    bstep(&mut m, 20);
    put(&mut m, "feed", 1.0);
    bstep(&mut m, 2);
    put(&mut m, "feed", 0.0);
    put(&mut m, "b.fault", 1.0);
    assert_eq!(get(&m, "jammed"), 1.0); // run is on while the fault is set
    bstep(&mut m, 20);
    let (tr, on) = (get(&m, "travel"), get(&m, "on_belt"));
    bstep(&mut m, 200);
    assert_eq!(get(&m, "speed"), 0.0);
    assert_eq!((get(&m, "travel"), get(&m, "on_belt")), (tr, on));
    assert_eq!(on, 2.0);
    assert_eq!(get(&m, "jammed"), 1.0);
    put(&mut m, "run", 0.0);
    m.step(DT);
    assert_eq!(get(&m, "jammed"), 0.0); // nothing to alarm on when the motor is off
    put(&mut m, "run", 1.0);
    put(&mut m, "b.fault", 0.0);
    until_out(&mut m, 1.0);
    assert_eq!(get(&m, "on_belt"), 1.0);
    until_out(&mut m, 2.0);
    assert_eq!(get(&m, "on_belt"), 0.0);
}

#[test]
fn belt_slip_loses_a_share_of_the_demand() {
    for (params, want) in [("", 1.0), (", slip: 0.25", 1.5), (", slip: 1", 0.0)] {
        let mut m = belt(&format!("length: 100, max_speed: 2, accel_s: 1{params}"));
        put(&mut m, "b.fault", 2.0);
        bstep(&mut m, 100);
        near(get(&m, "speed"), want, 1e-9);
        assert_eq!((get(&m, "jammed"), get(&m, "tripped")), (0.0, 0.0));
        // the share applies to the demand, not to max_speed
        put(&mut m, "run", 0.5);
        bstep(&mut m, 100);
        near(get(&m, "speed"), 0.5 * want, 1e-9);
        put(&mut m, "run", 1.0);
        put(&mut m, "b.fault", 0.0);
        bstep(&mut m, 100);
        near(get(&m, "speed"), 2.0, 1e-9);
    }
}

#[test]
fn belt_overload_trips_until_reset() {
    let mut m = belt("length: 100, max_speed: 2, accel_s: 1");
    bstep(&mut m, 100);
    assert_eq!(get(&m, "tripped"), 0.0);
    put(&mut m, "b.fault", 3.0);
    bstep(&mut m, 100);
    assert_eq!(get(&m, "speed"), 0.0);
    assert_eq!((get(&m, "tripped"), get(&m, "jammed")), (1.0, 0.0));
    // cycling the run command does not reset the trip
    put(&mut m, "run", 0.0);
    m.step(DT);
    assert_eq!(get(&m, "tripped"), 1.0);
    put(&mut m, "run", 1.0);
    bstep(&mut m, 100);
    assert_eq!(get(&m, "speed"), 0.0);
    put(&mut m, "b.fault", 0.0);
    bstep(&mut m, 100);
    assert_eq!(get(&m, "tripped"), 0.0);
    near(get(&m, "speed"), 2.0, 1e-9);
}

#[test]
fn belt_eye_high_only_while_lead_item_in_window() {
    let mut m = belt("length: 10, max_speed: 1, accel_s: 0.1, eye_window: 1");
    put(&mut m, "feed", 1.0);
    let mut high = vec![];
    for k in 1..=260 {
        m.step(DT);
        high.push((k as f64 * DT, get(&m, "eye") == 1.0));
    }
    // the item is within 1 m of the end from travel 9 (t about 9.05) until it leaves (about 10.05)
    for (t, e) in high {
        if t < 9.0 {
            assert!(!e, "t = {t}");
        } else if (9.2..=10.0).contains(&t) {
            assert!(e, "t = {t}");
        } else if t > 10.2 {
            assert!(!e, "t = {t}");
        }
    }
}

#[test]
fn belt_blocked_on_full() {
    let mut m = belt("length: 100, max_speed: 1, accel_s: 0.1, max_items: 2, pitch: 0.1");
    bstep(&mut m, 20);
    for _ in 0..2 {
        feed_one(&mut m);
        bstep(&mut m, 20);
        assert_eq!(get(&m, "blocked"), 0.0);
    }
    put(&mut m, "feed", 1.0);
    m.step(DT);
    assert_eq!((get(&m, "blocked"), get(&m, "on_belt")), (1.0, 2.0));
    put(&mut m, "feed", 0.0);
    m.step(DT);
    assert_eq!(get(&m, "blocked"), 0.0);
    assert_eq!(get(&m, "count_in"), 2.0);
}

#[test]
fn belt_counter_identity() {
    let mut m = belt("length: 2, max_speed: 1, accel_s: 0.5, max_items: 8");
    let mut x = 12345u32;
    for _ in 0..800 {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        put(&mut m, "feed", ((x >> 24) % 2) as f64);
        put(&mut m, "run", ((x >> 20) % 5) as f64 / 4.0);
        m.step(DT);
        assert_eq!(
            get(&m, "count_in") - get(&m, "count_out"),
            get(&m, "on_belt")
        );
        assert!(get(&m, "on_belt") <= 8.0);
    }
    assert!(get(&m, "count_out") > 0.0);
}

#[test]
fn belt_feed_held_high_is_one_item() {
    let mut m = belt("length: 100, max_speed: 1, accel_s: 0.1");
    put(&mut m, "feed", 1.0);
    bstep(&mut m, 200);
    assert_eq!((get(&m, "count_in"), get(&m, "blocked")), (1.0, 0.0));
}

#[test]
fn belt_run_clamped_0_to_1() {
    let mut m = belt("length: 100, max_speed: 2, accel_s: 1");
    put(&mut m, "run", 5.0);
    bstep(&mut m, 100);
    near(get(&m, "speed"), 2.0, 1e-9);
    put(&mut m, "run", -3.0);
    bstep(&mut m, 100);
    assert_eq!(get(&m, "speed"), 0.0);
    assert_eq!(get(&m, "jammed"), 0.0);
}

#[test]
fn belt_fault_tag_range() {
    let m = belt("length: 10, max_speed: 1");
    let s = m.write_spec("b.fault").unwrap();
    assert_eq!((s.min, s.max), (0.0, 3.0));
    assert!(s.check("b.fault", Value::Analog(4.0)).is_err());
    assert!(s.check("b.fault", Value::Analog(0.6)).is_ok());
    assert_eq!(
        m.input_modes("b.fault").unwrap(),
        ["ok", "jam", "slip", "overload"]
    );
}

#[test]
fn belt_validation() {
    let bad = |p: &str, needle: &str| {
        let y = format!(
            "version: 2\ndt: 0.1\nblocks: [{{id: r, type: input, params: {{tag: run, default: 1}}}}, \
             {{id: b, type: belt, params: {{{p}}}}}]\nwires: [{{from: r.out, to: b.run}}]\n"
        );
        let e = Model::load(&y).err().expect("refused");
        assert!(e.contains(needle), "{p}: {e}");
    };
    bad("length: 0, max_speed: 1", "length");
    bad("length: 5, max_speed: 0", "max_speed");
    bad("length: 5, max_speed: 1, accel_s: 0", "accel_s");
    bad("length: 5, max_speed: 1, max_items: 0", "max_items");
    bad("length: 5, max_speed: 1, max_items: 5000", "max_items");
    bad("length: 5, max_speed: 1, max_items: 2.5", "max_items");
    bad("length: 5, max_speed: 1, pitch: -1", "pitch");
    bad("length: 5, max_speed: 1, eye_window: 0", "eye_window");
    bad("length: 5, max_speed: 1, slip: -0.1", "slip");
    bad("length: 5, max_speed: 1, slip: 1.1", "slip");
    bad("max_speed: 1", "length");
    for s in ["0", "1"] {
        belt(&format!("length: 5, max_speed: 1, slip: {s}"));
    }
}

#[test]
fn belt_refuses_expressions_where_a_literal_is_needed() {
    for p in ["length", "pitch", "eye_window", "max_items", "slip"] {
        let others = ["length: 5", "max_speed: 1"];
        let params = others
            .iter()
            .filter(|o| !o.starts_with(p))
            .map(|o| o.to_string())
            .chain([format!("{p}: L")])
            .collect::<Vec<_>>()
            .join(", ");
        let y = format!(
            "version: 2\ndt: 0.1\nparams: {{L: 5}}\nblocks: [{{id: r, type: input, params: {{tag: run, default: 1}}}}, \
             {{id: b, type: belt, params: {{{params}}}}}]\nwires: [{{from: r.out, to: b.run}}]\n"
        );
        let e = Model::load(&y)
            .err()
            .unwrap_or_else(|| panic!("{p}: loaded"));
        assert!(e.contains(p) && e.contains("must be a number"), "{p}: {e}");
    }
}

#[test]
fn registry_has_industrial_belt() {
    let b = registry().iter().find(|t| t.name == "belt").unwrap();
    assert_eq!(b.group, "industrial");
    let ports: Vec<_> = b.ports.iter().map(|p| p.name).collect();
    assert_eq!(
        ports,
        [
            "run",
            "feed",
            "speed",
            "travel",
            "eye",
            "exit",
            "count_in",
            "count_out",
            "on_belt",
            "blocked",
            "jammed",
            "tripped",
            "fault"
        ]
    );
    assert_eq!(registry().len(), 58);
}

#[test]
fn example_diagram_validates_and_runs() {
    let mut m = Model::load(include_str!("../docs/examples/industrial-line.yaml"))
        .unwrap_or_else(|e| panic!("{e}"));
    steps(&mut m, 1000);
    let (i, o, on) = (
        get(&m, "count_in"),
        get(&m, "count_out"),
        get(&m, "on_belt"),
    );
    assert!(i >= 30.0 && o >= 25.0, "{i} {o}");
    assert_eq!(i - o, on);
    near(get(&m, "speed"), 1.0, 0.05); // the loop holds the 1 m/s setpoint
}
