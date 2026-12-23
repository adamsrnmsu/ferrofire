//! Engine verification (spec: docs/superpowers/specs/2026-11-28-verification-design.md, settled call 10): every shipped
//! model stays finite under seeded random writes, a NaN output is held on the wire as `docs/datagram-v1.md` says, the
//! expression corners follow the rules `docs/studio.md` ("Expressions") states, and a published number survives
//! format and parse bit for bit.
use ferrofire::bennu::{
    first_shared, fmt_value, handle, parse_value, snapshot_msg, tick_and_publish, Meta, Shared,
    Target,
};
use ferrofire::model::{Held, Model, Value};
use ferrofire::transport::Publisher;
use std::sync::{Arc, Mutex};

/// xorshift64*: a seeded generator, so a failure repeats.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn load(name: &str) -> Model {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/models");
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    Model::load_in(&text, Some(&dir)).unwrap()
}

/// Review Focus 4. Writes go to a random writable tag every 5th step, within its declared limits (an unbounded side is cut
/// to +-100, the scale of every model's own units: MW, m, fractions).
#[test]
fn shipped_models_stay_finite_under_random_writes() {
    for (name, seed) in [
        ("ieee9.yaml", 1),
        ("lock-and-dam.yaml", 2),
        ("pump-station.yaml", 3),
        ("waterway.yaml", 4),
    ] {
        let mut m = load(name);
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
        let tags: Vec<(String, _)> = m
            .tags()
            .filter(|(t, _)| m.writable(t))
            .map(|(t, k)| (t.to_string(), k))
            .collect();
        assert!(!tags.is_empty(), "{name}: nothing writable");
        for step in 0..2000 {
            if step % 5 == 0 {
                let (t, _) = &tags[rng.next() as usize % tags.len()];
                let spec = m.write_spec(t).unwrap();
                let (lo, hi) = (spec.min.max(-100.0), spec.max.min(100.0));
                let v = match m.get(t).unwrap() {
                    Value::Binary(_) => Value::Binary(rng.next() & 1 == 1),
                    Value::Analog(_) => Value::Analog(lo + (hi - lo) * rng.unit()),
                };
                assert!(
                    m.apply_writes(&[(t.clone(), v)]).is_empty(),
                    "{name}: {t} refused {v:?}"
                );
            }
            let dt = m.dt;
            m.step(dt);
            for (t, v) in m.snapshot() {
                if let Value::Analog(x) = v {
                    assert!(x.is_finite(), "{name}: {t} = {x} at step {step}");
                }
            }
        }
    }
}

/// A version 1 model with one expression output, `expr`.
fn one_output(expr: &str) -> Model {
    Model::load(&format!(
        "version: 1\ndt: 0.1\noutputs:\n  y: {{type: analog, expr: \"{expr}\"}}\n"
    ))
    .unwrap()
}
fn y(expr: &str) -> f64 {
    match one_output(expr).get("y") {
        Some(Value::Analog(x)) => x,
        v => panic!("{expr}: {v:?}"),
    }
}

/// What datagram-v1.md says about a value that is not finite; the test and the doc must agree word for word.
const NOT_FINITE_RULE: &str =
    "A NaN or infinite analog is not published. The last finite value of that tag is sent in its place";

#[derive(Clone, Default)]
struct Sent(Arc<Mutex<Vec<String>>>);
impl Publisher for Sent {
    fn publish(&self, msg: &str) {
        self.0.lock().unwrap().push(msg.into());
    }
    fn describe(&self) -> String {
        String::new()
    }
}

/// `y` follows the input `u`, and is `bad` while `u` is over 100.
fn holding_model(bad: &str) -> Model {
    Model::load(&format!(
        "version: 1\ndt: 0.1\ninputs:\n  u: {{type: analog, default: 0}}\noutputs:\n  y: {{type: analog, expr: \"u > 100 ? {bad} : u\"}}\n"
    ))
    .unwrap()
}

#[test]
fn a_value_that_is_not_finite_publishes_the_last_finite_one() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/datagram-v1.md"))
        .unwrap();
    assert!(
        doc.contains(NOT_FINITE_RULE),
        "docs/datagram-v1.md lost its NaN/inf sentence"
    );
    for bad in ["0/0", "1/0", "-1/0"] {
        let mut m = holding_model(bad);
        let meta = Meta::of(&m);
        let sent = Sent::default();
        let targets = [Target::all(Box::new(sent.clone()))];
        let (sh, mut snap) = (Mutex::new(Shared::default()), vec![]);
        // (write, what goes out): bad before any good value, good, bad, bad, good again
        for (k, (u, want)) in [(200, 0), (7, 7), (200, 7), (300, 7), (3, 3), (200, 3)]
            .into_iter()
            .enumerate()
        {
            // `u` is an input only, so it goes to the engine's queue as a HELICS subscription would
            let write = ("u".to_string(), Value::Analog(f64::from(u)));
            sh.lock().unwrap().queue.push(write);
            tick_and_publish(&mut m, &sh, &targets, &mut snap, k as u64, 1);
            assert_eq!(
                sent.0.lock().unwrap().last().unwrap(),
                &format!("y:{want},"),
                "{bad}, step {k}"
            );
            assert_eq!(
                handle(b"READ=y\0", &meta, &sh),
                format!("ACK={want}\0").into_bytes(),
                "{bad}, step {k}"
            );
            // the model itself keeps the truth, and `held_value` gives a direct publisher the same answer
            let Some(Value::Analog(x)) = m.get("y") else {
                panic!("y")
            };
            assert_eq!(x.is_finite(), u < 100, "{bad}, step {k}");
            assert_eq!(
                m.held_value("y", m.get("y").unwrap()),
                Value::Analog(f64::from(want)),
                "{bad}, step {k}"
            );
        }
    }
    // the text a stock provider sends for these is not accepted as a write: the REP side takes finite numbers only
    for text in ["NaN", "inf", "-inf"] {
        assert_eq!(parse_value(text), None, "{text}");
    }
    let m = holding_model("0/0");
    assert_eq!(
        m.held_value("y", Value::Analog(f64::NAN)),
        Value::Analog(0.0)
    );
    assert_eq!(
        m.held_value("none", Value::Analog(f64::NAN)),
        Value::Analog(0.0)
    );
    assert_eq!(m.held_value("y", Value::Binary(true)), Value::Binary(true));
}

/// `run` answers READ before the engine's first tick (while a federate waits for its broker): held there too.
#[test]
fn a_read_before_the_first_tick_is_held_too() {
    let mut m = holding_model("0/0");
    let meta = Meta::of(&m);
    m.apply_writes(&[("u".to_string(), Value::Analog(200.0))]);
    let sh = first_shared(&mut m);
    assert_eq!(handle(b"READ=y\0", &meta, &sh), b"ACK=0\0");
}

/// One line when a tag stops being finite and one when it is finite again, none in between.
#[test]
fn a_held_tag_is_reported_once_each_way() {
    let mut held = Held::default();
    let mut lines = vec![];
    for x in [1.0, f64::NAN, f64::INFINITY, f64::NAN, 2.0, 2.5, f64::NAN] {
        let mut snap = [("y", Value::Analog(x)), ("b", Value::Binary(true))];
        held.apply(&mut snap, |l| lines.push(l));
        assert!(matches!(snap[0].1, Value::Analog(v) if v.is_finite()));
        assert_eq!(snap[1].1, Value::Binary(true));
    }
    let bad =
        "Warn: tag y is not finite (NaN or inf); its last good value is held (0 before the first)";
    assert_eq!(lines, [bad, "Info: tag y is finite again", bad]);
}

#[test]
fn expression_corners_follow_their_stated_rules() {
    // each line is the rule in docs/studio.md ("Expressions"); the doc test below keeps the two together
    assert_eq!(y("max(0/0, 1)"), 1.0);
    assert_eq!(y("min(0/0, 1)"), 1.0);
    assert_eq!(y("clamp(0/0, 0, 1)"), 0.0);
    assert_eq!(y("clamp(1, 2, 0)"), 0.0);
    assert_eq!(y("-7 % 3"), -1.0);
    assert_eq!(y("7 % -3"), 1.0);
    assert!(y("(-8) ^ (1/3)").is_nan());
    assert!(y("sqrt(-1)").is_nan());
    assert!(y("ln(-1)").is_nan());
    assert_eq!(y("ln(0)"), f64::NEG_INFINITY);
    assert_eq!(y("exp(1000)"), f64::INFINITY);
    assert_eq!(y("1 / 0"), f64::INFINITY);
    assert!(y("5 % 0").is_nan());
    assert!(y("0/0 == 0/0") == 0.0 && y("0/0 != 0/0") == 1.0);
    assert_eq!(y("sign(0/0)"), 0.0);
    assert_eq!(y("step(0/0)"), 0.0);
    assert_eq!(y("0/0 ? 1 : 2"), 1.0); // NaN != 0 is true
    assert_eq!(y("!(0/0)"), 0.0);
}

/// The lines of docs/studio.md that state those rules.
#[test]
fn studio_doc_states_the_expression_corners() {
    let doc =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/studio.md")).unwrap();
    let sec = doc
        .split("## Expressions")
        .nth(1)
        .expect("docs/studio.md has no Expressions section");
    let sec = sec.split("\n## ").next().unwrap();
    for rule in [
        "`max(NaN, 1)` and `min(NaN, 1)` are `1`",
        "`clamp(NaN, 0, 1)` is `0`",
        "`clamp(1, 2, 0)` is `0`",
        "`-7 % 3` is `-1`",
        "`7 % -3` is `1`",
        "`(-8)^(1/3)` is NaN",
        "`exp(1000)` is `inf`",
        "`1 / 0` is `inf`",
        "`0 / 0` is NaN",
        "`5 % 0` is NaN",
        "`ln(0)` is `-inf`",
        "NaN `==` anything is `0`",
        "`sign(NaN)` and `step(NaN)` are `0`",
        "`NaN ? a : b` is `a`",
    ] {
        assert!(
            sec.contains(rule),
            "docs/studio.md Expressions lacks: {rule}"
        );
    }
}

#[test]
fn display_round_trips_every_published_value() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut xs = vec![
        0.0,
        -0.0,
        1e-300,
        1e300,
        -1e300,
        5e-324,
        -5e-324,
        f64::MAX,
        f64::MIN_POSITIVE,
        0.1,
        -3e-7,
    ];
    while xs.len() < 10_000 {
        let x = f64::from_bits(rng.next());
        if x.is_finite() {
            xs.push(x);
        }
    }
    for x in xs {
        let s = fmt_value(Value::Analog(x));
        assert_eq!(
            s.parse::<f64>().unwrap().to_bits(),
            x.to_bits(),
            "{x:e} -> {s}"
        );
        assert_eq!(parse_value(&s), Some(Value::Analog(x)), "{s}");
        let msg = snapshot_msg(&[("t".into(), Value::Analog(x))]);
        assert_eq!(msg, format!("t:{s},"));
    }
    assert_eq!(fmt_value(Value::Analog(-3e-7)), "-0.0000003"); // docs/datagram-v1.md shows this, not `-3e-7`
    assert_eq!(fmt_value(Value::Analog(-0.0)), "-0");
}
