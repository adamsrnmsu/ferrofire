//! The feeder file (tools/dss-export): read and validated, and its elements assemble into OpenDSS's own Y. The IEEE 13 and
//! 123 fixtures are committed; the 8500 files are made by `make ieee8500-export` (the `#[ignore]` tests).
use ferrofire::power::analyze::{BusStatus, Violation, ViolationKind};
use ferrofire::power::feeder::report::{ElemRole, FeederReport, RANGE_A};
use ferrofire::power::feeder::{assemble, read, report, Class, FeederFile, FEEDER_UNSOLVED};
use ferrofire::power::lu::{lu_solve_csc, Csc};
use ferrofire::power::Snap;
use num_complex::Complex64 as C;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/feeder/{name}.feeder.json"))
}

fn load(name: &str) -> FeederFile {
    read(&fixture(name)).unwrap_or_else(|e| panic!("{e}"))
}

/// `assemble` against the system Y OpenDSS exported: the same entries, within 1e-9 of the largest.
fn assert_y_matches(f: &FeederFile) {
    let got = assemble(f);
    let top =
        f.y.iter()
            .map(|&(_, _, re, im)| C::new(re, im).norm())
            .fold(0.0, f64::max);
    assert!(top > 0.0 && f.y.len() > 100);
    assert_eq!(got.len(), f.y.len(), "same pattern");
    for (&(r, c, v), &(er, ec, re, im)) in got.iter().zip(&f.y) {
        assert_eq!((r, c), (er, ec), "same pattern");
        assert!(
            (v - C::new(re, im)).norm() <= 1e-9 * top,
            "Y[{r}][{c}] = {v}, OpenDSS {re}+{im}j"
        );
    }
}

/// Relative max error of the sparse LU against scipy `splu` on the real expansion of the feeder's Y (b and the golden x
/// from `tests/golden/gen_lu.py --feeder`), with the golden's 1-norm condition estimate.
fn lu_error(f: &FeederFile, golden: &str) -> (f64, f64) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(golden);
    let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let g: Value = serde_json::from_str(&s).unwrap();
    let mut y = f.y.clone();
    y.extend(f.floating.iter().map(|&i| (i, i, 1.0, 0.0))); // dead nodes, as the solver stamps them
    let a = Csc::from_complex(f.nodes.len(), &y);
    assert_eq!(g["n"].as_u64().unwrap() as usize, a.n);
    let b: Vec<f64> = (0..a.n).map(|i| (7 * i % 13) as f64 - 6.0).collect();
    let got = lu_solve_csc(&a, b).unwrap();
    let want: Vec<f64> = serde_json::from_value(g["x"].clone()).unwrap();
    let scale = want.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let err = (want.iter().zip(&got)).fold(0.0_f64, |m, (w, x)| m.max((w - x).abs())) / scale;
    let cond = g["cond"].as_f64().unwrap();
    println!(
        "{golden}: n={} cond1 {cond:.3e}, max rel err {err:.3e}",
        a.n
    );
    (err, cond)
}

#[test]
fn lu_matches_scipy_splu_on_the_13_and_123_feeder_matrices() {
    // measured 2.1e-9 and 3.4e-9 (cond1 3.1e8, 9.5e12); gates about 20x, under the backward-stable ceiling cond * eps
    for (name, gate) in [("ieee13", 4e-8), ("ieee123", 7e-8)] {
        let (err, cond) = lu_error(&load(name), &format!("tests/golden/lu/{name}.json"));
        assert!(gate < cond * f64::EPSILON);
        assert!(err < gate, "{name}: {err:e} >= {gate:e}");
    }
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export and its scipy golden)"]
fn lu_matches_scipy_splu_on_the_8500_matrix() {
    let (err, cond) = lu_error(&load8500(), "target/ieee8500/lu.json");
    // the backward-stable ceiling, capped so a huge cond cannot pass anything; no measured spread yet
    let gate = (cond * f64::EPSILON).min(1e-6);
    assert!(err < gate, "{err:e} >= {gate:e}");
}

#[test]
fn reads_the_fixtures() {
    // (nodes = len(YNodeOrder) the exporter wrote, elements, load pieces, regulators, Y entries, reference tags)
    for (name, want) in [
        ("ieee13", (41, 20, 17, 3, 267, 1512)),
        ("ieee123", (278, 139, 95, 7, 1982, 10307)),
    ] {
        let f = load(name);
        let got = (
            f.nodes.len(),
            f.elements.len(),
            f.loads.len(),
            f.regulators.len(),
            f.y.len(),
            f.reference.tags.len(),
        );
        assert_eq!(got, want, "{name}");
        assert_eq!(
            (f.node_kv.len(), f.reference.v.len(), f.source.nodes.len()),
            (want.0, want.0, 3)
        );
        assert!(f.load_model1 && f.floating.is_empty() && f.nodes[0].ends_with(".1"));
    }
}

#[test]
fn assembled_y_matches_opendss() {
    for name in ["ieee13", "ieee123"] {
        assert_y_matches(&load(name));
    }
}

#[test]
fn a_disabled_element_is_left_out_of_the_assembly() {
    let mut f = load("ieee13");
    let before = assemble(&f);
    let cap = f.elements.iter_mut().find(|e| e.name == "cap1").unwrap();
    cap.enabled = false;
    let n = cap.nodes.len();
    let (nodes, yp) = (cap.nodes.clone(), cap.yprim.clone());
    let mut want: std::collections::BTreeMap<(usize, usize), C> =
        before.iter().map(|&(r, c, v)| ((r, c), v)).collect();
    for i in 0..n {
        for j in 0..n {
            if nodes[i] >= 0 && nodes[j] >= 0 {
                *want
                    .get_mut(&(nodes[i] as usize, nodes[j] as usize))
                    .unwrap() -= C::new(yp[i * n + j][0], yp[i * n + j][1]);
            }
        }
    }
    let got: std::collections::BTreeMap<(usize, usize), C> = assemble(&f)
        .into_iter()
        .map(|(r, c, v)| ((r, c), v))
        .collect();
    assert!(got.len() > 100);
    for (k, v) in &got {
        assert!((v - want[k]).norm() < 1e-9, "{k:?}");
    }
    for (k, v) in want.iter().filter(|(k, _)| !got.contains_key(k)) {
        assert!(v.norm() < 1e-9, "{k:?} dropped with {v}");
    }
}

/// A fixture's JSON as the exporter wrote it (also the raw `reference.report`, which `Reference` leaves out).
fn raw(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(fixture(name)).unwrap()).unwrap()
}

/// The ieee13 fixture as JSON, changed by `edit`, written to a temp file (the caller removes it).
fn edited(tag: &str, edit: impl FnOnce(&mut Value)) -> PathBuf {
    let mut v = raw("ieee13");
    edit(&mut v);
    let p = std::env::temp_dir().join(format!("ff-feeder-{}-{tag}.json", std::process::id()));
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    p
}

/// The error `read` gives for the fixture changed by `edit`, and the temp file's path.
fn refused(tag: &str, edit: impl FnOnce(&mut Value)) -> (String, String) {
    let p = edited(tag, edit);
    let e = read(&p).err().unwrap_or_else(|| panic!("{tag}: accepted"));
    std::fs::remove_file(&p).ok();
    (e, p.display().to_string())
}

fn assert_refused(tag: &str, want: &str, edit: impl FnOnce(&mut Value)) {
    let (e, path) = refused(tag, edit);
    assert!(
        e.starts_with(&format!("feeder file {path}: ")),
        "{tag}: {e}"
    );
    assert!(e.contains(want), "{tag}: {e} lacks {want}");
}

#[test]
fn rejects_bad_feeder_files() {
    assert_refused(
        "version",
        "format ferrofire-feeder version 3, expected ferrofire-feeder version 1 or 2",
        |v| v["version"] = json!(3),
    );
    assert_refused(
        "format",
        "format opendss-dump version 2, expected ferrofire-feeder version 1 or 2",
        |v| v["format"] = json!("opendss-dump"),
    );
    let n = load("ieee13").nodes.len();
    assert_refused(
        "node",
        &format!("element 650632 node {n} out of range ({n} nodes)"),
        |v| v["elements"][0]["nodes"][2] = json!(n),
    );
    assert_refused(
        "node-low",
        &format!("element 650632 node -2 out of range ({n} nodes)"),
        |v| v["elements"][0]["nodes"][2] = json!(-2),
    );
    assert_refused(
        "model",
        "load 671: OpenDSS load model 2 is not supported (only model 1)",
        |v| v["loads"][0]["model"] = json!(2),
    );
    // a file cut short, and one that is not there
    let text = std::fs::read_to_string(fixture("ieee13")).unwrap();
    let p = std::env::temp_dir().join(format!("ff-feeder-{}-cut.json", std::process::id()));
    std::fs::write(&p, &text[..text.len() / 2]).unwrap();
    let e = read(&p).err().unwrap();
    std::fs::remove_file(&p).ok();
    assert!(
        e.starts_with(&format!("feeder file {}: ", p.display())) && e.contains("EOF while parsing"),
        "{e}"
    );
    let missing = std::env::temp_dir().join("ff-feeder-no-such-file.json");
    assert!(read(&missing)
        .err()
        .unwrap()
        .starts_with(&format!("feeder file {}: ", missing.display())));
}

#[test]
fn fixtures_are_version_2_with_ratings() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        assert_eq!(f.version, 2, "{name}");
        let report = &raw(name)["reference"]["report"];
        assert_eq!(
            (report["vmin"].as_f64(), report["vmax"].as_f64()),
            (Some(0.95), Some(1.05))
        );
        let (nodes, loading) = (
            report["nodes"].as_object().unwrap(),
            report["loading"].as_object().unwrap(),
        );
        assert!(
            nodes.keys().all(|k| k.starts_with("bus_")) && nodes.values().all(|x| x.is_number())
        );
        assert!(loading
            .keys()
            .all(|k| k.starts_with("branch_") || k.starts_with("transformer_")));
        assert!(loading
            .values()
            .all(|x| x.as_f64().is_some_and(|x| x >= 0.0)));
        assert!(
            !report["violations"].as_array().unwrap().is_empty(),
            "{name}: the IEEE feeders have violations"
        );
        for e in &f.elements {
            let rated = matches!(e.class, Class::Line | Class::Transformer);
            for x in [e.norm_amps, e.emerg_amps] {
                match (rated, x) {
                    (true, Some(a)) => assert!(a >= 0.0, "{name} {}: {a}", e.name),
                    (false, None) => {}
                    _ => panic!("{name} {}: rating {x:?}, rated class {rated}", e.name),
                }
            }
        }
    }
}

#[test]
fn a_version_1_file_still_loads_without_ratings() {
    let p = edited("v1", |v| {
        v["version"] = json!(1);
        for e in v["elements"].as_array_mut().unwrap() {
            let e = e.as_object_mut().unwrap();
            e.remove("norm_amps");
            e.remove("emerg_amps");
        }
    });
    let f = read(&p).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_file(&p).ok();
    assert_eq!(f.version, 1);
    assert!(f
        .elements
        .iter()
        .all(|e| e.norm_amps.is_none() && e.emerg_amps.is_none()));
}

#[test]
fn a_version_2_element_without_ratings_is_refused() {
    let want = "element 650632: version 2 needs norm_amps and emerg_amps, finite and 0 or more";
    for key in ["norm_amps", "emerg_amps"] {
        assert_refused(&format!("missing-{key}"), want, |v| {
            v["elements"][0].as_object_mut().unwrap().remove(key);
        });
    }
}

#[test]
fn a_bad_rating_is_refused() {
    let want = "element 650632: version 2 needs norm_amps and emerg_amps, finite and 0 or more";
    for key in ["norm_amps", "emerg_amps"] {
        assert_refused(&format!("neg-{key}"), want, |v| {
            v["elements"][0][key] = json!(-1)
        });
        // serde refuses a string before the element is known, so the text names the type and not the element
        assert_refused(&format!("str-{key}"), "invalid type: string \"x\"", |v| {
            v["elements"][0][key] = json!("x")
        });
    }
}

#[test]
fn rejects_inconsistent_feeder_files() {
    let n = load("ieee13").nodes.len();
    let out = format!("out of range ({n} nodes)");
    assert_refused(
        "yprim",
        "element 650632: yprim has 35 entries, expected 36",
        |v| {
            v["elements"][0]["yprim"].as_array_mut().unwrap().pop();
        },
    );
    assert_refused(
        "phase",
        "element 650632: phase has 5 entries, expected 6",
        |v| {
            v["elements"][0]["phase"].as_array_mut().unwrap().pop();
        },
    );
    assert_refused(
        "kv",
        &format!("node_kv has {} entries, expected {n}", n - 1),
        |v| {
            v["node_kv"].as_array_mut().unwrap().pop();
        },
    );
    assert_refused(
        "v",
        &format!("reference v has {} entries, expected {n}", n - 1),
        |v| {
            v["reference"]["v"].as_array_mut().unwrap().pop();
        },
    );
    assert_refused("y", &format!("y entry 0 row {n} {out}"), |v| {
        v["y"][0][0] = json!(n)
    });
    assert_refused("y-col", &format!("y entry 0 column {n} {out}"), |v| {
        v["y"][0][1] = json!(n)
    });
    assert_refused("source", &format!("source node {n} {out}"), |v| {
        v["source"]["nodes"][0] = json!(n)
    });
    assert_refused("bus", &format!("bus sourcebus node {n} {out}"), |v| {
        v["buses"][0]["nodes"][0] = json!(n)
    });
    assert_refused("float", &format!("floating node {n} {out}"), |v| {
        v["floating"] = json!([n])
    });
    assert_refused("load-a", &format!("load 671: node {n} {out}"), |v| {
        v["loads"][0]["a"] = json!(n)
    });
    assert_refused("load-b", &format!("load 671: node -2 {out}"), |v| {
        v["loads"][0]["b"] = json!(-2)
    });
    for (tag, kv) in [("kv0", 0.0), ("kv-neg", -1.0)] {
        assert_refused(tag, "load 671: kw ", |v| v["loads"][0]["kv"] = json!(kv));
    }
    assert_refused("node-kv", "node_kv 0 is not a positive", |v| {
        v["node_kv"][0] = json!(0.0)
    });
    assert_refused("inj", "source inj has 2 entries, expected 3", |v| {
        v["source"]["inj"].as_array_mut().unwrap().pop();
    });
    assert_refused("phases", "bus sourcebus: phases has", |v| {
        v["buses"][0]["phases"].as_array_mut().unwrap().pop();
    });
    assert_refused(
        "reg-name",
        "regulator nope: no such transformer element",
        |v| v["regulators"][0]["transformer"] = json!("nope"),
    );
    assert_refused(
        "reg-winding",
        "regulator reg1: winding 3 out of range",
        |v| v["regulators"][0]["winding"] = json!(3),
    );
    assert_refused(
        "reg-winding0",
        "regulator reg1: winding 0 out of range",
        |v| v["regulators"][0]["winding"] = json!(0),
    );
}

/// The events files the exporter wrote: every event's solution covers every node and every write names a tap or an active tag.
#[test]
fn events_fixtures_are_well_formed() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        let p = fixture(name).with_file_name(format!("{name}.events.json"));
        let e: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        assert_eq!(e["format"], "ferrofire-feeder-events");
        assert_eq!(e["version"], 1);
        let events = e["events"].as_array().unwrap();
        assert!(events.len() > 10, "{name}");
        for ev in events {
            assert_eq!(ev["v"].as_array().unwrap().len(), f.nodes.len(), "{ev}");
            for w in ev["writes"].as_array().unwrap() {
                let tag = w[0].as_str().unwrap();
                let (who, field) = tag.split_once('.').unwrap();
                let field = field.trim_end_matches(|c: char| c.is_ascii_digit());
                let kinds = ["transformer_", "shunt_", "branch_"];
                assert!(kinds.iter().any(|k| who.starts_with(k)), "{name}: {tag}");
                assert!(
                    ["tap_setting_wdg", "active", "active_p"].contains(&field),
                    "{name}: {tag}"
                );
                assert!(w[1].as_f64().unwrap().is_finite());
            }
        }
    }
}

fn load8500() -> FeederFile {
    let p = std::env::var("FF_FEEDER8500")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ieee8500/ieee8500.feeder.json")
        });
    assert!(
        p.exists(),
        "run make ieee8500-export first ({} is missing)",
        p.display()
    );
    read(&p).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn assembled_y_matches_opendss_8500() {
    let t = Instant::now();
    let f = load8500();
    let read_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    assert_y_matches(&f);
    println!(
        "8500: {} nodes, read {read_s:.2} s, assemble and compare {:.2} s",
        f.nodes.len(),
        t.elapsed().as_secs_f64()
    );
}

// ---- the network solve ----

use ferrofire::power::feeder::{load_current, Network, ITER_CAP};

/// A node's error against OpenDSS in per unit of its voltage base (floor 100 V), the worst over all nodes.
fn worst_pu(net: &Network, f: &FeederFile, v: &[[f64; 2]]) -> f64 {
    net.voltages()
        .iter()
        .zip(v)
        .zip(&f.node_kv)
        .map(|((got, want), kv)| (got - C::new(want[0], want[1])).norm() / (kv * 1e3).max(100.0))
        .fold(0.0, f64::max)
}

fn converge(net: &mut Network) -> usize {
    let mut calls = 0;
    while !net.converged() {
        calls += 1;
        assert!(calls < 200, "no convergence");
        assert!(net.solve_step() <= net.cap);
    }
    calls
}

fn events(name: &str) -> Vec<Value> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/feeder/{name}.events.json"));
    let v: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
    v["events"].as_array().unwrap().clone()
}

#[test]
fn base_matches_opendss_13_123() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        let mut net = Network::new(&f).unwrap();
        assert!(!net.converged());
        converge(&mut net);
        let err = worst_pu(&net, &f, &f.reference.v);
        eprintln!("{name}: {err:.2e} pu");
        assert!(err < 1e-3, "{name}: {err}");
    }
}

#[test]
fn refactors_once_on_new() {
    let mut net = Network::new(&load("ieee13")).unwrap();
    assert_eq!(net.refactors(), 1);
    net.solve_step();
    net.commit().unwrap();
    assert_eq!(net.refactors(), 1);
}

/// The IEEE 123 at `x` times its load as pure constant power (no Vmin/Vlow region to save it), from a flat start.
fn stressed_123(x: f64) -> Network {
    let mut f = load("ieee123");
    for l in &mut f.loads {
        (l.kw, l.kvar) = (l.kw * x, l.kvar * x);
        (l.vminpu, l.vlowpu, l.vmaxpu) = (0.0, 0.0, 9.0);
    }
    Network::new(&f).unwrap()
}

/// 3.1 times the load is a hard step: the plain fixed point needs 26 iterations, the mixed one 10.
#[test]
fn a_hard_step_takes_10_iterations_not_26() {
    let mut net = stressed_123(3.1);
    assert_eq!(net.solve_step(), 10);
    assert!(net.converged());
}

/// At 3.18 times the load a flat start needs more than 5 iterations, so with a cap of 5 the first call stops there.
#[test]
fn iteration_cap_carries_over() {
    let mut net = stressed_123(3.18);
    net.cap = 5;
    let flat = net.voltages().to_vec();
    assert_eq!(net.solve_step(), 5);
    assert!(!net.converged());
    let carried = net.voltages().to_vec();
    assert!(carried != flat);
    net.cap = ITER_CAP;
    let k = net.solve_step();
    assert!(net.converged() && k < 11, "second call used {k}");
    // converged: the next step is a fixed point, not a reset
    assert!(net.solve_step() <= 2 && net.converged());
}

#[test]
fn a_diverged_step_is_not_converged() {
    for bad in [f64::NAN, f64::INFINITY] {
        let f = load("ieee13");
        let mut net = Network::new(&f).unwrap();
        net.set_voltages(&vec![C::new(bad, 0.0); f.nodes.len()]);
        assert_eq!(net.solve_step(), ITER_CAP);
        assert!(!net.converged());
    }
}

/// Each row changes the ieee13 file; `Network::new` must refuse it with the text.
#[test]
fn a_regulator_that_does_not_fit_the_network_is_an_error() {
    type Edit = fn(&mut FeederFile);
    let rows: [(&str, Edit, &str); 2] = [
        (
            "no-transformer",
            |f| f.regulators[0].transformer = "nope".into(),
            "regulator on nope: no such transformer",
        ),
        (
            "winding-9",
            |f| f.regulators[0].winding = 9,
            "winding out of range",
        ),
    ];
    for (case, edit, want) in rows {
        let mut f = load("ieee13");
        edit(&mut f);
        let e = Network::new(&f)
            .err()
            .unwrap_or_else(|| panic!("{case}: accepted"));
        assert!(e.contains(want), "{case}: {e} lacks {want}");
    }
}

#[test]
#[should_panic(expected = "must be positive")]
fn a_non_positive_tap_is_refused() {
    let mut net = Network::new(&load("ieee13")).unwrap();
    net.set_tap(0, 0.0);
}

#[test]
fn a_zero_start_converges() {
    let f = load("ieee123");
    let mut net = Network::new(&f).unwrap();
    net.set_voltages(&vec![C::new(0.0, 0.0); f.nodes.len()]);
    assert!(!net.converged());
    assert!(net.solve_step() < ITER_CAP && net.converged());
    assert!(worst_pu(&net, &f, &f.reference.v) < 1e-3);
}

#[test]
fn commit_refactors_once_per_batch_of_restamps() {
    let f = load("ieee13");
    let mut net = Network::new(&f).unwrap();
    let cap = f.elements.iter().position(|e| e.name == "cap1").unwrap();
    net.set_element(cap, false);
    net.set_load(0, false);
    net.set_tap(0, 1.0625);
    assert_eq!(net.refactors(), 1);
    net.commit().unwrap();
    net.commit().unwrap();
    assert_eq!(net.refactors(), 2);
}

#[test]
fn a_load_switched_out_is_the_load_at_zero_power() {
    let f = load("ieee13");
    let k = (0..f.loads.len())
        .max_by(|&a, &b| f.loads[a].kw.total_cmp(&f.loads[b].kw))
        .unwrap();
    let settle = |net: &mut Network| {
        converge(net);
        (0..6).for_each(|_| {
            net.solve_step();
        });
    };
    let mut base = Network::new(&f).unwrap();
    settle(&mut base);
    let mut zero = f.clone();
    (zero.loads[k].kw, zero.loads[k].kvar) = (0.0, 0.0);
    let mut want = Network::new(&zero).unwrap();
    settle(&mut want);
    let mut net = Network::new(&f).unwrap();
    net.set_load(k, false);
    net.commit().unwrap();
    settle(&mut net);
    let gap = |a: &Network, b: &Network| {
        a.voltages()
            .iter()
            .zip(b.voltages())
            .zip(&f.node_kv)
            .map(|((x, y), kv)| (x - y).norm() / (kv * 1e3))
            .fold(0.0, f64::max)
    };
    assert!(gap(&net, &want) < 1e-7, "{}", gap(&net, &want));
    assert!(
        gap(&net, &base) > 1e-3,
        "the load matters: {}",
        gap(&net, &base)
    );
    net.set_load(k, true);
    net.commit().unwrap();
    settle(&mut net);
    assert!(gap(&net, &base) < 1e-7);
}

fn piece() -> ferrofire::power::feeder::file::LoadPiece {
    serde_json::from_value(
        json!({"load": "t", "piece": 0, "a": 0, "b": -1, "kw": 100.0, "kvar": 50.0, "kv": 1.0,
        "vminpu": 0.9, "vmaxpu": 1.1, "vlowpu": 0.4, "model": 1}),
    )
    .unwrap()
}

#[test]
fn load_model_1_regions() {
    let l = piece();
    let near = |got: C, re: f64, im: f64| {
        assert!(
            (got - C::new(re, im)).norm() < 1e-9,
            "{got} want {re}+{im}j"
        )
    };
    // constant power inside [0.9, 1.1] pu: I = conj(S / V), whatever the angle
    near(load_current(&l, C::new(1000.0, 0.0)), 100.0, -50.0);
    near(load_current(&l, C::new(0.0, 1000.0)), 50.0, 100.0);
    // above Vmaxpu: constant impedance Yeq / Vmax^2 (Yeq = 0.1 - 0.05j S/V^2)
    near(
        load_current(&l, C::new(1200.0, 0.0)),
        120.0 / 1.21 * 1.0,
        -60.0 / 1.21 * 1.0,
    );
    // at or below Vlowpu: constant impedance Yeq
    near(load_current(&l, C::new(300.0, 0.0)), 30.0, -15.0);
    near(load_current(&l, C::new(0.0, 0.0)), 0.0, 0.0);
    // between: |I| linear in |V| from Yeq Vlow at Vlowpu to Yeq / Vmin at Vminpu (here 650 V: 40 + 250 * slope, slope
    // (111.11 - 40) / 500), keeping Yeq's angle; in A with Yeq = 0.1 S
    let mid = (0.1 * 1000.0 / 0.9 - 0.1 * 400.0) / 500.0 * 250.0 + 0.1 * 400.0;
    near(load_current(&l, C::new(650.0, 0.0)), mid, -mid / 2.0);
    // the same, on a rotated voltage, is the same current rotated
    let rot = C::from_polar(1.0, 0.7);
    near(
        load_current(&l, C::new(650.0, 0.0) * rot),
        (C::new(mid, -mid / 2.0) * rot).re,
        (C::new(mid, -mid / 2.0) * rot).im,
    );
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn base_matches_opendss_8500() {
    let f = load8500();
    let t = Instant::now();
    let mut net = Network::new(&f).unwrap();
    println!(
        "8500: {} nodes, new (order, stamp, refactor) {:.2} s",
        f.nodes.len(),
        t.elapsed().as_secs_f64()
    );
    let flat = net.voltages().to_vec();
    let (mut solve, mut iters) = (vec![], vec![]);
    for _ in 0..11 {
        net.set_voltages(&flat);
        let t = Instant::now();
        let mut total = 0;
        while !net.converged() {
            total += net.solve_step();
            assert!(total < 400, "no convergence");
        }
        solve.push(t.elapsed().as_secs_f64() * 1e3);
        iters.push(total);
    }
    let err = worst_pu(&net, &f, &f.reference.v);
    let p50 = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut refac = vec![];
    for _ in 0..7 {
        net.set_tap(0, 1.0);
        let t = Instant::now();
        net.commit().unwrap();
        refac.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "8500: worst error {err:.2e} pu; cold solve to converged: {} iterations, p50 {:.1} ms; refactor p50 {:.1} ms",
        iters[0], p50(&mut solve), p50(&mut refac)
    );
    assert!(err < 1e-3, "worst error {err}");
}

/// `Y V - comp(V) - I_src` over the whole file, per node, from the file alone (assembled Y, `load_current`): the fixed
/// point the solve must reach, relative to the largest source current.
fn residual(f: &FeederFile, v: &[C]) -> f64 {
    let mut r = vec![C::new(0.0, 0.0); v.len()];
    for (i, j, y) in assemble(f) {
        r[i] += y * v[j];
    }
    for (&i, s) in f.source.nodes.iter().zip(&f.source.inj) {
        r[i] -= C::new(s[0], s[1]);
    }
    let at = |i: isize| {
        if i < 0 {
            C::new(0.0, 0.0)
        } else {
            v[i as usize]
        }
    };
    for l in &f.loads {
        let dv = at(l.a) - at(l.b);
        let yeq = C::new(l.kw * 1e3, -l.kvar * 1e3) / (l.kv * 1e3).powi(2);
        let ic = yeq * dv - load_current(l, dv);
        // Y already holds Yeq v for the piece; the fixed point moves its difference to the right-hand side
        if l.a >= 0 {
            r[l.a as usize] -= ic;
        }
        if l.b >= 0 {
            r[l.b as usize] += ic;
        }
    }
    let top = f
        .source
        .inj
        .iter()
        .map(|s| C::new(s[0], s[1]).norm())
        .fold(0.0, f64::max);
    r.iter().map(|x| x.norm() / top).fold(0.0, f64::max)
}

fn settled(f: &FeederFile) -> Network {
    let mut net = Network::new(f).unwrap();
    converge(&mut net);
    (0..8).for_each(|_| {
        net.solve_step();
    });
    net
}

#[test]
fn the_solution_is_the_fixed_point_of_the_load_model() {
    let stress = |f: &mut FeederFile| {
        for l in &mut f.loads {
            (l.kw, l.kvar) = (l.kw * 3.1, l.kvar * 3.1);
            (l.vminpu, l.vlowpu, l.vmaxpu) = (0.0, 0.0, 9.0);
        }
    };
    let mut cases = vec![];
    for name in ["ieee13", "ieee123"] {
        let mut f = load(name);
        cases.push((format!("{name} base"), f.clone()));
        if name == "ieee123" {
            stress(&mut f);
            cases.push((format!("{name} stressed"), f));
        }
    }
    // a wye piece on node 0, and a delta piece with a ground leg, so every node and sign is exercised
    let mut f = load("ieee13");
    (f.loads[0].a, f.loads[0].b) = (0, 1);
    f.loads[1].a = 0;
    cases.push(("ieee13 loads at the source".to_string(), f));
    for (what, f) in cases {
        let net = settled(&f);
        let r = residual(&f, net.voltages());
        assert!(r < 1e-7, "{what}: residual {r}");
    }
}

/// A node only a disabled element touches has no row in Y: it gets an identity row and stays at 0 V.
#[test]
fn a_floating_node_is_held_at_zero() {
    let mut f = load("ieee13");
    let n = f.nodes.len();
    f.nodes.push("FLOAT.1".into());
    f.node_kv.push(2.4);
    f.reference.v.push([0.0, 0.0]);
    f.floating.push(n);
    let mut e = f
        .elements
        .iter()
        .find(|e| e.name == "cap1")
        .unwrap()
        .clone();
    (e.name, e.enabled, e.nodes, e.phase) =
        ("floatcap".into(), false, vec![n as isize, -1], vec![1, 0]);
    e.yprim = vec![[0.0, 0.5], [0.0, -0.5], [0.0, -0.5], [0.0, 0.5]];
    f.elements.push(e);
    let mut net = settled(&f);
    assert_eq!(net.voltages()[n], C::new(0.0, 0.0));
    assert!(worst_pu(&net, &f, &f.reference.v) < 1e-3);
    // a closed element with nothing driving it still reads 0 V (and the matrix stays regular)
    net.set_element(f.elements.len() - 1, true);
    net.commit().unwrap();
    converge(&mut net);
    assert!(net.voltages()[n].norm() < 1e-9);
}

// ---- the tags ----

use ferrofire::model::Kind;
use ferrofire::power::feeder::Feeder;

/// The base state solved well past the stopping rule, and its tags derived.
fn solved(f: FeederFile) -> Feeder {
    let mut fd = Feeder::new(f).unwrap();
    settle(&mut fd);
    fd
}

fn settle(fd: &mut Feeder) {
    fd.net.commit().unwrap();
    converge(&mut fd.net);
    (0..30).for_each(|_| {
        fd.net.solve_step();
    });
    fd.derive();
}

fn angle_gap(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Every tag of `want` (the file's reference, or an event's) against `fd`: values within `max(1e-4 |ref|, 1e-3)`,
/// angles within 0.01 degree where the magnitude is above 1e-6. Returns the misses.
fn tag_misses(fd: &Feeder, refs: &BTreeMap<String, f64>) -> Vec<String> {
    let mut bad = vec![];
    for (name, &want) in refs {
        let Some(i) = fd.tag_index(name) else {
            bad.push(format!("{name} is missing"));
            continue;
        };
        let got = fd.get(i);
        let ok = if name.contains("_ang_") {
            // a sample may hold an angle without its magnitude: ours then stands in
            let mag_name = name.replacen("_ang_", "_mag_", 1);
            let mag = (refs.get(&mag_name).copied())
                .unwrap_or_else(|| fd.get(fd.tag_index(&mag_name).unwrap()));
            // A current under 1e-3 A already passes the value rule as 0, so its angle is noise (plan, Task 4).
            let floor = if name.contains("current_ang_") {
                1e-3
            } else {
                1e-6
            };
            mag <= floor || angle_gap(got, want) <= 0.01
        } else {
            (got - want).abs() <= (1e-4 * want.abs()).max(1e-3)
        };
        if !ok {
            bad.push(format!("{name}: {got} against OpenDSS {want}"));
        }
    }
    bad
}

/// The tags added to pybennu's scheme: `active_p1` to `_p3` on every switch line and `auto` for every control.
fn extra_tags(f: &FeederFile) -> usize {
    3 * f
        .elements
        .iter()
        .filter(|e| e.class == ferrofire::power::feeder::file::Class::Line && e.switch)
        .count()
        + f.reg_controls.len()
        + f.cap_controls.len()
}

#[test]
fn tags_match_opendss_13_123() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        let fd = solved(f.clone());
        let n = f.reference.tags.len();
        let bad = tag_misses(&fd, &f.reference.tags);
        assert!(
            bad.is_empty(),
            "{name}: {} of {n} off, e.g. {:?}",
            bad.len(),
            &bad[..bad.len().min(8)]
        );
        assert_eq!(
            fd.n_tags(),
            n + extra_tags(&f),
            "{name}: no tag beyond the reference but the switch phases"
        );
    }
}

/// pybennu's string-valued fields, which are not tags.
const STRINGS: [&str; 9] = [
    "name",
    "phases",
    "bus",
    "source_bus",
    "dest_bus",
    "winding1_bus",
    "winding2_bus",
    "winding_pattern_wdg1",
    "winding_pattern_wdg2",
];

fn assert_tag_counts(name: &str, f: &FeederFile, fd: &Feeder) {
    {
        let mut per = std::collections::BTreeMap::<&str, usize>::new();
        for i in 0..fd.n_tags() {
            let tag = fd.tag_name(i);
            let (item, field) = tag.split_once('.').unwrap();
            assert!(!STRINGS.contains(&field), "{tag}");
            assert_eq!(fd.tag_index(tag), Some(i));
            assert_eq!(
                fd.tag_kind(i),
                if field.starts_with("active") || field == "auto" {
                    Kind::Binary
                } else {
                    Kind::Analog
                },
                "{tag}"
            );
            *per.entry(item.split_once('_').unwrap().0).or_default() += 1;
        }
        let count = |c: ferrofire::power::feeder::file::Class| {
            f.elements.iter().filter(|e| e.class == c).count()
        };
        use ferrofire::power::feeder::file::Class::*;
        let loads = f
            .loads
            .iter()
            .map(|l| &l.load)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let want = [
            ("bus", f.buses.len() * 6),
            ("load", loads * 25),
            ("shunt", count(Capacitor) * 26 + f.cap_controls.len()),
            (
                "branch",
                count(Line) * 52
                    + 3 * f
                        .elements
                        .iter()
                        .filter(|e| e.class == Line && e.switch)
                        .count(),
            ),
            (
                "transformer",
                count(Transformer) * 73 + f.reg_controls.len(),
            ),
        ];
        assert_eq!(
            per.into_iter().collect::<Vec<_>>(),
            {
                let mut w = want.to_vec();
                w.sort();
                w
            },
            "{name}"
        );
        assert_eq!(fd.tag_index("bus_nosuch.voltage_mag_p1"), None);
    }
}

#[test]
fn no_string_fields_and_counts() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        assert_tag_counts(name, &f, &Feeder::new(f.clone()).unwrap());
    }
}

fn element(f: &FeederFile, name: &str) -> usize {
    f.elements.iter().position(|e| e.name == name).unwrap()
}

fn tag(fd: &Feeder, name: &str) -> f64 {
    fd.get(
        fd.tag_index(name)
            .unwrap_or_else(|| panic!("no tag {name}")),
    )
}

/// The quantity tags of the item `prefix` (everything but `active` and the static fields).
fn quantities(fd: &Feeder, prefix: &str) -> Vec<f64> {
    (0..fd.n_tags())
        .filter(|&i| {
            let t = fd.tag_name(i);
            let field = t.strip_prefix(&format!("{prefix}.")).unwrap_or("");
            ["voltage_", "current_", "real_power", "reactive_power"]
                .iter()
                .any(|q| field.starts_with(q))
        })
        .map(|i| fd.get(i))
        .collect()
}

#[test]
fn a_disabled_element_publishes_zeros_but_active_and_static() {
    let mut f = load("ieee13");
    let c = element(&f, "cap1");
    f.elements[c].enabled = false;
    let fd = solved(f);
    assert_eq!(tag(&fd, "shunt_cap1.active"), 0.0);
    assert_eq!(tag(&fd, "shunt_cap1.rated_reactive_power"), 600.0);
    let q = quantities(&fd, "shunt_cap1");
    assert_eq!(q.len(), 24);
    assert!(q.iter().all(|&x| x == 0.0));
    // an element that stays closed is unchanged
    assert_eq!(tag(&fd, "shunt_cap2.active"), 1.0);
    assert!(quantities(&fd, "shunt_cap2").iter().any(|&x| x != 0.0));
}

#[test]
fn a_load_switched_out_publishes_zeros() {
    let f = load("ieee13");
    let pieces: Vec<usize> = (0..f.loads.len())
        .filter(|&i| f.loads[i].load == f.loads[0].load)
        .collect();
    let name = format!("load_{}", f.loads[0].load);
    let mut fd = solved(f);
    assert_eq!(tag(&fd, &format!("{name}.active")), 1.0);
    assert!(quantities(&fd, &name).iter().any(|&x| x != 0.0));
    for &p in &pieces {
        fd.net.set_load(p, false);
    }
    settle(&mut fd);
    assert_eq!(tag(&fd, &format!("{name}.active")), 0.0);
    assert!(quantities(&fd, &name).iter().all(|&x| x == 0.0));
}

#[test]
fn an_open_phase_carries_no_current() {
    let f = load("ieee13");
    let e = element(&f, "671692");
    let mut fd = solved(f);
    let (src, dst) = (
        "branch_671692.current_mag_src_p1",
        "branch_671692.current_mag_dst_p1",
    );
    assert!(tag(&fd, src) > 0.1 && tag(&fd, dst) > 0.1);
    fd.net.set_phase(e, 1, false);
    settle(&mut fd);
    assert_eq!((tag(&fd, src), tag(&fd, dst)), (0.0, 0.0));
    assert!(tag(&fd, "branch_671692.current_mag_src_p2") > 0.1);
    assert_eq!(tag(&fd, "branch_671692.active"), 1.0);
}

#[test]
fn a_tap_change_reaches_the_transformer_currents() {
    let f = load("ieee13");
    let r = &f.regulators[0];
    let (tr, tap) = (r.transformer.clone(), r.tap);
    let e = element(&f, &tr);
    let el = f.elements[e].clone();
    let mut fd = solved(f.clone());
    fd.net.set_tap(0, tap * 1.0625);
    settle(&mut fd);
    // the same Yprim scaled by hand: winding 2's conductors by t_base / t
    let (n, nc) = (el.nodes.len(), el.nodes.len() / 2);
    let s: Vec<f64> = (0..n)
        .map(|c| if c >= nc { 1.0 / 1.0625 } else { 1.0 })
        .collect();
    let v: Vec<C> = el
        .nodes
        .iter()
        .map(|&i| {
            if i < 0 {
                C::new(0.0, 0.0)
            } else {
                fd.net.voltages()[i as usize]
            }
        })
        .collect();
    for (k, &p) in el.phase.iter().enumerate().take(nc) {
        let i: C = (0..n)
            .map(|c| C::new(el.yprim[k * n + c][0], el.yprim[k * n + c][1]) * (s[k] * s[c]) * v[c])
            .sum();
        let name = format!(
            "transformer_{tr}.current_mag_wdg1_p{}",
            if p == 0 {
                "n".to_string()
            } else {
                p.to_string()
            }
        );
        assert!(
            (tag(&fd, &name) - i.norm()).abs() <= 1e-9 * i.norm().max(1.0),
            "{name}"
        );
    }
    // the tap itself is the file's until a write changes it
    assert_eq!(tag(&fd, &format!("transformer_{tr}.tap_setting_wdg2")), tap);
    assert_eq!(tag(&fd, &format!("transformer_{tr}.tap_setting_wdg1")), 1.0);
}

#[test]
fn the_network_reports_what_it_stamps() {
    let f = load("ieee13");
    let e = element(&f, "671692");
    let t = element(&f, &f.regulators[0].transformer);
    let mut net = Network::new(&f).unwrap();
    assert!(net.element_on(e) && net.load_on(0));
    assert_eq!(net.conductor_scale(e, 0), 1.0);
    net.set_phase(e, 2, false);
    let scales: Vec<f64> = (0..6).map(|c| net.conductor_scale(e, c)).collect();
    assert_eq!(scales, [1.0, 0.0, 1.0, 1.0, 0.0, 1.0]);
    net.set_tap(0, f.regulators[0].tap * 2.0);
    let nc = f.elements[t].nodes.len() / 2;
    assert_eq!(net.conductor_scale(t, 0), 1.0);
    assert_eq!(net.conductor_scale(t, nc), 0.5);
    net.set_element(e, false);
    net.set_load(0, false);
    assert!(!net.element_on(e) && !net.load_on(0) && net.load_on(1));
    assert_eq!(net.conductor_scale(e, 0), 0.0);
}

/// Each row changes the ieee13 file; `Feeder::new` must refuse it, and the error must hold every text.
#[test]
fn a_feeder_file_the_tags_cannot_use_is_refused() {
    type Edit = fn(&mut FeederFile);
    let rows: [(&str, Edit, &[&str]); 4] = [
        (
            "transformer-without-num-windings",
            |f| {
                let t = f
                    .elements
                    .iter()
                    .position(|e| {
                        e.class == Class::Transformer
                            && !f.regulators.iter().any(|r| r.transformer == e.name)
                    })
                    .unwrap();
                f.elements[t].static_fields.remove("num_windings");
            },
            &["has no num_windings"],
        ),
        (
            "transformer-with-no-windings",
            |f| {
                let t = f
                    .elements
                    .iter()
                    .position(|e| e.class == Class::Transformer)
                    .unwrap();
                f.elements[t]
                    .static_fields
                    .insert("num_windings".into(), 0.0);
            },
            &["needs at least 1"],
        ),
        (
            "load-on-unnumbered-node",
            |f| {
                let n = f.loads[0].a as usize;
                f.nodes[n] = "nonumber".into();
            },
            &["no node number"],
        ),
        (
            "regulator-with-no-step",
            |f| f.regulators[0].step = 0.0,
            &["regulator on reg1", "step"],
        ),
    ];
    for (case, edit, wants) in rows {
        let mut f = load("ieee13");
        edit(&mut f);
        let e = Feeder::new(f)
            .err()
            .unwrap_or_else(|| panic!("{case}: accepted"));
        for want in wants {
            assert!(e.contains(want), "{case}: {e} lacks {want}");
        }
    }
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn tags_match_opendss_8500() {
    let f = load8500();
    let mut fd = Feeder::new(f.clone()).unwrap();
    fd.net.commit().unwrap();
    converge(&mut fd.net);
    (0..30).for_each(|_| {
        fd.net.solve_step();
    });
    let mut t = vec![];
    for _ in 0..7 {
        let s = Instant::now();
        fd.derive();
        t.push(s.elapsed().as_secs_f64() * 1e3);
    }
    t.sort_by(f64::total_cmp);
    let n = f.reference.tags.len();
    let bad = tag_misses(&fd, &f.reference.tags);
    println!(
        "8500: {} tags, derive p50 {:.1} ms, {} off",
        fd.n_tags(),
        t[3],
        bad.len()
    );
    assert!(
        bad.is_empty(),
        "{} of {n} off, e.g. {:?}",
        bad.len(),
        &bad[..bad.len().min(12)]
    );
    assert_tag_counts("ieee8500", &f, &fd);
    assert_eq!(fd.n_tags(), 367_792 + extra_tags(&f));
    assert_eq!(n, 367_792);
}

// ---- writes, restamps, dead sections ----

/// Solve until the feeder says it is converged; the iterations of each call.
fn settle_calls(fd: &mut Feeder) -> Vec<usize> {
    let mut its = vec![];
    loop {
        its.push(fd.solve().unwrap());
        assert!(its.len() < 200, "no convergence");
        if !fd.advance(0.05) {
            return its;
        }
    }
}

fn worst_feeder(fd: &Feeder, f: &FeederFile, v: &[[f64; 2]]) -> f64 {
    worst_pu(&fd.net, f, v)
}

fn idx(fd: &Feeder, tag: &str) -> usize {
    fd.tag_index(tag).unwrap_or_else(|| panic!("no tag {tag}"))
}

/// Apply writes through the checked path of the model; each tag written with the value it had.
fn put_all(fd: &mut Feeder, writes: &Value) -> Vec<(usize, f64)> {
    writes
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            let i = idx(fd, w[0].as_str().unwrap());
            let x = w[1].as_f64().unwrap();
            assert!(fd.writable(i), "{w}");
            fd.check(i, x).unwrap();
            let before = fd.get(i);
            fd.set(i, x);
            (i, before)
        })
        .collect()
}

fn event_class(name: &str) -> &str {
    if name.starts_with("switch phase") {
        "switch phase"
    } else {
        name.split(' ').next().unwrap()
    }
}

/// The reference tags of each event of `events.json`'s neighbour `event-tags.json`: the feeder file's reference for every
/// name of its `tags` (a sample; without it, every tag), with the event's `changed` values by position in those names.
fn event_tags(path: &Path, f: &FeederFile, evs: &[Value]) -> Vec<BTreeMap<String, f64>> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(v["format"], "ferrofire-feeder-event-tags");
    let names: Vec<String> = match v.get("tags") {
        Some(t) => serde_json::from_value(t.clone()).unwrap(),
        None => f.reference.tags.keys().cloned().collect(),
    };
    assert!(!names.is_empty());
    let base: BTreeMap<String, f64> = (names.iter())
        .map(|n| (n.clone(), f.reference.tags[n]))
        .collect();
    let rows = v["events"].as_array().unwrap();
    assert_eq!(rows.len(), evs.len());
    (rows.iter().zip(evs))
        .map(|(row, ev)| {
            assert_eq!(row["name"], ev["name"]);
            let changed: BTreeMap<String, f64> =
                serde_json::from_value(row["changed"].clone()).unwrap();
            assert!(!changed.is_empty(), "{}", ev["name"]);
            let mut want = base.clone();
            for (i, x) in changed {
                want.insert(names[i.parse::<usize>().unwrap()].clone(), x);
            }
            want
        })
        .collect()
}

/// The only per-event tags allowed past `tag_misses`, both on the IEEE 123 and both angles within 0.03 degree (measured
/// at most 0.023): the 1.8 mA no-load current into line l60 (round-off, both solvers), and floating bus 61s's phase 1 with
/// sw6's phase 1 open (OpenDSS keeps 1e-12 S on an open conductor). docs/verification.md, Known differences 13.
fn known_angle_gap(event: &str, tag: &str) -> bool {
    let floating = [
        "bus_61s.voltage_ang_p1",
        "branch_sw6.voltage_ang_dst_p1",
        "transformer_xfm1.voltage_ang_wdg1_p1",
    ];
    tag.starts_with("branch_l60.current_ang_src_")
        || (event == "switch phase 1 open sw6" && floating.contains(&tag))
}

/// Every panel event, from the base state: its writes in one tick, solved to convergence, every node within 1e-3 pu of
/// OpenDSS and every tag of `tags` as `tag_misses` allows; then the writes undone and the base is back. Per class: the
/// worst voltage error and the iterations of the event.
fn events_match(name: &str, f: &FeederFile, evs: &[Value], tags: &[BTreeMap<String, f64>]) {
    assert!(evs.len() > 10);
    assert_eq!(tags.len(), evs.len());
    let mut bad = vec![];
    let mut fd = Feeder::new(f.clone()).unwrap();
    settle_calls(&mut fd);
    let mut per = std::collections::BTreeMap::<String, (f64, usize, usize)>::new();
    let mut times = vec![];
    for (ev, want_tags) in evs.iter().zip(tags) {
        let ev_name = ev["name"].as_str().unwrap();
        let mut undo = vec![];
        for key in ["pre", "writes"] {
            let Some(w) = ev.get(key) else { continue };
            undo.extend(put_all(&mut fd, w));
            if key == "pre" {
                settle_calls(&mut fd);
            }
        }
        let t = Instant::now();
        let its: usize = settle_calls(&mut fd).iter().sum();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        let want: Vec<[f64; 2]> = serde_json::from_value(ev["v"].clone()).unwrap();
        let err = worst_feeder(&fd, f, &want);
        assert!(err < 1e-3, "{name} {ev_name}: {err}");
        // currents through switch lines need the solve well past the stopping rule, as for the base tags
        (0..30).for_each(|_| {
            fd.net.solve_step();
        });
        fd.derive();
        let mut want_tags = want_tags.clone();
        want_tags
            .retain(|t, w| !(known_angle_gap(ev_name, t) && angle_gap(tag(&fd, t), *w) <= 0.03));
        let off = tag_misses(&fd, &want_tags);
        bad.extend(off.into_iter().map(|m| format!("{ev_name}: {m}")));
        let c = per
            .entry(event_class(ev_name).to_string())
            .or_insert((0.0, usize::MAX, 0));
        *c = (c.0.max(err), c.1.min(its), c.2.max(its));
        for &(i, x) in undo.iter().rev() {
            fd.set(i, x);
        }
        settle_calls(&mut fd);
        let back = worst_feeder(&fd, f, &f.reference.v);
        assert!(back < 1e-3, "{name} {ev_name}: the base is back to {back}");
    }
    assert!(
        bad.is_empty(),
        "{name}: {} tags off, e.g. {:#?}",
        bad.len(),
        &bad[..bad.len().min(20)]
    );
    times.sort_by(f64::total_cmp);
    eprintln!(
        "{name}: refactor + solve to converged per event: p50 {:.1} ms, max {:.1} ms",
        times[times.len() / 2],
        times[times.len() - 1]
    );
    for (class, (err, lo, hi)) in per {
        eprintln!("{name}: {class}: worst {err:.2e} pu, {lo} to {hi} iterations");
    }
}

#[test]
fn events_match_opendss_13_123() {
    for name in ["ieee13", "ieee123"] {
        let (f, evs) = (load(name), events(name));
        let path = fixture(name).with_file_name(format!("{name}.event-tags.json"));
        let tags = event_tags(&path, &f, &evs);
        events_match(name, &f, &evs, &tags);
    }
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn events_match_opendss_8500() {
    let f = load8500();
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ieee8500/ieee8500.events.json");
    let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    let evs = v["events"].as_array().unwrap();
    let tags = event_tags(&p.with_file_name("ieee8500.event-tags.json"), &f, evs);
    events_match("ieee8500", &f, evs, &tags);
}

#[test]
fn whole_feeder_dead_and_back() {
    for name in ["ieee13", "ieee123"] {
        let f = load(name);
        let mut fd = Feeder::new(f.clone()).unwrap();
        settle_calls(&mut fd);
        let live = |fd: &Feeder| fd.net.voltages().iter().filter(|v| v.norm() > 1.0).count();
        let all = live(&fd);
        // the substation: the transformer on the source nodes
        let sub = f
            .elements
            .iter()
            .find(|e| {
                e.class == ferrofire::power::feeder::file::Class::Transformer && e.nodes[0] == 0
            })
            .map(|e| idx(&fd, &format!("transformer_{}.active", e.name)))
            .unwrap();
        fd.set(sub, 0.0);
        let its = settle_calls(&mut fd);
        assert!(!fd.advance(0.05), "{name}: converged");
        assert!(fd.net.converged() && its.len() < 5, "{name}: {its:?}");
        // only the source side is left
        let src = f.source.nodes.len();
        assert_eq!(live(&fd), src, "{name}");
        let bus = f
            .buses
            .iter()
            .find(|b| b.nodes.iter().any(|n| f.source.nodes.contains(n)))
            .unwrap();
        assert!(fd.get(idx(&fd, &format!("bus_{}.voltage_mag_p1", bus.name))) > 0.9);
        assert!(f
            .buses
            .iter()
            .filter(|b| !b.nodes.iter().any(|n| f.source.nodes.contains(n)))
            .all(|b| { fd.get(idx(&fd, &format!("bus_{}.voltage_mag_p1", b.name))) == 0.0 }));
        fd.set(sub, 1.0);
        settle_calls(&mut fd);
        assert_eq!(live(&fd), all, "{name}");
        let err = worst_feeder(&fd, &f, &f.reference.v);
        assert!(err < 1e-3, "{name}: back to {err}");
    }
}

#[test]
fn burst_of_writes_refactors_once() {
    let f = load("ieee123");
    let mut fd = Feeder::new(f.clone()).unwrap();
    settle_calls(&mut fd);
    let writes: Vec<(usize, f64)> = [
        "branch_sw3.active",
        "branch_sw4.active",
        "branch_sw7.active",
    ]
    .iter()
    .map(|t| (idx(&fd, t), 1.0 - fd.get(idx(&fd, t))))
    .chain([(idx(&fd, "transformer_reg1a.tap_setting_wdg2"), 1.04375)])
    .collect();
    let mut a = Feeder::new(f.clone()).unwrap();
    settle_calls(&mut a);
    let before = fd.net.refactors();
    for &(i, x) in &writes {
        fd.set(i, x);
    }
    settle_calls(&mut fd);
    assert_eq!(fd.net.refactors(), before + 1);
    // the same writes one per tick land on the same state
    for &(i, x) in &writes {
        a.set(i, x);
        settle_calls(&mut a);
    }
    assert_eq!(a.net.refactors(), before + 4);
    (0..40).for_each(|_| {
        fd.solve().unwrap();
        a.solve().unwrap();
    });
    let want: Vec<[f64; 2]> = a.net.voltages().iter().map(|v| [v.re, v.im]).collect();
    assert!(worst_feeder(&fd, &f, &want) < 1e-6);
    // writing what is already there costs no refactor
    let before = fd.net.refactors();
    for &(i, x) in &writes {
        fd.set(i, x);
    }
    settle_calls(&mut fd);
    assert_eq!(fd.net.refactors(), before);
}

#[test]
fn tap_writes_snap_and_refuse() {
    let f = load("ieee123");
    let mut fd = Feeder::new(f).unwrap();
    let t = idx(&fd, "transformer_reg1a.tap_setting_wdg2");
    assert!(fd.writable(t));
    assert_eq!(fd.tag_kind(t), Kind::Analog);
    for (x, want) in [
        (1.0376, 1.0375),
        (1.0405, 1.0375),
        (1.0407, 1.04375),
        (0.9, 0.9),
        (1.1, 1.1),
    ] {
        assert_eq!(fd.check(t, x), Ok(()), "{x}");
        fd.set(t, x);
        assert!((fd.get(t) - want).abs() < 1e-9, "{x}: {}", fd.get(t));
    }
    let tag = "transformer_reg1a.tap_setting_wdg2";
    for x in [0.89, 1.11, f64::NAN, f64::INFINITY, -1.0] {
        let e = fd.check(t, x).unwrap_err();
        assert_eq!(e, format!("tap {x} outside [0.9, 1.1] for {tag}"));
    }
    // a refused value was not written
    assert!((fd.get(t) - 1.1).abs() < 1e-9);
    // the tap reaches the solution: the step above the base is OpenDSS's, as the events check
    fd.set(t, 1.0375);
    assert!((fd.get(t) - 1.0375).abs() < 1e-9);
}

#[test]
fn only_the_pinned_tags_are_writable() {
    let f = load("ieee123");
    let mut fd = Feeder::new(f.clone()).unwrap();
    settle_calls(&mut fd);
    let writable: Vec<String> = (0..fd.n_tags())
        .filter(|&i| fd.writable(i))
        .map(|i| fd.tag_name(i).to_string())
        .collect();
    use ferrofire::power::feeder::file::Class::*;
    let loads: std::collections::BTreeSet<_> = f.loads.iter().map(|l| &l.load).collect();
    let switches = f
        .elements
        .iter()
        .filter(|e| e.class == Line && e.switch)
        .count();
    let acts = f
        .elements
        .iter()
        .filter(|e| matches!(e.class, Line | Capacitor | Transformer))
        .count();
    assert_eq!(
        writable.len(),
        loads.len() + acts + f.regulators.len() + 3 * switches
    );
    assert!(writable.iter().all(|t| {
        let field = t.split_once('.').unwrap().1;
        field.starts_with("active") || field.starts_with("tap_setting_wdg")
    }));
    for t in [
        "branch_sw1.active_p1",
        "branch_sw1.active_p2",
        "branch_sw1.active_p3",
    ] {
        assert!(writable.contains(&t.to_string()), "{t}");
        assert_eq!(fd.tag_kind(idx(&fd, t)), Kind::Binary);
    }
    // a line that is not a switch has no per-phase tags
    let line = f
        .elements
        .iter()
        .find(|e| e.class == Line && !e.switch)
        .unwrap();
    assert_eq!(
        fd.tag_index(&format!("branch_{}.active_p1", line.name)),
        None
    );
    // a regulator's other winding, a plain transformer's taps and any reading are read-only
    for t in [
        "transformer_reg1a.tap_setting_wdg1",
        "branch_sw1.real_power_src_p1",
        "bus_150.voltage_mag_p1",
    ] {
        let i = idx(&fd, t);
        assert!(!fd.writable(i), "{t}");
        assert_eq!(fd.check(i, 1e9), Ok(()));
        let before = fd.get(i);
        fd.set(i, 7.0);
        assert_eq!(fd.get(i), before, "{t}");
    }
    let plain = f
        .elements
        .iter()
        .find(|e| e.class == Transformer && !f.regulators.iter().any(|r| r.transformer == e.name))
        .unwrap();
    for w in [1, 2] {
        assert!(!fd.writable(idx(
            &fd,
            &format!("transformer_{}.tap_setting_wdg{w}", plain.name)
        )));
    }
}

#[test]
fn writes_reach_the_active_tags() {
    let f = load("ieee123");
    let mut fd = Feeder::new(f.clone()).unwrap();
    settle_calls(&mut fd);
    let (p1, p2, all) = (
        idx(&fd, "branch_sw1.active_p1"),
        idx(&fd, "branch_sw1.active_p2"),
        idx(&fd, "branch_sw1.active"),
    );
    assert_eq!([fd.get(p1), fd.get(p2), fd.get(all)], [1.0; 3]);
    fd.set(p1, 0.0);
    settle_calls(&mut fd);
    assert_eq!([fd.get(p1), fd.get(p2), fd.get(all)], [0.0, 1.0, 1.0]);
    fd.set(all, 0.0);
    settle_calls(&mut fd);
    assert_eq!([fd.get(p1), fd.get(p2), fd.get(all)], [0.0, 0.0, 0.0]);
    fd.set(all, 1.0);
    fd.set(p1, 1.0);
    settle_calls(&mut fd);
    assert_eq!([fd.get(p1), fd.get(p2), fd.get(all)], [1.0; 3]);
    // a load and a capacitor
    let load = f
        .loads
        .iter()
        .find(|l| l.a >= 0 && f.nodes[l.a as usize].ends_with(".1"))
        .unwrap()
        .load
        .clone();
    let (la, lp) = (
        idx(&fd, &format!("load_{load}.active")),
        idx(&fd, &format!("load_{load}.real_power_p1")),
    );
    let was = [fd.get(la), fd.get(lp)];
    assert_eq!(was[0], 1.0);
    fd.set(la, 0.0);
    settle_calls(&mut fd);
    assert_eq!([fd.get(la), fd.get(lp)], [0.0, 0.0]);
    fd.set(la, 1.0);
    settle_calls(&mut fd);
    assert!((fd.get(lp) - was[1]).abs() < 1e-3 * was[1].abs().max(1.0));
    let cap = idx(&fd, "shunt_c83.active");
    fd.set(cap, 0.0);
    settle_calls(&mut fd);
    assert_eq!(fd.get(cap), 0.0);
    assert_eq!(fd.get(idx(&fd, "shunt_c83.reactive_power_p1")), 0.0);
}

#[test]
fn bad_regulator_ranges_and_duplicates_are_refused() {
    type Edit = fn(&mut FeederFile);
    let rows: [(&str, Edit, &str); 5] = [
        (
            "winding-3",
            |f| f.regulators[0].winding = 3,
            "has no tap tag",
        ),
        (
            "min-0",
            |f| f.regulators[0].min = 0.0,
            "positive, finite and ordered",
        ),
        (
            "tap-0",
            |f| f.regulators[0].tap = 0.0,
            "positive, finite and ordered",
        ),
        (
            "max-below-min",
            |f| f.regulators[0].max = f.regulators[0].min - 0.1,
            "ordered",
        ),
        (
            "duplicate",
            |f| {
                let r = f.regulators[0].clone();
                f.regulators.push(r)
            },
            "regulated twice",
        ),
    ];
    for (case, edit, want) in rows {
        let mut f = load("ieee123");
        edit(&mut f);
        let e = Feeder::new(f)
            .err()
            .unwrap_or_else(|| panic!("{case}: accepted"));
        assert!(e.contains(want), "{case}: {e} lacks {want}");
    }
}

#[test]
fn a_tap_never_snaps_outside_its_range() {
    let mut f = load("ieee123");
    // the range ends between grid points: 1.0375 is past 1.036, 0.9625 past 0.964
    f.regulators[0].min = 0.964;
    f.regulators[0].max = 1.036;
    f.regulators[0].tap = 1.0;
    let w = f.regulators[0].winding;
    let tag = format!(
        "transformer_{}.tap_setting_wdg{w}",
        f.regulators[0].transformer
    );
    let mut fd = Feeder::new(f).unwrap();
    let i = idx(&fd, &tag);
    for x in [1.036, 0.964] {
        fd.check(i, x).unwrap();
        fd.set(i, x);
        let got = fd.get(i);
        assert!((0.964..=1.036).contains(&got), "{x} snapped to {got}");
    }
}

// ---- task 6: the feeder as a model ----

use ferrofire::model::{Model, Value as Tv};

fn fixture_model(feeder: &str, extra: &str) -> String {
    format!(
        "version: 1\ndt: 0.05\npower:\n  feeder: {}\n{extra}",
        fixture(feeder).display()
    )
}

fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag).unwrap_or_else(|| panic!("no tag {tag}")) {
        Tv::Analog(x) => x,
        Tv::Binary(_) => panic!("{tag} is binary"),
    }
}

fn run(m: &mut Model, steps: usize) {
    for _ in 0..steps {
        m.step(0.05);
    }
}

#[test]
fn feeder_model_loads_runs_and_writes() {
    let mut m = Model::load(&fixture_model("ieee13", "")).unwrap();
    run(&mut m, 5);
    assert!(m.converged());
    assert!(m.tags().count() > 1000);
    let base = analog(&m, "bus_634.voltage_mag_p1");
    assert!((0.9..1.1).contains(&base), "{base} pu");
    assert!(m.writable("branch_632633.active"));
    assert!(!m.writable("bus_634.voltage_mag_p1"));
    assert_eq!(m.get("branch_632633.active"), Some(Tv::Binary(true)));
    assert!(m
        .apply_writes(&[("branch_632633.active".into(), Tv::Binary(false))])
        .is_empty());
    run(&mut m, 5);
    assert!(m.converged());
    assert_eq!(m.get("branch_632633.active"), Some(Tv::Binary(false)));
    let dead = analog(&m, "bus_634.voltage_mag_p1");
    assert!(dead < 1e-3, "{dead} against {base}");
    // closing it again brings the section back
    m.apply_writes(&[("branch_632633.active".into(), Tv::Binary(true))]);
    run(&mut m, 5);
    let back = analog(&m, "bus_634.voltage_mag_p1");
    assert!((back - base).abs() < 1e-3 * base, "{back} against {base}");
    // a write outside the range of the regulator is refused
    let tap = "transformer_reg1.tap_setting_wdg2";
    assert!(m.writable(tap));
    assert_eq!(m.apply_writes(&[(tap.into(), Tv::Analog(9.0))]), [tap]);
    assert!(m.apply_writes(&[(tap.into(), Tv::Analog(1.0))]).is_empty());
    // and a write over the wire is judged by the same range
    let spec = m.write_spec(tap).unwrap();
    assert!(
        spec.min < 1.0 && 1.0 < spec.max && spec.max < 2.0,
        "{spec:?}"
    );
    assert!(spec.check(tap, Tv::Analog(9.0)).is_err());
    let none = m.write_spec("branch_632633.active").unwrap();
    assert_eq!((none.min, none.max), (f64::NEG_INFINITY, f64::INFINITY));
}

#[test]
fn feeder_drive_writes_a_writable_tag() {
    let y = fixture_model("ieee13", "  drive:\n    branch_632633.active: go\n");
    let y = format!(
        "{y}inputs:\n  go: {{type: binary, default: true}}\noutputs:\n  go: {{type: binary}}\n"
    );
    let mut m = Model::load(&y).unwrap();
    run(&mut m, 1);
    assert_eq!(m.get("branch_632633.active"), Some(Tv::Binary(true)));
    m.apply_writes(&[("go".into(), Tv::Binary(false))]);
    run(&mut m, 4);
    assert_eq!(m.get("branch_632633.active"), Some(Tv::Binary(false)));
}

#[test]
fn feeder_refuses_balanced_keys() {
    for (key, line) in [
        ("islands", "  islands: fail\n"),
        ("dc_fallback", "  dc_fallback: true\n"),
        ("enforce_q_lims", "  enforce_q_lims: true\n"),
        ("ramp", "  ramp: {rate: 1}\n"),
        ("tags", "  tags: pypower\n"),
    ] {
        let e = Model::load(&fixture_model("ieee13", line)).err().unwrap();
        assert!(
            e.contains(&format!("power.{key} does not apply to a feeder")),
            "{key}: {e}"
        );
    }
}

#[test]
fn exactly_one_power_source() {
    let want = "power: exactly one of case, inline or feeder is required";
    let f = fixture("ieee13");
    let both = format!(
        "version: 1\ndt: 0.05\npower:\n  feeder: {}\n  case: x.m\n",
        f.display()
    );
    assert!(Model::load(&both).err().unwrap().contains(want));
    let none = "version: 1\ndt: 0.05\npower:\n  max_interval: 1\n";
    assert!(Model::load(none).err().unwrap().contains(want));
}

#[test]
fn a_feeder_file_that_will_not_load_names_itself() {
    let y = "version: 1\ndt: 0.05\npower:\n  feeder: /no/such.feeder.json\n";
    assert!(Model::load(y)
        .err()
        .unwrap()
        .contains("/no/such.feeder.json"));
}

#[test]
fn a_refused_tap_is_never_applied() {
    let tap = "transformer_reg1.tap_setting_wdg2";
    let y = fixture_model(
        "ieee13",
        "  drive:\n    transformer_reg1.tap_setting_wdg2: bad\n",
    );
    let y = format!(
        "{y}inputs:\n  bad: {{type: analog, default: 0}}\noutputs:\n  bad: {{type: analog}}\n"
    );
    let mut m = Model::load(&y).unwrap();
    let base = analog(&m, tap);
    // a drive of 0 (and then 9) would panic in set_tap or leave the range; both are skipped
    for x in [0.0, 9.0, -1.0] {
        m.apply_writes(&[("bad".into(), Tv::Analog(x))]);
        run(&mut m, 2);
        assert_eq!(analog(&m, tap), base, "drive {x}");
    }
    // a write over the model's own interface is refused the same way: reported back, not applied
    let r = m.apply_writes(&[(tap.into(), Tv::Analog(9.0))]);
    assert_eq!(r, [tap]);
    assert_eq!(analog(&m, tap), base);
    assert!(m
        .apply_writes(&[(tap.into(), Tv::Analog(base + 0.00625))])
        .is_empty());
    assert!((analog(&m, tap) - (base + 0.00625)).abs() < 1e-9);
}

#[test]
fn the_model_reports_the_feeders_iterations_and_costs() {
    let mut m = Model::load(&fixture_model("ieee123", "")).unwrap();
    run(&mut m, 3);
    let n = m.iterations().unwrap();
    assert!((1..=20).contains(&n), "{n}");
    let before: Vec<(String, Tv)> = m
        .snapshot()
        .into_iter()
        .map(|(t, v)| (t.to_string(), v))
        .collect();
    let c = m.grid_cost().unwrap().unwrap();
    assert!(c.refactor > 0.0 && c.solve > 0.0 && c.derive > 0.0, "{c:?}");
    assert!((1..=20).contains(&c.iterations), "{c:?}");
    assert!(
        m.converged(),
        "the timed solve leaves the feeder where it was"
    );
    let again = analog(&m, "bus_150.voltage_mag_p1");
    assert!((0.9..1.1).contains(&again), "{again}");
    // the timed refactor, solve and derive leave the published values where they were
    for ((t, a), (_, b)) in before.iter().zip(m.snapshot()) {
        match (*a, b) {
            (Tv::Analog(a), Tv::Analog(b)) => {
                assert!((a - b).abs() <= 1e-9 * a.abs().max(1.0), "{t}: {a} {b}")
            }
            (a, b) => assert_eq!(a, b, "{t}"),
        }
    }
    // a balanced model has neither
    let mut b =
        Model::load("version: 1\ndt: 0.1\noutputs:\n  x: {type: analog, expr: \"1\"}\n").unwrap();
    assert_eq!((b.iterations(), b.grid_cost()), (None, Ok(None)));
}

#[test]
fn the_worst_tick_adds_up() {
    let c = ferrofire::power::Cost {
        refactor: 0.01,
        solve: 0.06,
        iterations: 3,
        derive: 0.002,
    };
    // 0.01 + 30 * (0.06 / 3) + 0.002 + 0.5
    assert!((c.worst(0.5) - 1.112).abs() < 1e-12, "{}", c.worst(0.5));
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn ieee8500_model_scans_and_runs() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/models/ieee8500.yaml");
    let yaml = std::fs::read_to_string(&path).unwrap();
    let t = Instant::now();
    let mut m = Model::load_in(&yaml, path.parent()).unwrap();
    println!(
        "8500 model: {} tags, load {:.2} s",
        m.tags().count(),
        t.elapsed().as_secs_f64()
    );
    // pybennu's 367,792 numeric tags, the binary `active` tags and a switch line's three phases
    assert!(m.tags().count() >= 367_792 + 3 * 33, "{}", m.tags().count());
    assert_eq!(m.publish_slices.len(), 1);
    let t = Instant::now();
    let w = ferrofire::bench::writables(&m);
    let scan = t.elapsed();
    println!(
        "8500 writable scan: {scan:?}, {} binary {} analog",
        w.binary.len(),
        w.analog.len()
    );
    assert!(scan < std::time::Duration::from_secs(1), "{scan:?}");
    for _ in 0..40 {
        m.step(0.05);
    }
    assert!(m.converged());
    println!(
        "8500 model: {:?} iterations in the last solve",
        m.iterations()
    );
    let v = analog(&m, "bus_l2673322.voltage_mag_p1");
    assert!((0.9..1.1).contains(&v), "{v}");
    // the predicted worst tick, as `ferrofire check` prints it
    for l in ferrofire::bench::predict(&yaml, path.parent(), m.dt).unwrap() {
        println!("8500 {l}");
    }
}

// The feeder report from a snapshot.

fn reported(fd: &Feeder) -> FeederReport {
    report(&fd.snapshot())
}

/// The ieee13 feeder with the section past the switch `branch_671692` open, settled.
fn cut() -> Feeder {
    let mut fd = solved(load("ieee13"));
    fd.set(idx(&fd, "branch_671692.active"), 0.0);
    settle(&mut fd);
    fd
}

fn of_kind(r: &FeederReport, kinds: &[ViolationKind]) -> Vec<Violation> {
    let mut v = r.violations.clone();
    v.retain(|x| kinds.contains(&x.kind));
    v
}

const VOLTAGE: [ViolationKind; 2] = [ViolationKind::LowVoltage, ViolationKind::HighVoltage];

/// ieee13 with `edit` applied to the element `name` before the feeder is built.
fn rated(name: &str, edit: impl FnOnce(&mut ferrofire::power::feeder::file::Element)) -> Feeder {
    let mut f = load("ieee13");
    let e = element(&f, name);
    edit(&mut f.elements[e]);
    solved(f)
}

#[test]
fn every_phase_node_gets_one_row_named_bus_dot_node() {
    let f = load("ieee13");
    let want = f
        .buses
        .iter()
        .flat_map(|b| &b.phases)
        .filter(|p| (1..=3).contains(*p))
        .count();
    let r = reported(&solved(f.clone()));
    assert_eq!(r.nodes.len(), want);
    let b = f.buses.iter().find(|b| b.name == "645").unwrap();
    let first = format!("bus_645.{}", b.phases[0]);
    assert_eq!(r.nodes.iter().filter(|n| n.node == first).count(), 1);
}

#[test]
fn node_rows_match_their_published_bus_tag() {
    let f = load("ieee13");
    let fd = solved(f.clone());
    let r = reported(&fd);
    let tagged: Vec<_> = r
        .nodes
        .iter()
        .filter_map(|n| Some((n, n.tag.as_ref()?)))
        .collect();
    assert!(tagged.len() > 20);
    for (n, t) in tagged {
        assert!((fd.get(idx(&fd, t)) - n.vm).abs() < 1e-12, "{}", n.node);
    }
    // Decision 11: the tag follows the position in the bus, not the node number
    let b = f.buses.iter().find(|b| b.name == "645").unwrap();
    assert!(b.phases == [3, 2] || b.phases == [2, 3]);
    let first = r
        .nodes
        .iter()
        .find(|n| n.node == format!("bus_645.{}", b.phases[0]))
        .unwrap();
    assert_eq!(first.tag.as_deref(), Some("bus_645.voltage_mag_p1"));
}

#[test]
fn limits_judge_every_live_node() {
    let mut fd = solved(load("ieee13"));
    fd.vlim = (0.5, 1.0);
    let r = reported(&fd);
    assert!(r.nodes.iter().all(|n| n.status != BusStatus::Low));
    let high: Vec<_> = r
        .nodes
        .iter()
        .filter(|n| n.status == BusStatus::High)
        .collect();
    assert!(!high.is_empty() && high.iter().all(|n| n.vm > 1.0));
    assert_eq!(
        r.nodes.iter().filter(|n| n.vm > 1.0).count(),
        high.len(),
        "every live node over the limit"
    );
    let want: Vec<_> = high
        .iter()
        .map(|n| {
            (
                n.node.clone(),
                n.vm,
                n.tag.iter().cloned().collect::<Vec<_>>(),
            )
        })
        .collect();
    let mut got: Vec<_> = of_kind(&r, &VOLTAGE)
        .into_iter()
        .map(|v| {
            assert_eq!((v.kind, v.limit), (ViolationKind::HighVoltage, 1.0));
            (v.element, v.value, v.tags)
        })
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want = want;
    want.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, want);
    fd.vlim = (0.5, 2.0);
    assert!(of_kind(&reported(&fd), &VOLTAGE).is_empty());
    fd.vlim = (1.0, 2.0);
    let r = reported(&fd);
    let low: Vec<_> = r
        .nodes
        .iter()
        .filter(|n| n.status == BusStatus::Low)
        .collect();
    assert!(!low.is_empty() && low.iter().all(|n| n.vm < 1.0 && n.vm > 0.0));
    let v = of_kind(&r, &VOLTAGE);
    assert_eq!(v.len(), low.len());
    assert!(v
        .iter()
        .all(|v| (v.kind, v.limit) == (ViolationKind::LowVoltage, 1.0)));
}

#[test]
fn a_dead_section_is_dead_not_low_voltage() {
    let r = reported(&cut());
    for bus in ["bus_692.", "bus_675."] {
        let rows: Vec<_> = r.nodes.iter().filter(|n| n.node.starts_with(bus)).collect();
        assert!(!rows.is_empty(), "{bus}");
        assert!(
            rows.iter()
                .all(|n| n.status == BusStatus::Dead && n.vm == 0.0),
            "{bus}"
        );
        assert!(
            r.violations.iter().all(|v| !v.element.starts_with(bus)),
            "{bus}"
        );
    }
    assert!(r.nodes.iter().any(|n| n.status == BusStatus::Ok));
}

/// The largest of the element's terminal 1 current tags: `prefix` is `branch_<line>.current_mag_src` or
/// `transformer_<name>.current_mag_wdg1`.
fn tag_amps(fd: &Feeder, prefix: &str) -> f64 {
    (1..=3)
        .filter_map(|n| fd.tag_index(&format!("{prefix}_p{n}")))
        .map(|i| fd.get(i))
        .fold(0.0, f64::max)
}

fn current_prefix(device: &str) -> String {
    match device.starts_with("branch_") {
        true => format!("{device}.current_mag_src"),
        false => format!("{device}.current_mag_wdg1"),
    }
}

#[test]
fn loading_is_terminal_one_amps_over_norm_amps() {
    let fd = solved(load("ieee13"));
    let r = reported(&fd);
    let rated: Vec<_> = r.elements.iter().filter(|e| e.loading.is_some()).collect();
    assert!(rated.len() > 5);
    for e in rated {
        let amps = tag_amps(&fd, &current_prefix(&e.device));
        assert!(amps > 0.0 && (e.amps - amps).abs() < 1e-9, "{}", e.device);
        let want = 100.0 * amps / e.norm_amps.unwrap();
        assert!((e.loading.unwrap() - want).abs() < 1e-9, "{}", e.device);
    }
}

#[test]
fn switches_and_regulators_are_not_rated() {
    let r = reported(&solved(load("ieee13")));
    let row = |d: &str| r.elements.iter().find(|e| e.device == d).unwrap();
    let unrated = [
        ("branch_671692", ElemRole::Switch),
        ("transformer_reg1", ElemRole::Regulator),
        ("transformer_reg2", ElemRole::Regulator),
        ("transformer_reg3", ElemRole::Regulator),
    ];
    for (d, role) in unrated {
        let e = row(d);
        assert_eq!(e.role, role, "{d}");
        assert_eq!(
            (e.norm_amps, e.emerg_amps, e.loading),
            (None, None, None),
            "{d}"
        );
    }
    assert_eq!(row("transformer_xfm1").role, ElemRole::Transformer);
    assert_eq!(row("branch_650632").role, ElemRole::Line);
}

#[test]
fn an_overload_is_a_thermal_violation_naming_its_current_tag() {
    let mut f = load("ieee13");
    for (name, amps) in [("650632", 1.0), ("632670", 0.0)] {
        let e = element(&f, name);
        f.elements[e].norm_amps = Some(amps);
    }
    let r = reported(&solved(f));
    let row = |d: &str| r.elements.iter().find(|e| e.device == d).unwrap();
    let hot = row("branch_650632");
    assert!(hot.loading.unwrap() > 100.0 && hot.phase >= 1);
    let v = r
        .violations
        .iter()
        .find(|v| v.element == "branch_650632")
        .unwrap();
    assert_eq!(v.kind, ViolationKind::Thermal);
    assert_eq!((v.value, v.limit), (hot.loading.unwrap(), 100.0));
    assert_eq!(
        v.tags,
        [format!("branch_650632.current_mag_src_p{}", hot.phase)]
    );
    assert_eq!(row("branch_632670").loading, None);
    assert!(r.violations.iter().all(|v| v.element != "branch_632670"));
}

#[test]
fn a_loading_of_exactly_100_is_not_a_violation() {
    let amps = reported(&solved(load("ieee13")))
        .elements
        .iter()
        .find(|e| e.device == "branch_650632")
        .unwrap()
        .amps;
    let r = reported(&rated("650632", |e| e.norm_amps = Some(amps)));
    let e = r
        .elements
        .iter()
        .find(|e| e.device == "branch_650632")
        .unwrap();
    assert_eq!(e.loading, Some(100.0));
    assert!(r.violations.iter().all(|v| v.element != "branch_650632"));
}

#[test]
fn a_version_1_file_reports_ratings_unknown() {
    let mut f = load("ieee13");
    f.version = 1;
    f.elements
        .iter_mut()
        .for_each(|e| (e.norm_amps, e.emerg_amps) = (None, None));
    let v1 = reported(&solved(f));
    let v2 = reported(&solved(load("ieee13")));
    assert!(!v1.ratings && v2.ratings);
    assert!(v1.elements.iter().all(|e| e.loading.is_none()));
    assert!(of_kind(&v1, &[ViolationKind::Thermal]).is_empty());
    assert!(!of_kind(&v2, &[ViolationKind::Thermal]).is_empty());
    assert_eq!(of_kind(&v1, &VOLTAGE), of_kind(&v2, &VOLTAGE));
}

#[test]
fn a_disabled_element_keeps_its_rating_but_has_no_loading_and_no_violation() {
    let mut fd = rated("632670", |e| e.enabled = false);
    let find = |r: &FeederReport| {
        r.elements
            .iter()
            .find(|e| e.device == "branch_632670")
            .unwrap()
            .clone()
    };
    let e = find(&reported(&fd));
    assert_eq!((e.on, e.amps, e.phase), (false, 0.0, 0));
    assert!(e.norm_amps.is_some() && e.emerg_amps.is_some());
    assert_eq!(e.loading, None);
    assert!(reported(&fd)
        .violations
        .iter()
        .all(|v| v.element != "branch_632670"));
    fd.set(idx(&fd, "branch_632670.active"), 1.0);
    settle(&mut fd);
    let e = find(&reported(&fd));
    let amps = tag_amps(&fd, &current_prefix("branch_632670"));
    assert!(e.on && amps > 0.0);
    assert!((e.loading.unwrap() - 100.0 * amps / e.norm_amps.unwrap()).abs() < 1e-9);
}

#[test]
fn nan_in_a_snapshot_serializes_as_null_and_gives_no_violation() {
    let mut s = solved(load("ieee13")).snapshot();
    s.converged = false;
    s.vm[0] = f64::NAN;
    s.va[0] = f64::NAN;
    s.amps[0] = [f64::NAN; 3];
    let v = serde_json::to_value(report(&s)).unwrap();
    assert!(v["nodes"][0]["vm"].is_null() && v["nodes"][0]["va"].is_null());
    assert!(v["elements"][0]["amps"].is_null());
    assert_eq!(v["violations"], json!([]));
}

#[test]
fn a_feeder_that_has_not_converged_reports_it_and_no_violations() {
    let mut fd = solved(load("ieee13"));
    assert!(!reported(&fd).violations.is_empty());
    fd.set(idx(&fd, "branch_671692.active"), 0.0);
    let r = reported(&fd);
    assert!(!r.converged);
    assert_eq!(r.error.as_deref(), Some(FEEDER_UNSOLVED));
    assert!(r.violations.is_empty() && !r.nodes.is_empty());
}

#[test]
fn the_feeder_report_serializes_without_nan() {
    let v = serde_json::to_value(reported(&cut())).unwrap();
    let rows = |k: &str, fields: &[&str]| {
        let rows = v[k].as_array().unwrap();
        assert!(!rows.is_empty());
        for r in rows {
            for f in fields {
                assert!(r[*f].is_number(), "{k} {f}: {r}");
            }
        }
    };
    rows("nodes", &["vm", "va", "kv"]);
    rows("elements", &["amps", "phase"]);
}

/// The reference's `(kind, element)` violations with the elements whose OpenDSS value is within one gate of its limit left out.
fn reference_violations(raw: &Value, near: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<_> = raw["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v[0].as_str().unwrap().to_string(),
                v[1].as_str().unwrap().to_string(),
            )
        })
        .filter(|(_, e)| !near.contains(e))
        .collect();
    out.sort();
    out
}

#[test]
fn report_matches_opendss_13_123() {
    // 10x the measured worst spread (vm 1.0e-8 pu on ieee123, loading 1.6e-6 percent on ieee13); the first gates were
    // 1e-3 pu and 0.1 percent
    const VM_GATE: f64 = 1.1e-7;
    const LOADING_GATE: f64 = 1.7e-5;
    for name in ["ieee13", "ieee123"] {
        let fixture = raw(name);
        let want = &fixture["reference"]["report"];
        let mut fd = solved(load(name));
        fd.vlim = (
            want["vmin"].as_f64().unwrap(),
            want["vmax"].as_f64().unwrap(),
        );
        let r = reported(&fd);
        let (mut dv, mut dl) = (0.0_f64, 0.0_f64);
        let mut near = vec![];
        let ref_nodes = want["nodes"].as_object().unwrap();
        assert_eq!(r.nodes.len(), ref_nodes.len(), "{name}: node rows");
        for n in &r.nodes {
            let x = ref_nodes[&n.node]
                .as_f64()
                .unwrap_or_else(|| panic!("{} missing", n.node));
            dv = dv.max((n.vm - x).abs());
            assert!(
                (n.vm - x).abs() < VM_GATE,
                "{name} {} {} vs {x}",
                n.node,
                n.vm
            );
            if (x - fd.vlim.0).abs() < VM_GATE || (x - fd.vlim.1).abs() < VM_GATE {
                near.push(n.node.clone());
            }
        }
        let ref_load = want["loading"].as_object().unwrap();
        let rows: Vec<_> = r.elements.iter().filter(|e| e.loading.is_some()).collect();
        assert_eq!(rows.len(), ref_load.len(), "{name}: loading rows");
        for e in rows {
            let x = ref_load[&e.device]
                .as_f64()
                .unwrap_or_else(|| panic!("{} missing", e.device));
            let got = e.loading.unwrap();
            dl = dl.max((got - x).abs());
            assert!(
                (got - x).abs() < LOADING_GATE,
                "{name} {} {got} vs {x}",
                e.device
            );
            if (x - 100.0).abs() < LOADING_GATE {
                near.push(e.device.clone());
            }
        }
        let mut got: Vec<_> = r
            .violations
            .iter()
            .map(|v| {
                (
                    serde_json::to_value(v.kind)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_string(),
                    v.element.clone(),
                )
            })
            .filter(|(_, e)| !near.contains(e))
            .collect();
        got.sort();
        assert_eq!(got, reference_violations(want, &near), "{name}");
        println!("{name}: worst vm spread {dv:.2e}, worst loading spread {dl:.2e}, dropped near the limit {near:?}");
    }
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn snapshot_and_report_time_8500() {
    let fd = solved(load8500());
    let t = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(fd.snapshot());
    }
    let snap = t.elapsed() / 100;
    let s = fd.snapshot();
    let t = Instant::now();
    let r = report(&s);
    let rep = t.elapsed();
    println!(
        "8500 snapshot (mean of 100): {snap:?}, report: {rep:?}, {} node rows",
        r.nodes.len()
    );
    assert!(snap < std::time::Duration::from_millis(5), "{snap:?}");
}

// ---- the model's own voltage limits ----

/// The limits (vmin, vmax) the ieee13 model puts in its snapshot, given the `power:` keys in `extra`.
fn limits(extra: &str) -> (f64, f64) {
    let m = Model::load(&fixture_model("ieee13", extra)).unwrap();
    match m.power_snapshot().unwrap() {
        Snap::Feeder(s) => (s.vmin, s.vmax),
        Snap::Balanced(_) => panic!("a feeder gave a balanced snapshot"),
    }
}

#[test]
fn power_vmin_and_vmax_set_the_feeder_limits() {
    assert_eq!(limits("  vmin: 0.9\n  vmax: 1.1\n"), (0.9, 1.1));
    assert_eq!(limits(""), RANGE_A);
    assert_eq!(limits("  vmax: 1.08\n"), (0.95, 1.08));
    assert_eq!(limits("  vmin: 0.9\n"), (0.9, 1.05));
}

#[test]
fn bad_power_vmin_or_vmax_is_refused() {
    for (extra, text) in [
        ("  vmin: 1.1\n", "power.vmin 1.1 and power.vmax 1.05"),
        ("  vmin: 0\n", "power.vmin 0 and power.vmax 1.05"),
        ("  vmax: .nan\n", "power.vmin 0.95 and power.vmax NaN"),
        ("  vmax: .inf\n", "power.vmin 0.95 and power.vmax inf"),
        ("  vmin: 1\n  vmax: 1\n", "power.vmin 1 and power.vmax 1"),
    ] {
        let e = Model::load(&fixture_model("ieee13", extra))
            .err()
            .unwrap_or_else(|| panic!("{extra:?} accepted"));
        assert!(e.contains(text), "{extra:?}: {e}");
        assert!(e.contains(": need 0 < vmin < vmax"), "{extra:?}: {e}");
    }
}

#[test]
fn power_vmin_on_a_balanced_case_is_refused() {
    let inline = "  inline:\n    buses: [{id: 1, type: slack}]\n    branches: []\n    gens: []\n";
    for key in ["vmin: 0.9", "vmax: 1.1"] {
        let y = format!("version: 1\ndt: 0.05\npower:\n  {key}\n{inline}");
        let e = Model::load(&y).err().unwrap();
        assert!(
            e.contains(
                "power.vmin and power.vmax apply only to a feeder. A balanced case uses the VMIN and VMAX of each bus."
            ),
            "{key}: {e}"
        );
    }
}

// ---- the controls, against OpenDSS in time mode (tools/dss-export/timeseries.py) ----

/// `feeder` with the control sections of an OpenDSS run, and that run.
fn controlled(feeder: &Path, run: &Path, tag: &str) -> (Feeder, Value) {
    let bytes = std::fs::read(run).unwrap_or_else(|e| panic!("{}: {e}", run.display()));
    let run: Value = serde_json::from_slice(&bytes).unwrap();
    let mut f: Value = serde_json::from_slice(&std::fs::read(feeder).unwrap()).unwrap();
    for key in ["reg_controls", "cap_controls"] {
        f[key] = run[key].clone();
    }
    let path = std::env::temp_dir().join(format!("ff-controls-{tag}-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec(&f).unwrap()).unwrap();
    let fd = Feeder::new(read(&path).unwrap_or_else(|e| panic!("{e}"))).unwrap();
    std::fs::remove_file(&path).unwrap();
    (fd, run)
}

/// Run the feeder through the run's load steps as `Model::step` does, and hold it to the acceptance: every tap within
/// one position of OpenDSS at every step, every change the same one on the same step as OpenDSS, equal final states.
/// `after` writes after `advance`, as `power.drive` does; a protocol's writes come before it.
fn assert_follows(mut fd: Feeder, run: &Value, after: bool) {
    let dt = run["dt"].as_f64().unwrap();
    let steps = run["steps"].as_u64().unwrap();
    let initial = run["initial"].as_object().unwrap();
    let index = |fd: &Feeder, t: &str| fd.tag_index(t).unwrap_or_else(|| panic!("no tag {t}"));
    let rows = |key: &str| -> Vec<(u64, String, f64)> {
        serde_json::from_value(run[key].clone()).unwrap()
    };
    let (writes, want) = (rows("writes"), rows("changes"));
    let tags: Vec<(&String, usize)> = initial.keys().map(|t| (t, index(&fd, t))).collect();
    let mut theirs: Vec<f64> = initial.values().map(|v| v.as_f64().unwrap()).collect();
    let mut mine = theirs.clone();
    let mut got: Vec<(u64, String, f64)> = vec![];
    let (mut w, mut c, mut worst_tap) = (0, 0, 0.0f64);
    for k in 0..=steps {
        let mut dirty = k == 0;
        if after && k > 0 {
            dirty |= fd.advance(dt);
        }
        while w < writes.len() && writes[w].0 == k {
            dirty = true;
            fd.set(index(&fd, &writes[w].1), writes[w].2);
            w += 1;
        }
        if !after && k > 0 {
            dirty |= fd.advance(dt);
        }
        if dirty {
            fd.solve().unwrap();
        }
        while k == 0 && !fd.net.converged() {
            fd.solve().unwrap();
        }
        assert!(fd.net.converged(), "step {k} did not converge");
        while c < want.len() && want[c].0 == k {
            theirs[tags.iter().position(|t| *t.0 == want[c].1).unwrap()] = want[c].2;
            c += 1;
        }
        for (n, &(t, i)) in tags.iter().enumerate() {
            let now = fd.get(i);
            if (now - mine[n]).abs() > 1e-6 {
                got.push((k, t.clone(), now));
                mine[n] = now;
            }
            if t.contains(".tap_") {
                let (lo, hi) = fd.limits(i);
                assert!(lo < hi);
                let apart = (now - theirs[n]).abs() / 0.00625;
                assert!(
                    apart < 1.0 + 1e-3,
                    "step {k}: {t} {now} against OpenDSS {}",
                    theirs[n]
                );
                worst_tap = worst_tap.max(apart);
            }
        }
    }
    for &(t, _) in &tags {
        let of = |all: &[(u64, String, f64)]| -> Vec<(u64, f64)> {
            all.iter()
                .filter(|r| r.1 == *t)
                .map(|r| (r.0, r.2))
                .collect()
        };
        let (a, b) = (of(&got), of(&want));
        assert_eq!(
            a.len(),
            b.len(),
            "{t}: ferrofire {a:?} against OpenDSS {b:?}"
        );
        for (a, b) in a.iter().zip(&b) {
            assert!(
                (a.1 - b.1).abs() < 1e-6 && a.0 == b.0,
                "{t}: {a:?} against OpenDSS {b:?}"
            );
        }
    }
    for (n, t) in tags.iter().enumerate() {
        assert!(
            (mine[n] - theirs[n]).abs() < 1e-6,
            "{}: final {} against {}",
            t.0,
            mine[n],
            theirs[n]
        );
    }
    println!(
        "{}: {steps} steps of {dt} s, {} changes, worst tap gap {worst_tap:.2}",
        run["scenario"],
        got.len()
    );
}

#[test]
fn controls_follow_opendss_time_mode_13_123() {
    let runs = [
        ("ieee13", "ieee13"),
        ("ieee13", "ieee13-due"),
        ("ieee123", "ieee123"),
        ("ieee123", "ieee123-due"),
        ("ieee123", "ieee123-dense"),
    ];
    for (name, scenario) in runs {
        let run = fixture(name).with_file_name(format!("{scenario}.controls.json"));
        for after in [false, true] {
            let (fd, run) = controlled(&fixture(name), &run, scenario);
            assert_follows(fd, &run, after);
        }
    }
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn controls_follow_opendss_time_mode_8500() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ieee8500");
    let runs = ["", "-limit", "-dense1", "-dense2", "-dense3", "-dense4"];
    for name in runs.map(|s| format!("ieee8500{s}")) {
        let run = p.join(format!("{name}.controls.json"));
        for after in [false, true] {
            let (fd, run) = controlled(&p.join("ieee8500.feeder.json"), &run, &name);
            assert_follows(fd, &run, after);
        }
    }
}

#[test]
fn a_model_is_controlled_only_with_control_sections() {
    let dir = std::env::temp_dir().join(format!("ff-controlled-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = fixture("ieee13").with_file_name("ieee13.controls.json");
    let run: Value = serde_json::from_slice(&std::fs::read(run).unwrap()).unwrap();
    let mut f: Value = serde_json::from_slice(&std::fs::read(fixture("ieee13")).unwrap()).unwrap();
    let yaml = "version: 1\ndt: 0.1\npower: { feeder: f.json }\n";
    for want in [false, true] {
        std::fs::write(dir.join("f.json"), serde_json::to_vec(&f).unwrap()).unwrap();
        let m = Model::load_in(yaml, Some(&dir)).unwrap();
        assert_eq!(m.controlled(), want);
        f["cap_controls"] = run["cap_controls"].clone();
    }
    std::fs::remove_dir_all(dir).unwrap();
    // a balanced grid has none either
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models/ieee9.yaml");
    assert!(!ferrofire::bennu::load_model(Some(path))
        .unwrap()
        .controlled());
}

/// IEEE 13 with the controls of its OpenDSS run, solved at time 0.
fn controlled13(tag: &str) -> Feeder {
    let run = fixture("ieee13").with_file_name("ieee13.controls.json");
    let mut fd = controlled(&fixture("ieee13"), &run, tag).0;
    settle(&mut fd);
    fd.solve().unwrap();
    fd
}

/// `seconds` of the run loop, in steps of 1 s.
fn run_for(fd: &mut Feeder, seconds: usize) {
    for _ in 0..seconds {
        if fd.advance(1.0) {
            fd.solve().unwrap();
        }
    }
}

fn tag_of(fd: &Feeder, name: &str) -> usize {
    fd.tag_index(name)
        .unwrap_or_else(|| panic!("no tag {name}"))
}

fn value(fd: &Feeder, name: &str) -> f64 {
    fd.get(tag_of(fd, name))
}

fn write(fd: &mut Feeder, name: &str, x: f64) {
    fd.set(tag_of(fd, name), x);
    fd.solve().unwrap();
}

const TAP: &str = "transformer_reg1.tap_setting_wdg2";
const AUTO: &str = "transformer_reg1.auto";

#[test]
fn a_file_without_control_sections_has_no_auto_tags_and_moves_nothing() {
    let mut fd = solved(load("ieee13"));
    assert!((0..fd.n_tags()).all(|i| !fd.tag_name(i).ends_with(".auto")));
    let tap = value(&fd, TAP);
    write(&mut fd, "load_671.active", 0.0);
    run_for(&mut fd, 400);
    assert_eq!(value(&fd, TAP), tap);
}

#[test]
fn a_write_takes_a_control_to_manual_and_auto_takes_it_back() {
    let mut fd = controlled13("manual");
    let auto = tag_of(&fd, AUTO);
    assert_eq!(
        (fd.get(auto), fd.tag_kind(auto), fd.writable(auto)),
        (1.0, Kind::Binary, true)
    );
    assert_eq!(value(&fd, "shunt_cap1.auto"), 1.0);
    // without line-drop compensation the base taps are above the 122 V band: auto steps them down
    let base = value(&fd, TAP);
    write(&mut fd, TAP, base);
    assert_eq!(
        value(&fd, AUTO),
        0.0,
        "a write of the present tap is still a write"
    );
    assert_eq!(
        value(&fd, "transformer_reg2.auto"),
        1.0,
        "only its own control"
    );
    let other = value(&fd, "transformer_reg2.tap_setting_wdg2");
    run_for(&mut fd, 60);
    assert_eq!(value(&fd, TAP), base, "manual holds");
    assert!(value(&fd, "transformer_reg2.tap_setting_wdg2") < other);
    write(&mut fd, AUTO, 1.0);
    run_for(&mut fd, 14);
    assert_eq!(value(&fd, TAP), base, "the delay starts again");
    run_for(&mut fd, 2);
    assert!(value(&fd, TAP) < base);
    write(&mut fd, AUTO, 0.0);
    let held = value(&fd, TAP);
    run_for(&mut fd, 60);
    assert_eq!(value(&fd, TAP), held, "auto written 0 drops the timers");
}

#[test]
fn a_repeated_auto_write_does_not_restart_the_delay() {
    let mut fd = controlled13("auto-poll");
    let base = value(&fd, TAP);
    for _ in 0..16 {
        write(&mut fd, AUTO, 1.0);
        run_for(&mut fd, 1);
    }
    assert!(
        value(&fd, TAP) < base,
        "a master writes auto = 1 each second"
    );
}

#[test]
fn a_capacitor_the_operator_opened_waits_out_its_dead_time_in_auto() {
    let mut fd = controlled13("cap");
    // c1: on above 100 kvar, delay 30 s, dead time 60 s
    write(&mut fd, "shunt_cap1.active", 0.0);
    assert_eq!(value(&fd, "shunt_cap1.auto"), 0.0);
    run_for(&mut fd, 200);
    assert_eq!(value(&fd, "shunt_cap1.active"), 0.0, "manual holds");
    // c2 opened long ago: a write to c1 must not restart its dead time (delay 40 s, dead time 90 s)
    write(&mut fd, "shunt_cap2.active", 0.0);
    run_for(&mut fd, 200);
    write(&mut fd, "shunt_cap1.active", 1.0);
    write(&mut fd, "shunt_cap1.active", 0.0);
    write(&mut fd, "shunt_cap2.auto", 1.0);
    run_for(&mut fd, 41);
    assert_eq!(
        value(&fd, "shunt_cap2.active"),
        1.0,
        "c2 waits its delay alone"
    );
    write(&mut fd, "shunt_cap1.active", 1.0);
    write(&mut fd, "shunt_cap1.active", 0.0); // opened now: the dead time runs from here
    run_for(&mut fd, 30);
    write(&mut fd, "shunt_cap1.active", 0.0); // open already: the dead time does not start over
    write(&mut fd, "shunt_cap1.auto", 1.0);
    run_for(&mut fd, 59);
    assert_eq!(value(&fd, "shunt_cap1.active"), 0.0);
    run_for(&mut fd, 2);
    assert_eq!(value(&fd, "shunt_cap1.active"), 1.0);
}

#[test]
fn a_control_on_a_dead_section_holds_and_starts_its_delay_again() {
    let mut fd = controlled13("dead");
    let tap = value(&fd, TAP);
    run_for(&mut fd, 10); // armed, 5 s to go
                          // the substation transformer feeds every regulator: open it and every section behind it is dead
    write(&mut fd, "transformer_sub.active", 0.0);
    run_for(&mut fd, 300);
    assert_eq!(value(&fd, TAP), tap, "the tap holds");
    assert_eq!(value(&fd, "shunt_cap1.active"), 1.0);
    assert_eq!(value(&fd, AUTO), 1.0);
    write(&mut fd, "transformer_sub.active", 1.0);
    settle(&mut fd);
    fd.solve().unwrap();
    run_for(&mut fd, 14);
    assert_eq!(value(&fd, TAP), tap, "the timer was dropped");
    run_for(&mut fd, 2);
    assert!(value(&fd, TAP) < tap);
}

#[test]
fn bad_control_sections_are_refused() {
    let run: Value = serde_json::from_slice(
        &std::fs::read(fixture("ieee13").with_file_name("ieee13.controls.json")).unwrap(),
    )
    .unwrap();
    // no delay at all is a delay: it loads
    let zero = edited("control-zero", |f| {
        f["cap_controls"] = run["cap_controls"].clone();
        f["cap_controls"][0]["delay"] = json!(0.0);
    });
    assert!(read(&zero).is_ok());
    std::fs::remove_file(zero).unwrap();
    // nor is no tap change, a regulator that holds, or a monitored transformer of one winding refused
    let low = edited("control-low", |f| {
        f["reg_controls"] = run["reg_controls"].clone();
        f["reg_controls"][0]["maxtapchange"] = json!(0);
        f["cap_controls"] = run["cap_controls"].clone();
        f["cap_controls"][0]["element"] = json!("transformer.sub");
        let mut elements = f["elements"].as_array_mut().unwrap().iter_mut();
        let sub = elements.find(|e| e["class"] == "transformer" && e["name"] == "sub");
        sub.unwrap()["static"]["num_windings"] = json!(1);
    });
    read(&low).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_file(low).unwrap();
    let cases: [(&str, &str, &str, Value); 14] = [
        // the class counts: there is a line of this name, and no transformer
        (
            "cap_controls",
            "element",
            "no enabled line or transformer",
            json!("transformer.692675"),
        ),
        (
            "reg_controls",
            "transformer",
            "no regulator on winding 2",
            json!("sub"),
        ),
        ("cap_controls", "terminal", "no terminal 0", json!(0)),
        ("cap_controls", "ptphase", "phase 0", json!(0)),
        (
            "reg_controls",
            "winding",
            "no regulator on winding 1",
            json!(1),
        ),
        ("reg_controls", "vreg", "must be positive", json!(0.0)),
        ("reg_controls", "tapdelay", "delays", json!(-1.0)),
        ("reg_controls", "maxtapchange", "0 or more", json!(-1)),
        (
            "reg_controls",
            "ptphase",
            "no terminal 2, phase 3",
            json!(3),
        ),
        (
            "cap_controls",
            "capacitor",
            "no enabled capacitor",
            json!("nope"),
        ),
        (
            "cap_controls",
            "element",
            "no enabled line or transformer",
            json!("line.nope"),
        ),
        ("cap_controls", "terminal", "no terminal 3", json!(3)),
        ("cap_controls", "ptratio", "ptratio above 0", json!(0.0)),
        ("cap_controls", "deadtime", "delays", json!(-1.0)),
    ];
    for (section, key, want, bad) in cases {
        assert_refused(&format!("control-{key}"), want, |f| {
            f["reg_controls"] = run["reg_controls"].clone();
            f["cap_controls"] = run["cap_controls"].clone();
            f[section][0][key] = bad;
        });
    }
    // a control must not close a capacitor the file has out of service
    assert_refused("control-disabled", "no enabled capacitor", |f| {
        f["cap_controls"] = run["cap_controls"].clone();
        let cap = f["cap_controls"][0]["capacitor"].clone();
        for e in f["elements"].as_array_mut().unwrap() {
            if e["class"] == "capacitor" && e["name"] == cap {
                e["enabled"] = json!(false);
            }
        }
    });
    let path = edited("control-twice", |f| {
        let first = run["cap_controls"][0].clone();
        f["cap_controls"] = json!([first, first]);
    });
    let err = Feeder::new(read(&path).unwrap()).err().unwrap();
    assert!(err.contains("shunt_cap1 has two controls"), "{err}");
}

/// The conductors of a terminal are the element's nodes over its windings, not over two.
#[test]
fn a_control_phase_is_checked_against_the_windings_of_its_transformer() {
    let run: Value = serde_json::from_slice(
        &std::fs::read(fixture("ieee13").with_file_name("ieee13.controls.json")).unwrap(),
    )
    .unwrap();
    // 4 nodes over 4 windings are 1 conductor a winding: phase 2 of winding 1 would be a node of winding 2
    assert_refused("control-windings", "no terminal 1, phase 2", |f| {
        f["cap_controls"] = run["cap_controls"].clone();
        let c = &mut f["cap_controls"][0];
        c["element"] = json!("transformer.reg1");
        (c["terminal"], c["ptphase"]) = (json!(1), json!(2));
        let mut elements = f["elements"].as_array_mut().unwrap().iter_mut();
        let reg = elements.find(|e| e["class"] == "transformer" && e["name"] == "reg1");
        reg.unwrap()["static"]["num_windings"] = json!(4);
    });
}

/// OpenDSS names are unique in a class only: a line called as the capacitor must not be the one its control switches.
#[test]
fn a_control_finds_its_capacitor_and_line_by_class() {
    let path = edited("control-names", |f| {
        let run = fixture("ieee13").with_file_name("ieee13.controls.json");
        let run: Value = serde_json::from_slice(&std::fs::read(run).unwrap()).unwrap();
        f["cap_controls"] = run["cap_controls"].clone();
        let cap = f["cap_controls"][0]["capacitor"].clone();
        let line = f["cap_controls"][0]["element"].as_str().unwrap()[5..].to_string();
        for e in f["elements"].as_array_mut().unwrap() {
            if e["class"] == "line" && e["name"] == line.as_str() {
                e["name"] = cap.clone();
            }
        }
        f["cap_controls"][0]["element"] = json!(format!("line.{}", cap.as_str().unwrap()));
        f["cap_controls"][0]["delay"] = json!(0.0);
        // over its limit at any voltage: it opens at once
        f["cap_controls"][0]["volt_override"] = json!(true);
        f["cap_controls"][0]["vmin"] = json!(0.0);
        f["cap_controls"][0]["vmax"] = json!(1.0);
        f["cap_controls"][0]["delayoff"] = json!(0.0);
    });
    let mut fd = Feeder::new(read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    settle(&mut fd);
    fd.solve().unwrap();
    run_for(&mut fd, 5);
    assert_eq!(value(&fd, "shunt_cap1.active"), 0.0);
    assert_eq!(value(&fd, "shunt_cap1.current_mag_p1"), 0.0, "it is open");
}

// ---- the picture: what is inside, by name ----

use ferrofire::power::feeder::picture;

/// Every name a page looks up is a tag of the model: buses, links (a reactor has no tags), loads and capacitors.
fn assert_picture_names_are_tags(f: &FeederFile) {
    let (p, fd) = (picture(f, RANGE_A), Feeder::new(f.clone()).unwrap());
    let mut want: Vec<String> = vec![];
    for b in &p.buses {
        let slots = 1..=b.phases.len().min(3);
        want.extend(slots.map(|k| format!("bus_{}.voltage_mag_p{k}", b.name)));
    }
    for l in p.links.iter().filter(|l| l.kind != ElemRole::Reactor) {
        want.push(format!("{}.active", l.device));
        want.extend(
            l.winding
                .map(|w| format!("{}.tap_setting_wdg{w}", l.device)),
        );
    }
    want.extend(p.hung.iter().map(|h| format!("{}.active", h.device)));
    let missing: Vec<&String> = (want.iter())
        .filter(|t| fd.tag_index(t).is_none())
        .collect();
    assert_eq!(missing, Vec::<&String>::new(), "{}", f.name);
}

/// (buses, lines, switches, transformers, regulators, reactors, capacitors, loads)
fn parts(p: &ferrofire::power::feeder::Picture) -> [usize; 8] {
    use ElemRole::*;
    let links = |k| p.links.iter().filter(|l| l.kind == k).count();
    let hung = |k| p.hung.iter().filter(|h| h.kind == k).count();
    [
        p.buses.len(),
        links(Line),
        links(Switch),
        links(Transformer),
        links(Regulator),
        links(Reactor),
        hung(Capacitor),
        hung(Load),
    ]
}

#[test]
fn a_picture_has_every_part_of_the_feeder_by_its_tag_name() {
    let f = load("ieee13");
    let p = picture(&f, (0.9, 1.1));
    assert_eq!(
        (p.name.as_str(), p.vmin, p.vmax),
        ("ieee13nodeckt", 0.9, 1.1)
    );
    assert_eq!(parts(&p), [16, 11, 1, 2, 3, 0, 2, 15]);
    assert_eq!(p.source, Some(0));
    let v = serde_json::to_value(&p).unwrap();
    let find = |list: &str, device: &str| {
        let all = v[list].as_array().unwrap();
        all.iter().find(|x| x["device"] == device).unwrap().clone()
    };
    let at = |name: &str| p.buses.iter().position(|b| b.name == name).unwrap();
    assert_eq!(v["buses"][at("684")]["phases"], json!([1, 3]));
    assert_eq!(
        p.buses[at("634")].kv,
        f.node_kv[f.buses[at("634")].nodes[0]]
    );
    assert_eq!(
        find("links", "branch_671692"),
        json!({"kind": "switch", "device": "branch_671692", "from": at("671"), "to": at("692"), "phases": [1, 2, 3], "on": true, "winding": null})
    );
    assert_eq!(
        find("links", "transformer_reg2"),
        json!({"kind": "regulator", "device": "transformer_reg2", "from": at("650"), "to": at("rg60"), "phases": [2], "on": true, "winding": 2})
    );
    assert_eq!(
        find("hung", "shunt_cap2"),
        json!({"kind": "capacitor", "device": "shunt_cap2", "bus": at("611"), "kw": 0.0, "kvar": 100.0, "on": true})
    );
    // the three pieces of a load are one load
    let l671 = f.loads.iter().filter(|l| l.load == "671");
    let (kw, kvar) = l671.fold((0.0, 0.0), |a, l| (a.0 + l.kw, a.1 + l.kvar));
    assert!(kw > 1000.0, "{kw}");
    assert_eq!(
        find("hung", "load_671"),
        json!({"kind": "load", "device": "load_671", "bus": at("671"), "kw": kw, "kvar": kvar, "on": true})
    );
    assert_picture_names_are_tags(&f);

    let f = load("ieee123");
    assert_eq!(parts(&picture(&f, RANGE_A)), [132, 118, 8, 1, 7, 0, 4, 91]);
    assert_picture_names_are_tags(&f);
}

#[test]
fn a_picture_shows_what_the_8500_has_and_the_small_feeders_do_not() {
    let mut f = load("ieee13");
    let bus = |f: &FeederFile, name: &str| f.buses.iter().position(|b| b.name == name).unwrap();
    let (b634, b645, b680, b692) = (
        bus(&f, "634"),
        bus(&f, "645"),
        bus(&f, "680"),
        bus(&f, "692"),
    );
    // an open switch from 645 to a phase of 680 that no bus lists: the name of the node says where it is
    let sw = element(&f, "671692");
    let lone = f.nodes.len() as isize;
    f.nodes.push("680.7".into());
    f.nodes.push("NOWHERE.1".into());
    let mut tie = f.elements[sw].clone();
    (tie.name, tie.enabled) = ("tie".into(), false);
    (tie.nodes, tie.phase) = (vec![f.buses[b645].nodes[1] as isize, lone], vec![3, 3]);
    // a node with no bus at all is not drawn
    let mut stray = tie.clone();
    (stray.name, stray.nodes) = ("stray".into(), vec![lone + 1, lone + 1]);
    // a transformer with its second and third winding on one bus is one link, on two buses two
    let mut three = f.elements[element(&f, "xfm1")].clone();
    let n = |b: usize| f.buses[b].nodes[0] as isize;
    (three.name, three.phase) = ("three".into(), vec![1, 0, 1, 0, 2, 0]);
    three.nodes = vec![n(b692), -1, n(b634), -1, n(b634), -1];
    let mut split = three.clone();
    (split.name, split.nodes[4]) = ("split".into(), n(b680));
    // its neutral is a node of the bus, not ground: that is no phase
    split.nodes[1] = f.buses[b692].nodes[1] as isize;
    // a capacitor between two buses is a link
    let mut series = f.elements[element(&f, "cap2")].clone();
    (series.name, series.nodes) = ("series".into(), vec![n(b692), n(b634)]);
    let mut react = series.clone();
    (react.class, react.name) = (Class::Reactor, "hsb".into());
    f.elements.extend([tie, stray, three, split, series, react]);
    // each regulator has the winding of its own tap
    f.regulators[0].winding = 1;
    let p = picture(&f, RANGE_A);
    let taps = |k: usize| {
        let device = format!("transformer_{}", f.regulators[k].transformer);
        p.links.iter().find(|l| l.device == device).unwrap().winding
    };
    assert_eq!([taps(0), taps(1)], [Some(1), Some(2)]);
    let link = |device: &str| {
        let all = p.links.iter().filter(|l| l.device == device);
        all.map(|l| (l.kind, l.from, l.to, l.phases.clone(), l.on))
            .collect::<Vec<_>>()
    };
    use ElemRole::*;
    assert_eq!(link("branch_tie"), [(Switch, b645, b680, vec![3], false)]);
    assert_eq!(link("branch_stray"), []);
    assert_eq!(
        link("transformer_three"),
        [(Transformer, b692, b634, vec![1], true)]
    );
    let to = |b| (Transformer, b692, b, vec![1], true);
    assert_eq!(link("transformer_split"), [to(b634), to(b680)]);
    assert_eq!(link("shunt_series").len(), 1);
    assert_eq!(
        link("reactor_hsb"),
        [(Reactor, b692, b634, link("reactor_hsb")[0].3.clone(), true)]
    );
    assert!(!p.hung.iter().any(|h| h.device == "shunt_series"));
    // a load between two phases sits on the bus of the first end that has one
    f.loads[0].a = -1;
    f.loads[0].b = n(b680);
    f.loads[0].load = "odd".into();
    let p = picture(&f, RANGE_A);
    let odd = p.hung.iter().find(|h| h.device == "load_odd").unwrap();
    assert_eq!((odd.bus, odd.kw), (b680, f.loads[0].kw));
}

#[test]
#[ignore = "manual: make ieee8500 (needs make ieee8500-export)"]
fn a_picture_of_the_8500_names_its_tags() {
    let f = load8500();
    let t = Instant::now();
    let p = picture(&f, RANGE_A);
    println!("{:?} in {:?}", parts(&p), t.elapsed());
    assert_eq!(p.buses.len(), 4876);
    assert_eq!(p.links.iter().filter(|l| !l.on).count(), 5);
    assert_picture_names_are_tags(&f);
}

#[test]
fn a_model_gives_the_picture_of_its_feeder_without_a_run() {
    use ferrofire::model::feeder_picture;
    let y = fixture_model("ieee13", "  vmin: 0.97\n  vmax: 1.03\n");
    let p = feeder_picture(&y, None).unwrap().unwrap();
    assert_eq!((p.buses.len(), p.vmin, p.vmax), (16, 0.97, 1.03));
    // a diagram names a file beside it
    let dir = fixture("ieee13");
    let y = "version: 2\ndt: 0.05\nblocks: [{id: f, type: feeder, params: {file: ieee13.feeder.json}}]\nwires: []\n";
    let p = feeder_picture(y, dir.parent()).unwrap().unwrap();
    assert_eq!((p.buses.len(), p.vmin), (16, RANGE_A.0));
    let e = feeder_picture(y, Some(Path::new("/no/such"))).unwrap_err();
    assert!(e.contains("/no/such/ieee13.feeder.json"), "{e}");
    let bad = fixture_model("ieee13", "  vmin: 2.0\n");
    assert!(feeder_picture(&bad, None).is_err());
    let none = "version: 1\ndt: 0.1\n";
    assert_eq!(feeder_picture(none, None).unwrap(), None);
    let case = include_str!("../data/models/ieee9.yaml");
    assert_eq!(feeder_picture(case, None).unwrap(), None);
}
