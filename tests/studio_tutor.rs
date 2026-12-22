//! The AI tutor: key handling, the tool loop and the provider wire, with a fake provider and fake TCP servers.
#![cfg(all(feature = "studio", feature = "elastic"))]

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use ferrofire::model::diagram::parse;
use ferrofire::studio::actions::Bases;
use ferrofire::studio::http::{router, AppState, Config};
use ferrofire::studio::tutor::{Anthropic, ChatReply, ChatRequest, Provider, Tutor};
use ferrofire::studio::workspace::Workspace;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const KEY: &str = "sk-test-SENTINEL";
const LAG: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: l.in}\n  - {from: l.out, to: o.in}\n";

type Script = Box<dyn Fn(usize, &ChatRequest) -> Result<ChatReply, String> + Send + Sync>;

/// A provider that answers from a closure and remembers what it was sent: (key, request body).
struct Fake {
    script: Script,
    seen: Mutex<Vec<(String, Value)>>,
}

struct Sh(Arc<Fake>);

impl Provider for Sh {
    fn chat(&self, key: &str, req: &ChatRequest) -> Result<ChatReply, String> {
        let f = &self.0;
        let n = {
            let mut s = f.seen.lock().unwrap();
            s.push((key.to_string(), req.body()));
            s.len() - 1
        };
        (f.script)(n, req)
    }
}

fn fake(
    script: impl Fn(usize, &ChatRequest) -> Result<ChatReply, String> + Send + Sync + 'static,
) -> Arc<Fake> {
    Arc::new(Fake {
        script: Box::new(script),
        seen: Mutex::new(vec![]),
    })
}

fn say(t: &str) -> Result<ChatReply, String> {
    Ok(ChatReply {
        content: json!([{"type": "text", "text": t}]),
        text: t.into(),
        tool_calls: vec![],
    })
}

fn call(name: &str, input: Value) -> Result<ChatReply, String> {
    let c = json!({"type": "tool_use", "id": "t1", "name": name, "input": input});
    let k = ferrofire::studio::tutor::ToolCall {
        id: "t1".into(),
        name: name.into(),
        input,
    };
    Ok(ChatReply {
        content: json!([c]),
        text: String::new(),
        tool_calls: vec![k],
    })
}

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-tutor-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn setup(t: &str, p: Box<dyn Provider>, listen_loopback: bool) -> (Router, AppState, PathBuf) {
    let d = dir(t);
    let ws = Arc::new(Mutex::new(Workspace::open(&d).unwrap()));
    ws.lock()
        .unwrap()
        .create("d", Some(parse(LAG).unwrap()))
        .unwrap();
    let st = AppState {
        ws,
        runs: Arc::new(ferrofire::studio::run::Runs::new(
            tokio::sync::broadcast::channel(256).0,
        )),
        cfg: Arc::new(Config {
            dir: d.clone(),
            token: None,
            hosts: vec![],
            bases: Bases::default().with_host(),
        }),
        range: Default::default(),
        tutor: Arc::new(Tutor::with(p, listen_loopback, None, None)),
    };
    (router(st.clone()), st, d)
}

const LOCAL: &str = "127.0.0.1:50000";

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: &str,
    peer: Option<&str>,
) -> (StatusCode, String) {
    let mut r = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:7654");
    if method != "GET" {
        r = r.header("content-type", "application/json");
    }
    let mut r = r.body(Body::from(body.to_string())).unwrap();
    if let Some(p) = peer {
        r.extensions_mut()
            .insert(ConnectInfo(p.parse::<SocketAddr>().unwrap()));
    }
    let resp = app.clone().oneshot(r).await.unwrap();
    let (p, b) = resp.into_parts();
    (
        p.status,
        String::from_utf8_lossy(&to_bytes(b, 1 << 24).await.unwrap()).into_owned(),
    )
}

async fn set_key(app: &Router) {
    let b = json!({"key": KEY}).to_string();
    assert_eq!(
        send(app, "POST", "/api/tutor/key", &b, Some(LOCAL)).await.0,
        StatusCode::OK
    );
}

async fn ask(app: &Router, extra: Value) -> (StatusCode, Value) {
    let mut b = json!({"diagram": "d", "question": "why is it flat?"});
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    let (c, t) = send(app, "POST", "/api/tutor", &b.to_string(), Some(LOCAL)).await;
    (c, serde_json::from_str(&t).unwrap())
}

#[tokio::test]
async fn sentinel_key_never_appears_in_any_route_output_event_or_log() {
    // the provider fails with a message that echoes the key and the header: the answer is the scrubbed error
    let p = fake(|_, _| Err(format!("401 bad header x-api-key: {KEY} (key {KEY})")));
    let (app, st, d) = setup("sentinel", Box::new(Sh(p)), true);
    let mut events = st.ws.lock().unwrap().subscribe();
    set_key(&app).await;
    let mut all = vec![];
    let routes = [
        ("POST", "/api/tutor", r#"{"diagram":"d","question":"hi"}"#),
        ("GET", "/api/tutor/key", ""),
        ("GET", "/api/blocks", ""),
        ("GET", "/api/diagrams", ""),
        ("GET", "/api/diagrams/d", ""),
        ("GET", "/api/diagrams/d/tags", ""),
        ("POST", "/api/diagrams/d/validate", "{}"),
        ("POST", "/api/diagrams/d/simulate", r#"{"seconds":1}"#),
        ("GET", "/api/diagrams/d/explain?tag=o", ""),
        ("GET", "/api/templates", ""),
        ("GET", "/api/lessons", ""),
        ("GET", "/api/lessons/tank-to-quadruple", ""),
        ("GET", "/api/suggest?type=gain", ""),
        ("GET", "/api/runs", ""),
        ("GET", "/api/diagrams/nope", ""),
        ("POST", "/api/tutor", "not json"),
        ("POST", "/api/tutor/key", r#"{"key": 5}"#),
        ("POST", "/api/tutor/key", r#"{"key": "sk bad with spaces"}"#),
    ];
    for (m, u, b) in routes {
        let (_, t) = send(&app, m, u, b, Some(LOCAL)).await;
        all.push(t);
    }
    while let Ok(e) = events.try_recv() {
        all.push(serde_json::to_string(&e).unwrap());
    }
    for f in std::fs::read_dir(&d).unwrap() {
        all.push(std::fs::read_to_string(f.unwrap().path()).unwrap_or_default());
    }
    assert!(all[0].contains("[key]"), "{}", all[0]);
    for t in &all {
        assert!(!t.contains("SENTINEL"), "{t}");
    }
}

#[tokio::test]
async fn get_key_returns_only_configured_and_delete_clears_it() {
    let (app, _, _) = setup("getkey", Box::new(Sh(fake(|_, _| say("x")))), true);
    assert_eq!(
        send(&app, "GET", "/api/tutor/key", "", None).await.1,
        r#"{"configured":false}"#
    );
    set_key(&app).await;
    assert_eq!(
        send(&app, "GET", "/api/tutor/key", "", None).await.1,
        r#"{"configured":true}"#
    );
    assert_eq!(
        send(&app, "DELETE", "/api/tutor/key", "", None).await.1,
        r#"{"configured":false}"#
    );
    assert_eq!(
        send(&app, "GET", "/api/tutor/key", "", None).await.1,
        r#"{"configured":false}"#
    );
    let (c, _) = send(
        &app,
        "POST",
        "/api/tutor",
        r#"{"diagram":"d","question":"hi"}"#,
        Some(LOCAL),
    )
    .await;
    assert_eq!(c, StatusCode::CONFLICT);
}

#[tokio::test]
async fn key_refused_from_non_loopback_peer_and_non_loopback_listen() {
    let b = json!({"key": KEY}).to_string();
    let (app, _, _) = setup("peer", Box::new(Sh(fake(|_, _| say("x")))), true);
    for peer in [Some("10.1.2.3:5000"), Some("[2001:db8::1]:5000"), None] {
        let (c, t) = send(&app, "POST", "/api/tutor/key", &b, peer).await;
        assert_eq!(c, StatusCode::FORBIDDEN, "{peer:?}");
        assert!(!t.contains("SENTINEL"));
    }
    for ok in ["127.0.0.1:1", "[::1]:1", "[::ffff:127.0.0.1]:1"] {
        assert_eq!(
            send(&app, "POST", "/api/tutor/key", &b, Some(ok)).await.0,
            StatusCode::OK,
            "{ok}"
        );
    }
    let (app, _, _) = setup("listen", Box::new(Sh(fake(|_, _| say("x")))), false);
    assert_eq!(
        send(&app, "POST", "/api/tutor/key", &b, Some(LOCAL))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "GET", "/api/tutor/key", "", None).await.1,
        r#"{"configured":false}"#
    );
}

#[tokio::test]
async fn tool_loop_stops_at_8_rounds() {
    let p = fake(|_, _| call("validate", json!({})));
    let (app, _, _) = setup("rounds", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    let (c, v) = ask(&app, json!({})).await;
    assert_eq!(c, StatusCode::BAD_GATEWAY);
    assert!(v["error"].as_str().unwrap().contains("8 rounds"), "{v}");
    assert_eq!(p.seen.lock().unwrap().len(), 8);
}

#[tokio::test]
async fn read_tools_answer_and_the_answer_comes_back() {
    let p = fake(|n, _| match n {
        0 => call("simulate", json!({"seconds": 5})),
        1 => call("get_diagram", json!({})),
        2 => call("tags", json!({})),
        3 => call("explain", json!({"tag": "o"})),
        4 => call("nonsense", json!({})),
        _ => say("it is flat because of the lag"),
    });
    let (app, _, _) = setup("readtools", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    let (c, v) = ask(&app, json!({})).await;
    assert_eq!(
        (c, v["answer"].as_str()),
        (StatusCode::OK, Some("it is flat because of the lag"))
    );
    let seen = p.seen.lock().unwrap();
    let result = |i: usize| {
        let last = seen[i + 1].1["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        last["content"][0].clone()
    };
    assert_eq!(result(0)["is_error"], false);
    assert!(
        result(0)["content"].as_str().unwrap().contains("\"o\""),
        "{}",
        result(0)
    );
    assert!(result(1)["content"].as_str().unwrap().contains("\"rev\""));
    assert!(result(2)["content"].as_str().unwrap().contains("\"tags\""));
    assert_eq!(result(3)["is_error"], false);
    assert_eq!(result(4)["is_error"], true);
    assert!(result(4)["content"].as_str().unwrap().contains("no tool"));
    assert_eq!(seen[0].0, KEY);
}

#[tokio::test]
async fn prompt_has_lesson_text_up_to_the_step_and_never_the_reference() {
    let p = fake(|_, _| say("ok"));
    let (app, _, _) = setup("prompt", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    let (c, _) = ask(&app, json!({"lesson": "tank-to-quadruple", "step": 1})).await;
    assert_eq!(c, StatusCode::OK);
    let body = p.seen.lock().unwrap()[0].1.to_string();
    let l = ferrofire::lessons::find("tank-to-quadruple").unwrap();
    assert!(l.steps.len() > 2);
    let enc = |s: &str| serde_json::to_string(s).unwrap();
    let enc = |s: &str| enc(s).trim_matches('"').to_string();
    for s in &l.steps[..2] {
        assert!(body.contains(&enc(&s.title)) && body.contains(&enc(&s.say)));
    }
    assert!(body.contains(&enc(&l.steps[0].learn)) && !body.contains(&enc(&l.steps[1].learn)));
    for s in &l.steps[2..] {
        assert!(!body.contains(&enc(&s.say)));
    }
    for s in &l.steps {
        for h in &s.hints {
            assert!(!body.contains(&enc(h)));
        }
        for op in &s.show {
            assert!(!body.contains(&serde_json::to_string(op).unwrap()));
        }
    }
    assert!(body.contains("never reveal") || body.contains("Never reveal"));
    // an unknown lesson is one error line, a step past the end is clamped
    let (c, _) = ask(&app, json!({"lesson": "no-such", "step": 0})).await;
    assert_eq!(c, StatusCode::BAD_GATEWAY);
    assert_eq!(
        ask(&app, json!({"lesson": "tank-to-quadruple", "step": 99}))
            .await
            .0,
        StatusCode::OK
    );
}

fn tool_names(b: &Value) -> Vec<String> {
    b["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn edit_tools_absent_unless_build_for_me_and_model_follows() {
    let p = fake(|_, _| say("ok"));
    let (app, _, _) = setup("tools", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    ask(&app, json!({})).await;
    ask(&app, json!({"build_for_me": true})).await;
    let seen = p.seen.lock().unwrap();
    assert_eq!(
        tool_names(&seen[0].1),
        ["get_diagram", "validate", "tags", "explain", "simulate"]
    );
    assert_eq!(tool_names(&seen[1].1).last().unwrap(), "edit");
    assert_eq!(seen[0].1["model"], "claude-haiku-5-5");
    assert_eq!(seen[1].1["model"], "claude-sonnet-5-5");
    assert_eq!(seen[0].1["max_tokens"], 2048);
}

#[tokio::test]
async fn edit_without_build_for_me_is_refused_even_if_asked_for() {
    let p = fake(|n, _| {
        if n == 0 {
            call(
                "edit",
                json!({"ops": [{"op": "remove_block", "id": "c"}], "base_rev": 1}),
            )
        } else {
            say("ok")
        }
    });
    let (app, st, _) = setup("noedit", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    ask(&app, json!({})).await;
    let r = p.seen.lock().unwrap()[1].1["messages"][2]["content"][0].clone();
    assert_eq!(
        (r["is_error"].clone(), r["content"].as_str().unwrap()),
        (json!(true), "editing is off")
    );
    assert!(st
        .ws
        .lock()
        .unwrap()
        .get("d")
        .unwrap()
        .0
        .blocks
        .iter()
        .any(|b| b.id == "c"));
}

#[tokio::test]
async fn build_for_me_edit_goes_through_base_rev() {
    let add = |rev: u64| json!({"ops": [{"op": "add_block", "id": "g", "type": "gain", "params": {"gain": 2}}], "base_rev": rev});
    let p = fake(move |n, _| match n {
        0 => call("edit", add(99)),
        2 => call("edit", add(1)),
        4 => call("edit", json!({"ops": []})),
        _ => say("done"),
    });
    let (app, st, _) = setup("baserev", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    let rev0 = st.ws.lock().unwrap().get("d").unwrap().1;
    assert_eq!(rev0, 1);
    ask(&app, json!({"build_for_me": true})).await;
    let r = p.seen.lock().unwrap()[1].1["messages"][2]["content"][0].clone();
    assert_eq!(r["is_error"], true);
    assert!(
        r["content"].as_str().unwrap().contains("conflict")
            || r["content"].as_str().unwrap().contains("revision"),
        "{r}"
    );
    let (d, rev) = st.ws.lock().unwrap().get("d").unwrap();
    assert_eq!((rev, d.blocks.len()), (rev0, 3));
    ask(&app, json!({"build_for_me": true})).await;
    let (d, rev) = st.ws.lock().unwrap().get("d").unwrap();
    assert_eq!((rev, d.blocks.len()), (rev0 + 1, 4));
    let r = p.seen.lock().unwrap()[3].1["messages"][2]["content"][0].clone();
    assert_eq!(r["is_error"], false);
    // no base_rev at all is refused, nothing is written
    ask(&app, json!({"build_for_me": true})).await;
    assert_eq!(st.ws.lock().unwrap().get("d").unwrap().1, rev0 + 1);
    let r = p.seen.lock().unwrap()[5].1["messages"][2]["content"][0].clone();
    assert!(r["content"].as_str().unwrap().contains("base_rev"));
}

#[tokio::test]
async fn a_bad_question_is_refused_without_calling_the_provider() {
    let p = fake(|_, _| say("x"));
    let (app, _, _) = setup("question", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    for q in [" ".to_string(), "x".repeat(4001)] {
        assert_eq!(
            ask(&app, json!({"question": q})).await.0,
            StatusCode::BAD_GATEWAY
        );
    }
    assert_eq!(
        ask(&app, json!({"question": "x".repeat(4000)})).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ask(&app, json!({"diagram": "missing"})).await.0,
        StatusCode::BAD_GATEWAY
    );
    assert_eq!(p.seen.lock().unwrap().len(), 1);
}

// ---- the wire: a fake provider server on a loopback port -------------------------------------------------------------

/// A server that answers every request with `reply` and records the requests it got.
fn server(reply: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let got = Arc::new(Mutex::new(vec![]));
    let g = got.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut buf = vec![];
            let mut b = [0u8; 4096];
            while !String::from_utf8_lossy(&buf).contains("\r\n\r\n") {
                let n = s.read(&mut b).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&b[..n]);
            }
            let text = String::from_utf8_lossy(&buf).into_owned();
            let want = text
                .to_lowercase()
                .split("content-length: ")
                .nth(1)
                .and_then(|r| r.split("\r\n").next()?.parse::<usize>().ok())
                .unwrap_or(0);
            let head = text.find("\r\n\r\n").unwrap() + 4;
            while buf.len() < head + want {
                let n = s.read(&mut b).unwrap();
                buf.extend_from_slice(&b[..n]);
            }
            g.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf).into_owned());
            s.write_all(&reply).ok();
        }
    });
    (url, got)
}

fn http(code: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

fn anthropic_at(t: &str, url: &str) -> (Router, AppState) {
    let (app, st, _) = setup(t, Box::new(Anthropic::at(url)), true);
    (app, st)
}

#[tokio::test]
async fn key_is_sent_only_to_the_provider_host() {
    let ok = r#"{"content":[{"type":"text","text":"hello"}],"stop_reason":"end_turn"}"#;
    let (url, got) = server(http("200 OK", ok));
    let (decoy, decoy_got) = server(http("200 OK", ok));
    let (app, _) = anthropic_at("host", &url);
    set_key(&app).await;
    let (c, v) = ask(&app, json!({})).await;
    assert_eq!((c, v["answer"].as_str()), (StatusCode::OK, Some("hello")));
    let req = got.lock().unwrap()[0].clone();
    let host = url.trim_start_matches("http://");
    assert!(req.starts_with("POST /v1/messages HTTP/1.1\r\n"), "{req}");
    assert!(req.contains(&format!("\r\nHost: {host}\r\n")));
    assert!(req.contains(&format!("\r\nx-api-key: {KEY}\r\n")));
    assert!(req.contains("\r\nanthropic-version: 2023-06-01\r\n"));
    let body = req.split("\r\n\r\n").nth(1).unwrap();
    assert!(!body.contains("SENTINEL"));
    let b: Value = serde_json::from_str(body).unwrap();
    assert_eq!(b["model"], "claude-haiku-5-5");
    assert_eq!(b["messages"][0]["content"], "why is it flat?");
    assert!(decoy_got.lock().unwrap().is_empty(), "{decoy}");
    // the production provider talks to Anthropic only: the host is a constant
    assert_eq!(Anthropic::new().url(), "https://api.anthropic.com");
}

#[tokio::test]
async fn provider_error_echoing_the_key_is_scrubbed() {
    let body = format!(
        r#"{{"type":"error","error":{{"type":"authentication_error","message":"invalid x-api-key: {KEY}"}}}}"#
    );
    let (url, _) = server(http("401 Unauthorized", &body));
    let (app, _) = anthropic_at("echo", &url);
    set_key(&app).await;
    let (c, v) = ask(&app, json!({})).await;
    assert_eq!(c, StatusCode::BAD_GATEWAY);
    let e = v["error"].as_str().unwrap();
    assert!(
        !e.contains("SENTINEL") && !e.to_lowercase().contains("x-api-key"),
        "{e}"
    );
    assert!(e.contains("401"), "{e}");
}

#[tokio::test]
async fn provider_429_5xx_and_truncated_body_give_one_error_line() {
    let cases: [(Vec<u8>, &str); 4] = [
        (
            http(
                "429 Too Many Requests",
                r#"{"error":{"message":"slow down\nplease"}}"#,
            ),
            "429",
        ),
        (
            http("503 Unavailable", r#"{"error":{"message":"overloaded"}}"#),
            "503",
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n{\"content\":[{\"ty".to_vec(),
            "",
        ),
        (
            http("200 OK", r#"{"content":[{"type":"text","text":"cut"#),
            "not complete",
        ),
    ];
    for (i, (reply, want)) in cases.into_iter().enumerate() {
        let (url, _) = server(reply);
        let (app, _) = anthropic_at(&format!("err{i}"), &url);
        set_key(&app).await;
        let (c, v) = ask(&app, json!({})).await;
        assert_eq!(c, StatusCode::BAD_GATEWAY, "{i}");
        let e = v["error"].as_str().unwrap();
        assert!(
            !e.is_empty() && !e.contains('\n') && e.contains(want),
            "{i}: {e}"
        );
    }
    // nothing listens: still one line
    let (app, _) = anthropic_at("down", "http://127.0.0.1:1");
    set_key(&app).await;
    let (c, v) = ask(&app, json!({})).await;
    assert_eq!(c, StatusCode::BAD_GATEWAY);
    assert!(!v["error"].as_str().unwrap().contains('\n'));
}

#[test]
fn state_knows_whether_the_listen_address_is_loopback() {
    use clap::Parser;
    #[derive(Parser)]
    struct W {
        #[command(flatten)]
        a: ferrofire::studio::StudioArgs,
    }
    let d = dir("state");
    let go = |extra: &[&str]| {
        let mut v = vec!["studio", "--dir", d.to_str().unwrap()];
        v.extend_from_slice(extra);
        ferrofire::studio::state(&W::parse_from(v).a)
            .unwrap()
            .tutor
            .listen_loopback
    };
    assert!(go(&[]));
    assert!(!go(&["--listen", "0.0.0.0:7654", "--token", "t"]));
}

#[tokio::test]
async fn simulate_reports_load_issues_and_bad_requests_as_tool_results() {
    let p = fake(|n, _| match n {
        0 => call("simulate", json!({"seconds": 1})),
        2 => call("simulate", json!({"seconds": -1})),
        4 => call("simulate", json!({"seconds": "x"})),
        6 => call("explain", json!({})),
        _ => say("ok"),
    });
    let (app, st, _) = setup("simbad", Box::new(Sh(p.clone())), true);
    let bad = "version: 2\ndt: 0.05\nblocks:\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n";
    st.ws
        .lock()
        .unwrap()
        .create("bad", Some(parse(bad).unwrap()))
        .unwrap();
    set_key(&app).await;
    ask(&app, json!({"diagram": "bad"})).await;
    for _ in 0..3 {
        ask(&app, json!({})).await;
    }
    let seen = p.seen.lock().unwrap();
    let r = |n: usize| {
        seen[n + 1].1["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["content"][0]
            .clone()
    };
    assert_eq!(r(0)["is_error"], false);
    assert!(
        r(0)["content"].as_str().unwrap().contains("issues"),
        "{}",
        r(0)
    );
    for n in [2, 4, 6] {
        assert_eq!(r(n)["is_error"], true, "{n}: {}", r(n));
    }
}

#[tokio::test]
async fn a_run_only_lesson_is_refused_in_words_without_calling_the_provider() {
    let p = fake(|_, _| say("x"));
    let (app, _, _) = setup("runonly", Box::new(Sh(p.clone())), true);
    set_key(&app).await;
    let start = "/api/lessons/pump-station-trip/start";
    let (code, body) = send(&app, "POST", start, "{}", Some(LOCAL)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let extra = json!({"diagram": "lesson-pump-station-trip", "lesson": "pump-station-trip"});
    let (code, v) = ask(&app, extra).await;
    assert!(code.is_client_error() || code.is_server_error(), "{v}");
    assert!(v.to_string().contains("run-only model"), "{v}");
    assert!(p.seen.lock().unwrap().is_empty(), "the provider was called");
}
