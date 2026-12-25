//! Differential test: ladder timers, counters and edge contacts against firstscan (TwinCAT dialect, 10 ms scans).
//! The fixtures in tests/fixtures/firstscan hold firstscan's per-scan Q and ET/CV for fixed inputs (see its README).
//! Each scan must match, except the scans listed in `known_diff`, where the fixture records both values and the
//! reason. A listed scan that no longer differs fails too, so the list cannot go stale. Each block also runs as a
//! one-call Structured Text program against the same trace.
use ferrofire::model::diagram::ladder::{solo_model, Program};
use ferrofire::model::Value;
use serde_json::Value as J;

const VARS: &str = "[{name: a, address: '%IX0.0', type: BOOL}, {name: b, address: '%IX0.1', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}, {name: v, address: '%QW0', type: INT}]";

/// The ladder twin of firstscan's `st/<BLOCK>.st`: one box on `a` (and `b`), Q to `q`, ET or CV to `v`.
fn rungs(f: &J) -> String {
    let n = |k| f[k].as_f64().unwrap_or(0.0);
    let (first, mem) = match f["block"].as_str().unwrap() {
        "TON" | "TOF" | "TP" => (
            format!(
                "{{timer: {}, instance: t1, preset_ms: {}}}",
                f["block"].as_str().unwrap(),
                n("pt")
            ),
            "t1.ET",
        ),
        "CTU" | "CTD" => (
            format!(
                "{{counter: {}, instance: t1, preset: {}, reset: b}}",
                f["block"].as_str().unwrap(),
                n("pv")
            ),
            "t1.CV",
        ),
        "R_TRIG" => ("{contact: a, edge: p}".into(), ""),
        _ => ("{contact: a, edge: n}".into(), ""),
    };
    let trig = mem.is_empty();
    let head = if trig {
        String::new()
    } else {
        "{contact: a}, ".to_string()
    };
    // a counter takes its count input from the rung power, as `CU` or `CD`
    let rung = format!("[{head}{first}, {{coil: q}}]");
    let move_ = if trig {
        String::new()
    } else {
        format!(", [{{move: {mem}, to: v}}]")
    };
    format!("[{rung}{move_}]")
}

fn ladder(f: &J) -> Program {
    serde_saphyr::from_str(&format!("vars: {VARS}\nrungs: {}", rungs(f))).unwrap()
}

/// The ST twin: one call on `a` (and `b`), Q to `q`, ET or CV to `v`. ET is a `TIME`, so there `v` is at `%QD0`.
fn st(f: &J) -> Program {
    let n = |k| f[k].as_f64().unwrap_or(0.0);
    let block = f["block"].as_str().unwrap();
    let (args, v_at, out) = match block {
        "TON" | "TOF" | "TP" => (
            format!("IN := a, PT := T#{}ms", n("pt")),
            "%QD0 : TIME",
            "v := t1.ET;",
        ),
        "CTU" => (
            format!("CU := a, PV := {}, R := b", n("pv")),
            "%QW0 : INT",
            "v := t1.CV;",
        ),
        "CTD" => (
            format!("CD := a, PV := {}, LD := b", n("pv")),
            "%QW0 : INT",
            "v := t1.CV;",
        ),
        _ => ("CLK := a".into(), "%QW0 : INT", ""),
    };
    Program::from_st(format!(
        "PROGRAM p VAR a AT %IX0.0 : BOOL; b AT %IX0.1 : BOOL; q AT %QX0.0 : BOOL; v AT {v_at}; t1 : {block}; END_VAR
t1({args}); q := t1.Q; {out} END_PROGRAM"
    ))
}

fn run(f: &J, p: &Program) -> (Vec<i64>, Vec<i64>) {
    let mut m = solo_model(p, 0.01).unwrap();
    let bit = |s: &str, i| Value::Binary(s.as_bytes().get(i) == Some(&b'1'));
    let (a, b) = (f["a"].as_str().unwrap(), f["b"].as_str().unwrap_or(""));
    let (mut q, mut v) = (vec![], vec![]);
    for i in 0..a.len() {
        assert!(m
            .apply_writes(&[("a".into(), bit(a, i)), ("b".into(), bit(b, i))])
            .is_empty());
        m.step(m.dt);
        q.push(i64::from(m.get("q") == Some(Value::Binary(true))));
        v.push(match m.get("v") {
            Some(Value::Analog(x)) => x as i64,
            _ => 0,
        });
    }
    (q, v)
}

fn check(name: &str) {
    let text = std::fs::read_to_string(format!("tests/fixtures/firstscan/{name}.json")).unwrap();
    let f: J = serde_json::from_str(&text).unwrap();
    compare(name, &f, &ladder(&f));
    compare(&format!("{name} (ST)"), &f, &st(&f));
}

fn compare(name: &str, f: &J, p: &Program) {
    let (q, v) = run(f, p);
    let trig = f["block"].as_str().unwrap().ends_with("TRIG");
    let mut bad = vec![];
    for (field, got) in [("q", q), ("v", v)] {
        if field == "v" && trig {
            continue;
        }
        for (i, g) in got.iter().enumerate() {
            let fs = f[field][i].as_i64().unwrap();
            let k = (f["known_diff"].as_array().unwrap().iter())
                .find(|k| k["scan"] == i && k["field"] == field);
            match k {
                Some(k) => {
                    assert_eq!(
                        k["firstscan"], fs,
                        "{name} {field}[{i}]: fixture disagrees with its own known_diff"
                    );
                    assert_ne!(k["ferrofire"], fs, "{name} {field}[{i}]: stale known_diff");
                    assert!(
                        k["reason"].as_str().is_some_and(|r| !r.is_empty()),
                        "{name} {field}[{i}]: no reason"
                    );
                    if k["ferrofire"] != *g {
                        bad.push(format!(
                            "{field}[{i}] ferrofire {g}, known_diff says {}",
                            k["ferrofire"]
                        ));
                    }
                }
                None if *g != fs => bad.push(format!("{field}[{i}] ferrofire {g}, firstscan {fs}")),
                None => {}
            }
        }
    }
    assert!(bad.is_empty(), "{name}: {}", bad.join("; "));
}

#[test]
fn ton_matches_firstscan() {
    check("ton");
}
#[test]
fn tof_matches_firstscan() {
    check("tof");
}
#[test]
fn tp_matches_firstscan() {
    check("tp");
}
#[test]
fn ctu_matches_firstscan() {
    check("ctu");
}
#[test]
fn ctd_matches_firstscan() {
    check("ctd");
}
#[test]
fn r_trig_matches_firstscan() {
    check("r_trig");
}
#[test]
fn f_trig_matches_firstscan() {
    check("f_trig");
}
