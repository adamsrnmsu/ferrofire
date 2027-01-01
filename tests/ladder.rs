//! Ladder programs: the `programs` map, the `plc` block and its checks (plan task 1).
use ferrofire::model::diagram::{block_ports, parse, to_yaml, Dir};
use ferrofire::model::Model;

const PROGRAM: &str = "
programs:
  start_stop:
    vars:
      - {name: start, address: '%IX0.0', type: BOOL}
      - {name: stop, address: '%IX0.1', type: BOOL}
      - {name: motor, address: '%QX0.0', type: BOOL}
      - {name: seal, type: BOOL}
    rungs:
      - - parallel: [[{contact: start}], [{contact: seal}]]
        - {contact: stop, nc: true}
        - {coil: motor}
";

/// A diagram with the program above, a plc block `plc1` (`block_params`), two constant drivers and one output.
fn plc_doc(programs: &str, block_params: &str) -> String {
    format!(
        "version: 2\ndt: 0.1\n{programs}blocks:
  - {{id: c1, type: constant, params: {{value: 1}}}}
  - {{id: c2, type: constant, params: {{value: 0}}}}
  - {{id: plc1, type: plc, params: {{{block_params}}}}}
  - {{id: o, type: output, params: {{tag: m}}}}
wires:
  - {{from: c1.out, to: plc1.start}}
  - {{from: c2.out, to: plc1.stop}}
  - {{from: c1.out, to: o.in}}
"
    )
}
fn good() -> String {
    plc_doc(PROGRAM, "program: start_stop")
}
/// Loads `yaml`; a box the scan engine does not solve yet (tasks 3 and 4) is fine, since the checks ran first.
fn checks_pass(yaml: &str) {
    if let Err(e) = Model::load(yaml) {
        assert!(e.ends_with("not supported yet"), "{e}");
    }
}
fn err(yaml: &str) -> String {
    Model::load(yaml).err().expect("should fail")
}
/// `PROGRAM` with `from` replaced by `to`.
fn mutated(from: &str, to: &str) -> String {
    assert!(PROGRAM.contains(from), "{from}");
    // ` ;; ` in `to` separates series elements
    let to = to.replace(" ;; ", "\n        - ");
    plc_doc(&PROGRAM.replace(from, &to), "program: start_stop")
}

#[test]
fn no_programs_keeps_bytes() {
    // shipped v2 models without programs: to_yaml never writes `programs`, and its output is a fixed point
    for f in ["data/models/ieee9.yaml", "data/models/lock-and-dam.yaml"] {
        let text = std::fs::read_to_string(f).unwrap();
        let d = parse(&text).unwrap();
        assert!(d.programs.is_empty(), "{f}");
        let out = to_yaml(&d);
        assert!(!out.contains("programs"), "{f}");
        assert_eq!(to_yaml(&parse(&out).unwrap()), out, "{f}");
    }
    let src = "version: 2\ndt: 0.1\nblocks:\n- id: c\n  type: constant\n  params:\n    value: 1\n";
    let d = parse(src).unwrap();
    assert!(d.programs.is_empty());
    assert!(!to_yaml(&d).contains("programs"));
}

#[test]
fn programs_round_trip() {
    let d = parse(&good()).unwrap();
    assert_eq!(d.programs["start_stop"].vars.len(), 4);
    assert_eq!(d.programs["start_stop"].rungs[0].len(), 3);
    assert_eq!(parse(&to_yaml(&d)).unwrap(), d);
}

#[test]
fn plc_ports_follow_the_variables() {
    let d = parse(&good()).unwrap();
    let b = d.blocks.iter().find(|b| b.id == "plc1").unwrap();
    let ports: Vec<_> = block_ports(&d, b)
        .unwrap()
        .into_iter()
        .map(|(n, p)| (n, p.dir))
        .collect();
    assert_eq!(
        ports,
        [
            ("start".to_string(), Dir::In),
            ("stop".to_string(), Dir::In),
            ("motor".to_string(), Dir::Out)
        ]
    );
}

#[test]
fn a_good_program_loads() {
    Model::load(&good()).unwrap();
}

#[test]
fn missing_program_param() {
    let e = err(&plc_doc(PROGRAM, ""));
    assert!(e.contains("plc1") && e.contains("program"), "{e}");
}

#[test]
fn unknown_program() {
    let e = err(&plc_doc(PROGRAM, "program: nope"));
    assert!(e.contains("plc1") && e.contains("`nope`"), "{e}");
}

#[test]
fn scan_must_be_a_whole_number_of_one_or_more() {
    for s in ["0", "1.5", "-2"] {
        let e = err(&plc_doc(
            PROGRAM,
            &format!("program: start_stop, scan: {s}"),
        ));
        assert!(e.contains("plc1") && e.contains("scan"), "{s}: {e}");
    }
    Model::load(&plc_doc(PROGRAM, "program: start_stop, scan: 5")).unwrap();
    Model::load(&plc_doc(PROGRAM, "program: start_stop, scan: 1")).unwrap();
}

#[test]
fn unsupported_addresses() {
    for a in [
        "%ML4", "%IX0", "%IX128.0", "%IX0.8", "%IW1024", "%QW-1", "x",
    ] {
        let e = err(&mutated("'%QX0.0'", &format!("'{a}'")));
        assert!(
            e.contains("plc1.start_stop") && e.contains(&format!("`{a}`")),
            "{a}: {e}"
        );
    }
}

#[test]
fn address_edges_accepted() {
    let p = "
programs:
  p:
    vars:
      - {name: a, address: '%IX127.7', type: BOOL}
      - {name: b, address: '%IW1023', type: INT}
      - {name: c, address: '%QX0.0', type: BOOL}
      - {name: d, address: '%QW0', type: INT}
      - {name: e, address: '%MX3.2', type: BOOL}
      - {name: f, address: '%MW9', type: INT}
      - {name: g, address: '%ID1023', type: REAL}
      - {name: h, address: '%QD0', type: TIME}
      - {name: i, address: '%MD1023', type: REAL}
    rungs: []
";
    let d = parse(&format!("version: 2\ndt: 0.1\n{p}blocks: []\n")).unwrap();
    let b = ferrofire::model::diagram::Block {
        id: "x".into(),
        ty: "plc".into(),
        params: [(
            "program".to_string(),
            ferrofire::model::diagram::Param::Text("p".into()),
        )]
        .into(),
        at: None,
        disabled: false,
        within: None,
    };
    let names: Vec<_> = block_ports(&d, &b)
        .unwrap()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(names, ["a", "b", "c", "d", "g", "h"]);
}

#[test]
fn wire_into_a_q_port_is_refused() {
    let y = good().replace(
        "  - {from: c1.out, to: o.in}",
        "  - {from: c1.out, to: o.in}\n  - {from: c1.out, to: plc1.motor}",
    );
    let e = err(&y);
    assert!(
        e.contains("plc1.motor") && e.contains("not an input"),
        "{e}"
    );
}

#[test]
fn rung_errors_name_the_rung() {
    let two = "      - - {contact: start}
        - {coil: motor}
      - - {contact: ghost}
        - {coil: seal}
";
    let p = PROGRAM.replace(
        &PROGRAM[PROGRAM.find("    rungs:").unwrap()..],
        &format!("    rungs:\n{}", two),
    );
    let e = err(&plc_doc(&p, "program: start_stop"));
    assert!(
        e.contains("plc1.start_stop.rung 2") && e.contains("`ghost`"),
        "{e}"
    );
}

#[test]
fn coil_must_name_a_declared_variable_and_instance_members_resolve() {
    let e = err(&mutated("{coil: motor}", "{coil: t1.Q}"));
    assert!(e.contains("rung 1") && e.contains("`t1.Q`"), "{e}");
    let ok = mutated(
        "{contact: stop, nc: true}",
        "{timer: TON, instance: t1, preset_ms: 3000} ;; {contact: t1.Q}",
    );
    checks_pass(&ok);
    let bad = mutated(
        "{contact: stop, nc: true}",
        "{timer: TON, instance: t1, preset_ms: 3000} ;; {contact: t1.CV}",
    );
    assert!(err(&bad).contains("`t1.CV`"));
}

#[test]
fn box_operands_are_checked() {
    let cmp = |op: &str, a: &str| {
        mutated(
            "{coil: motor}",
            &format!("{{compare: '{op}', a: {a}, b: 3}} ;; {{coil: motor}}"),
        )
    };
    checks_pass(&cmp(">", "start"));
    assert!(err(&cmp("<>", "start")).contains("`<>`"));
    assert!(err(&cmp(">", "ghost")).contains("`ghost`"));
    let mv = mutated("{coil: motor}", "{move: 5, to: ghost} ;; {coil: motor}");
    assert!(err(&mv).contains("`ghost`"));
    let ok = mutated(
        "{coil: motor}",
        "{math: ADD, a: start, b: 1, to: seal} ;; {coil: motor}",
    );
    checks_pass(&ok);
    let ctr = mutated(
        "{coil: motor}",
        "{counter: CTU, instance: c1, preset: 3, reset: ghost} ;; {coil: motor}",
    );
    assert!(err(&ctr).contains("`ghost`"));
    let clash = mutated(
        "{coil: motor}",
        "{timer: TON, instance: seal, preset_ms: 1} ;; {coil: motor}",
    );
    assert!(err(&clash).contains("`seal`"));
}

#[test]
fn unused_program_is_a_warning_not_an_error() {
    let y = format!("version: 2\ndt: 0.1\n{PROGRAM}blocks:\n  - {{id: c, type: constant, params: {{value: 1}}}}\n");
    Model::load(&y).unwrap();
}

#[test]
fn init_must_fit_the_type() {
    let v = |ty: &str, addr: &str, init: &str| {
        mutated(
            "{name: seal, type: BOOL}",
            &format!("{{name: seal, {addr}type: {ty}, init: {init}}}"),
        )
    };
    for (ty, i) in [
        ("BOOL", "2"),
        ("BOOL", "0.5"),
        ("INT", "1.5"),
        ("INT", "32768"),
        ("INT", "-32769"),
    ] {
        let e = err(&v(ty, "", i));
        assert!(
            e.contains("plc1.start_stop") && e.contains("init"),
            "{ty} {i}: {e}"
        );
    }
    for (ty, i) in [
        ("BOOL", "0"),
        ("BOOL", "1"),
        ("INT", "32767"),
        ("INT", "-32768"),
    ] {
        Model::load(&v(ty, "", i)).unwrap();
    }
}

#[test]
fn address_letter_must_fit_the_type() {
    for (ty, a) in [("INT", "'%MX0.0'"), ("BOOL", "'%MW0'")] {
        let e = err(&mutated(
            "{name: seal, type: BOOL}",
            &format!("{{name: seal, address: {a}, type: {ty}}}"),
        ));
        assert!(
            e.contains("`seal`") && e.contains(a.trim_matches('\'')),
            "{a}: {e}"
        );
    }
    Model::load(&mutated(
        "{name: seal, type: BOOL}",
        "{name: seal, address: '%MX0.0', type: BOOL}",
    ))
    .unwrap();
}

/// Each row replaces `from` in the program with `to`; the load must fail, and the error must hold every text.
#[test]
fn bad_program_edits_are_refused() {
    let seal = "{name: seal, type: BOOL}";
    let motor = "{coil: motor}";
    let ctr = |p: &str| format!("{{counter: CTU, instance: c1, preset: {p}}} ;; {{coil: motor}}");
    let rows: Vec<(&str, &str, String, Vec<&str>)> = vec![
        (
            "duplicate-variable",
            seal,
            "{name: stop, type: BOOL}".into(),
            vec!["plc1.start_stop", "`stop`", "twice"],
        ),
        (
            "invalid-name",
            seal,
            "{name: 1x, type: BOOL}".into(),
            vec!["plc1.start_stop", "`1x`"],
        ),
        (
            "rung-error-in-a-branch",
            "[{contact: seal}]",
            "[{contact: nowhere}]".into(),
            vec!["plc1.start_stop.rung 1", "`nowhere`"],
        ),
        (
            "input-as-coil",
            motor,
            "{coil: start}".into(),
            vec!["`start`", "input"],
        ),
        (
            "input-as-move-target",
            motor,
            "{move: 1, to: start}".into(),
            vec!["`start`", "input"],
        ),
        (
            "input-as-math-target",
            motor,
            "{math: ADD, a: 1, b: 1, to: start}".into(),
            vec!["`start`", "input"],
        ),
        ("negative-preset", motor, ctr("-1"), vec!["negative"]),
        ("fraction-preset", motor, ctr("2.5"), vec!["whole number"]),
        ("big-preset", motor, ctr("32768"), vec!["whole number"]),
        ("huge-preset", motor, ctr("1e9"), vec!["whole number"]),
        (
            "unknown-key",
            motor,
            "{bogus: motor}".into(),
            vec!["`bogus`"],
        ),
        (
            "extra-key",
            motor,
            "{coil: motor, extra: 1}".into(),
            vec!["`coil` element", "extra"],
        ),
        (
            "timer-without-preset",
            motor,
            "{timer: TON, instance: t1}".into(),
            vec!["`timer` element", "preset_ms"],
        ),
    ];
    for (case, from, to, wants) in rows {
        let e = err(&mutated(from, &to));
        for want in wants {
            assert!(e.contains(want), "{case}: {e} lacks {want}");
        }
    }
}

#[test]
fn counter_presets_at_the_edges_load() {
    let ctr = |p: &str| {
        mutated(
            "{coil: motor}",
            &format!("{{counter: CTU, instance: c1, preset: {p}}} ;; {{coil: motor}}"),
        )
    };
    checks_pass(&ctr("0"));
    checks_pass(&ctr("32767"));
}

#[test]
fn a_counter_preset_variable_must_be_an_int_variable() {
    let ctr = |vars: &str, p: &str| {
        mutated(
            "{coil: motor}",
            &format!("{{counter: CTU, instance: c1, preset: {p}}} ;; {{coil: motor}}"),
        )
        .replace(
            "{name: seal, type: BOOL}",
            &format!("{{name: seal, type: BOOL}}{vars}"),
        )
    };
    checks_pass(&ctr("\n      - {name: lim, type: INT}", "lim"));
    for (vars, p, want) in [
        ("", "ghost", "`ghost` is not a variable"),
        ("", "seal", "preset `seal` must be an INT variable"),
        (
            "\n      - {name: lim, type: REAL}",
            "lim",
            "preset `lim` must be an INT variable",
        ),
        (
            "\n      - {name: lim, type: TIME}",
            "lim",
            "preset `lim` must be an INT variable",
        ),
        ("", "c1.CV", "`c1.CV` is not a variable"),
    ] {
        let e = err(&ctr(vars, p));
        assert!(e.contains("rung 1") && e.contains(want), "{p}: {e}");
    }
}

// ---- scan engine (plan task 2) ----------------------------------------------------------------------------------

use ferrofire::model::Value;

/// A plc block `plc1` running `vars`/`rungs` (YAML flow text) at `scan` on `dt`. Each name in `ins` is an analog Input
/// block of that tag wired to the plc variable of the same name; each name in `outs` is an Output block likewise.
fn rig(dt: f64, scan: u32, vars: &str, rungs: &str, ins: &[&str], outs: &[&str]) -> Model {
    let mut blocks = format!("  - {{id: plc1, type: plc, params: {{program: p, scan: {scan}}}}}\n");
    let mut wires = String::new();
    for i in ins {
        blocks += &format!("  - {{id: u_{i}, type: input, params: {{tag: '{i}', kind: analog, default: 0, min: -1000000, max: 1000000}}}}\n");
        wires += &format!("  - {{from: u_{i}.out, to: plc1.{i}}}\n");
    }
    for o in outs {
        blocks += &format!("  - {{id: o_{o}, type: output, params: {{tag: '{o}'}}}}\n");
        wires += &format!("  - {{from: plc1.{o}, to: o_{o}.in}}\n");
    }
    let yaml = format!(
        "version: 2\ndt: {dt}\nprograms:\n  p:\n    vars: {vars}\n    rungs: {rungs}\nblocks:\n{blocks}wires:\n{wires}"
    );
    Model::load(&yaml).unwrap_or_else(|e| panic!("{e}\n{yaml}"))
}
fn set(m: &mut Model, tag: &str, x: f64) {
    assert!(m.apply_writes(&[(tag.into(), Value::Analog(x))]).is_empty());
}
fn val(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}
fn step(m: &mut Model) {
    m.step(m.dt);
}

#[test]
fn seal_in_latches_and_drops() {
    let mut m = rig(
        0.1,
        1,
        "[{name: start, address: '%IX0.0', type: BOOL}, {name: stop, address: '%IX0.1', type: BOOL}, {name: motor, address: '%QX0.0', type: BOOL}]",
        "[[{parallel: [[{contact: start}], [{contact: motor}]]}, {contact: stop, nc: true}, {coil: motor}]]",
        &["start", "stop"],
        &["motor"],
    );
    set(&mut m, "start", 1.0);
    // scan 1 runs at t = 0 but its output shows only from the next step
    assert_eq!(val(&m, "motor"), 0.0);
    step(&mut m);
    assert_eq!(val(&m, "motor"), 1.0);
    set(&mut m, "start", 0.0);
    step(&mut m);
    assert_eq!(val(&m, "motor"), 1.0, "sealed in");
    set(&mut m, "stop", 1.0);
    step(&mut m);
    assert_eq!(val(&m, "motor"), 0.0, "stop drops it");
    set(&mut m, "stop", 0.0);
    step(&mut m);
    assert_eq!(val(&m, "motor"), 0.0, "seal is gone");
    set(&mut m, "start", 1.0);
    set(&mut m, "stop", 1.0);
    step(&mut m);
    assert_eq!(val(&m, "motor"), 0.0, "stop wins");
}

#[test]
fn rung_order_effects() {
    let mut m = rig(
        0.1,
        1,
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: a, type: BOOL}, {name: b, address: '%QX0.0', type: BOOL}, {name: c, address: '%QX0.1', type: BOOL}]",
        // rung 1 reads a before rung 2 writes it, rung 3 after
        "[[{contact: a}, {coil: b}], [{contact: x}, {coil: a}], [{contact: a}, {coil: c}]]",
        &["x"],
        &["b", "c"],
    );
    set(&mut m, "x", 1.0);
    step(&mut m);
    assert_eq!(
        (val(&m, "b"), val(&m, "c")),
        (0.0, 1.0),
        "b saw last scan's a, c this scan's"
    );
    step(&mut m);
    assert_eq!((val(&m, "b"), val(&m, "c")), (1.0, 1.0));
}

#[test]
fn set_reset_coils() {
    let mut m = rig(
        0.1,
        1,
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%IX0.1', type: BOOL}, {name: s, address: '%QX0.0', type: BOOL}]",
        "[[{contact: x}, {coil: s, mode: set}], [{contact: y}, {coil: s, mode: reset}]]",
        &["x", "y"],
        &["s"],
    );
    let mut run = |x, y| {
        set(&mut m, "x", x);
        set(&mut m, "y", y);
        step(&mut m);
        val(&m, "s")
    };
    assert_eq!(run(1.0, 0.0), 1.0, "set");
    assert_eq!(run(0.0, 0.0), 1.0, "holds after power drops");
    assert_eq!(run(0.0, 1.0), 0.0, "reset");
    assert_eq!(run(0.0, 0.0), 0.0, "holds");
    assert_eq!(run(1.0, 1.0), 0.0, "reset below set wins");
    assert_eq!(run(1.0, 0.0), 1.0);
}

#[test]
fn scan_multiple_holds_outputs() {
    let mut m = rig(
        0.1,
        5,
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]",
        "[[{contact: x}, {coil: q}]]",
        &["x"],
        &["q"],
    );
    step(&mut m); // scan at step 0 saw x = 0
    set(&mut m, "x", 1.0);
    for _ in 0..3 {
        step(&mut m); // steps 1..3: no scan yet
        assert_eq!(val(&m, "q"), 0.0);
    }
    set(&mut m, "x", 0.0); // a pulse that ends before the next scan is never seen
    step(&mut m);
    step(&mut m); // step 5: the scan sees x = 0
    assert_eq!(val(&m, "q"), 0.0);
    set(&mut m, "x", 1.0);
    for _ in 0..4 {
        step(&mut m); // steps 6..9
        assert_eq!(val(&m, "q"), 0.0);
    }
    step(&mut m); // step 10 scans and sees x = 1
    assert_eq!(val(&m, "q"), 1.0);
    set(&mut m, "x", 0.0);
    for _ in 0..4 {
        step(&mut m);
        assert_eq!(val(&m, "q"), 1.0, "held between scans");
    }
    step(&mut m);
    assert_eq!(val(&m, "q"), 0.0);
}

#[test]
fn scan_ticks_hold_after_a_million_steps() {
    // dt 0.3 is not a binary fraction, and scan 7 does not divide the run
    let mut m = rig(
        0.3,
        7,
        "[{name: q, address: '%QX0.0', type: BOOL}]",
        "[]",
        &[],
        &["q"],
    );
    let mut scans = 0;
    for i in 0..1_000_000u64 {
        let on = m.peek("plc1.s.scan").unwrap();
        assert_eq!(on, f64::from(u8::from(i % 7 == 0)), "step {i}");
        scans += on as u64;
        step(&mut m);
    }
    assert_eq!(scans, 142_858);
    assert_eq!(m.peek("plc1.s.tick").unwrap().round(), 1_000_000.0);
}

#[test]
fn int_input_latch() {
    let m = |x: f64| {
        let mut m = rig(
            0.1,
            1,
            "[{name: w, address: '%IW0', type: INT}, {name: b, address: '%IX0.0', type: BOOL}]",
            "[]",
            &["w", "b"],
            &[],
        );
        set(&mut m, "w", x);
        set(&mut m, "b", x);
        m
    };
    let word = |x| m(x).peek("plc1.i.w").unwrap();
    let bit = |x| m(x).peek("plc1.i.b").unwrap();
    assert_eq!(word(40000.7), 32767.0);
    assert_eq!(word(-40000.7), -32768.0);
    assert_eq!(word(-3.9), -3.0);
    assert_eq!(word(3.9), 3.0);
    assert_eq!((bit(0.5), bit(-2.0), bit(0.0)), (1.0, 1.0, 0.0));
}

const XY: &str =
    "{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%IX0.1', type: BOOL}";

#[test]
fn many_parallels_in_series_load_fast_and_solve() {
    // 30 OR groups (x or y) in series: the power string must not double per group
    let group = "{parallel: [[{contact: x}], [{contact: y}]]}";
    let rung = format!("[[{}, {{coil: q}}]]", vec![group; 30].join(", "));
    let t = std::time::Instant::now();
    let mut m = rig(
        0.1,
        1,
        &format!("[{XY}, {{name: q, address: '%QX0.0', type: BOOL}}]"),
        &rung,
        &["x", "y"],
        &["q"],
    );
    assert!(t.elapsed().as_secs() < 5, "load took {:?}", t.elapsed());
    for (x, y, q) in [(0.0, 0.0, 0.0), (1.0, 0.0, 1.0), (0.0, 1.0, 1.0)] {
        set(&mut m, "x", x);
        set(&mut m, "y", y);
        step(&mut m);
        assert_eq!(val(&m, "q"), q, "x {x} y {y}");
    }
}

#[test]
fn nested_parallels() {
    // (x or (y and x... )) : x OR (y AND (x OR y)) with a nested group; q = x || y
    let mut m = rig(
        0.1,
        1,
        &format!("[{XY}, {{name: q, address: '%QX0.0', type: BOOL}}, {{name: r, address: '%QX0.1', type: BOOL}}]"),
        "[[{parallel: [[{contact: x}], [{contact: y}, {parallel: [[{contact: x}], [{contact: y, nc: true}]]}]]}, {coil: q}], [{contact: x, nc: true}, {parallel: [[{contact: y}], [{contact: x}]]}, {coil: r}]]",
        &["x", "y"],
        &["q", "r"],
    );
    // q = x || (y && (x || !y)) = x || (y && x) = x ; r = !x && (y || x) = !x && y
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        set(&mut m, "x", x);
        set(&mut m, "y", y);
        step(&mut m);
        assert_eq!(val(&m, "q"), x, "q x {x} y {y}");
        assert_eq!(val(&m, "r"), (1.0 - x) * y, "r x {x} y {y}");
    }
}

#[test]
fn coils_inside_a_branch() {
    // normal coil in a branch sees the power at the branch point; a set coil in the other keeps its value
    let mut m = rig(
        0.1,
        1,
        &format!("[{XY}, {{name: a, address: '%QX0.0', type: BOOL}}, {{name: s, address: '%QX0.1', type: BOOL}}]"),
        "[[{contact: x}, {parallel: [[{coil: a}], [{contact: y}, {coil: s, mode: set}]]}]]",
        &["x", "y"],
        &["a", "s"],
    );
    let mut run = |x, y| {
        set(&mut m, "x", x);
        set(&mut m, "y", y);
        step(&mut m);
        (val(&m, "a"), val(&m, "s"))
    };
    assert_eq!(run(1.0, 0.0), (1.0, 0.0));
    assert_eq!(run(1.0, 1.0), (1.0, 1.0), "set in branch");
    assert_eq!(run(0.0, 1.0), (0.0, 1.0), "set holds, a follows power");
}

#[test]
fn init_shows_before_the_first_scan_and_feeds_set_reset() {
    let mut m = rig(
        0.1,
        1,
        &format!("[{XY}, {{name: q, address: '%QX0.0', type: BOOL, init: 1}}, {{name: r, address: '%QX0.1', type: BOOL, init: 1}}]"),
        "[[{contact: x}, {coil: q, mode: set}], [{contact: y}, {coil: r, mode: reset}]]",
        &["x", "y"],
        &["q", "r"],
    );
    assert_eq!((val(&m, "q"), val(&m, "r")), (1.0, 1.0), "init at t = 0");
    step(&mut m);
    // no power: set and reset keep the init value
    assert_eq!((val(&m, "q"), val(&m, "r")), (1.0, 1.0), "kept");
    set(&mut m, "y", 1.0);
    step(&mut m);
    assert_eq!(
        (val(&m, "q"), val(&m, "r")),
        (1.0, 0.0),
        "reset clears init"
    );
}

#[test]
fn scan_ticks_hold_with_dt_one_tenth() {
    let mut m = rig(
        0.1,
        7,
        "[{name: q, address: '%QX0.0', type: BOOL}]",
        "[]",
        &[],
        &["q"],
    );
    for i in 0..1_000_000u64 {
        let on = m.peek("plc1.s.scan").unwrap();
        assert_eq!(on, f64::from(u8::from(i % 7 == 0)), "step {i}");
        step(&mut m);
    }
}

// ---- timers (plan task 3) ----------------------------------------------------------------------------------------

const XQ: &str =
    "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]";

/// A plc with `x -> timer -> q` on `dt` 0.1 and `scan` steps per scan.
fn timer_rig(kind: &str, pt: i32, scan: u32) -> Model {
    rig(
        0.1,
        scan,
        XQ,
        &format!(
            "[[{{contact: x}}, {{timer: {kind}, instance: t1, preset_ms: {pt}}}, {{coil: q}}]]"
        ),
        &["x"],
        &["q"],
    )
}

/// Feeds one input value per scan and returns `q` after each scan shows.
fn trace(m: &mut Model, scan: u32, xs: &[f64]) -> Vec<f64> {
    xs.iter()
        .map(|&x| {
            set(m, "x", x);
            for _ in 0..scan {
                step(m);
            }
            val(m, "q")
        })
        .collect()
}

#[test]
fn ton_fires_on_the_seventh_true_scan() {
    // PT 3000 ms, scan 0.5 s: the edge scan adds no time, then 6 scans of 500 ms
    let mut m = timer_rig("TON", 3000, 5);
    let q = trace(&mut m, 5, &[1.0; 8]);
    assert_eq!(q, [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    assert_eq!(trace(&mut m, 5, &[0.0]), [0.0], "drops with the input");
}

#[test]
fn ton_resets_when_input_drops_early() {
    let mut m = timer_rig("TON", 3000, 5);
    let xs = [1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
    let q = trace(&mut m, 5, &xs);
    assert_eq!(q, [0.0; 10].into_iter().chain([1.0]).collect::<Vec<_>>());
}

#[test]
fn tof_holds_then_drops() {
    // PT 1500 ms = 3 scans of 500 ms
    let mut m = timer_rig("TOF", 1500, 5);
    let xs = [
        0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let q = trace(&mut m, 5, &xs);
    assert_eq!(
        q,
        [0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0]
    );
}

#[test]
fn tp_ignores_input_during_pulse() {
    let mut m = timer_rig("TP", 1500, 5);
    let xs = [0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
    let q = trace(&mut m, 5, &xs);
    // pulse 1 lasts 3 scans despite the input dropping and rising; a held input does not retrigger
    assert_eq!(q, [0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0]);
}

#[test]
fn timer_edges() {
    // PT <= 0: TON on the second true scan, TOF off on the second scan after the drop began, TP no pulse
    for pt in [0, -100] {
        let q = |kind, xs: &[f64]| trace(&mut timer_rig(kind, pt, 5), 5, xs);
        assert_eq!(
            q("TON", &[0.0, 1.0, 1.0, 0.0]),
            [0.0, 0.0, 1.0, 0.0],
            "TON {pt}"
        );
        assert_eq!(q("TOF", &[1.0, 0.0, 0.0]), [1.0, 1.0, 0.0], "TOF {pt}");
        assert_eq!(q("TP", &[0.0, 1.0, 1.0, 0.0, 1.0]), [0.0; 5], "TP {pt}");
    }
    // PT rounds up to the next scan: 700 ms fires on the 3rd 500 ms scan
    let q = trace(&mut timer_rig("TON", 700, 5), 5, &[1.0; 4]);
    assert_eq!(q, [0.0, 0.0, 1.0, 1.0]);
    let q = trace(&mut timer_rig("TON", 250, 1), 1, &[1.0; 5]);
    assert_eq!(q, [0.0, 0.0, 0.0, 1.0, 1.0], "100 ms scans, 250 ms preset");
    // ET counts up to PT and stops there; with PT <= 0 it stays 0
    let mut m = timer_rig("TON", 1500, 5);
    let et: Vec<f64> = (0..5)
        .map(|_| {
            trace(&mut m, 5, &[1.0]);
            m.peek("plc1.t.t1.et").unwrap()
        })
        .collect();
    assert_eq!(et, [0.0, 500.0, 1000.0, 1500.0, 1500.0]);
    trace(&mut m, 5, &[0.0]);
    assert_eq!(
        m.peek("plc1.t.t1.et").unwrap(),
        0.0,
        "ET clears with the input"
    );
    let mut m = timer_rig("TON", -5, 5);
    trace(&mut m, 5, &[1.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 0.0);
    // TOF's ET runs while the input is off and holds PT; TP's holds PT while the input stays on after the pulse
    let mut m = timer_rig("TOF", 1000, 5);
    trace(&mut m, 5, &[1.0, 0.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 0.0);
    trace(&mut m, 5, &[0.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 500.0);
    trace(&mut m, 5, &[0.0, 0.0, 0.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 1000.0);
    let mut m = timer_rig("TP", 1000, 5);
    trace(&mut m, 5, &[1.0, 1.0, 1.0, 1.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 1000.0);
    trace(&mut m, 5, &[0.0]);
    assert_eq!(m.peek("plc1.t.t1.et").unwrap(), 0.0);
}

#[test]
fn timer_members_read_by_contacts_in_rung_order() {
    // rung 1 reads t1.Q before rung 2 runs the timer (last scan's value); rung 3 reads it after (this scan's)
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: early, address: '%QX0.0', type: BOOL}, {name: late, address: '%QX0.1', type: BOOL}]";
    let rungs = "[[{contact: t1.Q}, {coil: early}], [{contact: x}, {timer: TON, instance: t1, preset_ms: 500}], [{contact: t1.Q}, {coil: late}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x"], &["early", "late"]);
    set(&mut m, "x", 1.0);
    let mut seen = vec![];
    for _ in 0..5 {
        step(&mut m);
        seen.push((val(&m, "early"), val(&m, "late")));
    }
    // 100 ms scans, PT 500: Q on the 6th true scan
    assert_eq!(seen, [(0.0, 0.0); 5]);
    step(&mut m);
    assert_eq!((val(&m, "early"), val(&m, "late")), (0.0, 1.0));
    step(&mut m);
    assert_eq!((val(&m, "early"), val(&m, "late")), (1.0, 1.0));
}

#[test]
fn timer_et_is_read_by_a_contact() {
    // a contact on t1.ET is true while the elapsed time is non-zero, read after the timer in rung order
    let vars =
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: run, address: '%QX0.0', type: BOOL}]";
    let rungs = "[[{contact: x}, {timer: TON, instance: t1, preset_ms: 500}], [{contact: t1.ET}, {coil: run}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x"], &["run"]);
    step(&mut m);
    assert_eq!(val(&m, "run"), 0.0, "ET 0 before the input");
    set(&mut m, "x", 1.0);
    step(&mut m);
    assert_eq!(val(&m, "run"), 0.0, "the edge scan adds no time");
    step(&mut m);
    assert_eq!(val(&m, "run"), 1.0, "ET 100 ms");
    set(&mut m, "x", 0.0);
    step(&mut m);
    assert_eq!(val(&m, "run"), 0.0, "ET cleared");
}

// ---- counters, compare, move, math (plan task 4) -----------------------------------------------------------------

/// Counter rig: inputs `x` (CU / CD) and `r` (reset / load), outputs `q` and the word `n` (the count).
fn counter_rig(kind: &str, pv: i32) -> Model {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: r, address: '%IX0.1', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}, {name: n, address: '%QW0', type: INT}]";
    let rungs = format!(
        "[[{{contact: x}}, {{counter: {kind}, instance: c1, preset: {pv}, reset: r}}, {{coil: q}}], [{{move: c1.CV, to: n}}]]"
    );
    rig(0.1, 1, vars, &rungs, &["x", "r"], &["q", "n"])
}

/// Feeds `(x, r)` per scan and returns `(q, n)` after each.
fn count(m: &mut Model, xs: &[(f64, f64)]) -> Vec<(f64, f64)> {
    xs.iter()
        .map(|&(x, r)| {
            set(m, "x", x);
            set(m, "r", r);
            step(m);
            // the move runs after the counter in the same scan, so n is this scan's count
            (val(m, "q"), val(m, "n"))
        })
        .collect()
}

#[test]
fn ctu_counts_to_preset_and_saturates() {
    let mut m = counter_rig("CTU", 3);
    let xs: Vec<(f64, f64)> = [1., 1., 0., 1., 0., 1., 0., 1., 0.]
        .iter()
        .map(|&x| (x, 0.0))
        .collect();
    let got = count(&mut m, &xs);
    // a held input counts once (rising edges only); at PV 3 the count stops and Q stays true
    let want = [
        (0., 1.),
        (0., 1.),
        (0., 1.),
        (0., 2.),
        (0., 2.),
        (1., 3.),
        (1., 3.),
        (1., 3.),
        (1., 3.),
    ];
    assert_eq!(got, want);
}

/// The preset is read at every scan where the box is solved: `Q` is `CV >= PV` for CTU, and CTD loads the value of now.
#[test]
fn a_counter_preset_variable_is_read_every_scan() {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: r, address: '%IX0.1', type: BOOL}, {name: pv, address: '%IW0', type: INT}, {name: q, address: '%QX0.0', type: BOOL}, {name: n, address: '%QW0', type: INT}]";
    let run = |kind: &str, xs: &[(f64, f64, f64)]| {
        let rungs = format!(
            "[[{{contact: x}}, {{counter: {kind}, instance: c1, preset: pv, reset: r}}, {{coil: q}}], [{{move: c1.CV, to: n}}]]"
        );
        let mut m = rig(0.1, 1, vars, &rungs, &["x", "r", "pv"], &["q", "n"]);
        xs.iter()
            .map(|&(x, r, pv)| {
                set(&mut m, "pv", pv);
                count(&mut m, &[(x, r)])[0]
            })
            .collect::<Vec<_>>()
    };
    let ctu = run(
        "CTU",
        &[
            (1., 0., 2.),
            (0., 0., 2.),
            (1., 0., 2.),
            (0., 0., 3.),
            (1., 0., 3.),
            (0., 0., 1.),
        ],
    );
    // Q drops when PV grows, counting goes on; a smaller PV keeps CV and sets Q
    assert_eq!(
        ctu,
        [(0., 1.), (0., 1.), (1., 2.), (0., 2.), (1., 3.), (1., 3.)]
    );
    let ctd = run(
        "CTD",
        &[(0., 1., 2.), (1., 0., 5.), (0., 1., 5.), (1., 0., 0.)],
    );
    assert_eq!(ctd, [(0., 2.), (0., 1.), (0., 5.), (0., 4.)]);
}

#[test]
fn ctu_reset_clears() {
    let mut m = counter_rig("CTU", 3);
    let got = count(
        &mut m,
        &[
            (1., 0.),
            (0., 0.),
            (1., 0.),
            (0., 1.),
            (1., 1.),
            (0., 1.),
            (0., 0.),
            (1., 0.),
        ],
    );
    // reset clears and wins over a rising CU; after reset drops the next rising edge counts from 0
    let n: Vec<f64> = got.iter().map(|g| g.1).collect();
    assert_eq!(n, [1., 1., 2., 0., 0., 0., 0., 1.]);
    // reset also drops Q at the preset
    let mut m = counter_rig("CTU", 1);
    assert_eq!(count(&mut m, &[(1., 0.), (0., 1.)]), [(1., 1.), (0., 0.)]);
}

#[test]
fn ctd_load_and_floor_at_zero() {
    let mut m = counter_rig("CTD", 2);
    let got = count(
        &mut m,
        &[
            (0., 0.),
            (0., 1.),
            (1., 1.),
            (0., 0.),
            (1., 0.),
            (0., 0.),
            (1., 0.),
            (0., 0.),
            (1., 0.),
            (0., 1.),
        ],
    );
    // idle 0 (Q true), load sets PV (a rising CD while loading is ignored), each rising CD counts down, floor at 0
    let want = [
        (1., 0.),
        (0., 2.),
        (0., 2.),
        (0., 2.),
        (0., 1.),
        (0., 1.),
        (1., 0.),
        (1., 0.),
        (1., 0.),
        (0., 2.),
    ];
    assert_eq!(got, want);
}

#[test]
fn compare_gates_power() {
    let vars = "[{name: w, address: '%IW0', type: INT}, {name: q, address: '%QX0.0', type: BOOL}]";
    for (op, want) in [
        ("<", [1., 0., 0.]),
        ("<=", [1., 1., 0.]),
        (">", [0., 0., 1.]),
        (">=", [0., 1., 1.]),
        ("==", [0., 1., 0.]),
        ("!=", [1., 0., 1.]),
    ] {
        let rungs = format!("[[{{compare: '{op}', a: w, b: 5}}, {{coil: q}}]]");
        let mut m = rig(0.1, 1, vars, &rungs, &["w"], &["q"]);
        let got: Vec<f64> = [4., 5., 6.]
            .iter()
            .map(|&n| {
                set(&mut m, "w", n);
                step(&mut m);
                val(&m, "q")
            })
            .collect();
        assert_eq!(got, want, "n {op} 5");
    }
    // operand order and a variable on each side
    let rungs = "[[{compare: '>', a: 5, b: w}, {coil: q}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["w"], &["q"]);
    set(&mut m, "w", 4.0);
    step(&mut m);
    assert_eq!(val(&m, "q"), 1.0);
    set(&mut m, "w", 5.0);
    step(&mut m);
    assert_eq!(val(&m, "q"), 0.0);
}

#[test]
fn move_copies_only_with_power() {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: w, address: '%IW0', type: INT}, {name: m, address: '%QW0', type: INT}, {name: b, address: '%QX0.0', type: BOOL}, {name: z, address: '%QW1', type: INT}, {name: q, address: '%QX0.1', type: BOOL}]";
    let rungs = "[[{contact: x}, {move: w, to: m}, {coil: q}], [{contact: x}, {move: w, to: b}], [{contact: x}, {move: 40000, to: z}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x", "w"], &["m", "b", "z", "q"]);
    set(&mut m, "w", 7.0);
    step(&mut m);
    assert_eq!(
        (val(&m, "m"), val(&m, "b"), val(&m, "z"), val(&m, "q")),
        (0., 0., 0., 0.)
    );
    set(&mut m, "x", 1.0);
    step(&mut m);
    // a bit destination gets (n != 0), a word destination wraps into INT, power passes through to the coil
    assert_eq!(
        (val(&m, "m"), val(&m, "b"), val(&m, "z"), val(&m, "q")),
        (7., 1., -25536., 1.)
    );
    set(&mut m, "x", 0.0);
    set(&mut m, "w", 9.0);
    step(&mut m);
    assert_eq!(
        (val(&m, "m"), val(&m, "q")),
        (7., 0.),
        "no power: destination keeps its value"
    );
}

/// `a op b -> r` behind a contact on `x`: one scan on `pre`, then one on `(a, b)`; returns `r`.
fn math(op: &str, pre: (f64, f64), a: f64, b: f64) -> f64 {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: a, address: '%IW0', type: INT}, {name: b, address: '%IW1', type: INT}, {name: r, address: '%QW0', type: INT}]";
    let rungs = format!("[[{{contact: x}}, {{math: {op}, a: a, b: b, to: r}}]]");
    let mut m = rig(0.1, 1, vars, &rungs, &["x", "a", "b"], &["r"]);
    set(&mut m, "x", 1.0);
    for (a, b) in [pre, (a, b)] {
        set(&mut m, "a", a);
        set(&mut m, "b", b);
        step(&mut m);
    }
    val(&m, "r")
}

#[test]
fn int_edges() {
    assert_eq!(math("ADD", (0., 0.), 32767., 1.), -32768.);
    assert_eq!(math("ADD", (0., 0.), 2., 3.), 5.);
    assert_eq!(math("SUB", (0., 0.), -32768., 1.), 32767.);
    assert_eq!(math("SUB", (0., 0.), 2., 5.), -3.);
    assert_eq!(math("MUL", (0., 0.), 200., 200.), -25536.);
    assert_eq!(math("MUL", (0., 0.), -3., 4.), -12.);
    assert_eq!(math("DIV", (0., 0.), 7., -2.), -3.);
    assert_eq!(math("DIV", (0., 0.), -7., 2.), -3.);
    assert_eq!(math("DIV", (0., 0.), 7., 2.), 3.);
    assert_eq!(
        math("DIV", (0., 0.), -32768., -1.),
        -32768.,
        "wraps like the other ops"
    );
    // divide by zero leaves the destination as it was (here the preload: 9 / 1)
    assert_eq!(math("DIV", (9., 1.), 7., 0.), 9.);
}

#[test]
fn math_runs_only_with_power_and_passes_it_on() {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: r, address: '%QW0', type: INT}, {name: q, address: '%QX0.0', type: BOOL}, {name: b, address: '%QX0.1', type: BOOL}]";
    let rungs = "[[{contact: x}, {math: ADD, a: r, b: 2, to: r}, {coil: q}], [{math: ADD, a: 3, b: 4, to: b}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x"], &["r", "q", "b"]);
    step(&mut m);
    assert_eq!(
        (val(&m, "r"), val(&m, "q"), val(&m, "b")),
        (0., 0., 1.),
        "a bit destination holds 7 != 0"
    );
    set(&mut m, "x", 1.0);
    step(&mut m);
    step(&mut m);
    assert_eq!((val(&m, "r"), val(&m, "q")), (4., 1.));
}

// ---- the tank start/stop example, worked by hand (plan task 5) ----------------------------------------------------
//
// data/models/tank-start-stop.yaml, dt 0.1, scan 5 (scan n runs on step 5 * (n - 1), steps counted from 0, so a scan
// period is 0.5 s). A write made "before step k" is what scan k sees; an output a scan writes shows once that step is
// done. Rung 1: (start OR motor) AND NOT stop -> motor (motor read before its own write: last scan's value, which is
// the seal-in). Rung 2: high -> TON PT 3000 ms (500 ms per scan, so Q on the 7th true scan) -> alarm.
//
//   scan  step  start stop high | rung 1 (motor) | TON count | rung 2 (alarm) | shown after that step
//   1     0     0     0    0    | 0 OR 0 = 0     | 0         | 0              | motor 0, alarm 0
//   2     5     1     0    0    | 1 AND 1 = 1    | 0         | 0              | motor 1 (the start pulse is seen)
//   -     6     0 (pulse over; no scan)                                        | motor 1 holds between scans
//   3     10    0     0    0    | (0 OR 1) = 1   | 0         | 0              | motor 1 (seal-in: start gone, motor
//                                                                                kept by its own contact)
//   4..36 15..  0     0    0    | 1              | 0         | 0              | motor 1; the valve opens (stroke 5 s)
//                                                                                and the tank fills
//   level crossing 2 m: the level after step 179 is below 2 (scan 37, step 180, reads high = 0) and after step 184
//   above it (scan 38, step 185, reads high = 1)
//   38    185   0     0    1    | 1              | 1 (500)   | 0              | alarm 0
//   39    190   0     0    1    | 1              | 2 (1000)  | 0              | alarm 0
//   40    195   0     0    1    | 1              | 3 (1500)  | 0              | alarm 0
//   41    200   0     0    1    | 1              | 4 (2000)  | 0              | alarm 0
//   42    205   0     0    1    | 1              | 5 (2500)  | 0              | alarm 0
//   43    210   0     0    1    | 1              | 6 (3000)  | 0              | alarm 0
//   44    215   0     0    1    | 1              | 7 (3000)  | Q = 1          | alarm 1 (the 7th true scan)
//   45..  220.. 0     0    1    | 1              | 7 (capped)| 1              | alarm 1
//   scan 61 step 300: stop = 1 | (0 OR 1) AND NOT 1 = 0 | -> motor 0, the valve closes; high stays 1 so alarm stays 1
//
// Step 6 onward the valve follows motor (stroke 5 s), so the level does not move until step 7.
#[test]
fn example_matches_hand_trace() {
    let yaml = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let mut m = Model::load(&yaml).unwrap();
    let flag = |m: &Model, t: &str| m.get(t) == Some(Value::Binary(true));
    let level = |m: &Model| val(m, "tank.level");
    let mut settled = f64::NAN;
    for k in 0..400 {
        fn on(m: &mut Model, t: &str, v: bool) {
            assert!(m.apply_writes(&[(t.into(), Value::Binary(v))]).is_empty());
        }
        match k {
            5 => on(&mut m, "start", true),
            6 => on(&mut m, "start", false),
            300 => on(&mut m, "stop", true),
            _ => {}
        }
        step(&mut m);
        let motor = (5..300).contains(&k);
        let alarm = k >= 215;
        assert_eq!(flag(&m, "motor"), motor, "motor after step {k}");
        assert_eq!(flag(&m, "alarm"), alarm, "alarm after step {k}");
        match k {
            0..=6 => assert_eq!(level(&m), 0.0, "dry until the valve moves, step {k}"),
            7 => assert!(level(&m) > 0.0),
            179 => assert!(level(&m) < 2.0),
            184 => assert!(level(&m) > 2.0),
            // stop at 300 closes the valve (5 s stroke = 50 steps): the level is flat from step 360 on
            360 => settled = level(&m),
            399 => assert_eq!(
                level(&m),
                settled,
                "level still rising after the valve closed"
            ),
            _ => {}
        }
    }
    // the same file passes `ferrofire check` for 600 steps (60 s), with the start pulse written (true@5, false@6) so the seal-in carries the motor
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args([
            "check",
            "data/models/tank-start-stop.yaml",
            "--steps",
            "600",
            "--write",
            "start=true@5",
            "--write",
            "start=false@6",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("alarm=true") && text.contains("motor=true"),
        "{text}"
    );
}

#[test]
fn rung_elements_do_not_depend_on_key_order() {
    let y = plc_doc(
        "programs:\n  p:\n    vars:\n      - {name: cnt, type: INT}\n    rungs:\n      - - {instance: t, preset_ms: 5, timer: TON}\n        - {b: 1, a: cnt, compare: gt}\n        - {to: cnt, b: 1, a: cnt, math: ADD}\n",
        "program: p",
    );
    assert!(parse(&y).is_ok(), "{:?}", parse(&y).err());
}

#[test]
fn a_bad_variable_is_named() {
    let y = |v: &str| {
        plc_doc(
            &format!("programs:\n  p:\n    vars:\n      - {v}\n    rungs: []\n"),
            "program: p",
        )
    };
    let e = parse(&y("{name: w, type: LREAL}")).unwrap_err();
    assert!(e.contains("variable 0") && e.contains("LREAL"), "{e}");
    let e = parse(&y("{name: w, type: INT, address: '%ML0'}"))
        .and_then(|d| Model::load(&to_yaml(&d)).map(|_| ()))
        .unwrap_err();
    assert!(e.contains("%ML0"), "{e}");
}

#[test]
fn an_element_with_no_known_key_is_named() {
    let y = plc_doc(
        "programs:\n  p:\n    vars: []\n    rungs:\n      - - {zz: 1, yy: 2}\n",
        "program: p",
    );
    let e = parse(&y).unwrap_err();
    assert!(e.contains("unknown rung element `zz`"), "{e}");
}

// ---- per-element power (editor task 1) ----------------------------------------------------------------------------

fn pw(m: &Model, path: &str) -> f64 {
    m.peek(&format!("plc1.pw.{path}"))
        .unwrap_or_else(|| panic!("no power output for {path}"))
}

/// The tank seal-in rung (`r0`: parallel [start | motor], stop nc, motor coil) and the alarm rung (`r1`: high, TON,
/// alarm coil), stepped as in `example_matches_hand_trace`: the power of each element after the step, which is the
/// solved scan and must not move between scans (steps 6..9 below reuse the scan at step 5).
#[test]
fn power_follows_the_hand_trace() {
    let yaml = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let mut m = Model::load(&yaml).unwrap();
    let on = |m: &mut Model, t: &str, v: bool| {
        assert!(m.apply_writes(&[(t.into(), Value::Binary(v))]).is_empty());
    };
    let rung0 = ["r0.0.0.0", "r0.0.1.0", "r0.0", "r0.1", "r0.2"];
    let at = |m: &Model| rung0.map(|p| pw(m, p));
    let rail = |m: &Model| [pw(m, "r1.0"), pw(m, "r1.1"), pw(m, "r1.2")];
    for k in 0..320 {
        match k {
            5 => on(&mut m, "start", true),
            6 => on(&mut m, "start", false),
            300 => on(&mut m, "stop", true),
            _ => {}
        }
        step(&mut m);
        match k {
            // before the first scan result shows
            0..=4 => assert_eq!(at(&m), [0.; 5], "step {k}"),
            // scan 2: start pressed, motor not yet; held through the unscanned steps 6..9 although start fell at 6
            5..=9 => assert_eq!(at(&m), [1., 0., 1., 1., 1.], "step {k}"),
            // scan 3 on: start gone, the seal-in contact carries the rung
            10..=299 => assert_eq!(at(&m), [0., 1., 1., 1., 1.], "step {k}"),
            // scan 61: stop opens the rung after the parallel
            300..=304 => assert_eq!(at(&m), [0., 1., 1., 0., 0.], "step {k}"),
            // scan 62: motor is off, so the seal-in leg is dead too
            _ => assert_eq!(at(&m), [0.; 5], "step {k}"),
        }
        // rung 2: contact high, TON (Q after the 7th true scan, step 215), alarm coil
        match k {
            0..=184 => assert_eq!(rail(&m), [0.; 3], "step {k}"),
            185..=214 => assert_eq!(rail(&m), [1., 0., 0.], "step {k}"),
            _ => assert_eq!(rail(&m), [1., 1., 1.], "step {k}"),
        }
    }
}

/// Between scans the power equals what the held variables say: motor is held at 1 from scan 2, and the power into the
/// coil is the value it wrote, even while the input has already changed.
#[test]
fn power_between_scans_matches_held() {
    let mut m = rig(
        0.1,
        5,
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%QX0.0', type: BOOL}]",
        "[[{contact: x}, {coil: y}]]",
        &["x"],
        &["y"],
    );
    set(&mut m, "x", 1.0);
    step(&mut m); // step 0: scan 1 sees x = 1
    for _ in 0..4 {
        set(&mut m, "x", 0.0);
        step(&mut m); // steps 1..4: no scan, x is already 0 on the wire
        assert_eq!(pw(&m, "r0.1"), val(&m, "y"), "power into the coil is y");
        assert_eq!(pw(&m, "r0.1"), 1.0);
    }
    step(&mut m); // step 5: scan 2 sees x = 0
    assert_eq!((pw(&m, "r0.1"), val(&m, "y")), (0.0, 0.0));
}

/// An input is shown as its live wire while the power keys are held: `x` drops between scans, its own key follows at
/// once and the power into the coil stays at the last scan (docs/ladder.md "Editor and live view").
#[test]
fn input_key_is_live_while_power_is_held() {
    let mut m = rig(
        0.1,
        5,
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%QX0.0', type: BOOL}]",
        "[[{contact: x}, {coil: y}]]",
        &["x"],
        &["y"],
    );
    set(&mut m, "x", 1.0);
    step(&mut m); // scan 1 sees x = 1
    set(&mut m, "x", 0.0);
    step(&mut m); // no scan
    assert_eq!(
        m.peek("plc1.i.x"),
        Some(0.0),
        "the input key is the live wire"
    );
    assert_eq!(pw(&m, "r0.0"), 1.0, "the power is the last scan");
    assert_eq!(pw(&m, "r0.1"), 1.0);
}

/// A diagram with a `programs` map but no plc block compiles to the same outputs as one without: no power keys.
#[test]
fn no_extra_outputs_without_plc() {
    let base = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n";
    let with = base.replace(
        "blocks:",
        "programs:\n  p:\n    vars: [{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%QX0.0', type: BOOL}]\n    rungs: [[{contact: x}, {coil: y}]]\nblocks:",
    );
    let (a, b) = (Model::load(base).unwrap(), Model::load(&with).unwrap());
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(b.peek("plc1.pw.r0.0"), None);
    assert_eq!(b.peek("plc1.i.x"), None);
}

#[test]
fn pw_name_refused() {
    let e = err(&mutated("name: seal, type: BOOL", "name: pw, type: BOOL"));
    assert!(e.contains("`pw`") && e.contains("reserved"), "{e}");
    let timer = "
programs:
  p:
    vars: [{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]
    rungs: [[{contact: x}, {timer: TON, instance: pw, preset_ms: 100}, {coil: q}]]
blocks:
  - {id: plc1, type: plc, params: {program: p}}
";
    let e = err(&format!("version: 2\ndt: 0.1\n{timer}"));
    assert!(e.contains("`pw`") && e.contains("reserved"), "{e}");
}

/// Cost of the per-element power outputs: compile and per-step time on the tank example and on 200 rungs of
/// contact, contact, coil. Run with `--ignored --nocapture`; the numbers go in the commit body.
#[test]
#[ignore = "manual measurement: make test-one T=ladder ARGS=\"-- --ignored --nocapture\""]
fn power_outputs_cost() {
    use std::time::Instant;
    let tank = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let vars = (0..200).map(|i| format!("{{name: v{i}, type: BOOL}}"));
    let rungs = (0..200)
        .map(|i| format!("[{{contact: v{i}}}, {{contact: v{i}, nc: true}}, {{coil: v{i}}}]"));
    let big = format!(
        "version: 2\ndt: 0.1\nprograms:\n  p:\n    vars: [{}, {{name: x, address: '%IX0.0', type: BOOL}}]\n    rungs: [{}]\nblocks:\n  - {{id: plc1, type: plc, params: {{program: p}}}}\n  - {{id: i, type: input, params: {{tag: x, kind: binary, default: 0}}}}\nwires:\n  - {{from: i.out, to: plc1.x}}\n",
        vars.collect::<Vec<_>>().join(", "),
        rungs.collect::<Vec<_>>().join(", ")
    );
    let cases = [("tank", tank), ("200 rungs", big)];
    // with `run`, the model carries the force tags of every variable
    for ((name, yaml), run) in cases.iter().flat_map(|c| [(c, false), (c, true)]) {
        let t = Instant::now();
        let mut m = match run {
            true => Model::load_for_run(yaml, None).unwrap(),
            false => Model::load(yaml).unwrap(),
        };
        let load = t.elapsed();
        let t = Instant::now();
        for _ in 0..1000 {
            step(&mut m);
        }
        println!(
            "{name} run={run}: compile {load:?}, 1000 steps {:?}",
            t.elapsed()
        );
    }
}

#[test]
fn desc_roundtrips_yaml() {
    let y = "version: 2\ndt: 0.1\nprograms:\n  p:\n    vars:\n      - {name: a, address: '%IX0.0', type: BOOL, desc: Start button}\n      - {name: q, type: BOOL}\n    rungs:\n      - - {contact: a}\n        - {coil: q}\nblocks: []\n";
    let d = parse(y).unwrap();
    assert_eq!(
        d.programs["p"].vars[0].desc.as_deref(),
        Some("Start button")
    );
    assert_eq!(d.programs["p"].vars[1].desc, None);
    let out = to_yaml(&d);
    assert!(out.contains("desc: Start button"));
    assert_eq!(out.matches("desc").count(), 1);
    assert_eq!(parse(&out).unwrap(), d);
}

// ---- forcing (task 6) ----

fn ints() -> String {
    // an INT input `n` wired from a constant 7.9, and a coil that copies nothing: only the latch matters
    "version: 2\ndt: 0.1\nprograms:
  p:
    vars:
      - {name: x, address: '%IX0.0', type: BOOL}
      - {name: n, address: '%IW0', type: INT}
      - {name: q, address: '%QX0.0', type: BOOL}
    rungs:
      - - {contact: x}
        - {coil: q}
blocks:
  - {id: k, type: constant, params: {value: 1}}
  - {id: k2, type: constant, params: {value: 7.9}}
  - {id: plc1, type: plc, params: {program: p}}
  - {id: o, type: output, params: {tag: o}}
wires:
  - {from: k.out, to: plc1.x}
  - {from: k2.out, to: plc1.n}
  - {from: plc1.q, to: o.in}
"
    .into()
}

fn forced(y: &str) -> Model {
    Model::load_for_run(y, None).unwrap()
}

#[test]
fn force_tags_only_for_a_run() {
    let has = |m: &Model| m.input_tags().any(|t| t.contains(".force"));
    assert!(!has(&Model::load(&good()).unwrap()));
    assert!(has(&forced(&good())));
    // two tags per variable
    let m = forced(&good());
    let mut t: Vec<_> = m.input_tags().filter(|t| t.contains(".force")).collect();
    t.sort();
    let want: Vec<String> = ["force", "forceval"]
        .iter()
        .flat_map(|k| ["motor", "seal", "start", "stop"].map(|v| format!("plc1.{k}.{v}")))
        .collect();
    assert_eq!(t, want);
    // published bytes of the shipped plc model are unchanged by check/bundle compile
    let y = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    assert!(!Model::load(&y)
        .unwrap()
        .input_tags()
        .any(|t| t.contains(".force")));
}

#[test]
fn forced_value_wins_then_clears_same_scan() {
    use ferrofire::model::Value;
    let mut m = forced(&good());
    let q = |m: &Model| m.peek("plc1.motor");
    let dt = m.dt;
    m.step(dt);
    assert_eq!(q(&m), Some(1.0));
    // forcing start to 0 while its wire is 1: the seal-in never starts
    let w = |t: &str, v| (t.to_string(), v);
    assert!(m
        .apply_writes(&[w("plc1.force.start", Value::Binary(true))])
        .is_empty());
    m.step(dt);
    m.step(dt);
    assert_eq!(q(&m), Some(0.0));
    assert!(m
        .apply_writes(&[w("plc1.force.start", Value::Binary(false))])
        .is_empty());
    m.step(dt);
    assert_eq!(q(&m), Some(1.0));
}

#[test]
fn force_an_int_input_fits_like_the_wire() {
    use ferrofire::model::Value;
    let mut m = forced(&ints());
    let w = |t: &str, v| (t.to_string(), v);
    m.apply_writes(&[
        w("plc1.force.n", Value::Binary(true)),
        w("plc1.forceval.n", Value::Analog(-40000.7)),
    ]);
    let dt = m.dt;
    m.step(dt);
    assert_eq!(m.peek("plc1.i.n"), Some(-32768.0));
    m.apply_writes(&[w("plc1.forceval.n", Value::Analog(-3.9))]);
    m.step(dt);
    assert_eq!(m.peek("plc1.i.n"), Some(-3.0));
    m.apply_writes(&[w("plc1.force.n", Value::Binary(false))]);
    m.step(dt);
    assert_eq!(m.peek("plc1.i.n"), Some(7.0));
}

/// Internals and outputs: `m` has a reader above and below its coil, `s` is a set bit, `u` no rung writes, `n` a move.
fn held_bits() -> Model {
    forced(
        "version: 2\ndt: 0.1\nprograms:
  p:
    vars:
      - {name: a, address: '%IX0.0', type: BOOL}
      - {name: q, address: '%QX0.0', type: BOOL}
      - {name: m, type: BOOL}
      - {name: above, type: BOOL}
      - {name: below, type: BOOL}
      - {name: s, type: BOOL}
      - {name: u, type: BOOL}
      - {name: n, type: INT}
    rungs:
      - - {contact: m}
        - {coil: above}
      - - {contact: a}
        - {coil: m}
      - - {contact: m}
        - {coil: below}
      - - {contact: a}
        - {coil: q}
      - - {contact: a}
        - {coil: s, mode: set}
      - - {move: 5, to: n}
blocks:
  - {id: plc1, type: plc, params: {program: p}}
  - {id: i, type: input, params: {tag: a, kind: binary, default: 0}}
  - {id: o, type: output, params: {tag: out, kind: binary}}
wires:
  - {from: i.out, to: plc1.a}
  - {from: plc1.q, to: o.in}
",
    )
}

/// Writes `force` and `forceval` of each pair's variable, runs one scan.
fn force(m: &mut Model, vars: &[(&str, bool, f64)]) {
    for (v, on, val) in vars {
        let w = [
            (format!("plc1.force.{v}"), Value::Binary(*on)),
            (format!("plc1.forceval.{v}"), Value::Analog(*val)),
        ];
        assert!(m.apply_writes(&w).is_empty(), "{v}");
    }
    let dt = m.dt;
    m.step(dt);
}

#[test]
fn forced_output_and_internal_beat_the_coil() {
    let mut m = held_bits();
    let v = |m: &Model, v: &str| m.peek(&format!("plc1.v.{v}"));
    force(&mut m, &[("m", true, 1.0), ("q", true, 1.0)]);
    for n in ["m", "q", "above", "below"] {
        assert_eq!(v(&m, n), Some(1.0), "{n}");
    }
    assert_eq!(m.peek("out"), Some(1.0));
    // a normal coil recomputes after the release; `above` reads it a scan later, as ever
    force(&mut m, &[("m", false, 1.0), ("q", false, 1.0)]);
    assert_eq!(v(&m, "above"), Some(1.0));
    force(&mut m, &[]);
    for n in ["m", "q", "above", "below"] {
        assert_eq!(v(&m, n), Some(0.0), "{n}");
    }
}

#[test]
fn a_set_bit_and_an_unwritten_bit_keep_the_forced_value() {
    let mut m = held_bits();
    let v = |m: &Model, v: &str| m.peek(&format!("plc1.v.{v}"));
    force(&mut m, &[("s", true, 1.0), ("u", true, 1.0)]);
    force(&mut m, &[("s", false, 0.0), ("u", false, 0.0)]);
    assert_eq!((v(&m, "s"), v(&m, "u")), (Some(1.0), Some(1.0)));
    // forced off beats the set coil while its power is on
    m.apply_writes(&[("a".to_string(), Value::Binary(true))]);
    force(&mut m, &[("s", true, 0.0)]);
    assert_eq!(v(&m, "s"), Some(0.0));
}

#[test]
fn a_forced_int_is_clamped_and_truncated() {
    let mut m = held_bits();
    let n = |m: &Model| m.peek("plc1.v.n");
    force(&mut m, &[("n", true, -40000.7)]);
    assert_eq!(n(&m), Some(-32768.0));
    force(&mut m, &[("n", true, 7.9)]);
    assert_eq!(n(&m), Some(7.0));
    force(&mut m, &[("n", false, 7.9)]);
    assert_eq!(n(&m), Some(5.0));
}

#[test]
fn user_tag_clashing_with_a_force_tag_errors_cleanly() {
    let y = good().replace(
        "  - {id: o, type: output, params: {tag: m}}",
        "  - {id: o, type: output, params: {tag: m}}\n  - {id: c, type: input, params: {tag: plc1.force.start}}",
    );
    assert_ne!(y, good());
    let e = Model::load_for_run(&y, None)
        .err()
        .expect("clash must error");
    assert!(e.contains("plc1.force.start"), "{e}");
}

// ---- standalone model (fd-ladder task 1) -------------------------------------------------------------------------

use ferrofire::model::diagram::ladder::{solo_model, Program};

fn solo(vars_rungs: &str, dt: f64) -> Result<Model, String> {
    let p: Program = serde_saphyr::from_str(vars_rungs).unwrap();
    solo_model(&p, dt)
}
fn bin(m: &Model, tag: &str) -> Option<Value> {
    m.get(tag)
}

#[test]
fn solo_model_tags_are_variable_names() {
    let d = parse(&good()).unwrap();
    let p = d.programs["start_stop"].clone();
    let mut m = solo_model(&p, 0.1).unwrap();
    assert!(m
        .apply_writes(&[("start".into(), Value::Binary(true))])
        .is_empty());
    assert_eq!(bin(&m, "motor"), Some(Value::Binary(false)));
    assert_eq!(
        bin(&m, "seal"),
        None,
        "internal variables are not published"
    );
    assert_eq!(
        m.apply_writes(&[("motor".into(), Value::Binary(true))]),
        ["motor"],
        "an output is not writable"
    );
    step(&mut m);
    assert_eq!(bin(&m, "motor"), Some(Value::Binary(true)));
}

#[test]
fn solo_model_ton_fires_on_the_seventh_true_scan() {
    let mut m = solo(
        &format!(
            "vars: {XQ}\nrungs: [[{{contact: x}}, {{timer: TON, instance: t1, preset_ms: 3000}}, {{coil: q}}]]"
        ),
        0.5,
    )
    .unwrap();
    let q: Vec<bool> = (0..8)
        .map(|_| {
            assert!(m
                .apply_writes(&[("x".into(), Value::Binary(true))])
                .is_empty());
            step(&mut m);
            bin(&m, "q") == Some(Value::Binary(true))
        })
        .collect();
    assert_eq!(q, [false, false, false, false, false, false, true, true]);
}

#[test]
fn solo_model_int_input_clamps() {
    let mut m = solo(
        "vars: [{name: a, address: '%IW0', type: INT}, {name: b, address: '%QW0', type: INT}]\nrungs: [[{move: a, to: b}]]",
        0.1,
    )
    .unwrap();
    let got: Vec<f64> = [1e9, -1e9, 2.7]
        .iter()
        .map(|&x| {
            set(&mut m, "a", x);
            step(&mut m);
            val(&m, "b")
        })
        .collect();
    assert_eq!(got, [32767.0, -32768.0, 2.0]);
}

#[test]
fn solo_model_refuses_a_bad_program() {
    let e = solo(
        "vars: [{name: m, address: '%QX0.0', type: BOOL}]\nrungs: [[{contact: ghost}, {coil: m}]]",
        0.1,
    )
    .err()
    .expect("should fail");
    assert!(e.contains("ghost"), "{e}");
}

#[test]
fn solo_model_empty_program_loads_and_steps() {
    let mut m = solo("vars: []\nrungs: []", 0.1).unwrap();
    step(&mut m);
    assert_eq!(bin(&m, "anything"), None);
}

#[test]
fn solo_model_refuses_a_bad_dt() {
    for dt in [0.0, -0.1, f64::NAN] {
        let e = solo("vars: []\nrungs: []", dt).err();
        assert!(e.is_some(), "dt {dt} should be refused");
    }
}

// ---- edge contacts (IEC 61131-3 P and N) ------------------------------------------------------------------------

/// One edge contact `e` on `x` driving `q`, plus a plain contact that must not disturb it; returns `q` after each scan.
fn edge_trace(edge: &str, xs: &[f64]) -> Vec<f64> {
    let vars =
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]";
    let rungs = format!("[[{{contact: x, edge: {edge}}}, {{coil: q}}]]");
    let mut m = rig(0.1, 1, vars, &rungs, &["x"], &["q"]);
    xs.iter()
        .map(|&x| {
            set(&mut m, "x", x);
            step(&mut m);
            val(&m, "q")
        })
        .collect()
}

#[test]
fn p_contact_fires_one_scan_per_rising_edge() {
    // an input already on at the first scan fires once (the held previous value starts at 0)
    assert_eq!(
        edge_trace("p", &[1., 1., 1., 0., 0., 1., 1., 0.]),
        [1., 0., 0., 0., 0., 1., 0., 0.]
    );
    assert_eq!(edge_trace("p", &[0., 0., 1., 0.]), [0., 0., 1., 0.]);
}

#[test]
fn n_contact_fires_one_scan_per_falling_edge() {
    assert_eq!(
        edge_trace("n", &[1., 1., 0., 0., 1., 0., 0.]),
        [0., 0., 1., 0., 0., 1., 0.]
    );
    assert_eq!(edge_trace("n", &[0., 0.]), [0., 0.]);
}

#[test]
fn edge_contact_holds_between_scans() {
    let vars =
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]";
    let mut m = rig(
        0.1,
        3,
        vars,
        "[[{contact: x, edge: p}, {coil: q}]]",
        &["x"],
        &["q"],
    );
    set(&mut m, "x", 1.0);
    let qs: Vec<f64> = (0..7)
        .map(|_| {
            step(&mut m);
            val(&m, "q")
        })
        .collect();
    // scans at steps 0, 3 and 6: the edge shows at step 0 and is held until the next scan clears it
    assert_eq!(qs, [1., 1., 1., 0., 0., 0., 0.]);
}

#[test]
fn edge_with_nc_is_refused() {
    let e = err(&mutated(
        "{contact: stop, nc: true}",
        "{contact: stop, nc: true, edge: p}",
    ));
    assert!(
        e.contains("plc1.start_stop.rung 1") && e.contains("edge") && e.contains("nc"),
        "{e}"
    );
    let e = err(&mutated(
        "{contact: stop, nc: true}",
        "{contact: stop, edge: x}",
    ));
    assert!(e.contains("edge"), "{e}");
    checks_pass(&mutated(
        "{contact: stop, nc: true}",
        "{contact: stop, edge: n}",
    ));
}

#[test]
fn edge_contacts_have_live_state_keys() {
    let vars =
        "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]";
    let mut m = rig(
        0.1,
        1,
        vars,
        "[[{contact: x, edge: p}, {coil: q}]]",
        &["x"],
        &["q"],
    );
    set(&mut m, "x", 1.0);
    step(&mut m);
    assert_eq!(m.peek("plc1.e.r0.0"), Some(1.0));
}

#[test]
fn edge_contact_in_a_parallel_leg() {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%IX0.1', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]";
    let rungs = "[[{parallel: [[{contact: x, edge: p}], [{contact: y}]]}, {coil: q}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x", "y"], &["q"]);
    let mut run = |x: f64, y: f64| {
        set(&mut m, "x", x);
        set(&mut m, "y", y);
        step(&mut m);
        val(&m, "q")
    };
    // x fires on its first scan only; y alone keeps the other leg on
    assert_eq!(
        [run(1., 0.), run(1., 0.), run(1., 1.), run(0., 0.)],
        [1., 0., 1., 0.]
    );
    assert_eq!(m.peek("plc1.e.r0.0.0.0"), Some(0.0));
}

#[test]
fn two_edge_contacts_on_one_variable_keep_separate_state() {
    let vars = "[{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}, {name: r, address: '%QX0.1', type: BOOL}]";
    let rungs = "[[{contact: x, edge: p}, {coil: q}], [{contact: x, edge: n}, {coil: r}]]";
    let mut m = rig(0.1, 1, vars, rungs, &["x"], &["q", "r"]);
    let mut qr = Vec::new();
    for x in [1., 1., 0., 0.] {
        set(&mut m, "x", x);
        step(&mut m);
        qr.push((val(&m, "q"), val(&m, "r")));
    }
    assert_eq!(qr, [(1., 0.), (0., 0.), (0., 1.), (0., 0.)]);
}

// ---- online edit (`Model::adopt`) ---------------------------------------------------------------------------------

/// Edge contact rungs: `b` counts rising `go`, `a` counts rising `y`, which the last rung writes after `a` read it.
const EDGE_A: &str = "[{contact: y, edge: p}, {math: ADD, a: a, b: 1, to: a}]";
const EDGE_B: &str = "[{contact: go, edge: p}, {math: ADD, a: b, b: 1, to: b}]";
const SET_Y: &str = "[{contact: go}, {coil: y}]";
const TIMED: &str = "[{contact: go}, {timer: TON, instance: t1, preset_ms: 5000}, {coil: q}]";
const VARS: &str = "{name: go, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}, {name: y, type: BOOL}, {name: a, type: INT}, {name: b, type: INT}";

fn online(vars: &str, rungs: &[&str]) -> Model {
    let yaml = format!(
        "version: 2\ndt: 0.1\nprograms:\n  p:\n    vars: [{vars}]\n    rungs: [{}]\nblocks:\n  - {{id: u, type: input, params: {{tag: go, kind: analog, default: 0}}}}\n  - {{id: plc1, type: plc, params: {{program: p}}}}\n  - {{id: o, type: output, params: {{tag: q}}}}\nwires:\n  - {{from: u.out, to: plc1.go}}\n  - {{from: plc1.q, to: o.in}}\n",
        rungs.join(", ")
    );
    Model::load_for_run(&yaml, None).unwrap_or_else(|e| panic!("{e}\n{yaml}"))
}

fn peek(m: &Model, s: &str) -> f64 {
    m.peek(s).unwrap_or_else(|| panic!("no {s}"))
}

fn adopted(mut new: Model, old: &mut Model) -> Model {
    new.adopt(old).unwrap();
    new
}

#[test]
fn a_running_timer_and_a_held_force_survive_an_added_rung() {
    let rungs = [TIMED, EDGE_B];
    let mut old = online(VARS, &rungs);
    set(&mut old, "go", 1.0);
    set(&mut old, "plc1.forceval.y", 1.0);
    set(&mut old, "plc1.force.y", 1.0);
    for _ in 0..20 {
        step(&mut old);
    }
    let (et, t) = (peek(&old, "plc1.t.t1.et"), old.time);
    assert_eq!((et, peek(&old, "plc1.v.b")), (1900.0, 1.0));
    let new_vars = format!("{VARS}, {{name: m, type: INT, init: 7}}");
    let edge_on_go = "[{contact: go, edge: p}, {math: ADD, a: m, b: 1, to: m}]";
    let mut m = adopted(online(&new_vars, &[edge_on_go, TIMED, EDGE_B]), &mut old);
    assert_eq!((peek(&m, "plc1.t.t1.et"), m.time), (et, t));
    assert_eq!(peek(&m, "plc1.force.y"), 1.0);
    assert_eq!(
        peek(&m, "plc1.v.m"),
        7.0,
        "a new variable starts at its init"
    );
    for _ in 0..3 {
        step(&mut m);
    }
    assert_eq!(peek(&m, "plc1.t.t1.et"), et + 300.0);
    // `go` was on all along: neither the new contact nor the moved one saw an edge
    assert_eq!((peek(&m, "plc1.v.m"), peek(&m, "plc1.v.b")), (7.0, 1.0));
    assert_eq!(peek(&m, "plc1.v.y"), 1.0, "still forced");
    // and the new contact does see the next one
    set(&mut m, "go", 0.0);
    step(&mut m);
    set(&mut m, "go", 1.0);
    step(&mut m);
    assert_eq!((peek(&m, "plc1.v.m"), peek(&m, "plc1.v.b")), (8.0, 2.0));
}

#[test]
fn an_edge_not_yet_seen_still_fires_after_a_rung_is_added_above_it() {
    let mut old = online(VARS, &[EDGE_A, SET_Y]);
    set(&mut old, "go", 1.0);
    step(&mut old);
    // `y` rose below the contact that reads it: the next scan sees the edge
    assert_eq!((peek(&old, "plc1.v.y"), peek(&old, "plc1.v.a")), (1.0, 0.0));
    let mut m = adopted(online(VARS, &[TIMED, EDGE_A, SET_Y]), &mut old);
    step(&mut m);
    assert_eq!(peek(&m, "plc1.v.a"), 1.0);
}

#[test]
fn two_copies_of_a_rung_keep_their_own_edge_memory() {
    // the first copy reads `y` before it rises, the second after: only the first has the edge still to see
    let mut old = online(VARS, &[EDGE_A, SET_Y, EDGE_A]);
    set(&mut old, "go", 1.0);
    step(&mut old);
    assert_eq!(peek(&old, "plc1.v.a"), 1.0);
    let mut m = adopted(online(VARS, &[EDGE_A, SET_Y, EDGE_A]), &mut old);
    step(&mut m);
    assert_eq!(peek(&m, "plc1.v.a"), 2.0);
}

#[test]
fn a_new_falling_edge_contact_on_a_bit_that_is_on_fires_when_it_drops() {
    let fall = "[{contact: go, edge: n}, {math: ADD, a: a, b: 1, to: a}]";
    let mut old = online(VARS, &[SET_Y]);
    set(&mut old, "go", 1.0);
    step(&mut old);
    let mut m = adopted(online(VARS, &[SET_Y, fall]), &mut old);
    set(&mut m, "go", 0.0);
    step(&mut m);
    assert_eq!(peek(&m, "plc1.v.a"), 1.0);
}

#[test]
fn a_changed_type_starts_over_and_a_removed_instance_drops() {
    let off = "[{contact: go}, {timer: TOF, instance: t1, preset_ms: 5000}, {coil: q}]";
    let fall = "[{contact: a, edge: n}, {coil: y}]";
    let mut old = online(VARS, &[TIMED, fall]);
    set(&mut old, "go", 1.0);
    set(&mut old, "plc1.forceval.a", 5.0);
    set(&mut old, "plc1.force.a", 1.0);
    for _ in 0..10 {
        step(&mut old);
    }
    assert_eq!(peek(&old, "plc1.v.a"), 5.0);
    // `a` is now a BOOL and `t1` a TOF
    let vars = VARS.replace("{name: a, type: INT}", "{name: a, type: BOOL}");
    let mut m = adopted(online(&vars, &[off, fall]), &mut old);
    for s in [
        "plc1.v.a",
        "plc1.force.a",
        "plc1.forceval.a",
        "plc1.t.t1.acc",
    ] {
        assert_eq!(peek(&m, s), 0.0, "{s}");
    }
    step(&mut m);
    assert_eq!(peek(&m, "plc1.v.y"), 0.0, "no edge from the old INT");
    let mut gone = adopted(online(&vars, &[SET_Y]), &mut m);
    step(&mut gone);
    assert_eq!(gone.peek("plc1.t.t1.acc"), None);
}

/// A grid (IEEE 9-bus with its frequency loop), a belt, a PID and a ladder program that scans every third step.
fn plant() -> ferrofire::model::diagram::Diagram {
    let mut d = parse(&std::fs::read_to_string("data/models/ieee9.yaml").unwrap()).unwrap();
    let extra = parse(
        "version: 2
dt: 0.1
programs:
  p:
    vars: [{name: go, address: '%IX0.0', type: BOOL}, {name: run, address: '%QX0.0', type: BOOL}, {name: cnt, type: INT}, {name: seen, type: BOOL}, {name: full, type: BOOL}, {name: pulse, type: BOOL}]
    rungs:
      - [{contact: go}, {timer: TON, instance: t1, preset_ms: 900}, {coil: run}]
      - [{contact: t1.Q, edge: p}, {coil: seen, mode: set}]
      - [{contact: go, edge: p}, {math: ADD, a: cnt, b: 1, to: cnt}]
      - [{contact: go}, {counter: CTU, instance: c1, preset: 3}, {coil: full}]
      - [{contact: go}, {timer: TP, instance: t2, preset_ms: 900}, {coil: pulse}]
blocks:
  - {id: u, type: input, params: {tag: go, kind: binary, default: 0}}
  - {id: feed, type: input, params: {tag: feed, kind: binary, default: 0}}
  - {id: sp, type: input, params: {tag: sp, kind: analog, default: 3}}
  - {id: plc1, type: plc, params: {program: p, scan: 3}}
  - {id: belt, type: belt, params: {length: 2, max_speed: 1}}
  - {id: pid, type: pid, params: {kp: 1, ki: 0.5, kd: 0.1, tf: 0.2, min: -100, max: 100}}
  - {id: o2, type: output, params: {tag: pidout}}
wires:
  - {from: u.out, to: plc1.go}
  - {from: plc1.run, to: belt.run}
  - {from: feed.out, to: belt.feed}
  - {from: sp.out, to: pid.in}
  - {from: pid.out, to: o2.in}
",
    )
    .unwrap();
    d.blocks.extend(extra.blocks);
    d.wires.extend(extra.wires);
    d.programs = extra.programs;
    d
}

/// The writes of step `k`: the belt is fed and stopped, the grid is loaded and a force goes on.
fn script(m: &mut Model, k: usize) {
    let tag = |t: &str, x: f64| (t.to_string(), Value::Analog(x));
    let mut w = vec![
        tag("go", f64::from(u8::from(k % 41 < 30))),
        tag("feed", f64::from(u8::from(k % 7 < 3))),
    ];
    if k == 20 {
        w.push(tag("bus-5.load_mw", 140.0));
        w.push(tag("plc1.forceval.seen", 0.0));
        w.push(tag("plc1.force.seen", 1.0));
    }
    assert_eq!(m.apply_writes(&w), Vec::<String>::new());
}

#[test]
fn adopting_the_same_diagram_mid_run_changes_no_bit() {
    let d = plant();
    let load = || Model::load_for_run(&to_yaml(&d), None).unwrap();
    let mut syms: Vec<String> = ferrofire::model::diagram::ladder::live(&d)
        .into_iter()
        .map(|p| p.1)
        .collect();
    syms.extend(
        [
            "pid.out",
            "belt.count_in",
            "belt.count_out",
            "belt.on_belt",
            "belt.travel",
            "plc1.s.tick",
        ]
        .map(String::from),
    );
    let seen = |m: &Model| -> Vec<(String, u64)> {
        let tags = m.snapshot().into_iter().map(|(n, v)| {
            let x = match v {
                Value::Analog(x) => x,
                Value::Binary(b) => f64::from(u8::from(b)),
            };
            (n.to_string(), x.to_bits())
        });
        tags.chain(syms.iter().map(|s| (s.clone(), peek(m, s).to_bits())))
            .chain([("time".to_string(), m.time.to_bits())])
            .collect()
    };
    let (mut whole, mut half) = (load(), load());
    for k in 0..300 {
        script(&mut whole, k);
        script(&mut half, k);
        // 37 is between two scans; 100 has a written but not yet stepped load
        if k == 37 || k == 100 {
            half = adopted(load(), &mut half);
        }
        whole.step(0.1);
        half.step(0.1);
        assert_eq!(seen(&whole), seen(&half), "step {k}");
    }
    assert!(
        peek(&whole, "belt.count_out") > 0.0,
        "the line was exercised"
    );
    assert!(peek(&whole, "plc1.t.c1.cv") > 1.0, "the counter counted");
}

#[test]
fn a_model_with_another_power_case_is_not_adopted() {
    let mut old = Model::load_for_run(&to_yaml(&plant()), None).unwrap();
    old.step(0.1);
    let mut new = online(VARS, &[SET_Y]);
    let e = new.adopt(&mut old).unwrap_err();
    assert!(e.contains("restart the run"), "{e}");
    assert_eq!((new.time, old.time), (0.0, 0.1));
    old.step(0.1);
}

// ---- REAL and TIME --------------------------------------------------------------------------------------------------

/// Writes the inputs, then steps twice: the scan, and the step on which its held values show.
fn scans(m: &mut Model, ins: &[(&str, f64)]) {
    for &(t, x) in ins {
        set(m, t, x);
    }
    step(m);
    step(m);
}

#[test]
fn real_compare_move_and_math_trace() {
    let mut m = solo(
        "vars:
  - {name: a, address: '%ID0', type: REAL}
  - {name: k, address: '%IW0', type: INT}
  - {name: r, address: '%QD0', type: REAL}
  - {name: i, address: '%QW0', type: INT}
  - {name: d, address: '%QD1', type: REAL}
  - {name: c, address: '%QX0.0', type: BOOL}
rungs:
  - [{math: MUL, a: a, b: 1.5, to: r}]
  - [{move: r, to: i}]
  - [{math: DIV, a: a, b: k, to: d}]
  - [{compare: '>', a: a, b: 2.5}, {coil: c}]
",
        0.1,
    )
    .unwrap();
    let c = |m: &Model| m.get("c") == Some(Value::Binary(true));
    scans(&mut m, &[("a", 2.5), ("k", 4.0)]);
    assert_eq!(
        (val(&m, "r"), val(&m, "i"), val(&m, "d")),
        (3.75, 3.0, 0.625)
    );
    assert!(!c(&m));
    scans(&mut m, &[("a", -2.75), ("k", 0.0)]);
    assert_eq!(
        (val(&m, "r"), val(&m, "i"), val(&m, "d")),
        (-4.125, -4.0, 0.625),
        "DIV by 0 holds the REAL"
    );
    scans(&mut m, &[("a", 30000.0), ("k", 7.0)]);
    assert_eq!((val(&m, "r"), val(&m, "i")), (45000.0, -20536.0));
    assert!(c(&m));
}

#[test]
fn an_int_quotient_into_a_real_keeps_the_fraction() {
    let mut m = solo(
        "vars: [{name: k, address: '%IW0', type: INT}, {name: r, address: '%QD0', type: REAL}]
rungs: [[{math: DIV, a: k, b: 4, to: r}]]",
        0.1,
    )
    .unwrap();
    scans(&mut m, &[("k", 7.0)]);
    assert_eq!(val(&m, "r"), 1.75);
}

#[test]
fn a_result_that_is_not_finite_keeps_the_old_value() {
    let mut m = solo(
        "vars:
  - {name: a, address: '%ID0', type: REAL}
  - {name: r, address: '%QD0', type: REAL}
  - {name: i, address: '%QW0', type: INT}
  - {name: t, address: '%QD1', type: TIME}
  - {name: b, address: '%QX0.0', type: BOOL}
rungs:
  - [{math: MUL, a: a, b: a, to: r}]
  - [{math: MUL, a: a, b: a, to: i}]
  - [{math: MUL, a: a, b: a, to: t}]
  - [{math: MUL, a: a, b: a, to: b}]
",
        0.1,
    )
    .unwrap();
    let all = |m: &Model| (val(m, "r"), val(m, "i"), val(m, "t"));
    scans(&mut m, &[("a", 3.0)]);
    assert_eq!(all(&m), (9.0, 9.0, 9.0));
    scans(&mut m, &[("a", 1e200)]);
    assert_eq!(all(&m), (9.0, 9.0, 9.0));
    // a bit takes `!= 0`, so infinity is true: only the other destinations are held
    assert_eq!(m.get("b"), Some(Value::Binary(true)));
    scans(&mut m, &[("a", 4.0)]);
    assert_eq!(all(&m), (16.0, 16.0, 16.0));
}

/// The guard comes with a REAL or TIME variable: a program without one stores what it always stored.
#[test]
fn a_bit_and_word_program_has_no_finite_guard() {
    let mut m = solo(
        "vars: [{name: i, address: '%QW0', type: INT, init: 5}]
rungs: [[{math: MUL, a: 1.0e200, b: 1.0e200, to: i}]]",
        0.1,
    )
    .unwrap();
    scans(&mut m, &[]);
    assert!(val(&m, "i").is_nan(), "{}", val(&m, "i"));
}

const PRESET_VARS: &str = "[{name: x, address: '%IX0.0', type: BOOL}, {name: d, address: '%ID0', type: TIME}, {name: q, address: '%QX0.0', type: BOOL}, {name: e, address: '%QD0', type: TIME}]";

/// `kind` with the preset `pt` on a 500 ms scan; `e` is `t1.ET`.
fn timed(kind: &str, pt: &str) -> Model {
    rig(
        0.5,
        1,
        PRESET_VARS,
        &format!("[[{{contact: x}}, {{timer: {kind}, instance: t1, preset_ms: {pt}}}, {{coil: q}}], [{{move: t1.ET, to: e}}]]"),
        &["x", "d"],
        &["q", "e"],
    )
}

#[test]
fn a_time_variable_preset_times_as_the_number_does() {
    for kind in ["TON", "TOF", "TP"] {
        let (mut var, mut num) = (timed(kind, "d"), timed(kind, "1500"));
        let mut fired = false;
        for x in [0., 1., 1., 1., 1., 1., 1., 0., 0., 0., 0., 0., 0.] {
            set(&mut var, "x", x);
            set(&mut var, "d", 1500.0);
            set(&mut num, "x", x);
            step(&mut var);
            step(&mut num);
            let out = |m: &Model| (val(m, "q"), val(m, "e"));
            assert_eq!(out(&var), out(&num), "{kind}");
            fired |= out(&var).1 == 1500.0;
        }
        assert!(fired, "{kind}");
    }
}

#[test]
fn a_preset_changed_mid_run_applies_to_the_running_timer() {
    for (kind, x_then, before, after) in [
        ("TON", 1.0, 0.0, 1.0),
        ("TOF", 0.0, 1.0, 0.0),
        ("TP", 1.0, 1.0, 0.0),
    ] {
        let mut m = timed(kind, "d");
        scans(&mut m, &[("x", 1.0), ("d", 5000.0)]);
        set(&mut m, "x", x_then);
        for _ in 0..3 {
            step(&mut m);
        }
        assert_eq!(val(&m, "q"), before, "{kind}");
        assert!(val(&m, "e") >= 500.0, "{kind}: {}", val(&m, "e"));
        scans(&mut m, &[("d", 500.0)]);
        assert_eq!((val(&m, "q"), val(&m, "e")), (after, 500.0), "{kind}");
    }
}

/// A timer that is done stays done and keeps its ET when the preset grows; the next change of IN clears it.
#[test]
fn a_finished_timer_stays_done_when_its_preset_changes() {
    for (kind, x_then, done, x_next, next) in [
        ("TON", 1.0, 1.0, 0.0, (0.0, 0.0)),
        ("TOF", 0.0, 0.0, 1.0, (1.0, 0.0)),
        ("TP", 1.0, 0.0, 0.0, (0.0, 0.0)),
    ] {
        let mut m = timed(kind, "d");
        scans(&mut m, &[("x", 1.0), ("d", 1000.0)]);
        set(&mut m, "x", x_then);
        (0..5).for_each(|_| step(&mut m));
        for d in [1000.0, 5000.0, 500.0] {
            scans(&mut m, &[("d", d)]);
            assert_eq!((val(&m, "q"), val(&m, "e")), (done, 1000.0), "{kind} {d}");
        }
        scans(&mut m, &[("x", x_next)]);
        assert_eq!((val(&m, "q"), val(&m, "e")), next, "{kind}");
    }
}

#[test]
fn real_and_time_init_show_before_the_first_write() {
    let mut m = solo(
        "vars: [{name: r, address: '%QD0', type: REAL, init: -2.5}, {name: t, address: '%QD1', type: TIME, init: 3000}]
rungs: []",
        0.1,
    )
    .unwrap();
    scans(&mut m, &[]);
    assert_eq!((val(&m, "r"), val(&m, "t")), (-2.5, 3000.0));
}

#[test]
fn types_and_addresses_that_do_not_fit_are_named() {
    let y = |v: &str| {
        plc_doc(
            &format!("programs:\n  p:\n    vars:\n      - {v}\n    rungs: []\n"),
            "program: p",
        )
    };
    for ty in ["STRING", "wstring", "String"] {
        let e = parse(&y(&format!("{{name: w, type: {ty}}}"))).unwrap_err();
        assert!(
            e.contains("type STRING is not supported: the simulation holds numbers only"),
            "{e}"
        );
    }
    let e = parse(&y("{name: w, type: DINT}")).unwrap_err();
    assert!(
        e.contains("type DINT is not supported (BOOL, INT, REAL or TIME)"),
        "{e}"
    );
    for (a, ty) in [
        ("%IW0", "REAL"),
        ("%ID0", "INT"),
        ("%MD0", "BOOL"),
        ("%MX0.0", "TIME"),
    ] {
        let e = err(&mutated(
            "{name: seal, type: BOOL}",
            &format!("{{name: seal, address: '{a}', type: {ty}}}"),
        ));
        assert!(
            e.contains(&format!("`{a}` does not fit type"))
                && e.contains("(X is BOOL, W is INT, D is REAL or TIME)"),
            "{a} {ty}: {e}"
        );
    }
    let e = err(&mutated(
        "{name: seal, type: BOOL}",
        "{name: seal, address: '%MD1024', type: REAL}",
    ));
    assert!(e.contains("%ID, %QD") && e.contains("%MD1024"), "{e}");
}

#[test]
fn a_preset_must_name_a_time_variable() {
    let with = |pt: &str| {
        mutated(
            "{coil: motor}",
            &format!("{{timer: TON, instance: t1, preset_ms: {pt}}} ;; {{coil: motor}}"),
        )
    };
    let e = err(&with("seal"));
    assert!(
        e.contains("rung 1: preset `seal` must be a TIME variable"),
        "{e}"
    );
    for pt in ["ghost", "t1.ET"] {
        let e = err(&with(pt));
        assert!(
            e.contains(&format!("`{pt}` is not a variable of this program")),
            "{e}"
        );
    }
}
