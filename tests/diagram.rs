//! Version 2 block diagrams: parse, validate, lower onto the v1 engine (plan task 1).
use ferrofire::model::diagram::{parse, to_yaml};
use ferrofire::model::{Model, Value};
use std::process::Command;

const V2_GAIN_SUM: &str = "
version: 2
dt: 0.1
params: {k: 3}
blocks:
  - {id: c, type: constant, params: {value: 2}, at: [0, 0]}
  - {id: g, type: gain, params: {gain: k}}
  - {id: u, type: input, params: {tag: u, kind: analog, default: 0, min: -5, max: 5}}
  - {id: s, type: sum, params: {signs: '++'}}
  - {id: o, type: output, params: {tag: 'y'}}
wires:
  - {from: c.out, to: g.in}
  - {from: g.out, to: s.in1}
  - {from: u.out, to: s.in2}
  - {from: s.out, to: o.in}
";

/// A one-line diagram body: `blocks` and `wires` flow lists after the v2 header.
fn doc(blocks: &str, wires: &str) -> String {
    format!("version: 2\ndt: 0.1\nblocks: [{blocks}]\nwires: [{wires}]\n")
}
fn err(yaml: &str) -> String {
    Model::load(yaml).err().expect("should fail")
}
fn c(id: &str) -> String {
    format!("{{id: {id}, type: constant, params: {{value: 1}}}}")
}
fn g(id: &str) -> String {
    format!("{{id: {id}, type: gain, params: {{gain: 2}}}}")
}
fn y(id: &str, tag: &str) -> String {
    format!("{{id: {id}, type: output, params: {{tag: '{tag}'}}}}")
}
fn w(a: &str, b: &str) -> String {
    format!("{{from: {a}, to: {b}}}")
}
fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}

#[test]
fn v2_gain_sum_runs() {
    let mut m = Model::load(V2_GAIN_SUM).unwrap();
    m.apply_writes(&[("u".into(), Value::Analog(1.0))]);
    assert_eq!(m.get("y"), Some(Value::Analog(7.0)));
    // only Output-block tags are published; the limits of the Input block apply
    assert_eq!(m.tags().map(|t| t.0).collect::<Vec<_>>(), ["y"]);
    assert_eq!(m.write_spec("u").unwrap().max, 5.0);
}

/// The 600 s waterway golden trace in tests/waterway.rs guards v1 behaviour; here only that v1 still loads.
#[test]
fn v1_models_unchanged() {
    let m = Model::load(ferrofire::WATERWAY_YAML).unwrap();
    assert_eq!(m.dt, 0.05);
    assert!(m.tags().any(|t| t.0 == "boat.location"));
}

#[test]
fn rejects_bad_wires() {
    let two = [c("c1"), c("c2"), g("g"), y("o", "yy")].join(",");
    let e = err(&doc(
        &two,
        &[w("c1.out", "g.in"), w("c2.out", "g.in"), w("g.out", "o.in")].join(","),
    ));
    assert!(
        e.contains("g.in") && e.contains("c1.out") && e.contains("c2.out"),
        "{e}"
    );
    let e = err(&doc(
        &[g("g"), y("o", "yy")].join(","),
        &w("nosuch.out", "g.in"),
    ));
    assert!(e.contains("nosuch"), "{e}");
    let blocks = [c("c"), g("g"), y("o", "yy")].join(",");
    let bad = |wires: &[String], want: &[&str]| {
        let e = err(&doc(&blocks, &wires.join(",")));
        assert!(want.iter().all(|x| e.contains(x)), "{want:?} in {e}");
    };
    bad(&[w("c.out", "g.nope")], &["g.nope", "no port"]);
    bad(&[w("c.out", "g")], &["g", "block.port"]);
    bad(&[w("g.in", "g.in")], &["g.in", "output"]); // from an input port
    bad(&[w("c.out", "c.out")], &["c.out", "input"]); // into an output port
    bad(&[w("c.out", "g.in")], &["o", "in", "not connected"]); // y.in has no wire
    bad(
        &[w("c.out", "g.in"), w("g.out", "o.in"), w("g.out", "o.in")],
        &["o.in", "already"],
    );
}

#[test]
fn rejects_bad_params() {
    let e = err(&doc("{id: g, type: gain, params: {gain: nosuch}}", ""));
    assert!(
        e.contains("block g") && e.contains("gain") && e.contains("nosuch"),
        "{e}"
    );
    let e = err(&doc("{id: c, type: constant}", ""));
    assert!(e.contains("block c") && e.contains("value"), "{e}");
    let e = err(&doc(
        "{id: c, type: constant, params: {value: 1, vale: 2}}",
        "",
    ));
    assert!(
        e.contains("block c") && e.contains("vale") && e.contains("value"),
        "{e}"
    );
    let e = err(&doc("{id: c, type: constant, params: {value: [1, 2]}}", ""));
    assert!(e.contains("block c") && e.contains("value"), "{e}");
    let e = err(&doc(
        "{id: i, type: input, params: {tag: u, default: k}}",
        "",
    ));
    assert!(
        e.contains("block i") && e.contains("default") && e.contains("number"),
        "{e}"
    );
    let e = err(&doc("{id: i, type: input, params: {tag: 3}}", ""));
    assert!(
        e.contains("block i") && e.contains("tag") && e.contains("text"),
        "{e}"
    );
    let e = err(&doc(
        "{id: i, type: input, params: {tag: u, kind: bin}}",
        "",
    ));
    assert!(e.contains("block i") && e.contains("kind"), "{e}");
    let e = err(&doc(
        "{id: o, type: output, params: {tag: u, kind: bin}}",
        "",
    ));
    assert!(e.contains("block o") && e.contains("kind"), "{e}");
    let e = err(&doc("{id: s, type: sum, params: {signs: '+x'}}", ""));
    assert!(e.contains("block s") && e.contains("signs"), "{e}");
    let e = err(&doc("{id: s, type: sum, params: {signs: ''}}", ""));
    assert!(e.contains("block s") && e.contains("signs"), "{e}");
    for n in ["0", "65", "1.5"] {
        let e = err(&doc(
            &format!("{{id: p, type: product, params: {{n: {n}}}}}"),
            "",
        ));
        assert!(e.contains("block p") && e.contains('n'), "{n}: {e}");
    }
}

#[test]
fn rejects_bad_blocks_and_headers() {
    let e = err(&doc("{id: Bad, type: constant, params: {value: 1}}", ""));
    assert!(e.contains("Bad") && e.contains("id"), "{e}");
    let e = err(&doc("{id: a.b, type: constant, params: {value: 1}}", ""));
    assert!(e.contains("a.b"), "{e}");
    let e = err(&doc("{id: x, type: gian, params: {gain: 1}}", ""));
    assert!(
        e.contains("block x") && e.contains("gian") && e.contains("gain"),
        "{e}"
    );
    let e = err(&doc(&[c("a"), c("a")].join(","), ""));
    assert!(e.contains("duplicate") && e.contains("a"), "{e}");
    assert!(err("version: 3\ndt: 0.1\n").contains("version"));
    assert!(err("version: 2\ndt: 0\n").contains("dt"));
    assert!(err("version: 2\ndt: 0.1\nsubsteps: 0\n").contains("dt"));
    assert!(err("version: 2\ndt: 0.1\nbogus: 1\n").contains("model:"));
    let e = err("version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, bogus: 1}\n");
    assert!(e.contains("model:"), "{e}");
    // one block's own two outputs publishing the same tag is refused by the engine
    let e = err(&doc(
        &[c("c"), y("a", "t"), y("b", "t")].join(","),
        &[w("c.out", "a.in"), w("c.out", "b.in")].join(","),
    ));
    assert!(e.contains('t'), "{e}");
}

/// The time scale says how the model was built: it is kept with the diagram and changes nothing about the run.
#[test]
fn a_time_scale_is_kept_and_changes_no_number() {
    let plain = doc(&[c("c"), y("a", "ta")].join(","), &w("c.out", "a.in"));
    let scaled = format!("{plain}time_scale: 360\n");
    let d = parse(&scaled).unwrap();
    assert_eq!(d.time_scale, Some(360.0));
    assert_eq!(parse(&to_yaml(&d)).unwrap(), d);
    assert!(!to_yaml(&parse(&plain).unwrap()).contains("time_scale"));
    let (mut a, mut b) = (Model::load(&plain).unwrap(), Model::load(&scaled).unwrap());
    a.step(0.1);
    b.step(0.1);
    assert_eq!((a.time, a.get("ta")), (b.time, b.get("ta")));
    for bad in ["0", "-1"] {
        let e = err(&format!("{plain}time_scale: {bad}\n"));
        assert!(e.contains("time_scale must be"), "{e}");
    }
    for bad in [".nan", ".inf"] {
        err(&format!("{plain}time_scale: {bad}\n"));
    }
}

#[test]
fn publish_order_and_substeps() {
    let blocks = [c("c"), y("a", "ta"), y("b", "tb")].join(",");
    let wires = [w("c.out", "a.in"), w("c.out", "b.in")].join(",");
    let m = Model::load(&doc(&blocks, &wires)).unwrap();
    assert_eq!(m.tags().map(|t| t.0).collect::<Vec<_>>(), ["ta", "tb"]);
    let y = format!("{}publish: [tb, ta]\nsubsteps: 2\n", doc(&blocks, &wires));
    let m = Model::load(&y).unwrap();
    assert_eq!(m.tags().map(|t| t.0).collect::<Vec<_>>(), ["tb", "ta"]);
    let y = format!("{}publish: [c.out]\n", doc(&blocks, &wires));
    let e = err(&y);
    assert!(e.contains("c.out") && e.contains("publish"), "{e}");
}

#[test]
fn product_expression_and_binary_input() {
    let blocks = "
      {id: a, type: input, params: {tag: a, default: 3}},
      {id: b, type: input, params: {tag: b, kind: binary, default: 1}},
      {id: p, type: product, params: {n: 2}},
      {id: e, type: expression, params: {expr: 'in1 - 2 * in2 + `x`.y', n: 2}},
      {id: s, type: sum, params: {signs: '-+'}},
      {id: op, type: output, params: {tag: op}},
      {id: oe, type: output, params: {tag: oe}},
      {id: os, type: output, params: {tag: os}},
      {id: ob, type: output, params: {tag: ob, kind: binary}}";
    let wires = [
        w("a.out", "p.in1"),
        w("b.out", "p.in2"),
        w("a.out", "e.in1"),
        w("p.out", "e.in2"),
        w("a.out", "s.in1"),
        w("p.out", "s.in2"),
        w("p.out", "op.in"),
        w("e.out", "oe.in"),
        w("s.out", "os.in"),
        w("b.out", "ob.in"),
    ]
    .join(",");
    // `x.y` is not a symbol: the expression is checked against its inputs and the params at load
    assert!(err(&doc(blocks, &wires)).contains("block e"));
    let blocks = blocks.replace(" + `x`.y", "");
    let mut m = Model::load(&doc(&blocks, &wires)).unwrap();
    m.apply_writes(&[("a".into(), Value::Analog(4.0))]);
    assert_eq!(analog(&m, "op"), 4.0);
    assert_eq!(analog(&m, "oe"), 4.0 - 8.0);
    assert_eq!(analog(&m, "os"), -4.0 + 4.0);
    assert_eq!(m.get("ob"), Some(Value::Binary(true)));
    assert!(m
        .write_spec("b")
        .is_some_and(|s| s.kind == ferrofire::model::Kind::Binary));
}

#[test]
fn negative_and_parameterised_numbers() {
    let blocks = [
        "{id: c, type: constant, params: {value: -2.5}}".to_string(),
        "{id: g, type: gain, params: {gain: '-k * 2'}}".into(),
        y("o", "yy"),
    ]
    .join(",");
    let wires = [w("c.out", "g.in"), w("g.out", "o.in")].join(",");
    let yaml =
        format!("version: 2\ndt: 0.1\nparams: {{k: 3}}\nblocks: [{blocks}]\nwires: [{wires}]\n");
    assert_eq!(analog(&Model::load(&yaml).unwrap(), "yy"), 15.0);
}

#[test]
fn algebraic_loop_names_blocks() {
    let e = err(&doc(
        &[g("g1"), g("g2")].join(","),
        &[w("g1.out", "g2.in"), w("g2.out", "g1.in")].join(","),
    ));
    assert!(
        e.contains("cycle") && e.contains("g1") && e.contains("g2"),
        "{e}"
    );
    // a block feeding itself, and a v1 loop keep their one-name message
    let e = err(&doc(&g("g"), &w("g.out", "g.in")));
    assert!(e.contains("cycle") && e.contains("g.out"), "{e}");
    let e = err("version: 1\ndt: 0.1\noutputs:\n  a: {type: analog, expr: b}\n  b: {type: analog, expr: a}\n");
    assert!(e.contains("cycle") && e.contains("`a`, `b`"), "{e}");
}

#[test]
fn round_trips_yaml() {
    let d = parse(V2_GAIN_SUM).unwrap();
    assert_eq!(parse(&to_yaml(&d)).unwrap(), d);
    assert_eq!(d.params, vec![("k".to_string(), 3.0)]);
    assert_eq!(d.blocks[0].at, Some([0.0, 0.0]));
    let with_publish = parse(&format!("{V2_GAIN_SUM}publish: ['y']\nsubsteps: 2\n")).unwrap();
    assert_eq!(parse(&to_yaml(&with_publish)).unwrap(), with_publish);
    assert_eq!(with_publish.substeps, Some(2));
    assert_eq!(with_publish.publish, Some(vec!["y".to_string()]));
}

#[test]
fn check_and_explain_accept_v2() {
    let dir = std::env::temp_dir().join(format!("ff-diagram-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("m.yaml");
    std::fs::write(&f, V2_GAIN_SUM).unwrap();
    let bin = env!("CARGO_BIN_EXE_ferrofire");
    let o = Command::new(bin)
        .args(["check", f.to_str().unwrap(), "--steps", "2"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("y=6.000000"));
    let o = Command::new(bin)
        .args(["explain", f.to_str().unwrap(), "y"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success() && out.contains("s.out"), "{out}");
    std::fs::remove_dir_all(dir).ok();
}

// ---- task 2: dynamic, discrete and logic blocks ----------------------------------------------------------------

fn inp(id: &str) -> String {
    format!("{{id: {id}, type: input, params: {{tag: {id}, default: 0}}}}")
}
/// `u` -> `block` (its `in` port, `out` port) -> output `y`.
fn harness(block: &str) -> Model {
    let blocks = [inp("u"), block.to_string(), y("o", "y")].join(",");
    let wires = [w("u.out", "b.in"), w("b.out", "o.in")].join(",");
    Model::load(&doc(&blocks, &wires)).unwrap()
}
fn write(m: &mut Model, tag: &str, x: f64) {
    m.apply_writes(&[(tag.into(), Value::Analog(x))]);
}
fn run(m: &mut Model, steps: usize) -> f64 {
    (0..steps).for_each(|_| m.step(0.1));
    analog(m, "y")
}
fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}");
}

#[test]
fn lag_reaches_63pct_at_t() {
    let mut m = harness("{id: b, type: lag, params: {k: 1, t: 1}}");
    write(&mut m, "u", 1.0);
    near(run(&mut m, 10), 0.632, 1e-3);
    let mut m = harness("{id: b, type: lag, params: {k: 2, t: 1}}");
    write(&mut m, "u", 1.0);
    near(run(&mut m, 10), 1.264, 2e-3);
}

#[test]
fn lead_lag_steps_to_the_lead_ratio() {
    let mut m = harness("{id: b, type: lead_lag, params: {t1: 2, t2: 1}}");
    write(&mut m, "u", 1.0);
    near(analog(&m, "y"), 2.0, 1e-9); // x = 0: y = (t1/t2) u at once
    near(run(&mut m, 100), 1.0, 1e-3); // settles at u
}

#[test]
fn rate_limiter_caps_slope() {
    let mut m = harness("{id: b, type: rate_limiter, params: {rise: 2, fall: 1}}");
    write(&mut m, "u", 5.0);
    near(run(&mut m, 5), 1.0, 1e-9);
    write(&mut m, "u", -5.0);
    near(run(&mut m, 5), 0.5, 1e-9);
}

#[test]
fn integrator_clamps_and_resets() {
    let blocks = [
        inp("u"),
        "{id: r, type: input, params: {tag: r, kind: binary, default: 0}}".into(),
        "{id: b, type: integrator, params: {k: 1, max: 3, min: -3, reset_value: 0.5}}".into(),
        y("o", "y"),
    ]
    .join(",");
    let wires = [
        w("u.out", "b.in"),
        w("r.out", "b.reset"),
        w("b.out", "o.in"),
    ]
    .join(",");
    let mut m = Model::load(&doc(&blocks, &wires)).unwrap();
    write(&mut m, "u", 1.0);
    near(run(&mut m, 50), 3.0, 1e-9);
    m.apply_writes(&[("r".into(), Value::Binary(true))]);
    near(run(&mut m, 1), 0.5, 1e-9);
    m.apply_writes(&[("r".into(), Value::Binary(false))]);
    write(&mut m, "u", -1.0);
    near(run(&mut m, 100), -3.0, 1e-9);
    // without a wired reset, and with an initial value
    let mut m = harness("{id: b, type: integrator, params: {k: 2, init: 1}}");
    near(analog(&m, "y"), 1.0, 1e-12);
    write(&mut m, "u", 1.0);
    near(run(&mut m, 10), 3.0, 1e-9);
}

#[test]
fn pid_no_windup() {
    for sign in [1.0, -1.0] {
        let mut m =
            harness("{id: b, type: pid, params: {kp: 0.1, ki: 1, kd: 0, tf: 1, min: -1, max: 1}}");
        write(&mut m, "u", 5.0 * sign);
        near(run(&mut m, 100), sign, 1e-12); // 10 s at the limit
        write(&mut m, "u", -5.0 * sign);
        let out = run(&mut m, 2) * sign;
        assert!(out < 1.0, "still wound up: {out}");
    }
}

#[test]
fn pid_derivative_is_filtered() {
    let mut m =
        harness("{id: b, type: pid, params: {kp: 0, ki: 0, kd: 1, tf: 1, min: -10, max: 10}}");
    write(&mut m, "u", 1.0);
    near(analog(&m, "y"), 1.0, 1e-9);
    near(run(&mut m, 10), (-1f64).exp(), 1e-3);
}

#[test]
fn unit_delay_is_one_step() {
    let mut m = harness("{id: b, type: unit_delay, params: {init: 1}}");
    near(analog(&m, "y"), 1.0, 0.0);
    write(&mut m, "u", 3.0);
    near(analog(&m, "y"), 1.0, 0.0);
    near(run(&mut m, 1), 3.0, 0.0);
    write(&mut m, "u", 7.0);
    near(run(&mut m, 1), 7.0, 0.0);
}

#[test]
fn zoh_holds_for_period() {
    let mut m = harness("{id: b, type: zoh, params: {period: 0.5}}");
    let ys: Vec<f64> = (1..=10)
        .map(|k| {
            write(&mut m, "u", f64::from(k));
            run(&mut m, 1)
        })
        .collect();
    assert_eq!(ys, [0., 0., 0., 0., 5., 5., 5., 5., 5., 10.]);
}

#[test]
fn lookup1d_interpolates_and_holds() {
    let mut m = harness("{id: b, type: lookup1d, params: {x: [0, 1, 2], y: [0, 10, 0]}}");
    for (x, want) in [
        (-4.0, 0.0),
        (0.0, 0.0),
        (0.5, 5.0),
        (1.0, 10.0),
        (1.5, 5.0),
        (3.0, 0.0),
    ] {
        write(&mut m, "u", x);
        near(analog(&m, "y"), want, 1e-12);
    }
    let mut m = harness("{id: b, type: lookup1d, params: {x: [-2], y: [7]}}");
    write(&mut m, "u", 1.0);
    near(analog(&m, "y"), 7.0, 0.0);
}

#[test]
fn lookup1d_rejects_unsorted_x() {
    for (xs, ys) in [
        ("[0, 2, 1]", "[0, 1, 2]"),
        ("[0, 1, 1]", "[0, 1, 2]"),
        ("[0, 1]", "[0, 1, 2]"),
        ("[]", "[]"),
    ] {
        let b = format!("{{id: b, type: lookup1d, params: {{x: {xs}, y: {ys}}}}}");
        let e = err(&doc(
            &[inp("u"), b, y("o", "y")].join(","),
            &[w("u.out", "b.in"), w("b.out", "o.in")].join(","),
        ));
        let want = if xs == "[0, 1]" || xs == "[]" {
            "same, non-zero length"
        } else {
            "strictly increasing"
        };
        assert!(e.contains("block b") && e.contains(want), "{e}");
    }
}

#[test]
fn task2_param_guards() {
    let cases = [
        (
            "{id: b, type: integrator, params: {k: 1, min: 5, max: 1}}",
            "min <= max",
        ),
        (
            "{id: b, type: lag, params: {k: 1, t: 0}}",
            "`t` must be greater than 0",
        ),
        (
            "{id: b, type: lead_lag, params: {t1: 1, t2: 0}}",
            "`t2` must be greater",
        ),
        (
            "{id: b, type: pid, params: {kp: 1, ki: 1, kd: 1, tf: 0, min: 0, max: 1}}",
            "`tf` must be greater",
        ),
        (
            "{id: b, type: zoh, params: {period: -1}}",
            "`period` must be greater",
        ),
        ("{id: b, type: lag, params: {k: 1}}", "`t`"),
        ("{id: b, type: lead_lag, params: {t1: 1}}", "`t2`"),
        ("{id: b, type: pid, params: {kp: 1}}", "`ki`"),
        ("{id: b, type: zoh, params: {}}", "`period`"),
        ("{id: b, type: integrator, params: {}}", "`k`"),
        ("{id: b, type: and, params: {n: 0}}", "`n`"),
        ("{id: b, type: or, params: {n: 99}}", "`n`"),
    ];
    for (b, want) in cases {
        let e = err(&doc(
            &[inp("u"), b.into(), y("o", "y")].join(","),
            &[w("u.out", "b.in"), w("b.out", "o.in")].join(","),
        ));
        assert!(e.contains("block b") && e.contains(want), "{b}: {e}");
    }
}

#[test]
fn init_and_reset_value_take_expressions() {
    let mut m = harness("{id: b, type: integrator, params: {k: 1, init: 2 + 1}}");
    near(run(&mut m, 0), 3.0, 0.0);
    let m = harness("{id: b, type: zoh, params: {period: 0.2, init: 4}}");
    near(analog(&m, "y"), 4.0, 0.0);
    let mut m = harness("{id: b, type: unit_delay, params: {init: 1 + 1}}");
    near(analog(&m, "y"), 2.0, 0.0);
    m.step(0.1);
}

#[test]
fn switch_and_logic() {
    let blocks = [
        inp("a"),
        inp("b"),
        inp("c"),
        "{id: sw, type: switch}".into(),
        "{id: cm, type: compare, params: {op: '>='}}".into(),
        "{id: an, type: and, params: {n: 2}}".into(),
        "{id: orr, type: or, params: {n: 2}}".into(),
        "{id: nt, type: not}".into(),
        y("o1", "ys"),
        y("o2", "ya"),
        y("o3", "yo"),
        y("o4", "yn"),
    ]
    .join(",");
    let wires = [
        w("c.out", "sw.cond"),
        w("a.out", "sw.in1"),
        w("b.out", "sw.in2"),
        w("a.out", "cm.in1"),
        w("b.out", "cm.in2"),
        w("cm.out", "an.in1"),
        w("c.out", "an.in2"),
        w("cm.out", "orr.in1"),
        w("c.out", "orr.in2"),
        w("c.out", "nt.in"),
        w("sw.out", "o1.in"),
        w("an.out", "o2.in"),
        w("orr.out", "o3.in"),
        w("nt.out", "o4.in"),
    ]
    .join(",");
    let mut m = Model::load(&doc(&blocks, &wires)).unwrap();
    for (a, b, c) in [
        (1.0, 2.0, 0.0),
        (2.0, 1.0, 1.0),
        (2.0, 2.0, 5.0),
        (1.0, 3.0, 5.0),
    ] {
        for (t, x) in [("a", a), ("b", b), ("c", c)] {
            write(&mut m, t, x);
        }
        let (ge, c1) = (f64::from(a >= b), f64::from(c != 0.0));
        assert_eq!(analog(&m, "ys"), if c != 0.0 { a } else { b });
        assert_eq!(analog(&m, "ya"), ge * c1);
        assert_eq!(analog(&m, "yo"), f64::from(ge + c1 > 0.0));
        assert_eq!(analog(&m, "yn"), 1.0 - c1);
    }
}

#[test]
fn compare_ops() {
    for (op, want) in [
        ("<", [1., 0., 0.]),
        ("<=", [1., 1., 0.]),
        (">", [0., 0., 1.]),
        (">=", [0., 1., 1.]),
        ("==", [0., 1., 0.]),
        ("!=", [1., 0., 1.]),
    ] {
        let blocks = [
            inp("a"),
            inp("b"),
            format!("{{id: b1, type: compare, params: {{op: '{op}'}}}}"),
            y("o", "y"),
        ]
        .join(",");
        let wires = [
            w("a.out", "b1.in1"),
            w("b.out", "b1.in2"),
            w("b1.out", "o.in"),
        ]
        .join(",");
        let mut m = Model::load(&doc(&blocks, &wires)).unwrap();
        write(&mut m, "b", 1.0);
        for (a, want) in [0.0, 1.0, 2.0].into_iter().zip(want) {
            write(&mut m, "a", a);
            assert_eq!(analog(&m, "y"), want, "{op} {a}");
        }
    }
    let blocks = [
        inp("a"),
        inp("b"),
        "{id: b1, type: compare, params: {op: '=>'}}".into(),
    ]
    .join(",");
    let e = err(&doc(
        &blocks,
        &[w("a.out", "b1.in1"), w("b.out", "b1.in2")].join(","),
    ));
    assert!(e.contains("block b1") && e.contains("op"), "{e}");
}

#[test]
fn shaping_blocks_saturation_and_deadband() {
    let mut m = harness("{id: b, type: saturation, params: {min: -1, max: 2}}");
    for (x, want) in [(-5.0, -1.0), (0.5, 0.5), (9.0, 2.0)] {
        write(&mut m, "u", x);
        near(analog(&m, "y"), want, 0.0);
    }
    let mut m = harness("{id: b, type: deadband, params: {width: 1}}");
    for (x, want) in [(-3.0, -2.0), (-0.5, 0.0), (0.5, 0.0), (3.0, 2.0)] {
        write(&mut m, "u", x);
        near(analog(&m, "y"), want, 1e-12);
    }
}

// ---- task 3: power blocks ------------------------------------------------------------------------------------

/// The 3-bus feeder of data/models/pump-station.yaml with its 0.4 MW load, as a diagram.
const FEEDER: &str = "
version: 2
dt: 0.1
blocks:
  - {id: b1, type: bus, params: {number: 1, type: slack, base_kv: 13.8}}
  - {id: b2, type: bus, params: {number: 2, type: pq, base_kv: 13.8}}
  - {id: b3, type: bus, params: {number: 3, type: pq, base_kv: 13.8}}
  - {id: l12, type: line, params: {r: 0.01, x: 0.05, rate: 10}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08, rate: 10}}
  - {id: g1, type: generator, params: {pg: 0, qg: 0, vg: 1.0, qmax: 50, qmin: -50, pmax: 50, pmin: 0}}
  - {id: ld, type: load, params: {p_mw: 0.4, q_mvar: 0.2}}
  - {id: v3, type: output, params: {tag: v3}}
  - {id: a3, type: output, params: {tag: a3}}
  - {id: p23, type: output, params: {tag: p23}}
  - {id: pg, type: output, params: {tag: pg}}
wires:
  - {from: b1.t, to: l12.a}
  - {from: l12.b, to: b2.t}
  - {from: b2.t, to: l23.a}
  - {from: b3.t, to: l23.b}
  - {from: g1.t, to: b1.t}
  - {from: ld.t, to: b3.t}
  - {from: b3.voltage, to: v3.in}
  - {from: b3.angle, to: a3.in}
  - {from: l23.p_from, to: p23.in}
  - {from: g1.p, to: pg.in}
";

const FEEDER_V1: &str = "
version: 1
dt: 0.1
power:
  tags: pypower
  islands: deenergize
  inline:
    baseMVA: 100
    buses:    [{id: 1, type: slack, vm: 1.0, base_kv: 13.8}, {id: 2, type: pq, base_kv: 13.8}, {id: 3, type: pq, pd: 0.4, qd: 0.2, base_kv: 13.8}]
    branches: [{from: 1, to: 2, r: 0.01, x: 0.05, rate: 10}, {from: 2, to: 3, r: 0.02, x: 0.08, rate: 10}]
    gens:     [{bus: 1, pg: 0, qg: 0, vg: 1.0, qmax: 50, qmin: -50, pmax: 50, pmin: 0}]
";

#[test]
fn three_bus_matches_pump_station_case() {
    let (a, b) = (
        Model::load(FEEDER).unwrap(),
        Model::load(FEEDER_V1).unwrap(),
    );
    for t in [
        "bus-3.voltage",
        "bus-3.angle",
        "bus-2.voltage",
        "generator-1_bus-1.mw",
    ] {
        assert!((analog(&a, t) - analog(&b, t)).abs() < 1e-9, "{t}");
    }
    // the lowered signals read the same tags
    assert_eq!(analog(&a, "v3"), analog(&a, "bus-3.voltage"));
    assert_eq!(analog(&a, "a3"), analog(&a, "bus-3.angle"));
    assert_eq!(analog(&a, "pg"), analog(&a, "generator-1_bus-1.mw"));
    // the line delivers the load at bus 3 plus its own losses
    let p = analog(&a, "p23");
    assert!(p > 0.4 && p < 0.41, "{p}");
}

/// The only generator trips: the grid is dead, with no old voltages, and it comes back with the generator.
#[test]
fn a_grid_with_no_unit_left_is_dead_until_one_is_back() {
    let mut m = Model::load(FEEDER).unwrap();
    let live = analog(&m, "v3");
    assert!(live > 0.9, "{live}");
    let gen = "generator-1_bus-1.active";
    m.apply_writes(&[(gen.into(), Value::Binary(false))]);
    m.step(0.1);
    for t in [
        "v3",
        "p23",
        "bus-1.voltage",
        "bus-3.angle",
        "generator-1_bus-1.mw",
    ] {
        assert_eq!(analog(&m, t), 0.0, "{t}");
    }
    assert_eq!(m.get("bus-alert.active"), Some(Value::Binary(false)));
    m.apply_writes(&[(gen.into(), Value::Binary(true))]);
    m.step(0.1);
    near(analog(&m, "v3"), live, 1e-9);
}

#[test]
fn power_tags_published_like_pypower() {
    let (a, b) = (
        Model::load(FEEDER).unwrap(),
        Model::load(FEEDER_V1).unwrap(),
    );
    let names = |m: &Model| m.tags().map(|t| t.0.to_string()).collect::<Vec<_>>();
    let (na, nb) = (names(&a), names(&b));
    assert_eq!(na[..4], ["v3", "a3", "p23", "pg"]);
    assert_eq!(na[4..], nb[..]);
}

const TRIP: &str = "
version: 2
dt: 0.1
blocks:
  - {id: b1, type: bus, params: {number: 1, type: slack}}
  - {id: b2, type: bus, params: {number: 2, type: pq}}
  - {id: b3, type: bus, params: {number: 3, type: pq}}
  - {id: l12, type: line, params: {r: 0.01, x: 0.05}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08}}
  - {id: br, type: breaker, params: {on: l23}}
  - {id: g1, type: generator, params: {vg: 1.0}}
  - {id: ld, type: load, params: {p_mw: 0.4, q_mvar: 0.2}}
  - {id: trip, type: input, params: {tag: trip, kind: binary, default: 0}}
  - {id: nt, type: not}
  - {id: cl, type: output, params: {tag: cl}}
  - {id: act, type: output, params: {tag: act, kind: binary}}
  - {id: pf, type: output, params: {tag: pf}}
wires:
  - {from: br.closed, to: cl.in}
  - {from: l23.active, to: act.in}
  - {from: l23.p_from, to: pf.in}
  - {from: b1.t, to: l12.a}
  - {from: l12.b, to: b2.t}
  - {from: b2.t, to: l23.a}
  - {from: b3.t, to: l23.b}
  - {from: g1.t, to: b1.t}
  - {from: ld.t, to: b3.t}
  - {from: trip.out, to: nt.in}
  - {from: nt.out, to: br.closed}
";

#[test]
fn wired_breaker_trips_line() {
    let mut m = Model::load(TRIP).unwrap();
    let on = |m: &Model| m.get("branch-1_2-3.active") == Some(Value::Binary(true));
    assert!(on(&m) && analog(&m, "bus-3.voltage") > 0.9);
    assert_eq!(
        (analog(&m, "cl"), m.get("act")),
        (1.0, Some(Value::Binary(true)))
    );
    m.apply_writes(&[("trip".into(), Value::Binary(true))]);
    m.step(0.1); // a drive takes effect at the next step, as in v1
    assert!(!on(&m));
    assert_eq!(analog(&m, "bus-3.voltage"), 0.0);
    assert_eq!((analog(&m, "cl"), analog(&m, "pf")), (0.0, 0.0));
    assert_eq!(m.get("act"), Some(Value::Binary(false)));
    m.apply_writes(&[("trip".into(), Value::Binary(false))]);
    m.step(0.1);
    assert!(on(&m) && analog(&m, "pf") > 0.4);
}

#[test]
fn driven_tag_write_refused() {
    let mut m = Model::load(TRIP).unwrap();
    let tag = "branch-1_2-3.active";
    assert_eq!(
        m.write_refusal(tag).unwrap(),
        format!("`{tag}` is driven by wire nt.out -> br.closed")
    );
    assert!(!m.writable(tag) && m.write_spec(tag).is_none());
    assert_eq!(
        m.apply_writes(&[(tag.into(), Value::Binary(false))]),
        vec![tag.to_string()]
    );
    m.step(0.1);
    assert_eq!(m.get(tag), Some(Value::Binary(true)));
    // an undriven power tag stays writable and has no refusal
    assert!(m.write_refusal("branch-1_1-2.active").is_none() && m.writable("branch-1_1-2.active"));
    assert!(m.write_refusal("trip").is_none());
}

/// Replace `from` by `to` in the feeder and expect the load to fail naming `needs`.
fn bad_net(from: &str, to: &str, needs: &[&str]) {
    let e = err(&FEEDER.replace(from, to));
    assert!(needs.iter().all(|n| e.contains(n)), "{e}");
}

#[test]
fn rejects_bad_network() {
    bad_net("  - {from: ld.t, to: b3.t}\n", "", &["ld", "terminal `t`"]);
    bad_net(
        "{from: b3.t, to: l23.b}",
        "{from: b2.t, to: l23.b}",
        &["l23", "same bus"],
    );
    bad_net("number: 3", "number: 2", &["b3", "bus number 2", "b2"]);
    bad_net(
        "{from: g1.t, to: b1.t}",
        "{from: g1.t, to: ld.t}",
        &["g1", "bus"],
    );
    bad_net(
        "{from: b2.t, to: l23.a}",
        "{from: b2.t, to: b3.t}",
        &["two buses"],
    );
    bad_net("type: slack", "type: bogus", &["b1", "bogus"]);
}

#[test]
fn rejects_bad_power_params() {
    let e = err(&TRIP.replace("on: l23", "on: b1"));
    assert!(e.contains("br") && e.contains("b1"), "{e}");
    let e = err(&TRIP.replace("r: 0.01, x: 0.05", "r: 0, x: 0"));
    assert!(e.contains("l12"), "{e}");
    let e = err(&TRIP.replace("number: 1", "number: 1.5"));
    assert!(e.contains("b1"), "{e}");
}

/// Flows at the slack's only line, with `l12` swapped for `to`: its from-end flow is exactly what the generator makes.
fn slack_flows_balance(to: &str) {
    let y = FEEDER
        .replace("{id: l12, type: line, params: {r: 0.01, x: 0.05, rate: 10}}", to)
        .replace("  - {id: pg, type: output, params: {tag: pg}}\n", "  - {id: pg, type: output, params: {tag: pg}}\n  - {id: qg, type: output, params: {tag: qg}}\n  - {id: pf, type: output, params: {tag: pf}}\n  - {id: qf, type: output, params: {tag: qf}}\n")
        .replace("  - {from: g1.p, to: pg.in}\n", "  - {from: g1.p, to: pg.in}\n  - {from: g1.q, to: qg.in}\n  - {from: l12.p_from, to: pf.in}\n  - {from: l12.q_from, to: qf.in}\n");
    let m = Model::load(&y).unwrap();
    assert!(analog(&m, "pg") > 0.4 && analog(&m, "qg").abs() > 0.01);
    assert!((analog(&m, "pg") - analog(&m, "pf")).abs() < 1e-6, "{to}");
    assert!((analog(&m, "qg") - analog(&m, "qf")).abs() < 1e-6, "{to}");
}

#[test]
fn branch_flows_balance_the_slack() {
    slack_flows_balance("{id: l12, type: line, params: {r: 0.01, x: 0.05, b: 0.04}}");
    slack_flows_balance(
        "{id: l12, type: transformer, params: {r: 0.01, x: 0.05, tap: 0.98, shift: 5}}",
    );
    slack_flows_balance(
        "{id: l12, type: transformer, params: {r: 0.01, x: 0.05, tap: 1.05, shift: -7}}",
    );
}

const DRIVEN: &str = "
version: 2
dt: 0.1
blocks:
  - {id: b1, type: bus, params: {number: 1, type: slack}}
  - {id: b2, type: bus, params: {number: 2, type: pq}}
  - {id: b3, type: bus, params: {number: 3, type: pv}}
  - {id: la, type: line, params: {r: 0.01, x: 0.05}}
  - {id: lb, type: line, params: {r: 0.01, x: 0.05}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08}}
  - {id: g1, type: generator, params: {vg: 1.0, pmax: 100}}
  - {id: g3, type: generator, params: {vg: 1.0, pg: 5, pmax: 100, h_s: 4}}
  - {id: g4, type: generator, params: {vg: 1.0, pg: 1, pmax: 100}}
  - {id: ld, type: load}
  - {id: sl, type: load}
  - {id: pset, type: input, params: {tag: pset, default: 20}}
  - {id: pl, type: input, params: {tag: pl, default: 10}}
  - {id: ps1, type: input, params: {tag: ps1, default: 77}}
  - {id: o_ld, type: output, params: {tag: o_ld}}
  - {id: o_q, type: output, params: {tag: o_q}}
  - {id: o_on, type: output, params: {tag: o_on}}
  - {id: o_g3, type: output, params: {tag: o_g3}}
wires:
  - {from: b1.t, to: la.a}
  - {from: b1.t, to: lb.a}
  - {from: la.b, to: b2.t}
  - {from: lb.b, to: b2.t}
  - {from: b2.t, to: l23.a}
  - {from: l23.b, to: b3.t}
  - {from: g1.t, to: b1.t}
  - {from: g3.t, to: b3.t}
  - {from: g4.t, to: b3.t}
  - {from: ld.t, to: b2.t}
  - {from: sl.t, to: b1.t}
  - {from: pset.out, to: g3.p_set}
  - {from: pl.out, to: ld.p}
  - {from: ps1.out, to: g1.p_set}
  - {from: ld.p, to: o_ld.in}
  - {from: ld.q, to: o_q.in}
  - {from: g3.online, to: o_on.in}
  - {from: g3.p, to: o_g3.in}
";

#[test]
fn wired_inputs_drive_power_tags() {
    let mut m = Model::load(DRIVEN).unwrap();
    m.step(0.1);
    // g3 is the first generator on bus 3, g4 the second; ld is the only load of bus 2
    assert_eq!(analog(&m, "load-1_bus-2.mw"), 10.0);
    assert_eq!(analog(&m, "o_ld"), 10.0);
    assert_eq!(analog(&m, "o_q"), analog(&m, "load-1_bus-2.mvar"));
    assert_eq!(analog(&m, "generator-1_bus-3.mw"), 20.0);
    assert_eq!(analog(&m, "o_g3"), 20.0);
    assert_eq!(analog(&m, "generator-2_bus-3.mw"), 1.0);
    assert_eq!(analog(&m, "o_on"), 1.0);
    // a slack generator's set point drives nothing: its output is the balance
    assert!(analog(&m, "generator-1_bus-1.mw") < 0.0); // 10 MW of load, 21 MW of other generation
                                                       // the parallel line is the second `1_2` branch
    assert!(m.tags().any(|t| t.0 == "branch-2_1-2.active"));
    // nothing wired and nothing drawn: no device, no tag
    assert!(m.tags().all(|t| t.0 != "load-1_bus-1.mw"));
    m.apply_writes(&[("pl".into(), Value::Analog(30.0))]);
    m.step(0.1);
    assert_eq!(analog(&m, "load-1_bus-2.mw"), 30.0);
}

#[test]
fn rejects_bad_power_wiring() {
    let two_loads = DRIVEN.replace("{from: sl.t, to: b1.t}", "{from: sl.t, to: b2.t}");
    let e = err(&two_loads);
    assert!(
        e.contains("sl") && e.contains("ld") && e.contains("bus 2"),
        "{e}"
    );
    let e = err(&DRIVEN.replace("{from: pl.out, to: ld.p}", "{from: pl.out, to: ld.t}"));
    assert!(e.contains("electrical terminal"), "{e}");
    let e = err(&DRIVEN.replace(
        "{from: g1.t, to: b1.t}",
        "{from: g1.t, to: b1.t}\n  - {from: g1.t, to: b2.t}",
    ));
    assert!(
        e.contains("g1") && e.contains("b1") && e.contains("b2"),
        "{e}"
    );
    let blocks = "  - {id: k1, type: breaker, params: {on: la}}\n  - {id: k2, type: breaker, params: {on: la}}\n  - {id: c, type: constant, params: {value: 1}}\n";
    let wires = "  - {from: c.out, to: k1.closed}\n  - {from: c.out, to: k2.closed}\n";
    let e = err(&DRIVEN
        .replace(
            "  - {id: ld, type: load}\n",
            &format!("  - {{id: ld, type: load}}\n{blocks}"),
        )
        .replace("wires:\n", &format!("wires:\n{wires}")));
    assert!(e.contains("k2") && e.contains("branch-1_1-2.active"), "{e}");
}

// ---- task 5: system frequency, governor and AGC -----------------------------------------------------------------

/// Two buses, a slack and a PV generator (each with a governor), one load at bus 2. `slack_set` is the slack's
/// governor set point, `agc` adds the AGC block with the natural bias.
fn grid(slack_set: f64, agc: bool) -> String {
    let part = if agc { 0.5 } else { 0.0 };
    let gov = |id: &str, set: f64| {
        format!(
            "{{id: {id}, type: governor, params: {{rating_mw: 100, p_min: 0, p_max: 200, participation: {part}}}}}, \
             {{id: {id}_set, type: constant, params: {{value: {set}}}}}"
        )
    };
    let wires = |g: &str| {
        format!(
            "{{from: sf.dw, to: {g}.dw}}, {{from: {g}_set.out, to: {g}.p_set}}, {{from: {g}.pm, to: {g}_gen.p_set}}"
        )
    };
    let agc_blocks = "{id: agc, type: agc, params: {bias_mw_per_hz: 68.3333, limit_mw: 100}},\n  \
                      {id: z, type: output, params: {tag: z}},";
    let agc_wires =
        "{from: sf.df_hz, to: agc.df_hz}, {from: agc.z, to: gs.agc}, {from: agc.z, to: gp.agc}, \
                     {from: agc.z, to: z.in},";
    format!(
        "version: 2
dt: 0.1
blocks: [
  {{id: b1, type: bus, params: {{number: 1, type: slack}}}},
  {{id: b2, type: bus, params: {{number: 2, type: pv}}}},
  {{id: l12, type: line, params: {{r: 0.01, x: 0.05}}}},
  {{id: gs_gen, type: generator, params: {{vg: 1.0, pmax: 200, qmin: -100, qmax: 100, h_s: 5}}}},
  {{id: gp_gen, type: generator, params: {{vg: 1.0, pmax: 200, qmin: -100, qmax: 100, h_s: 3}}}},
  {{id: ld, type: load, params: {{p_mw: 80}}}},
  {{id: sf, type: system_frequency}},
  {gs}, {gp},
  {agc_blocks}
  {{id: hz, type: output, params: {{tag: hz}}}},
  {{id: df, type: output, params: {{tag: df}}}},
  {{id: dw, type: output, params: {{tag: dw}}}},
  {{id: h, type: output, params: {{tag: h}}}},
]
wires: [
  {{from: b1.t, to: l12.a}}, {{from: l12.b, to: b2.t}}, {{from: gs_gen.t, to: b1.t}},
  {{from: gp_gen.t, to: b2.t}}, {{from: ld.t, to: b2.t}},
  {{from: sf.hz, to: hz.in}}, {{from: sf.df_hz, to: df.in}}, {{from: sf.dw, to: dw.in}}, {{from: sf.h, to: h.in}},
  {ws}, {wp},
  {agc_w}
]
",
        gs = gov("gs", slack_set),
        gp = gov("gp", 50.0),
        agc_blocks = if agc { agc_blocks } else { "" },
        ws = wires("gs"),
        wp = wires("gp"),
        agc_w = if agc { agc_wires } else { "" },
    )
}

/// The slack's solved output at t = 0 with the PV unit at 50 MW.
fn balanced() -> f64 {
    analog(
        &Model::load(&grid(0.0, false)).unwrap(),
        "generator-1_bus-1.mw",
    )
}

fn settle(m: &mut Model, seconds: f64) {
    (0..(seconds / 0.1) as usize).for_each(|_| m.step(0.1));
}

#[test]
fn balanced_start_is_flat() {
    let mut m = Model::load(&grid(balanced(), false)).unwrap();
    let mut worst: f64 = 0.0;
    for _ in 0..100 {
        m.step(0.1);
        worst = worst.max(analog(&m, "df").abs());
    }
    assert!(worst < 1e-4, "{worst}");
    assert!(near_h(&m, 8.0));
}

fn near_h(m: &Model, h: f64) -> bool {
    (analog(m, "h") - h).abs() < 1e-9
}

#[test]
fn load_step_settles_at_droop() {
    let mut m = Model::load(&grid(balanced(), false)).unwrap();
    m.apply_writes(&[("load-1_bus-2.mw".into(), Value::Analog(100.0))]);
    settle(&mut m, 30.0);
    // two governors of 100 MW at 5 % droop on 100 MVA, damping 1
    let ss = -(20.0 / 100.0) / (2.0 * (100.0 / 100.0) / 0.05 + 1.0);
    let dw = analog(&m, "dw");
    assert!((dw - ss).abs() < 0.02 * ss.abs(), "{dw} vs {ss}");
    near(analog(&m, "hz"), 60.0 * (1.0 + dw), 1e-9);
}

#[test]
fn agc_restores_nominal() {
    let mut m = Model::load(&grid(balanced(), true)).unwrap();
    m.apply_writes(&[("load-1_bus-2.mw".into(), Value::Analog(100.0))]);
    settle(&mut m, 5.0);
    assert!(analog(&m, "hz") < 59.9);
    settle(&mut m, 115.0);
    near(analog(&m, "hz"), 60.0, 0.01);
    near(analog(&m, "z"), 20.0, 0.5);
}

#[test]
fn offline_generator_drops_inertia() {
    let mut m = Model::load(&grid(balanced(), false)).unwrap();
    assert!(near_h(&m, 8.0));
    m.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(false))]);
    settle(&mut m, 10.0);
    // the loaded island (bus 2, H = 3) becomes the reference island; the islanded slack's H = 5 is lost
    assert!(near_h(&m, 3.0));
    assert!(analog(&m, "dw").is_finite() && analog(&m, "hz").is_finite());
}

#[test]
fn no_generators_hold_frequency() {
    let m = format!(
        "version: 2\ndt: 0.1\nblocks: [{{id: sf, type: system_frequency}}, {}]\nwires: [{}]\n",
        y("o", "dw"),
        w("sf.dw", "o.in")
    );
    let mut m = Model::load(&m).unwrap();
    settle(&mut m, 5.0);
    assert_eq!(analog(&m, "dw"), 0.0);
}

#[test]
fn rejects_bad_frequency_blocks() {
    let g = grid(0.0, false);
    let e = err(&g.replace(
        "{id: sf, type: system_frequency}",
        "{id: sf, type: system_frequency}, {id: sf2, type: system_frequency}",
    ));
    assert!(
        e.contains("sf2") && e.contains("one system_frequency"),
        "{e}"
    );
    let e = err(&g.replace(
        "type: system_frequency}",
        "type: system_frequency, params: {f0: 0}}",
    ));
    assert!(e.contains("sf") && e.contains("f0"), "{e}");
    let e = err(&g.replace(
        "rating_mw: 100, p_min: 0, p_max: 200",
        "rating_mw: 100, p_min: 5, p_max: 1",
    ));
    assert!(e.contains("gs") && e.contains("p_min"), "{e}");
    let e = err(&g.replace("{from: sf.dw, to: gs.dw}, ", ""));
    assert!(e.contains("gs") && e.contains("dw"), "{e}");
}

#[test]
fn every_block_type_has_a_group_and_doc() {
    for t in ferrofire::model::diagram::registry() {
        assert!(
            [
                "signal",
                "control",
                "power",
                "frequency",
                "ibr",
                "water",
                "industrial",
                "hardware"
            ]
            .contains(&t.group),
            "{}: group `{}`",
            t.name,
            t.group
        );
        assert!(t.doc.ends_with('.'), "{}: doc `{}`", t.name, t.doc);
        assert!(t.doc.len() > 10, "{}: doc too short", t.name);
    }
}

// ---- studio plan 5a task 1: fluid wiring -------------------------------------------------------------------------

fn tank(id: &str, extra: &str) -> String {
    format!("{{id: {id}, type: tank, params: {{area: 10, depth: 5, init: 1{extra}}}}}")
}
const VALVE: &str = "{id: v, type: valve, params: {cv: 1}}";
const CMD: &str = "{id: cmd, type: input, params: {tag: cmd, kind: analog, default: 1}}";

#[test]
fn rejects_bad_fluid_wiring() {
    let ok = [tank("t1", ""), tank("t2", ""), VALVE.into(), CMD.into()].join(",");
    let (a, b, k) = (
        "{from: v.a, to: t1.w}",
        "{from: v.b, to: t2.w}",
        "{from: cmd.out, to: v.cmd}",
    );
    Model::load(&doc(&ok, &[a, b, k].join(","))).unwrap();
    let bad = |blocks: &str, wires: &[&str], want: &str| {
        let e = err(&doc(blocks, &wires.join(",")));
        assert!(e.contains(want), "{want}: {e}");
    };
    let bus = "{id: bs, type: bus, params: {number: 1, type: slack}}";
    let withbus = format!("{ok},{bus}");
    bad(
        &withbus,
        &[a, b, k, "{from: v.a, to: bs.t}"],
        "a fluid terminal cannot be wired to an electrical terminal",
    );
    bad(
        &withbus,
        &[a, b, "{from: v.a, to: cmd.out}"],
        "a fluid terminal cannot be wired to a signal port",
    );
    bad(
        &ok,
        &[a, b, k, "{from: t1.w, to: t2.w}"],
        "joins two tanks or reservoirs; wire a valve, gate, weir or turbine between them",
    );
    let two_v = format!("{ok},{{id: v2, type: valve, params: {{cv: 1}}}}");
    bad(
        &two_v,
        &[
            a,
            b,
            k,
            "{from: cmd.out, to: v2.cmd}",
            "{from: v.a, to: v2.a}",
        ],
        "joins two links; wire each end to a tank or reservoir",
    );
    bad(
        &ok,
        &[a, b, k, "{from: v.a, to: t2.w}"],
        "block v: fluid terminal `a` is wired to both t1 and t2",
    );
    bad(&ok, &[a, k], "block v: fluid terminal `b` is not connected");
    bad(&ok, &[b, k], "block v: fluid terminal `a` is not connected");
    bad(
        &ok,
        &[a, "{from: v.b, to: t1.w}", k],
        "block v: `a` and `b` both reach t1",
    );
    let r = format!(
        "{},{{id: r, type: reservoir}},{VALVE},{CMD}",
        tank("t1", "")
    );
    bad(
        &r,
        &[k, "{from: v.a, to: t1.w}", "{from: v.b, to: r.w}"],
        "block r: needs param `head` or a wire into input `head`",
    );
    let r = format!(
        "{},{{id: r, type: reservoir, params: {{head: 0}}}},{VALVE},{CMD}",
        tank("t1", "")
    );
    let rw = [k, "{from: v.a, to: t1.w}", "{from: v.b, to: r.w}"];
    Model::load(&doc(&r, &rw.join(","))).unwrap();
    let blocks = |t: String, v: &str| {
        format!("{t},{{id: r, type: reservoir, params: {{head: 0}}}},{v},{CMD}")
    };
    for (t, v, want) in [
        (
            tank("t1", ", elev: 0").replace("init: 1", "init: 6"),
            VALVE,
            "block t1: param `init` must be within [0, depth]",
        ),
        (
            tank("t1", "").replace("init: 1", "init: -1"),
            VALVE,
            "block t1: param `init` must be within [0, depth]",
        ),
        (
            tank("t1", "").replace("area: 10", "area: 0"),
            VALVE,
            "block t1: param `area` must be greater than 0",
        ),
        (
            tank("t1", "").replace("depth: 5", "depth: 0"),
            VALVE,
            "block t1: param `depth` must be greater than 0",
        ),
        (
            tank("t1", ""),
            "{id: v, type: valve, params: {cv: 0}}",
            "block v: param `cv` must be greater than 0",
        ),
        (
            tank("t1", ""),
            "{id: v, type: valve, params: {cv: 1, stroke_s: 0}}",
            "block v: param `stroke_s` must be greater than 0",
        ),
        (
            tank("t1", ""),
            "{id: v, type: valve, params: {cv: 1, init: 2}}",
            "block v: param `init` must be within [0, 1]",
        ),
    ] {
        bad(&blocks(t, v), &rw, want);
    }
}

#[test]
fn rejects_bad_fluid_params() {
    let blocks = [
        (
            "spillway_gate",
            "width: 1, max_open: 1, crest: 0",
            "width",
            "0",
        ),
        (
            "spillway_gate",
            "width: 1, max_open: 1, crest: 0",
            "max_open",
            "0",
        ),
        (
            "spillway_gate",
            "width: 1, max_open: 1, crest: 0",
            "stroke_s",
            "0",
        ),
        ("turbine", "q_max: 1, h_rated: 1", "q_max", "0"),
        ("turbine", "q_max: 1, h_rated: 1", "h_rated", "0"),
        ("miter_gate", "cv_open: 1", "cv_open", "0"),
        ("miter_gate", "cv_open: 1", "stroke_s", "-1"),
        ("weir", "length: 1, crest: 0", "length", "0"),
        ("weir", "length: 1, crest: 0", "cw", "-1"),
        (
            "spillway_gate",
            "width: 1, max_open: 1, crest: 0",
            "cd",
            "0",
        ),
    ];
    for (ty, params, p, v) in blocks {
        let params = match params.contains(&format!("{p}: ")) {
            true => params.replace(&format!("{p}: 1"), &format!("{p}: {v}")),
            false => format!("{params}, {p}: {v}"),
        };
        let e = err(&doc(
            &format!("{{id: b, type: {ty}, params: {{{params}}}}}"),
            "",
        ));
        assert!(
            e.contains(&format!("block b: param `{p}` must be greater than 0")),
            "{e}"
        );
    }
    let e = err(&doc(
        "{id: b, type: miter_gate, params: {cv_open: 1, max_head: -1}}",
        "",
    ));
    assert!(
        e.contains("block b: param `max_head` must be at least 0"),
        "{e}"
    );
    let b = "{id: b, type: spillway_gate, params: {width: 1, max_open: 2, crest: 0, init: 3}}";
    let e = err(&doc(b, ""));
    assert!(
        e.contains("block b: param `init` must be within [0, max_open]"),
        "{e}"
    );
    for eta in ["0", "1.5"] {
        let b = format!("{{id: b, type: turbine, params: {{q_max: 1, h_rated: 1, eta: {eta}}}}}");
        let e = err(&doc(&b, ""));
        assert!(
            e.contains("block b: param `eta` must be within (0, 1]"),
            "{e}"
        );
    }
}

#[test]
fn rejects_bad_vessels() {
    let v = |p: &str| format!("{{id: v, type: vessel, params: {{{p}}}}}");
    let ok = "n: 2, at: [100, 200], length: 300, speed: 5";
    let bad = |p: &str, want: &str| {
        let e = err(&doc(&v(p), ""));
        assert!(e.contains(want), "{e}");
    };
    let at = "block v: param `at` needs 2 entries, each within [0, length]";
    bad("n: 2, at: [100], length: 300, speed: 5", at);
    bad("n: 2, at: [100, 301], length: 300, speed: 5", at);
    bad("n: 2, at: [-1, 200], length: 300, speed: 5", at);
    bad(
        "n: 1, at: [1], length: 300, speed: 5, x0: 301",
        "block v: param `x0` must be within [0, length]",
    );
    bad(
        "n: 1, at: [1], length: 300, speed: 5, dir0: 0",
        "block v: param `dir0` must be 1 or -1",
    );
    bad(
        "n: 0, at: [], length: 300, speed: 5",
        "block v: param `n` must be a whole number from 1 to 64",
    );
    bad(
        "n: 1.5, at: [1], length: 300, speed: 5",
        "block v: param `n` must be a whole number from 1 to 64",
    );
    bad(
        "n: 2, at: [100, 200], length: 0, speed: 5",
        "block v: param `length` must be greater than 0",
    );
    bad(
        "n: 2, at: [100, 200], length: 300, speed: 0",
        "block v: param `speed` must be greater than 0",
    );
    let wires = w("c.out", "v.open1");
    let e = err(&doc(&[v(ok), c("c")].join(","), &wires));
    assert!(e.contains("block v: input `open2` is not connected"), "{e}");
    let e = err(&doc(&[v(ok), c("c")].join(","), &w("c.out", "v.open3")));
    assert!(e.contains("v.open3") && e.contains("no port"), "{e}");
}

// ---- the feeder block ---------------------------------------------------------------------------------------------

/// A folder holding the committed IEEE 13 feeder file as `ieee13.feeder.json`, beside the `ieee13` template model.
fn feeder_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("diagram-feeder-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let t = ferrofire::templates::find("ieee13").unwrap();
    ferrofire::templates::write_to(&t, "ieee13", &dir).unwrap();
    let fx = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feeder/ieee13.feeder.json");
    std::fs::copy(fx, dir.join("ieee13.feeder.json")).unwrap();
    dir
}

fn feeder(id: &str, extra: &str) -> String {
    format!("{{id: {id}, type: feeder, params: {{file: ieee13.feeder.json{extra}}}}}")
}

/// Every published tag with its kind and value.
fn everything(m: &Model) -> Vec<(String, String, Value)> {
    let tags: Vec<_> = m
        .tags()
        .map(|(n, k)| (n.to_string(), format!("{k:?}")))
        .collect();
    (tags.into_iter())
        .map(|(n, k)| {
            let v = m.get(&n).unwrap();
            (n, k, v)
        })
        .collect()
}

#[test]
fn a_feeder_diagram_publishes_what_the_template_model_publishes() {
    let dir = feeder_dir("same");
    let v1 = std::fs::read_to_string(dir.join("ieee13.yaml")).unwrap();
    let mut a = Model::load_in(&v1, Some(&dir)).unwrap();
    let v2 = doc(&feeder("f", ""), "").replace("dt: 0.1", "dt: 0.05");
    let mut b = Model::load_in(&v2, Some(&dir)).unwrap();
    assert!(a.tags().count() > 100);
    assert_eq!(everything(&a), everything(&b));
    let open = [("branch_671692.active".to_string(), Value::Binary(false))];
    for m in [&mut a, &mut b] {
        assert!(m.apply_writes(&open).is_empty());
        for _ in 0..40 {
            m.step(0.05);
        }
    }
    assert_eq!(a.get("bus_692.voltage_mag_p1"), Some(Value::Analog(0.0)));
    assert_eq!(everything(&a), everything(&b));
}

#[test]
fn a_feeder_diagram_solves_again_after_max_interval() {
    let dir = feeder_dir("interval");
    let iterations_after = |extra: &str| {
        let mut m = Model::load_in(&doc(&feeder("f", extra), ""), Some(&dir)).unwrap();
        let open = [("branch_671692.active".to_string(), Value::Binary(false))];
        assert!(m.apply_writes(&open).is_empty());
        m.step(0.1);
        let first = m.iterations().unwrap();
        (0..20).for_each(|_| m.step(0.1));
        (first, m.iterations().unwrap())
    };
    // the periodic solve starts from a solved state, so it takes fewer iterations than the solve after the write
    let (first, last) = iterations_after("");
    assert!(last < first, "{first} {last}");
    let (first, last) = iterations_after(", max_interval: 100");
    assert_eq!(last, first);
}

#[test]
fn a_feeder_diagrams_output_blocks_come_before_the_feeder_tags() {
    let dir = feeder_dir("order");
    let blocks = [c("k"), y("o", "one"), feeder("f", "")].join(",");
    let yaml = doc(&blocks, &w("k.out", "o.in"));
    let m = Model::load_in(&yaml, Some(&dir)).unwrap();
    let mut tags = m.tags().map(|t| t.0);
    assert_eq!(tags.next(), Some("one"));
    assert!(tags.next().unwrap().starts_with("bus_"));
    // the internal port of the constant stays unpublished
    assert!(m.tags().all(|t| t.0 != "k.out"));
}

#[test]
fn a_feeder_diagram_is_refused_with_the_block_named() {
    let dir = feeder_dir("bad");
    let bad = |blocks: &str, words: &[&str]| {
        let e = (Model::load_in(&doc(blocks, ""), Some(&dir)).err()).expect("should fail");
        assert!(words.iter().all(|w| e.contains(w)), "{words:?}: {e}");
    };
    let at = |file: &str| format!("{{id: f, type: feeder, params: {{file: '{file}'}}}}");
    bad(&at("gone.json"), &["block f:", "gone.json"]);
    for file in ["../ieee13.feeder.json", "/etc/passwd", "a/../b.json", ""] {
        bad(&at(file), &["block f:", "`file`", "relative path"]);
    }
    bad(
        "{id: f, type: feeder}",
        &["block f:", "missing required param `file`"],
    );
    bad(
        &[feeder("f", ""), feeder("g", "")].join(","),
        &["block g:", "`feeder`", "feeder block f"],
    );
    let bus = "{id: b, type: bus, params: {number: 1, type: slack}}".to_string();
    bad(
        &[bus, feeder("f", "")].join(","),
        &["block b:", "`bus`", "feeder block f"],
    );
    bad(
        &[feeder("f", ""), "{id: inv, type: inverter}".into()].join(","),
        &["block inv:"],
    );
    bad(
        &feeder("f", ", vmin: 1.1, vmax: 0.9"),
        &["block f:", "vmin 1.1"],
    );
    let taken = [c("k"), y("o", "bus_634.voltage_mag_p1"), feeder("f", "")].join(",");
    let e = Model::load_in(&doc(&taken, &w("k.out", "o.in")), Some(&dir)).err();
    let e = e.expect("an output tag that a feeder tag takes");
    assert!(e.starts_with("block f: power tag `bus_634."), "{e}");
    // a disabled second feeder is left out
    let off = feeder("g", "").replace("type: feeder", "type: feeder, disabled: true");
    let two = doc(&[feeder("f", ""), off].join(","), "");
    Model::load_in(&two, Some(&dir)).unwrap();
}
