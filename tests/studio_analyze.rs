//! The live power snapshot: asked of a running diagram, answered between two run ticks.

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use ferrofire::model::diagram::parse;
use ferrofire::model::{Model, Value as MValue};
use ferrofire::power::analyze::{CASE_EDITS_OFFLINE, FEEDER_N1, NO_POWER};
use ferrofire::power::case::{BR_STATUS, PD};
use ferrofire::power::cpf::FEEDER_STAB;
use ferrofire::power::fixes::FEEDER_FIXES;
use ferrofire::power::opf::FEEDER_OPF;
use ferrofire::power::ptdf::FEEDER_DC;
use ferrofire::power::sc::FEEDER_SC;
use ferrofire::power::{Snap, Snapshot};
use ferrofire::studio::actions::{Bases, NO_TRACE_TAG};
use ferrofire::studio::http::{router, AppState, Config};
use ferrofire::studio::run::{RunError, RunEvent, Runs};
use ferrofire::studio::workspace::Workspace;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tower::ServiceExt;

const CONST: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n";

fn runs() -> (Runs, broadcast::Receiver<RunEvent>) {
    let (tx, rx) = broadcast::channel(4096);
    (Runs::new(tx), rx)
}

fn models() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models")
}

fn start_ieee9(r: &Runs) {
    let d = parse(&std::fs::read_to_string(models().join("ieee9.yaml")).unwrap()).unwrap();
    let publish = Duration::from_millis(50);
    r.start("g", &d, 1, &models(), publish, false, || true)
        .unwrap();
}

#[test]
fn a_snapshot_of_a_running_ieee9_is_its_effective_case() {
    let (r, mut rx) = runs();
    start_ieee9(&r);
    let w = [("bus-5.load_mw".to_string(), json!(200))];
    assert!(r.write("g", &w).unwrap().is_empty());
    let t0 = Instant::now();
    let mut seen = false;
    while !seen && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
        while let Ok(e) = rx.try_recv() {
            seen |= e.values.get("bus-5.load_mw") == Some(&200.0);
        }
    }
    assert!(seen, "the write never showed in an event");
    let Snap::Balanced(s) = r.power_snapshot("g").unwrap().unwrap() else {
        panic!("ieee9 gave a feeder snapshot");
    };
    assert_eq!(s.case.bus.len(), 9);
    assert_eq!(s.case.bus[4][PD], 200.0);
    r.stop("g", "stopped").unwrap();
}

#[test]
fn a_snapshot_of_a_stopped_run_is_not_running() {
    let (r, _rx) = runs();
    start_ieee9(&r);
    r.stop("g", "stopped").unwrap();
    let t0 = Instant::now();
    assert_eq!(r.power_snapshot("g").unwrap_err(), RunError::NotRunning);
    assert!(t0.elapsed() < Duration::from_millis(100));
}

#[test]
fn a_model_without_power_has_no_snapshot() {
    let (r, _rx) = runs();
    let d = parse(CONST).unwrap();
    let publish = Duration::from_millis(100);
    r.start("a", &d, 1, &PathBuf::from("."), publish, false, || true)
        .unwrap();
    assert_eq!(r.power_snapshot("a").unwrap().unwrap_err(), NO_POWER);
    r.stop("a", "stopped").unwrap();
}

// ---- the path of a scenario ----------------------------------------------------------------------------------------

/// The `TRIP` diagram of `tests/diagram.rs`, with a plc that closes the breaker while `trip` is off.
const TRIP_PLC: &str = "
version: 2
dt: 0.1
programs:
  guard:
    vars: [{name: cmd, address: '%IX0.0', type: BOOL}, {name: close, address: '%QX0.0', type: BOOL}]
    rungs: [[{contact: cmd, nc: true}, {coil: close}]]
blocks:
  - {id: b1, type: bus, params: {number: 1, type: slack}}
  - {id: b2, type: bus, params: {number: 2, type: pq}}
  - {id: b3, type: bus, params: {number: 3, type: pq}}
  - {id: l12, type: line, params: {r: 0.01, x: 0.05}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08}}
  - {id: br, type: breaker, params: {on: l23}}
  - {id: g1, type: generator, params: {vg: 1.0}}
  - {id: ld, type: load, params: {p_mw: 0.4, q_mvar: 0.2}}
  - {id: trip, type: input, params: {tag: trip, kind: binary, default: 0}}
  - {id: plc1, type: plc, params: {program: guard}}
wires:
  - {from: b1.t, to: l12.a}
  - {from: l12.b, to: b2.t}
  - {from: b2.t, to: l23.a}
  - {from: b3.t, to: l23.b}
  - {from: g1.t, to: b1.t}
  - {from: ld.t, to: b3.t}
  - {from: trip.out, to: plc1.cmd}
  - {from: plc1.close, to: br.closed}
";

type Scen = Result<Option<(Snapshot, Snapshot)>, String>;

fn scenario(text: &str, writes: &[(&str, MValue)]) -> Scen {
    let w: Vec<_> = writes.iter().map(|(t, v)| (t.to_string(), *v)).collect();
    Model::load(text).unwrap().power_scenario(&w)
}

fn br_status(s: &Snapshot, dev: &str) -> f64 {
    let r = s.branch_dev.iter().position(|d| d == dev).unwrap();
    s.case.branch[r][BR_STATUS]
}

#[test]
fn a_power_copy_of_ieee9_maps_its_writes() {
    let copy = |text: &str, tag: &str| {
        let w = [(tag.to_string(), MValue::Binary(false))];
        Model::load(text).unwrap().power_copy(&w)
    };
    let (p, w) = copy(&ieee9_text(), "branch-1_4-5.active").unwrap().unwrap();
    assert_eq!(w, vec![(p.tag_index("branch-1_4-5.active").unwrap(), 0.0)]);
    let feeder = feeder_yaml(&ieee13_path(), "");
    assert!(copy(&feeder, "branch-1_4-5.active").unwrap().is_none());
    assert!(copy(CONST, "o").unwrap().is_none());
    assert_eq!(
        copy(&ieee9_text(), "branch-1_4-5.current").err().unwrap(),
        "`branch-1_4-5.current` is a read-only power tag"
    );
}

#[test]
fn power_tags_give_two_snapshots() {
    let w = [
        ("branch-1_4-5.active", MValue::Binary(false)),
        ("bus-5.load_mw", MValue::Analog(150.0)),
    ];
    let (b, e) = scenario(&ieee9_text(), &w).unwrap().unwrap();
    assert_eq!(br_status(&b, "branch-1_4-5"), 1.0);
    assert_eq!(br_status(&e, "branch-1_4-5"), 0.0);
    assert_ne!(b.case.bus[4][PD], 150.0);
    assert_eq!(e.case.bus[4][PD], 150.0);
}

#[test]
fn a_write_outside_the_power_model_needs_the_offline_run() {
    let trip = ("trip", MValue::Binary(true));
    assert!(scenario(TRIP_PLC, &[trip]).unwrap().is_none());
    let both = [("branch-1_2-3.active", MValue::Binary(false)), trip];
    assert!(scenario(TRIP_PLC, &both).unwrap().is_none());
}

#[test]
fn a_model_without_power_needs_the_offline_run() {
    assert!(scenario(CONST, &[("o", MValue::Analog(1.0))])
        .unwrap()
        .is_none());
}

#[test]
fn a_read_only_power_tag_is_refused_by_name() {
    let w = [("branch-1_4-5.current", MValue::Analog(1.0))];
    assert_eq!(
        scenario(&ieee9_text(), &w).unwrap_err(),
        "`branch-1_4-5.current` is a read-only power tag"
    );
}

#[test]
fn a_driven_power_tag_is_written_on_the_snapshot() {
    let tag = "branch-1_2-3.active";
    let mut m = Model::load(TRIP_PLC).unwrap();
    assert!(m.write_refusal(tag).is_some());
    // the coil closes the breaker a step or two after the start
    for _ in 0..5 {
        m.step(0.1);
    }
    let (b, e) = (m.power_scenario(&[(tag.into(), MValue::Binary(false))]))
        .unwrap()
        .unwrap();
    assert_eq!(br_status(&b, "branch-1_2-3"), 1.0);
    assert_eq!(br_status(&e, "branch-1_2-3"), 0.0);
}

// ---- the route ---------------------------------------------------------------------------------------------------

/// A router over a workspace folder that holds `files` (name, text) as they are.
fn app(tag: &str, files: &[(&str, String)]) -> Router {
    app_runs(tag, files).0
}

/// The same, with a handle on the server's `Runs`.
fn app_runs(tag: &str, files: &[(&str, String)]) -> (Router, Arc<Runs>) {
    let st = state(tag, files);
    (router(st.clone()), st.runs)
}

/// The workspace folder of the test `tag`.
fn dir_of(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ff-analyze-{}-{tag}", std::process::id()))
}

fn state(tag: &str, files: &[(&str, String)]) -> AppState {
    let d = std::env::temp_dir().join(format!("ff-analyze-{}-{tag}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    for (n, t) in files {
        std::fs::write(d.join(format!("{n}.yaml")), t).unwrap();
    }
    let runs = Arc::new(Runs::new(broadcast::channel(4096).0));
    AppState {
        ws: Arc::new(Mutex::new(Workspace::open(&d).unwrap())),
        runs: runs.clone(),
        cfg: Arc::new(Config {
            dir: d.clone(),
            token: None,
            hosts: vec![],
            bases: Bases {
                x86_64: None,
                aarch64: None,
            },
        }),
        range: Default::default(),
        #[cfg(feature = "elastic")]
        tutor: Arc::new(ferrofire::studio::tutor::Tutor::new(true, None, None)),
    }
}

async fn call(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let r = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:7654")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(r).await.unwrap();
    let (p, b) = resp.into_parts();
    let b = to_bytes(b, usize::MAX).await.unwrap();
    (p.status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

fn ieee9_text() -> String {
    std::fs::read_to_string(models().join("ieee9.yaml")).unwrap()
}

/// Start the diagram `g` and return its run tags.
async fn run_tags(app: &Router) -> Vec<String> {
    let (s, v) = call(app, "POST", "/api/diagrams/g/run", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["tag"].as_str().unwrap().to_string())
        .collect()
}

/// Start the diagram `g`; with `load`, write bus-5 load_mw, then return the run tags.
async fn live_ieee9(app: &Router, load: Option<f64>) -> Vec<String> {
    let tags = run_tags(app).await;
    if let Some(mw) = load {
        let w = json!({"writes": [{"tag": "bus-5.load_mw", "value": mw}]});
        let (s, v) = call(app, "POST", "/api/diagrams/g/run/writes", w).await;
        assert_eq!((s, &v["refused"]), (StatusCode::OK, &json!([])), "{v}");
        let t0 = Instant::now();
        loop {
            let (_, e) = call(app, "GET", "/api/diagrams/g/run", json!(null)).await;
            if e["values"]["bus-5.load_mw"] == json!(mw) {
                break;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "the write never showed"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    tags
}

const ANALYZE: &str = "/api/diagrams/g/analyze/power";

#[tokio::test]
async fn analyze_power_on_a_live_ieee9_returns_the_report() {
    let app = app("report", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", ANALYZE, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["buses"].as_array().unwrap().len(), 9);
    assert_eq!(v["converged"], true);
    assert_eq!(v["kind"], "balanced");
    assert!(v.get("n1").is_none());
    // the block of every row, for the canvas
    for (rows, key) in [("buses", "bus"), ("branches", "device")] {
        for r in v[rows].as_array().unwrap() {
            let name = match r[key].as_i64() {
                Some(n) => format!("bus-{n}"),
                None => r[key].as_str().unwrap().to_string(),
            };
            assert!(v["blocks"][&name].is_string(), "{name}: {}", v["blocks"]);
        }
    }
    assert_eq!(v["blocks"]["bus-5"], "bus_5");
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn analyze_power_with_n1_returns_rows() {
    let app = app("n1", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(!v["n1"]["rows"].as_array().unwrap().is_empty());
    assert_eq!(v["n1"]["not_run"], 0);
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn analyze_without_a_run_is_404() {
    let app = app("norun", &[("g", ieee9_text())]);
    let (s, v) = call(&app, "POST", ANALYZE, json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    assert_eq!(v["error"], "no live run for this diagram");
}

#[tokio::test]
async fn analyze_a_model_without_power_is_422() {
    let app = app("nopower", &[("g", CONST.to_string())]);
    let (s, v) = call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&app, "POST", ANALYZE, json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["error"], NO_POWER);
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn a_bad_body_is_400() {
    let app = app("bad", &[("g", ieee9_text())]);
    let (s, _) = call(&app, "POST", ANALYZE, json!({"n1": "yes"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

/// The load on bus 5 (MW) that overloads something in ieee9 and still converges. Task 6 uses it again.
const BUS5_LOAD: f64 = 400.0;

#[tokio::test]
async fn every_violation_tag_is_a_tag_of_the_run() {
    let app = app("tags", &[("g", ieee9_text())]);
    let tags = live_ieee9(&app, Some(BUS5_LOAD)).await;
    let (s, v) = call(&app, "POST", ANALYZE, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["converged"], true, "{v}");
    let viol = v["violations"].as_array().unwrap();
    assert!(!viol.is_empty(), "no violation at {BUS5_LOAD} MW");
    for x in viol {
        let t = x["tags"].as_array().unwrap();
        assert!(!t.is_empty(), "{x}");
        for t in t {
            assert!(tags.contains(&t.as_str().unwrap().to_string()), "{x}");
        }
    }
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

/// A ring of `n` buses (a multiple of 10) with a generator every n/10 buses and a load on every bus.
fn ring(n: usize) -> String {
    let step = n / 10;
    let buses: Vec<String> = (1..=n)
        .map(|i| {
            let ty = if i == 1 {
                "slack"
            } else if (i - 1) % step == 0 {
                "pv"
            } else {
                "pq"
            };
            format!("{{id: {i}, type: {ty}, pd: 1, qd: 0.3}}")
        })
        .collect();
    let branches: Vec<String> = (1..=n)
        .map(|i| format!("{{from: {i}, to: {}, r: 0.01, x: 0.05}}", i % n + 1))
        .collect();
    let gens: Vec<String> = (0..10)
        .map(|k| {
            format!(
                "{{bus: {}, pg: {}, qmax: 100, qmin: -100, pmax: 200}}",
                k * step + 1,
                step * 5 / 6
            )
        })
        .collect();
    format!(
        "version: 1\ndt: 0.1\npower:\n  max_interval: 0.1\n  inline:\n    buses: [{}]\n    branches: [{}]\n    gens: [{}]\n",
        buses.join(", "),
        branches.join(", "),
        gens.join(", ")
    )
}

fn ring300() -> String {
    ring(300)
}

/// Every step that ends late is an overrun, so one stall of the machine for 1 s adds about 9 at once. A stall of
/// the machine should hit one window, an analysis that blocks the run every window: measure three and judge the middle one.
fn middle(mut grew: [u64; 3]) -> u64 {
    grew.sort();
    grew[1]
}

#[tokio::test]
async fn the_run_keeps_its_budget_while_n1_runs() {
    let app = app("budget", &[("g", ring300())]);
    let (s, v) = call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let overruns = |app: &Router| {
        let app = app.clone();
        async move {
            call(&app, "GET", "/api/diagrams/g/run", json!(null))
                .await
                .1["overruns"]
                .as_u64()
                .unwrap()
        }
    };
    // Let the run take 20 steps (2 s of model time) before the first count.
    let t0 = Instant::now();
    loop {
        let (_, v) = call(&app, "GET", "/api/diagrams/g/run", json!(null)).await;
        if v["t"].as_f64().unwrap_or(0.0) >= 2.0 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "the run did not reach t=2: {v}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut grew = [0; 3];
    for g in &mut grew {
        let before = overruns(&app).await;
        let t = Instant::now();
        // One N-1 on ring300 can end within one step, too soon to show a starved run: repeat it for 2 s (20 steps).
        while t.elapsed() < Duration::from_secs(2) {
            let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true, "budget_s": 5})).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            assert!(!v["n1"]["rows"].as_array().unwrap().is_empty());
        }
        *g = overruns(&app).await - before;
    }
    assert!(middle(grew) <= 1, "overruns grew by {grew:?}");
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn a_second_n1_is_409_while_one_runs_and_the_base_report_is_not() {
    let (app, runs) = app_runs("one-n1", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    // Hold the slot as a running N-1 does.
    let held = runs.n1_slot().unwrap();
    let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true, "budget_s": 1})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(
        v["error"],
        "Another analysis is already running. Try again when it ends."
    );
    let (s, v) = call(&app, "POST", ANALYZE, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    drop(held);
    let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true, "budget_s": 1})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["n1"]["rows"].is_array());
    // The request frees the slot when it ends.
    assert!(runs.n1_slot().is_some());
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[test]
fn a_panic_while_the_slot_is_held_opens_it_again() {
    let runs = Runs::new(broadcast::channel(4).0);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _slot = runs.n1_slot().unwrap();
        assert!(runs.n1_slot().is_none());
        panic!("analysis failed");
    }));
    assert!(r.is_err());
    assert!(runs.n1_slot().is_some());
}

/// A feeder model over the fixture at `path`, with `extra` under `power:`.
fn feeder_yaml(path: &std::path::Path, extra: &str) -> String {
    format!(
        "version: 1\ndt: 0.05\npower:\n  feeder: {}\n{extra}",
        path.display()
    )
}

fn ieee13_path() -> PathBuf {
    models().join("../../tests/fixtures/feeder/ieee13.feeder.json")
}

/// Press Analyze until the feeder has converged (5 s at most), and return the reply.
async fn analyze_converged(app: &Router) -> Value {
    let t0 = Instant::now();
    loop {
        let (s, v) = call(app, "POST", ANALYZE, json!({})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        if v["converged"] == true {
            return v;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "never converged: {v}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn analyze_power_on_a_live_ieee13_returns_the_feeder_report() {
    let app = app("feeder", &[("g", feeder_yaml(&ieee13_path(), ""))]);
    run_tags(&app).await;
    let v = analyze_converged(&app).await;
    assert_eq!(v["kind"], "feeder");
    assert_eq!(v["ratings"], true);
    assert!(!v["nodes"].as_array().unwrap().is_empty());
    assert!(v.get("n1").is_none());
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn n1_on_a_feeder_is_422() {
    let app = app("feeder-n1", &[("g", feeder_yaml(&ieee13_path(), ""))]);
    run_tags(&app).await;
    let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["error"], FEEDER_N1);
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn every_feeder_violation_tag_is_a_tag_of_the_run() {
    // ieee13 with a 1 A rating on line 650632 and a 0.99 to 1.0 voltage band: both kinds of violation.
    let mut f: Value = serde_json::from_slice(&std::fs::read(ieee13_path()).unwrap()).unwrap();
    let el = f["elements"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["name"] == "650632")
        .unwrap();
    el["norm_amps"] = json!(1.0);
    let dir = std::env::temp_dir().join(format!("ff-analyze-feeder-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ieee13.feeder.json");
    std::fs::write(&path, serde_json::to_vec(&f).unwrap()).unwrap();
    let y = feeder_yaml(&path, "  vmin: 0.99\n  vmax: 1.0\n");
    let app = app("feeder-tags", &[("g", y)]);
    let tags = run_tags(&app).await;
    let v = analyze_converged(&app).await;
    let viol = v["violations"].as_array().unwrap();
    let kinds: Vec<&str> = viol.iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"thermal"), "{kinds:?}");
    assert!(kinds.iter().any(|k| k.ends_with("_voltage")), "{kinds:?}");
    assert!(viol
        .iter()
        .all(|x| !x["tags"].as_array().unwrap().is_empty()));
    for x in viol {
        for t in x["tags"].as_array().unwrap() {
            assert!(tags.contains(&t.as_str().unwrap().to_string()), "{x}");
        }
    }
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_budget_outside_1_to_120_is_clamped_not_refused() {
    let app = app("clamp", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    for b in [json!(-5), json!(1e9)] {
        let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true, "budget_s": b})).await;
        assert_eq!(s, StatusCode::OK, "{b} {v}");
        assert!(v["n1"]["rows"].is_array(), "{b} {v}");
    }
    call(&app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

// ---- the scenarios route -------------------------------------------------------------------------------------------

const SCEN: &str = "/api/diagrams/g/analyze/scenarios";

fn last(v: &Value) -> f64 {
    v.as_array().unwrap().last().unwrap().as_f64().unwrap()
}

/// The latest run event once the run has passed model time `t`.
async fn event_after(app: &Router, t: f64) -> Value {
    let t0 = Instant::now();
    loop {
        let (_, e) = call(app, "GET", "/api/diagrams/g/run", json!(null)).await;
        if e["t"].as_f64().unwrap_or(0.0) >= t {
            return e;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "run stuck: {e}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// Run `TRIP_PLC` until the coil has closed the breaker.
async fn live_trip(tag: &str) -> Router {
    let app = app(tag, &[("g", TRIP_PLC.to_string())]);
    let tags = run_tags(&app).await;
    assert!(tags.contains(&"branch-1_2-3.active".to_string()));
    let t0 = Instant::now();
    loop {
        let (_, e) = call(&app, "GET", "/api/diagrams/g/run", json!(null)).await;
        if e["values"]["branch-1_2-3.active"] == json!(1.0) {
            return app;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "never closed");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn stop(app: &Router) {
    call(app, "DELETE", "/api/diagrams/g/run", json!(null)).await;
}

#[tokio::test]
async fn an_outage_scenario_returns_base_scenario_and_change_in_under_a_second() {
    let app = app("sc-outage", &[("g", ieee9_text())]);
    let tags = live_ieee9(&app, None).await;
    assert!(tags.contains(&"branch-1_4-5.active".to_string()));
    let body = json!({"edits": [{"kind": "outage", "element": "branch-1_4-5"}]});
    let t0 = Instant::now();
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (&v["path"], &v["base"]["kind"]),
        (&json!("power"), &json!("balanced"))
    );
    let row = |r: &Value| {
        r["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["device"] == "branch-1_4-5")
            .unwrap()
            .clone()
    };
    assert_eq!(row(&v["scenario"])["on"], false);
    assert_eq!(row(&v["base"])["on"], true);
    let d = v["delta"]["buses"].as_array().unwrap();
    assert_eq!(d.len(), 9);
    for (i, d) in d.iter().enumerate() {
        let (b, s) = (
            &v["base"]["buses"][i]["vm"],
            &v["scenario"]["buses"][i]["vm"],
        );
        let want = s.as_f64().unwrap() - b.as_f64().unwrap();
        assert!((d["vm"].as_f64().unwrap() - want).abs() < 1e-12);
    }
    stop(&app).await;
}

#[tokio::test]
async fn load_growth_scales_every_load() {
    let app = app("sc-load", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let body = json!({"edits": [{"kind": "load_scale", "factor": 1.1}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (b, e) = (
        &v["base"]["totals"]["load_mw"],
        &v["scenario"]["totals"]["load_mw"],
    );
    assert!(
        (e.as_f64().unwrap() - 1.1 * b.as_f64().unwrap()).abs() < 1e-9,
        "{v}"
    );
    stop(&app).await;
}

#[tokio::test]
async fn a_power_scenario_never_writes_the_live_run() {
    let (app, runs) = app_runs("sc-live", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let old = event_after(&app, 0.0).await["values"]["bus-5.load_mw"].clone();
    let body = json!({"edits": [
        {"kind": "write", "tag": "bus-5.load_mw", "value": 400},
        {"kind": "outage", "element": "branch-1_4-5"}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let t = event_after(&app, 0.0).await["t"].as_f64().unwrap();
    let e = event_after(&app, t + 0.3).await;
    assert_eq!(e["values"]["bus-5.load_mw"], old);
    assert_eq!(e["values"]["branch-1_4-5.active"], json!(1.0));
    let Snap::Balanced(s) = runs.power_snapshot("g").unwrap().unwrap() else {
        panic!("feeder")
    };
    assert_eq!(json!(s.case.bus[4][PD]), old);
    let r = s
        .branch_dev
        .iter()
        .position(|d| d == "branch-1_4-5")
        .unwrap();
    assert_eq!(s.case.branch[r][BR_STATUS], 1.0);
    stop(&app).await;
}

#[tokio::test]
async fn a_plc_coil_scenario_previews_the_trip_and_leaves_the_live_run_alone() {
    let app = live_trip("sc-trip").await;
    let body = json!({
        "edits": [{"kind": "write", "tag": "trip", "value": true}],
        "tags": ["bus-3.voltage", "branch-1_2-3.active", "nope.x"]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((&v["path"], &v["seconds"]), (&json!("cyber"), &json!(60.0)));
    assert!((last(&v["base"]["t"]) - 60.0).abs() < 1e-6);
    let sc = v["scenario"]["series"].as_object().unwrap();
    assert!(sc.contains_key("bus-3.voltage") && sc.contains_key("branch-1_2-3.active"));
    assert!(!sc.contains_key("nope.x"));
    assert!(last(&v["base"]["series"]["bus-3.voltage"]) > 0.9);
    assert_eq!(last(&v["base"]["series"]["branch-1_2-3.active"]), 1.0);
    assert_eq!(last(&v["scenario"]["series"]["bus-3.voltage"]), 0.0);
    assert_eq!(last(&v["scenario"]["series"]["branch-1_2-3.active"]), 0.0);
    let t = event_after(&app, 0.0).await["t"].as_f64().unwrap();
    let e = event_after(&app, t + 0.3).await;
    assert_eq!(e["values"]["branch-1_2-3.active"], json!(1.0));
    assert!(e["values"]["bus-3.voltage"].as_f64().unwrap() > 0.9);
    stop(&app).await;
}

#[tokio::test]
async fn a_driven_power_tag_is_a_power_edit_on_the_snapshot() {
    let app = live_trip("sc-driven").await;
    let w = json!({"kind": "write", "tag": "branch-1_2-3.active", "value": false});
    let (s, v) = call(&app, "POST", SCEN, json!({"edits": [w]})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["path"], "power");
    let bus3 = |r: &Value| {
        r["buses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["bus"] == 3)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(bus3(&v["scenario"]), "dead", "{v}");
    stop(&app).await;
}

#[tokio::test]
async fn one_write_outside_the_power_model_runs_every_write_offline() {
    let app = live_trip("sc-mixed").await;
    let body = json!({
        "edits": [{"kind": "write", "tag": "trip", "value": true},
                  {"kind": "write", "tag": "load-1_bus-3.mw", "value": 0.2}],
        "tags": ["bus-3.voltage"], "seconds": 2});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["path"], "cyber");
    assert_eq!(v["scenario"]["refused"], json!([]));
    stop(&app).await;
}

#[tokio::test]
async fn a_model_without_power_previews_a_tag_write() {
    let app = app("sc-water", &[]);
    let (s, v) = call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        json!({"name": "g"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    run_tags(&app).await;
    let body = json!({
        "edits": [{"kind": "write", "tag": "uppervalve.open", "value": 1}],
        "tags": ["lock.height"]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let h = |k: &str| last(&v[k]["series"]["lock.height"]);
    assert!(h("scenario") > h("base") + 5.0, "{v}");
    stop(&app).await;
}

#[tokio::test]
async fn seconds_sets_the_preview_length() {
    let app = live_trip("sc-secs").await;
    let body = json!({
        "edits": [{"kind": "write", "tag": "trip", "value": true}],
        "tags": ["bus-3.voltage"], "seconds": 5});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!((last(&v["base"]["t"]) - 5.0).abs() < 1e-6);
    stop(&app).await;
}

#[tokio::test]
async fn a_cyber_scenario_with_nothing_to_trace_is_400() {
    let app = live_trip("sc-notrace").await;
    let body = json!({"edits": [{"kind": "write", "tag": "trip", "value": true}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::BAD_REQUEST, &json!(NO_TRACE_TAG))
    );
    stop(&app).await;
}

#[tokio::test]
async fn a_scenario_keeps_the_run_budget() {
    let app = app("sc-budget", &[("g", ring300())]);
    let (s, v) = call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let mut e = event_after(&app, 2.0).await;
    let body = json!({"edits": [{"kind": "outage", "element": "branch-1_1-2"}]});
    let mut grew = [0; 3];
    for g in &mut grew {
        let before = e["overruns"].as_u64().unwrap();
        let (s, v) = call(&app, "POST", SCEN, body.clone()).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        e = event_after(&app, e["t"].as_f64().unwrap() + 1.0).await;
        *g = e["overruns"].as_u64().unwrap() - before;
    }
    assert!(middle(grew) <= 1, "overruns grew by {grew:?}");
    stop(&app).await;
}

#[tokio::test]
async fn case_edits_without_the_power_path_are_422() {
    let cases = [
        (
            TRIP_PLC.to_string(),
            json!([{"kind": "load_scale", "factor": 2}, {"kind": "write", "tag": "trip", "value": true}]),
        ),
        (
            ieee9_text(),
            json!([{"kind": "outage", "element": "branch-9_9-9"}]),
        ),
        (
            CONST.to_string(),
            json!([{"kind": "load_scale", "factor": 2}]),
        ),
    ];
    for (i, (text, edits)) in cases.into_iter().enumerate() {
        let app = app(&format!("sc-off{i}"), &[("g", text)]);
        run_tags(&app).await;
        let (s, v) = call(&app, "POST", SCEN, json!({"edits": edits})).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{i} {v}");
        assert_eq!(v["error"], CASE_EDITS_OFFLINE, "{i}");
        stop(&app).await;
    }
}

#[tokio::test]
async fn a_read_only_power_tag_is_422() {
    let app = app("sc-ro", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let w = json!({"kind": "write", "tag": "branch-1_4-5.current", "value": 1});
    let (s, v) = call(&app, "POST", SCEN, json!({"edits": [w]})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(
        v["error"],
        "`branch-1_4-5.current` is a read-only power tag"
    );
    stop(&app).await;
}

#[tokio::test]
async fn bad_scenario_bodies_are_400() {
    let app = app("sc-bad", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let bodies = [
        json!({}),
        json!({"edits": []}),
        json!({"edits": [{"kind": "load_scale", "factor": 0}]}),
        json!({"edits": [{"kind": "load_scale", "factor": -1}]}),
        json!({"edits": [{"kind": "load_scale", "factor": 1e200}, {"kind": "load_scale", "factor": 1e200}]}),
        json!({"edits": [{"kind": "load_scale", "factor": 1e-200}, {"kind": "load_scale", "factor": 1e-200}]}),
        json!({"edits": [{"kind": "write", "tag": "bus-5.load_mw", "value": "x"}]}),
        json!({"edits": [{"kind": "explode"}]}),
    ];
    for b in bodies {
        let (s, v) = call(&app, "POST", SCEN, b.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{b} {v}");
    }
    stop(&app).await;
}

#[tokio::test]
async fn a_scenario_without_a_run_is_404() {
    let app = app("sc-norun", &[("g", ieee9_text())]);
    let body = json!({"edits": [{"kind": "load_scale", "factor": 2}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
}

#[tokio::test]
async fn a_scenario_that_does_not_converge_has_a_null_delta() {
    let app = app("sc-diverge", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let body = json!({"edits": [{"kind": "load_scale", "factor": 1000}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["base"]["converged"], true, "{v}");
    assert_eq!(v["scenario"]["converged"], false, "{v}");
    assert!(v["delta"].is_null(), "{v}");
    stop(&app).await;
}

#[tokio::test]
async fn the_slack_generator_out_answers_with_or_without_convergence() {
    let app = app("sc-slack", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let body = json!({"edits": [{"kind": "outage", "element": "generator-1_bus-1"}]});
    let (s, v) = call(&app, "POST", SCEN, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["delta"].is_null(),
        v["scenario"]["converged"] == false,
        "{v}"
    );
    stop(&app).await;
}

// ---- the scenario file -------------------------------------------------------------------------------------------

const SAVED: &str = "/api/diagrams/g/analyze/scenarios";

fn two_scenarios() -> Value {
    json!({"scenarios": [
        {"edits": [{"kind": "outage", "element": "branch-1_4-5"}, {"kind": "load_scale", "factor": 1.2}]},
        {"edits": [{"kind": "write", "tag": "trip", "value": true}]},
    ]})
}

#[tokio::test]
async fn saved_scenarios_round_trip_through_the_file() {
    let app = app("sv-round", &[("g", ieee9_text())]);
    let (s, v) = call(&app, "PUT", SAVED, two_scenarios()).await;
    assert_eq!((s, &v), (StatusCode::OK, &two_scenarios()));
    let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
    assert_eq!((s, &v), (StatusCode::OK, &two_scenarios()));
    let text = std::fs::read_to_string(dir_of("sv-round").join("scenarios/g.yaml")).unwrap();
    let file: Value = serde_saphyr::from_str(&text).unwrap();
    assert_eq!(file, two_scenarios());
}

#[tokio::test]
async fn no_scenario_file_reads_as_an_empty_list() {
    let app = app("sv-none", &[("g", ieee9_text())]);
    let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"scenarios": []})));
}

#[tokio::test]
async fn a_bad_scenario_list_is_400_and_the_file_stays() {
    let app = app("sv-bad", &[("g", ieee9_text())]);
    call(&app, "PUT", SAVED, two_scenarios()).await;
    let bad = [
        json!({"scenarios": [{"edits": []}]}),
        json!({"scenarios": [{"edits": [{"kind": "load_scale", "factor": 0}]}]}),
        json!({"scenarios": [{"edits": [{"kind": "write", "tag": "bus-5.voltage", "value": "x"}]}]}),
        json!({"scenarios": [{"edits": [{"kind": "load_scale", "factor": 1e200}, {"kind": "load_scale", "factor": 1e200}]}]}),
    ];
    for b in bad {
        let (s, v) = call(&app, "PUT", SAVED, b.clone()).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{b} {v}");
        let (_, v) = call(&app, "GET", SAVED, json!(null)).await;
        assert_eq!(v, two_scenarios());
    }
}

#[tokio::test]
async fn a_hand_written_scenario_file_that_does_not_parse_is_422() {
    let app = app("sv-parse", &[("g", ieee9_text())]);
    let f = dir_of("sv-parse").join("scenarios");
    std::fs::create_dir_all(&f).unwrap();
    std::fs::write(f.join("g.yaml"), "scenarios: [{edits: [{kind: explode}]}]").unwrap();
    let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("scenarios/g.yaml does not parse"),
        "{v}"
    );
}

#[tokio::test]
async fn a_hand_written_scenario_file_with_a_bad_edit_is_422_with_the_reason() {
    let bad = [
        "scenarios: [{edits: []}]",
        "scenarios: [{edits: [{kind: load_scale, factor: 0}]}]",
        "scenarios: [{edits: [{kind: write, tag: bus-5.voltage, value: x}]}]",
        "scenarios: [{edits: [{kind: load_scale, factor: 1e200}, {kind: load_scale, factor: 1e200}]}]",
    ];
    for (i, text) in bad.iter().enumerate() {
        let tag = format!("sv-edit{i}");
        let app = app(&tag, &[("g", ieee9_text())]);
        let f = dir_of(&tag).join("scenarios");
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("g.yaml"), text).unwrap();
        let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{text} {v}");
        assert!(
            v["error"]
                .as_str()
                .unwrap()
                .starts_with("scenarios/g.yaml: "),
            "{v}"
        );
    }
}

#[tokio::test]
async fn an_empty_list_removes_the_file() {
    let app = app("sv-empty", &[("g", ieee9_text())]);
    let file = dir_of("sv-empty").join("scenarios/g.yaml");
    call(&app, "PUT", SAVED, two_scenarios()).await;
    assert!(file.exists());
    let (s, v) = call(&app, "PUT", SAVED, json!({"scenarios": []})).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"scenarios": []})));
    assert!(!file.exists());
    // no file already: still fine
    let (s, _) = call(&app, "PUT", SAVED, json!({"scenarios": []})).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn deleting_a_diagram_removes_its_scenario_file() {
    let app = app("sv-del", &[("g", ieee9_text())]);
    let file = dir_of("sv-del").join("scenarios/g.yaml");
    call(&app, "PUT", SAVED, two_scenarios()).await;
    let (s, _) = call(&app, "DELETE", "/api/diagrams/g", json!(null)).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!file.exists());
}

#[tokio::test]
async fn saved_scenarios_work_on_a_run_only_model() {
    let app = app("sv-v1", &[("g", ring300())]);
    let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"scenarios": []})));
    let (s, v) = call(&app, "PUT", SAVED, two_scenarios()).await;
    assert_eq!((s, &v), (StatusCode::OK, &two_scenarios()));
    let (s, v) = call(&app, "GET", SAVED, json!(null)).await;
    assert_eq!((s, &v), (StatusCode::OK, &two_scenarios()));
}

#[tokio::test]
async fn the_workspace_poll_ignores_the_scenario_folder() {
    let st = state("sv-poll", &[("g", ieee9_text())]);
    let app = router(st.clone());
    call(&app, "PUT", SAVED, two_scenarios()).await;
    assert!(st.ws.lock().unwrap().rescan().is_empty());
    let (_, v) = call(&app, "GET", "/api/diagrams", json!(null)).await;
    assert_eq!(v.as_array().unwrap().len(), 1, "{v}");
}

#[tokio::test]
async fn scenario_routes_for_a_missing_diagram_are_404() {
    let app = app("sv-404", &[("g", ieee9_text())]);
    for m in ["GET", "PUT"] {
        let (s, v) = call(
            &app,
            m,
            "/api/diagrams/nope/analyze/scenarios",
            json!({"scenarios": []}),
        )
        .await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{m} {v}");
    }
}

const FIXES: &str = "/api/diagrams/g/analyze/fixes";

/// Wait until the generator power and the frequency stop moving (governors, AGC).
async fn steady(app: &Router) {
    let pick = |e: &Value| -> Vec<f64> {
        let m = e["values"].as_object().unwrap();
        let mut ks: Vec<_> = (m.keys())
            .filter(|k| k.ends_with(".mw") || k.ends_with("df_hz"))
            .collect();
        ks.sort();
        ks.iter().filter_map(|k| m[*k].as_f64()).collect()
    };
    let t0 = Instant::now();
    let mut e = event_after(app, 0.0).await;
    loop {
        let t = e["t"].as_f64().unwrap();
        let next = event_after(app, t + 1.0).await;
        let (a, b) = (pick(&e), pick(&next));
        if a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-4) {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "never steady");
        e = next;
    }
}

/// A live, steady ieee9 (with bus-5 load `load`), and the fix lists for `body`.
async fn fixes_of(tag: &str, load: Option<f64>, body: Value) -> (Router, Value) {
    let app = app(tag, &[("g", ieee9_text())]);
    live_ieee9(&app, load).await;
    steady(&app).await;
    let (s, v) = call(&app, "POST", FIXES, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    (app, v)
}

fn fix_edits(f: &Value) -> Vec<Value> {
    (f["edits"].as_array().unwrap().iter())
        .map(|e| json!({"kind": "write", "tag": e["tag"], "value": e["value"]}))
        .collect()
}

fn all_fixes(v: &Value) -> Vec<&Value> {
    let l = v["lists"].as_array().unwrap();
    (l.iter().flat_map(|l| l["fixes"].as_array().unwrap())).collect()
}

#[tokio::test]
async fn fixes_list_the_live_violations() {
    let (app, v) = fixes_of("fixes-list", Some(BUS5_LOAD), json!({})).await;
    assert_eq!(v["lists"][0]["problem"], "violation", "{v}");
    assert!(
        !v["lists"][0]["fixes"].as_array().unwrap().is_empty(),
        "{v}"
    );
    assert_eq!(v["not_run"], 0);
    stop(&app).await;
}

#[tokio::test]
async fn every_fix_reproduces_through_the_scenarios_route() {
    let (app, v) = fixes_of("fixes-repro", Some(BUS5_LOAD), json!({})).await;
    let fixes = all_fixes(&v);
    assert!(!fixes.is_empty(), "{v}");
    for f in fixes {
        let (s, r) = call(&app, "POST", SCEN, json!({"edits": fix_edits(f)})).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        assert_eq!(r["path"], "power", "{r}");
        assert!(
            r["delta"]["added"].as_array().unwrap().is_empty(),
            "{f} {r}"
        );
        let removed = r["delta"]["removed"].as_array().unwrap();
        assert!(!removed.is_empty(), "{f} {r}");
    }
    stop(&app).await;
}

#[tokio::test]
async fn fixes_never_write_the_live_run() {
    let app = app("fixes-live", &[("g", ieee9_text())]);
    live_ieee9(&app, Some(BUS5_LOAD)).await;
    steady(&app).await;
    let e = event_after(&app, 0.0).await;
    let (before, t) = (e["values"].clone(), e["t"].as_f64().unwrap());
    let (s, v) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let now = event_after(&app, t + 0.3).await["values"].clone();
    for f in all_fixes(&v) {
        for e in f["edits"].as_array().unwrap() {
            let tag = e["tag"].as_str().unwrap();
            assert_eq!(now[tag], before[tag], "{tag} changed");
        }
    }
    stop(&app).await;
}

#[tokio::test]
async fn an_n1_fix_reproduces_through_the_scenarios_route() {
    let body = json!({"edits": [{"kind": "outage", "element": "branch-1_1-4"}]});
    let (app, v) = fixes_of("fixes-n1-repro", None, body).await;
    let fixes = all_fixes(&v);
    assert!(!fixes.is_empty(), "{v}");
    for f in fixes {
        let (s, r) = call(&app, "POST", SCEN, json!({"edits": fix_edits(f)})).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        let n = r["scenario"]["violations"].as_array().unwrap().len();
        assert_eq!(json!(n), f["violations"], "{f} {r}");
    }
    stop(&app).await;
}

#[tokio::test]
async fn fixes_for_an_n1_row_start_with_its_outage() {
    let body = json!({"edits": [{"kind": "outage", "element": "branch-1_1-4"}]});
    let (app, v) = fixes_of("fixes-n1", None, body).await;
    assert!(!all_fixes(&v).is_empty(), "{v}");
    for f in all_fixes(&v) {
        let e = &f["edits"][0];
        assert_eq!(
            (e["tag"].as_str(), e["value"].as_f64()),
            (Some("branch-1_1-4.active"), Some(0.0)),
            "{f}"
        );
    }
    stop(&app).await;
}

#[tokio::test]
async fn fixes_refuse_what_they_cannot_do() {
    let (app, _) = fixes_of("fixes-no", Some(BUS5_LOAD), json!({})).await;
    let post = |b: Value| call(&app, "POST", FIXES, b);
    let (s, v) = post(json!({"edits": [{"kind": "load_scale", "factor": 1.1}]})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(
        v["error"],
        "Fix suggestions take outage and write edits only."
    );
    let w = json!({"edits": [{"kind": "write", "tag": "nope", "value": 1}]});
    let (s, v) = post(w).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(CASE_EDITS_OFFLINE))
    );
    let w = json!({"edits": [{"kind": "write", "tag": "branch-1_4-5.current", "value": 1}]});
    let (s, v) = post(w).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().contains("read-only"), "{v}");
    stop(&app).await;

    let app = app_of("fixes-feeder", feeder_yaml(&ieee13_path(), ""));
    run_tags(&app).await;
    let (s, v) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(FEEDER_FIXES))
    );
    stop(&app).await;

    let app = app_of("fixes-nopower", CONST.to_string());
    run_tags(&app).await;
    let (s, v) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(NO_POWER))
    );
    stop(&app).await;

    let app = app_of("fixes-norun", ieee9_text());
    let (s, _) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_second_search_waits_for_the_first() {
    let (app, runs) = app_runs("fixes-409", &[("g", ieee9_text())]);
    live_ieee9(&app, Some(BUS5_LOAD)).await;
    let held = runs.n1_slot().unwrap();
    let (s, v) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(
        v["error"],
        "Another analysis is already running. Try again when it ends."
    );
    drop(held);
    let (s, v) = call(&app, "POST", FIXES, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(runs.n1_slot().is_some());
    stop(&app).await;
}

fn app_of(tag: &str, text: String) -> Router {
    app(tag, &[("g", text)])
}

const SCREEN: &str = "/api/diagrams/g/analyze/screen";
const SENS: &str = "/api/diagrams/g/analyze/sensitivity";

#[tokio::test]
async fn the_dc_screen_lists_every_branch() {
    let app = app_of("screen-list", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", SCREEN, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for e in ["branch-1_1-4", "branch-1_3-6", "branch-1_8-2"] {
        let r = rows.iter().find(|r| r["element"] == e).unwrap();
        assert_eq!(r["splits"], true, "{e}");
    }
    assert_eq!(rows.iter().filter(|r| r["splits"] == true).count(), 3);
    stop(&app).await;
}

#[tokio::test]
async fn sensitivity_names_buses_and_outages() {
    let app = app_of("sens-list", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", SENS, json!({"branch": "branch-1_4-5"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["branch"], "branch-1_4-5");
    assert!(!v["buses"].as_array().unwrap().is_empty());
    assert!(!v["outages"].as_array().unwrap().is_empty());
    stop(&app).await;
}

#[tokio::test]
async fn screen_and_sensitivity_refuse_what_they_cannot_do() {
    let unp = StatusCode::UNPROCESSABLE_ENTITY;
    let b = json!({"branch": "branch-1_4-5"});
    let app = app_of("dc-feeder", feeder_yaml(&ieee13_path(), ""));
    run_tags(&app).await;
    for (u, body) in [(SCREEN, json!({})), (SENS, b.clone())] {
        let (s, v) = call(&app, "POST", u, body).await;
        assert_eq!((s, &v["error"]), (unp, &json!(FEEDER_DC)), "{u}");
    }
    stop(&app).await;

    let app = app_of("dc-nopower", CONST.to_string());
    call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    for (u, body) in [(SCREEN, json!({})), (SENS, b.clone())] {
        let (s, v) = call(&app, "POST", u, body).await;
        assert_eq!((s, &v["error"]), (unp, &json!(NO_POWER)), "{u}");
    }
    stop(&app).await;

    let app = app_of("dc-norun", ieee9_text());
    for (u, body) in [(SCREEN, json!({})), (SENS, b.clone())] {
        let (s, _) = call(&app, "POST", u, body).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{u}");
    }

    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", SENS, json!({"branch": "branch-9_9-9"})).await;
    assert_eq!(s, unp, "{v}");
    assert_eq!(v["error"], "No branch `branch-9_9-9` in this power model");
    let (s, _) = call(&app, "POST", SENS, json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    stop(&app).await;

    let app = app_of("dc-diverge", ieee9_text());
    live_ieee9(&app, Some(1.0e6)).await;
    for (u, body) in [(SCREEN, json!({})), (SENS, b)] {
        let (s, v) = call(&app, "POST", u, body).await;
        assert_eq!(
            (s, &v["error"]),
            (unp, &json!("Power flow did not converge")),
            "{u}"
        );
    }
    stop(&app).await;
}

const SC: &str = "/api/diagrams/g/analyze/short_circuit";

fn case9_yaml(extra: &str) -> String {
    let case = models().join("../../tests/golden/committed/case9.py");
    format!(
        "version: 1\ndt: 0.05\npower:\n  case: {}\n{extra}",
        case.display()
    )
}

#[tokio::test]
async fn short_circuit_reports_every_bus() {
    let app = app_of("sc-ieee9", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", SC, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for r in rows {
        assert!(r["ik3_ka"].as_f64().unwrap() > 0.0, "{r}");
        assert!(r["ik1_ka"].as_f64().unwrap() > 0.0, "{r}");
    }
    assert_eq!(v["assumed"]["grid"], true);
    stop(&app).await;
}

#[tokio::test]
async fn short_circuit_uses_the_yaml() {
    let ik3 = |extra: &'static str| async move {
        let app = app_of("sc-yaml", case9_yaml(extra));
        run_tags(&app).await;
        let (s, v) = call(&app, "POST", SC, json!({})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        stop(&app).await;
        (
            v["rows"][0]["ik3_pu"].as_f64().unwrap(),
            v["assumed"]["grid"].clone(),
        )
    };
    let (base, _) = ik3("").await;
    let (low, assumed) = ik3("  short_circuit: {grid: {s_sc_mva: 1000}}\n").await;
    assert!(low < base, "{low} {base}");
    assert_eq!(assumed, true);
}

#[tokio::test]
async fn short_circuit_refuses_a_feeder() {
    let app = app_of("sc-feeder", feeder_yaml(&ieee13_path(), ""));
    run_tags(&app).await;
    let (s, v) = call(&app, "POST", SC, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(FEEDER_SC))
    );
    stop(&app).await;

    let app = app_of("sc-nopower", CONST.to_string());
    call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    let (s, v) = call(&app, "POST", SC, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(NO_POWER))
    );
    stop(&app).await;
}

// ---- PV and QV curves --------------------------------------------------------------------------------------------

const PV: &str = "/api/diagrams/g/analyze/pv";
const QV: &str = "/api/diagrams/g/analyze/qv";

#[tokio::test]
async fn pv_route_on_ieee9() {
    let app = app_of("pv-ieee9", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", PV, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["nose"], true);
    assert_eq!(v["load_mw"][0].as_f64().unwrap(), 315.0);
    assert!(v["max_lam"].as_f64().unwrap() > 0.0);
    stop(&app).await;
}

#[tokio::test]
async fn qv_route_on_ieee9() {
    let app = app_of("qv-ieee9", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", QV, json!({"bus": "bus-5"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let vs: Vec<f64> = (v["v"].as_array().unwrap().iter())
        .map(|x| x.as_f64().unwrap())
        .collect();
    assert!(
        vs.len() > 10 && vs.windows(2).all(|w| w[0] < w[1]),
        "{vs:?}"
    );
    assert_eq!(v["bus"], "bus-5");
    stop(&app).await;
}

#[tokio::test]
async fn qv_route_refuses_a_generator_bus() {
    let app = app_of("qv-gen", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", QV, json!({"bus": "bus-2"})).await;
    assert_eq!(
        (s, &v["error"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("QV curve needs a load bus. bus-2 has a generator in service.")
        )
    );
    let (s, _) = call(&app, "POST", QV, json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    stop(&app).await;
}

#[tokio::test]
async fn pv_route_refuses_a_feeder() {
    let app = app_of("pv-feeder", feeder_yaml(&ieee13_path(), ""));
    run_tags(&app).await;
    for (u, b) in [(PV, json!({})), (QV, json!({"bus": "x"}))] {
        let (s, v) = call(&app, "POST", u, b).await;
        assert_eq!(
            (s, &v["error"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!(FEEDER_STAB))
        );
    }
    stop(&app).await;

    let app = app_of("pv-nopower", CONST.to_string());
    call(&app, "POST", "/api/diagrams/g/run", json!({})).await;
    let (s, v) = call(&app, "POST", PV, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(NO_POWER))
    );
    stop(&app).await;
}

#[tokio::test]
async fn pv_route_takes_the_n1_slot() {
    let (app, runs) = app_runs("pv-slot", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let held = runs.n1_slot().unwrap();
    let busy = json!("Another analysis is already running. Try again when it ends.");
    for (u, b) in [(PV, json!({})), (QV, json!({"bus": "bus-5"}))] {
        let (s, v) = call(&app, "POST", u, b).await;
        assert_eq!((s, &v["error"]), (StatusCode::CONFLICT, &busy));
    }
    drop(held);
    let (s, v) = call(&app, "POST", PV, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // The request frees the slot when it ends.
    assert!(runs.n1_slot().is_some());
    stop(&app).await;
}

#[tokio::test]
async fn pv_follows_a_moved_slack() {
    let app = app_of("pv-slack", ieee9_text());
    live_ieee9(&app, None).await;
    let (_, a) = call(&app, "POST", PV, json!({})).await;
    let w = json!({"writes": [{"tag": "bus-1.slack", "value": false}, {"tag": "bus-2.slack", "value": true}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/g/run/writes", w).await;
    assert_eq!((s, &v["refused"]), (StatusCode::OK, &json!([])), "{v}");
    let t0 = Instant::now();
    loop {
        let (_, e) = call(&app, "GET", "/api/diagrams/g/run", json!(null)).await;
        if e["values"]["bus-2.slack"] == json!(1.0) {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "the write never showed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (s, b) = call(&app, "POST", PV, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_ne!(a["max_lam"], b["max_lam"], "{a} {b}");
    stop(&app).await;
}

// ---- OPF ---------------------------------------------------------------------------------------------------------

const OPF: &str = "/api/diagrams/g/analyze/opf";

fn opf_case9() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed/opf_case9.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[tokio::test]
async fn opf_route_on_ieee9() {
    let app = app_of("opf-ieee9", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["gens"].as_array().unwrap().len(), 3);
    // The ieee9 diagram has the DC data of MATPOWER case9, so the cost is the golden one and no limit binds.
    let f = opf_case9()["f"].as_f64().unwrap();
    assert!((v["cost"].as_f64().unwrap() / f - 1.0).abs() < 1e-6, "{v}");
    let lmp: Vec<f64> = (v["buses"].as_array().unwrap().iter())
        .map(|b| b["lmp"].as_f64().unwrap())
        .collect();
    assert!(
        lmp.iter().all(|l| (l / lmp[0] - 1.0).abs() < 1e-6),
        "{lmp:?}"
    );
    // what runs now is dearer. The costs are those of case9: 0.11 P^2 + 5 P + 150, 0.085 P^2 + 1.2 P + 600, 0.1225 P^2 + P + 335
    let now = v["now"]["gens"].as_array().unwrap();
    let names: Vec<_> = now.iter().map(|g| &g["name"]).collect();
    let same: Vec<_> = (v["gens"].as_array().unwrap().iter())
        .map(|g| &g["name"])
        .collect();
    assert_eq!(names, same);
    let p: Vec<f64> = now.iter().map(|g| g["pg_mw"].as_f64().unwrap()).collect();
    let of = [
        [0.11, 5.0, 150.0],
        [0.085, 1.2, 600.0],
        [0.1225, 1.0, 335.0],
    ];
    let sum: f64 = (p.iter().zip(of))
        .map(|(p, [a, b, c])| a * p * p + b * p + c)
        .sum();
    let cost = v["now"]["cost"].as_f64().unwrap();
    assert!((cost - sum).abs() < 1e-6, "{cost} {sum}");
    // the slack takes what 163 and 85 MW leave of 315 MW, and the losses
    assert_eq!(p[1..], [163.0, 85.0]);
    assert!((67.0..75.0).contains(&p[0]) && cost > f, "{v}");
    stop(&app).await;
}

#[tokio::test]
async fn opf_route_takes_a_mode() {
    let app = app_of("opf-mode", ieee9_text());
    live_ieee9(&app, None).await;
    let (s, dc) = call(&app, "POST", OPF, json!({ "mode": "dc" })).await;
    assert_eq!(s, StatusCode::OK, "{dc}");
    assert_eq!(call(&app, "POST", OPF, json!({})).await.1, dc);
    // `call` always sends JSON, so build the empty body here.
    let r = Request::post(OPF).header("host", "127.0.0.1:7654");
    let r = r.header("content-type", "application/json");
    let r = r.body(Body::empty()).unwrap();
    let r = app.clone().oneshot(r).await.unwrap();
    let b = to_bytes(r.into_body(), usize::MAX).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap(), dc);
    assert!(dc["buses"][0].get("vm_pu").is_none(), "{dc}");
    let (s, ac) = call(&app, "POST", OPF, json!({ "mode": "ac" })).await;
    assert_eq!(s, StatusCode::OK, "{ac}");
    // AC pays the losses that DC leaves out.
    let cost = |v: &Value| v["cost"].as_f64().unwrap();
    assert!(cost(&ac) > cost(&dc), "{ac}");
    let vm = ac["buses"][0]["vm_pu"].as_f64().unwrap();
    assert!((0.9..=1.1 + 1e-6).contains(&vm), "{ac}");
    assert!(ac["gens"][0]["qg_mvar"].is_f64(), "{ac}");
    let loss: f64 = (ac["branches"].as_array().unwrap().iter())
        .map(|b| b["pf_mw"].as_f64().unwrap() + b["pt_mw"].as_f64().unwrap())
        .sum();
    assert!(loss > 0.0, "{ac}");
    let (s, v) = call(&app, "POST", OPF, json!({ "mode": "socp" })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    stop(&app).await;
}

#[tokio::test]
async fn opf_route_refuses_a_feeder() {
    let app = app_of("opf-feeder", feeder_yaml(&ieee13_path(), ""));
    run_tags(&app).await;
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!(FEEDER_OPF))
    );
    stop(&app).await;
}

/// The ieee9 diagram without one parameter of `gen_2` (and the list items under it).
fn without(param: &str) -> String {
    let t = ieee9_text();
    let i = t.find("- id: gen_2\n").unwrap();
    let j = i + t[i..].find(&format!("    {param}:")).unwrap();
    let rest = &t[j..];
    let mut k = rest.find('\n').unwrap() + 1;
    while rest[k..].starts_with("    - ") {
        k += rest[k..].find('\n').unwrap() + 1;
    }
    format!("{}{}", &t[..j], &rest[k..])
}

#[tokio::test]
async fn opf_route_needs_costs() {
    let app = app_of("opf-cost", without("cost"));
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("OPF needs a cost for every generator in service. generator-1_bus-2 has none.")
        )
    );
    stop(&app).await;
}

#[tokio::test]
async fn opf_needs_pmax_on_a_diagram_generator() {
    let app = app_of("opf-pmax", without("pmax"));
    live_ieee9(&app, None).await;
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("OPF needs PMAX for every generator in service. generator-1_bus-2 has none.")
        )
    );
    stop(&app).await;
}

#[tokio::test]
async fn opf_route_takes_the_n1_slot() {
    let (app, runs) = app_runs("opf-slot", &[("g", ieee9_text())]);
    live_ieee9(&app, None).await;
    let held = runs.n1_slot().unwrap();
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(
        (s, &v["error"]),
        (
            StatusCode::CONFLICT,
            &json!("Another analysis is already running. Try again when it ends.")
        )
    );
    drop(held);
    let (s, v) = call(&app, "POST", OPF, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    stop(&app).await;
}

// ---- safety ------------------------------------------------------------------------------------------------------

const SAFETY: &str = "/api/diagrams/g/safety";
const PROVE: &str = "/api/diagrams/g/safety/prove";
const MARGIN: &str = "/api/diagrams/g/safety/margin";
const LOWER: &str = "lock.height > 5.5 && lowergate.open";
const UPPER: &str = "lock.height < 14.5 && uppergate.open";

fn waterway() -> String {
    std::fs::read_to_string(models().join("waterway.yaml")).unwrap()
}

/// The config of `rtu-1` or `rtu-2` of the waterway, put beside the model of the test `tag`.
fn beside(tag: &str, rtu: &str, edit: impl Fn(String) -> String) {
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/range/waterway");
    let xml = std::fs::read_to_string(from.join(rtu).join("config.xml")).unwrap();
    std::fs::write(dir_of(tag).join(format!("{rtu}.xml")), edit(xml)).unwrap();
}

async fn ok(app: &Router, method: &str, uri: &str, body: Value) -> Value {
    let (s, v) = call(app, method, uri, body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v
}

#[tokio::test]
async fn safety_refuses_too_many_rules_and_a_rule_that_is_too_deep() {
    let app = app_of("safe-large", waterway());
    let ask = |rules: Vec<String>| json!({"rules": rules, "seconds": 1.0});
    let (s, v) = call(&app, "POST", PROVE, ask(vec![LOWER.into(); 21])).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v.to_string().contains("At most 20 rules"), "{v}");
    let deep = "(".repeat(100_000) + "1" + &")".repeat(100_000);
    let v = ok(&app, "POST", PROVE, ask(vec![deep.clone()])).await;
    let error = v["results"][0]["error"].as_str().unwrap();
    assert!(error.ends_with("too many levels of brackets, signs and choices"));
    let limit = json!({"event": "pump.run=0", "limit": deep, "action": "pump.run=1"});
    let (s, _) = call(&app, "POST", MARGIN, limit).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn safety_compares_the_rules_through_the_rtus_beside_the_model() {
    let app = app_of("safe-files", waterway());
    beside("safe-files", "rtu-1", |t| t);
    beside("safe-files", "rtu-2", |t| t);
    std::fs::write(dir_of("safe-files").join("notes.xml"), "<notes/>").unwrap();
    let v = ok(&app, "GET", SAFETY, json!(null)).await;
    assert_eq!(
        v["rtus"],
        json!({"from": "files", "names": ["rtu-1", "rtu-2"], "left": []})
    );
    let tags = v["tags"].as_array().unwrap();
    assert!(tags.iter().any(|t| t["tag"] == "lock.height"), "{tags:?}");

    let rules = json!([LOWER, UPPER, "lock.nosuch > 1"]);
    let v = ok(&app, "POST", PROVE, json!({"rules": rules, "seconds": 60})).await;
    let r = v["results"].as_array().unwrap();
    let hits = |r: &Value| {
        let f = &r["findings"][0];
        (
            f["provider_tag"].clone(),
            f["hits"].clone(),
            r["searched"]["moments"].clone(),
        )
    };
    // the numbers of the command line
    assert_eq!(hits(&r[0]), (json!("lowergate.open"), json!(38), json!(60)));
    assert_eq!(hits(&r[1]).0, "uppergate.open");
    assert_eq!(r[2]["never"], "lock.nosuch > 1");
    assert!(
        r[2]["error"].as_str().unwrap().contains("lock.nosuch"),
        "{}",
        r[2]
    );
    let lines = v["quiet"]["lines"].as_array().unwrap();
    assert_eq!((lines.len(), &lines[0]["tag"]), (1, &json!("lock.height")));
    // a longer time keeps to 60 cells
    let v = ok(
        &app,
        "POST",
        PROVE,
        json!({"rules": [LOWER], "seconds": 300}),
    )
    .await;
    let s = &v["results"][0]["searched"];
    assert_eq!((&s["moments"], &s["every"]), (&json!(60), &json!(5.0)));
}

#[tokio::test]
async fn safety_leaves_out_an_rtu_that_does_not_fit_and_says_so() {
    let app = app_of("safe-left", waterway());
    beside("safe-left", "rtu-1", |t| t);
    beside("safe-left", "rtu-2", |t| {
        t.replace("uppervalve.open", "another.valve")
    });
    let v = ok(&app, "GET", SAFETY, json!(null)).await;
    assert_eq!(v["rtus"]["names"], json!(["rtu-1"]));
    assert_eq!(
        v["rtus"]["left"],
        json!(["rtu-2.xml: the model takes no write to `another.valve`"])
    );
    let link = "<comms><modbus-client><endpoint>tcp://127.0.0.1:503</endpoint></modbus-client>";
    beside("safe-left", "rtu-1", |t| t.replacen("<comms>", link, 1));
    let v = ok(&app, "GET", SAFETY, json!(null)).await;
    assert_eq!(
        (&v["rtus"]["from"], &v["rtus"]["names"]),
        (&json!("made"), &json!(["rtu"]))
    );
    let left = v["rtus"]["left"].as_array().unwrap();
    assert!(
        left.iter()
            .any(|l| l.as_str().unwrap().contains("links the device")),
        "{left:?}"
    );
}

/// The commands of the shipped lock are inputs that it does not publish, and an RTU that is made up can still write them.
#[tokio::test]
async fn safety_uses_the_devices_of_a_diagram_and_makes_one_up_without() {
    let lock = || std::fs::read_to_string(models().join("lock-and-dam.yaml")).unwrap();
    let made = app_of("safe-made", lock());
    let v = ok(&made, "GET", SAFETY, json!(null)).await;
    assert_eq!(
        v["rtus"],
        json!({"from": "made", "names": ["rtu"], "left": []})
    );
    // the page marks the block of a write
    let blocks = (&v["blocks"]["bus-3"], &v["blocks"]["branch-1_1-2"]);
    assert_eq!(blocks, (&json!("b3"), &json!("l12")), "{v}");
    let rule = json!({"rules": ["lower_gate.position > 0.02"], "seconds": 5});
    let r = ok(&made, "POST", PROVE, rule.clone()).await["results"][0].clone();
    let tags: Vec<_> = (r["searched"]["points"].as_array().unwrap().iter())
        .map(|p| p["provider_tag"].as_str().unwrap())
        .collect();
    assert!(
        tags.contains(&"upper_gate.cmd") && tags.contains(&"branch-1_1-2.active"),
        "{tags:?}"
    );
    assert!(!tags.iter().any(|t| t.ends_with(".voltage")), "{tags:?}");
    assert_eq!(r["findings"][0]["provider_tag"], "lower_gate.cmd", "{r}");

    let devices = "\ndevices:\n  - {name: valve-rtu, kind: rtu, protocol: modbus, points: [{tag: br23.closed}]}\n  \
        - {name: front, kind: fep, protocol: dnp3, polls: [valve-rtu]}\n";
    let out = "  - {id: o_br, type: output, params: {tag: br23.closed, kind: binary}, at: [0, 0]}\nwires:\n  - {from: br23_in.out, to: o_br.in}\n";
    let own = app_of("safe-own", lock().replacen("wires:\n", out, 1) + devices);
    let v = ok(&own, "GET", SAFETY, json!(null)).await;
    let from = (&v["rtus"]["from"], &v["rtus"]["names"]);
    assert_eq!(from, (&json!("devices"), &json!(["valve-rtu"])), "{v}");
    assert_eq!(
        v["rtus"]["left"].as_array().unwrap().len(),
        1,
        "the FEP: {v}"
    );
    let r = ok(&own, "POST", PROVE, rule).await["results"][0].clone();
    let points = r["searched"]["points"].as_array().unwrap();
    assert_eq!(
        points.len(),
        1,
        "only what the RTU of the diagram can write: {r}"
    );
}

#[tokio::test]
async fn safety_says_how_long_there_is_to_act() {
    let tank = "version: 1\ndt: 0.1\ninputs:\n  pump.run: {type: binary, default: true}\n  drain.open: {type: analog, default: 1, min: 0, max: 1}\n\
        states:\n  tank.level: {ode: '(pump.run ? 0.1 : 0) * (1 - drain.open)', init: 2}\n\
        outputs:\n  pump.run: {type: binary}\n  drain.open: {type: analog}\n  tank.level: {type: analog}\n";
    let app = app_of("safe-margin", tank.into());
    let ask = json!({"event": "drain.open=0", "limit": "tank.level < 4", "action": "pump.run=false", "hmi_poll": 5});
    let v = ok(&app, "POST", MARGIN, ask.clone()).await;
    // 2 m at 0.1 m/s
    assert_eq!(v["result"], "last moment", "{v}");
    assert!((v["breaks"].as_f64().unwrap() - 20.0).abs() < 0.2, "{v}");
    let person = &v["layers"][0];
    assert_eq!(
        (&person["layer"], &person["verdict"]),
        (&json!("HMI person"), &json!("in time"))
    );
    assert_eq!(v["curve"]["tag"], "tank.level");
    assert_eq!(v["rtus"]["from"], "made");
    let with = |key: &str, x: Value| {
        let mut a = ask.clone();
        a[key] = x;
        a
    };
    let (s, v) = call(
        &app,
        "POST",
        MARGIN,
        with("action", json!("pump.rum=false")),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("did you mean `pump.run`"),
        "{v}"
    );
    for (key, x) in [("hmi_poll", 0.0), ("horizon", 1e9)] {
        let (s, v) = call(&app, "POST", MARGIN, with(key, json!(x))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{key} {v}");
    }
}

#[tokio::test]
async fn safety_takes_the_slot_and_needs_something_to_write() {
    let (app, runs) = app_runs("safe-slot", &[("g", CONST.to_string())]);
    let ask = json!({"rules": ["o > 5"], "seconds": 5});
    let (s, v) = call(&app, "POST", PROVE, ask.clone()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("Nobody can write a tag"),
        "{v}"
    );
    let held = runs.n1_slot().unwrap();
    for (uri, body) in [
        (PROVE, ask),
        (
            MARGIN,
            json!({"event": "a=1", "limit": "o > 5", "action": "a=0"}),
        ),
    ] {
        let (s, v) = call(&app, "POST", uri, body).await;
        assert_eq!(s, StatusCode::CONFLICT, "{v}");
    }
    drop(held);
}
