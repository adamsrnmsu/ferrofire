//! Pressurized pipe networks (bead nlv): `junction` and `pipe` blocks solved with `tank` and `reservoir`.
use ferrofire::model::{explain, Model, Value};

const EXP: f64 = 1.852;

/// Hazen-Williams `r`, SI units (EPANET's 4.727 in SI, see src/model/water.rs).
fn r(length: f64, d: f64, c: f64) -> f64 {
    10.666_829_488_930_048 * length / (c.powf(EXP) * d.powf(4.871))
}

fn yaml(dt: f64, blocks: &[String], wires: &[String]) -> String {
    format!(
        "version: 2\ndt: {dt}\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    )
}
fn load(blocks: &[String], wires: &[String]) -> Model {
    Model::load(&yaml(1.0, blocks, wires)).unwrap()
}
fn err(blocks: &[String], wires: &[String]) -> String {
    Model::load(&yaml(1.0, blocks, wires)).err().unwrap()
}
fn peek(m: &Model, name: &str) -> f64 {
    m.peek(name).unwrap_or_else(|| panic!("no symbol {name}"))
}
fn near(a: f64, b: f64, rel: f64) {
    assert!((a - b).abs() <= rel * b.abs(), "{a} != {b}");
}

fn block(id: &str, ty: &str, params: &str) -> String {
    format!("{{id: {id}, type: {ty}, params: {{{params}}}}}")
}
fn res(id: &str, head: f64) -> String {
    block(id, "reservoir", &format!("head: {head}"))
}
fn junction(id: &str, demand: f64) -> String {
    block(id, "junction", &format!("demand: {demand}"))
}
fn input(id: &str, default: f64) -> String {
    block(
        id,
        "input",
        &format!("tag: {id}, kind: analog, default: {default}"),
    )
}
fn wire(from: &str, to: &str) -> String {
    format!("{{from: {from}, to: {to}}}")
}
/// A pipe `id` from node `a` to node `b`: its block and two wires.
fn pipe(id: &str, a: &str, b: &str, l: f64, d: f64) -> (String, [String; 2]) {
    let params = format!("length: {l}, diameter: {d}, c: 120");
    let wires = [
        wire(&format!("{id}.a"), &format!("{a}.w")),
        wire(&format!("{id}.b"), &format!("{b}.w")),
    ];
    (block(id, "pipe", &params), wires)
}
type Pipe<'a> = (&'a str, &'a str, &'a str, f64, f64);
/// `nodes` and the pipes between them.
fn net(nodes: &[String], pipes: &[Pipe]) -> (Vec<String>, Vec<String>) {
    let (mut blocks, mut wires) = (nodes.to_vec(), vec![]);
    for &(id, a, b, l, d) in pipes {
        let (p, w) = pipe(id, a, b, l, d);
        blocks.push(p);
        wires.extend(w);
    }
    (blocks, wires)
}
fn model(nodes: &[String], pipes: &[Pipe]) -> Model {
    let (b, w) = net(nodes, pipes);
    load(&b, &w)
}

#[test]
fn series_pipes_match_the_closed_form() {
    let nodes = [res("up", 50.0), junction("j", 0.0), res("dn", 20.0)];
    let m = model(
        &nodes,
        &[("p1", "up", "j", 500.0, 0.3), ("p2", "j", "dn", 800.0, 0.2)],
    );
    let (r1, r2) = (r(500.0, 0.3, 120.0), r(800.0, 0.2, 120.0));
    let q = (30.0 / (r1 + r2)).powf(1.0 / EXP);
    near(peek(&m, "p1.flow"), q, 1e-8);
    near(peek(&m, "p2.flow"), q, 1e-8);
    near(peek(&m, "j.head"), 50.0 - r1 * q.powf(EXP), 1e-8);
}

#[test]
fn parallel_pipes_split_by_resistance() {
    let nodes = [res("up", 50.0), junction("j", 0.2)];
    let m = model(
        &nodes,
        &[("p1", "up", "j", 500.0, 0.3), ("p2", "up", "j", 800.0, 0.2)],
    );
    let ratio = (r(800.0, 0.2, 120.0) / r(500.0, 0.3, 120.0)).powf(1.0 / EXP);
    let (q1, q2) = (peek(&m, "p1.flow"), peek(&m, "p2.flow"));
    near(q1 / q2, ratio, 1e-8);
    near(q1 + q2, 0.2, 1e-8);
}

#[test]
fn a_pipe_between_two_fixed_heads_needs_no_junction() {
    let m = model(
        &[res("up", 50.0), res("dn", 20.0)],
        &[("p", "up", "dn", 500.0, 0.3)],
    );
    near(
        peek(&m, "p.flow"),
        (30.0 / r(500.0, 0.3, 120.0)).powf(1.0 / EXP),
        1e-8,
    );
}

const LOOPS: [Pipe; 8] = [
    ("feed", "up", "j1", 100.0, 0.5),
    ("p12", "j1", "j2", 300.0, 0.3),
    ("p25", "j2", "j5", 200.0, 0.2),
    ("p54", "j5", "j4", 300.0, 0.25),
    ("p41", "j4", "j1", 200.0, 0.3),
    ("p23", "j2", "j3", 400.0, 0.2),
    ("p36", "j3", "j6", 200.0, 0.15),
    ("p65", "j6", "j5", 400.0, 0.2),
];
const DEMANDS: [(&str, f64); 6] = [
    ("j1", 0.01),
    ("j2", 0.02),
    ("j3", 0.03),
    ("j4", 0.04),
    ("j5", 0.02),
    ("j6", 0.05),
];

#[test]
fn a_two_loop_network_balances_at_every_junction_and_round_each_loop() {
    let mut nodes = vec![res("up", 100.0)];
    nodes.extend(DEMANDS.map(|(id, d)| junction(id, d)));
    let m = model(&nodes, &LOOPS);
    let flow = |id: &str| peek(&m, &format!("{id}.flow"));
    for (j, demand) in DEMANDS {
        let net: f64 = (LOOPS.iter())
            .map(|p| flow(p.0) * f64::from(i8::from(p.2 == j) - i8::from(p.1 == j)))
            .sum();
        assert!((net - demand).abs() < 1e-8, "{j}: {net}");
    }
    let loss = |id: &str| {
        let p = LOOPS.iter().find(|p| p.0 == id).unwrap();
        r(p.3, p.4, 120.0) * flow(id) * flow(id).abs().powf(EXP - 1.0)
    };
    // every pipe is listed in the direction its loop is walked, except p25 in the second
    let one: f64 = ["p12", "p25", "p54", "p41"].map(loss).iter().sum();
    let two = ["p23", "p36", "p65"].map(loss).iter().sum::<f64>() - loss("p25");
    assert!(one.abs() < 1e-8 && two.abs() < 1e-8, "{one} {two}");
    near(peek(&m, "j1.head"), 100.0 - loss("feed"), 1e-8);
}

/// A reservoir at 20 m filling a tank (area 1) through one pipe, at `dt` 10.
fn filling() -> Model {
    let tank = block("t", "tank", "area: 1, depth: 30, init: 5");
    let (b, w) = net(&[res("up", 20.0), tank], &[("p", "up", "t", 1000.0, 0.2)]);
    Model::load(&yaml(10.0, &b, &w)).unwrap()
}

#[test]
fn a_tank_on_a_pipe_is_explicit_euler_and_settles_at_the_reservoir_head() {
    let mut m = filling();
    let rp = r(1000.0, 0.2, 120.0);
    let flow = |level: f64| ((20.0 - level) / rp).powf(1.0 / EXP);
    let mut level = 5.0;
    near(peek(&m, "p.flow"), flow(level), 1e-9);
    for _ in 0..10 {
        level += 10.0 * flow(level);
        m.step(10.0);
        near(peek(&m, "t.level"), level, 1e-9);
        // the published flow is the one of the published level
        near(peek(&m, "p.flow"), flow(level), 1e-9);
    }
    (0..500).for_each(|_| m.step(10.0));
    assert!((peek(&m, "t.level") - 20.0).abs() < 0.01);
}

#[test]
fn an_empty_tank_gives_no_water_until_it_is_refilled() {
    let tank = block("t", "tank", "area: 10, depth: 5, init: 0, elev: 30");
    let nodes = [
        tank,
        block("j", "junction", "demand: 0.05, elev: 5"),
        input("fill", 0.0),
    ];
    let (b, mut w) = net(&nodes, &[("p", "t", "j", 100.0, 0.3)]);
    w.push(wire("fill.out", "t.inflow"));
    let mut m = load(&b, &w);
    assert_eq!(peek(&m, "p.flow"), 0.0);
    assert_eq!(peek(&m, "j.head"), 5.0);
    assert_eq!(peek(&m, "j.pressure"), 0.0);
    m.apply_writes(&[("fill".into(), Value::Analog(2.0))]);
    m.step(1.0);
    near(peek(&m, "p.flow"), 0.05, 1e-6);
    let head = peek(&m, "t.head") - r(100.0, 0.3, 120.0) * 0.05f64.powf(EXP);
    near(peek(&m, "j.head"), head, 1e-6);
    near(peek(&m, "j.pressure"), head - 5.0, 1e-6);
}

#[test]
fn an_empty_tank_beside_a_reservoir_leaves_the_demand_to_the_reservoir() {
    let tank = block("t", "tank", "area: 10, depth: 5, init: 0, elev: 40");
    let m = model(
        &[tank, res("up", 30.0), junction("j", 0.05)],
        &[("p1", "t", "j", 100.0, 0.3), ("p2", "up", "j", 100.0, 0.3)],
    );
    // the junction stands below the tank's head, so only the closed outlet keeps the tank dry
    assert_eq!(peek(&m, "p1.flow"), 0.0);
    near(peek(&m, "p2.flow"), 0.05, 1e-8);
}

/// A reservoir feeds a tank through a thin pipe; the demand behind the tank is far larger.
#[test]
fn a_tank_run_dry_never_delivers_more_than_it_took_in() {
    for dt in [1.0, 0.1] {
        let tank = block("t", "tank", "area: 10, depth: 5, init: 0");
        let nodes = [res("up", 30.0), tank, junction("j", 0.1)];
        let (b, w) = net(
            &nodes,
            &[("in", "up", "t", 5000.0, 0.1), ("out", "t", "j", 10.0, 0.5)],
        );
        let mut m = Model::load(&yaml(dt, &b, &w)).unwrap();
        let (mut took, mut gave) = (0.0, 0.0);
        for _ in 0..(200.0 / dt) as usize {
            took += dt * peek(&m, "in.flow");
            gave += dt * peek(&m, "out.flow");
            m.step(dt);
        }
        assert!(gave > 0.0 && gave <= took, "{dt}: {gave} {took}");
        near(10.0 * peek(&m, "t.level"), took - gave, 1e-9);
    }
}

#[test]
fn a_tank_gives_only_a_step_it_holds_in_full() {
    // 10 m3 in the tank, 8 m3 in each step of 2 s
    let tank = block("t", "tank", "area: 10, depth: 5, init: 1");
    let (b, w) = net(&[tank, junction("j", 4.0)], &[("p", "t", "j", 1.0, 2.0)]);
    let mut m = Model::load(&yaml(2.0, &b, &w)).unwrap();
    near(peek(&m, "p.flow"), 4.0, 1e-9);
    m.step(2.0);
    near(peek(&m, "t.level"), 0.2, 1e-9);
    assert_eq!(peek(&m, "p.flow"), 0.0);
    assert_eq!(peek(&m, "j.pressure"), 0.0);
}

#[test]
fn an_adopted_model_solves_its_own_network() {
    let at = |demand| {
        model(
            &[res("up", 50.0), junction("j", demand)],
            &[("p", "up", "j", 500.0, 0.3)],
        )
    };
    let (mut old, mut new) = (at(0.05), at(0.1));
    new.adopt(&mut old).unwrap();
    near(peek(&new, "p.flow"), 0.1, 1e-9);
}

#[test]
fn a_written_demand_changes_the_heads_and_a_wired_one_replaces_the_param() {
    let nodes = [res("up", 50.0), junction("j", 9.0), input("d", 0.05)];
    let (b, mut w) = net(&nodes, &[("p", "up", "j", 500.0, 0.3)]);
    w.push(wire("d.out", "j.demand"));
    let mut m = load(&b, &w);
    let head = |q: f64| 50.0 - r(500.0, 0.3, 120.0) * q.powf(EXP);
    near(peek(&m, "j.head"), head(0.05), 1e-9);
    m.apply_writes(&[("d".into(), Value::Analog(0.1))]);
    near(peek(&m, "p.flow"), 0.1, 1e-9);
    near(peek(&m, "j.head"), head(0.1), 1e-9);
    // a demand with no finite solution keeps the last values
    for bad in [f64::INFINITY, f64::NAN] {
        m.apply_writes(&[("d".into(), Value::Analog(bad))]);
        m.step(1.0);
        near(peek(&m, "p.flow"), 0.1, 1e-9);
        near(peek(&m, "j.head"), head(0.1), 1e-9);
    }
    // a negative demand is an inflow
    m.apply_writes(&[("d".into(), Value::Analog(-0.05))]);
    m.step(1.0);
    near(peek(&m, "p.flow"), -0.05, 1e-9);
}

#[test]
fn heads_and_flows_are_published_and_explained() {
    let nodes = [
        res("up", 50.0),
        junction("j", 0.05),
        block("h", "output", "tag: j.head"),
        block("f", "output", "tag: flow_p"),
    ];
    let (b, mut w) = net(&nodes, &[("p", "up", "j", 500.0, 0.3)]);
    w.push(wire("j.head", "h.in"));
    w.push(wire("p.flow", "f.in"));
    let m = load(&b, &w);
    assert_eq!(m.get("j.head"), Some(Value::Analog(peek(&m, "j.head"))));
    assert_eq!(m.get("flow_p"), Some(Value::Analog(peek(&m, "p.flow"))));
    for tag in ["j.head", "p.flow"] {
        let text = explain(&yaml(1.0, &b, &w), None, tag).unwrap();
        assert!(text.contains("republishes"), "{text}");
    }
}

#[test]
fn a_seeded_state_reads_the_solved_head() {
    let nodes = [
        res("up", 50.0),
        junction("j", 0.05),
        block("dw", "constant", "value: 0"),
        block("g", "governor", "rating_mw: 1, p_min: 0, p_max: 1000"),
    ];
    let (b, mut w) = net(&nodes, &[("p", "up", "j", 500.0, 0.3)]);
    w.push(wire("dw.out", "g.dw"));
    w.push(wire("j.head", "g.p_set"));
    let m = load(&b, &w);
    assert!(peek(&m, "j.head") > 40.0);
    near(peek(&m, "g.pm"), peek(&m, "j.head"), 1e-9);
}

#[test]
fn many_dead_ends_converge_under_a_high_head() {
    let mut nodes = vec![res("up", 1000.0), junction("hub", 0.0)];
    let ids = ["d1", "d2", "d3", "d4", "d5", "d6", "d7"];
    nodes.extend(ids.map(|i| junction(i, 0.0)));
    let names = ids.map(|i| format!("p{i}"));
    let mut pipes: Vec<Pipe> = vec![("feed", "up", "hub", 10.0, 0.5)];
    pipes.extend(
        ids.iter()
            .zip(&names)
            .map(|(i, p)| (p.as_str(), "hub", *i, 10.0, 0.5)),
    );
    let m = model(&nodes, &pipes);
    for i in ids {
        near(peek(&m, &format!("{i}.head")), 1000.0, 1e-9);
        assert!(peek(&m, &format!("p{i}.flow")).abs() < 1e-6);
    }
}

#[test]
fn a_long_thin_pipe_beside_short_wide_ones_converges() {
    let nodes = [
        res("up", 100.0),
        junction("j0", 0.0),
        junction("j1", 0.0),
        junction("j2", 1e-4),
    ];
    let m = model(
        &nodes,
        &[
            ("thin", "up", "j0", 1e5, 0.01),
            ("w1", "j0", "j1", 1.0, 1.0),
            ("w2", "j1", "j2", 1.0, 1.0),
        ],
    );
    near(peek(&m, "thin.flow"), 1e-4, 1e-3);
    near(
        peek(&m, "j0.head"),
        100.0 - r(1e5, 0.01, 120.0) * 1e-4f64.powf(EXP),
        1e-3,
    );
}

#[test]
fn a_pipe_tank_needs_no_substeps() {
    let tank = block("t", "tank", "area: 0.1, depth: 5, init: 1");
    let (b, w) = net(&[res("up", 3.0), tank], &[("p", "t", "up", 1.0, 1.0)]);
    Model::load(&yaml(100.0, &b, &w)).unwrap();
}

#[test]
fn a_pump_and_a_valve_between_tanks_lower_as_before() {
    let blocks = [
        block("t1", "tank", "area: 100, depth: 10, init: 4"),
        block("t2", "tank", "area: 50, depth: 10, init: 1"),
        block("v", "valve", "cv: 2"),
        pumped("u"),
        input("cmd", 1.0),
    ];
    let wires = [
        wire("v.a", "t1.w"),
        wire("v.b", "t2.w"),
        wire("cmd.out", "v.cmd"),
        wire("u.a", "t1.w"),
        wire("u.b", "t2.w"),
        wire("cmd.out", "u.speed"),
    ];
    let valve = "(2.0) * v.position * (sign((t1.head - t2.head)) * min(sqrt(abs((t1.head - t2.head))), \
                 abs((t1.head - t2.head)) / 0.1)) * ((t1.head - t2.head) > 0 ? (t1.level > 0) : (t2.level > 0))";
    let pump = "max(0, min(sqrt(max(((40.0) * max(cmd, 0) * max(cmd, 0) + (t1.head - t2.head)), 0)), \
                ((40.0) * max(cmd, 0) * max(cmd, 0) + (t1.head - t2.head)) / 0.1)) / sqrt(999.9999999999998) * \
                (t1.level > 0)";
    // the same with a network elsewhere in the diagram
    let (mut net_blocks, mut net_wires) = net(
        &[res("up", 5.0), junction("j", 0.0)],
        &[("p", "up", "j", 10.0, 0.1)],
    );
    net_blocks.extend(blocks.clone());
    net_wires.extend(wires.clone());
    for (b, w) in [(&blocks[..], &wires[..]), (&net_blocks, &net_wires)] {
        for (tag, want) in [("v.flow", valve), ("u.flow", pump)] {
            let text = explain(&yaml(1.0, b, w), None, tag).unwrap();
            assert!(text.contains(want), "{text}");
        }
    }
    // a dosed tank without pipes is still allowed
    let dosed = [
        block("t", "tank", "area: 1, depth: 1, init: 0"),
        block("dos", "dosing", "max_rate: 1"),
        input("s", 0.0),
    ];
    load(&dosed, &[wire("dos.w", "t.w"), wire("s.out", "dos.dose")]);
}

/// A pump with 40 m at shutoff and 30 m at 0.1 m3/s, so `k` is 1000.
fn pumped(id: &str) -> String {
    let params = "shutoff_head: 40, rated_head: 30, rated_flow: 0.1";
    block(id, "pump", params)
}

/// `nodes`, the pipes between them and link `x` from node `a` to node `b`, its input `port` wired to input `s`.
fn linked(
    nodes: &[String],
    pipes: &[Pipe],
    x: String,
    (a, b): (&str, &str),
    port: &str,
    s: f64,
) -> Model {
    let (mut bl, mut w) = net(nodes, pipes);
    bl.extend([x, input("s", s)]);
    w.extend([
        wire("x.a", &format!("{a}.w")),
        wire("x.b", &format!("{b}.w")),
        wire("s.out", &format!("x.{port}")),
    ]);
    load(&bl, &w)
}

#[test]
fn a_pump_on_a_junction_meets_its_curve_and_the_pipe() {
    let tank = block("t", "tank", "area: 100, depth: 30, init: 20");
    let nodes = [res("up", 2.0), junction("j", 0.0), tank];
    let pipes = [("p", "j", "t", 500.0, 0.3)];
    let mut m = linked(&nodes, &pipes, pumped("x"), ("up", "j"), "speed", 0.9);
    let check = |m: &Model| {
        let (q, head) = (peek(m, "x.flow"), peek(m, "j.head"));
        assert!(q > 0.05, "{q}");
        near(head - 2.0, 40.0 * 0.81 - 1000.0 * q * q, 1e-8);
        near(peek(m, "p.flow"), q, 1e-8);
        near(
            head - peek(m, "t.level"),
            r(500.0, 0.3, 120.0) * q.powf(EXP),
            1e-6,
        );
        near(
            peek(m, "x.p_mw"),
            1000.0 * 9.81 * q * (head - 2.0) / 0.8 / 1e6,
            1e-8,
        );
        assert_eq!(peek(m, "x.status"), 1.0);
    };
    check(&m);
    let q = peek(&m, "x.flow");
    m.step(1.0);
    near(peek(&m, "t.level"), 20.0 + q / 100.0, 1e-9);
    check(&m);
    m.apply_writes(&[("s".into(), Value::Analog(0.0))]);
    assert_eq!(peek(&m, "x.flow"), 0.0);
    assert_eq!(peek(&m, "x.status"), 0.0);
    assert_eq!(peek(&m, "p.flow"), 0.0);
    near(peek(&m, "j.head"), peek(&m, "t.head"), 1e-9);
}

#[test]
fn a_pump_above_its_shutoff_head_gives_nothing_until_the_head_drops() {
    let dn = block("dn", "reservoir", "");
    let nodes = [res("up", 2.0), junction("j", 0.0), dn, input("h", 60.0)];
    let (mut bl, mut w) = net(&nodes, &[("p", "j", "dn", 500.0, 0.3)]);
    bl.extend([pumped("x"), input("s", 1.0)]);
    w.extend([
        wire("h.out", "dn.head"),
        wire("x.a", "up.w"),
        wire("x.b", "j.w"),
        wire("s.out", "x.speed"),
    ]);
    let mut m = load(&bl, &w);
    assert_eq!(peek(&m, "x.flow"), 0.0);
    assert_eq!(peek(&m, "x.status"), 2.0);
    near(peek(&m, "j.head"), 60.0, 1e-9);
    m.apply_writes(&[("h".into(), Value::Analog(20.0))]);
    assert!(peek(&m, "x.flow") > 0.05);
    assert_eq!(peek(&m, "x.status"), 1.0);
}

#[test]
fn a_pump_on_a_dead_end_stays_open_at_its_shutoff_head() {
    let nodes = [res("up", 5.0), junction("j", 0.0)];
    let m = linked(&nodes, &[], pumped("x"), ("up", "j"), "speed", 1.0);
    near(peek(&m, "j.head"), 45.0, 1e-6);
    assert!(peek(&m, "x.flow").abs() < 1e-6);
}

/// Reservoir at 10 m, valve (cv 0.2) at `position`, junction with `demand`.
fn valved(position: f64, demand: f64) -> Model {
    let v = block("x", "valve", &format!("cv: 0.2, init: {position}"));
    let nodes = [res("up", 10.0), junction("j", demand)];
    linked(&nodes, &[], v, ("up", "j"), "cmd", position)
}

#[test]
fn a_closed_valve_passes_nothing_and_leaves_the_junction_dry() {
    let m = valved(0.0, 0.05);
    assert_eq!(peek(&m, "x.flow"), 0.0);
    assert_eq!(peek(&m, "j.pressure"), 0.0);
}

#[test]
fn an_open_valve_on_a_junction_follows_its_cv() {
    let v = block("x", "valve", "cv: 0.2, init: 0.5");
    let nodes = [res("up", 10.0), junction("j", 0.0), res("dn", 0.0)];
    let pipes = [("p", "j", "dn", 100.0, 0.3)];
    let mut m = linked(&nodes, &pipes, v, ("up", "j"), "cmd", 1.0);
    for position in [0.5, 0.5 + 1.0 / 60.0] {
        let q = peek(&m, "x.flow");
        assert_eq!(peek(&m, "x.position"), position);
        near(q, 0.2 * position * (10.0 - peek(&m, "j.head")).sqrt(), 1e-6);
        near(peek(&m, "p.flow"), q, 1e-6);
        m.step(1.0);
    }
}

#[test]
fn a_nearly_closed_valve_with_a_demand_behind_it_converges() {
    let m = valved(1e-4, 0.05);
    near(peek(&m, "x.flow"), 0.05, 1e-8);
    near(
        peek(&m, "j.head"),
        10.0 - (0.05f64 / (0.2 * 1e-4)).powi(2),
        1e-6,
    );
}

#[test]
fn a_pump_cannot_draw_from_an_empty_tank() {
    let tank = block("t", "tank", "area: 1, depth: 5, init: 0");
    let nodes = [tank, junction("j", 0.0), res("dn", 1.0)];
    let pipes = [("p", "j", "dn", 100.0, 0.3)];
    let m = linked(&nodes, &pipes, pumped("x"), ("t", "j"), "speed", 1.0);
    assert_eq!(peek(&m, "x.flow"), 0.0);
    near(peek(&m, "j.head"), 1.0, 1e-9);
}

#[test]
fn a_tank_on_a_solved_valve_needs_no_substeps() {
    let tank = block("t", "tank", "area: 0.1, depth: 5, init: 1");
    let nodes = [tank, junction("j", 0.0)];
    let v = block("x", "valve", "cv: 100, init: 1");
    linked(&nodes, &[], v, ("t", "j"), "cmd", 1.0);
}

#[test]
fn errors_name_the_block() {
    let one = |nodes: &[String], a: &str, b: &str| {
        let (bl, w) = net(nodes, &[("p", a, b, 10.0, 0.1)]);
        err(&bl, &w)
    };
    let nodes = [res("up", 5.0), junction("j", 0.0)];
    for (params, want) in [
        ("diameter: 1, c: 1", "missing required param `length`"),
        ("length: 1, c: 1", "missing required param `diameter`"),
        ("length: 1, diameter: 1", "missing required param `c`"),
        (
            "length: 0, diameter: 1, c: 1",
            "param `length` must be greater than 0",
        ),
        (
            "length: 1, diameter: -1, c: 1",
            "param `diameter` must be greater than 0",
        ),
        (
            "length: 1, diameter: 1, c: 0",
            "param `c` must be greater than 0",
        ),
    ] {
        let p = block("p", "pipe", params);
        let w = [wire("p.a", "up.w"), wire("p.b", "j.w")];
        let e = err(&[nodes[0].clone(), nodes[1].clone(), p], &w);
        assert_eq!(e, format!("block p: {want}"));
    }
    let p = block("p", "pipe", "length: 1, diameter: 1, c: 1");
    let e = err(&[res("up", 5.0), p], &[wire("p.a", "up.w")]);
    assert_eq!(e, "block p: fluid terminal `b` is not connected");
    assert_eq!(
        one(&nodes[..1], "up", "up"),
        "block p: `a` and `b` both reach up"
    );
    assert_eq!(
        err(&[junction("j", 0.0)], &[]),
        "block j: no pipe, pump or valve reaches this junction"
    );
    let two = [junction("j", 0.0), junction("k", 0.0)];
    assert_eq!(
        one(&two, "j", "k"),
        "block j: no path through pipes, pumps or valves to a tank or reservoir"
    );
    let e = err(&two, &[wire("j.w", "k.w")]);
    assert!(
        e.contains("joins two nodes; wire a pipe between them"),
        "{e}"
    );
    for (a, b) in [("up", "j"), ("j", "up")] {
        let e = err(&nodes, &[wire(&format!("{a}.w"), &format!("{b}.w"))]);
        assert!(
            e.contains("joins two nodes; wire a pipe between them"),
            "{e}"
        );
    }
    let tanks = [res("up", 5.0), res("dn", 0.0)];
    let e = err(&tanks, &[wire("up.w", "dn.w")]);
    assert!(e.contains("joins two tanks or reservoirs"), "{e}");
    for (ty, params) in [
        ("weir", "length: 1, crest: 1"),
        ("spillway_gate", "width: 1, max_open: 1, crest: 1"),
        ("turbine", "q_max: 1, h_rated: 1"),
        ("miter_gate", "cv_open: 1"),
    ] {
        for (a, b) in [("up", "j"), ("j", "up")] {
            let mut bl = nodes.to_vec();
            bl.push(block("x", ty, params));
            bl.push(input("s", 0.0));
            let mut w = vec![
                wire("x.a", &format!("{a}.w")),
                wire("x.b", &format!("{b}.w")),
            ];
            match ty {
                "turbine" => w.push(wire("s.out", "x.gate")),
                "weir" => {}
                _ => w.push(wire("s.out", "x.cmd")),
            }
            assert_eq!(
                err(&bl, &w),
                format!("block x: a {ty} cannot be wired to a junction; use a pipe")
            );
        }
    }
    let dosed = [
        res("up", 5.0),
        block("t", "tank", "area: 1, depth: 1, init: 0"),
        block("dos", "dosing", "max_rate: 1"),
        input("s", 0.0),
    ];
    let (bl, mut w) = net(&dosed, &[("p", "up", "t", 10.0, 0.1)]);
    w.extend([wire("dos.w", "t.w"), wire("s.out", "dos.dose")]);
    assert_eq!(
        err(&bl, &w),
        "block dos: dosing is not supported in a diagram with a pipe or junction"
    );
    let inf = [
        res("up", 5.0),
        junction("j", 0.0),
        block("c", "constant", "value: 1/0"),
    ];
    let (bl, mut w) = net(&inf, &[("p", "up", "j", 10.0, 0.1)]);
    w.push(wire("c.out", "j.demand"));
    assert_eq!(
        err(&bl, &w),
        "water network: no solution after 100 iterations"
    );
}
