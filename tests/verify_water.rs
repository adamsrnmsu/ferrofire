//! Verification of the water laws against their cited coefficients (docs/water-coefficients.md).
use ferrofire::model::Model;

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
    let y = format!(
        "version: 2\ndt: 0.1\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        w.join(",")
    );
    Model::load(&y).unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

/// Broad-crested weir coefficient, `0.95 * (2/3) * sqrt(2 * 9.81 / 3)`: Cd 0.95 from Bos (1985)
/// `0.93 + 0.10 H1/L` at H1/L = 0.2 (range unverified), shape factor USBR WMM eq. 2-39.
const CW: f64 = 1.6196501679889599;

/// Flow of a spillway (width 10, max_open 2, crest 5, default cd) at upstream head `up`, opening `cmd * 2`.
fn flow_of_spillway(up: f64, cmd: f64) -> f64 {
    let inp =
        format!("{{id: cmd, type: input, params: {{tag: cmd, kind: analog, default: {cmd}}}}}");
    let mut m = pools(
        up,
        0.0,
        &[(
            "s",
            "type: spillway_gate, params: {width: 10, max_open: 2, crest: 5}",
        )],
        &[inp],
        &["{from: cmd.out, to: s.cmd}"],
    );
    (0..2000).for_each(|_| m.step(0.1));
    m.peek("s.flow").unwrap()
}

/// Flow of a weir (length 10, default cw) with upstream head `up` over `crest`.
fn flow_of_weir_default(up: f64, crest: f64) -> f64 {
    let m = pools(
        up,
        0.0,
        &[(
            "w",
            &format!("type: weir, params: {{length: 10, crest: {crest}}}"),
        )],
        &[],
        &[],
    );
    m.peek("w.flow").unwrap()
}

#[test]
fn spillway_uses_centreline_head_and_cited_cd() {
    // up 15, crest 5, opening 1 (cmd 0.5 of max_open 2), cd default 0.61 (USBR WMM ch. 9)
    let want = 0.61 * 10.0 * 1.0 * (2.0 * 9.81_f64).sqrt() * (15.0 - 5.0 - 0.5_f64).sqrt();
    assert!(rel(flow_of_spillway(15.0, 0.5), want) < 1e-12);
}

#[test]
fn spillway_flow_is_continuous_at_the_gate_lip() {
    // Review Focus 1: ha - crest swept 0..3 m in 1 mm steps around opening 1 m
    let q: Vec<f64> = (0..=3000)
        .map(|i| flow_of_spillway(5.0 + i as f64 * 1e-3, 0.5))
        .collect();
    assert_eq!(q[0], 0.0);
    assert!(q.windows(2).all(|w| w[1] >= w[0]), "non-decreasing");
    assert!(
        q.windows(2).all(|w| w[1] - w[0] < 0.05 * q[3000]),
        "no jump"
    );
}

/// The orifice law to the centre of the opening, as spillway flow above free flow: width 10, default cd.
fn orifice(h: f64, x: f64) -> f64 {
    0.61 * 10.0 * x * (2.0 * 9.81_f64).sqrt() * (h - x / 2.0).sqrt()
}

#[test]
fn spillway_is_a_weir_while_the_water_is_clear_of_the_gate() {
    // opening 1 m: free flow with the pool below the lip (h 0.25, 0.5, 1) and just above it (h 1.3)
    for h in [0.25_f64, 0.5, 1.0, 1.3] {
        let q = flow_of_spillway(5.0 + h, 0.5);
        let want = CW * 10.0 * (5.0 + h - 5.0).powf(1.5);
        assert!(rel(q, want) < 1e-12, "h {h}: {q} {want}");
        assert!(rel(q, flow_of_weir_default(5.0 + h, 5.0)) < 1e-12, "h {h}");
    }
}

#[test]
fn spillway_is_the_orifice_law_above_the_change_over() {
    // the change-over is at h = 1.3126 x for cd 0.61
    for h in [1.33, 1.5, 2.0, 10.0] {
        let q = flow_of_spillway(5.0 + h, 0.5);
        let want = orifice(5.0 + h - 5.0, 1.0);
        assert!(rel(q, want) < 1e-12, "h {h}: {q} {want}");
    }
}

#[test]
fn spillway_is_shut_when_the_gate_is() {
    assert_eq!(flow_of_spillway(15.0, 0.0), 0.0);
}

#[test]
fn weir_default_is_the_cited_coefficient() {
    let want = CW * 10.0 * 0.5_f64.powf(1.5);
    assert!(rel(flow_of_weir_default(16.5, 16.0), want) < 1e-12);
}

#[test]
fn weir_is_dry_at_and_below_the_crest() {
    assert_eq!(flow_of_weir_default(16.0, 16.0), 0.0);
    assert_eq!(flow_of_weir_default(15.0, 16.0), 0.0);
}

// ---- closed forms on reduced models (Task 10) ----------------------------------------------------------------------
// Reservoir-fed, valve `init: 1`, no pool dynamics, heads well above H_LIN (0.01 m).

/// A model of `blocks` and `wires` (flow-style YAML items) at `dt`.
fn model(dt: f64, blocks: &[&str], wires: &[&str]) -> Model {
    let y = format!(
        "version: 2\ndt: {dt}\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(","),
        wires.join(",")
    );
    Model::load(&y).unwrap()
}

/// One tank `t` (area, depth, init, elev 0) joined by a valve `v` (position 1, `cv`) to a reservoir at head `res`,
/// with the valve's `a` on the tank (`down`) or on the reservoir (`!down`, the tank fills).
fn tank_valve(dt: f64, area: f64, init: f64, cv: f64, res: f64, down: bool) -> Model {
    let (a, b) = if down { ("t", "r") } else { ("r", "t") };
    model(
        dt,
        &[
            &format!("{{id: t, type: tank, params: {{area: {area}, depth: 18, init: {init}}}}}"),
            &format!("{{id: r, type: reservoir, params: {{head: {res}}}}}"),
            &format!("{{id: v, type: valve, params: {{cv: {cv}, init: 1}}}}"),
            "{id: c, type: input, params: {tag: c, kind: analog, default: 1}}",
        ],
        &[
            &format!("{{from: v.a, to: {a}.w}}"),
            &format!("{{from: v.b, to: {b}.w}}"),
            "{from: c.out, to: v.cmd}",
        ],
    )
}

#[test]
fn torricelli_drain_through_a_valve() {
    // l' = -cv sqrt(l) / A  =>  l(t) = (sqrt(l0) - cv t / (2A))^2, checked every 1 s until l = 0.1 m (10x H_LIN)
    let (a, cv, l0) = (100.0_f64, 2.0, 9.0_f64);
    let mut m = tank_valve(0.1, a, l0, cv, 0.0, true);
    let (mut worst, mut n) = (0.0_f64, 0);
    for i in 1..=2700 {
        m.step(0.1);
        let t = i as f64 * 0.1;
        let want = (l0.sqrt() - cv * t / (2.0 * a)).powi(2);
        if want < 0.1 {
            break;
        }
        if i % 10 == 0 {
            worst = worst.max((m.peek("t.level").unwrap() - want).abs());
            n += 1;
        }
    }
    assert!(n > 250, "{n} checks");
    // measured 1.7e-13 m (RK4, dt 0.1): gate 1e-11 m, about 1e-12 of the 9 m level
    assert!(worst < 1e-11, "worst {worst:e} m");
}

#[test]
fn lock_fill_time_from_a_constant_head() {
    // reservoir head H = 15 into a chamber A = 6130 through cv 65: t = 2A (sqrt(H - l0) - sqrt(H - l)) / cv
    let (h, a, cv, l0, l1) = (15.0_f64, 6130.0, 65.0, 5.0_f64, 14.9_f64);
    let want = 2.0 * a * ((h - l0).sqrt() - (h - l1).sqrt()) / cv;
    let mut m = tank_valve(0.1, a, l0, cv, h, false);
    let mut t = 0.0;
    while m.peek("t.level").unwrap() < l1 {
        m.step(0.1);
        t += 0.1;
    }
    assert!((t - want).abs() <= 0.1, "{t} vs {want}"); // within one step
}

#[test]
fn weir_holds_the_closed_form_steady_level() {
    // 600 m3/s into a tank whose only outlet is the dam weir (length 300, crest 16): CW L (l - 16)^1.5 = 600
    let mut m = model(
        0.1,
        &[
            "{id: t, type: tank, params: {area: 2000, depth: 20, init: 16}}",
            "{id: r, type: reservoir, params: {head: 0}}",
            "{id: w, type: weir, params: {length: 300, crest: 16}}",
            "{id: q, type: input, params: {tag: q, kind: analog, default: 600}}",
        ],
        &[
            "{from: w.a, to: t.w}",
            "{from: w.b, to: r.w}",
            "{from: q.out, to: t.inflow}",
        ],
    );
    (0..5000).for_each(|_| m.step(0.1));
    let want = (600.0 / (CW * 300.0)).powf(2.0 / 3.0) + 16.0;
    let got = m.peek("t.level").unwrap();
    // measured 4.3e-14 m after 500 s: gate 2e-11 m, about 1e-12 of the 17 m level
    assert!((got - want).abs() < 2e-11, "{got} vs {want}");
}

/// data/models/lock-and-dam.yaml with `extra` blocks and wires spliced in and `edits` (old, new) applied first.
fn lock_and_dam(edits: &[(&str, &str)], blocks: &[&str], wires: &[&str]) -> Model {
    let mut y = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data/models/lock-and-dam.yaml"
    ))
    .unwrap();
    for (old, new) in edits {
        assert!(y.contains(old), "{old}");
        y = y.replacen(old, new, 1);
    }
    let add = |y: String, key: &str, items: &[&str]| {
        let lines: String = items.iter().map(|i| format!("  - {i}\n")).collect();
        y.replacen(key, &format!("{key}{lines}"), 1)
    };
    Model::load(&add(add(y, "\nblocks:\n", blocks), "\nwires:\n", wires)).unwrap()
}

const OPEN_FILL: (&str, &str) = (
    "tag: fill_valve.cmd, kind: analog, default: 0",
    "tag: fill_valve.cmd, kind: analog, default: 1",
);

/// Seconds from t = 0 until the chamber of the lock-and-dam model `m` reaches 14.9 m.
fn chamber_fill_time(m: &mut Model) -> f64 {
    let mut t = 0.0;
    while m.peek("chamber.level").unwrap() < 14.9 {
        m.step(0.1);
        t += 0.1;
        assert!(t < 2000.0);
    }
    t
}

#[test]
fn full_lock_fill_time_is_within_its_stated_deviation() {
    // Upbound lockage, fill valve commanded open at t = 0, upper gate shut. Reduced form (constant head H = 15, the
    // upper pool's init, an instant valve): t0 = 2A (sqrt(H - l0) - sqrt(H - l)) / cv, A 6130, cv 65, 5 to 14.9 m.
    // The full model is later by two causes, measured separately here:
    //  (1) the valve stroke: it opens linearly over stroke_s = 60 s, so it is late by about 30 s of full flow;
    //  (2) the upper pool falling (river 300 vs turbine ~200 + valve ~205 m3/s over 2e6 m2): the head H drops.
    let (h, a, cv) = (15.0_f64, 6130.0, 65.0);
    let reduced = 2.0 * a * ((h - 5.0).sqrt() - (h - 14.9).sqrt()) / cv;
    let instant = (
        "fill_valve, type: valve, params: {cv: 65,",
        "fill_valve, type: valve, params: {init: 1, cv: 65,",
    );
    let pool = chamber_fill_time(&mut lock_and_dam(&[OPEN_FILL, instant], &[], &[])) - reduced;
    let full = chamber_fill_time(&mut lock_and_dam(&[OPEN_FILL], &[], &[])) - reduced;
    // measured: (2) alone +1.49 s, both +31.09 s (the stroke's 30 s is less the head it saves while the valve is part
    // open); gates +-0.01 s: measured 1.2e-3 s off these two-decimal values, and one 0.1 s step of change fails
    assert!((pool - 1.49).abs() < 0.01, "pool {pool}");
    assert!((full - 31.09).abs() < 0.01, "full {full}");
}

// ---- volume bookkeeping (spec settled call 4): a clamp-leak test, not proof of the flow laws -----------------------
// RK4 keeps every linear invariant for any flow law, so `volume - integral(net inflow)` is constant up to round-off
// while no tank clamps. The integral is an integrator block in the same ODE system, so no quadrature error enters.

#[test]
fn lock_and_dam_volume_balance_is_bookkeeping() {
    // boundary flows: river in; spillway, dam, turbine, empty valve and lower gate out to the lower reservoir. The fill
    // valve and upper gate are internal (upper pool to chamber) and must cancel.
    let edits = [
        OPEN_FILL,
        (
            "tag: spillway.cmd, kind: analog, default: 0",
            "tag: spillway.cmd, kind: analog, default: 0.3",
        ),
        (
            "tag: empty_valve.cmd, kind: analog, default: 0",
            "tag: empty_valve.cmd, kind: analog, default: 0.5",
        ),
        (
            "tag: lower_gate.cmd, kind: binary, default: 0",
            "tag: lower_gate.cmd, kind: binary, default: 1",
        ),
        (
            "tag: upper_gate.cmd, kind: binary, default: 0",
            "tag: upper_gate.cmd, kind: binary, default: 1",
        ),
    ];
    let outs = ["spillway", "dam", "turbine", "empty_valve", "lower_gate"];
    let wires: Vec<String> = ["{from: river_in.out, to: net.in1}".to_string()]
        .into_iter()
        .chain(
            outs.iter()
                .enumerate()
                .map(|(i, o)| format!("{{from: {o}.flow, to: net.in{}}}", i + 2)),
        )
        .chain(["{from: net.out, to: net_int.in}".to_string()])
        .collect();
    let wires: Vec<&str> = wires.iter().map(String::as_str).collect();
    let mut m = lock_and_dam(
        &edits,
        &[
            "{id: net, type: sum, params: {signs: '+-----'}}",
            "{id: net_int, type: integrator, params: {k: 1}}",
        ],
        &wires,
    );
    let volume = |m: &Model| {
        2e6 * m.peek("upper_pool.level").unwrap() + 6130.0 * m.peek("chamber.level").unwrap()
    };
    let v0 = volume(&m);
    let (mut worst, mut moved) = (0.0_f64, 0.0_f64);
    for _ in 0..6000 {
        m.step(0.1);
        let integral = m.peek("net_int.out").unwrap();
        worst = worst.max((volume(&m) - v0 - integral).abs());
        // no clamp: both tanks stay below their 18 m depth (data/models/lock-and-dam.yaml)
        assert!(
            m.peek("upper_pool.level").unwrap() < 18.0 && m.peek("chamber.level").unwrap() < 18.0
        );
        moved = moved.max(integral.abs()).max((volume(&m) - v0).abs());
    }
    assert!(moved > 1e4, "the run moves water: {moved} m3");
    // measured 1.7e-7 m3 (round-off on 3e7 m3 stored) of 5.7e5 m3 moved: gate 1e-11 of the volume moved (5.7e-6 m3)
    assert!(worst < 1e-11 * moved, "{worst:e} m3 of {moved:e} moved");
}

/// Relative error of the clamp-loss growth rate against `30 - 2 sqrt(5)` for a tank clamped at its 5 m depth, at `dt`.
/// Also checks that nothing is lost before the clamp and that the clamping step discards under one step of inflow.
fn clamp_leak_error(dt: f64) -> f64 {
    let mut m = model(
        dt,
        &[
            "{id: t, type: tank, params: {area: 100, depth: 5, init: 4}}",
            "{id: r, type: reservoir, params: {head: 0}}",
            "{id: v, type: valve, params: {cv: 2, init: 1}}",
            "{id: c, type: input, params: {tag: c, kind: analog, default: 1}}",
            "{id: q, type: input, params: {tag: q, kind: analog, default: 30}}",
            "{id: net, type: sum, params: {signs: '+-'}}",
            "{id: net_int, type: integrator, params: {k: 1}}",
        ],
        &[
            "{from: v.a, to: t.w}",
            "{from: v.b, to: r.w}",
            "{from: c.out, to: v.cmd}",
            "{from: q.out, to: t.inflow}",
            "{from: q.out, to: net.in1}",
            "{from: v.flow, to: net.in2}",
            "{from: net.out, to: net_int.in}",
        ],
    );
    let lost =
        |m: &Model| m.peek("net_int.out").unwrap() - 100.0 * (m.peek("t.level").unwrap() - 4.0);
    let mut before = 0.0_f64;
    while m.peek("t.level").unwrap() < 5.0 {
        before = before.max(lost(&m).abs()); // read before each step, so the step that first hits 5 m is not counted
        m.step(dt);
    }
    assert!(before < 1e-10, "no loss before the clamp: {before:e} m3");
    assert!(
        lost(&m) > 0.0 && lost(&m) < 30.0 * dt,
        "one step of inflow at most"
    );
    let n = (5.0 / dt) as usize;
    (0..n).for_each(|_| m.step(dt)); // let the clamp settle
    let l1 = lost(&m);
    (0..10 * n).for_each(|_| m.step(dt));
    assert_eq!(m.peek("t.level").unwrap(), 5.0);
    let got = (lost(&m) - l1) / (10.0 * n as f64 * dt);
    rel(got, 30.0 - 2.0 * 5.0_f64.sqrt())
}

#[test]
fn a_clamped_tank_leaks_exactly_the_overflow() {
    // 30 m3/s into a 100 m2 tank (depth 5, init 4) that a valve (cv 2) drains at 2 sqrt(l) <= 4.47 m3/s: it fills,
    // clamps at 5 m, and the volume the clamp discards (bookkeeping residual) grows at inflow - 2 sqrt(5) m3/s. The
    // integrator sees RK4's stage levels, which overshoot the clamp inside a step, so its valve flow is a little high:
    // measured 2.2e-4 relative at dt 0.1, first order in dt (2.2e-5 at 0.01). Gates 2e-3 (about 10x the measured spread) and a factor 5 per decade.
    // No loss tag is published, so docs/verification.md lists the clamp leak as a stated limitation.
    let (coarse, fine) = (clamp_leak_error(0.1), clamp_leak_error(0.01));
    assert!(coarse < 2e-3, "{coarse:e}");
    assert!(fine < coarse / 5.0, "{fine:e} vs {coarse:e}");
}

// ---- EPANET (tests/golden/gen_epanet.py): two tanks joined by a throttle control valve ------------------------------

/// EPANET's gravity in a minor loss: its constant `0.02517 = 8 / (pi^2 g)` (ft, s) gives g = 32.2037 ft/s2 = 9.81572 m/s2,
/// not ferrofire's 9.81. Read back from the first flow in the reference (float32): g = 9.815709, within 1e-6 relative.
const G_EPANET: f64 = 0.3048 * 8.0 / (std::f64::consts::PI * std::f64::consts::PI * 0.02517);

/// Largest level gap (m) at the 60 s samples between ferrofire and the EPANET run, with `cv = A_valve sqrt(2 g / K)`.
fn epanet_gap(g: f64) -> f64 {
    let j: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/golden/epanet/two_tanks_tcv.json"
        ))
        .unwrap(),
    )
    .unwrap();
    // pinned: wntr 1.5.0 carrying EPANET 2.2.0 (ENgetversion 20200); 2.2 and 2.3 differ
    assert_eq!(j["tool"], "wntr 1.5.0");
    assert_eq!(j["epanet"], 20200);
    let f = |v: &serde_json::Value| v.as_f64().unwrap();
    let area = |d: f64| std::f64::consts::PI * d * d / 4.0;
    let (t1, t2, v) = (&j["tanks"]["T1"], &j["tanks"]["T2"], &j["valve"]);
    let cv = area(f(&v["diameter"])) * (2.0 * g / f(&v["k"])).sqrt();
    let mut m = model(
        0.1,
        &[
            &format!(
                "{{id: t1, type: tank, params: {{area: {:?}, depth: 10, init: {:?}, elev: {:?}}}}}",
                area(f(&t1["diameter"])),
                f(&t1["init"]),
                f(&t1["elev"])
            ),
            &format!(
                "{{id: t2, type: tank, params: {{area: {:?}, depth: 10, init: {:?}, elev: {:?}}}}}",
                area(f(&t2["diameter"])),
                f(&t2["init"]),
                f(&t2["elev"])
            ),
            &format!("{{id: v, type: valve, params: {{cv: {cv:?}, init: 1}}}}"),
            "{id: c, type: input, params: {tag: c, kind: analog, default: 1}}",
        ],
        &[
            "{from: v.a, to: t1.w}",
            "{from: v.b, to: t2.w}",
            "{from: c.out, to: v.cmd}",
        ],
    );
    let (ts, l1, l2) = (
        j["t"].as_array().unwrap(),
        j["l1"].as_array().unwrap(),
        j["l2"].as_array().unwrap(),
    );
    assert_eq!(ts.len(), 61);
    let mut worst = 0.0_f64;
    for k in 0..ts.len() {
        assert_eq!(f(&ts[k]), 60.0 * k as f64);
        (0..if k == 0 { 0 } else { 600 }).for_each(|_| m.step(0.1));
        worst = worst
            .max((m.peek("t1.level").unwrap() - f(&l1[k])).abs())
            .max((m.peek("t2.level").unwrap() - f(&l2[k])).abs());
    }
    worst
}

#[test]
fn two_tanks_and_a_tcv_match_epanet() {
    // Measured gap 1.6e-5 m over 1 h (tanks move 0.51 and 1.14 m). It is EPANET's explicit Euler at its 1 s minimum
    // step, not ferrofire: an Euler emulation of the same ODE at 1 s lands within 1.4e-6 m of EPANET (float32 output),
    // and ferrofire's RK4 is the exact ODE to 1e-9. Gate 1e-4 m (6x), from the plan. With ferrofire's own g = 9.81
    // the cv is 2.9e-4 lower and the gap 3.3e-4 m: a known difference (EPANET's rounded constant), not gated. A cv off
    // by 0.1% (g by 0.2%) gives 1.1e-3 m, so the gate sees it.
    let gap = epanet_gap(G_EPANET);
    assert!(gap < 1e-4, "{gap:e} m");
    assert!(epanet_gap(G_EPANET * 1.002) > 1e-4, "0.1% in cv is visible");
}
