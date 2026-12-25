//! Islands: the solver keeps every island with a unit alive; unsplit models publish what they always did.
use ferrofire::model::{Model, Value};
use std::fmt::Write as _;

const IEEE9: &str = include_str!("../data/models/ieee9.yaml");
const WATERWAY: &str = include_str!("../data/models/waterway.yaml");
const LOCK: &str = include_str!("../data/models/lock-and-dam.yaml");

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

/// Per step, the FNV-1a hash of its text: one line per published tag, `{t:.3} {name} {value}` (full text is over the
/// pre-commit 1 MB limit, so the fixture keeps the hash of each step).
fn run(yaml: &str, seconds: f64, mut at: impl FnMut(&mut Model, f64)) -> String {
    let mut m = Model::load(yaml).unwrap();
    let dt = m.dt;
    let mut out = String::new();
    for k in 0..(seconds / dt).round() as usize {
        let t = k as f64 * dt;
        at(&mut m, t);
        m.step(dt);
        let mut step = String::new();
        for (name, v) in m.snapshot() {
            let v = match v {
                Value::Analog(x) => format!("{x}"),
                Value::Binary(b) => format!("{b}"),
            };
            writeln!(step, "{:.3} {name} {v}", t + dt).unwrap();
        }
        writeln!(out, "{:.3} {:016x}", t + dt, fnv(&step)).unwrap();
    }
    out
}

fn ieee9_events(m: &mut Model, t: f64) {
    if (t - 5.0).abs() < 1e-9 {
        m.apply_writes(&[("load-1_bus-5.mw".into(), Value::Analog(108.0))]);
    }
    if (t - 15.0).abs() < 1e-9 {
        m.apply_writes(&[("generator-1_bus-3.active".into(), Value::Binary(false))]);
    }
}

fn unsplit() -> [(&'static str, String); 3] {
    [
        ("ieee9", run(IEEE9, 30.0, ieee9_events)),
        ("waterway", run(WATERWAY, 30.0, |_, _| {})),
        ("lock-and-dam", run(LOCK, 30.0, |_, _| {})),
    ]
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/islands/unsplit")
        .join(format!("{name}.txt"))
}

#[test]
#[ignore = "manual recorder: run with --ignored to rewrite tests/fixtures/islands/unsplit"]
fn record_unsplit_fixtures() {
    for (name, text) in unsplit() {
        std::fs::write(fixture(name), text).unwrap();
    }
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: the hashes were recorded on Linux and the float bits differ here"
)]
#[test]
fn unsplit_models_publish_as_before() {
    for (name, text) in unsplit() {
        let want = std::fs::read_to_string(fixture(name)).unwrap();
        if text != want {
            let at = text.lines().zip(want.lines()).find(|(a, b)| a != b);
            panic!(
                "{name}: published bytes changed, first at step {:?}",
                at.map(|a| a.0)
            );
        }
    }
}

// ---- the solver keeps every island with a unit alive ---------------------------------------------------------------

use ferrofire::power::case::*;
use ferrofire::power::{pf, Islands, Power};

fn bus(i: f64, ty: f64, pd: f64, qd: f64) -> BusRow {
    [i, ty, pd, qd, 0.0, 0.0, 1.0, 1.0, 0.0, 13.8, 1.0, 1.1, 0.9]
}
fn unit(bus: f64, pg: f64, pmax: f64, qlim: f64) -> GenRow {
    let mut g = [0.0; 21];
    (g[GEN_BUS], g[PG], g[QMAX], g[QMIN], g[VG]) = (bus, pg, qlim, -qlim, 1.0);
    (g[GEN_STATUS], g[PMAX], g[PMIN]) = (1.0, pmax, 0.0);
    g
}
fn line(f: f64, t: f64) -> BranchRow {
    let mut b = [0.0; 17];
    (
        b[F_BUS],
        b[T_BUS],
        b[BR_R],
        b[BR_X],
        b[RATE_A],
        b[BR_STATUS],
    ) = (f, t, 0.01, 0.05, 100.0, 1.0);
    b
}

/// Buses 1-2 (slack at 1, 40 MW at 2) and 3-4 (unit at 3, 20 MW at 4), no tie: two islands with a unit each.
fn split() -> Case {
    Case {
        base_mva: 100.0,
        bus: vec![
            bus(1.0, REF, 0.0, 0.0),
            bus(2.0, PQ, 40.0, 10.0),
            bus(3.0, PV, 0.0, 0.0),
            bus(4.0, PQ, 20.0, 5.0),
        ],
        gen: vec![unit(1.0, 0.0, 100.0, 300.0), unit(3.0, 20.0, 50.0, 300.0)],
        branch: vec![line(1.0, 2.0), line(3.0, 4.0)],
        gencost: vec![],
        pmax_unset: vec![],
    }
}

fn deenergize() -> pf::Opts {
    pf::Opts {
        deenergize: true,
        ..Default::default()
    }
}

#[test]
fn two_islands_with_units_both_stay_energized() {
    let s = pf::runpf(&split(), &deenergize()).unwrap();
    assert!(s.success);
    assert!(s.case.bus.iter().all(|b| b[VM] > 0.9));
    assert_eq!(s.island, vec![1, 1, 2, 2]);
    // the island with more load (40 MW against 20) is number 1, whichever comes first
    let mut c = split();
    c.bus[1][PD] = 5.0;
    assert_eq!(
        pf::runpf(&c, &deenergize()).unwrap().island,
        vec![2, 2, 1, 1]
    );
}

#[test]
fn an_island_without_a_unit_is_dead() {
    let mut c = split();
    c.gen[1][GEN_STATUS] = 0.0;
    let s = pf::runpf(&c, &deenergize()).unwrap();
    assert!(s.success);
    assert_eq!(s.island, vec![1, 1, 0, 0]);
    for r in [2, 3] {
        assert_eq!((s.case.bus[r][VM], s.case.bus[r][VA]), (0.0, 0.0));
    }
    assert!(s.case.bus[1][VM] > 0.9);
}

#[test]
fn a_lone_energized_island_without_the_slack_takes_the_largest_unit_as_reference() {
    let mut c = split();
    c.gen[0][GEN_STATUS] = 0.0; // the slack's island has no unit left
    c.bus[3][BUS_TYPE] = PV;
    c.gen.push(unit(4.0, 10.0, 80.0, 300.0)); // bigger than the unit at bus 3 (pmax 50)
    let s = pf::runpf(&c, &deenergize()).unwrap();
    assert!(s.success);
    assert_eq!(s.island, vec![0, 0, 1, 1]);
    assert_eq!(s.case.bus[3][VA], 0.0);
    assert!(s.case.bus[2][VA] != 0.0);
}

#[test]
fn reference_is_the_largest_unit() {
    let mut c = split();
    c.bus[2][PD] = 10.0;
    c.bus[3][BUS_TYPE] = PV;
    c.gen = vec![
        unit(1.0, 0.0, 100.0, 300.0),
        unit(3.0, 25.0, 50.0, 300.0),
        unit(4.0, 10.0, 80.0, 300.0),
    ];
    let s = pf::runpf(&c, &deenergize()).unwrap();
    assert!(s.success);
    assert_eq!(s.island, vec![1, 1, 2, 2]);
    assert_eq!(s.case.bus[3][VA], 0.0);
    assert!(s.case.bus[2][VA] != 0.0);
}

#[test]
fn each_island_solves_as_if_alone() {
    let both = pf::runpf(&split(), &deenergize()).unwrap();
    let half = |buses: [usize; 2], gen: usize| {
        let c = split();
        Case {
            base_mva: 100.0,
            bus: buses.iter().map(|&b| c.bus[b]).collect(),
            gen: vec![c.gen[gen]],
            branch: vec![c.branch[gen]],
            gencost: vec![],
            pmax_unset: vec![],
        }
    };
    for (rows, gen) in [([0, 1], 0), ([2, 3], 1)] {
        let alone = pf::runpf(&half(rows, gen), &Default::default()).unwrap();
        for (k, &r) in rows.iter().enumerate() {
            for col in [VM, VA] {
                assert!((both.case.bus[r][col] - alone.case.bus[k][col]).abs() < 1e-12);
            }
        }
        assert!((both.case.gen[gen][PG] - alone.case.gen[0][PG]).abs() < 1e-12);
        assert!((both.case.branch[gen][PF] - alone.case.branch[0][PF]).abs() < 1e-12);
    }
}

#[test]
fn q_limits_hold_per_island() {
    let mut c = split();
    c.bus[3][BUS_TYPE] = PV;
    c.bus[3][QD] = 15.0;
    c.gen = vec![
        unit(1.0, 0.0, 100.0, 300.0),
        unit(3.0, 10.0, 80.0, 300.0),
        unit(4.0, 10.0, 50.0, 0.5),
    ];
    let o = pf::Opts {
        enforce_q_lims: true,
        ..deenergize()
    };
    let s = pf::runpf(&c, &o).unwrap();
    assert!(s.success && s.island == vec![1, 1, 2, 2]);
    assert!(
        (s.case.gen[2][QG] - 0.5).abs() < 1e-9,
        "{}",
        s.case.gen[2][QG]
    );
    assert!(s.case.gen[1][QG].abs() > 0.5 && s.case.gen[1][QG].abs() < 300.0);
}

fn tag(p: &Power, t: &str) -> f64 {
    p.get(p.tag_index(t).unwrap())
}

#[test]
fn a_failing_island_keeps_the_last_solution() {
    let mut p = Power::new(split(), Islands::Deenergize, false, &[], &[]).unwrap();
    assert!(!p.alert && p.n_islands() == 2);
    let before: Vec<f64> = (1..=4)
        .map(|i| tag(&p, &format!("bus-{i}.voltage")))
        .collect();
    let t = p.tag_index("bus-4.load_mw").unwrap();
    p.set(t, 1000.0); // 50x the unit at bus 3
    p.solve();
    assert!(p.alert);
    for (i, want) in before.iter().enumerate() {
        let v = tag(&p, &format!("bus-{}.voltage", i + 1));
        assert!(v.is_finite() && v == *want, "bus {}", i + 1);
        assert!(tag(&p, &format!("bus-{}.angle", i + 1)).is_finite());
    }
    p.set(t, 20.0);
    p.solve();
    assert!(!p.alert);
}

#[test]
fn fail_mode_is_unchanged() {
    let mut c = split();
    c.branch.push(line(2.0, 3.0)); // a tie: one island
    let mut p = Power::new(c, Islands::Fail, false, &[], &[]).unwrap();
    assert!(!p.alert && p.n_islands() == 1);
    assert!((0..4).all(|r| p.bus_island(r) == 1) && p.gen_island(1) == 1);
    let t = p.tag_index("branch-1_2-3.active").unwrap();
    p.set(t, 0.0);
    p.solve();
    assert!(p.alert, "islands: fail still raises bus-alert on a split");
    assert!(tag(&p, "bus-3.voltage") > 0.9);
    assert_eq!((p.bus_island(1), p.gen_island(1)), (1, 1));
}

#[test]
fn angle_offsets_shift_only_other_islands() {
    let mut p = Power::new(split(), Islands::Deenergize, false, &[], &[]).unwrap();
    let angles =
        |p: &Power| -> Vec<f64> { (1..=4).map(|i| tag(p, &format!("bus-{i}.angle"))).collect() };
    let a0 = angles(&p);
    assert_eq!((p.gen_island(0), p.gen_island(1)), (1, 2));
    p.set_gen_angle(1, 30.0);
    let a1 = angles(&p);
    assert_eq!((a1[0], a1[1]), (a0[0], a0[1]));
    assert!((a1[2] - a0[2] - 30.0).abs() < 1e-9 && (a1[3] - a0[3] - 30.0).abs() < 1e-9);
    p.solve(); // a re-solve keeps the offset without compounding it
    let a2 = angles(&p);
    assert!(a2.iter().zip(&a1).all(|(x, y)| (x - y).abs() < 1e-9));
    // island 2 rides on its unit's angle less island 1's: 30 - 10 = 20 now, so it drops by 10; island 1 stays put
    p.set_gen_angle(0, 10.0);
    p.solve();
    let a3 = angles(&p);
    assert!((a3[0] - a1[0]).abs() < 1e-9 && (a3[1] - a1[1]).abs() < 1e-9);
    assert!((a3[2] - a1[2] + 10.0).abs() < 1e-9 && (a3[3] - a1[3] + 10.0).abs() < 1e-9);
    // one island ignores every offset
    let mut c = split();
    c.branch.push(line(2.0, 3.0));
    let mut one = Power::new(c, Islands::Deenergize, false, &[], &[]).unwrap();
    let b0 = angles(&one);
    one.set_gen_angle(1, 30.0);
    one.solve();
    assert!(angles(&one)
        .iter()
        .zip(&b0)
        .all(|(x, y)| (x - y).abs() < 1e-9));
}

// ---- one frequency and one angle per island ------------------------------------------------------------------------

fn peek(m: &Model, name: &str) -> f64 {
    m.peek(name).unwrap_or_else(|| panic!("no symbol {name}"))
}

fn open_ties(m: &mut Model) {
    let w = |b: &str| (format!("{b}.active"), Value::Binary(false));
    m.apply_writes(&[w("branch-1_4-5"), w("branch-1_7-8")]);
}

/// ieee9 split at t = 1 s into {3,5,6,7} (unit 3, 190 MW of load) and {1,2,4,8,9} (units 1, 2, 125 MW).
fn split_run(yaml: &str, seconds: f64, mut each: impl FnMut(&Model)) -> Model {
    let mut m = Model::load(yaml).unwrap();
    for k in 0..(seconds / m.dt).round() as usize {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
        each(&m);
    }
    m
}

#[test]
fn split_islands_drift_apart() {
    let m = split_run(IEEE9, 5.0, |_| {});
    let (g1, g3) = (peek(&m, "gen_1.hz"), peek(&m, "gen_3.hz"));
    assert!(g3 < 59.9, "{g3}");
    assert!(g1 > 60.0, "{g1}");
    // island 1 is the most loaded one (unit 3, 190 MW), so the published system frequency is unit 3's
    assert_eq!(m.get("freq.hz"), Some(Value::Analog(g3)));
    let v: Vec<f64> = (1..=9)
        .map(|i| peek(&m, &format!("bus-{i}.voltage")))
        .collect();
    assert!(v.iter().all(|&x| x > 0.8), "{v:?}");
    let th = |g: &str| peek(&m, &format!("sf.th.{g}"));
    assert!(th("gen_3") < th("gen_1"), "the slow island lags in phase");
    // the angle state reaches the power case: the reference island (unit 3) keeps its angles and the
    // other island's buses swing by the phase gap
    let at_split = split_run(IEEE9, 1.1, |_| {});
    let moved = |b: usize| {
        let n = format!("bus-{b}.angle");
        peek(&m, &n) - peek(&at_split, &n)
    };
    let gap = th("gen_1") - th("gen_3");
    assert!((moved(1) - gap).abs() < 0.05 * gap, "{} vs {gap}", moved(1));
    assert!(
        moved(3).abs() < 1e-6 && moved(5).abs() < 1e-6,
        "{}",
        moved(3)
    );
}

#[test]
fn units_in_one_island_share_a_speed() {
    split_run(IEEE9, 5.0, |m| {
        assert_eq!(peek(m, "gen_1.dw"), peek(m, "gen_2.dw"));
        assert_eq!(peek(m, "sf.th.gen_1"), peek(m, "sf.th.gen_2"));
    });
}

/// The island sums (`isl_h`) follow the island split within one run: the sum is not kept from before the split.
#[test]
fn island_sums_follow_a_split_within_a_run() {
    let (h1, h2, h3) = (23.64, 6.4, 3.01);
    let near = |m: &Model, g: &str, want: f64| {
        let got = peek(m, &format!("{g}.isl_h"));
        assert!((got - want).abs() < 1e-12, "{g} {got} {want}");
    };
    let mut m = Model::load(IEEE9).unwrap();
    for k in 0..30 {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
        let (a, b) = if k < 10 {
            (h1 + h2 + h3, h1 + h2 + h3)
        } else {
            (h1 + h2, h3)
        };
        near(&m, "gen_1", a);
        near(&m, "gen_2", a);
        near(&m, "gen_3", if k < 10 { a } else { b });
    }
}

#[test]
fn governors_follow_their_own_island() {
    let m0 = Model::load(IEEE9).unwrap();
    let (p3, p1) = (peek(&m0, "gov_3.pm"), peek(&m0, "gov_1.pm"));
    let m = split_run(IEEE9, 5.0, |_| {});
    assert!(peek(&m, "gov_3.pm") > p3 + 1.0, "{}", peek(&m, "gov_3.pm"));
    assert!(peek(&m, "gov_1.pm") < p1 - 1.0, "{}", peek(&m, "gov_1.pm"));
}

#[test]
fn an_island_without_inertia_stays_finite() {
    let yaml = IEEE9.replace("h_s: 3.01", "h_s: 0.0");
    let mut m = Model::load(&yaml).unwrap();
    m.apply_writes(&[("load-1_bus-5.mw".into(), Value::Analog(120.0))]);
    let mut seen = 0.0_f64;
    for k in 0..200 {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
        for (n, v) in m.snapshot() {
            assert!(!matches!(v, Value::Analog(x) if !x.is_finite()), "{n}");
        }
        seen = seen.max(peek(&m, "gen_3.dw").abs());
    }
    assert!(seen > 1e-6, "the unit moved before the split: {seen}");
    assert!(peek(&m, "gen_3.dw").abs() < 1e-9 && peek(&m, "sf.th.gen_3").abs() < 1e-6);
    assert!(peek(&m, "gen_1.hz") > 59.0);
}

// ---- sync-check across open branches, reclosing ---------------------------------------------------------------------

fn write(m: &mut Model, name: &str, v: bool) {
    m.apply_writes(&[(name.into(), Value::Binary(v))]);
}

#[test]
fn sync_angle_grows_across_the_open_tie() {
    // a short step, so the slip (read at the end of a step) and the angle (its integral) agree to 1 % per step
    let mut m = Model::load(&IEEE9.replace("dt: 0.1", "dt: 0.01")).unwrap();
    let mut prev = None;
    let mut prev_slip = 0.0;
    for k in 0..100 {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
        let (a, slip) = (
            peek(&m, "breaker_4_5.sync_angle"),
            peek(&m, "breaker_4_5.sync_slip_hz"),
        );
        if k < 10 {
            assert_eq!((a, slip), (0.0, 0.0));
            assert_eq!(peek(&m, "line_4_5.sync_angle"), 0.0);
        }
        for b in [
            "breaker_1_4",
            "breaker_5_6",
            "breaker_3_6",
            "breaker_6_7",
            "breaker_8_9",
        ] {
            assert_eq!(peek(&m, &format!("{b}.sync_angle")), 0.0, "{b}");
            assert_eq!(peek(&m, &format!("{b}.sync_slip_hz")), 0.0, "{b}");
        }
        if k > 20 {
            let d: f64 = 180.0 - (180.0 - (a - prev.unwrap_or(0.0_f64))).rem_euclid(360.0);
            // d(sync_angle)/dt = 360 * slip, the slip averaged over the step
            let want = 360.0 * 0.5 * (slip + prev_slip) * m.dt;
            assert!(
                slip != 0.0 && (d - want).abs() < 0.01 * want.abs(),
                "{d} {want}"
            );
            // (the islands' static angle offset is part of `a`; its change is what the slip drives)
            assert_eq!(d.signum(), slip.signum());
        }
        prev = Some(a);
        prev_slip = slip;
    }
    assert!(peek(&m, "breaker_4_5.sync_angle").abs() > 1.0);
    // the same pair of buses is read by the line's own ports
    assert_eq!(
        peek(&m, "line_4_5.sync_angle"),
        peek(&m, "breaker_4_5.sync_angle")
    );
}

#[test]
fn sync_is_zero_toward_a_dead_island() {
    let mut m = Model::load(IEEE9).unwrap();
    write(&mut m, "generator-1_bus-3.active", false);
    open_ties(&mut m);
    for _ in 0..20 {
        m.step(m.dt);
    }
    assert_eq!(peek(&m, "bus-5.island"), 0.0);
    for p in ["sync_angle", "sync_slip_hz"] {
        assert_eq!(peek(&m, &format!("breaker_4_5.{p}")), 0.0);
        assert_eq!(peek(&m, &format!("line_7_8.{p}")), 0.0);
    }
}

#[test]
fn without_a_frequency_block_the_slip_is_zero() {
    let mut m = Model::load(&ring(4, false)).unwrap();
    write(&mut m, "branch-1_1-2.active", false);
    write(&mut m, "branch-1_3-4.active", false);
    (0..5).for_each(|_| m.step(0.1));
    assert_ne!(peek(&m, "bus-1.island"), peek(&m, "bus-3.island"));
    assert_eq!(peek(&m, "line_1.sync_slip_hz"), 0.0);
}

/// Open the ties at t = 1 s and close 4-5 once `|sync_angle|` first exceeds `at` degrees; returns the model, the last
/// sync angle seen before the close and the two islands' speeds and inertias then.
fn reclose(at: f64) -> (Model, f64, [f64; 4]) {
    let mut m = Model::load(IEEE9).unwrap();
    for k in 0..10 {
        let _ = k;
        m.step(m.dt);
    }
    open_ties(&mut m);
    for _ in 0..600 {
        m.step(m.dt);
        let a = peek(&m, "breaker_4_5.sync_angle");
        if a.abs() > at {
            let who = [
                peek(&m, "gen_3.dw"),
                peek(&m, "gen_1.dw"),
                peek(&m, "gen_3.hz"),
                peek(&m, "gen_1.hz"),
            ];
            write(&mut m, "branch-1_4-5.active", true);
            return (m, a, who);
        }
    }
    panic!("never reached {at} degrees");
}

#[test]
fn reclose_records_the_angle_and_merges() {
    let (mut m, last, [d3, d1, ..]) = reclose(30.0);
    assert!(last.abs() > 30.0);
    let tau = 0.2;
    // gen 3 has 3.01 s of inertia, gens 1 and 2 have 23.64 and 6.4 s
    let (h3, h1, h2) = (3.01, 23.64, 6.4);
    let mean = (h3 * d3 + (h1 + h2) * d1) / (h1 + h2 + h3);
    let spread = |m: &Model| {
        let dw: Vec<f64> = ["gen_1", "gen_2", "gen_3"]
            .iter()
            .map(|g| peek(m, &format!("{g}.dw")))
            .collect();
        (
            dw.iter().cloned().fold(f64::MIN, f64::max)
                - dw.iter().cloned().fold(f64::MAX, f64::min),
            dw[0],
        )
    };
    let gap = (d3 - d1).abs();
    m.step(m.dt);
    assert!((peek(&m, "breaker_4_5.close_angle") - last).abs() < 1e-9);
    // the gap closes as exp(-t / TAU): 5 TAU leaves 0.7 % of it (about 1e-4 pu here); 1e-6 needs ln(gap / 1e-6) TAU
    let dt = m.dt;
    let steps = |n: f64| (n * tau / dt).round() as usize - 1;
    (0..steps(5.0)).for_each(|_| m.step(dt));
    assert!(spread(&m).0 < 0.0068 * gap, "{} of {gap}", spread(&m).0);
    (0..steps(6.0)).for_each(|_| m.step(dt));
    let (sp, dw0) = spread(&m);
    assert!(sp < 1e-6, "{sp}");
    assert!((dw0 - mean).abs() < 1e-3, "{dw0} vs {mean}");
    assert_eq!(peek(&m, "breaker_4_5.sync_angle"), 0.0);
    assert!((peek(&m, "line_4_5.close_angle") - last).abs() < 1e-9);
}

#[test]
fn reclose_cycles_settle() {
    let mut m = Model::load(IEEE9).unwrap();
    for cycle in 0..10 {
        open_ties(&mut m);
        let mut seen = 0.0_f64;
        for _ in 0..(if cycle == 4 { 400 } else { 15 }) {
            m.step(m.dt);
            seen = seen.max(peek(&m, "breaker_4_5.sync_angle").abs());
            if cycle == 4 && seen > 170.0 {
                break;
            }
        }
        if cycle == 4 {
            assert!(seen > 170.0, "{seen}");
        }
        let dw = |m: &Model, g: &str| peek(m, &format!("{g}.dw"));
        // gen 3 is alone in its island, gens 1 and 2 share the other; inertias 3.01, 23.64 and 6.4 s
        let want =
            (3.01 * dw(&m, "gen_3") + (23.64 + 6.4) * dw(&m, "gen_1")) / (3.01 + 23.64 + 6.4);
        write(&mut m, "branch-1_4-5.active", true);
        write(&mut m, "branch-1_7-8.active", true);
        for k in 0..40 {
            m.step(m.dt);
            for (n, v) in m.snapshot() {
                assert!(!matches!(v, Value::Analog(x) if !x.is_finite()), "{n}");
            }
            if k == 0 {
                // the coupling conserves the inertia-weighted sum: right after the close it still reads the mean
                let w = (3.01 * dw(&m, "gen_3") + (23.64 + 6.4) * dw(&m, "gen_1"))
                    / (3.01 + 23.64 + 6.4);
                assert!((w - want).abs() < 1e-3, "cycle {cycle}: {w} vs {want}");
            }
            if k == 21 {
                // 11 TAU (TAU = 0.2 s) after the close
                let d: Vec<f64> = ["gen_1", "gen_2", "gen_3"]
                    .iter()
                    .map(|g| dw(&m, g))
                    .collect();
                assert!(
                    d.iter().all(|x| (x - d[0]).abs() < 1e-6),
                    "cycle {cycle}: {d:?}"
                );
            }
        }
    }
}

#[test]
fn sync_angle_wraps_and_sync_raw_stays_internal() {
    let mut m = Model::load(&IEEE9.replace("dt: 0.1", "dt: 0.01")).unwrap();
    m.step(m.dt);
    open_ties(&mut m);
    let (mut lo, mut hi, mut wrapped) = (0.0_f64, 0.0_f64, false);
    let mut prev = 0.0_f64;
    for _ in 0..3000 {
        m.step(m.dt);
        let a = peek(&m, "breaker_4_5.sync_angle");
        assert!(a > -180.0 && a <= 180.0, "{a}");
        // a jump of nearly 360 is the wrap, not a step of the angle
        wrapped |= (a - prev).abs() > 300.0;
        (lo, hi, prev) = (lo.min(a), hi.max(a), a);
    }
    assert!(wrapped && lo < -170.0 && hi > 170.0, "{lo} {hi}");
    // the raw angle is a helper of the latch, never published
    assert!(m.snapshot().iter().all(|(n, _)| !n.ends_with("sync_raw")));
}

#[test]
fn slip_is_the_frequency_gap_of_the_two_islands() {
    let mut m = Model::load(IEEE9).unwrap();
    m.step(m.dt);
    open_ties(&mut m);
    (0..20).for_each(|_| m.step(m.dt));
    let want = 60.0 * (peek(&m, "gen_1.dw") - peek(&m, "gen_3.dw"));
    assert!(want != 0.0);
    for b in ["breaker_4_5", "line_4_5"] {
        let got = peek(&m, &format!("{b}.sync_slip_hz"));
        assert!((got - want).abs() < 1e-9, "{b} {got} {want}");
    }
}

/// A ring of `n` buses, each with a 5 s unit and a load, and a `system_frequency` block when `sf`.
fn ring(n: usize, sf: bool) -> String {
    let mut y = String::from("version: 2\ndt: 0.1\nblocks:\n");
    for i in 1..=n {
        let ty = if i == 1 { "slack" } else { "pv" };
        y += &format!("- {{id: bus_{i}, type: bus, params: {{number: {i}, type: {ty}, base_kv: 345, vm: 1.0}}}}\n");
        y += &format!("- {{id: gen_{i}, type: generator, params: {{pg: 10, pmax: 100, pmin: 0, qmax: 100, qmin: -100, vg: 1.0, h_s: 5}}}}\n");
        y += &format!("- {{id: load_{i}, type: load, params: {{p_mw: 10, q_mvar: 2}}}}\n");
        y += &format!("- {{id: line_{i}, type: line, params: {{r: 0.01, x: 0.05, rate: 500}}}}\n");
    }
    if sf {
        y += "- {id: sf, type: system_frequency, params: {}}\n- {id: o, type: output, params: {tag: hz}}\n";
    }
    y += "wires:\n";
    for i in 1..=n {
        let j = i % n + 1;
        y += &format!(
            "- {{from: bus_{i}.t, to: gen_{i}.t}}\n- {{from: bus_{i}.t, to: load_{i}.t}}\n"
        );
        y += &format!(
            "- {{from: bus_{i}.t, to: line_{i}.a}}\n- {{from: line_{i}.b, to: bus_{j}.t}}\n"
        );
    }
    if sf {
        y += "- {from: sf.hz, to: o.in}\n";
    }
    y
}

#[test]
fn no_system_frequency_means_zero() {
    let mut m = Model::load(&ring(3, false)).unwrap();
    (0..10).for_each(|_| m.step(0.1));
    for g in ["gen_1", "gen_2", "gen_3"] {
        assert_eq!(
            (peek(&m, &format!("{g}.dw")), peek(&m, &format!("{g}.hz"))),
            (0.0, 0.0)
        );
        assert_eq!(peek(&m, &format!("{g}.island")), 1.0);
    }
}

#[test]
#[ignore = "wall-clock timing: too slow under coverage instrumentation in CI; run with cargo test --release -- --ignored"]
fn two_hundred_generators_step_fits() {
    let mut m = Model::load(&ring(200, false)).unwrap();
    let t = std::time::Instant::now();
    (0..50).for_each(|_| m.step(0.1));
    println!(
        "without the frequency block: {:?} per step",
        t.elapsed() / 50
    );
    let mut m = Model::load(&ring(200, true)).unwrap();
    let mut ms: Vec<f64> = (0..50)
        .map(|_| {
            let t = std::time::Instant::now();
            m.step(0.1);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    let (p50, max) = (ms[ms.len() / 2], ms[ms.len() - 1]);
    println!("two_hundred_generators_step_fits: p50 {p50:.2} ms, max {max:.2} ms");
    assert!(max < 10.0, "p50 {p50} ms, max {max} ms");
    assert!((peek(&m, "sf.hz") - 60.0).abs() < 0.5);
}

// ---- review fixes: a returning unit is continuous, the reference island is sticky ----------------------------------

/// An unsplit ieee9 under 120 MW at bus 5 loses a unit at 7 s and gets it back at 10 s: the shared frequency moves by
/// its usual ~0.12 Hz a step after the unit returns, whichever unit it is.
#[test]
fn a_unit_back_in_service_does_not_jump_the_frequency() {
    for unit in ["generator-1_bus-1", "generator-2_bus-2"] {
        let mut m = Model::load(IEEE9).unwrap();
        m.apply_writes(&[("load-1_bus-5.mw".into(), Value::Analog(120.0))]);
        let (mut last, mut worst) = (60.0, 0.0_f64);
        for k in 0..200 {
            let t = k as f64 * m.dt;
            if (t - 7.0).abs() < 1e-9 || (t - 10.0).abs() < 1e-9 {
                write(&mut m, &format!("{unit}.active"), t > 8.0);
            }
            m.step(m.dt);
            let hz = peek(&m, "freq.hz");
            if t > 9.5 {
                worst = worst.max((hz - last).abs()); // the trip itself is a real 0.28 Hz drop
            }
            last = hz;
        }
        assert!(worst < 0.2, "{unit}: frequency stepped by {worst} Hz");
    }
}

/// Moving load between the two islands does not renumber them: the system frequency stays the reference island's.
#[test]
fn the_reference_island_stays_island_one_as_the_load_moves() {
    let mut m = split_run(IEEE9, 2.0, |_| {});
    assert!(peek(&m, "gen_3.island") == 1.0);
    m.apply_writes(&[("load-1_bus-5.mw".into(), Value::Analog(10.0))]);
    m.step(m.dt);
    assert_eq!(peek(&m, "gen_3.island"), 1.0);
    assert_eq!(m.get("freq.hz"), Some(Value::Analog(peek(&m, "gen_3.hz"))));
}

#[test]
fn a_preferred_island_stays_first_while_it_is_energized() {
    let mut c = split();
    c.bus[3][PD] = 5.0; // island {3, 4} is the lighter one now
    let heavy = pf::runpf(&c, &deenergize()).unwrap();
    assert_eq!(heavy.island, vec![1, 1, 2, 2]);
    let keep = pf::Opts {
        prefer: Some(2),
        ..deenergize()
    };
    assert_eq!(pf::runpf(&c, &keep).unwrap().island, vec![2, 2, 1, 1]);
    c.gen[1][GEN_STATUS] = 0.0; // its unit is gone: the preference lapses
    assert_eq!(pf::runpf(&c, &keep).unwrap().island, vec![1, 1, 0, 0]);
}

// ---- writes to a generator's mw ----------------------------------------------------------------------------------

#[test]
fn slack_generator_mw_write_is_refused() {
    let mut m = Model::load(IEEE9).unwrap();
    let tag = "generator-1_bus-1.mw";
    let want =
        format!("`{tag}` is read-only: slack generator, its output is the power-flow balance");
    assert_eq!(m.write_refusal(tag).as_deref(), Some(want.as_str()));
    assert!(!m.writable(tag) && m.write_spec(tag).is_none());
    assert_eq!(
        m.apply_writes(&[(tag.into(), Value::Analog(10.0))]),
        vec![tag.to_string()]
    );
    m.step(m.dt);
    assert!(matches!(m.get(tag), Some(Value::Analog(x)) if x != 10.0));
}

/// A unit that is only the reference of an island while split keeps an accepted-but-overridden mw: refusal does not
/// depend on run-time state (docs/studio.md, "Power ports and islands").
#[test]
fn promoted_island_reference_mw_write_is_acked_then_overridden() {
    let yaml = IEEE9.replace("- from: gov_3.pm\n  to: gen_3.p_set\n", "");
    let mut m = Model::load(&yaml).unwrap();
    let tag = "generator-1_bus-3.mw";
    assert!(m.write_refusal(tag).is_none() && m.writable(tag));
    for k in 0..20 {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
    }
    // unit 3 now carries island {3,5,6,7} alone (190 MW of load): the solver sets its output
    assert!(m
        .apply_writes(&[(tag.into(), Value::Analog(50.0))])
        .is_empty());
    m.step(m.dt);
    assert!(matches!(m.get(tag), Some(Value::Analog(x)) if x > 100.0));
}

/// A unit alone in its island overspeeds and its governor backs it off; once the grid is whole again and the 7-8 tie is
/// opened and closed, the warm start across that tie sits ~35 degrees apart and Newton diverged from it, for good: the
/// failed solve kept the last solution, so every later tick started from the same bad point.
#[test]
fn a_tie_closed_after_a_split_and_merge_still_converges_every_tick() {
    let mut m = Model::load(IEEE9).unwrap();
    for _ in 0..31 {
        m.step(m.dt);
    }
    for (tag, on) in [
        ("bus-6.active", false),
        ("bus-6.active", true),
        ("branch-1_7-8.active", false),
        ("branch-1_7-8.active", true),
    ] {
        write(&mut m, tag, on);
        m.step(m.dt);
        assert!(m.converged(), "{tag} = {on}");
    }
    for k in 0..30 {
        m.step(m.dt);
        assert!(m.converged(), "tick {k} after the 7-8 tie closed");
    }
}
