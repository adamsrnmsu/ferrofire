//! Hardware mode in the studio: the read-only check, the run flag, Disarm, and the rule that nothing but an armed page drives a
//! device. Every device here is a fake on 127.0.0.1.

mod common;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use common::fake_labjack::FakeT4;
use ferrofire::model::diagram::{parse, Diagram};
use ferrofire::studio::actions::Bases;
use ferrofire::studio::http::{router, router_with, AppState, Config};
use ferrofire::studio::mcp::{route, StudioMcp};
use ferrofire::studio::run::Runs;
use ferrofire::studio::workspace::Workspace;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use rmcp::ServiceExt;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt as _;

const MS: fn(u64) -> Duration = Duration::from_millis;

/// A `labjack_t4` block `t` on the fake: `t.ain0` into the output `y`, the constant 2.5 into `dac0`.
fn t4(port: u16) -> String {
    format!(
        "version: 2\ndt: 0.02\nblocks:\n  - {{id: t, type: labjack_t4, params: {{endpoint: '127.0.0.1:{port}'}}}}\n  - {{id: v, type: constant, params: {{value: 2.5}}}}\n  - {{id: yy, type: output, params: {{tag: yy, kind: analog}}}}\nwires:\n  - {{from: t.ain0, to: yy.in}}\n  - {{from: v.out, to: t.dac0}}\n"
    )
}

fn dg(y: &str) -> Diagram {
    parse(y).unwrap()
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(MS(5));
    }
}

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-hw-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn state(t: &str, y: &str) -> AppState {
    let d = dir(t);
    let st = AppState {
        ws: Arc::new(Mutex::new(Workspace::open(&d).unwrap())),
        runs: Arc::new(Runs::new(tokio::sync::broadcast::channel(256).0)),
        cfg: Arc::new(Config {
            dir: d,
            token: None,
            hosts: vec![],
            bases: Bases::default().with_host(),
        }),
        range: Default::default(),
        #[cfg(feature = "elastic")]
        tutor: std::sync::Arc::new(ferrofire::studio::tutor::Tutor::new(true, None, None)),
    };
    st.ws.lock().unwrap().create("a", Some(dg(y))).unwrap();
    st
}

async fn call(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let r = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:7654")
        .header("content-type", "application/json");
    let resp = app
        .clone()
        .oneshot(r.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let (p, b) = resp.into_parts();
    let bytes = to_bytes(b, usize::MAX).await.unwrap();
    (
        p.status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn hw_state(st: &AppState) -> Option<String> {
    st.runs.status("a").map(|e| e.hardware.to_string())
}

#[tokio::test]
async fn hardware_check_writes_nothing() {
    let fake = FakeT4::start();
    fake.set_ain(0, 1.5);
    let st = state("check", &t4(fake.port()));
    let app = router(st);
    let (s, v) = call(&app, "POST", "/api/diagrams/a/hardware/check", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let d = &v["devices"][0];
    assert_eq!(d["block"], "t");
    assert_eq!(d["endpoint"], format!("127.0.0.1:{}", fake.port()));
    assert_eq!(d["ok"], true, "{d}");
    assert_eq!(d["watchdog"], false, "the T4 has no watchdog");
    assert_eq!(d["outputs"], json!([{"port": "dac0", "safe": 0.0}]));
    let ain0 = (d["inputs"].as_array().unwrap().iter()).find(|i| i["port"] == "ain0");
    assert_eq!(ain0.unwrap()["value"], 1.5, "{d}");
    assert!(d.get("error").is_none());
    assert!(d.get("note").is_none(), "a Modbus device did answer");
    assert_eq!(fake.writes(), 0, "a check is a read");
    // a device that is not there: not ok, with the reason, and the check itself succeeds
    let gone = FakeT4::start();
    let port = gone.port();
    drop(gone);
    let app = router(state("check-down", &t4(port)));
    let (s, v) = call(&app, "POST", "/api/diagrams/a/hardware/check", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let d = &v["devices"][0];
    assert_eq!(d["ok"], false);
    assert!(!d["error"].as_str().unwrap().is_empty(), "{d}");
    assert_eq!(d["inputs"], json!([]));
    // a diagram that does not load, and one that is not there
    let (s, _) = call(&app, "POST", "/api/diagrams/nope/hardware/check", json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn hardware_check_of_a_diagram_without_hardware_is_empty() {
    let app = router(state(
        "check-none",
        "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n",
    ));
    let (s, v) = call(&app, "POST", "/api/diagrams/a/hardware/check", json!({})).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"devices": []})));
}

async fn mcp(st: AppState) -> RunningService<RoleClient, ()> {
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

async fn tool(c: &RunningService<RoleClient, ()>, name: &'static str, args: Value) -> Value {
    let params = CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone());
    let r = serde_json::to_value(c.call_tool(params).await.unwrap()).unwrap();
    assert_ne!(r["isError"], json!(true), "{name}: {r}");
    serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn mcp_run_never_drives_hardware() {
    let fake = FakeT4::start();
    let st = state("mcp", &t4(fake.port()));
    let c = mcp(st.clone()).await;
    // no tool arms, and run_start has no hardware flag
    let tools = c.list_all_tools().await.unwrap();
    for t in &tools {
        let t = serde_json::to_value(t).unwrap();
        assert!(!t["name"].as_str().unwrap().contains("arm"), "{t}");
        let props = &t["inputSchema"]["properties"];
        assert!(props.get("hardware").is_none(), "{t}");
    }
    // a caller that passes the flag anyway gets a run that never opens a device
    tool(&c, "run_start", json!({"name": "a", "hardware": true})).await;
    tokio::time::sleep(MS(300)).await;
    assert_eq!((fake.accepts(), fake.writes()), (0, 0));
    tool(&c, "run_stop", json!({"name": "a"})).await;
    tool(&c, "run_start", json!({"name": "a", "publish_ms": 50})).await;
    tokio::time::sleep(MS(400)).await;
    let v = tool(&c, "run_status", json!({"name": "a"})).await;
    assert_eq!(v["hardware"], "off", "{v}");
    assert_eq!(
        (fake.accepts(), fake.writes()),
        (0, 0),
        "nothing opened a socket"
    );
    tool(&c, "run_stop", json!({"name": "a"})).await;
    // the same diagram from the page, armed: the device is connected and written
    let app = router_with(st.clone(), route(st.clone()));
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    wait("DAC0 written", || fake.dac(0) == 2.5);
    assert!(fake.accepts() >= 1);
    assert_eq!(hw_state(&st).as_deref(), Some("armed"));
    let (s, _) = call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn a_run_without_the_flag_opens_nothing() {
    let fake = FakeT4::start();
    let st = state("noflag", &t4(fake.port()));
    let app = router(st.clone());
    for body in [json!({}), json!({"hardware": false})] {
        let (s, v) = call(&app, "POST", "/api/diagrams/a/run", body).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        tokio::time::sleep(MS(300)).await;
        assert_eq!(hw_state(&st).as_deref(), Some("off"));
        call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
    }
    assert_eq!((fake.accepts(), fake.writes()), (0, 0));
}

/// The clock of a run on hardware cannot be changed: not its speed, no pause, no step, no way back.
async fn real_time_only(app: &Router, st: &AppState) {
    for (path, b) in [
        ("clock", json!({"speed": 2})),
        ("clock", json!({"paused": true})),
        ("clock", json!({"step": true})),
        ("look", json!({"t": 0})),
        ("back", json!({"t": 0})),
    ] {
        let u = format!("/api/diagrams/a/run/{path}");
        let (s, v) = call(app, "POST", &u, b).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
        assert!(v["error"].as_str().unwrap().contains("real time"), "{v}");
    }
    let c = st.runs.status("a").unwrap().clock;
    assert!((c.speed, c.paused, c.from) == (1.0, false, None) && c.locked.is_some());
}

#[tokio::test]
async fn disarm_sets_safe_values() {
    let fake = FakeT4::start();
    let st = state("disarm", &t4(fake.port()));
    let app = router(st.clone());
    let (s, _) = call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    assert_eq!(hw_state(&st).as_deref(), Some("armed"));
    real_time_only(&app, &st).await;
    let (s, v) = call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    assert_eq!((s, &v), (StatusCode::OK, &json!({})));
    assert_eq!(fake.dac(0), 0.0, "safe, by the time Disarm answered");
    assert_eq!(hw_state(&st).as_deref(), Some("disarmed"));
    real_time_only(&app, &st).await;
    let writes = fake.writes();
    tokio::time::sleep(MS(600)).await;
    assert_eq!(fake.writes(), writes, "no further writes");
    assert_eq!(hw_state(&st).as_deref(), Some("disarmed"));
    // the run goes on reading
    fake.set_ain(0, 3.25);
    wait("the input", || {
        st.runs.status("a").is_some_and(|e| e.values["yy"] == 3.25)
    });
    // disarming again, or a run that is not there
    let (s, _) = call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
    assert_eq!(fake.dac(0), 0.0);
    let (s, _) = call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stopping_a_run_sets_safe_values() {
    let fake = FakeT4::start();
    let st = state("stop", &t4(fake.port()));
    let app = router(st.clone());
    call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    let (s, _) = call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(fake.dac(0), 0.0, "safe, by the time the stop answered");
}

#[tokio::test]
async fn an_armed_run_takes_no_new_force_and_always_a_release() {
    let fake = FakeT4::start();
    // a plc with one bit no rung writes, and a user's own tag that only looks like a force flag
    let y = t4(fake.port()).replace(
        "blocks:\n",
        "programs:\n  p:\n    vars: [{name: m, type: BOOL}]\n    rungs: []\nblocks:\n  - {id: plc1, type: plc, params: {program: p}}\n  - {id: u, type: input, params: {tag: a.force.b, kind: binary, default: 0}}\n",
    );
    let st = state("force", &y);
    let app = router(st.clone());
    let writes = "/api/diagrams/a/run/writes";
    let w = |t: &str, v: u8| json!({"tag": t, "value": v});
    let force =
        json!({"writes": [w("plc1.force.m", 1), w("plc1.forceval.m", 1), w("a.force.b", 1)]});
    let m = |st: &AppState| st.runs.status("a").map(|e| e.ladder["plc1.m"]);
    let (s, v) = call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let refusal = "`plc1.force.m`: the run drives hardware, disarm it before you force a variable";
    let want = json!({"refused": [{"tag": "plc1.force.m", "reason": refusal}]});
    let (s, v) = call(&app, "POST", writes, force.clone()).await;
    assert_eq!((s, &v), (StatusCode::OK, &want));
    // the MCP write goes the same way
    let c = mcp(st.clone()).await;
    let args = json!({"name": "a", "writes": [w("plc1.force.m", 1)]});
    assert_eq!(tool(&c, "run_write", args).await, want);
    tokio::time::sleep(MS(300)).await;
    assert_eq!(m(&st), Some(0.0));
    let release = json!({"writes": [w("plc1.force.m", 0)]});
    let (_, v) = call(&app, "POST", writes, release.clone()).await;
    assert_eq!(v, json!({"refused": []}));
    // disarmed, the force is taken
    call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    let (_, v) = call(&app, "POST", writes, force).await;
    assert_eq!(v, json!({"refused": []}));
    wait("m forced", || m(&st) == Some(1.0));
    call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
}

#[tokio::test]
async fn disarm_leaves_a_run_without_hardware_alone() {
    let st = state("nohw", "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n");
    let app = router(st.clone());
    // a run with no hardware blocks is never armed, whatever the page asked for
    call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    assert_eq!(hw_state(&st).as_deref(), Some("off"));
    let (s, _) = call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(hw_state(&st).as_deref(), Some("off"));
    call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
}

#[tokio::test]
async fn the_live_connection_closing_disarms() {
    let fake = FakeT4::start();
    let st = state("reload", &t4(fake.port()));
    let app = router(st.clone());
    call(
        &app,
        "POST",
        "/api/diagrams/a/run",
        json!({"hardware": true}),
    )
    .await;
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    // a page connects to the event stream and goes away
    let r = Request::builder()
        .uri("/api/events")
        .header("host", "127.0.0.1:7654")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(r).await.unwrap();
    assert_eq!(
        hw_state(&st).as_deref(),
        Some("armed"),
        "an open page keeps it armed"
    );
    drop(resp);
    wait("the disarm", || {
        hw_state(&st).as_deref() == Some("disarmed")
    });
    wait("safe values", || fake.dac(0) == 0.0);
    call(&app, "DELETE", "/api/diagrams/a/run", json!({})).await;
}

/// A device that stops answering: Disarm returns, the run says `disarming` (not `disarmed`) until the safe values are written.
#[test]
fn disarm_against_a_device_that_is_down_says_disarming_until_it_is_back() {
    let fake = FakeT4::start();
    let runs = Runs::new(tokio::sync::broadcast::channel(256).0);
    let d = std::env::temp_dir();
    runs.start("a", &dg(&t4(fake.port())), 1, &d, MS(50), true, || true)
        .unwrap();
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    fake.silent(true);
    runs.disarm("a").unwrap();
    assert_eq!(runs.status("a").unwrap().hardware, "disarming");
    assert_eq!(fake.dac(0), 2.5, "not written yet");
    fake.silent(false);
    wait("disarmed", || {
        runs.status("a").unwrap().hardware == "disarmed"
    });
    assert_eq!(fake.dac(0), 0.0);
    runs.stop("a", "stopped").unwrap();
}

/// Disarm does not wait for the next step: a run whose `dt` is 5 s answers at once, with or without hardware.
#[test]
fn disarm_is_prompt_whatever_dt_is() {
    let fake = FakeT4::start();
    let slow = t4(fake.port()).replace("dt: 0.02", "dt: 5");
    let runs = Runs::new(tokio::sync::broadcast::channel(256).0);
    let d = std::env::temp_dir();
    let quick = Duration::from_millis(50);
    runs.start("a", &dg(&slow), 1, &d, quick, true, || true)
        .unwrap();
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    let t = Instant::now();
    runs.disarm("a").unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(fake.dac(0), 0.0);
    assert_eq!(runs.status("a").unwrap().hardware, "disarmed");
    runs.stop("a", "stopped").unwrap();
    let plain = "version: 2\ndt: 5\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n";
    runs.start("b", &dg(plain), 1, &d, quick, false, || true)
        .unwrap();
    let t = Instant::now();
    runs.disarm("b").unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    runs.stop("b", "stopped").unwrap();
}

/// POST `body` to the studio at `port`; returns the status line.
fn post(port: u16, path: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).unwrap();
    r.lines().next().unwrap_or("").to_string()
}

#[test]
fn a_stop_signal_to_the_studio_sets_safe_values() {
    for sig in [libc::SIGTERM, libc::SIGINT] {
        let fake = FakeT4::start();
        let d = dir(&format!("sig{sig}"));
        std::fs::write(d.join("a.yaml"), t4(fake.port())).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
            .args(["studio", "--dir"])
            .arg(&d)
            .args(["--listen", &format!("127.0.0.1:{port}")])
            .spawn()
            .unwrap();
        wait("the studio", || {
            std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
        let line = post(port, "/api/diagrams/a/run", r#"{"hardware": true}"#);
        assert!(line.contains("200"), "{line}");
        wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
        unsafe { libc::kill(child.id() as i32, sig) };
        let end = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < end,
                "the studio did not exit on signal {sig}"
            );
            std::thread::sleep(MS(10));
        }
        assert_eq!(
            fake.dac(0),
            0.0,
            "safe once the studio has exited (signal {sig})"
        );
    }
}

/// A second signal while the studio waits for a silent device ends it at once, with 130.
#[test]
fn a_second_signal_ends_a_studio_that_waits_for_a_silent_device() {
    let fake = FakeT4::start();
    let d = dir("sig2");
    std::fs::write(d.join("a.yaml"), t4(fake.port())).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["studio", "--dir"])
        .arg(&d)
        .args(["--listen", &format!("127.0.0.1:{port}")])
        .spawn()
        .unwrap();
    wait("the studio", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let line = post(port, "/api/diagrams/a/run", r#"{"hardware": true}"#);
    assert!(line.contains("200"), "{line}");
    wait("DAC0 at 2.5", || fake.dac(0) == 2.5);
    fake.silent(true);
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    // the silent device holds the stop for its 200 ms timeout: a short wait, so a slow runner cannot outlast it
    std::thread::sleep(MS(30));
    assert!(child.try_wait().unwrap().is_none(), "still waiting");
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    let end = Instant::now() + Duration::from_secs(2);
    let code = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s.code();
        }
        assert!(
            Instant::now() < end,
            "a second signal did not end the studio"
        );
        std::thread::sleep(MS(10));
    };
    assert_eq!(code, Some(130));
}

#[tokio::test]
async fn apply_waits_for_disarm_and_keeps_each_device() {
    let (fake, other) = (FakeT4::start(), FakeT4::start());
    let y = format!(
        "{}  - {{id: t2, type: labjack_t4, params: {{endpoint: '127.0.0.1:{}'}}}}\n  - {{id: zz, type: output, params: {{tag: zz, kind: analog}}}}\nwires:\n  - {{from: t.ain0, to: yy.in}}\n  - {{from: v.out, to: t.dac0}}\n  - {{from: t2.ain0, to: zz.in}}\n",
        t4(fake.port()).split("wires:").next().unwrap(),
        other.port()
    );
    let st = state("apply", &y);
    let app = router(st.clone());
    let start = json!({"hardware": true});
    call(&app, "POST", "/api/diagrams/a/run", start).await;
    wait("the output", || fake.dac(0) == 2.5);
    let apply = "/api/diagrams/a/run/apply";
    let (s, v) = call(&app, "POST", apply, json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(
        v["error"],
        "the run drives hardware: disarm it before you apply"
    );
    call(&app, "POST", "/api/diagrams/a/run/disarm", json!({})).await;
    let (s, v) = call(&app, "POST", apply, json!({})).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"rev": 1})));
    // the same devices are still read, each into its own points, and still not driven
    fake.set_ain(0, 1.5);
    other.set_ain(0, 3.5);
    wait("the inputs", || {
        let now = st.runs.status("a").unwrap().values;
        (now["yy"], now["zz"]) == (1.5, 3.5)
    });
    assert_eq!(fake.dac(0), 0.0);
    st.runs.stop("a", "stopped").unwrap();
}
