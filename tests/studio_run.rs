//! The live run: `Runs` driven directly, with a broadcast receiver standing in for the event stream.

use ferrofire::model::diagram::{parse, Diagram};
use ferrofire::studio::actions::Source;
use ferrofire::studio::run::{
    check_tag_count, guarded, publish_interval, watch_deleted, RunError, RunEvent, Runs, SetClock,
};
use ferrofire::studio::workspace::{Event, EventKind, Kind};
use ferrofire::studio::{state, StudioArgs};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const CONST: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n";
const INV: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i, default: 1}}\n  - {id: e, type: expression, params: {expr: 'if(in1 == 0, 1 / in1, in1)', n: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: e.in1}\n  - {from: e.out, to: o.in}\n";

fn dg(y: &str) -> Diagram {
    parse(y).unwrap()
}

fn ieee9() -> (Diagram, PathBuf) {
    let m = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    (
        dg(&std::fs::read_to_string(m.join("ieee9.yaml")).unwrap()),
        m,
    )
}

fn runs() -> (Arc<Runs>, broadcast::Receiver<RunEvent>) {
    let (tx, rx) = broadcast::channel(4096);
    (Arc::new(Runs::new(tx)), rx)
}

fn pub100() -> Duration {
    Duration::from_millis(100)
}

fn nap(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s));
}

fn drain(rx: &mut broadcast::Receiver<RunEvent>) -> Vec<RunEvent> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn dot() -> PathBuf {
    PathBuf::from(".")
}

#[test]
fn run_steps_in_real_time() {
    let (r, mut rx) = runs();
    r.start("a", &dg(CONST), 7, &dot(), pub100(), false, || true)
        .unwrap();
    nap(1.0);
    let evs = drain(&mut rx);
    assert!(evs.len() >= 8, "{} events", evs.len());
    let last = r.status("a").unwrap();
    // 1e-9 absorbs float accumulation only (12 steps of 0.1 sum to 1.2000000000000002); the 0.8..1.2 s window is unchanged.
    assert!((0.8..=1.2 + 1e-9).contains(&last.t), "t = {}", last.t);
    assert_eq!((last.name.as_str(), last.rev), ("a", 7));
    assert_eq!(last.stopped, None);
    assert_eq!(last.values["o"], 1.0);
    assert_eq!(last.ports["c.out"], 1.0);
    assert!(!last.ports.contains_key("o.in"), "only output ports");
    assert!(evs.iter().all(|e| e.stopped.is_none()));
    assert!(evs.windows(2).all(|w| w[1].t > w[0].t), "t only moves on");
    assert_eq!(r.list(), ["a"]);
    r.stop("a", "stopped").unwrap();
}

#[test]
fn publish_every_rounds_to_whole_steps() {
    let (r, mut rx) = runs();
    // dt 0.1 and a 500 ms publish: one event per 5 steps, 0.5 s of simulated time apart
    r.start(
        "a",
        &dg(CONST),
        1,
        &dot(),
        Duration::from_millis(500),
        false,
        || true,
    )
    .unwrap();
    nap(1.3);
    let ts: Vec<f64> = drain(&mut rx).iter().map(|e| e.t).collect();
    assert!((2..=4).contains(&ts.len()), "{ts:?}");
    assert!(
        ts.windows(2).all(|w| (w[1] - w[0] - 0.5).abs() < 1e-9),
        "{ts:?}"
    );
    r.stop("a", "stopped").unwrap();
}

#[test]
fn publish_interval_defaults_and_clamps() {
    assert_eq!(publish_interval(None), Duration::from_millis(100));
    assert_eq!(publish_interval(Some(10)), Duration::from_millis(50));
    assert_eq!(publish_interval(Some(50)), Duration::from_millis(50));
    assert_eq!(publish_interval(Some(300)), Duration::from_millis(300));
    assert_eq!(publish_interval(Some(1000)), Duration::from_millis(1000));
    assert_eq!(publish_interval(Some(9999)), Duration::from_millis(1000));
}

#[test]
fn run_trips_a_breaker() {
    let (d, m) = ieee9();
    let (r, mut rx) = runs();
    let tags = r.start("g", &d, 1, &m, pub100(), false, || true).unwrap();
    assert!(tags
        .iter()
        .any(|t| t.tag == "branch-1_3-6.active" && t.writable));
    nap(0.3);
    let w = [("branch-1_3-6.active".to_string(), json!(false))];
    assert!(r.write("g", &w).unwrap().is_empty());
    let t0 = Instant::now();
    let mut dipped = false;
    while !dipped && t0.elapsed() < Duration::from_secs(2) {
        nap(0.1);
        dipped = drain(&mut rx).iter().any(|e| e.values["freq.hz"] < 59.9);
    }
    assert!(dipped, "the frequency never fell");
    let before = drain(&mut rx).len();
    nap(0.3);
    assert!(before + drain(&mut rx).len() > 0, "still stepping");
    r.stop("g", "stopped").unwrap();
}

#[test]
fn run_writes_are_checked_one_by_one() {
    let (d, m) = ieee9();
    let (r, _rx) = runs();
    r.start("g", &d, 1, &m, pub100(), false, || true).unwrap();
    let w = [
        ("freq.hz", json!(1)),
        ("branch-1_3-6.active", json!(2)),
        ("nope", json!(1)),
        ("branch-1_3-6.active", json!(false)),
        ("branch-1_3-6.active", json!("x")),
    ]
    .map(|(t, v)| (t.to_string(), v));
    let refused = r.write("g", &w).unwrap();
    let tags: Vec<&str> = refused.iter().map(|x| x.tag.as_str()).collect();
    assert_eq!(
        tags,
        [
            "freq.hz",
            "branch-1_3-6.active",
            "nope",
            "branch-1_3-6.active"
        ]
    );
    assert!(refused.iter().all(|x| !x.reason.is_empty()));
    assert!(
        refused[1].reason.contains("not true/false/0/1"),
        "{:?}",
        refused[1]
    );
    assert!(
        refused[3].reason.contains("number or a bool"),
        "{:?}",
        refused[3]
    );
    let t = r.status("g").unwrap().t;
    nap(0.5);
    assert!(r.status("g").unwrap().t > t + 0.3, "the run keeps stepping");
    r.stop("g", "stopped").unwrap();
    assert_eq!(r.write("g", &w).unwrap_err(), RunError::NotRunning);
}

#[test]
fn analog_writes_respect_the_limits_and_binary_takes_numbers() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: b, type: input, params: {tag: b, kind: binary}}\n  - {id: o, type: output, params: {tag: o}}\n  - {id: p, type: output, params: {tag: p, kind: binary}}\nwires:\n  - {from: i.out, to: o.in}\n  - {from: b.out, to: p.in}\n";
    let (r, _rx) = runs();
    r.start("a", &dg(y), 1, &dot(), pub100(), false, || true)
        .unwrap();
    let w = |t: &str, v: serde_json::Value| vec![(t.to_string(), v)];
    for (t, v, ok) in [
        ("i", json!(0), true),
        ("i", json!(10), true),
        ("i", json!(-0.5), false),
        ("i", json!(10.5), false),
        ("i", json!(true), false),
        ("b", json!(1), true),
        ("b", json!(0), true),
        ("b", json!(true), true),
        ("b", json!(0.5), false),
        ("b", json!(null), false),
    ] {
        assert_eq!(
            r.write("a", &w(t, v.clone())).unwrap().is_empty(),
            ok,
            "{t}={v}"
        );
    }
    r.write("a", &w("i", json!(7))).unwrap();
    r.write("a", &w("b", json!(true))).unwrap();
    nap(0.35);
    let s = r.status("a").unwrap();
    assert_eq!((s.values["o"], s.values["p"]), (7.0, 1.0));
    assert_eq!(s.ports["i.out"], 7.0, "an input block's port is its tag");
    r.stop("a", "stopped").unwrap();
}

#[test]
fn one_run_per_diagram_and_at_most_four() {
    let (r, _rx) = runs();
    let d = dg(CONST);
    for n in ["a", "b", "c", "d"] {
        r.start(n, &d, 1, &dot(), pub100(), false, || true).unwrap();
    }
    assert_eq!(
        r.start("a", &d, 1, &dot(), pub100(), false, || true)
            .unwrap_err(),
        RunError::AlreadyRunning
    );
    assert_eq!(
        r.start("e", &d, 1, &dot(), pub100(), false, || true)
            .unwrap_err(),
        RunError::TooMany
    );
    assert_eq!(r.list(), ["a", "b", "c", "d"]);
    r.stop("b", "stopped").unwrap();
    r.start("e", &d, 1, &dot(), pub100(), false, || true)
        .unwrap();
    assert_eq!(r.list(), ["a", "c", "d", "e"]);
    for n in r.list() {
        r.stop(&n, "stopped").unwrap();
    }
    assert!(r.list().is_empty());
}

#[test]
fn run_survives_without_subscribers() {
    let (r, rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    drop(rx);
    nap(0.2);
    let t = r.status("a").unwrap().t;
    let end = Instant::now() + Duration::from_secs(5);
    while r.status("a").unwrap().t <= t + 0.3 {
        assert!(Instant::now() < end, "the run stands still");
        nap(0.05);
    }
    r.stop("a", "stopped").unwrap();
}

#[test]
fn stop_sends_a_final_event() {
    let (r, mut rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.35);
    r.stop("a", "stopped").unwrap();
    let evs = drain(&mut rx);
    let (last, rest) = evs.split_last().unwrap();
    assert_eq!(last.stopped.as_deref(), Some("stopped"));
    assert!(rest.iter().all(|e| e.stopped.is_none()));
    assert!(last.t >= 0.2, "the final event keeps the last values");
    assert!(r.status("a").is_none());
    assert_eq!(r.stop("a", "stopped").unwrap_err(), RunError::NotRunning);
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .expect("a stopped run can start again");
    r.stop("a", "stopped").unwrap();
}

#[test]
fn stop_is_prompt_even_with_a_slow_dt() {
    let y = CONST.replace("dt: 0.1", "dt: 30");
    let (r, _rx) = runs();
    r.start("a", &dg(&y), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.1);
    let t0 = Instant::now();
    r.stop("a", "stopped").unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
}

#[test]
fn stop_reason_is_passed_on() {
    let (r, mut rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    r.stop("a", "deleted").unwrap();
    assert_eq!(
        drain(&mut rx).last().unwrap().stopped.as_deref(),
        Some("deleted")
    );
}

#[test]
fn a_diagram_that_does_not_load_is_refused() {
    let (r, _rx) = runs();
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    match r
        .start("a", &dg(y), 1, &dot(), pub100(), false, || true)
        .unwrap_err()
    {
        RunError::Load(i) => assert_eq!(i.block.as_deref(), Some("g")),
        e => panic!("{e:?}"),
    }
    assert!(r.list().is_empty());
}

#[test]
fn a_non_finite_value_ends_the_run_with_an_error() {
    let (r, mut rx) = runs();
    r.start("a", &dg(INV), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.25);
    assert!(r.write("a", &[("i".into(), json!(0))]).unwrap().is_empty());
    let t0 = Instant::now();
    while r.status("a").is_some() && t0.elapsed() < Duration::from_secs(3) {
        nap(0.05);
    }
    assert!(r.status("a").is_none(), "the run ended");
    let evs = drain(&mut rx);
    let stopped = evs.last().unwrap().stopped.clone().unwrap();
    assert!(stopped.starts_with("error: "), "{stopped}");
    assert!(stopped.contains("not finite"), "{stopped}");
    assert!(r.list().is_empty());
}

#[test]
fn guarded_turns_a_panic_into_text() {
    assert_eq!(guarded(|| 5), Ok(5));
    assert_eq!(
        guarded(|| -> i32 { panic!("boom") }),
        Err("boom".to_string())
    );
    let n = 3;
    assert_eq!(
        guarded(|| -> i32 { panic!("no {n}") }),
        Err("no 3".to_string())
    );
    assert_eq!(
        guarded(|| -> i32 { std::panic::panic_any(7u8) }),
        Err("panicked".to_string())
    );
}

#[test]
fn step_time_and_overruns_are_reported() {
    // a model whose step costs more than its dt: every step misses its deadline
    let y = CONST.replace("dt: 0.1", "dt: 0.0001\nsubsteps: 400000");
    let (r, _rx) = runs();
    r.start(
        "a",
        &dg(&y),
        1,
        &dot(),
        Duration::from_millis(50),
        false,
        || true,
    )
    .unwrap();
    // the first status comes after 500 steps (50 ms of model time); wait for it, since a coverage build on a slow runner
    // takes well over the 1.5 s this used to nap
    let end = Instant::now() + Duration::from_secs(10);
    let s = loop {
        let s = r.status("a").unwrap();
        if s.t > 0.0 || Instant::now() > end {
            break s;
        }
        nap(0.05);
    };
    assert!(s.overruns >= 1, "{s:?}");
    assert!(s.step_ms > 0.1, "{s:?}");
    r.stop("a", "stopped").unwrap();
    // an easy model never does
    let (r, _rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.6);
    let s = r.status("a").unwrap();
    assert_eq!(s.overruns, 0, "{s:?}");
    assert!(s.step_ms < 50.0, "{s:?}");
    r.stop("a", "stopped").unwrap();
}

fn args(dir: &std::path::Path) -> StudioArgs {
    StudioArgs {
        dir: dir.to_path_buf(),
        listen: "127.0.0.1:0".parse().unwrap(),
        token: None,
        base_x86_64: None,
        base_aarch64: None,
        mcp_stdio: false,
        range: None,
        range_allow_loopback: false,
        range_connect: false,
        sub: None,
    }
}

#[test]
fn deleting_a_diagram_stops_its_run() {
    let d = std::env::temp_dir().join(format!("ff-run-{}-del", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let st = state(&args(&d)).unwrap();
    let mut rx = st.runs.subscribe();
    for n in ["a", "b"] {
        let rev = st.ws.lock().unwrap().create(n, Some(dg(CONST))).unwrap();
        st.runs
            .start(n, &dg(CONST), rev, &d, pub100(), false, || true)
            .unwrap();
    }
    nap(0.2);
    st.ws.lock().unwrap().delete("a").unwrap();
    let t0 = Instant::now();
    let mut finals: Vec<RunEvent> = Vec::new();
    while finals.is_empty() && t0.elapsed() < Duration::from_secs(3) {
        finals.extend(drain(&mut rx).into_iter().filter(|e| e.stopped.is_some()));
        nap(0.02);
    }
    assert!(st.runs.status("a").is_none());
    assert_eq!(finals.len(), 1);
    assert_eq!(
        (finals[0].name.as_str(), finals[0].stopped.as_deref()),
        ("a", Some("deleted"))
    );
    assert!(
        st.runs.status("b").is_some(),
        "another diagram's run goes on"
    );
    st.runs.stop("b", "stopped").unwrap();
}

fn change(name: &str, kind: EventKind) -> Event {
    Event {
        name: name.into(),
        rev: 1,
        kind,
        form: Kind::Diagram,
        diagram: None,
        ports: None,
        error: None,
        text: None,
        dt: None,
    }
}

#[test]
fn a_lagging_watcher_checks_which_diagrams_still_exist() {
    let (r, _rx) = runs();
    for n in ["gone", "kept"] {
        r.start(n, &dg(CONST), 1, &dot(), pub100(), false, || true)
            .unwrap();
    }
    let (tx, ev) = broadcast::channel(2);
    for _ in 0..6 {
        tx.send(change("x", EventKind::Changed)).unwrap();
    }
    let rr = r.clone();
    let w = std::thread::spawn(move || watch_deleted(ev, rr, |n| n != "gone"));
    drop(tx); // the stream closing ends the watcher
    w.join().unwrap();
    assert_eq!(r.list(), ["kept"]);
    r.stop("kept", "stopped").unwrap();
}

#[test]
fn a_change_event_does_not_stop_a_run() {
    let (r, _rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    let (tx, ev) = broadcast::channel(8);
    tx.send(change("a", EventKind::Changed)).unwrap();
    tx.send(change("a", EventKind::Error)).unwrap();
    drop(tx);
    watch_deleted(ev, r.clone(), |_| false);
    assert_eq!(r.list(), ["a"]);
    r.stop("a", "stopped").unwrap();
}

#[test]
fn a_diagram_deleted_while_starting_leaves_no_run() {
    let (r, mut rx) = runs();
    let e = r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || false);
    assert_eq!(e.unwrap_err(), RunError::Gone);
    assert!(r.list().is_empty());
    assert!(r.status("a").is_none());
    let last = drain(&mut rx).pop().unwrap();
    assert_eq!(last.stopped.as_deref(), Some("deleted"));
}

#[test]
fn refuses_a_model_over_50000_tags() {
    assert_eq!(check_tag_count(50_000), Ok(()));
    let RunError::Refused(m) = check_tag_count(50_001).unwrap_err() else {
        panic!("not refused")
    };
    assert!(
        m.contains("ferrofire run") && m.contains("ferrofire top") && m.contains("50001"),
        "{m}"
    );
    assert_eq!(check_tag_count(0), Ok(()));
}

#[test]
fn a_run_only_model_runs() {
    use ferrofire::studio::actions::Source;
    let (r, _rx) = runs();
    let m = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    let text = std::fs::read_to_string(m.join("waterway.yaml")).unwrap();
    let src = Source::Model {
        name: "w".into(),
        text,
    };
    let tags = r.start("w", src, 1, &m, pub100(), false, || true).unwrap();
    assert!(tags.iter().any(|t| t.tag == "boat.location"));
    nap(0.5);
    assert!(r.status("w").unwrap().ports.is_empty());
    r.stop("w", "stopped").unwrap();
    // a model that does not load names the problem
    let bad = Source::Model {
        name: "w".into(),
        text: "version: 1\ndt: 0.1\nbogus: 1\n".into(),
    };
    assert!(matches!(
        r.start("w", bad, 1, &m, pub100(), false, || true),
        Err(RunError::Load(_))
    ));
}

#[test]
fn run_event_carries_ladder_map() {
    let (r, _rx) = runs();
    let m = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    let d = dg(&std::fs::read_to_string(m.join("tank-start-stop.yaml")).unwrap());
    r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    nap(0.3);
    let l = r.status("t").unwrap().ladder;
    for k in [
        "plc1.start",
        "plc1.stop",
        "plc1.high",
        "plc1.motor",
        "plc1.alarm",
        "plc1.t1.Q",
        "plc1.t1.ET",
        "plc1.pw.r0.0",
        "plc1.pw.r0.0.0.0",
        "plc1.pw.r0.0.1.0",
        "plc1.pw.r0.1",
        "plc1.pw.r0.2",
        "plc1.pw.r1.0",
        "plc1.pw.r1.1",
        "plc1.pw.r1.2",
    ] {
        assert!(l.contains_key(k), "{k} missing from {l:?}");
    }
    assert_eq!(l.len(), 15, "{l:?}");
    r.stop("t", "stopped").unwrap();
}

#[test]
fn run_event_without_plc_has_no_ladder_key() {
    let (r, _rx) = runs();
    r.start("a", &dg(CONST), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.2);
    let ev = r.status("a").unwrap();
    assert!(ev.ladder.is_empty());
    let j = serde_json::to_value(&ev).unwrap();
    assert!(j.get("ladder").is_none(), "{j}");
    assert!(j.get("ports").is_some());
    r.stop("a", "stopped").unwrap();
}

/// Counter keys (`Q`, `CV`) and one prefix per plc block: two blocks running the same program publish apart.
#[test]
fn ladder_map_has_counter_keys_and_one_prefix_per_block() {
    let y = "version: 2\ndt: 0.1\nprograms:
  p:
    vars: [{name: x, address: '%IX0.0', type: BOOL}, {name: q, address: '%QX0.0', type: BOOL}]
    rungs: [[{contact: x}, {counter: CTU, instance: c1, preset: 3}, {coil: q}]]
blocks:
  - {id: k, type: constant, params: {value: 1}}
  - {id: plc1, type: plc, params: {program: p}}
  - {id: plc2, type: plc, params: {program: p}}
  - {id: o, type: output, params: {tag: o}}
wires:
  - {from: k.out, to: plc1.x}
  - {from: k.out, to: plc2.x}
  - {from: plc1.q, to: o.in}
";
    let (r, _rx) = runs();
    r.start("c", &dg(y), 1, &dot(), pub100(), false, || true)
        .unwrap();
    nap(0.3);
    let l = r.status("c").unwrap().ladder;
    for p in ["plc1", "plc2"] {
        for k in ["x", "q", "c1.Q", "c1.CV", "pw.r0.0", "pw.r0.1", "pw.r0.2"] {
            assert!(
                l.contains_key(&format!("{p}.{k}")),
                "{p}.{k} missing from {l:?}"
            );
        }
    }
    assert_eq!(l.len(), 14, "{l:?}");
    r.stop("c", "stopped").unwrap();
}

fn tank() -> (Diagram, PathBuf) {
    let m = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    (
        dg(&std::fs::read_to_string(m.join("tank-start-stop.yaml")).unwrap()),
        m,
    )
}

#[test]
fn tags_list_gains_two_per_variable() {
    let (d, m) = tank();
    let (r, _rx) = runs();
    let tags = r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    let f: Vec<_> = tags.iter().filter(|t| t.tag.contains(".force")).collect();
    // start, stop, high, motor and alarm
    assert_eq!(f.len(), 10, "{f:?}");
    assert!(f.iter().all(|t| t.writable && t.refused.is_none()));
    assert!(f
        .iter()
        .any(|t| t.tag == "plc1.force.start" && t.kind == "binary"));
    assert!(f
        .iter()
        .any(|t| t.tag == "plc1.forceval.start" && t.kind == "analog"));
    r.stop("t", "stopped").unwrap();
    // the plain tags list (no run) has none
    assert!(!ferrofire::studio::actions::tags(&d, &m)
        .unwrap()
        .iter()
        .any(|t| t.tag.contains(".force")));
}

#[test]
fn run_writes_accept_force_tags() {
    let (d, m) = tank();
    let (r, _rx) = runs();
    r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    let w = |t: &str, v| (t.to_string(), v);
    let refused = r
        .write(
            "t",
            &[
                w("plc1.force.start", json!(1)),
                w("plc1.forceval.start", json!(1)),
                w("plc1.force.t1", json!(1)),
            ],
        )
        .unwrap();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].tag, "plc1.force.t1");
    assert!(!refused[0].reason.is_empty());
    r.stop("t", "stopped").unwrap();
}

const SENSOR: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 5}}\n  - {id: s, type: sensor, params: {min: 0, max: 100}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: s.in}\n  - {from: s.out, to: o.in}\n";

#[test]
fn a_run_write_accepts_a_mode_name_and_lists_the_modes_when_it_refuses() {
    let (r, mut rx) = runs();
    r.start("a", &dg(SENSOR), 1, &dot(), pub100(), false, || true)
        .unwrap();
    let w = [("s.fault".to_string(), json!("fail_high"))];
    assert!(r.write("a", &w).unwrap().is_empty());
    nap(0.5);
    assert_eq!(drain(&mut rx).last().unwrap().values["o"], 100.0);
    let w = [("s.fault".to_string(), json!("jam"))];
    let refused = r.write("a", &w).unwrap();
    assert!(
        refused[0]
            .reason
            .contains("ok, stuck, fail_high, fail_low, drift"),
        "{:?}",
        refused[0]
    );
    // a bad number and a bad type list the modes too
    for bad in [json!(9), json!(-1), json!(true), json!(null), json!([1])] {
        let w = [("s.fault".to_string(), bad.clone())];
        let refused = r.write("a", &w).unwrap();
        assert!(
            refused[0]
                .reason
                .contains("ok, stuck, fail_high, fail_low, drift"),
            "{bad}: {:?}",
            refused[0]
        );
    }
    r.stop("a", "stopped").unwrap();
}

/// The tank example with its program replaced by `f` of it.
fn tank_edited(f: impl FnOnce(&mut Diagram)) -> (Diagram, Diagram, PathBuf) {
    let (d, m) = tank();
    let mut e = d.clone();
    f(&mut e);
    (d, e, m)
}

/// Adds a variable `lamp2` (`%QX0.7`) and a rung that lights it, as the editor would.
fn add_lamp(d: &mut Diagram) {
    let p = d.programs.values_mut().next().unwrap();
    let var = json!({"name": "lamp2", "address": "%QX0.7", "type": "BOOL"});
    p.vars.push(serde_json::from_value(var).unwrap());
    let rung = json!([{"contact": "lamp2", "nc": true}, {"coil": "lamp2"}]);
    p.rungs.push(serde_json::from_value(rung).unwrap());
}

/// The run's state 0.3 simulated seconds from now, however late a busy machine runs it.
fn newest(r: &Runs, name: &str) -> RunEvent {
    let from = r.status(name).unwrap().t;
    for _ in 0..500 {
        nap(0.02);
        let e = r.status(name).unwrap();
        if e.t >= from + 0.3 {
            return e;
        }
    }
    panic!("run `{name}` stands still at {from} s");
}

#[test]
fn apply_swaps_the_programs_of_a_live_run() {
    let (d, mut e, m) = tank_edited(add_lamp);
    let (r, _rx) = runs();
    r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    let w = [("start".to_string(), json!(1))];
    assert!(r.write("t", &w).unwrap().is_empty());
    let before = newest(&r, "t");
    assert_eq!(before.ladder["plc1.motor"], 1.0);
    let force = [("plc1.force.lamp2".to_string(), json!(0))];
    assert_eq!(r.write("t", &force).unwrap().len(), 1, "not a tag yet");
    // a moved block does not count as a change
    e.blocks[0].at = Some([999.0, 999.0]);
    r.apply("t", Source::Diagram(e), 2, &m).unwrap();
    let after = newest(&r, "t");
    assert_eq!((before.rev, after.rev), (1, 2));
    assert_eq!(after.ladder["plc1.lamp2"], 1.0, "the new rung acts");
    assert_eq!(after.ladder["plc1.motor"], 1.0);
    assert!(after.t > before.t);
    assert!(r.write("t", &force).unwrap().is_empty(), "the tags follow");
    // an apply that read the diagram before that save, and got here after it
    let late = r.apply("t", Source::Diagram(d), 1, &m).unwrap_err();
    assert_eq!(late, RunError::Refused("the run has newer logic".into()));
    assert_eq!(newest(&r, "t").rev, 2);
    r.stop("t", "stopped").unwrap();
}

#[test]
fn an_apply_to_a_run_that_stops_gives_up_at_once() {
    let (d, m) = tank();
    let (r, _rx) = runs();
    r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    std::thread::scope(|s| {
        // holds the run thread, so the apply's job is still queued when the run stops
        s.spawn(|| r.read_model("t", |_| nap(1.0)));
        nap(0.2);
        let apply = s.spawn(|| r.apply("t", Source::Diagram(d.clone()), 2, &m));
        nap(0.3);
        let asked = Instant::now();
        r.stop("t", "stopped").unwrap();
        assert_eq!(apply.join().unwrap(), Err(RunError::NotRunning));
        assert!(asked.elapsed() < Duration::from_secs(10));
    });
}

#[test]
fn a_refused_apply_leaves_the_old_logic_running() {
    let (d, bad, m) = tank_edited(|d| {
        let p = d.programs.values_mut().next().unwrap();
        let rung = json!([{"coil": "nothing"}]);
        p.rungs = vec![serde_json::from_value(rung).unwrap()];
    });
    let (r, _rx) = runs();
    let gone = r.apply("t", Source::Diagram(d.clone()), 2, &m);
    assert_eq!(gone, Err(RunError::NotRunning));
    r.start("t", &d, 1, &m, pub100(), false, || true).unwrap();
    let w = [("start".to_string(), json!(1))];
    assert!(r.write("t", &w).unwrap().is_empty());
    let e = r.apply("t", Source::Diagram(bad), 2, &m).unwrap_err();
    assert!(
        matches!(&e, RunError::Load(i) if i.message.contains("nothing")),
        "{e:?}"
    );
    let changes: [fn(&mut Diagram); 3] = [
        |d| d.dt *= 2.0,
        |d| {
            d.wires.pop();
        },
        |d| {
            d.blocks.pop();
        },
    ];
    for change in changes {
        let (mut x, m) = tank();
        change(&mut x);
        let e = r.apply("t", Source::Diagram(x), 2, &m).unwrap_err();
        assert!(e.to_string().contains("restart the run"), "{e}");
    }
    let text = Source::Model {
        name: "t".into(),
        text: String::new(),
    };
    let e = r.apply("t", text, 2, &m).unwrap_err();
    assert!(e.to_string().contains("restart the run"), "{e}");
    // a late run steps several times before it takes the write, so wait for the value and not for model time
    let mut now = newest(&r, "t");
    for _ in 0..20 {
        if now.ladder["plc1.motor"] == 1.0 {
            break;
        }
        now = newest(&r, "t");
    }
    assert_eq!((now.rev, now.ladder["plc1.motor"]), (1, 1.0));
    r.stop("t", "stopped").unwrap();
}

/// Wait until `f` holds for the latest event of run `name`.
fn until(r: &Runs, name: &str, f: impl Fn(&RunEvent) -> bool) -> RunEvent {
    let t0 = Instant::now();
    loop {
        let e = r.status(name).expect("running");
        if f(&e) {
            return e;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "never: {e:?}");
        nap(0.05);
    }
}

#[test]
fn a_write_tells_what_was_switched_and_what_it_reached() {
    let (d, m) = ieee9();
    let (r, _rx) = runs();
    r.start("g", &d, 1, &m, pub100(), false, || true).unwrap();
    let quiet = until(&r, "g", |e| e.t > 0.2);
    assert_eq!(quiet.ripple, None);
    assert!(!serde_json::to_string(&quiet).unwrap().contains("ripple"));
    // the value it has already: nothing was switched
    let w = |on: bool| [("branch-1_3-6.active".to_string(), json!(on))];
    r.write("g", &w(true)).unwrap();
    let t = r.status("g").unwrap().t;
    assert_eq!(until(&r, "g", |e| e.t > t + 0.3).ripple, None);
    r.write("g", &w(false)).unwrap();
    let e = until(&r, "g", |e| {
        e.ripple.as_ref().is_some_and(|x| !x.effect.is_empty())
    });
    let x = e.ripple.unwrap();
    assert_eq!(x.tags, ["branch-1_3-6.active"]);
    assert_eq!(x.cause.len(), 1, "{:?}", x.cause);
    let id = x.cause.first().unwrap();
    let ty = &d.blocks.iter().find(|b| b.id == *id).unwrap().ty;
    assert!(matches!(ty.as_str(), "line" | "transformer"), "{ty}");
    assert!(x.effect.len() > 3 && !x.effect.contains(id), "{x:?}");
    r.stop("g", "stopped").unwrap();
}

#[test]
fn a_run_keeps_its_recent_values() {
    let (r, _rx) = runs();
    assert_eq!(r.history("a").unwrap_err(), RunError::NotRunning);
    r.start("a", &dg(INV), 1, &dot(), pub100(), false, || true)
        .unwrap();
    until(&r, "a", |e| e.t > 0.4);
    r.write("a", &[("i".to_string(), json!(4))]).unwrap();
    let e = until(&r, "a", |e| e.values["o"] == 4.0);
    let h = r.history("a").unwrap();
    assert_eq!(h.tags, ["i", "o"]);
    assert!(h.t.len() >= 5 && h.t.len() == h.rows.len(), "{h:?}");
    assert!(*h.t.back().unwrap() >= e.t);
    assert_eq!(h.rows.front(), Some(&vec![1.0, 1.0]));
    assert_eq!(h.rows.back(), Some(&vec![4.0, 4.0]));
    r.stop("a", "stopped").unwrap();
}

fn clock(speed: Option<f64>, paused: Option<bool>, step: bool) -> SetClock {
    SetClock {
        speed,
        paused,
        step,
    }
}

/// The lock with a vessel that is under way, 1 m further in each 0.5 s.
fn under_way(r: &Runs) -> f64 {
    let models = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    let lock = dg(&std::fs::read_to_string(models.join("lock-and-dam.yaml")).unwrap());
    r.start("l", &lock, 1, &models, pub100(), false, || true)
        .unwrap();
    r.write("l", &[("vessel.go".to_string(), json!(true))])
        .unwrap();
    until(r, "l", |e| e.values["vessel.x"] > 0.2).t
}

#[test]
fn a_run_goes_faster_and_slower_and_makes_the_same_steps() {
    let (r, mut rx) = runs();
    under_way(&r);
    let e = r.set_clock("l", clock(Some(10.0), None, false)).unwrap();
    assert_eq!((e.clock.speed, e.clock.paused), (10.0, false));
    assert_eq!(r.status("l").unwrap().clock.speed, 10.0, "told at once");
    let fast = Instant::now();
    nap(1.0);
    let moved = r.status("l").unwrap().t - e.t;
    let wall = fast.elapsed().as_secs_f64();
    assert!(
        (6.0..=11.0 * wall).contains(&moved),
        "{moved} s in {wall} s"
    );
    let e = r.set_clock("l", clock(Some(0.5), None, false)).unwrap();
    drain(&mut rx);
    nap(1.0);
    let moved = r.status("l").unwrap().t - e.t;
    assert!((0.2..=0.8).contains(&moved), "{moved}");
    let bad = r.set_clock("l", clock(Some(1000.0), None, false));
    assert!(matches!(bad, Err(RunError::Refused(m)) if m.contains("0.1 to 50")));
    assert_eq!(r.status("l").unwrap().clock.speed, 0.5);
    r.stop("l", "stopped").unwrap();
}

#[test]
fn a_paused_run_stands_still_takes_writes_and_makes_one_step() {
    let (r, _rx) = runs();
    under_way(&r);
    let still = r.set_clock("l", clock(None, Some(true), false)).unwrap();
    assert!(still.clock.paused);
    nap(0.4);
    assert_eq!(r.status("l").unwrap().t, still.t);
    // a write shows at once, and time does not move for it
    r.write("l", &[("fill_valve.cmd".to_string(), json!(1))])
        .unwrap();
    let e = until(&r, "l", |e| e.values["fill_valve.cmd"] == 1.0);
    assert_eq!(e.t, still.t);
    assert!(e.ripple.is_some_and(|x| x.tags == ["fill_valve.cmd"]));
    let one = r.set_clock("l", clock(None, None, true)).unwrap();
    let dt = one.t - still.t;
    assert!((dt - 0.1).abs() < 1e-9 && one.clock.paused, "{dt}");
    assert!(one.values["vessel.x"] > still.values["vessel.x"]);
    r.set_clock("l", clock(None, Some(false), false)).unwrap();
    let on = until(&r, "l", |e| e.t > one.t + 0.3);
    assert_eq!(on.clock.speed, 1.0);
    r.stop("l", "stopped").unwrap();
}

#[test]
fn a_run_goes_on_from_an_earlier_moment() {
    let (r, mut rx) = runs();
    under_way(&r);
    r.set_clock("l", clock(Some(20.0), None, false)).unwrap();
    until(&r, "l", |e| e.t > 12.0);
    let then = r.look("l", 6.4).unwrap();
    assert_eq!(then.t, 6.0, "one moment is kept per second");
    let still = r.status("l").unwrap();
    assert!(still.clock.paused && still.t > 12.0, "the run waits");
    assert!(then.values["vessel.x"] < still.values["vessel.x"] - 5.0);
    assert_eq!(then.clock.from, Some(0.0));
    let saw = drain(&mut rx)
        .into_iter()
        .find(|e| (e.t - 6.0).abs() < 0.05);
    let on = r.back("l", then.t).unwrap();
    assert_eq!((on.t, &on.values), (6.0, &then.values));
    let saw = saw.expect("an event each 2 s of the run at 20x");
    assert_eq!(saw.values, then.values, "what was told at that moment");
    let h = r.history("l").unwrap();
    assert!(*h.t.back().unwrap() < 12.0, "what came after is gone");
    // another choice from there: the vessel stops
    r.write("l", &[("vessel.go".to_string(), json!(false))])
        .unwrap();
    let e = until(&r, "l", |e| e.t > 12.0);
    assert!(
        e.values["vessel.x"] < still.values["vessel.x"] - 3.0,
        "{e:?}"
    );
    assert!(matches!(r.look("l", -5.0), Err(RunError::Refused(m)) if m.contains("checkpoint")));
    r.stop("l", "stopped").unwrap();
    assert_eq!(r.back("l", 1.0).unwrap_err(), RunError::NotRunning);
}

#[test]
fn a_model_that_cannot_go_back_can_be_looked_at() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/feeder");
    let text = std::fs::read_to_string(dir.join("ieee13.e2e.yaml")).unwrap();
    let (r, _rx) = runs();
    let name = "f".into();
    let src = Source::Model { name, text };
    r.start("f", src, 1, &dir, pub100(), false, || true)
        .unwrap();
    r.set_clock("f", clock(Some(10.0), None, false)).unwrap();
    until(&r, "f", |e| e.t > 3.0);
    let e = r.look("f", 1.5).unwrap();
    let why = e.clock.no_back.clone().unwrap();
    assert!(e.t < 2.0 && why.contains("feeder"), "{why}");
    assert_eq!(r.back("f", 1.0).unwrap_err(), RunError::Refused(why));
    r.stop("f", "stopped").unwrap();
}
