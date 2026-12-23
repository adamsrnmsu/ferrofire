//! Water blocks (studio plan 5a): fluid port kind, tank, reservoir, valve.
use ferrofire::model::diagram::{block_ports, parse};
use ferrofire::model::{Model, Value};

/// A diagram at `dt` with the given block and wire flow-list bodies.
fn load_at(dt: f64, blocks: &[&str], wires: &[&str]) -> Result<Model, String> {
    let y = format!(
        "version: 2\ndt: {dt}\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    );
    Model::load(&y)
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
fn input(id: &str, default: f64) -> String {
    format!("{{id: {id}, type: input, params: {{tag: {id}, kind: analog, default: {default}}}}}")
}

const T1: &str = "{id: t1, type: tank, params: {area: 100, depth: 10, init: 4}}";
const T2: &str = "{id: t2, type: tank, params: {area: 50, depth: 10, init: 1}}";
const V12: &str = "{id: v, type: valve, params: {cv: 2, init: 1}}";
const WIRE12: [&str; 3] = [
    "{from: v.a, to: t1.w}",
    "{from: v.b, to: t2.w}",
    "{from: cmd.out, to: v.cmd}",
];

fn two_tanks(t1: &str, t2: &str, cmd: f64) -> Model {
    load(&[t1, t2, V12, &input("cmd", cmd)], &WIRE12)
}

#[test]
fn two_tanks_conserve_volume() {
    let mut m = two_tanks(T1, T2, 1.0);
    run(&mut m, 10_000);
    let (l1, l2) = (peek(&m, "t1.level"), peek(&m, "t2.level"));
    assert!((100.0 * l1 + 50.0 * l2 - 450.0).abs() / 450.0 < 1e-9);
    assert!(
        (l1 - 3.0).abs() < 1e-3 && (l2 - 3.0).abs() < 1e-3,
        "{l1} {l2}"
    );
}

#[test]
fn equal_pools_never_move() {
    let a = "{id: t1, type: tank, params: {area: 100, depth: 10, init: 2.0}}";
    let b = "{id: t2, type: tank, params: {area: 50, depth: 10, init: 2.0}}";
    let mut m = two_tanks(a, b, 1.0);
    run(&mut m, 1000);
    assert!((peek(&m, "t1.level") - 2.0).abs() < 1e-12);
    assert!((peek(&m, "t2.level") - 2.0).abs() < 1e-12);
}

#[test]
fn valve_strokes_at_its_rate() {
    let v = "{id: v, type: valve, params: {cv: 2, stroke_s: 10}}";
    let mut m = load(&[T1, T2, v, &input("cmd", 1.0)], &WIRE12);
    run(&mut m, 50);
    assert!((peek(&m, "v.position") - 0.5).abs() < 1e-9);
    run(&mut m, 50);
    assert!((peek(&m, "v.position") - 1.0).abs() < 1e-9);
}

#[test]
fn unpowered_valve_holds() {
    let v = "{id: v, type: valve, params: {cv: 2, stroke_s: 10}}";
    let mut m = load(
        &[T1, T2, v, &input("cmd", 1.0), &input("pw", 1.0)],
        &[
            WIRE12[0],
            WIRE12[1],
            WIRE12[2],
            "{from: pw.out, to: v.powered}",
        ],
    );
    run(&mut m, 30);
    let held = peek(&m, "v.position");
    assert!((held - 0.3).abs() < 1e-9);
    m.apply_writes(&[("pw".into(), Value::Analog(0.0))]);
    run(&mut m, 100);
    assert_eq!(peek(&m, "v.position"), held);
    m.apply_writes(&[("pw".into(), Value::Analog(1.0))]);
    run(&mut m, 10);
    assert!(peek(&m, "v.position") > held);
}

#[test]
fn reservoir_head_from_input() {
    let t = "{id: t, type: tank, params: {area: 5, depth: 10, init: 5, elev: 1}}";
    let r = "{id: r, type: reservoir}";
    let v = "{id: v, type: valve, params: {cv: 2, init: 1}}";
    let mut m = load(
        &[t, r, v, &input("cmd", 1.0), &input("hd", 3.0)],
        &[
            "{from: v.a, to: t.w}",
            "{from: v.b, to: r.w}",
            "{from: cmd.out, to: v.cmd}",
            "{from: hd.out, to: r.head}",
        ],
    );
    assert_eq!(peek(&m, "t.head"), 6.0);
    run(&mut m, 3000);
    assert!((peek(&m, "t.head") - 3.0).abs() < 1e-6);
    m.apply_writes(&[("hd".into(), Value::Analog(4.0))]);
    run(&mut m, 3000);
    assert!((peek(&m, "t.head") - 4.0).abs() < 1e-6);
    assert_eq!(peek(&m, "r.head"), 4.0);
}

#[test]
fn reservoir_head_from_param() {
    let r = "{id: r, type: reservoir, params: {head: 2.5}}";
    let m = load(&[r], &[]);
    assert_eq!(peek(&m, "r.head"), 2.5);
}

#[test]
fn empty_tank_stops_outflow() {
    let t = "{id: t, type: tank, params: {area: 10, depth: 20, init: 0.5, elev: 10}}";
    let r = "{id: r, type: reservoir, params: {head: 0}}";
    let v = "{id: v, type: valve, params: {cv: 1, init: 1}}";
    let mut m = load(
        &[t, r, v, &input("cmd", 1.0)],
        &[
            "{from: v.a, to: t.w}",
            "{from: v.b, to: r.w}",
            "{from: cmd.out, to: v.cmd}",
        ],
    );
    let mut empty_at = None;
    for i in 0..5000 {
        m.step(0.1);
        let l = peek(&m, "t.level");
        assert!(l >= 0.0, "step {i}: {l}");
        if l == 0.0 && empty_at.is_none() {
            empty_at = Some(i);
        }
    }
    assert!(empty_at.is_some(), "never emptied");
    assert_eq!(peek(&m, "v.flow"), 0.0);
    run(&mut m, 100);
    assert_eq!(peek(&m, "v.flow"), 0.0);
    assert_eq!(peek(&m, "t.level"), 0.0);
}

#[test]
fn full_flag_and_inflow() {
    let t = "{id: t, type: tank, params: {area: 10, depth: 2, init: 1}}";
    let mut m = load(&[t, &input("q", 1.0)], &["{from: q.out, to: t.inflow}"]);
    assert_eq!(peek(&m, "t.full"), 0.0);
    run(&mut m, 100); // 1 m3/s over 10 s into 10 m2
    assert!((peek(&m, "t.level") - 2.0).abs() < 1e-9);
    assert_eq!(peek(&m, "t.full"), 1.0);
    run(&mut m, 100); // the depth clamp holds
    assert_eq!(peek(&m, "t.level"), 2.0);
}

#[test]
fn valve_flow_is_signed_and_linear_near_zero() {
    let t = |id: &str, init: f64| {
        format!("{{id: {id}, type: tank, params: {{area: 100, depth: 10, init: {init}}}}}")
    };
    let flow = |l1: f64, l2: f64| peek(&two_tanks(&t("t1", l1), &t("t2", l2), 1.0), "v.flow");
    assert!((flow(3.0, 1.0) - 2.0 * 2.0_f64.sqrt()).abs() < 1e-12);
    assert!((flow(1.0, 3.0) + 2.0 * 2.0_f64.sqrt()).abs() < 1e-12);
    assert!((flow(1.004, 1.0) - 2.0 * 0.004 / 0.1).abs() < 1e-9);
}

#[test]
fn fluid_ports_serialise() {
    let d = parse("version: 2\ndt: 0.1\nblocks: [{id: t, type: tank, params: {area: 1, depth: 1, init: 0}}]\n")
        .unwrap();
    let ports: Vec<_> = block_ports(&d, &d.blocks[0])
        .unwrap()
        .into_iter()
        .map(|p| p.1)
        .collect();
    let j = serde_json::to_string(&ports).unwrap();
    assert!(j.contains("\"kind\":\"Fluid\""), "{j}");
}

#[test]
fn stability_guard_names_tank_and_substeps() {
    let t = "{id: t, type: tank, params: {area: 1, depth: 10, init: 1}}";
    let r = "{id: r, type: reservoir, params: {head: 0}}";
    let v = "{id: v, type: valve, params: {cv: 100}}";
    let blocks = [t, r, v, &input("cmd", 1.0)];
    let wires = [
        "{from: v.a, to: t.w}",
        "{from: v.b, to: r.w}",
        "{from: cmd.out, to: v.cmd}",
    ];
    let e = load_at(0.1, &blocks, &wires).err().unwrap();
    assert!(
        e.contains("tank t needs substeps >= 101 at dt 0.1 (has 1)"),
        "{e}"
    );
    let y = format!(
        "version: 2\ndt: 0.1\nsubsteps: 101\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    );
    Model::load(&y).unwrap();
    let y = y.replace("substeps: 101", "substeps: 100");
    assert!(Model::load(&y)
        .err()
        .unwrap()
        .contains("substeps >= 101 at dt 0.1 (has 100)"));
}

/// Two reservoirs at heads `up` and `dn`, plus the given links wired a -> up, b -> dn.
fn pools(up: f64, dn: f64, links: &[(&str, &str)], extra: &[String], wires: &[&str]) -> Model {
    let mut blocks: Vec<String> = vec![
        format!("{{id: up, type: reservoir, params: {{head: {up}}}}}"),
        format!("{{id: dn, type: reservoir, params: {{head: {dn}}}}}"),
    ];
    let mut w: Vec<String> = wires.iter().map(|s| s.to_string()).collect();
    for (id, def) in links {
        blocks.push(format!("{{id: {id}, {def}}}"));
        w.push(format!("{{from: {id}.a, to: up.w}}"));
        w.push(format!("{{from: {id}.b, to: dn.w}}"));
    }
    blocks.extend(extra.iter().cloned());
    let (b, w): (Vec<&str>, Vec<&str>) = (
        blocks.iter().map(|s| s.as_str()).collect(),
        w.iter().map(|s| s.as_str()).collect(),
    );
    load(&b, &w)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1e-300)
}

const SPILL: &str = "type: spillway_gate, params: {width: 10, max_open: 2, crest: 5, cd: 0.6}";

#[test]
fn spillway_flow_matches_orifice() {
    let mut m = pools(
        15.0,
        0.0,
        &[("s", SPILL)],
        &[input("cmd", 0.5)],
        &["{from: cmd.out, to: s.cmd}"],
    );
    run(&mut m, 2000);
    assert!(close(peek(&m, "s.opening"), 1.0));
    let want = 0.6 * 10.0 * 1.0 * (2.0_f64 * 9.81).sqrt() * 9.5_f64.sqrt();
    assert!(close(peek(&m, "s.flow"), want), "{}", peek(&m, "s.flow"));
}

const WEIR: &str = "type: weir, params: {length: 10, crest: 16, cw: 1.7}";

#[test]
fn weir_overflows_above_crest_only() {
    let m = pools(16.5, 0.0, &[("w", WEIR)], &[], &[]);
    let want = 1.7 * 10.0 * 0.5 * 0.5_f64.sqrt();
    assert!(close(peek(&m, "w.flow"), want), "{}", peek(&m, "w.flow"));
    assert_eq!(peek(&m, "w.overtopping"), 1.0);
    let m = pools(15.9, 0.0, &[("w", WEIR)], &[], &[]);
    assert_eq!(peek(&m, "w.flow"), 0.0);
    assert_eq!(peek(&m, "w.overtopping"), 0.0);
}

const TURB: &str = "type: turbine, params: {q_max: 200, h_rated: 10, eta: 0.9}";
const TURB_WIRE: &str = "{from: gate.out, to: u.gate}";

#[test]
fn turbine_power_is_rho_g_q_h_eta() {
    let m = pools(
        15.0,
        5.0,
        &[("u", TURB)],
        &[input("gate", 0.5)],
        &[TURB_WIRE],
    );
    assert!(close(peek(&m, "u.flow"), 100.0), "{}", peek(&m, "u.flow"));
    let p = 1000.0 * 9.81 * 100.0 * 10.0 * 0.9 / 1e6;
    assert!(close(peek(&m, "u.p_mw"), p), "{}", peek(&m, "u.p_mw"));
    assert!(close(peek(&m, "u.head"), 10.0));
}

#[test]
fn one_way_links_never_reverse() {
    let weir = "type: weir, params: {length: 10, crest: 8}";
    let spill = "type: spillway_gate, params: {width: 10, max_open: 2, crest: 8, init: 1}";
    let m = pools(
        5.0,
        15.0,
        &[("u", TURB), ("s", spill), ("w", weir)],
        &[input("gate", 1.0), input("cmd", 1.0)],
        &[TURB_WIRE, "{from: cmd.out, to: s.cmd}"],
    );
    for k in ["u.flow", "u.p_mw", "s.flow", "w.flow"] {
        assert_eq!(peek(&m, k), 0.0, "{k}");
    }
}

#[test]
fn one_way_links_stay_shut_uphill_below_the_crest() {
    // crest 3 is under the upstream head 5, so only the tailwater (15) stops the flow
    let weir = "type: weir, params: {length: 10, crest: 3}";
    let spill = "type: spillway_gate, params: {width: 10, max_open: 2, crest: 3, init: 1}";
    let up = |a, b| {
        pools(
            a,
            b,
            &[("s", spill), ("w", weir)],
            &[input("cmd", 1.0)],
            &["{from: cmd.out, to: s.cmd}"],
        )
    };
    let m = up(5.0, 15.0);
    for k in ["s.flow", "w.flow"] {
        assert_eq!(peek(&m, k), 0.0, "{k}");
    }
    let m = up(15.0, 5.0);
    for k in ["s.flow", "w.flow"] {
        assert!(peek(&m, k) > 0.0, "{k}");
    }
}

#[test]
fn weir_and_turbine_pass_nothing_from_a_dry_tank() {
    let dry = "{id: t, type: tank, params: {area: 100, depth: 10, init: 0, elev: 5}}";
    let dn = "{id: dn, type: reservoir, params: {head: 1}}";
    let w = "{id: w, type: weir, params: {length: 10, crest: 2}}";
    let u = format!("{{id: u, {TURB}}}");
    let m = load(
        &[dry, dn, w, &u, &input("gate", 1.0)],
        &[
            "{from: w.a, to: t.w}",
            "{from: w.b, to: dn.w}",
            "{from: u.a, to: t.w}",
            "{from: u.b, to: dn.w}",
            "{from: gate.out, to: u.gate}",
        ],
    );
    for k in ["w.flow", "u.flow"] {
        assert_eq!(peek(&m, k), 0.0, "{k}");
    }
}

#[test]
fn commands_are_clamped() {
    let spill = "type: spillway_gate, params: {width: 10, max_open: 2, crest: 5, init: 1}";
    let valve = "type: valve, params: {cv: 1}";
    let mut m = pools(
        15.0,
        0.0,
        &[("s", spill), ("v", valve)],
        &[input("hi", 2.0), input("lo", -1.0)],
        &["{from: lo.out, to: s.cmd}", "{from: hi.out, to: v.cmd}"],
    );
    run(&mut m, 3000);
    assert_eq!(peek(&m, "v.position"), 1.0);
    assert_eq!(peek(&m, "s.opening"), 0.0);
}

const MITER: &str = "type: miter_gate, params: {cv_open: 500}";

#[test]
fn miter_gate_interlock() {
    let ch = "{id: ch, type: tank, params: {area: 6000, depth: 20, init: 5}}";
    let up = "{id: up, type: reservoir, params: {head: 15}}";
    let m_ = format!("{{id: m, {MITER}}}");
    let mut m = load(
        &[ch, up, &m_, &input("cmd", 1.0), &input("q", 0.0)],
        &[
            "{from: m.a, to: up.w}",
            "{from: m.b, to: ch.w}",
            "{from: cmd.out, to: m.cmd}",
            "{from: q.out, to: ch.inflow}",
        ],
    );
    run(&mut m, 2000);
    assert_eq!(peek(&m, "m.position"), 0.0);
    assert_eq!(peek(&m, "m.blocked"), 1.0);
    m.apply_writes(&[("q".into(), Value::Analog(100.0))]);
    while peek(&m, "ch.level") < 14.9 {
        run(&mut m, 1);
    }
    m.apply_writes(&[("q".into(), Value::Analog(0.0))]);
    run(&mut m, 3000);
    assert_eq!(peek(&m, "m.position"), 1.0);
    assert_eq!(peek(&m, "m.blocked"), 0.0);
    assert_eq!(peek(&m, "m.open"), 1.0);
}

#[test]
fn interlock_only_holds_a_closed_gate() {
    let ch = "{id: ch, type: tank, params: {area: 6000, depth: 20, init: 15}}";
    let r = "{id: r, type: reservoir}";
    let g = "{id: m, type: miter_gate, params: {cv_open: 50}}";
    let mut m = load(
        &[ch, r, g, &input("cmd", 1.0), &input("hd", 15.0)],
        &[
            "{from: m.a, to: r.w}",
            "{from: m.b, to: ch.w}",
            "{from: cmd.out, to: m.cmd}",
            "{from: hd.out, to: r.head}",
        ],
    );
    run(&mut m, 450);
    assert!((peek(&m, "m.position") - 0.5).abs() < 1e-9);
    m.apply_writes(&[("cmd".into(), Value::Analog(0.0))]);
    run(&mut m, 100);
    let mid = peek(&m, "m.position");
    assert!(mid > 0.3 && mid < 0.5, "{mid}");
    m.apply_writes(&[("hd".into(), Value::Analog(14.0))]);
    m.apply_writes(&[("cmd".into(), Value::Analog(1.0))]);
    run(&mut m, 10);
    assert!(peek(&m, "m.position") > mid);
    run(&mut m, 1000);
    assert_eq!(peek(&m, "m.position"), 1.0);
}

#[test]
fn open_gate_settles_without_overshoot() {
    let t = |id: &str, l: f64| {
        format!("{{id: {id}, type: tank, params: {{area: 100, depth: 10, init: {l}}}}}")
    };
    let g = "{id: m, type: miter_gate, params: {cv_open: 5, init: 1}}";
    let mut m = load(
        &[&t("hi", 5.2), &t("lo", 5.0), g, &input("cmd", 1.0)],
        &[
            "{from: m.a, to: hi.w}",
            "{from: m.b, to: lo.w}",
            "{from: cmd.out, to: m.cmd}",
        ],
    );
    let mut low = f64::MAX;
    for _ in 0..3000 {
        m.step(0.1);
        low = low.min(peek(&m, "hi.level"));
    }
    assert!(low >= 5.1 - 1e-3, "{low}");
    let (a, b) = (peek(&m, "hi.level"), peek(&m, "lo.level"));
    assert!((a - 5.1).abs() < 1e-3 && (b - 5.1).abs() < 1e-3, "{a} {b}");
}

#[test]
fn unpowered_gates_hold() {
    let spill = "type: spillway_gate, params: {width: 10, max_open: 2, crest: 5}";
    let gate = "type: miter_gate, params: {cv_open: 5}";
    let mut m = pools(
        10.0,
        10.0,
        &[("s", spill), ("g", gate)],
        &[input("cmd", 1.0), input("pw", 1.0)],
        &[
            "{from: cmd.out, to: s.cmd}",
            "{from: cmd.out, to: g.cmd}",
            "{from: pw.out, to: s.powered}",
            "{from: pw.out, to: g.powered}",
        ],
    );
    run(&mut m, 30);
    let held = (peek(&m, "s.opening"), peek(&m, "g.position"));
    assert!(held.0 > 0.0 && held.1 > 0.0, "{held:?}");
    m.apply_writes(&[("pw".into(), Value::Analog(0.0))]);
    run(&mut m, 100);
    assert_eq!((peek(&m, "s.opening"), peek(&m, "g.position")), held);
}

/// The stability error of a tank (area 1, depth 10, elev 2) beside `link`, a reservoir at its other end.
fn guard(link: &str) -> String {
    let t = "{id: t, type: tank, params: {area: 1, depth: 10, init: 1, elev: 2}}";
    let r = "{id: r, type: reservoir, params: {head: 0}}";
    let l = format!("{{id: l, {link}}}");
    let port = match link {
        l if l.contains("turbine") => "gate",
        l if l.contains("weir") => "",
        _ => "cmd",
    };
    let mut wires = vec!["{from: l.a, to: t.w}", "{from: l.b, to: r.w}"];
    let c = format!("{{from: c.out, to: l.{port}}}");
    if !port.is_empty() {
        wires.push(&c);
    }
    let e = load_at(0.1, &[t, r, &l, &input("c", 1.0)], &wires);
    e.err().unwrap_or_default()
}

#[test]
fn each_link_bounds_its_tank_step() {
    // n = floor(dt * k / area) + 1, k the link's slope
    for (link, n) in [
        ("type: miter_gate, params: {cv_open: 100}", 101),
        ("type: turbine, params: {q_max: 150, h_rated: 100}", 16),
        (
            "type: spillway_gate, params: {width: 10, max_open: 2, crest: 0}",
            55,
        ),
        ("type: weir, params: {length: 20, crest: 5}", 13),
        ("type: weir, params: {length: 2000, crest: 50}", 65),
    ] {
        let e = guard(link);
        assert!(
            e.contains(&format!("tank t needs substeps >= {n} at dt 0.1")),
            "{link}: {e}"
        );
    }
}

/// Substeps the guard asks for with a tank of area 1 at dt 0.1: the link's slope bound is below `10 * n`.
fn bound_of(link: &str) -> f64 {
    let e = guard(link);
    let n = e
        .split("substeps >= ")
        .nth(1)
        .and_then(|s| s.split(' ').next());
    n.map_or(10.0, |n| 10.0 * n.parse::<f64>().expect("a count"))
}

/// The steepest `d flow / d head` of the gate, at every opening, over heads up to 4 `max_open`.
fn steepest(cd: f64, width: f64, max: f64) -> f64 {
    let mut steep = 0.0_f64;
    for part in [0.1, 0.5, 1.0] {
        let gate = format!(
            "{{id: s, type: spillway_gate, params: {{width: {width}, max_open: {max}, crest: 0, cd: {cd}, init: {}}}}}",
            part * max
        );
        let mut m = load(
            &[
                "{id: up, type: reservoir}",
                "{id: dn, type: reservoir, params: {head: -1}}",
                &gate,
                &input("h", 0.0),
                &input("c", part),
            ],
            &[
                "{from: s.a, to: up.w}",
                "{from: s.b, to: dn.w}",
                "{from: h.out, to: up.head}",
                "{from: c.out, to: s.cmd}",
            ],
        );
        let dh = (4.0 * max).max(0.04) / 800.0;
        let mut last = 0.0;
        for i in 1..=800 {
            m.apply_writes(&[("h".into(), Value::Analog(f64::from(i) * dh))]);
            run(&mut m, 1);
            let q = peek(&m, "s.flow");
            assert!(q >= last - 1e-9 * q, "falls: cd {cd} max {max} h {i}*{dh}");
            steep = steep.max((q - last) / dh);
            last = q;
        }
    }
    steep
}

#[test]
fn spillway_slope_bound_covers_the_free_flow_weir() {
    for cd in [0.05, 0.3, 0.61, 1.0, 3.0] {
        for width in [1.0, 1000.0] {
            for max in [0.001, 0.012, 0.1, 1.0, 10.0] {
                let gate = format!(
                    "type: spillway_gate, params: {{width: {width}, max_open: {max}, crest: 0, cd: {cd}}}"
                );
                let (steep, bound) = (steepest(cd, width, max), bound_of(&gate));
                assert!(
                    steep <= bound,
                    "cd {cd} w {width} max {max}: {steep} > {bound}"
                );
            }
        }
    }
}

#[test]
fn a_small_or_weak_gate_is_bounded_by_its_weir() {
    // the orifice term alone would ask for 325 and 23
    for (link, n) in [
        (
            "type: spillway_gate, params: {width: 10000, max_open: 0.001, crest: 0}",
            324,
        ),
        (
            "type: spillway_gate, params: {width: 10000, max_open: 0.012, crest: 0}",
            344,
        ),
        (
            "type: spillway_gate, params: {width: 100, max_open: 1, crest: 0, cd: 0.05}",
            25,
        ),
    ] {
        let e = guard(link);
        assert!(
            e.contains(&format!("tank t needs substeps >= {n} at dt 0.1")),
            "{link}: {e}"
        );
    }
}

const VESSEL: &str = "{id: v, type: vessel, params: {n: 2, at: [100, 200], length: 300, speed: 5}}";

/// A vessel with the two barrier commands and an optional `go` input wired.
fn vessel(o1: f64, o2: f64, go: Option<f64>) -> Model {
    let mut blocks = vec![VESSEL.to_string(), input("o1", o1), input("o2", o2)];
    let mut wires = vec![
        "{from: o1.out, to: v.open1}".to_string(),
        "{from: o2.out, to: v.open2}".to_string(),
    ];
    if let Some(go) = go {
        blocks.push(input("go", go));
        wires.push("{from: go.out, to: v.go}".into());
    }
    let b: Vec<&str> = blocks.iter().map(String::as_str).collect();
    let w: Vec<&str> = wires.iter().map(String::as_str).collect();
    load(&b, &w)
}

fn write(m: &mut Model, tag: &str, x: f64) {
    m.apply_writes(&[(tag.into(), Value::Analog(x))]);
}

#[test]
fn vessel_waits_at_a_closed_barrier() {
    let mut m = vessel(0.0, 0.0, None);
    run(&mut m, 600);
    let x = peek(&m, "v.x");
    assert!(x > 95.0 && x <= 100.0, "{x}");
    write(&mut m, "o1", 1.0);
    run(&mut m, 300);
    let x = peek(&m, "v.x");
    assert!(x > 100.0 && x <= 200.0, "{x}");
}

#[test]
fn vessel_go_false_stops_it() {
    let mut m = vessel(1.0, 1.0, Some(0.0));
    run(&mut m, 100);
    assert_eq!(peek(&m, "v.x"), 0.0);
    write(&mut m, "go", 1.0);
    run(&mut m, 100);
    assert!((peek(&m, "v.x") - 250.0 / 5.0).abs() < 1e-9);
}

#[test]
fn vessel_bounces_at_the_ends() {
    let mut m = vessel(1.0, 1.0, None);
    run(&mut m, 700);
    assert_eq!(peek(&m, "v.dir"), -1.0);
}

#[test]
fn vessel_starts_where_asked() {
    let b = "{id: v, type: vessel, params: {n: 1, at: [100], length: 300, speed: 5, x0: 250, dir0: -1}}";
    let mut m = load(&[b, &input("o", 1.0)], &["{from: o.out, to: v.open1}"]);
    assert_eq!((peek(&m, "v.x"), peek(&m, "v.dir")), (250.0, -1.0));
    run(&mut m, 100);
    assert!((peek(&m, "v.x") - 200.0).abs() < 1e-9);
}

// ---- data/models/lock-and-dam.yaml --------------------------------------------------------------------------------------

#[test]
fn output_block_republishes_a_state_of_its_name() {
    let t = "{id: t, type: tank, params: {area: 1, depth: 10, init: 4}}";
    let o = "{id: o, type: output, params: {tag: t.level}}";
    let m = load(&[t, o], &["{from: t.level, to: o.in}"]);
    let level = m.snapshot().into_iter().find(|t| t.0 == "t.level");
    assert_eq!(level.map(|t| t.1), Some(Value::Analog(4.0)));
}

fn lad() -> Model {
    let y = std::fs::read_to_string("data/models/lock-and-dam.yaml").expect("the example model");
    Model::load(&y).unwrap()
}

fn flag(m: &Model, name: &str) -> bool {
    peek(m, name) == 1.0
}

#[test]
fn upbound_lockage() {
    let mut m = lad();
    write(&mut m, "lower_gate.cmd", 1.0);
    let (mut stage, mut far) = (0, 0.0_f64);
    for _ in 0..36_000 {
        m.step(0.1);
        far = far.max(peek(&m, "vessel.x"));
        assert!(!flag(&m, "upper_gate.blocked"));
        match stage {
            0 if peek(&m, "vessel.x") > 120.0 => {
                write(&mut m, "lower_gate.cmd", 0.0);
                stage = 1;
            }
            1 if flag(&m, "lower_gate.closed") => {
                write(&mut m, "fill_valve.cmd", 1.0);
                stage = 2;
            }
            2 if (peek(&m, "chamber.head") - peek(&m, "upper_pool.head")).abs()
                < 0.01 * peek(&m, "upper_pool.head") =>
            {
                write(&mut m, "upper_gate.cmd", 1.0);
                stage = 3;
            }
            _ => {}
        }
    }
    assert_eq!(stage, 3);
    assert!(far > 200.0, "{far}"); // it then bounces off 300 and waits at the closed lower gate
}

#[test]
fn interlock_on_the_real_lock() {
    let mut m = lad();
    write(&mut m, "upper_gate.cmd", 1.0);
    run(&mut m, 3000);
    assert_eq!(peek(&m, "upper_gate.position"), 0.0);
    assert!(flag(&m, "upper_gate.blocked"));
}

#[test]
fn flood_overtops_the_dam() {
    let mut m = lad();
    write(&mut m, "turbine.gate", 0.0);
    write(&mut m, "river.inflow", 600.0);
    let (mut overtopped, mut settled) = (false, false);
    for _ in 0..200_000 {
        m.step(0.1);
        assert!(!flag(&m, "upper_pool.full"));
        overtopped |= flag(&m, "dam.overtopping");
        if overtopped && (600.0 - peek(&m, "dam.flow")).abs() < 6.0 {
            settled = true;
            break;
        }
    }
    assert!(overtopped && settled);
    let l = peek(&m, "upper_pool.level");
    assert!(l > 16.0 && l < 17.99, "{l}");
}

#[test]
fn turbine_drives_the_generator() {
    let mut m = lad();
    run(&mut m, 50);
    let p = peek(&m, "turbine.p_mw");
    assert!(p > 10.0, "{p}");
    assert!(
        (peek(&m, "hydro.p") - p).abs() < 0.1,
        "{} {p}",
        peek(&m, "hydro.p")
    );
}

#[test]
fn dead_bus_freezes_gates() {
    let mut m = lad();
    write(&mut m, "fill_valve.cmd", 1.0);
    run(&mut m, 300);
    write(&mut m, "br23.closed", 0.0);
    run(&mut m, 5);
    let held = peek(&m, "fill_valve.position");
    assert!(held > 0.4 && held < 1.0, "{held}");
    for _ in 0..100 {
        m.step(0.1);
        assert_eq!(peek(&m, "fill_valve.position"), held);
    }
    write(&mut m, "br23.closed", 1.0);
    run(&mut m, 20);
    assert!(peek(&m, "fill_valve.position") > held);
}

#[test]
#[ignore = "manual: make lock-and-dam-bench"]
fn one_hour_in_real_time() {
    let mut m = lad();
    let mut t: Vec<f64> = (0..36_000)
        .map(|_| {
            let s = std::time::Instant::now();
            m.step(0.1);
            s.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    t.sort_by(f64::total_cmp);
    let (p50, p99, max) = (t[t.len() / 2], t[t.len() * 99 / 100], t[t.len() - 1]);
    println!("step ms: p50 {p50:.4} p99 {p99:.4} max {max:.4}");
    assert!(p99 < 1.0, "p99 {p99} ms");
}
