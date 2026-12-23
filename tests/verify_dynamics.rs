//! Dynamics verification (spec: docs/superpowers/specs/2026-11-28-verification-design.md): convergence order of the RK4
//! integrator and of the once-per-step power-flow coupling. Convergence runs change the model's `dt` (ZOH and TAU read the
//! file dt), so `with_dt` rewrites the file's `dt:` line.
use ferrofire::model::{Model, Value};

/// Least-squares slope of ln e against ln h over `(h, e)` pairs.
fn order(errors: &[(f64, f64)]) -> f64 {
    let n = errors.len() as f64;
    let pts: Vec<(f64, f64)> = errors.iter().map(|(h, e)| (h.ln(), e.ln())).collect();
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let sxy: f64 = pts.iter().map(|p| p.0 * p.1).sum();
    let sxx: f64 = pts.iter().map(|p| p.0 * p.0).sum();
    (n * sxy - sx * sy) / (n * sxx - sx * sx)
}

/// `yaml` with its first `dt:` line replaced.
fn with_dt(yaml: &str, dt: f64) -> String {
    let mut done = false;
    yaml.lines()
        .map(|l| {
            if !done && l.starts_with("dt:") {
                done = true;
                format!("dt: {dt}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}

/// Run `m` for `seconds` at `dt` (an exact number of steps).
fn run(m: &mut Model, dt: f64, seconds: f64, mut each: impl FnMut(&Model, usize)) {
    let n = (seconds / dt).round() as usize;
    for i in 1..=n {
        m.step(dt);
        each(m, i);
    }
}

// ---- RK4 on a damped oscillator ---------------------------------------------------------------------------------

const OSC: &str = "version: 1\ndt: 0.1\nsubsteps: 1\nstates:\n  x: {ode: \"v\", init: 1}\n  v: {ode: \"-x - 0.2*v\", init: 0}\noutputs:\n  x: {type: analog}\n  v: {type: analog}\n";

/// x'' + 0.2 x' + x = 0, x(0) = 1, x'(0) = 0: x = e^(-a t) (cos wt + (a / w) sin wt), a = 0.1, w = sqrt(1 - a^2).
fn osc_exact(t: f64) -> f64 {
    let (a, w) = (0.1_f64, (1.0_f64 - 0.01).sqrt());
    (-a * t).exp() * ((w * t).cos() + a / w * (w * t).sin())
}

/// `x(10)` after `10 / dt` steps with `substeps` RK4 substeps each.
fn osc_error(dt: f64, substeps: usize) -> f64 {
    let y = with_dt(OSC, dt).replace("substeps: 1", &format!("substeps: {substeps}"));
    let mut m = Model::load(&y).unwrap();
    run(&mut m, dt, 10.0, |_, _| ());
    (analog(&m, "x") - osc_exact(10.0)).abs()
}

#[test]
fn rk4_is_fourth_order_on_a_damped_oscillator() {
    let e: Vec<(f64, f64)> = [0.4, 0.2, 0.1, 0.05]
        .iter()
        .map(|&h| (h, osc_error(h, 1)))
        .collect();
    println!("rk4 errors {e:?}");
    assert!(
        e.iter().all(|(_, err)| *err > 1e-11),
        "above round-off: {e:?}"
    ); // Review Focus 3
    let p = order(&e);
    println!("rk4 order {p}");
    assert!((3.8..4.2).contains(&p), "{p}");
    // substeps 1, 2, 4 at dt 0.4 integrate with h = 0.4, 0.2, 0.1: the same errors as running at that dt
    for (s, h) in [(2, 0.2), (4, 0.1)] {
        let (a, b) = (osc_error(0.4, s), osc_error(h, 1));
        assert!((a - b).abs() < 1e-9 * b, "substeps {s}: {a} vs {b}");
    }
}

// ---- toward states are frozen inside the RK stages ---------------------------------------------------------------

const TOWARD: &str = "version: 1\ndt: 0.1\nstates:\n  y: {toward: {target: \"1\", rate: 0.5}, init: 0}\n  x: {ode: \"y - x\", init: 0}\noutputs:\n  x: {type: analog}\n  y: {type: analog}\n";

/// y ramps 0.5 t up to 1 at t = 2; x' = y - x, x(0) = 0.
fn toward_exact(t: f64) -> f64 {
    let ramp = |t: f64| 0.5 * (t - 1.0 + (-t).exp());
    if t <= 2.0 {
        ramp(t)
    } else {
        1.0 + (ramp(2.0) - 1.0) * (-(t - 2.0)).exp()
    }
}

#[test]
fn toward_states_frozen_in_rk_stages_are_first_order() {
    let e: Vec<(f64, f64)> = [0.4, 0.2, 0.1, 0.05]
        .iter()
        .map(|&h| {
            let mut m = Model::load(&with_dt(TOWARD, h)).unwrap();
            let mut worst = 0.0_f64;
            run(&mut m, h, 5.0, |m, i| {
                worst = worst.max((analog(m, "x") - toward_exact(i as f64 * h)).abs())
            });
            (h, worst)
        })
        .collect();
    println!("toward errors {e:?}");
    assert!(
        e.iter().all(|(_, err)| *err > 1e-11),
        "above round-off: {e:?}"
    );
    let p = order(&e);
    println!("toward order {p}");
    assert!((0.8..1.3).contains(&p), "{p}");
}

// ---- the power-flow coupling --------------------------------------------------------------------------------------

const IEEE9: &str = include_str!("../data/models/ieee9.yaml");
const REF_DT: f64 = 0.003125;

/// The frequency trace `freq.hz` on a 0.1 s grid after unit 3 trips at t = 1 s, run to 20 s at `dt`.
fn trip_trace(dt: f64) -> Vec<f64> {
    let mut m = Model::load(&with_dt(IEEE9, dt)).unwrap();
    run(&mut m, dt, 1.0, |_, _| ());
    m.apply_writes(&[("generator-1_bus-3.active".into(), Value::Binary(false))]);
    let every = (0.1 / dt).round() as usize;
    let mut trace = vec![];
    run(&mut m, dt, 19.0, |m, i| {
        if i % every == 0 {
            trace.push(analog(m, "freq.hz"));
        }
    });
    trace
}

fn nadir(t: &[f64]) -> f64 {
    t.iter().cloned().fold(f64::MAX, f64::min)
}

/// Largest |hz - hz_ref| on the 0.1 s grid at dt 0.1, measured 3.9336e-4 Hz (nadir error 3.8134e-4 Hz; reference dt 0.003125,
/// errors 3.93e-4, 1.90e-4, 8.85e-5, 3.79e-5 at dt 0.1 to 0.0125, fitted order 1.12). E_DT_0_1 = measured x 1.1.
const E_DT_0_1: f64 = 4.33e-4;

#[test]
fn power_flow_coupling_is_first_order_and_its_dt_0_1_error_is_pinned() {
    let reference = trip_trace(REF_DT);
    let e: Vec<(f64, f64)> = [0.1, 0.05, 0.025, 0.0125]
        .iter()
        .map(|&h| {
            let t = trip_trace(h);
            let worst = t
                .iter()
                .zip(&reference)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            println!(
                "dt {h}: max |hz - ref| {worst:.6e}, nadir error {:.6e}",
                (nadir(&t) - nadir(&reference)).abs()
            );
            (h, worst)
        })
        .collect();
    assert!(
        e.iter().all(|(_, err)| *err > 1e-11),
        "above round-off: {e:?}"
    );
    let p = order(&e);
    println!("coupling order {p}; nadir ref {:.6}", nadir(&reference));
    assert!((0.8..1.3).contains(&p), "{p}");
    assert!(e[0].1 < E_DT_0_1, "{}", e[0].1);
    let nadir_err = (nadir(&trip_trace(0.1)) - nadir(&reference)).abs();
    assert!(nadir_err < E_DT_0_1, "nadir error {nadir_err}");
}

// ---- frequency closed forms (Task 7) -----------------------------------------------------------------------------

/// Two buses, a slack (`h1`) and a PV unit at 50 MW (`h2`), a load at bus 2, `system_frequency` with damping `d`. Without
/// `gov` each unit's `pm` is its `pg` (the slack's `slack_pg`); with `gov = Some(rating)` the slack carries a governor
/// (r 0.05, tg 0.5, set point `slack_pg`) fed by `sf.dw`.
fn grid(h1: f64, h2: f64, d: f64, slack_pg: f64, gov: Option<f64>) -> String {
    let (gblock, gwires) = match gov {
        Some(rating) => (
            format!(
                "{{id: gs, type: governor, params: {{rating_mw: {rating}, r: 0.05, tg: 0.5, p_min: 0, p_max: 1000}}}}, \
                 {{id: gs_set, type: constant, params: {{value: {slack_pg}}}}}, \
                 {{id: gs_pm, type: output, params: {{tag: pm}}}},"
            ),
            "{from: sf.dw, to: gs.dw}, {from: gs_set.out, to: gs.p_set}, {from: gs.pm, to: gs_gen.p_set}, {from: gs.pm, to: gs_pm.in},",
        ),
        None => (String::new(), ""),
    };
    format!(
        "version: 2
dt: 0.01
blocks: [
  {{id: b1, type: bus, params: {{number: 1, type: slack}}}},
  {{id: b2, type: bus, params: {{number: 2, type: pv}}}},
  {{id: l12, type: line, params: {{r: 0.01, x: 0.05}}}},
  {{id: gs_gen, type: generator, params: {{vg: 1.0, pmax: 1000, qmin: -100, qmax: 100, h_s: {h1}, pg: {slack_pg}}}}},
  {{id: gp_gen, type: generator, params: {{vg: 1.0, pmax: 200, qmin: -100, qmax: 100, h_s: {h2}, pg: 50}}}},
  {{id: ld, type: load, params: {{p_mw: 80}}}},
  {{id: sf, type: system_frequency, params: {{d: {d}}}}},
  {gblock}
  {{id: dw, type: output, params: {{tag: dw}}}},
]
wires: [
  {{from: b1.t, to: l12.a}}, {{from: l12.b, to: b2.t}}, {{from: gs_gen.t, to: b1.t}},
  {{from: gp_gen.t, to: b2.t}}, {{from: ld.t, to: b2.t}},
  {{from: sf.dw, to: dw.in}},
  {gwires}
]
"
    )
}

const SLACK_MW: &str = "generator-1_bus-1.mw";

/// The slack's solved output at t = 0 with the given inertias and no step.
fn slack_mw(yaml: &str) -> f64 {
    analog(&Model::load(yaml).unwrap(), SLACK_MW)
}

/// A model of `grid` whose slack set point is its own solved output (balanced), after the load steps to 100 MW. Returns
/// the model and the slack's change in output.
fn stepped(h1: f64, h2: f64, d: f64, gov: Option<f64>, dt: f64) -> (Model, f64) {
    let p0 = slack_mw(&grid(h1, h2, d, 0.0, None));
    let mut m = Model::load(&with_dt(&grid(h1, h2, d, p0, gov), dt)).unwrap();
    m.apply_writes(&[("load-1_bus-2.mw".into(), Value::Analog(100.0))]);
    m.step(dt); // the load step reaches the power flow
    let dp = analog(&m, SLACK_MW) - p0;
    (m, dp)
}

// The 1e-4 gate is the plan's. The measured 3.1e-5 is the one-step discretisation, (D t / 2H) / 2 at dt 1 ms, not noise;
// it does not pin D (the ungoverned test below does).
#[test]
fn rocof_at_0_plus_is_dp_over_2h() {
    let dt = 1e-3;
    let (m, dp) = stepped(5.0, 3.0, 1.0, None, dt);
    let rocof = analog(&m, "dw") / dt;
    let want = -(dp / 100.0) / (2.0 * 8.0);
    println!("dP {dp}, rocof {rocof}, closed form {want}");
    assert!(dp > 20.0, "{dp}");
    assert!(
        (rocof - want).abs() < 1e-4 * want.abs(),
        "{rocof} vs {want}"
    );
}

#[test]
fn ungoverned_frequency_follows_the_first_order_closed_form() {
    let dt = 0.01;
    let (mut m, dp) = stepped(5.0, 3.0, 1.0, None, dt);
    let (h, d) = (8.0, 1.0);
    let mut worst = 0.0_f64;
    run(&mut m, dt, 60.0 - dt, |m, i| {
        let t = (i + 1) as f64 * dt;
        let want = -(dp / 100.0) / d * (1.0 - (-d * t / (2.0 * h)).exp());
        worst = worst.max((analog(m, "dw") - want).abs());
    });
    println!("worst |dw - closed form| {worst:e}");
    // measured 9.4e-16 pu: gate 2e-13, 1e-12 of the 0.2 pu final value
    assert!(worst < 2e-13, "{worst}");
}

/// A governor alone: `dw` from an input held at -0.01, rating 100 MW, r 0.05, tg 0.5, set point 100 MW, limits `p_max`.
fn lone_governor(p_max: f64) -> Model {
    Model::load(&format!(
        "version: 2
dt: 0.01
blocks: [
  {{id: u, type: input, params: {{tag: u, default: -0.01}}}},
  {{id: s, type: constant, params: {{value: 100}}}},
  {{id: g, type: governor, params: {{rating_mw: 100, r: 0.05, tg: 0.5, p_min: 0, p_max: {p_max}}}}},
  {{id: pm, type: output, params: {{tag: pm}}}},
]
wires: [{{from: u.out, to: g.dw}}, {{from: s.out, to: g.p_set}}, {{from: g.pm, to: pm.in}}]
"
    ))
    .unwrap()
}

#[test]
fn governor_lag_reaches_63_percent_at_tg() {
    let mut m = lone_governor(1000.0);
    assert_eq!(analog(&m, "pm"), 100.0);
    run(&mut m, 0.01, 0.5, |_, _| ());
    let rise = analog(&m, "pm") - 100.0;
    let want = 20.0 * (1.0 - (-1.0_f64).exp());
    println!("rise {rise}, closed form {want}");
    // measured 1.0e-8 MW (RK4 truncation)
    assert!((rise - want).abs() < 1e-7, "{rise} vs {want}");
    assert!((rise / 20.0 - 0.632).abs() < 1e-3);
}

#[test]
fn governor_saturates_at_p_max_and_recovers() {
    let mut m = lone_governor(110.0);
    run(&mut m, 0.01, 5.0, |_, _| ());
    assert_eq!(analog(&m, "pm"), 110.0, "saturated");
    m.apply_writes(&[("u".into(), Value::Analog(0.0))]); // target is now the 100 MW set point
    m.step(0.01);
    let pm = analog(&m, "pm");
    assert!(pm < 110.0 && pm > 109.0, "{pm}");
    run(&mut m, 0.01, 10.0, |_, _| ());
    near_100(analog(&m, "pm"));
}

fn near_100(x: f64) {
    assert!((x - 100.0).abs() < 1e-6, "{x}");
}

#[test]
fn droop_and_swing_bases_differ_when_rating_differs_from_base() {
    let (mut m, dp0) = stepped(5.0, 3.0, 0.0, Some(250.0), 0.01);
    run(&mut m, 0.01, 120.0, |_, _| ());
    let p0 = slack_mw(&grid(5.0, 3.0, 0.0, 0.0, None));
    let dp = analog(&m, SLACK_MW) - p0;
    let want = -(dp / 100.0) / (250.0 / (100.0 * 0.05));
    let dw = analog(&m, "dw");
    println!("first-step dP {dp0}, settled dP {dp}, dw {dw}, closed form {want}");
    // measured 3.0e-17 pu and 9.2e-14 MW: gates at 1e-12 relative
    assert!((dw - want).abs() < 1e-12 * want.abs(), "{dw} vs {want}");
    assert!((dp - dp0).abs() < 1e-12 * dp0.abs(), "{dp} vs {dp0}");
}

// ---- independent ODE references (Task 8) ---------------------------------------------------------------------------
// scipy `solve_ivp` (DOP853, rtol 1e-12) and python-control `forced_response`, from `tests/golden/gen_ode.py`, committed.

fn ode_ref(name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(format!(
        "{}/tests/golden/ode/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn series(j: &serde_json::Value) -> Vec<f64> {
    j.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

/// One block `ty` with `params` behind a unit step (a constant 1) or a unit ramp (an integrator of it), output tag `out`.
fn one_block(ty: &str, params: &str, ramp: bool) -> Model {
    let (src, wire) = match ramp {
        true => (
            ", {id: r, type: integrator, params: {k: 1}}",
            "{from: one.out, to: r.in}, {from: r.out, to: b.in},",
        ),
        false => ("", "{from: one.out, to: b.in},"),
    };
    Model::load(&format!(
        "version: 2\ndt: 0.01\nblocks: [{{id: one, type: constant, params: {{value: 1}}}}{src}, \
         {{id: b, type: {ty}, params: {{{params}}}}}, {{id: yo, type: output, params: {{tag: out}}}}]\n\
         wires: [{wire} {{from: b.out, to: yo.in}}]\n"
    ))
    .unwrap()
}

/// The largest |model - reference| over every 0.01 s sample to 10 s, the model's output being `tag` after `k` steps.
fn worst_vs(m: &mut Model, tag: &str, want: &[f64]) -> f64 {
    let mut worst = (analog(m, tag) - want[0]).abs();
    for w in &want[1..] {
        m.step(0.01);
        worst = worst.max((analog(m, tag) - w).abs());
    }
    worst
}

/// Measured worst error 4.0e-8 (pid, step: the derivative term's jump at t = 0; the others 2.6e-10 or less), gate 10x that,
/// inside the plan's 1e-6.
const E_BLOCK: f64 = 4e-7;

#[test]
fn signal_blocks_match_python_control() {
    let cases = [
        ("lag", "k: 2, t: 0.7"),
        ("lead_lag", "t1: 0.3, t2: 1.1"),
        (
            "pid",
            "kp: 1.5, ki: 0.8, kd: 0.4, tf: 0.2, min: -1000, max: 1000",
        ),
        ("integrator", "k: 1.5"),
    ];
    for (name, params) in cases {
        let r = ode_ref(name);
        assert_eq!(r["dt"].as_f64(), Some(0.01));
        assert!(r["tool"]
            .as_str()
            .unwrap()
            .starts_with("python-control 0.10.2"));
        for input in ["step", "ramp"] {
            let want = series(&r["y"][input]);
            assert_eq!(want.len(), 1001);
            let mut m = one_block(name, params, input == "ramp");
            let worst = worst_vs(&mut m, "out", &want);
            println!("{name} {input}: worst |y - python-control| {worst:e}");
            assert!(worst < E_BLOCK, "{name} {input}: {worst}");
        }
    }
}

/// Measured worst |dw| error 1.1e-11 pu (and 3.7e-8 MW on pm), gates 10x that, inside the plan's 1e-7 pu.
const E_SWING: f64 = 1.1e-10;
const E_SWING_PM: f64 = 4e-7;

#[test]
fn swing_governor_matches_scipy_dop853() {
    let r = ode_ref("swing_governor");
    let p = &r["params"];
    assert_eq!(
        (p["h"].as_f64(), p["d"].as_f64(), p["rating_mw"].as_f64()),
        (Some(8.0), Some(1.0), Some(200.0))
    );
    assert!(r["tool"]
        .as_str()
        .unwrap()
        .starts_with("python-control 0.10.2"));
    let (dw, pm) = (series(&r["y"]["dw"]), series(&r["y"]["pm"]));
    // the model's own load step reaches the slack as dP (the reference's 20 MW plus the change in losses); the system is
    // linear in dP (no limit binds), so the reference scales by dP / 20
    let (mut m, dp) = stepped(5.0, 3.0, 1.0, Some(200.0), 0.01);
    let s = dp / p["dp_mw"].as_f64().unwrap();
    let p0 = slack_mw(&grid(5.0, 3.0, 1.0, 0.0, None));
    let (mut worst_dw, mut worst_pm) = (0.0_f64, 0.0_f64);
    for k in 1..dw.len() {
        worst_dw = worst_dw.max((analog(&m, "dw") - s * dw[k]).abs());
        worst_pm = worst_pm.max((analog(&m, "pm") - p0 - s * pm[k]).abs());
        m.step(0.01);
    }
    println!("dP {dp}: worst |dw - scipy| {worst_dw:e}, worst |pm - scipy| {worst_pm:e} MW");
    assert!(worst_dw < E_SWING, "{worst_dw}");
    assert!(worst_pm < E_SWING_PM, "{worst_pm}");
}

// ---- WSCC 9-bus, generator 3 trip: settling frequency (Task 8) ------------------------------------------------------

/// `yaml` without the blocks whose id is in `ids` and the wires touching them (every list item starts at column 0).
fn without(yaml: &str, ids: &[&str]) -> String {
    let mut items: Vec<Vec<&str>> = vec![];
    for l in yaml.lines() {
        match l.starts_with("- ") || items.is_empty() {
            true => items.push(vec![l]),
            false => items.last_mut().unwrap().push(l),
        }
    }
    items
        .iter()
        .filter(|it| {
            let text = it.join("\n");
            !ids.iter()
                .any(|id| text.contains(&format!("id: {id}\n")) || text.contains(&format!("{id}.")))
        })
        .map(|it| it.join("\n"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

#[test]
fn wscc9_unit_3_trip_settles_near_59_66_hz() {
    // A. Birchfield, Texas A&M ECEN667 governors lecture (case wscc_9bus_IsoGov, a teaching slide; slide number and URL
    // not located, so the printed 59.66 Hz, 85 MW, 500/250 MVA and 5% are UNVERIFIED against the source): 85 MW lost, droop
    // governors on 500 and 250 MVA at 5%, no damping, settles at 59.66 Hz. The closed form is
    // dw = -(85/100) / (500/5 + 250/5) = -0.0056667, 60 (1 + dw) = 59.66.
    let base = without(IEEE9, &["gov_3", "pset_3"]);
    // each edit must change the text, or a fixture rename would silently run the wrong case
    let edit = |s: String, from: &str, to: &str| {
        assert!(s.contains(from), "fixture no longer contains {from:?}");
        s.replace(from, to)
    };
    let y = edit(base, "rating_mw: 250", "rating_mw: 500");
    let y = edit(y, "rating_mw: 300", "rating_mw: 250");
    let y = edit(y, "d: 1.0", "d: 0.0");
    let y = edit(y, "bias_mw_per_hz: 275", "bias_mw_per_hz: 275\n    ki: 0");
    let mut m = Model::load(&with_dt(&y, 0.05)).unwrap();
    run(&mut m, 0.05, 1.0, |_, _| ());
    let before = analog(&m, "freq.hz");
    let gen_mw = |m: &Model| -> f64 {
        (1..=3)
            .map(|n| analog(m, &format!("generator-1_bus-{n}.mw")))
            .sum()
    };
    let total_before = gen_mw(&m);
    m.apply_writes(&[("generator-1_bus-3.active".into(), Value::Binary(false))]);
    run(&mut m, 0.05, 59.0, |_, _| ());
    let hz = analog(&m, "freq.hz");
    let slide = 60.0 * (1.0 - 0.85 / 150.0);
    // known difference: the slide's hand calculation loses exactly 85 MW; the solved case also loses less in the network
    // once unit 3 is gone (the loads are fixed, so the governors make up 85 MW less the fall in losses)
    let loss_drop = total_before - gen_mw(&m);
    let with_losses = 60.0 * (1.0 - (85.0 - loss_drop) / 100.0 / 150.0);
    println!(
        "settled {hz} vs printed 59.66 (gap {:.4} Hz); slide closed form {slide}; with the {loss_drop:.4} MW change in losses {with_losses}",
        hz - 59.66
    );
    assert!((before - 60.0).abs() < 6e-11, "{before}");
    assert!((hz - 59.66).abs() < 0.005, "{hz}");
    // measured 0: gate 6e-11 Hz, 1e-12 of 60 Hz
    assert!((hz - with_losses).abs() < 6e-11, "{hz} vs {with_losses}");
}
