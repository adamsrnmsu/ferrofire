//! The live power snapshot: asked of a running diagram, answered between two run ticks.

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use ferrofire::model::diagram::parse;
use ferrofire::power::analyze::{FEEDER_N1, NO_POWER};
use ferrofire::power::case::PD;
use ferrofire::power::Snap;
use ferrofire::studio::actions::Bases;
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
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models")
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

// ---- the route ---------------------------------------------------------------------------------------------------

/// A router over a workspace folder that holds `files` (name, text) as they are.
fn app(tag: &str, files: &[(&str, String)]) -> Router {
    app_runs(tag, files).0
}

/// The same, with a handle on the server's `Runs`.
fn app_runs(tag: &str, files: &[(&str, String)]) -> (Router, Arc<Runs>) {
    let d = std::env::temp_dir().join(format!("ff-analyze-{}-{tag}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    for (n, t) in files {
        std::fs::write(d.join(format!("{n}.yaml")), t).unwrap();
    }
    let runs = Arc::new(Runs::new(broadcast::channel(4096).0));
    let router = router(AppState {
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
    });
    (router, runs)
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
                .clone()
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
    let before = overruns(&app).await;
    // Under llvm-cov on a busy CI runner one overrun can happen by chance. If N-1 starved the run for the whole
    // 5 s window, the run would miss about 50 steps (dt 0.1 s), so a growth above 1 still fails.
    let (s, v) = call(&app, "POST", ANALYZE, json!({"n1": true, "budget_s": 5})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(!v["n1"]["rows"].as_array().unwrap().is_empty());
    let (b, a) = (
        before.as_u64().unwrap(),
        overruns(&app).await.as_u64().unwrap(),
    );
    eprintln!("overruns {b} -> {a}");
    assert!(a <= b + 1, "overruns grew from {b} to {a}");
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
        "An N-1 is already running. Try again when it ends."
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
    models().join("../tests/fixtures/feeder/ieee13.feeder.json")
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
