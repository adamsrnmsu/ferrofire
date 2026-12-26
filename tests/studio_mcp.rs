use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use ferrofire::bundle;
use ferrofire::studio::actions::Bases;
use ferrofire::studio::http::{router_with, AppState, Config};
use ferrofire::studio::mcp::{route, StudioMcp};
use ferrofire::studio::workspace::Workspace;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use rmcp::ServiceExt;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_stream::StreamExt;
use tower::ServiceExt as _;

const TOOLS: [&str; 34] = [
    "range_events",
    "range_get",
    "range_test",
    "range_sync",
    "suggest",
    "list_templates",
    "create_from_template",
    "list_block_types",
    "list_diagrams",
    "list_tags",
    "get_diagram",
    "create_diagram",
    "edit_diagram",
    "arrange_diagram",
    "replace_diagram",
    "delete_diagram",
    "device_configs",
    "validate",
    "simulate",
    "explain",
    "import_case",
    "bundle",
    "run_start",
    "run_write",
    "run_stop",
    "run_status",
    "lessons_list",
    "lesson_get",
    "lesson_start",
    "lesson_hint",
    "lesson_check",
    "lesson_show",
    "lesson_reset",
    "lesson_score",
];

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-mcp-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn host_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "aarch64"
    }
}

fn state(d: &std::path::Path, token: Option<&str>) -> AppState {
    AppState {
        ws: Arc::new(Mutex::new(Workspace::open(d).unwrap())),
        runs: Arc::new(ferrofire::studio::run::Runs::new(
            tokio::sync::broadcast::channel(256).0,
        )),
        cfg: Arc::new(Config {
            dir: d.to_path_buf(),
            token: token.map(String::from),
            hosts: vec![],
            bases: Bases::default().with_host(),
        }),
        range: Default::default(),
        #[cfg(feature = "elastic")]
        tutor: Arc::new(ferrofire::studio::tutor::Tutor::new(true, None, None)),
    }
}

async fn client(st: AppState) -> RunningService<RoleClient, ()> {
    let (a, b) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        StudioMcp::new(st)
            .serve(a)
            .await
            .unwrap()
            .waiting()
            .await
            .ok();
    });
    ().serve(b).await.unwrap()
}

/// (is_error, the first text content)
async fn tool(
    c: &RunningService<RoleClient, ()>,
    name: &'static str,
    args: Value,
) -> (bool, String) {
    let params = CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone());
    let r = serde_json::to_value(c.call_tool(params).await.unwrap()).unwrap();
    let text = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    (r["isError"] == json!(true), text)
}

async fn ok(c: &RunningService<RoleClient, ()>, name: &'static str, args: Value) -> Value {
    let (err, text) = tool(c, name, args).await;
    assert!(!err, "{name}: {text}");
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn tools_listed() {
    let c = client(state(&dir("list"), None)).await;
    let tools = c.list_all_tools().await.unwrap();
    let v: Vec<Value> = tools
        .iter()
        .map(|t| serde_json::to_value(t).unwrap())
        .collect();
    let mut names: Vec<&str> = v.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    let mut want = TOOLS.to_vec();
    want.sort_unstable();
    assert_eq!(names, want);
    for t in &v {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
    }
    let edit = v.iter().find(|t| t["name"] == "edit_diagram").unwrap();
    let props = &edit["inputSchema"]["properties"];
    assert!(props["name"].is_object() && props["ops"].is_object() && props["base_rev"].is_object());
    let info = serde_json::to_value(c.peer_info().unwrap()).unwrap();
    assert!(info.to_string().contains("list_block_types"), "{info}");
}

#[tokio::test]
async fn agent_builds_validates_simulates_bundles() {
    let d = dir("agent");
    let c = client(state(&d, None)).await;
    let types = ok(&c, "list_block_types", json!({})).await;
    assert!(types.to_string().contains("lag"));
    assert_eq!(
        ok(&c, "create_diagram", json!({"name": "m"})).await,
        json!({"rev": 1})
    );
    let ops = json!([
        {"op": "add_block", "id": "c", "type": "constant", "params": {"value": 1}},
        {"op": "add_block", "id": "l", "type": "lag", "params": {"k": 1, "t": 1}},
        {"op": "add_block", "id": "o", "type": "output", "params": {"tag": "o"}},
        {"op": "connect", "from": "c.out", "to": "l.in"},
        {"op": "connect", "from": "l.out", "to": "o.in"},
    ]);
    let r = ok(
        &c,
        "edit_diagram",
        json!({"name": "m", "ops": ops, "base_rev": 1}),
    )
    .await;
    assert_eq!(r, json!({"rev": 2}));
    assert_eq!(
        ok(&c, "validate", json!({"name": "m"})).await,
        json!({"issues": []})
    );
    let t = ok(&c, "simulate", json!({"name": "m", "seconds": 2})).await;
    assert_eq!(t["t"].as_array().unwrap().len(), 41);
    let o = t["series"]["o"].as_array().unwrap();
    let last = o.last().unwrap().as_f64().unwrap();
    assert!((last - (1.0 - (-2f64).exp())).abs() < 1e-3, "{last}");
    let listed = ok(&c, "list_diagrams", json!({})).await;
    assert_eq!(listed[0]["name"], "m");
    let got = ok(&c, "get_diagram", json!({"name": "m"})).await;
    assert_eq!(got["rev"], 2);
    assert_eq!(got["diagram"]["blocks"].as_array().unwrap().len(), 3);
    // a bundle needs a Linux (ELF) base, which a Mac's own executable is not
    if cfg!(target_os = "linux") {
        let b = ok(&c, "bundle", json!({"name": "m", "arch": host_arch()})).await;
        assert_eq!(b["path"], format!("bundles/m-{}", host_arch()));
        let path = d.join("bundles").join(format!("m-{}", host_arch()));
        assert_eq!(b["url"], format!("/api/bundles/m-{}", host_arch()));
        assert!(bundle::embedded(&path).unwrap().is_some());
    } else {
        eprintln!("SKIPPED the bundle part: a bundle needs a Linux (ELF) base");
    }
    std::fs::create_dir_all(d.join("scenarios")).unwrap();
    std::fs::write(d.join("scenarios/m.yaml"), "scenarios: []").unwrap();
    assert_eq!(
        ok(&c, "delete_diagram", json!({"name": "m"})).await,
        json!({})
    );
    assert!(!d.join("m.yaml").exists());
    assert!(!d.join("scenarios/m.yaml").exists());
}

#[tokio::test]
async fn other_tools_work() {
    let c = client(state(&dir("other"), None)).await;
    let d = json!({"version": 2, "dt": 0.1, "blocks": [], "wires": []});
    ok(&c, "create_diagram", json!({"name": "a", "diagram": d})).await;
    let r = ok(
        &c,
        "replace_diagram",
        json!({"name": "a", "diagram": d, "base_rev": 1}),
    )
    .await;
    assert_eq!(r, json!({"rev": 2}));
    let (err, msg) = tool(
        &c,
        "replace_diagram",
        json!({"name": "a", "diagram": d, "base_rev": 1}),
    )
    .await;
    assert!(err && msg.contains("2"), "{msg}");
    let case = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (err, msg) = tool(
        &c,
        "import_case",
        json!({"name": "../x", "format": "py", "text": case}),
    )
    .await;
    assert!(err && msg.contains("../x"), "{msg}");
    let (err, _) = tool(
        &c,
        "import_case",
        json!({"name": "i", "format": "py", "text": "nonsense"}),
    )
    .await;
    assert!(err);
    let bad = json!({"name": "i", "format": "xml", "text": case});
    let (err, msg) = tool(&c, "import_case", bad).await;
    assert!(err && msg.contains("xml"), "{msg}");
    let good = json!({"name": "i", "format": "py", "text": case});
    let r = ok(&c, "import_case", good).await;
    assert_eq!(r["rev"], 1);
    assert!(r["warnings"].is_array());
    let v = ok(&c, "validate", json!({"name": "i"})).await;
    assert!(v["issues"].as_array().unwrap().is_empty());
    let (err, msg) = tool(&c, "bundle", json!({"name": "a", "arch": "mips"})).await;
    assert!(err && msg.contains("x86_64"), "{msg}");
    let (err, msg) = tool(&c, "simulate", json!({"name": "a", "seconds": 1e9})).await;
    assert!(err && msg.contains("steps"), "{msg}");
    let (err, msg) = tool(&c, "explain", json!({"name": "a", "tag": "nope"})).await;
    assert!(err, "{msg}");
    let (err, msg) = tool(
        &c,
        "edit_diagram",
        json!({"name": "a", "ops": [{"op": "fly"}]}),
    )
    .await;
    assert!(err && msg.contains("fly"), "{msg}");
    let (err, msg) = tool(
        &c,
        "create_diagram",
        json!({"name": "z", "diagram": {"version": 1}}),
    )
    .await;
    assert!(err, "{msg}");
}

#[tokio::test]
async fn simulate_applies_timed_writes_and_tag_filter() {
    let c = client(state(&dir("writes"), None)).await;
    ok(&c, "create_diagram", json!({"name": "p"})).await;
    let ops = json!([
        {"op": "add_block", "id": "i", "type": "input", "params": {"tag": "i", "min": 0, "max": 10}},
        {"op": "add_block", "id": "o", "type": "output", "params": {"tag": "o"}},
        {"op": "connect", "from": "i.out", "to": "o.in"},
    ]);
    ok(&c, "edit_diagram", json!({"name": "p", "ops": ops})).await;
    let args = json!({"name": "p", "seconds": 2, "tags": ["o"],
        "writes": [{"t": 1.0, "tag": "i", "value": 5}, {"t": 1.5, "tag": "i", "value": 99}]});
    let t = ok(&c, "simulate", args).await;
    assert_eq!(t["series"].as_object().unwrap().len(), 1);
    let o = t["series"]["o"].as_array().unwrap();
    assert_eq!(o[0], 0.0);
    assert_eq!(o[20], 5.0);
    assert_eq!(t["refused"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn tool_errors_are_tool_errors() {
    let c = client(state(&dir("errs"), None)).await;
    let (err, msg) = tool(&c, "edit_diagram", json!({"name": "ghost", "ops": []})).await;
    assert!(err, "is_error must be set");
    assert!(msg.contains("ghost"), "{msg}");
    // a diagram that does not load: simulate reports the issues as a tool error
    ok(&c, "create_diagram", json!({"name": "g"})).await;
    let ops = json!([{"op": "add_block", "id": "g", "type": "gain", "params": {"gain": 2}}]);
    ok(&c, "edit_diagram", json!({"name": "g", "ops": ops})).await;
    let (err, msg) = tool(&c, "simulate", json!({"name": "g", "seconds": 1})).await;
    assert!(
        err && msg.contains("issues") && msg.contains("not connected"),
        "{msg}"
    );
    let v = ok(&c, "validate", json!({"name": "g"})).await;
    assert_eq!(v["issues"][0]["block"], "g");
}

async fn mcp_post(app: &Router, body: Value, hdrs: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut r = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if !hdrs.iter().any(|(k, _)| *k == "host") {
        r = r.header("host", "localhost");
    }
    for (k, v) in hdrs {
        r = r.header(*k, *v);
    }
    let resp = app
        .clone()
        .oneshot(r.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let (p, b) = resp.into_parts();
    let text = String::from_utf8(to_bytes(b, usize::MAX).await.unwrap().to_vec()).unwrap();
    // JSON body, or the first SSE `data:` line
    let json_text = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .unwrap_or(&text)
        .trim();
    (
        p.status,
        serde_json::from_str(json_text).unwrap_or(Value::Null),
    )
}

fn init() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-03-26", "capabilities": {},
        "clientInfo": {"name": "t", "version": "1"}}})
}

fn app(st: AppState) -> Router {
    router_with(st.clone(), route(st))
}

#[tokio::test]
async fn http_mcp_respects_token() {
    let a = app(state(&dir("tok"), Some("sekrit")));
    let (s, _) = mcp_post(&a, init(), &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = mcp_post(&a, init(), &[("authorization", "Bearer wrong")]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, v) = mcp_post(&a, init(), &[("authorization", "Bearer sekrit")]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["jsonrpc"], "2.0");
    assert!(v["result"]["capabilities"]["tools"].is_object(), "{v}");
    // the router's Host and Origin checks cover /mcp too
    let (s, _) = mcp_post(
        &a,
        init(),
        &[("authorization", "Bearer sekrit"), ("host", "evil.example")],
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = mcp_post(
        &a,
        init(),
        &[
            ("authorization", "Bearer sekrit"),
            ("origin", "http://evil.example"),
        ],
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn http_mcp_edit_reaches_event_stream() {
    let st = state(&dir("sse"), None);
    let a = app(st.clone());
    st.ws.lock().unwrap().create("a", None).unwrap();
    let resp = a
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
    let mut events = resp.into_body().into_data_stream();
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "edit_diagram",
        "arguments": {"name": "a", "ops": [{"op": "add_block", "id": "x", "type": "constant", "params": {"value": 2}}]}}});
    let (s, v) = mcp_post(&a, call, &[]).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(!v["result"]["isError"].as_bool().unwrap_or(false), "{v}");
    let frame = tokio::time::timeout(Duration::from_secs(1), events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = String::from_utf8(frame.to_vec()).unwrap();
    assert!(frame.contains("event: change\n"), "{frame}");
    assert!(frame.contains("\"rev\":2"), "{frame}");
}

#[test]
fn stdio_stdout_is_only_jsonrpc() {
    let d = dir("stdio");
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["studio", "--mcp-stdio", "--dir"])
        .arg(&d)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let reqs = [
        init(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ];
    for r in reqs {
        writeln!(stdin, "{r}").unwrap();
    }
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut seen = vec![];
    while seen.len() < 2 {
        let mut line = String::new();
        assert!(
            out.read_line(&mut line).unwrap() > 0,
            "stdout closed after {seen:?}"
        );
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line:?}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        seen.push(v);
    }
    assert_eq!(seen[0]["id"], 1);
    let tools = seen[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), TOOLS.len());
    drop(stdin);
    // closing stdin ends the server
    assert!(child.wait().unwrap().success());
    assert!(out
        .lines()
        .all(|l| serde_json::from_str::<Value>(&l.unwrap()).is_ok()));
}

#[tokio::test]
async fn list_tags_tool_matches_http() {
    let d = dir("tags");
    let st = state(&d, None);
    let y = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";
    st.ws
        .lock()
        .unwrap()
        .create("a", Some(ferrofire::model::diagram::parse(y).unwrap()))
        .unwrap();
    let a = app(st.clone());
    let c = client(st).await;
    let v = ok(&c, "list_tags", json!({"name": "a"})).await;
    let req = Request::builder()
        .uri("/api/diagrams/a/tags")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let r = a.oneshot(req).await.unwrap();
    let b = to_bytes(r.into_body(), usize::MAX).await.unwrap();
    assert_eq!(v, serde_json::from_slice::<Value>(&b).unwrap());
    assert_eq!(v["tags"][0]["tag"], "o");
    assert_eq!(v["tags"][1]["tag"], "i");
    assert_eq!(
        (v["tags"][1]["min"].as_f64(), v["tags"][1]["max"].as_f64()),
        (Some(0.0), Some(10.0))
    );
    let g = ok(&c, "get_diagram", json!({"name": "a"})).await;
    assert_eq!(g["ports"]["i"][0]["name"], "out");
    let (err, text) = tool(&c, "list_tags", json!({"name": "nope"})).await;
    assert!(err && text.contains("no diagram"), "{text}");
}

#[tokio::test]
async fn run_tools_round_trip() {
    let d = dir("run");
    let st = state(&d, None);
    let y = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";
    st.ws
        .lock()
        .unwrap()
        .create("a", Some(ferrofire::model::diagram::parse(y).unwrap()))
        .unwrap();
    let c = client(st.clone()).await;
    let (err, text) = tool(&c, "run_status", json!({"name": "a"})).await;
    assert!(err && text.contains("no live run"), "{text}");
    let v = ok(&c, "run_start", json!({"name": "a", "publish_ms": 50})).await;
    assert_eq!(v["tags"][1]["tag"], "i");
    assert_eq!(v["tags"][1]["writable"], true);
    let (err, text) = tool(&c, "run_start", json!({"name": "a"})).await;
    assert!(err && text.contains("already running"), "{text}");
    let w = json!({"name": "a", "writes": [{"tag": "i", "value": 4}, {"tag": "i", "value": 11}, {"tag": "o", "value": 1}]});
    let v = ok(&c, "run_write", w).await;
    let r = v["refused"].as_array().unwrap();
    assert_eq!(r.len(), 2, "{v}");
    assert_eq!(r[0]["tag"], "i");
    assert!(r[0]["reason"].as_str().unwrap().contains("above its max"));
    assert_eq!(r[1]["tag"], "o");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let v = ok(&c, "run_status", json!({"name": "a"})).await;
    assert_eq!(v["values"]["o"], 4.0);
    assert_eq!(v["name"], "a");
    assert!(v["t"].as_f64().unwrap() > 0.1, "{v}");
    assert_eq!(ok(&c, "run_stop", json!({"name": "a"})).await, json!({}));
    for t in ["run_status", "run_stop"] {
        let (err, text) = tool(&c, t, json!({"name": "a"})).await;
        assert!(err && text.contains("no live run"), "{t}: {text}");
    }
    let (err, text) = tool(&c, "run_write", json!({"name": "a", "writes": []})).await;
    assert!(err && text.contains("no live run"), "{text}");
    let (err, text) = tool(&c, "run_start", json!({"name": "nope"})).await;
    assert!(err && text.contains("no diagram"), "{text}");
    // a diagram that does not load: the issues, as a tool error
    let bad = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    st.ws
        .lock()
        .unwrap()
        .create("bad", Some(ferrofire::model::diagram::parse(bad).unwrap()))
        .unwrap();
    let (err, text) = tool(&c, "run_start", json!({"name": "bad"})).await;
    assert!(err, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["issues"][0]["block"], "g");
}

#[tokio::test]
async fn arrange_diagram_tool() {
    let c = client(state(&dir("arrange"), None)).await;
    let d = json!({"version": 2, "dt": 0.1, "blocks": [
        {"id": "c", "type": "constant", "params": {"value": 1}},
        {"id": "o", "type": "output", "params": {"tag": "o"}, "at": [100, 100]},
    ], "wires": [{"from": "c.out", "to": "o.in"}]});
    ok(&c, "create_diagram", json!({"name": "a", "diagram": d})).await;
    let r = ok(
        &c,
        "arrange_diagram",
        json!({"name": "a", "layout": "layered", "base_rev": 1}),
    )
    .await;
    assert_eq!(
        r,
        json!({"rev": 2, "moved": [
            {"id": "c", "from": null, "to": [0.0, 0.0]},
            {"id": "o", "from": [100.0, 100.0], "to": [240.0, 0.0]},
        ]})
    );
    // the same op through edit_diagram
    let r = ok(
        &c,
        "edit_diagram",
        json!({"name": "a", "ops": [{"op": "arrange", "layout": "layered", "direction": "tb"}]}),
    )
    .await;
    assert_eq!(r["rev"], 3);
    assert_eq!(r["moved"].as_array().unwrap().len(), 1);
    let (err, msg) = tool(
        &c,
        "edit_diagram",
        json!({"name": "a", "ops": [{"op": "arrange", "layout": "spiral"}]}),
    )
    .await;
    assert!(
        err && msg.contains("unknown layout `spiral` (use one_line"),
        "{msg}"
    );
    for (args, want) in [
        (
            json!({"name": "a", "layout": "spiral"}),
            "unknown layout `spiral`",
        ),
        (
            json!({"name": "a", "layout": "layered", "ids": ["zz"]}),
            "unknown block `zz` in ids",
        ),
        (
            json!({"name": "a", "layout": "layered", "base_rev": 1}),
            "stale base_rev",
        ),
        (
            json!({"name": "a", "layout": "layered", "direction": "up"}),
            "unknown variant `up`",
        ),
    ] {
        let (err, msg) = tool(&c, "arrange_diagram", args).await;
        assert!(err && msg.contains(want), "{msg}");
    }
}

#[tokio::test]
async fn conflict_errors_carry_the_current_revision_as_json() {
    let c = client(state(&dir("conflict"), None)).await;
    ok(&c, "create_diagram", json!({"name": "a"})).await;
    let add = |id: &str| json!([{"op": "add_block", "id": id, "type": "constant", "params": {"value": 1}}]);
    ok(&c, "edit_diagram", json!({"name": "a", "ops": add("x")})).await;
    let (err, msg) = tool(
        &c,
        "edit_diagram",
        json!({"name": "a", "ops": add("y"), "base_rev": 1}),
    )
    .await;
    let v: Value = serde_json::from_str(&msg).unwrap_or_else(|_| panic!("not JSON: {msg}"));
    assert!(
        err && v["current"] == 2 && v["error"].as_str().unwrap().contains("stale"),
        "{msg}"
    );
    let (_, msg) = tool(
        &c,
        "arrange_diagram",
        json!({"name": "a", "layout": "layered", "base_rev": 1}),
    )
    .await;
    assert_eq!(serde_json::from_str::<Value>(&msg).unwrap()["current"], 2);
    let (_, msg) = tool(
        &c,
        "replace_diagram",
        json!({"name": "a", "diagram": {"version": 2, "dt": 0.1}, "base_rev": 1}),
    )
    .await;
    assert_eq!(serde_json::from_str::<Value>(&msg).unwrap()["current"], 2);
    // other errors stay plain text
    let (_, msg) = tool(&c, "get_diagram", json!({"name": "ghost"})).await;
    assert_eq!(msg, "no diagram `ghost`");
}

#[tokio::test]
async fn explain_tool_works_off_the_async_worker() {
    let c = client(state(&dir("explain"), None)).await;
    let d = json!({"version": 2, "dt": 0.1, "blocks": [
        {"id": "c", "type": "constant", "params": {"value": 1}},
        {"id": "o", "type": "output", "params": {"tag": "o"}},
    ], "wires": [{"from": "c.out", "to": "o.in"}]});
    ok(&c, "create_diagram", json!({"name": "a", "diagram": d})).await;
    let r = ok(&c, "explain", json!({"name": "a", "tag": "o"})).await;
    assert!(r["text"].as_str().unwrap().contains('o'));
    let (err, _) = tool(&c, "explain", json!({"name": "a", "tag": "nope"})).await;
    assert!(err);
}

#[test]
fn instructions_say_where_tags_and_writes_come_from() {
    use rmcp::ServerHandler;
    let i = StudioMcp::new(state(&dir("instr"), None))
        .get_info()
        .instructions
        .unwrap();
    for want in [
        "output",
        "input",
        "set_model publish",
        "host architecture",
        "--base-x86-64",
    ] {
        assert!(i.contains(want), "{want}");
    }
}

#[tokio::test]
async fn list_templates_and_create_from_template() {
    let d = dir("tpl");
    let c = client(state(&d, None)).await;
    let l = ok(&c, "list_templates", json!({})).await;
    let names: Vec<_> = l
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"ieee9") && names.contains(&"waterway"),
        "{names:?}"
    );
    let r = ok(
        &c,
        "create_from_template",
        json!({"template": "waterway", "name": "boat"}),
    )
    .await;
    assert_eq!(
        (r["rev"].as_u64(), r["kind"].as_str(), r["notice"].is_null()),
        (Some(1), Some("model"), true)
    );
    let r = ok(
        &c,
        "create_from_template",
        json!({"template": "ieee9", "name": "grid"}),
    )
    .await;
    assert_eq!(r["kind"], "diagram");
    let t = ok(&c, "list_tags", json!({"name": "boat"})).await;
    assert!(t["tags"].as_array().unwrap().len() > 3);
    let t = ok(
        &c,
        "simulate",
        json!({"name": "boat", "seconds": 2, "tags": ["boat.location"]}),
    )
    .await;
    assert!(t["t"].as_array().unwrap().len() > 2);
    let (err, msg) = tool(&c, "edit_diagram", json!({"name": "boat", "ops": []})).await;
    assert!(err && msg.starts_with("run-only model"), "{msg}");
    let (err, msg) = tool(
        &c,
        "create_from_template",
        json!({"template": "waterway", "name": "boat"}),
    )
    .await;
    assert!(err && msg.contains("already exists"), "{msg}");
    let (err, msg) = tool(
        &c,
        "create_from_template",
        json!({"template": "nope", "name": "x"}),
    )
    .await;
    assert!(err && msg.contains("no template `nope`"), "{msg}");
    let (err, _) = tool(
        &c,
        "create_from_template",
        json!({"template": "waterway", "name": "../x"}),
    )
    .await;
    assert!(err);
    let l = ok(&c, "list_diagrams", json!({})).await;
    assert_eq!(l.as_array().unwrap().len(), 2);
    assert_eq!(l[0]["kind"], "model");
}

#[tokio::test]
async fn lesson_tools_listed() {
    let c = client(state(&dir("llist"), None)).await;
    let names: Vec<String> = c
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    for t in [
        "lessons_list",
        "lesson_get",
        "lesson_start",
        "lesson_hint",
        "lesson_check",
        "lesson_show",
        "lesson_reset",
        "lesson_score",
    ] {
        assert!(names.iter().any(|n| n == t), "{t}");
    }
}

/// What the HTTP route answers.
async fn http_json(a: &Router, method: &str, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let r = a.clone().oneshot(req).await.unwrap();
    let st = r.status();
    let b = to_bytes(r.into_body(), usize::MAX).await.unwrap();
    (st, serde_json::from_slice(&b).unwrap())
}

#[tokio::test]
async fn lesson_tools_match_the_http_routes() {
    let d = dir("lparity");
    let st = state(&d, None);
    let a = app(st.clone());
    let c = client(st).await;
    let n = json!({"name": "tank-to-quadruple"});
    let at = |step: u64| json!({"name": "tank-to-quadruple", "step": step});
    let l = "/api/lessons/tank-to-quadruple";

    let v = ok(&c, "lessons_list", json!({})).await;
    assert_eq!(v, http_json(&a, "GET", "/api/lessons").await.1);
    let v = ok(&c, "lesson_get", n.clone()).await;
    assert_eq!(v, http_json(&a, "GET", l).await.1);
    for level in 1..=3u64 {
        let v = ok(
            &c,
            "lesson_hint",
            json!({"name": "tank-to-quadruple", "step": 0, "level": level}),
        )
        .await;
        assert_eq!(
            v,
            http_json(&a, "GET", &format!("{l}/steps/0/hints/{level}"))
                .await
                .1
        );
    }
    let v = ok(&c, "lesson_show", at(0)).await;
    assert_eq!(
        v,
        http_json(&a, "POST", &format!("{l}/steps/0/show")).await.1
    );
    let v = ok(&c, "lesson_reset", at(2)).await;
    assert_eq!(
        v,
        http_json(&a, "POST", &format!("{l}/steps/2/reset")).await.1
    );

    // start over MCP, then the HTTP face sees the diagram and refuses a second start
    let v = ok(&c, "lesson_start", n.clone()).await;
    assert_eq!(v, json!({"diagram": "lesson-tank-to-quadruple", "rev": 1}));
    assert_eq!(
        http_json(&a, "POST", &format!("{l}/start")).await.0,
        StatusCode::CONFLICT
    );
    let (err, msg) = tool(&c, "lesson_start", n.clone()).await;
    assert!(err && msg.contains("already exists"), "{msg}");

    let v = ok(&c, "lesson_check", at(0)).await;
    assert_eq!(
        v,
        http_json(&a, "POST", &format!("{l}/steps/0/check")).await.1
    );
    assert!(v["results"][0]["text"].is_string());
    let (err, _) = tool(&c, "lesson_score", n.clone()).await;
    assert!(err, "a blank learner diagram has no tags to score");
    assert_eq!(
        http_json(&a, "POST", &format!("{l}/score")).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    for (name, args) in [
        ("lesson_get", json!({"name": "nope"})),
        ("lesson_show", at(99)),
        ("lesson_reset", at(99)),
        ("lesson_check", at(99)),
        (
            "lesson_hint",
            json!({"name": "tank-to-quadruple", "step": 0, "level": 4}),
        ),
    ] {
        let (err, msg) = tool(&c, name, args).await;
        assert!(err && !msg.is_empty(), "{name}: {msg}");
    }
}

#[tokio::test]
async fn a_simulate_over_mcp_makes_the_learners_lesson_write() {
    let d = dir("lwrote");
    let c = client(state(&d, None)).await;
    ok(&c, "lesson_start", json!({"name": "pump-station-trip"})).await;
    let at = json!({"name": "pump-station-trip", "step": 1});
    let v = ok(&c, "lesson_check", at.clone()).await;
    assert_eq!(v["results"][0]["ok"], false, "{v}");
    let sim = json!({"name": "lesson-pump-station-trip", "seconds": 1, "writes": [{"t": 0, "tag": "pump.run", "value": true}], "tags": []});
    ok(&c, "simulate", sim).await;
    let v = ok(&c, "lesson_check", at).await;
    assert_eq!(v["results"][0]["ok"], true, "{v}");
}

#[tokio::test]
async fn run_only_lesson_check_over_mcp_matches_http() {
    let d = dir("lrunonly");
    let st = state(&d, None);
    let a = app(st.clone());
    let c = client(st).await;
    let n = json!({"name": "pump-station-trip"});
    let v = ok(&c, "lesson_start", n).await;
    assert_eq!(v, json!({"diagram": "lesson-pump-station-trip", "rev": 1}));
    let v = ok(
        &c,
        "lesson_check",
        json!({"name": "pump-station-trip", "step": 0}),
    )
    .await;
    assert_eq!(
        v,
        http_json(&a, "POST", "/api/lessons/pump-station-trip/steps/0/check")
            .await
            .1
    );
    assert!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["ok"] == true),
        "{v}"
    );
}

#[tokio::test]
async fn suggest_http_equals_mcp() {
    let d = dir("suggest");
    let st = state(&d, None);
    let c = client(st.clone()).await;
    let a = app(st.clone());
    let get = |uri: &'static str| {
        let a = a.clone();
        async move {
            let r = a
                .oneshot(
                    Request::get(uri)
                        .header("host", "localhost")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let s = r.status();
            (
                s,
                serde_json::from_slice::<Value>(&to_bytes(r.into_body(), 1 << 20).await.unwrap())
                    .unwrap(),
            )
        }
    };
    let (s, h) = get("/api/suggest?type=constant&port=out").await;
    assert_eq!(s, StatusCode::OK, "{h}");
    let m = ok(&c, "suggest", json!({"type": "constant", "port": "out"})).await;
    assert_eq!(h, m);
    assert!(!h["suggestions"].as_array().unwrap().is_empty());
    // a missing type is refused on both
    let (s, _) = get("/api/suggest").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (err, _) = tool(&c, "suggest", json!({})).await;
    assert!(err);
    // parameter names: a diagram that does not exist is a 404 / an error; an expression param lists the names
    let (s, _) = get("/api/suggest?kind=param&diagram=nope&block=e&param=expr").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let y = "version: 2\ndt: 0.1\nparams:\n  kp: 2\nblocks:\n  - {id: e, type: expression, params: {expr: in1, n: 1}}\n";
    st.ws
        .lock()
        .unwrap()
        .create("g", Some(ferrofire::model::diagram::parse(y).unwrap()))
        .unwrap();
    let (s, h) = get("/api/suggest?kind=param&diagram=g&block=e&param=expr").await;
    assert_eq!(s, StatusCode::OK, "{h}");
    assert_eq!(h, json!({"names": ["in1", "kp"]}));
    let m = ok(
        &c,
        "suggest",
        json!({"kind": "param", "diagram": "g", "block": "e", "param": "expr"}),
    )
    .await;
    assert_eq!(h, m);
}

#[tokio::test]
async fn mcp_lists_set_program() {
    let c = client(state(&dir("setprog"), None)).await;
    let tools = c.list_all_tools().await.unwrap();
    let edit = tools.iter().find(|t| t.name == "edit_diagram").unwrap();
    let s = serde_json::to_string(edit).unwrap();
    assert!(s.contains("set_program") && s.contains("import_tc6"), "{s}");
    ok(&c, "create_diagram", json!({"name": "a"})).await;
    let op = json!({"op": "set_program", "name": "p", "program": {"vars": [], "rungs": []}});
    ok(&c, "edit_diagram", json!({"name": "a", "ops": [op]})).await;
    let v = ok(&c, "validate", json!({"name": "a"})).await;
    assert_eq!(v["issues"][0]["severity"], "warning", "{v}");
}

#[tokio::test]
async fn mcp_set_program_takes_timer_compare_math() {
    let c = client(state(&dir("setprog-nodes"), None)).await;
    ok(&c, "create_diagram", json!({"name": "a"})).await;
    let program = json!({"vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL"},
                                  {"name": "n", "type": "INT"}],
        "rungs": [[{"contact": "a"}, {"timer": "TOF", "instance": "t", "preset_ms": 5}],
                  [{"compare": "eq", "a": "n", "b": 1}, {"math": "MUL", "a": "n", "b": 2, "to": "n"}]]});
    let op = json!({"op": "set_program", "name": "p", "program": program});
    ok(&c, "edit_diagram", json!({"name": "a", "ops": [op]})).await;
    let g = ok(&c, "get_diagram", json!({"name": "a"})).await;
    assert_eq!(
        g["diagram"]["programs"]["p"]["rungs"][1][1]["math"], "MUL",
        "{g}"
    );
}

#[tokio::test]
async fn mcp_range_tools_are_read_only() {
    // without a range the tools say how to get one
    let c = client(state(&dir("range0"), None)).await;
    for t in ["range_events", "range_get", "range_sync", "range_test"] {
        let (err, text) = tool(&c, t, json!({"host": "rtu-1"})).await;
        assert!(err && text.contains("--range"), "{t}: {text}");
    }
    let mut st = state(&dir("range1"), None);
    st.range = Arc::new(
        ferrofire::studio::range_http::RangeState::open(std::path::Path::new(
            "tests/fixtures/range/soap",
        ))
        .unwrap(),
    );
    let c = client(st).await;
    let g = ok(&c, "range_get", json!({})).await;
    assert_eq!(g["name"], "soap");
    assert_eq!(g["nodes"].as_array().unwrap().len(), 5);
    let s = ok(&c, "range_sync", json!({})).await;
    assert_eq!(s["error"], false);
    assert!(s["items"].as_array().unwrap().is_empty());
    // the test needs Connect first and a host of the range; both answer before any socket
    let (err, text) = tool(&c, "range_test", json!({"host": "rtu-1"})).await;
    assert!(err && text.contains("press Connect first"), "{text}");
    let (err, text) = tool(&c, "range_test", json!({"host": "nope"})).await;
    assert!(err && text.contains("no such host"), "{text}");
    // the range tools only read: they are annotated so, and no tool arms or writes the range
    let tools = c.list_all_tools().await.unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    let range: Vec<_> = names.iter().filter(|n| n.starts_with("range")).collect();
    assert_eq!(
        range,
        ["range_events", "range_get", "range_sync", "range_test"]
    );
    assert!(!names.iter().any(|n| n.contains("arm")));
    for t in tools.iter().filter(|t| t.name.starts_with("range")) {
        let a = t.annotations.as_ref().expect("annotated");
        assert_eq!(a.read_only_hint, Some(true), "{}", t.name);
    }
}

#[tokio::test]
async fn mcp_has_no_write_tool() {
    let c = client(state(&dir("nowrite"), None)).await;
    let tools = c.list_all_tools().await.unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    // `run_write` writes a tag of a run Studio started itself. No tool arms, and none writes to a range.
    let writers: Vec<_> = names.iter().filter(|n| n.contains("write")).collect();
    assert_eq!(writers, ["run_write"]);
    assert!(!names
        .iter()
        .any(|n| n.contains("arm") || n.starts_with("range_w")));
}

/// A range where no host answers: each polled host gives one `status` event.
struct Dead;

impl ferrofire::studio::range_live::Connector for Dead {
    fn open(&self, _: &str) -> Result<Box<dyn ferrofire::transport::Requester>, String> {
        Err("dead".into())
    }
    fn reach(&self, _: &str) -> Result<(), String> {
        Err("dead".into())
    }
}

#[tokio::test]
async fn mcp_range_events_returns_the_log_after_since() {
    let hub = Arc::new(ferrofire::studio::range_live::RangeHub::new(Arc::new(Dead)));
    let mut st = state(&dir("rangeev"), None);
    st.range = Arc::new(
        ferrofire::studio::range_http::RangeState::open(std::path::Path::new(
            "tests/fixtures/range/soap",
        ))
        .unwrap()
        .with_hub(hub.clone()),
    );
    let r = st.range.get().unwrap();
    let c = client(st).await;
    let e = ok(&c, "range_events", json!({})).await;
    assert_eq!(e, json!({"events": [], "values": {}, "last": 0}));
    // events are recorded only while connected and a page listens
    let _page = hub.client();
    hub.connect(|| None);
    assert!(hub.tick(&r, hub.now_ms()));
    let e = ok(&c, "range_events", json!({})).await;
    let all = e["events"].as_array().unwrap();
    let last = e["last"].as_u64().unwrap();
    assert!(last >= 2 && all.len() as u64 == last, "{e}");
    assert_eq!(all[0]["kind"], "status", "{e}");
    let e = ok(&c, "range_events", json!({"since": last - 1})).await;
    assert_eq!(e["events"].as_array().unwrap().len(), 1, "{e}");
    assert_eq!(e["events"][0]["n"], last, "{e}");
    let e = ok(&c, "range_events", json!({"since": last})).await;
    assert!(e["events"].as_array().unwrap().is_empty(), "{e}");
    hub.disconnect();
}

#[tokio::test]
async fn simulate_and_run_write_tools_take_a_mode_name_and_list_the_modes_when_they_refuse() {
    let d = dir("modes");
    let st = state(&d, None);
    let y = "version: 2\ndt: 0.05\nblocks:\n  - {id: c, type: constant, params: {value: 5}}\n  - {id: s, type: sensor, params: {min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: s.in}\n  - {from: s.out, to: o.in}\n";
    st.ws
        .lock()
        .unwrap()
        .create("a", Some(ferrofire::model::diagram::parse(y).unwrap()))
        .unwrap();
    let c = client(st.clone()).await;
    let sim = |v: &str| json!({"name": "a", "seconds": 0.2, "writes": [{"t": 0.0, "tag": "s.fault", "value": v}]});
    let v = ok(&c, "simulate", sim("fail_high")).await;
    assert_eq!(v["refused"], json!([]), "{v}");
    let (err, text) = tool(&c, "simulate", sim("jam")).await;
    assert!(err && text.contains("fail_high, fail_low"), "{text}");
    ok(&c, "run_start", json!({"name": "a"})).await;
    let w = json!({"name": "a", "writes": [{"tag": "s.fault", "value": "stuck"}, {"tag": "s.fault", "value": 9}]});
    let v = ok(&c, "run_write", w).await;
    let r = v["refused"].as_array().unwrap();
    assert_eq!(r.len(), 1, "{v}");
    assert!(
        r[0]["reason"]
            .as_str()
            .unwrap()
            .contains("fail_high, fail_low"),
        "{v}"
    );
    ok(&c, "run_stop", json!({"name": "a"})).await;
}

#[tokio::test]
async fn device_configs_tool_matches_http() {
    let st = state(&dir("devices"), None);
    let a = app(st.clone());
    let c = client(st).await;
    let y = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";
    let d = ferrofire::model::diagram::parse(y).unwrap();
    ok(&c, "create_diagram", json!({"name": "a", "diagram": d})).await;
    let tags = http_json(&a, "GET", "/api/diagrams/a/devices/tags").await.1;
    assert_eq!(tags["tags"].as_array().unwrap().len(), 1, "{tags}");
    assert_eq!(tags["tags"][0]["tag"], "o", "the provider takes no `i`");

    let set = |tag: &str| {
        let rtu =
            json!({"name": "r", "kind": "rtu", "protocol": "modbus", "points": [{"tag": tag}]});
        json!({"name": "a", "ops": [{"op": "set_devices", "devices": [rtu]}]})
    };
    let url = "/api/diagrams/a/devices/configs";
    ok(&c, "edit_diagram", set("o")).await;
    let v = ok(&c, "device_configs", json!({"name": "a"})).await;
    let xml = v["configs"]["r"].as_str().unwrap();
    assert!(xml.contains("<tag>o</tag>"), "{xml}");
    assert_eq!((StatusCode::OK, v), http_json(&a, "POST", url).await);

    ok(&c, "edit_diagram", set("gone")).await;
    let (err, text) = tool(&c, "device_configs", json!({"name": "a"})).await;
    assert!(err && text.contains("gone"), "{text}");
    let (code, v) = http_json(&a, "POST", url).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{v}");

    // a diagram that does not load has no tags to offer
    let bad = json!([{"op": "add_block", "id": "g", "type": "gain", "params": {"gain": 2}}]);
    ok(&c, "edit_diagram", json!({"name": "a", "ops": bad})).await;
    let (code, v) = http_json(&a, "GET", "/api/diagrams/a/devices/tags").await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v["issues"][0]["block"], "g");
}
