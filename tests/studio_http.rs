use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use clap::Parser;
use ferrofire::fd::ladder::parse_file;
use ferrofire::model::diagram::ladder::Program;
use ferrofire::model::diagram::parse;
use ferrofire::studio::actions::Bases;
use ferrofire::studio::http::{router, router_with, AppState, Config};
use ferrofire::studio::workspace::Workspace;
use ferrofire::studio::{run, state, StudioArgs};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_stream::StreamExt;
use tower::ServiceExt;

const LAG: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: l.in}\n  - {from: l.out, to: o.in}\n";
const PASS: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";
const LOOSE: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";

#[derive(Parser)]
struct W {
    #[command(flatten)]
    a: StudioArgs,
}

fn args(v: &[&str]) -> StudioArgs {
    W::parse_from(std::iter::once("studio").chain(v.iter().copied())).a
}

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-http-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn dj(y: &str) -> Value {
    serde_json::to_value(parse(y).unwrap()).unwrap()
}

fn host_bases() -> Bases {
    let b = PathBuf::from(env!("CARGO_BIN_EXE_ferrofire"));
    if cfg!(target_arch = "x86_64") {
        Bases {
            x86_64: Some(b),
            aarch64: None,
        }
    } else {
        Bases {
            x86_64: None,
            aarch64: Some(b),
        }
    }
}

fn host_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "aarch64"
    }
}

fn state_in(d: &std::path::Path, token: Option<&str>, hosts: &[&str], bases: Bases) -> AppState {
    AppState {
        ws: Arc::new(Mutex::new(Workspace::open(d).unwrap())),
        runs: Arc::new(ferrofire::studio::run::Runs::new(
            tokio::sync::broadcast::channel(256).0,
        )),
        cfg: Arc::new(Config {
            dir: d.to_path_buf(),
            token: token.map(String::from),
            hosts: hosts.iter().map(|s| s.to_string()).collect(),
            bases,
        }),
        range: Default::default(),
        #[cfg(feature = "elastic")]
        tutor: Arc::new(ferrofire::studio::tutor::Tutor::new(true, None, None)),
    }
}

fn app(t: &str) -> (Router, AppState, PathBuf) {
    let d = dir(t);
    let st = state_in(&d, None, &[], host_bases());
    (router(st.clone()), st, d)
}

async fn raw(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<&str>,
    hdrs: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut r = Request::builder().method(method).uri(uri);
    let has = |n: &str| hdrs.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
    if !has("host") {
        r = r.header("host", "127.0.0.1:7654");
    }
    if !has("content-type") && method != "GET" {
        r = r.header("content-type", "application/json");
    }
    for (k, v) in hdrs {
        r = r.header(*k, *v);
    }
    let resp = app
        .clone()
        .oneshot(r.body(Body::from(body.unwrap_or("").to_string())).unwrap())
        .await
        .unwrap();
    let (p, b) = resp.into_parts();
    // an event stream never ends: report the head only
    let sse = p
        .headers
        .get("content-type")
        .is_some_and(|c| c.as_bytes().starts_with(b"text/event-stream"));
    let body = if sse {
        vec![]
    } else {
        to_bytes(b, usize::MAX).await.unwrap().to_vec()
    };
    (p.status, p.headers, body)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let (s, _, b) = raw(
        app,
        method,
        uri,
        body.map(|v| v.to_string()).as_deref(),
        &[],
    )
    .await;
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn make(app: &Router, name: &str, y: &str) -> u64 {
    let (s, v) = call(
        app,
        "POST",
        "/api/diagrams",
        Some(json!({"name": name, "diagram": dj(y)})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    v["rev"].as_u64().unwrap()
}

#[tokio::test]
async fn crud_round_trip() {
    let (app, _, d) = app("crud");
    let (s, v) = call(&app, "GET", "/api/diagrams", None).await;
    assert_eq!((s, v), (StatusCode::OK, json!([])));
    let (s, v) = call(&app, "POST", "/api/diagrams", Some(json!({"name": "a"}))).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 1})));
    assert!(d.join("a.yaml").exists());
    let (_, v) = call(&app, "GET", "/api/diagrams", None).await;
    assert_eq!(
        v,
        json!([{"name": "a", "rev": 1, "blocks": 0, "kind": "diagram"}])
    );
    let (s, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (v["rev"].clone(), v["diagram"]["version"].clone()),
        (json!(1), json!(2))
    );
    let (s, v) = call(
        &app,
        "PUT",
        "/api/diagrams/a",
        Some(json!({"diagram": dj(LAG)})),
    )
    .await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 2})));
    let (_, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(v["diagram"]["blocks"].as_array().unwrap().len(), 3);
    let (s, v) = call(&app, "DELETE", "/api/diagrams/a", None).await;
    assert_eq!((s, v), (StatusCode::OK, json!({})));
    assert!(!d.join("a.yaml").exists());
    for m in ["GET", "DELETE"] {
        let (s, v) = call(&app, m, "/api/diagrams/a", None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
        assert!(v["error"].as_str().unwrap().contains("no diagram"));
    }
    let (s, _) = call(
        &app,
        "PUT",
        "/api/diagrams/a",
        Some(json!({"diagram": dj(LAG)})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": []})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn blocks_and_root() {
    let (app, _, _) = app("blocks");
    let (s, v) = call(&app, "GET", "/api/blocks", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v.as_array().unwrap().iter().any(|b| b["name"] == "gain"));
    for b in v.as_array().unwrap() {
        // the drawing hint is on the bus and nowhere else, and absent (not null) elsewhere
        assert_eq!(
            b.get("shape").and_then(|v| v.as_str()),
            (b["name"] == "bus").then_some("bar"),
            "{b}"
        );
    }
    let (s, h, b) = raw(&app, "GET", "/", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h["content-type"].to_str().unwrap().starts_with("text/html"));
    assert!(String::from_utf8(b).unwrap().contains("ferrofire studio"));
    // an unknown path is the editor's client-side route when it is embedded, else a 404
    let (s, _) = call(&app, "GET", "/nope", None).await;
    let want = if ferrofire::studio::assets::present() {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    };
    assert_eq!(s, want);
    let (s, _) = call(&app, "GET", "/api/nope", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn static_editor_is_served() {
    let d = dir("static");
    let app = router(state_in(&d, Some("t"), &[], host_bases()));
    let csp = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
    let (s, h, b) = raw(&app, "GET", "/", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h["content-type"].to_str().unwrap().starts_with("text/html"));
    assert_eq!(h["content-security-policy"], csp);
    assert_eq!(h["cache-control"], "no-cache");
    assert_eq!(h["x-content-type-options"], "nosniff");
    assert_eq!(h["referrer-policy"], "no-referrer");
    let html = String::from_utf8(b).unwrap();
    if ferrofire::studio::assets::present() {
        assert!(html.contains("id=\"root\""));
        let (s, _, b) = raw(&app, "GET", "/some/route", None, &[]).await;
        assert_eq!((s, b), (StatusCode::OK, html.into_bytes()));
        let js = ferrofire::studio::assets::ASSETS
            .iter()
            .find(|(p, _)| p.starts_with("assets/") && p.ends_with(".js"))
            .unwrap();
        let (s, h, b) = raw(&app, "GET", &format!("/{}", js.0), None, &[]).await;
        assert_eq!((s, b.as_slice()), (StatusCode::OK, js.1));
        assert_eq!(h["cache-control"], "max-age=31536000, immutable");
        assert_eq!(h["content-security-policy"], csp);
    } else {
        assert!(html.contains("no editor"));
        let (s, _, _) = raw(&app, "GET", "/some/route", None, &[]).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }
    for p in ["/assets/missing.js", "/assets/x/y.js", "/favicon.ico"] {
        let (s, _, _) = raw(&app, "GET", p, None, &[]).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{p}");
    }
    // static files need no token, the API does, and Host is still checked
    let (s, _, _) = raw(&app, "GET", "/api/diagrams", None, &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = raw(&app, "GET", "/", None, &[("host", "evil.example")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = raw(&app, "GET", "/", None, &[("origin", "http://evil.example")]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // only GET is static: a POST elsewhere still needs the token
    let (s, _, _) = raw(&app, "POST", "/", Some("{}"), &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn errors_are_json_with_the_right_status() {
    let (app, _, _) = app("errs");
    make(&app, "a", LAG).await;
    let (s, v) = call(&app, "POST", "/api/diagrams", Some(json!({"name": "a"}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("already exists"));
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams",
        Some(json!({"name": "Bad Name"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("bad diagram name"));
    for body in ["{", "[]", "{\"nom\": \"x\"}"] {
        let (s, _, b) = raw(&app, "POST", "/api/diagrams", Some(body), &[]).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
        assert!(serde_json::from_slice::<Value>(&b).unwrap()["error"].is_string());
    }
    let bad_op = json!({"ops": [{"op": "remove_block", "id": "zzz"}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(bad_op)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    // nothing was applied
    let (_, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(v["rev"], 1);
}

#[tokio::test]
async fn ops_and_conflict() {
    let (app, _, _) = app("ops");
    make(&app, "a", LAG).await;
    let add =
        |id: &str| json!({"op": "add_block", "id": id, "type": "constant", "params": {"value": 2}});
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [add("x")], "base_rev": 1})),
    )
    .await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 2})));
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [add("y")], "base_rev": 1})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["current"], 2);
    assert!(v["error"].as_str().unwrap().contains("stale"));
    let (s, v) = call(
        &app,
        "PUT",
        "/api/diagrams/a",
        Some(json!({"diagram": dj(LAG), "base_rev": 1})),
    )
    .await;
    assert_eq!((s, v["current"].clone()), (StatusCode::CONFLICT, json!(2)));
    // without base_rev the later edit wins
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [add("y")]})),
    )
    .await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 3})));
    let (s, v) = call(
        &app,
        "PUT",
        "/api/diagrams/a",
        Some(json!({"diagram": dj(LAG), "base_rev": 3})),
    )
    .await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 4})));
}

#[tokio::test]
async fn validate_endpoint() {
    let (app, _, _) = app("validate");
    make(&app, "ok", LAG).await;
    make(&app, "loose", LOOSE).await;
    let (s, v) = call(&app, "POST", "/api/diagrams/ok/validate", None).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"issues": []})));
    let (s, v) = call(&app, "POST", "/api/diagrams/loose/validate", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["issues"][0]["block"], "g");
    let (s, _) = call(&app, "POST", "/api/diagrams/none/validate", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn simulate_endpoint_returns_trace() {
    let (app, _, _) = app("sim");
    make(&app, "a", LAG).await;
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/simulate",
        Some(json!({"seconds": 1.0})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["t"].as_array().unwrap().len(), 21);
    let o = v["series"]["o"].as_array().unwrap();
    assert!(o[20].as_f64().unwrap() > 0.5, "{o:?}");
    // writes and tag selection travel through
    make(&app, "p", PASS).await;
    let req = json!({"seconds": 0.5, "tags": ["o"], "writes": [{"t": 0.0, "tag": "i", "value": 3.0}, {"t": 0.1, "tag": "i", "value": 99.0}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/p/simulate", Some(req)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["series"]["o"].as_array().unwrap().last().unwrap(), 3.0);
    assert_eq!(v["refused"].as_array().unwrap().len(), 1);
    // a request the engine calls bad is a 400 with a message
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/simulate",
        Some(json!({"seconds": -1.0})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].is_string());
    let (s, _) = call(&app, "POST", "/api/diagrams/a/simulate", Some(json!({}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(
        &app,
        "POST",
        "/api/diagrams/none/simulate",
        Some(json!({"seconds": 1.0})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn simulate_bad_diagram_is_422_with_issues() {
    let (app, _, _) = app("sim422");
    make(&app, "loose", LOOSE).await;
    let t = std::time::Instant::now();
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/loose/simulate",
        Some(json!({"seconds": 1e9})),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["issues"][0]["block"], "g");
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn explain_endpoint() {
    let (app, _, _) = app("explain");
    make(&app, "a", LAG).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/a/explain?tag=o", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["text"].as_str().unwrap().contains('o'));
    for q in ["?tag=nope", ""] {
        let (s, v) = call(&app, "GET", &format!("/api/diagrams/a/explain{q}"), None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{q}");
        assert!(v["error"].is_string());
    }
    let (s, _) = call(&app, "GET", "/api/diagrams/none/explain?tag=o", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[tokio::test]
async fn bundle_then_download() {
    let (app, _, d) = app("bundle");
    make(&app, "my-a", LAG).await;
    let arch = host_arch();
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/my-a/bundle",
        Some(json!({"arch": arch})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let file = format!("my-a-{arch}");
    assert_eq!(v["url"], format!("/api/bundles/{file}"));
    assert_eq!(v["path"], format!("bundles/{file}"));
    let (s, h, b) = raw(&app, "GET", &format!("/api/bundles/{file}"), None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "application/octet-stream");
    assert_eq!(b, std::fs::read(d.join("bundles").join(&file)).unwrap());
    assert!(b.len() > 1000);
}

#[tokio::test]
async fn bundle_errors() {
    let (app, _, _) = app("bundle-err");
    make(&app, "a", LAG).await;
    let other = if host_arch() == "x86_64" {
        "aarch64"
    } else {
        "x86_64"
    };
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/bundle",
        Some(json!({"arch": other})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("--base-"), "{v}");
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/bundle",
        Some(json!({"arch": "riscv"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("arch"));
    let (s, _) = call(
        &app,
        "POST",
        "/api/diagrams/none/bundle",
        Some(json!({"arch": host_arch()})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for f in ["a-x86_64", "a-aarch64"] {
        let (s, _) = call(&app, "GET", &format!("/api/bundles/{f}"), None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{f}");
    }
    for f in [
        "a",
        "a-riscv",
        "-x86_64",
        "A-x86_64",
        "a.yaml",
        "a-x86_64.tmp",
    ] {
        let (s, _) = call(&app, "GET", &format!("/api/bundles/{f}"), None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{f}");
    }
}

#[tokio::test]
async fn import_endpoint() {
    let (app, _, d) = app("import");
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (s, v) = call(
        &app,
        "POST",
        "/api/import",
        Some(json!({"name": "c9", "format": "py", "text": text})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["rev"], 1);
    assert!(v["warnings"].is_array());
    assert!(d.join("c9.yaml").exists());
    let (_, v) = call(&app, "GET", "/api/diagrams/c9", None).await;
    assert!(!v["diagram"]["blocks"].as_array().unwrap().is_empty());
    let (s, _) = call(
        &app,
        "POST",
        "/api/import",
        Some(json!({"name": "c9", "format": "py", "text": text})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let m = "function mpc = c\nmpc.version = '2';\nmpc.baseMVA = 100;\nmpc.bus = [\n 1 3 0 0 0 0 1 1 0 345 1 1.1 0.9;\n];\nmpc.gen = [\n 1 0 0 300 -300 1 100 1 250 10 0 0 0 0 0 0 0 0 0 0 0;\n];\nmpc.branch = [\n];\n";
    let (s, v) = call(
        &app,
        "POST",
        "/api/import",
        Some(json!({"name": "m1", "format": "m", "text": m})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(
        &app,
        "POST",
        "/api/import",
        Some(json!({"name": "bad", "format": "py", "text": "nonsense"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].is_string());
    assert!(!d.join("bad.yaml").exists());
    let (s, _) = call(
        &app,
        "POST",
        "/api/import",
        Some(json!({"name": "x", "format": "csv", "text": "z"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

fn listing(d: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = walk(d, d);
    v.sort();
    v
}

fn walk(root: &std::path::Path, p: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    for e in std::fs::read_dir(p).unwrap().flatten() {
        let q = e.path();
        out.push(q.strip_prefix(root).unwrap().display().to_string());
        if q.is_dir() {
            out.extend(walk(root, &q));
        }
    }
    out
}

#[tokio::test]
async fn names_cannot_escape_dir() {
    let root = dir("escape");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let st = state_in(&inner, None, &[], host_bases());
    let app = router(st);
    make(&app, "ok", LAG).await;
    let before = listing(&root);
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    for n in ["../x", "a/b", "/etc/x", "x.yaml", "", "..", "a\\b", "A"] {
        let (s, _) = call(&app, "POST", "/api/diagrams", Some(json!({"name": n}))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "create {n:?}");
        let (s, _) = call(
            &app,
            "POST",
            "/api/import",
            Some(json!({"name": n, "format": "py", "text": text})),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "import {n:?}");
    }
    for n in ["..%2Fx", "a%2Fb", "%2Fetc%2Fx", "x.yaml", "..%2Fok"] {
        let (s, _) = call(
            &app,
            "POST",
            &format!("/api/diagrams/{n}/bundle"),
            Some(json!({"arch": host_arch()})),
        )
        .await;
        assert!(
            s == StatusCode::BAD_REQUEST || s == StatusCode::NOT_FOUND,
            "bundle {n}: {s}"
        );
        let (s, _) = call(&app, "GET", &format!("/api/diagrams/{n}"), None).await;
        assert!(
            s == StatusCode::BAD_REQUEST || s == StatusCode::NOT_FOUND,
            "get {n}: {s}"
        );
    }
    std::fs::write(root.join("secret-x86_64"), "s").unwrap();
    std::fs::create_dir_all(inner.join("bundles")).unwrap();
    for n in [
        "..%2Fx",
        "..%2F..%2Fsecret-x86_64",
        "..%2Fsecret-x86_64",
        "%2Fetc%2Fpasswd",
    ] {
        let (s, _, b) = raw(&app, "GET", &format!("/api/bundles/{n}"), None, &[]).await;
        assert!(
            s == StatusCode::BAD_REQUEST || s == StatusCode::NOT_FOUND,
            "download {n}: {s}"
        );
        assert!(!b.starts_with(b"s"));
    }
    let after = listing(&root);
    let mut want = before.clone();
    want.push("secret-x86_64".into());
    want.push("inner/bundles".into());
    want.sort();
    assert_eq!(after, want);
}

#[tokio::test]
async fn foreign_host_or_origin_refused() {
    let (app, _, _) = app("host");
    let get = |h: &'static [(&'static str, &'static str)]| {
        let app = app.clone();
        async move { raw(&app, "GET", "/api/diagrams", None, h).await.0 }
    };
    for h in [
        "127.0.0.1",
        "127.0.0.1:7654",
        "localhost",
        "localhost:1",
        "[::1]",
        "[::1]:7654",
    ] {
        let (s, _, _) = raw(&app, "GET", "/api/diagrams", None, &[("host", h)]).await;
        assert_eq!(s, StatusCode::OK, "{h}");
    }
    for h in [
        "evil.example",
        "evil.example:7654",
        "127.0.0.1.evil.example",
        "localhost.evil.example:7654",
        "[::2]:7654",
        "10.0.0.1:7654",
        "",
    ] {
        let (s, _, b) = raw(&app, "GET", "/api/diagrams", None, &[("host", h)]).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{h:?}");
        assert!(String::from_utf8(b).unwrap().contains("host"));
    }
    // no Host header at all
    let r = Request::builder()
        .uri("/api/diagrams")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(r).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&[("origin", "http://127.0.0.1:7654")]).await,
        StatusCode::OK
    );
    assert_eq!(
        get(&[("origin", "http://evil.example")]).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&[("origin", "http://localhost:7654")]).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(get(&[("origin", "null")]).await, StatusCode::FORBIDDEN);
    assert_eq!(
        get(&[("origin", "http://127.0.0.1:7654.evil.example")]).await,
        StatusCode::FORBIDDEN
    );
    let (s, _, b) = raw(
        &app,
        "POST",
        "/api/diagrams",
        Some("{\"name\":\"x\"}"),
        &[("origin", "http://evil.example")],
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert!(String::from_utf8(b).unwrap().contains("origin"));
    assert_eq!(
        get(&[("host", "localhost:9"), ("origin", "https://localhost:9")]).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn configured_hosts_are_accepted() {
    let d = dir("hosts");
    let named = router(state_in(&d, Some("t"), &["192.168.1.5:7654"], host_bases()));
    let auth = [("authorization", "Bearer t")];
    let ask = |app: &Router, h: &'static str| {
        let app = app.clone();
        async move {
            let hs = [("host", h), ("authorization", "Bearer t")];
            raw(&app, "GET", "/api/diagrams", None, &hs).await.0
        }
    };
    assert_eq!(ask(&named, "192.168.1.5:7654").await, StatusCode::OK);
    assert_eq!(ask(&named, "192.168.1.6:7654").await, StatusCode::FORBIDDEN);
    assert_eq!(ask(&named, "192.168.1.5").await, StatusCode::FORBIDDEN);
    assert_eq!(
        raw(&named, "GET", "/api/diagrams", None, &auth).await.0,
        StatusCode::OK
    );
    let wild = router(state_in(&d, Some("t"), &["*"], host_bases()));
    assert_eq!(ask(&wild, "anything.example:1").await, StatusCode::OK);
    // the origin must still match the host it was sent to
    let hs = [
        ("host", "anything.example:1"),
        ("origin", "http://other.example:1"),
        ("authorization", "Bearer t"),
    ];
    assert_eq!(
        raw(&wild, "GET", "/api/diagrams", None, &hs).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn token_required_when_configured() {
    let d = dir("token");
    let st = state_in(&d, Some("s3cret"), &[], host_bases());
    let app = router(st);
    let g = |uri: &'static str, h: &'static [(&'static str, &'static str)]| {
        let app = app.clone();
        async move { raw(&app, "GET", uri, None, h).await }
    };
    let (s, _, b) = g("/api/diagrams", &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8(b).unwrap().contains("token"));
    assert_eq!(
        g("/api/diagrams", &[("authorization", "Bearer s3cret")])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        g("/api/diagrams", &[("authorization", "Bearer wrong")])
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        g("/api/diagrams", &[("authorization", "s3cret")]).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        g("/api/diagrams", &[("authorization", "Basic s3cret")])
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    // the query token is for EventSource only
    assert_eq!(
        g("/api/diagrams?token=s3cret", &[]).await.0,
        StatusCode::UNAUTHORIZED
    );
    // the editor page holds no data: no token
    assert_eq!(g("/?token=s3cret", &[]).await.0, StatusCode::OK);
    assert_eq!(g("/", &[]).await.0, StatusCode::OK);
    assert_eq!(
        g("/api/events?token=wrong", &[]).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(g("/api/events", &[]).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        g("/api/events?x=1&token=s3cret", &[]).await.0,
        StatusCode::OK
    );
    assert_eq!(g("/api/events?token=s3cret", &[]).await.0, StatusCode::OK);
    // the query token is percent-decoded; a token of the same length that differs is still refused
    assert_eq!(g("/api/events?token=s%33cret", &[]).await.0, StatusCode::OK);
    assert_eq!(
        g("/api/events?token=s%33cres", &[]).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        g("/api/events?token=s3cre", &[]).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        g("/api/events", &[("authorization", "Bearer s3cret")])
            .await
            .0,
        StatusCode::OK
    );
    // a bad token on a write is refused before the body is read
    let (s, _, _) = raw(&app, "POST", "/api/diagrams", Some("{\"name\":\"x\"}"), &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(!d.join("x.yaml").exists());
    let (s, _, _) = raw(
        &app,
        "POST",
        "/api/diagrams",
        Some("{\"name\":\"x\"}"),
        &[("authorization", "Bearer s3cret")],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn json_content_type_required() {
    let (app, _, d) = app("ctype");
    for m in ["POST", "PUT", "DELETE"] {
        let uri = if m == "POST" {
            "/api/diagrams"
        } else {
            "/api/diagrams/a"
        };
        let (s, _, b) = raw(
            &app,
            m,
            uri,
            Some("{\"name\":\"a\"}"),
            &[("content-type", "text/plain")],
        )
        .await;
        assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{m}");
        assert!(String::from_utf8(b).unwrap().contains("application/json"));
    }
    let r = Request::builder()
        .method("POST")
        .uri("/api/diagrams")
        .header("host", "localhost")
        .body(Body::from("{\"name\":\"a\"}"))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(r).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert!(!d.join("a.yaml").exists());
    let (s, _, _) = raw(
        &app,
        "POST",
        "/api/diagrams",
        Some("{\"name\":\"a\"}"),
        &[("content-type", "application/json; charset=utf-8")],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    // the media type is case-insensitive
    let (s, _, _) = raw(
        &app,
        "POST",
        "/api/diagrams",
        Some("{\"name\":\"c\"}"),
        &[("content-type", "Application/JSON; Charset=UTF-8")],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = raw(
        &app,
        "POST",
        "/api/diagrams",
        Some("{\"name\":\"b\"}"),
        &[("content-type", "application/jsonx")],
    )
    .await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // reads need no content type
    assert_eq!(
        raw(&app, "GET", "/api/diagrams", None, &[]).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn extra_routes_get_the_same_checks() {
    let d = dir("extra");
    let st = state_in(&d, Some("t"), &[], host_bases());
    let extra = Router::new().route("/mcp", axum::routing::post(|| async { "hi" }));
    let app = router_with(st, extra);
    let (s, _, _) = raw(&app, "POST", "/mcp", Some("{}"), &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, b) = raw(
        &app,
        "POST",
        "/mcp",
        Some("{}"),
        &[("authorization", "Bearer t")],
    )
    .await;
    assert_eq!((s, b), (StatusCode::OK, b"hi".to_vec()));
    let (s, _, _) = raw(
        &app,
        "POST",
        "/mcp",
        Some("{}"),
        &[("authorization", "Bearer t"), ("host", "evil.example")],
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = raw(
        &app,
        "GET",
        "/api/diagrams",
        None,
        &[("authorization", "Bearer t")],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

async fn next_frame(
    body: &mut (impl tokio_stream::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin),
) -> String {
    loop {
        let f = tokio::time::timeout(Duration::from_secs(2), body.next())
            .await
            .expect("event within 2s")
            .unwrap()
            .unwrap();
        let s = String::from_utf8(f.to_vec()).unwrap();
        if !s.trim_start().starts_with(':') && !s.trim().is_empty() {
            return s;
        }
    }
}

#[tokio::test]
async fn events_stream_sees_edit() {
    let (app, st, d) = app("events");
    make(&app, "a", LAG).await;
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let mut body = resp.into_body().into_data_stream();
    let op = json!({"ops": [{"op": "add_block", "id": "x", "type": "constant", "params": {"value": 2}}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 2})));
    let f = next_frame(&mut body).await;
    assert!(f.contains("event: change\n"), "{f}");
    let data: Value =
        serde_json::from_str(f.lines().find_map(|l| l.strip_prefix("data: ")).unwrap()).unwrap();
    assert_eq!(
        (
            data["name"].clone(),
            data["rev"].clone(),
            data["kind"].clone()
        ),
        (json!("a"), json!(2), json!("changed"))
    );
    assert_eq!(data["diagram"]["blocks"].as_array().unwrap().len(), 4);
    // a file broken by hand: an error event, the diagram stays
    std::fs::write(d.join("a.yaml"), "version: 2\nblocks: [").unwrap();
    st.ws.lock().unwrap().rescan();
    let f = next_frame(&mut body).await;
    assert!(f.contains("event: error\n"), "{f}");
    let (s, _) = call(&app, "DELETE", "/api/diagrams/a", None).await;
    assert_eq!(s, StatusCode::OK);
    let f = next_frame(&mut body).await;
    assert!(f.contains("event: deleted\n"), "{f}");
}

#[tokio::test]
async fn lagging_subscriber_is_told_to_resync() {
    let (app, st, _) = app("lag");
    make(&app, "a", LAG).await;
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut body = resp.into_body().into_data_stream();
    let mv = |x: f64| ferrofire::studio::workspace::Op::Move {
        id: "c".into(),
        at: [x, 0.0],
    };
    for i in 0..400 {
        st.ws
            .lock()
            .unwrap()
            .edit("a", None, &[mv(i as f64)])
            .unwrap();
    }
    let f = next_frame(&mut body).await;
    assert!(f.contains("event: resync\n"), "{f}");
}

#[test]
fn public_listen_needs_token() {
    let a = args(&[
        "--listen",
        "0.0.0.0:0",
        "--dir",
        dir("public").to_str().unwrap(),
    ]);
    let e = run(a.clone()).unwrap_err();
    assert!(e.contains("--token"), "{e}");
    assert!(state(&a).is_err());
    let mut with = a.clone();
    with.token = Some("t".into());
    let st = state(&with).unwrap();
    assert_eq!(st.cfg.hosts, vec!["*".to_string()]);
    assert_eq!(st.cfg.token.as_deref(), Some("t"));
    let mut named = with.clone();
    named.listen = "192.168.1.5:7654".parse().unwrap();
    assert_eq!(
        state(&named).unwrap().cfg.hosts,
        vec!["192.168.1.5:7654".to_string()]
    );
    named.token = None;
    assert!(state(&named).err().unwrap().contains("--token"));
    // an empty token would let an empty bearer in
    named.token = Some(String::new());
    assert_eq!(state(&named).err().unwrap(), "--token must not be empty");
    // loopback needs none
    let lo = args(&["--dir", dir("lo").to_str().unwrap()]);
    let st = state(&lo).unwrap();
    assert_eq!(st.cfg.hosts, vec!["127.0.0.1:7654".to_string()]);
    assert!(st.cfg.token.is_none());
    let mut v6 = lo.clone();
    v6.listen = "[::1]:7654".parse().unwrap();
    assert!(state(&v6).is_ok());
}

#[test]
fn mcp_stdio_skips_the_listen_check_and_refuses_a_token() {
    let d = dir("stdio-args");
    let d = d.to_str().unwrap();
    // no listener, so a public --listen needs no token
    let a = args(&["--mcp-stdio", "--listen", "0.0.0.0:0", "--dir", d]);
    assert!(state(&a).is_ok());
    // a token guards nothing there
    let a = args(&["--mcp-stdio", "--token", "t", "--dir", d]);
    assert!(state(&a).err().unwrap().contains("--mcp-stdio"));
}

#[test]
fn args_defaults_and_flags() {
    let a = args(&[]);
    assert_eq!(a.dir, PathBuf::from("."));
    assert_eq!(a.listen, "127.0.0.1:7654".parse().unwrap());
    assert!(
        a.token.is_none() && a.base_x86_64.is_none() && a.base_aarch64.is_none() && !a.mcp_stdio
    );
    let a = args(&[
        "--token",
        "t",
        "--base-x86-64",
        "/x",
        "--base-aarch64",
        "/y",
        "--mcp-stdio",
    ]);
    assert_eq!((a.token.as_deref(), a.mcp_stdio), (Some("t"), true));
    assert_eq!(
        (a.base_x86_64, a.base_aarch64),
        (Some("/x".into()), Some("/y".into()))
    );
    // explicit bases are kept; the empty slot takes the running executable
    let mut a = args(&[
        "--base-x86-64",
        "/x",
        "--base-aarch64",
        "/y",
        "--dir",
        dir("bases").to_str().unwrap(),
    ]);
    let b = &state(&a).unwrap().cfg.bases;
    assert_eq!(
        (b.x86_64.clone(), b.aarch64.clone()),
        (Some("/x".into()), Some("/y".into()))
    );
    a.base_x86_64 = None;
    a.base_aarch64 = None;
    let b = &state(&a).unwrap().cfg.bases;
    assert!(if cfg!(target_arch = "x86_64") {
        b.x86_64.is_some()
    } else {
        b.aarch64.is_some()
    });
}

#[test]
fn run_serves_and_polls_the_disk() {
    use std::io::{Read, Write};
    let d = dir("run");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let a = args(&["--listen", &listen, "--dir", d.to_str().unwrap()]);
    std::thread::spawn(move || run(a));
    let fetch = |path: &str| -> Option<String> {
        let mut s = std::net::TcpStream::connect(&listen).ok()?;
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: {listen}\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut out = String::new();
        s.read_to_string(&mut out).ok()?;
        Some(out)
    };
    let until = |path: &str, want: &str| {
        for _ in 0..100 {
            if fetch(path).is_some_and(|r| r.contains(want)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    };
    assert!(until("/api/diagrams", "200 OK"));
    std::fs::write(d.join("hand.yaml"), LAG).unwrap();
    assert!(
        until("/api/diagrams", "\"hand\""),
        "the poll never loaded hand.yaml"
    );
}

#[tokio::test]
async fn diagram_reply_and_events_carry_ports() {
    let (app, st, _d) = app("ports");
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: s, type: sum, params: {signs: '++'}}\n";
    make(&app, "a", y).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(s, StatusCode::OK);
    let names: Vec<&str> = v["ports"]["s"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["in1", "in2", "out"]);
    let mut rx = st.ws.lock().unwrap().subscribe();
    let op = json!({"ops": [{"op": "set_params", "id": "s", "params": {"signs": "+++"}}]});
    call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    let ev = rx.recv().await.unwrap();
    let ev = serde_json::to_value(&ev).unwrap();
    assert_eq!(ev["ports"]["s"].as_array().unwrap().len(), 4);
    st.ws.lock().unwrap().delete("a").unwrap();
    let ev = serde_json::to_value(rx.recv().await.unwrap()).unwrap();
    assert!(ev["ports"].is_null(), "{ev}");
}

#[tokio::test]
async fn tags_route_answers_and_422s_a_broken_diagram() {
    let (app, _st, _d) = app("tags");
    make(&app, "a", PASS).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/a/tags", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v,
        json!({"tags": [{"tag": "o", "kind": "analog", "writable": false, "min": null, "max": null, "refused": null},
            {"tag": "i", "kind": "analog", "writable": true, "min": 0.0, "max": 10.0, "refused": null}]})
    );
    make(&app, "b", LOOSE).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/b/tags", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v["issues"][0]["block"], "g");
    let (s, _) = call(&app, "GET", "/api/diagrams/nope/tags", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

const SENSOR: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: s, type: sensor, params: {min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: s.in}\n  - {from: s.out, to: o.in}\n";

#[tokio::test]
async fn the_feeder_route_shows_what_is_inside_without_a_run() {
    let (app, _, d) = app("feeder-inside");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feeder/ieee13.feeder.json");
    std::fs::copy(fixture, d.join("ieee13.feeder.json")).unwrap();
    let block = |file: &str| {
        format!("version: 2\ndt: 0.05\nblocks: [{{id: f, type: feeder, params: {{file: {file}, vmax: 1.02}}}}]\nwires: []\n")
    };
    make(&app, "fd", &block("ieee13.feeder.json")).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/fd/feeder", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["buses"].as_array().unwrap().len(), 16);
    assert_eq!(
        (v["vmin"].as_f64(), v["vmax"].as_f64()),
        (Some(0.95), Some(1.02))
    );
    // a file that is not there is named, and a diagram without a feeder says so
    make(&app, "gone", &block("gone.json")).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/gone/feeder", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(v["error"].as_str().unwrap().contains("gone.json"), "{v}");
    make(&app, "none", "version: 2\ndt: 0.1\nblocks: []\nwires: []\n").await;
    let (s, v) = call(&app, "GET", "/api/diagrams/none/feeder", None).await;
    assert_eq!(
        (s, v["error"].as_str()),
        (StatusCode::NOT_FOUND, Some("this model has no feeder"))
    );
    // a run-only model from the template, without its data: the command that gets it is in the answer
    let new = json!({"name": "ieee123"});
    let (s, _) = call(&app, "POST", "/api/templates/ieee123/new", Some(new)).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "GET", "/api/diagrams/ieee123/feeder", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        v["error"].as_str().unwrap().contains("make ieee123-export"),
        "{v}"
    );
}

#[tokio::test]
async fn blocks_api_lists_sensor_in_industrial() {
    let (app, _, _) = app("sensor-blocks");
    let (_, v) = call(&app, "GET", "/api/blocks", None).await;
    let s = v.as_array().unwrap().iter().find(|b| b["name"] == "sensor");
    assert_eq!(s.expect("sensor listed")["group"], "industrial");
    make(&app, "a", SENSOR).await;
    let (s, v) = call(&app, "POST", "/api/diagrams/a/validate", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn tags_api_lists_fault_writable_with_modes() {
    let (app, _, _) = app("sensor-tags");
    make(&app, "a", SENSOR).await;
    let (s, v) = call(&app, "GET", "/api/diagrams/a/tags", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let t = v["tags"].as_array().unwrap();
    let f = t.iter().find(|t| t["tag"] == "s.fault").expect("fault tag");
    assert_eq!(
        (f["writable"].clone(), f["min"].clone(), f["max"].clone()),
        (json!(true), json!(0.0), json!(5.0))
    );
    assert_eq!(
        f["modes"],
        json!([
            "ok",
            "stuck",
            "fail_high",
            "fail_low",
            "drift",
            "no_reading"
        ])
    );
    let o = t.iter().find(|t| t["tag"] == "o").unwrap();
    assert_eq!(o["writable"], false);
    // a run accepts a write of a mode index and refuses an out-of-range one
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let w = json!({"writes": [{"tag": "s.fault", "value": 2}, {"tag": "s.fault", "value": 6}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/writes", Some(w)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let r = v["refused"].as_array().unwrap();
    assert_eq!(r.len(), 1, "{v}");
    assert!(r[0]["reason"].as_str().unwrap().contains("above its max 5"));
    call(&app, "DELETE", "/api/diagrams/a/run", None).await;
}

#[tokio::test]
async fn run_routes_round_trip() {
    let (app, _, _) = app("live-routes");
    make(&app, "a", PASS).await;
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut stream = resp.into_body().into_data_stream();
    for (m, u) in [
        ("GET", "/api/diagrams/a/run"),
        ("GET", "/api/diagrams/a/run/history"),
        ("DELETE", "/api/diagrams/a/run"),
    ] {
        let (s, v) = call(&app, m, u, None).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    }
    let w = json!({"writes": []});
    let (s, _) = call(&app, "POST", "/api/diagrams/a/run/writes", Some(w)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for (path, b) in [("clock", json!({})), ("look", json!({"t": 0}))] {
        let u = format!("/api/diagrams/a/run/{path}");
        assert_eq!(
            call(&app, "POST", &u, Some(b)).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(call(&app, "GET", "/api/runs", None).await.1, json!([]));
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        Some(json!({"publish_ms": 50})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["tags"][1]["tag"], "i");
    assert_eq!(v["tags"][1]["max"], 10.0);
    // it steps once before the write below, so its first moment is from before the write, also on a busy machine
    loop {
        let f = next_frame(&mut stream).await;
        if f.contains("event: run\n") && !f.contains("\"t\":0.0,") {
            break;
        }
    }
    assert_eq!(call(&app, "GET", "/api/runs", None).await.1, json!(["a"]));
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    let w = json!({"writes": [{"tag": "i", "value": 6}, {"tag": "i", "value": -1}, {"tag": "zz", "value": 1}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/writes", Some(w)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let r = v["refused"].as_array().unwrap();
    assert_eq!(r.len(), 2, "{v}");
    assert_eq!(
        (r[0]["tag"].clone(), r[1]["tag"].clone()),
        (json!("i"), json!("zz"))
    );
    assert!(r[0]["reason"].as_str().unwrap().contains("below its min"));
    let (s, _) = call(
        &app,
        "POST",
        "/api/diagrams/a/run/writes",
        Some(json!({"nope": 1})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // the run stream: `event: run`, with the values
    let mut seen = None;
    for _ in 0..40 {
        let f = next_frame(&mut stream).await;
        if f.contains("event: run\n") {
            let data: Value =
                serde_json::from_str(f.lines().find_map(|l| l.strip_prefix("data: ")).unwrap())
                    .unwrap();
            if data["values"]["o"] == 6.0 {
                seen = Some(data);
                break;
            }
        }
    }
    let ev = seen.expect("a run event with the written value");
    assert_eq!(
        (ev["name"].clone(), ev["rev"].clone()),
        (json!("a"), json!(1))
    );
    assert!(ev["stopped"].is_null());
    let (s, v) = call(&app, "GET", "/api/diagrams/a/run", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["values"]["o"], 6.0);
    assert_eq!(v["ports"]["i.out"], 6.0);
    // what the write switched, and the run so far
    assert_eq!(v["ripple"]["tags"], json!(["i"]));
    assert_eq!(v["ripple"]["cause"], json!(["i"]));
    let (s, h) = call(&app, "GET", "/api/diagrams/a/run/history", None).await;
    assert_eq!(s, StatusCode::OK, "{h}");
    let o = (h["tags"].as_array().unwrap().iter()).position(|t| t == "o");
    let (t, rows) = (h["t"].as_array().unwrap(), h["rows"].as_array().unwrap());
    assert_eq!(t.len(), rows.len());
    assert_eq!(rows.last().unwrap()[o.unwrap()], 6.0);
    // its clock: faster, then the first moment again, and on from there
    assert_eq!(v["clock"]["speed"], 1.0);
    let b = json!({"speed": 5});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/clock", Some(b)).await;
    assert_eq!((s, &v["clock"]["speed"]), (StatusCode::OK, &json!(5.0)));
    for b in [json!({"speed": 0}), json!({"sped": 2})] {
        let (s, v) = call(&app, "POST", "/api/diagrams/a/run/clock", Some(b)).await;
        assert!(s.is_client_error(), "{v}");
    }
    let b = Some(json!({"t": 0}));
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/look", b.clone()).await;
    assert_eq!(
        (s, &v["t"], &v["values"]["o"]),
        (StatusCode::OK, &json!(0.0), &json!(0.0))
    );
    assert_eq!(v["clock"]["paused"], true);
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/back", b).await;
    assert_eq!((s, &v["values"]["o"]), (StatusCode::OK, &json!(0.0)));
    assert_eq!(v["clock"]["paused"], false);
    let (s, v) = call(&app, "DELETE", "/api/diagrams/a/run", None).await;
    assert_eq!((s, v), (StatusCode::OK, json!({})));
    let mut last = None;
    for _ in 0..40 {
        let f = next_frame(&mut stream).await;
        if f.contains("event: run\n") && f.contains("\"stopped\":\"stopped\"") {
            last = Some(f);
            break;
        }
    }
    assert!(last.is_some(), "the final event reaches the stream");
    for (m, u) in [
        ("GET", "/api/diagrams/a/run"),
        ("DELETE", "/api/diagrams/a/run"),
        ("POST", "/api/diagrams/a/run/writes"),
    ] {
        let body = (m == "POST").then(|| json!({"writes": []}));
        assert_eq!(
            call(&app, m, u, body).await.0,
            StatusCode::NOT_FOUND,
            "{m} {u}"
        );
    }
    assert_eq!(call(&app, "GET", "/api/runs", None).await.1, json!([]));
}

#[tokio::test]
async fn run_start_errors() {
    let (app, _, _) = app("live-errors");
    let (s, _) = call(&app, "POST", "/api/diagrams/nope/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "POST", "/api/diagrams/Bad_Name/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    make(&app, "loose", LOOSE).await;
    let (s, v) = call(&app, "POST", "/api/diagrams/loose/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["issues"][0]["block"], "g");
    assert!(v["error"].as_str().unwrap().len() > 3);
    for n in ["a", "b", "c", "d", "e"] {
        make(&app, n, PASS).await;
    }
    for n in ["a", "b", "c", "d"] {
        let (s, v) = call(
            &app,
            "POST",
            &format!("/api/diagrams/{n}/run"),
            Some(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let (s, v) = call(&app, "POST", "/api/diagrams/e/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(v["error"].as_str().unwrap().contains("stop one"));
    // a run is stopped by deleting its diagram
    let (s, _) = call(&app, "DELETE", "/api/diagrams/a", None).await;
    assert_eq!(s, StatusCode::OK);
    for n in ["b", "c", "d"] {
        call(&app, "DELETE", &format!("/api/diagrams/{n}/run"), None).await;
    }
}

const ARR: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: c, type: constant, params: {value: 1}, at: [500, 500]}\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: l.in}\n  - {from: l.out, to: o.in}\n";

#[tokio::test]
async fn arrange_op_moves_and_reports() {
    let (app, _, _) = app("arrange");
    make(&app, "a", ARR).await;
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [{"op": "arrange", "layout": "layered"}], "base_rev": 1})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v,
        json!({"rev": 2, "moved": [
            {"id": "c", "from": [500.0, 500.0], "to": [0.0, 0.0]},
            {"id": "l", "from": null, "to": [240.0, 0.0]},
            {"id": "o", "from": null, "to": [480.0, 0.0]},
        ]})
    );
    let (_, g) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(g["rev"], 2);
    let at: Vec<&Value> = g["diagram"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| &b["at"])
        .collect();
    assert_eq!(
        at,
        [
            &json!([0.0, 0.0]),
            &json!([240.0, 0.0]),
            &json!([480.0, 0.0])
        ]
    );
    // an edit without an arrange has no `moved`; arranging again moves nothing but still reports a list
    let (_, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": []})),
    )
    .await;
    assert_eq!(v, json!({"rev": 3}));
    let (_, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [{"op": "arrange", "layout": "layered", "direction": "tb"}]})),
    )
    .await;
    assert_eq!(v["rev"], 4);
    assert_eq!(v["moved"].as_array().unwrap().len(), 2); // `c` stays at the origin
}

#[tokio::test]
async fn arrange_errors_are_422() {
    let (app, _, _) = app("arrange-err");
    make(&app, "a", ARR).await;
    let try_op = |op: Value| {
        let app = app.clone();
        async move {
            call(
                &app,
                "POST",
                "/api/diagrams/a/ops",
                Some(json!({"ops": [op]})),
            )
            .await
        }
    };
    for (op, want) in [
        (
            json!({"op": "arrange", "layout": "layered", "ids": ["zz"]}),
            "unknown block `zz` in ids",
        ),
        (
            json!({"op": "arrange", "layout": "layered", "coords": {"c": [1, 2]}}),
            "coords only apply to the geographic layout",
        ),
        (
            json!({"op": "arrange", "layout": "spiral"}),
            "unknown layout `spiral`",
        ),
    ] {
        let (s, v) = try_op(op).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
        assert!(v["error"].as_str().unwrap().contains(want), "{v}");
    }
    // a bad field is still a malformed body
    let (s, _) = try_op(json!({"op": "arrange", "layout": "layered", "direction": "up"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // nothing was written
    let (_, g) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(g["rev"], 1);
}

#[tokio::test]
async fn arrange_with_stale_rev_is_409() {
    let (app, _, _) = app("arrange-stale");
    make(&app, "a", ARR).await;
    call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": []})),
    )
    .await;
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/ops",
        Some(json!({"ops": [{"op": "arrange", "layout": "layered"}], "base_rev": 1})),
    )
    .await;
    assert_eq!((s, v["current"].clone()), (StatusCode::CONFLICT, json!(2)));
}

#[tokio::test]
async fn templates_list_has_every_template() {
    let (app, _, _) = app("tpl-list");
    let (s, v) = call(&app, "GET", "/api/templates", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let names: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let want: Vec<_> = ferrofire::templates::all()
        .iter()
        .map(|t| t.manifest.name.clone())
        .collect();
    assert_eq!(names, want);
    let w = v
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "waterway")
        .unwrap();
    assert_eq!(
        (w["category"].as_str(), w["form"].as_str()),
        (Some("water"), Some("model"))
    );
    for k in ["title", "description", "source", "try_first"] {
        assert!(!w[k].is_null(), "{k}");
    }
    assert_eq!(w["needs_data"], false);
}

#[tokio::test]
async fn new_from_template_creates_a_diagram_for_ieee9() {
    let (app, _, d) = app("tpl-9");
    let (s, v) = call(
        &app,
        "POST",
        "/api/templates/ieee9/new",
        Some(json!({"name": "grid"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (v["rev"].as_u64(), v["kind"].as_str(), v["notice"].is_null()),
        (Some(1), Some("diagram"), true)
    );
    assert!(d.join("grid.yaml").exists());
    let (s, v) = call(&app, "GET", "/api/diagrams/grid", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["diagram"]["version"], 2);
    let (_, l) = call(&app, "GET", "/api/diagrams", None).await;
    assert_eq!(l[0]["kind"], "diagram");
    assert!(l[0]["blocks"].as_u64().unwrap() > 10);
}

#[tokio::test]
async fn new_from_template_creates_a_model_for_waterway_and_it_runs_and_has_tags() {
    let (app, _, d) = app("tpl-w");
    let (s, v) = call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        Some(json!({"name": "boat"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["kind"], "model");
    let (_, l) = call(&app, "GET", "/api/diagrams", None).await;
    assert_eq!(
        (l[0]["kind"].as_str(), l[0]["blocks"].as_u64()),
        (Some("model"), Some(0))
    );
    let (s, g) = call(&app, "GET", "/api/diagrams/boat", None).await;
    assert_eq!((s, g["kind"].as_str()), (StatusCode::OK, Some("model")));
    assert!(g["dt"].as_f64().unwrap() > 0.0, "{g}");
    assert!(g["text"]
        .as_str()
        .unwrap()
        .starts_with("# template: waterway\n"));
    let (s, t) = call(&app, "GET", "/api/diagrams/boat/tags", None).await;
    assert_eq!(s, StatusCode::OK, "{t}");
    assert!(
        t["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["tag"] == "lowergate.open"),
        "{t}"
    );
    let (s, sim) = call(
        &app,
        "POST",
        "/api/diagrams/boat/simulate",
        Some(json!({"seconds": 5, "tags": ["boat.location"]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{sim}");
    assert!(sim["series"]["boat.location"].as_array().unwrap().len() > 2);
    let (s, r) = call(&app, "POST", "/api/diagrams/boat/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert!(r["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["tag"] == "boat.location"));
    let (s, _) = call(&app, "DELETE", "/api/diagrams/boat/run", None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, "DELETE", "/api/diagrams/boat", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!d.join("boat.yaml").exists());
}

#[tokio::test]
async fn new_from_template_rejects_bad_name_and_taken_name_without_writing() {
    let (app, _, d) = app("tpl-bad");
    make(&app, "taken", LAG).await;
    let before = listing(&d);
    for n in ["../x", "A b", "", &"a".repeat(65)] {
        let (s, v) = call(
            &app,
            "POST",
            "/api/templates/waterway/new",
            Some(json!({"name": n})),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{n}: {v}");
    }
    let (s, _) = call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        Some(json!({"name": "taken"})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _) = call(
        &app,
        "POST",
        "/api/templates/nope/new",
        Some(json!({"name": "x"})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        Some(json!({"name": "ok"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(
        &app,
        "POST",
        "/api/templates/ieee9/new",
        Some(json!({"name": "ok"})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let mut after = listing(&d);
    after.retain(|f| f != "ok.yaml");
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_run_only_model_bundles_and_explains() {
    let (app, _, d) = app("model-bundle");
    call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        Some(json!({"name": "boat"})),
    )
    .await;
    // a bundle needs a Linux (ELF) base, which a Mac's own executable is not
    if cfg!(target_os = "linux") {
        let arch = host_arch();
        let (s, v) = call(
            &app,
            "POST",
            "/api/diagrams/boat/bundle",
            Some(json!({"arch": arch})),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let out = d.join("bundles").join(format!("boat-{arch}"));
        let b = ferrofire::bundle::embedded(&out).unwrap().unwrap();
        assert_eq!(b.files[0].0, "boat.yaml");
        assert_eq!(b.files[0].1, std::fs::read(d.join("boat.yaml")).unwrap());
    } else {
        eprintln!("SKIPPED the bundle part: a bundle needs a Linux (ELF) base");
    }
    let (s, v) = call(
        &app,
        "GET",
        "/api/diagrams/boat/explain?tag=boat.location",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["text"].as_str().unwrap().contains("boat.location"), "{v}");
}

#[tokio::test]
async fn ops_on_a_model_is_409() {
    let (app, _, _) = app("tpl-409");
    call(
        &app,
        "POST",
        "/api/templates/waterway/new",
        Some(json!({"name": "boat"})),
    )
    .await;
    for (m, p, b) in [
        ("POST", "ops", Some(json!({"ops": []}))),
        ("POST", "validate", None),
        ("PUT", "", Some(json!({"diagram": dj(LAG)}))),
    ] {
        let uri = format!("/api/diagrams/boat/{p}");
        let uri = uri.trim_end_matches('/');
        let (s, v) = call(&app, m, uri, b).await;
        assert_eq!(s, StatusCode::CONFLICT, "{m} {p}: {v}");
        assert!(
            v["error"].as_str().unwrap().starts_with("run-only model"),
            "{v}"
        );
    }
}

// ---- lessons ----------------------------------------------------------------------------------------------------

const L: &str = "/api/lessons/tank-to-quadruple";

#[tokio::test]
async fn a_run_only_lesson_starts_as_a_model_and_checks_green_over_http() {
    let (a, _, _) = app("lessonrunonly");
    let u = "/api/lessons/pump-station-trip";
    let (c, v) = call(&a, "GET", u, None).await;
    assert_eq!((c, &v["kind"]), (StatusCode::OK, &json!("run_only")));
    let (c, s) = call(&a, "POST", &format!("{u}/start"), Some(json!({}))).await;
    assert_eq!(
        (c, &s),
        (
            StatusCode::OK,
            &json!({"diagram": "lesson-pump-station-trip", "rev": 1})
        )
    );
    let (c, r) = call(&a, "POST", &format!("{u}/steps/0/check"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK, "{r}");
    let results = r["results"].as_array().unwrap();
    assert!(
        !results.is_empty() && results.iter().all(|x| x["ok"] == true),
        "{r}"
    );
}

/// The rows of step `n` of kundur-tie-line that are red.
async fn red_rows(a: &Router, n: usize) -> Vec<String> {
    let u = format!("/api/lessons/kundur-tie-line/steps/{n}/check");
    let (c, r) = call(a, "POST", &u, Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK, "{r}");
    let rows = r["results"].as_array().unwrap().iter();
    rows.filter(|x| x["ok"] == false)
        .map(|x| x["text"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_lesson_step_stays_red_until_the_learner_made_its_writes() {
    let (a, _, _) = app("lessonwrites");
    let (start, d) = (
        "/api/lessons/kundur-tie-line/start",
        "/api/diagrams/lesson-kundur-tie-line",
    );
    let (c, v) = call(&a, "POST", start, Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    let (open, close) = (
        "You wrote branch-1_7-8.active = false",
        "You wrote branch-1_7-8.active = true",
    );
    // a step that asks for no write is green at once, one that does is not
    assert!(red_rows(&a, 1).await.is_empty());
    assert_eq!(red_rows(&a, 2).await, [open]);
    // Simulate: a write after the end of the run was never made
    let sim = |t: f64| json!({"seconds": 2, "writes": [{"t": t, "tag": "branch-1_7-8.active", "value": false}]});
    let u = format!("{d}/simulate");
    assert_eq!(call(&a, "POST", &u, Some(sim(3.0))).await.0, StatusCode::OK);
    assert_eq!(red_rows(&a, 2).await, [open]);
    assert_eq!(call(&a, "POST", &u, Some(sim(2.0))).await.0, StatusCode::OK);
    assert!(red_rows(&a, 2).await.is_empty());
    // a live run: a refused write does not count
    assert_eq!(red_rows(&a, 3).await, [close]);
    let (c, v) = call(&a, "POST", &format!("{d}/run"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK, "{v}");
    for (value, red) in [(json!("x"), 1), (json!(true), 0)] {
        let w = json!({"writes": [{"tag": "branch-1_7-8.active", "value": value}]});
        let (c, v) = call(&a, "POST", &format!("{d}/run/writes"), Some(w)).await;
        assert_eq!(
            (c, v["refused"].as_array().unwrap().len()),
            (StatusCode::OK, red)
        );
        assert_eq!(red_rows(&a, 3).await.len(), red);
    }
    // a new start forgets them
    assert_eq!(call(&a, "DELETE", d, None).await.0, StatusCode::OK);
    assert_eq!(
        call(&a, "POST", start, Some(json!({}))).await.0,
        StatusCode::OK
    );
    assert_eq!(red_rows(&a, 2).await, [open]);
}

#[tokio::test]
async fn lesson_routes_round_trip_start_check_show_check_green() {
    let (a, st, _) = app("lessons");
    let (c, l) = call(&a, "GET", "/api/lessons", None).await;
    assert_eq!(c, StatusCode::OK);
    let names: Vec<_> = l
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].clone())
        .collect();
    assert!(names.contains(&json!("tank-to-quadruple")), "{names:?}");
    let (c, v) = call(&a, "GET", L, None).await;
    assert_eq!(c, StatusCode::OK);
    assert!(!v.to_string().contains("add_block"), "{v}");

    // not started yet: checking has no diagram to read
    let (c, _) = call(&a, "POST", &format!("{L}/steps/0/check"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::NOT_FOUND);

    let (c, s) = call(&a, "POST", &format!("{L}/start"), Some(json!({}))).await;
    assert_eq!(
        (c, &s),
        (
            StatusCode::OK,
            &json!({"diagram": "lesson-tank-to-quadruple", "rev": 1})
        )
    );
    let (c, _) = call(&a, "POST", &format!("{L}/start"), Some(json!({}))).await;
    assert_eq!(
        c,
        StatusCode::CONFLICT,
        "a second start must not overwrite the learner's work"
    );

    let (c, r) = call(&a, "POST", &format!("{L}/steps/0/check"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    assert!(
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["ok"] == false),
        "{r}"
    );

    let (c, sh) = call(&a, "POST", &format!("{L}/steps/0/show"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    let ops = sh["ops"].clone();
    assert!(ops.as_array().unwrap().len() > 1);
    let (c, e) = call(
        &a,
        "POST",
        "/api/diagrams/lesson-tank-to-quadruple/ops",
        Some(json!({"ops": ops, "base_rev": 1})),
    )
    .await;
    assert_eq!(c, StatusCode::OK, "{e}");
    let (c, r) = call(&a, "POST", &format!("{L}/steps/0/check"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    assert!(
        r["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["ok"] == true),
        "{r}"
    );

    let (c, h) = call(&a, "GET", &format!("{L}/steps/0/hints/2"), None).await;
    assert_eq!(c, StatusCode::OK);
    assert!(h["hint"].as_str().unwrap().contains("expression"), "{h}");

    let (c, rs) = call(&a, "POST", &format!("{L}/steps/2/reset"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    assert!(rs["diagram"]["blocks"].as_array().unwrap().len() > 1);
    // reset only computes: the learner's own diagram is untouched
    assert_eq!(
        st.ws
            .lock()
            .unwrap()
            .get("lesson-tank-to-quadruple")
            .unwrap()
            .1,
        2
    );

    let (c, sc) = call(&a, "POST", &format!("{L}/score"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK, "{sc}");
    assert!(sc["yours"].is_number() && sc["reference"].is_number());
}

#[tokio::test]
async fn malformed_paths_and_bodies_answer_with_a_json_error_sentence() {
    let (a, _, _) = app("rawerr");
    let (c, v) = call(&a, "GET", "/api/lessons/x/steps/x/hints/1", None).await;
    assert_eq!(c, StatusCode::BAD_REQUEST);
    let e = v["error"].as_str().unwrap();
    assert!(e.starts_with("the request is not valid: "), "{e}");
    let (c, v) = call(&a, "POST", &format!("{L}/score"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::NOT_FOUND, "{v}");
    let (c, v) = call(
        &a,
        "POST",
        "/api/lessons/pump-station-trip/score",
        Some(json!({})),
    )
    .await;
    assert_eq!(c, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v["error"], "lesson `pump-station-trip` has no score");
    let (c, v) = call(
        &a,
        "POST",
        "/api/lessons/pump-station-trip/steps/0/reset",
        None,
    )
    .await;
    assert_eq!(c, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        v["error"],
        "lesson `pump-station-trip` has no canvas, so there is nothing to reset"
    );
}

#[tokio::test]
async fn hint_level_4_and_step_out_of_range_are_404() {
    let (a, _, _) = app("lessons404");
    for u in [
        format!("{L}/steps/0/hints/4"),
        format!("{L}/steps/0/hints/0"),
        format!("{L}/steps/99/hints/1"),
        "/api/lessons/nope".to_string(),
    ] {
        let (c, v) = call(&a, "GET", &u, None).await;
        assert_eq!(c, StatusCode::NOT_FOUND, "{u} {v}");
        assert!(v["error"].is_string());
    }
    let (c, _) = call(&a, "POST", &format!("{L}/start"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    for u in ["steps/99/show", "steps/99/reset", "steps/99/check"] {
        let (c, _) = call(&a, "POST", &format!("{L}/{u}"), Some(json!({}))).await;
        assert_eq!(c, StatusCode::NOT_FOUND, "{u}");
    }
    for u in ["/api/lessons/nope/start", "/api/lessons/nope/score"] {
        let (c, _) = call(&a, "POST", u, Some(json!({}))).await;
        assert_eq!(c, StatusCode::NOT_FOUND, "{u}");
    }
}

#[tokio::test]
async fn a_lesson_score_on_a_broken_learner_diagram_is_422_not_a_crash() {
    let (a, _, _) = app("lessonscore");
    let (c, _) = call(&a, "POST", &format!("{L}/start"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::OK);
    let (c, v) = call(&a, "POST", &format!("{L}/score"), Some(json!({}))).await;
    assert_eq!(c, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].is_string());
}

#[tokio::test]
async fn tc6_export_endpoint_round_trips() {
    let (app, _, _) = app("tc6http");
    make(&app, "a", LAG).await;
    let op = json!({"ops": [{"op": "set_program", "name": "p", "program": {
        "vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL"},
                 {"name": "q", "address": "%QX0.0", "type": "BOOL"}],
        "rungs": [[{"contact": "a"}, {"coil": "q"}]]}}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["diagram"]["programs"]["p"]["rungs"][0][1]["coil"], "q");
    let (s, h, b) = raw(&app, "GET", "/api/diagrams/a/programs/p/tc6", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "application/xml");
    let xml = String::from_utf8(b).unwrap();
    // import the export into another diagram: the same program comes back
    make(&app, "b", LAG).await;
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/b/ops",
        Some(json!({"ops": [{"op": "import_tc6", "xml": xml}]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, a) = call(&app, "GET", "/api/diagrams/a", None).await;
    let (_, b) = call(&app, "GET", "/api/diagrams/b", None).await;
    assert_eq!(a["diagram"]["programs"], b["diagram"]["programs"]);
    let (s, v) = call(&app, "GET", "/api/diagrams/a/programs/zz/tc6", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    let (s, _) = call(&app, "GET", "/api/diagrams/nope/programs/p/tc6", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn tc6_export_refuses_an_st_program() {
    let (app, _, _) = app("tc6st");
    make(&app, "a", LAG).await;
    let st = "PROGRAM p\nVAR n : INT; END_VAR\nn := n + 1;\nEND_PROGRAM\n";
    let op = json!({"ops": [{"op": "set_program", "name": "p", "program": {"st": st}}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&app, "GET", "/api/diagrams/a/programs/p/tc6", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["error"], "an ST program has no TC6 form", "{v}");
    let (_, v) = call(&app, "GET", "/api/diagrams/a/programs/p", None).await;
    assert_eq!(v["p"]["st"], st, "{v}");
}

/// The body of the program route is a `<ladder><file>`: the field device's own reader gives back the program studio holds.
#[tokio::test]
async fn program_json_export_is_a_ladder_file_the_field_device_reads() {
    let (app, _, _) = app("programhttp");
    make(&app, "a", LAG).await;
    let prog = json!({
        "vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL", "desc": "start \"A\": {on}\n\u{7f}\u{85}\u{92}\u{2028}\u{fffe}é"},
                 {"name": "q", "address": "%QX0.0", "type": "BOOL"},
                 {"name": "w", "address": "%QW0", "type": "INT"},
                 {"name": "n", "type": "INT", "init": -3}],
        "rungs": [[{"contact": "a"}, {"timer": "TON", "instance": "t", "preset_ms": 1500}, {"coil": "q"}],
                  [{"compare": "gt", "a": "n", "b": 1}, {"math": "ADD", "a": "n", "b": 1, "to": "w"}],
                  [{"contact": "a"}, {"counter": "CTU", "instance": "c", "preset": 3}]]});
    // the names the loader could mistake for another file form
    for name in ["p", "programs", "vars", "rungs"] {
        let op = json!({"ops": [{"op": "set_program", "name": name, "program": prog}]});
        let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let url = format!("/api/diagrams/a/programs/{name}");
        let (s, h, b) = raw(&app, "GET", &url, None, &[]).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(h["content-type"], "application/json");
        let (_, v) = call(&app, "GET", "/api/diagrams/a", None).await;
        let held: Program = serde_json::from_value(v["diagram"]["programs"][name].clone()).unwrap();
        let read = parse_file(&String::from_utf8(b).unwrap()).unwrap();
        assert_eq!(read, [(Some(name.to_string()), held)]);
    }
    let (s, v) = call(&app, "GET", "/api/diagrams/a/programs/zz", None).await;
    assert_eq!(
        (s, v["error"].as_str()),
        (StatusCode::NOT_FOUND, Some("no program `zz`"))
    );
    let (s, _) = call(&app, "GET", "/api/diagrams/nope/programs/p", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

/// A program with every element kind, with the keys in the order a client might send them.
fn all_nodes() -> serde_json::Value {
    json!({"vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL"},
                    {"name": "q", "address": "%QX0.0", "type": "BOOL"},
                    {"name": "n", "type": "INT"}],
           "rungs": [[{"contact": "a"}, {"timer": "TON", "instance": "t", "preset_ms": 1}, {"coil": "q"}],
                     [{"compare": "gt", "a": "n", "b": 1}, {"math": "ADD", "a": "n", "b": 1, "to": "n"}],
                     [{"counter": "CTU", "instance": "c", "preset": 3}]]})
}

#[tokio::test]
async fn set_program_takes_timer_compare_math_and_the_served_program_goes_back() {
    let (app, _, _) = app("allnodes");
    make(&app, "a", LAG).await;
    let op = json!({"ops": [{"op": "set_program", "name": "p", "program": all_nodes()}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // what GET serves (keys sorted) is accepted as it stands
    let (_, v) = call(&app, "GET", "/api/diagrams/a", None).await;
    let served = v["diagram"]["programs"]["p"].clone();
    assert_eq!(served["rungs"][0][1]["timer"], "TON");
    let op = json!({"ops": [{"op": "set_program", "name": "q", "program": served}]});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(op)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn scenarios_take_a_mode_name_and_list_the_modes_when_they_refuse() {
    const MODES: &str = "ok, stuck, fail_high, fail_low, drift";
    let (app, _, _) = app("scenario-modes");
    make(&app, "a", SENSOR).await;
    let url = "/api/diagrams/a/analyze/scenarios";
    let edit = |v: Value| json!([{"kind": "write", "tag": "s.fault", "value": v}]);
    let saved = |v: Value| json!({"scenarios": [{"edits": edit(v)}]});
    let (s, v) = call(&app, "PUT", url, Some(saved(json!("stuck")))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = call(&app, "GET", url, None).await;
    assert_eq!((s, v), (StatusCode::OK, saved(json!("stuck"))));
    for bad in [json!("jam"), json!(null)] {
        let (s, v) = call(&app, "PUT", url, Some(saved(bad))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
        assert!(v["error"].as_str().unwrap().contains(MODES), "{v}");
    }
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let run = |v: Value| json!({"edits": edit(v), "seconds": 0.5, "tags": ["o"]});
    let (s, v) = call(&app, "POST", url, Some(run(json!("fail_high")))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["scenario"]["refused"], json!([]), "{v}");
    let o = v["scenario"]["series"]["o"].as_array().unwrap();
    assert_eq!(o.last(), Some(&json!(10.0)), "{v}");
    let (s, v) = call(&app, "POST", url, Some(run(json!("jam")))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains(MODES), "{v}");
    let fixes = json!({"edits": edit(json!("jam"))});
    let (s, v) = call(&app, "POST", "/api/diagrams/a/analyze/fixes", Some(fixes)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains(MODES), "{v}");
    call(&app, "DELETE", "/api/diagrams/a/run", None).await;
}

#[tokio::test]
async fn a_saved_mode_name_does_not_make_the_list_unloadable_when_its_block_goes() {
    let (app, _, _) = app("scenario-modes-gone");
    // `x` hangs off the input, so the diagram still loads without it
    let y = SENSOR.replace(
        "wires:\n",
        "  - {id: x, type: sensor, params: {min: 0, max: 10}}\nwires:\n  - {from: i.out, to: x.in}\n",
    );
    make(&app, "a", &y).await;
    let url = "/api/diagrams/a/analyze/scenarios";
    let edit = |tag: &str, v: Value| json!({"edits": [{"kind": "write", "tag": tag, "value": v}]});
    let list = json!({"scenarios": [edit("x.fault", json!("stuck")), edit("i", json!(1.0))]});
    let (s, v) = call(&app, "PUT", url, Some(list.clone())).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // first the tag goes (`x`), then the diagram stops loading (`s`, which feeds the output)
    for (id, loads) in [("x", true), ("s", false)] {
        let ops = json!({"ops": [{"op": "remove_block", "id": id}]});
        let (s, v) = call(&app, "POST", "/api/diagrams/a/ops", Some(ops)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let (s, v) = call(&app, "GET", url, None).await;
        assert_eq!((s, &v), (StatusCode::OK, &list), "{id}");
        let (s, v) = call(&app, "PUT", url, Some(list.clone())).await;
        assert_eq!(s, StatusCode::OK, "{id}: {v}");
        // a tag the diagram still has, without modes, takes no name
        let bad = json!({"scenarios": [edit("i", json!("on"))]});
        let (s, v) = call(&app, "PUT", url, Some(bad)).await;
        let want = [StatusCode::OK, StatusCode::BAD_REQUEST][usize::from(loads)];
        assert_eq!(s, want, "{id}: {v}");
    }
}
