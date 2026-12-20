//! `modes:` on model input tags (named values) and the `lines:` transport primitive.
use ferrofire::model::{Model, Value};

fn load(input: &str) -> Result<Model, String> {
    Model::load(&format!(
        "version: 1\ndt: 0.1\ninputs:\n  f: {input}\nstates:\n  x: {{ode: \"f\", init: 0}}\noutputs:\n  x: {{type: analog}}\n"
    ))
}

fn err(input: &str) -> String {
    load(input).err().expect("must be refused")
}

const OK: &str = "{type: analog, modes: [ok, stuck, fail_high]}";

#[test]
fn modes_load_rules() {
    assert!(load(OK).is_ok());
    let names = |n: usize| {
        let v: Vec<String> = (0..n).map(|i| format!("m{i}")).collect();
        format!("{{type: analog, modes: [{}]}}", v.join(", "))
    };
    assert!(load(&names(2)).is_ok() && load(&names(16)).is_ok());
    for (case, want) in [
        (
            "{type: analog, modes: [ok]}".to_string(),
            "2 to 16 names, found 1",
        ),
        (names(17), "2 to 16 names, found 17"),
        ("{type: analog, modes: [Ok, b]}".into(), "name `Ok`"),
        ("{type: analog, modes: [ok, 1a]}".into(), "name `1a`"),
        ("{type: analog, modes: [ok, a-b]}".into(), "name `a-b`"),
        ("{type: analog, modes: [ok, \"\"]}".into(), "name ``"),
        (
            "{type: analog, modes: [ok, ok]}".into(),
            "`ok` appears twice",
        ),
        (
            "{type: analog, bool: true, modes: [ok, b]}".into(),
            "analog input",
        ),
        ("{type: binary, modes: [ok, b]}".into(), "analog input"),
    ] {
        let e = err(&case);
        assert!(e.contains(want) && e.contains("input `f`"), "{case}: {e}");
    }
    assert!(load("{type: analog, modes: [a_1, b2]}").is_ok());
    assert!(load("{type: analog, default: 1, modes: [ok, b]}").is_ok());
    for d in ["7", "-1", "0.5", "2"] {
        let e = err(&format!("{{type: analog, default: {d}, modes: [ok, b]}}"));
        assert!(
            e.contains("default") && e.contains("input `f`") && e.contains("0..1"),
            "{d}: {e}"
        );
    }
}

#[test]
fn modes_set_range() {
    let m = load(OK).unwrap();
    let s = m.write_spec("f").unwrap();
    assert_eq!((s.min, s.max), (0.0, 2.0));
    assert!(load("{type: analog, min: 0, max: 2, modes: [ok, a, b]}").is_ok());
    assert!(err("{type: analog, max: 3, modes: [ok, a, b]}").contains("0..2"));
    assert!(err("{type: analog, min: 1, modes: [ok, a, b]}").contains("0..2"));
    assert!(err("{type: analog, min: 0, max: 1, modes: [ok, a, b]}").contains("0..2"));
}

#[test]
fn modes_write_range() {
    let m = load(OK).unwrap();
    let s = m.write_spec("f").unwrap();
    let w = |x: f64| s.check("f", Value::Analog(x));
    assert!(w(0.0).is_ok() && w(2.0).is_ok() && w(1.4).is_ok() && w(2.4).is_err());
    assert!(w(3.0).unwrap_err().contains("above its max 2"));
    assert!(w(-1.0).unwrap_err().contains("below its min 0"));
    assert!(w(f64::NAN).unwrap_err().contains("not a number"));
    assert_eq!(m.input_modes("f").unwrap(), ["ok", "stuck", "fail_high"]);
    assert!(m.input_modes("x").is_none() && m.input_modes("nope").is_none());
}

#[test]
fn no_modes_changes_nothing() {
    let m = load("{type: analog, min: 0, max: 5}").unwrap();
    assert!(m.input_modes("f").is_none());
    let s = m.write_spec("f").unwrap();
    assert!(s.check("f", Value::Analog(5.0)).is_ok());
    let m = load("{type: analog}").unwrap();
    assert!(m
        .write_spec("f")
        .unwrap()
        .check("f", Value::Analog(f64::NAN))
        .is_ok());
}

#[test]
fn nan_is_refused_only_for_mode_tags() {
    let m = load("{type: analog, min: 0, max: 5}").unwrap();
    let s = m.write_spec("f").unwrap();
    assert!(s.check("f", Value::Analog(f64::NAN)).is_ok());
    let m = load(OK).unwrap();
    assert!(m
        .write_spec("f")
        .unwrap()
        .check("f", Value::Analog(f64::NAN))
        .is_err());
}

// ---- lines: -------------------------------------------------------------------------------------------------------

/// A line `q` over `travel' = v` (an input), put by the input `f`; `extra` is more `lines:` keys.
fn belt(dt: f64, length: f64, extra: &str) -> Model {
    Model::load(&format!(
        "version: 1\ndt: {dt}\ninputs:\n  f: {{type: analog}}\n  v: {{type: analog}}\nstates:\n  travel: {{ode: \"v\", init: 0}}\n\
         lines:\n  q: {{coord: travel, length: {length}, put: \"f\"{extra}}}\noutputs:\n  travel: {{type: analog}}\n"
    ))
    .unwrap()
}

fn set(m: &mut Model, f: f64, v: f64) {
    let w = [
        ("f".into(), Value::Analog(f)),
        ("v".into(), Value::Analog(v)),
    ];
    assert!(m.apply_writes(&w).is_empty());
}

fn p(m: &Model, name: &str) -> f64 {
    m.peek(name).unwrap()
}

/// Time at the end of the step in which `q.exit` first reads 1, putting one item on at the first step.
fn exit_time(m: &mut Model, speed: &dyn Fn(f64) -> f64) -> f64 {
    for n in 0..200_000 {
        set(m, (n == 0) as u8 as f64, speed(m.time));
        m.step(m.dt);
        if p(m, "q.exit") == 1.0 {
            return m.time;
        }
    }
    panic!("never left");
}

#[test]
fn exit_time_constant_speed() {
    let mut m = belt(0.01, 10.0, "");
    let t = exit_time(&mut m, &|_| 2.0);
    assert!((5.0 - 1e-9..=5.01 + 1e-9).contains(&t), "{t}");
    assert_eq!(p(&m, "q.out"), 1.0);
    assert_eq!(p(&m, "q.on"), 0.0);
}

/// Speed follows a ramp of rate 1 to 2 (a `toward` state), travel integrates it.
fn ramp(length: f64) -> Model {
    Model::load(&format!(
        "version: 1\ndt: 0.01\ninputs:\n  f: {{type: analog}}\n  v: {{type: analog}}\nstates:\n  sp: {{toward: {{target: 2, rate: 1}}, init: 0}}\n  travel: {{ode: sp, init: 0}}\n\
         lines:\n  q: {{coord: travel, length: {length}, put: f}}\noutputs:\n  travel: {{type: analog}}\n"
    ))
    .unwrap()
}

#[test]
fn exit_time_ramp() {
    // a = 1, vmax = 2: the ramp covers vmax^2 / 2a = 2 in 2 s. L = 1 is inside it: t = sqrt(2 L / a); L = 10 is past
    // it: t = vmax / 2a + L / vmax. (The plan's `sqrt(2 L a / vmax)` is dimensionally wrong; these are the kinematics.)
    // The speed state lags the instant by one step, so the exit is late by up to about two steps and never early.
    for (length, ideal) in [(1.0, 2f64.sqrt()), (10.0, 1.0 + 5.0)] {
        let mut m = ramp(length);
        let t = exit_time(&mut m, &|_| 0.0);
        assert!(
            (ideal - 1e-9..=ideal + 0.02 + 1e-9).contains(&t),
            "L {length}: {t} vs {ideal}"
        );
    }
}

#[test]
fn stop_delays_exit_by_stop_time() {
    let stop = 3.0;
    let mut m = belt(0.01, 10.0, "");
    let t = exit_time(&mut m, &|t| {
        if (1.0..1.0 + stop).contains(&t) {
            0.0
        } else {
            2.0
        }
    });
    assert!((5.0 + stop - 0.02..=5.0 + stop + 0.03).contains(&t), "{t}");
}

#[test]
fn speed_doubling_halves_remaining_time() {
    // 4 s at 1 covers 4 of 10; the remaining 6 at 2 take 3 s: it leaves at 7 s
    let mut m = belt(0.01, 10.0, "");
    let t = exit_time(&mut m, &|t| if t < 4.0 { 1.0 } else { 2.0 });
    assert!((7.0 - 0.02..=7.0 + 0.03).contains(&t), "{t}");
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = (self.0)
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[test]
fn fifo_matches_oracle() {
    let (length, cap, pitch, window) = (5.0, 8usize, 0.625, 0.7);
    let extra = format!(", capacity: {cap}, pitch: {pitch}, window: {window}");
    let mut m = belt(0.1, length, &extra);
    let mut r = Lcg(7);
    let (mut items, mut seen, mut prev) = (Vec::<f64>::new(), 0.0f64, false);
    let (mut n_in, mut n_out, mut rej) = (0.0, 0.0, 0.0);
    let mut high = false;
    for step in 0..5000 {
        if r.next() < 0.4 {
            high = !high;
        }
        let speed = if r.next() < 0.2 { 0.0 } else { r.next() * 6.0 };
        set(&mut m, high as u8 as f64, speed);
        let d0 = seen.max(p(&m, "travel"));
        m.step(0.1);
        let d1 = d0.max(p(&m, "travel"));
        seen = d1;
        let rise = high && !prev;
        prev = high;
        if rise {
            if items.len() < cap && items.last().is_none_or(|&n| d0 - n >= pitch) {
                items.push(d0);
                n_in += 1.0;
            } else {
                rej += 1.0;
            }
        }
        let mut exit = 0.0;
        while items.first().is_some_and(|&s| d1 - s >= length) {
            items.remove(0);
            n_out += 1.0;
            exit = 1.0;
        }
        let eye = items.iter().any(|&s| d1 - s >= length - window) as u8 as f64;
        let got = ["in", "out", "on", "eye", "exit", "rejected"].map(|f| p(&m, &format!("q.{f}")));
        assert_eq!(
            got,
            [n_in, n_out, items.len() as f64, eye, exit, rej],
            "step {step}"
        );
        assert_eq!(n_in - n_out, p(&m, "q.on"));
        assert!(p(&m, "q.on") <= cap as f64);
    }
    assert!(
        n_in > 100.0 && rej > 0.0 && n_out > 100.0,
        "{n_in} {rej} {n_out}"
    );
}

#[test]
fn full_line_blocks_and_counts_rejected() {
    let mut m = belt(0.1, 100.0, ", capacity: 2, pitch: 0.001");
    let mut blocked = vec![];
    for n in 0..6 {
        set(&mut m, (n % 2 == 0) as u8 as f64, 1.0); // rises at steps 0, 2, 4
        m.step(0.1);
        blocked.push(p(&m, "q.blocked"));
    }
    assert_eq!(blocked, [0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let got = (p(&m, "q.in"), p(&m, "q.on"), p(&m, "q.rejected"));
    assert_eq!(got, (2.0, 2.0, 1.0));
}

#[test]
fn pitch_refuses_close_put() {
    let mut m = belt(0.1, 100.0, ", pitch: 1");
    for n in 0..30 {
        set(&mut m, (n % 2 == 0) as u8 as f64, 1.0); // a rise every 0.2 distance
        m.step(0.1);
    }
    // 15 rises; accepted at distance 0, then each time the newest is >= 1 behind
    let (n_in, rej) = (p(&m, "q.in"), p(&m, "q.rejected"));
    assert_eq!(n_in + rej, 15.0);
    assert!((2.0..=4.0).contains(&n_in) && rej > 0.0, "{n_in} {rej}");
}

#[test]
fn falling_or_nan_coord_changes_nothing() {
    let mut m = belt(0.1, 10.0, "");
    set(&mut m, 1.0, 5.0);
    m.step(0.1);
    set(&mut m, 0.0, 5.0);
    m.step(0.1); // travel 1.0, one item on, nothing out
    for _ in 0..50 {
        set(&mut m, 1.0, -5.0); // travel falls: nothing exits, a put starts at the held maximum
        m.step(0.1);
        set(&mut m, 0.0, -5.0);
        m.step(0.1);
    }
    assert_eq!((p(&m, "q.out"), p(&m, "q.exit")), (0.0, 0.0));
    assert!(p(&m, "travel") < 0.0);
    let mut m = Model::load(
        "version: 1\ndt: 0.1\ninputs:\n  f: {type: analog}\nstates:\n  travel: {ode: \"sqrt(0-1)\", init: 0}\n\
         lines:\n  q: {coord: travel, length: 1, put: f}\noutputs:\n  travel: {type: analog}\n",
    )
    .unwrap();
    m.apply_writes(&[("f".into(), Value::Analog(1.0))]);
    for _ in 0..10 {
        m.step(0.1);
    }
    assert!(p(&m, "travel").is_nan());
    assert_eq!(
        (p(&m, "q.in"), p(&m, "q.on"), p(&m, "q.out")),
        (1.0, 1.0, 0.0)
    );
}

fn bits(m: &Model) -> Vec<(String, u64)> {
    let mut s: Vec<_> = (m.snapshot().into_iter())
        .map(|(k, v)| match v {
            Value::Analog(x) => (k.to_string(), x.to_bits()),
            Value::Binary(b) => (k.to_string(), b as u64),
        })
        .collect();
    s.sort();
    s
}

#[test]
fn bit_identical_runs() {
    let run = || {
        let mut m = belt(0.1, 5.0, ", capacity: 8");
        let mut r = Lcg(3);
        for _ in 0..1000 {
            set(&mut m, (r.next() < 0.5) as u8 as f64, r.next() * 3.0);
            m.step(0.1);
        }
        (bits(&m), p(&m, "q.in"), p(&m, "q.out"))
    };
    let (a, b) = (run(), run());
    assert!(a.1 > 50.0 && a.2 > 10.0);
    assert_eq!(a, b);
}

#[test]
fn no_lines_section_same_tags_and_100_steps() {
    // taken from this template at the base commit dac4bcd6, before `lines:` existed: 6 published values, FNV-1a of
    // their sorted names and bit patterns after 100 steps
    let mut m = Model::load(include_str!(
        "../data/templates/quadruple-tank/quadruple-tank.yaml"
    ))
    .unwrap();
    for _ in 0..100 {
        m.step(m.dt);
    }
    let all = bits(&m);
    let mut h = 0xcbf29ce484222325u64;
    for (k, v) in &all {
        for b in k.bytes().chain(v.to_le_bytes()) {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    assert_eq!((all.len(), h), (6, 0x16231437ebdb3e2f));
}

fn line_err(extra: &str, coord: &str) -> String {
    Model::load(&format!(
        "version: 1\ndt: 0.1\nstates:\n  travel: {{ode: \"1\", init: 0}}\nlines:\n  q: {{coord: {coord}, put: \"1\"{extra}}}\n"
    ))
    .err()
    .expect("must be refused")
}

#[test]
fn load_errors() {
    let e = |extra: &str| line_err(&format!(", {extra}"), "travel");
    assert!(e("length: 0").contains("line `q`: length must be a number > 0"));
    assert!(e("length: -1").contains("length must be"));
    assert!(e("length: .nan").contains("length must be"));
    assert!(e("length: 1, capacity: 0").contains("capacity must be 1 to 4096, found 0"));
    assert!(e("length: 1, capacity: 4097").contains("found 4097"));
    assert!(e("length: 1, pitch: 0").contains("pitch must be"));
    assert!(e("length: 1, window: -1").contains("window must be"));
    let k = e("capacty: 1");
    assert!(k.contains("capacty") && k.contains("capacity"), "{k}");
    let c = line_err(", length: 1", "travle");
    assert!(
        c.contains("coord `travle` is not a state (did you mean `travel`?)"),
        "{c}"
    );
    let c = line_err(", length: 1", "f");
    assert!(
        c.contains("is not a state") && !c.contains("did you mean"),
        "{c}"
    );
    for ok in ["capacity: 1", "capacity: 4096"] {
        let y = format!(
            "version: 1\ndt: 0.1\nstates:\n  travel: {{ode: \"1\", init: 0}}\nlines:\n  q: {{coord: travel, put: \"1\", length: 1, {ok}}}\n"
        );
        assert!(Model::load(&y).is_ok());
    }
}
