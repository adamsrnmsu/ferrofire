//! The solver against closed forms.

use emt::{feeder_ring, line, step_all, Circuit, Kind, Subsystem, GND};

const E: f64 = 10.0;

fn dc(rs: f64) -> Kind {
    Kind::Source {
        rs,
        amp: E,
        hz: 0.0,
    }
}

/// DC source behind `rs` on one node, `kind` from that node to ground with the given start state.
fn step_response(rs: f64, kind: Kind, start: (f64, f64), dt: f64) -> Subsystem {
    let mut c = Circuit::new(1, dt).unwrap();
    let k = c.add(0, GND, kind).unwrap();
    c.add(0, GND, dc(rs)).unwrap();
    c.set_state(k, start.0, start.1).unwrap();
    c.build().unwrap()
}

/// Run `n` steps; `pick` takes `(v, i)` of element 0. Checks `pick_n = last (1 - a^n)` to 1e-12 (relative to
/// `last`) and returns the largest distance from `last (1 - exp(-t / tau))`.
fn check_step(
    mut s: Subsystem,
    pick: fn((f64, f64)) -> f64,
    (last, a, tau): (f64, f64, f64),
    (dt, n): (f64, usize),
) -> f64 {
    let mut worst = 0.0f64;
    for k in 1..=n {
        s.step();
        let got = pick(s.state(0));
        let want = last * (1.0 - a.powi(k as i32));
        assert!((got - want).abs() <= 1e-12 * last, "n {k}: {got} {want}");
        let exact = last * (1.0 - (-(k as f64) * dt / tau).exp());
        worst = worst.max((got - exact).abs());
    }
    worst
}

/// Halving `dt` divides the error against the exponential by about 4.
fn check_second_order(err: impl Fn(f64, usize) -> f64) {
    let ratio = err(5e-5, 100) / err(2.5e-5, 200);
    assert!((3.8..4.2).contains(&ratio), "error ratio {ratio}");
}

#[test]
fn rc_step() {
    let (r, c) = (100.0, 1e-5);
    check_second_order(|dt, n| {
        let a = (2.0 * r * c - dt) / (2.0 * r * c + dt);
        let s = step_response(r, Kind::C(c), (0.0, E / r), dt);
        check_step(s, |x| x.0, (E, a, r * c), (dt, n))
    });
}

#[test]
fn rl_step() {
    let (r, l) = (100.0, 0.1);
    check_second_order(|dt, n| {
        let a = (2.0 * l - r * dt) / (2.0 * l + r * dt);
        let s = step_response(r, Kind::L(l), (E, 0.0), dt);
        check_step(s, |x| x.1, (E / r, a, l / r), (dt, n))
    });
}

#[test]
fn series_rl_step() {
    let (rs, r, l) = (1.0, 99.0, 0.1);
    let rt: f64 = rs + r;
    check_second_order(|dt, n| {
        let a = (2.0 * l - rt * dt) / (2.0 * l + rt * dt);
        let s = step_response(rs, Kind::Rl { r, l }, (E, 0.0), dt);
        check_step(s, |x| x.1, (E / rt, a, l / rt), (dt, n))
    });
}

const DT: f64 = 5e-5;

#[test]
fn ac_source_time_base() {
    let (rs, r, hz) = (1.0, 9.0, 60.0);
    let mut c = Circuit::new(1, DT).unwrap();
    c.add(0, GND, Kind::Source { rs, amp: E, hz }).unwrap();
    c.add(0, GND, Kind::R(r)).unwrap();
    let mut s = c.build().unwrap();
    for n in 0..=400 {
        s.step();
        let want = E * r / (r + rs) * (std::f64::consts::TAU * hz * n as f64 * DT).cos();
        assert!((s.voltages()[0] - want).abs() <= 1e-12, "n {n}");
    }
}
const Z: f64 = 400.0;

/// A source behind `rs`, a line of `m` steps, a load (`None` is open). Returns (source end, load end).
fn lined(rs: f64, load: Option<f64>, m: usize) -> [Subsystem; 2] {
    let (a, b) = line(Z, m as f64 * DT, DT).unwrap();
    let mut near = Circuit::new(1, DT).unwrap();
    near.add(0, GND, dc(rs)).unwrap();
    near.attach(0, a).unwrap();
    let mut far = Circuit::new(1, DT).unwrap();
    if let Some(r) = load {
        far.add(0, GND, Kind::R(r)).unwrap();
    }
    far.attach(0, b).unwrap();
    [near.build().unwrap(), far.build().unwrap()]
}

#[test]
fn matched_line_delays_half_the_source() {
    for m in [1, 7] {
        let mut s = lined(Z, Some(Z), m);
        for k in 0..6 * m {
            step_all(&mut s);
            let want = if k < m { 0.0 } else { E / 2.0 };
            let got = s[1].voltages()[0];
            assert!((got - want).abs() <= 1e-12, "m {m} step {k}: {got}");
            assert!((s[0].voltages()[0] - E / 2.0).abs() <= 1e-12);
        }
    }
}

/// `sum of q^j for j < terms`.
fn series(q: f64, terms: usize) -> f64 {
    (0..terms).map(|j| q.powi(j as i32)).sum()
}

/// Both ends against the lattice diagram. The order in the slice is reversed, so the result must not depend on it.
fn check_lattice(rs: f64, load: Option<f64>, m: usize) {
    let v1 = E * Z / (Z + rs);
    let gs = (rs - Z) / (rs + Z);
    let gl = load.map_or(1.0, |r| (r - Z) / (r + Z));
    let mut s = lined(rs, load, m);
    s.reverse();
    for k in 0..12 * m {
        step_all(&mut s);
        let far = v1 * (1.0 + gl) * series(gl * gs, (k + m) / (2 * m));
        let near = v1 + v1 * gl * (1.0 + gs) * series(gl * gs, k / (2 * m));
        let (got_far, got_near) = (s[0].voltages()[0], s[1].voltages()[0]);
        assert!((got_far - far).abs() <= 1e-9, "far m {m} step {k}");
        assert!((got_near - near).abs() <= 1e-9, "near m {m} step {k}");
    }
}

#[test]
fn line_reflections() {
    for m in [1, 7] {
        check_lattice(50.0, Some(1600.0), m);
        check_lattice(1000.0, Some(25.0), m);
        check_lattice(50.0, None, m);
    }
}

#[test]
fn feeder_ring_runs() {
    for (subsystems, nodes) in [(1, 1), (4, 25)] {
        let mut s = feeder_ring(subsystems, nodes, DT).unwrap();
        assert_eq!(s.len(), subsystems);
        let mut peak = 0.0f64;
        for _ in 0..2000 {
            step_all(&mut s);
            for v in s.iter().flat_map(|s| s.voltages()) {
                peak = peak.max(v.abs());
            }
        }
        assert!(peak > 0.1 && peak < 10.0, "peak {peak}");
    }
}

/// The feeders are identical, so a ring of any size behaves as one feeder whose line ends on itself. Build that one
/// from the constants of the spec.
#[test]
fn feeder_ring_matches_the_spec() {
    let n = 25;
    let mut c = Circuit::new(n, DT).unwrap();
    let source = Kind::Source {
        rs: 1.0,
        amp: 1.0,
        hz: 60.0,
    };
    c.add(0, GND, source).unwrap();
    for k in 0..n {
        c.add(k, GND, Kind::C(1e-6)).unwrap();
    }
    for k in 1..n {
        c.add(k - 1, k, Kind::Rl { r: 0.1, l: 1e-3 }).unwrap();
    }
    for k in [9, 19] {
        c.add(k, GND, Kind::R(1000.0)).unwrap();
    }
    let (a, b) = line(400.0, DT, DT).unwrap();
    c.attach(n - 1, a).unwrap();
    c.attach(0, b).unwrap();
    let mut want = c.build().unwrap();
    let mut ring = feeder_ring(3, n, DT).unwrap();
    for step in 0..500 {
        want.step();
        step_all(&mut ring);
        for s in &ring {
            for (got, want) in s.voltages().iter().zip(want.voltages()) {
                assert!((got - want).abs() <= 1e-12, "step {step}: {got} {want}");
            }
        }
    }
}

/// Stepping only feeder 0 ahead changes what the other feeders receive: the lines join different feeders.
#[test]
fn feeder_ring_lines_join_neighbours() {
    for other in [1, 2] {
        let run = |lead: bool| {
            let mut s = feeder_ring(3, 2, DT).unwrap();
            if lead {
                s[0].step();
            }
            s[other].step();
            s[other].step();
            s[other].voltages().to_vec()
        };
        assert_ne!(run(true), run(false), "feeder {other}");
    }
}

#[test]
fn singular_matrix_is_an_error() {
    // Two nodes joined by R, no path to ground.
    let mut c = Circuit::new(2, DT).unwrap();
    c.add(0, 1, Kind::R(1.0)).unwrap();
    assert_eq!(c.build().err().unwrap(), "singular matrix");
}

#[test]
fn bad_values_are_errors() {
    let mut c = Circuit::new(1, DT).unwrap();
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        for kind in [
            Kind::R(bad),
            Kind::L(bad),
            Kind::C(bad),
            Kind::Rl { r: bad, l: 1.0 },
            Kind::Rl { r: 1.0, l: bad },
            dc(bad),
        ] {
            assert!(c.add(0, GND, kind).is_err(), "{kind:?}");
        }
        assert!(Circuit::new(1, bad).is_err());
        assert!(line(bad, DT, DT).is_err());
        assert!(line(Z, DT, bad).is_err());
    }
    let amp = Kind::Source {
        rs: 1.0,
        amp: f64::NAN,
        hz: 0.0,
    };
    assert!(c.add(0, GND, amp).is_err());
    let k = c.add(0, GND, Kind::R(1.0)).unwrap();
    assert!(c.set_state(k, f64::NAN, 0.0).is_err());
    assert!(feeder_ring(0, 1, DT).is_err());
    assert!(feeder_ring(1, 0, DT).is_err());
}

#[test]
fn bad_delay_is_an_error() {
    for tau in [0.0, 0.5 * DT, 1.5 * DT, -DT, f64::NAN] {
        assert!(line(Z, tau, DT).is_err(), "{tau}");
    }
    // The quotient overflows to infinity.
    assert!(line(Z, 1e308, 1e-308).is_err());
}

#[test]
fn bad_connections_are_errors() {
    let mut c = Circuit::new(1, DT).unwrap();
    assert!(c.add(0, 1, Kind::R(1.0)).is_err());
    assert!(c.set_state(0, 0.0, 0.0).is_err());
    let (a, b) = line(Z, DT, DT).unwrap();
    assert!(c.attach(1, a).is_err());
    assert!(Circuit::new(1, 2.0 * DT).unwrap().attach(0, b).is_err());
}
