//! The safety rules of the range (spec 13): Studio sends a value that a person typed, or the value that the tag has already, and
//! both need an arm record. Fake requesters, and a real bennu provider in process for the round trip.
use crate::range_fake as fake;
use fake::*;
use ferrofire::bennu::{handle, Meta, Shared};
use ferrofire::model::{Model, Value as Mv};
use ferrofire::studio::range::{load, Range};
use ferrofire::studio::range_arm::{send, ArmGate, Outcome, MAX_MINUTES};
use ferrofire::studio::range_live::{RangeEvent, RangeHub};
use ferrofire::studio::range_source::Source;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};

const PROV: &str = "tcp://172.16.1.2:5555";

/// The soap provider as bennu answers it, and every WRITE it saw.
struct Prov {
    sh: Arc<Mutex<Shared>>,
    writes: Arc<Mutex<Vec<String>>>,
    tag: String,
}

/// Answer `PROV` with bennu's own `handle` over `meta` and `sh`, and keep every WRITE it sees.
fn route(f: &Fake, meta: Meta, sh: &Arc<Mutex<Shared>>, writes: &Arc<Mutex<Vec<String>>>) {
    let (w, s2) = (writes.clone(), sh.clone());
    f.on(PROV, move |req| {
        if req.starts_with("WRITE=") {
            w.lock().unwrap().push(req.into());
        }
        let reply = handle(req.as_bytes(), &meta, &s2);
        Ok(String::from_utf8(reply)
            .unwrap()
            .trim_end_matches('\0')
            .into())
    });
}

fn soap_meta() -> Meta {
    Meta::of(&Model::load(include_str!("../data/models/soap.yaml")).unwrap())
}

/// A real provider for the soap model on `PROV`, and one writable output tag of rtu-1.
fn real_provider(f: &Fake) -> Prov {
    let m = Model::load(include_str!("../data/models/soap.yaml")).unwrap();
    let meta = soap_meta();
    let sh = Arc::new(Mutex::new(Shared {
        snap: m
            .snapshot()
            .into_iter()
            .map(|(t, v)| (t.to_string(), v))
            .collect(),
        queue: vec![],
    }));
    let r = load(Path::new(SOAP));
    let rtu = r.nodes.iter().find(|n| n.host == "rtu-1").unwrap();
    let tag = rtu
        .config
        .as_ref()
        .unwrap()
        .outputs
        .iter()
        .find(|t| meta.writable.contains(*t))
        .expect("rtu-1 has an output the model accepts writes to")
        .clone();
    let writes = Arc::new(Mutex::new(vec![]));
    route(f, meta, &sh, &writes);
    f.on("tcp://172.16.1.4:1340", |_| Ok(OK.into()));
    Prov { sh, writes, tag }
}

/// The body of an arm request, for the range that Studio holds now.
async fn arm(app: &axum::Router, minutes: u64, ack: &str, hosts: &[&str]) -> String {
    let id = go(app, "GET", "/api/range").await.1["id"].clone();
    json!({"minutes": minutes, "ack": ack, "hosts": hosts, "range_id": id}).to_string()
}

async fn armed_app(
    name: &str,
) -> (
    axum::Router,
    ferrofire::studio::http::AppState,
    std::path::PathBuf,
    Arc<Fake>,
    Prov,
) {
    let f = Arc::new(Fake::default());
    let p = real_provider(&f);
    let (app, st, d) = app(&f, name);
    assert_eq!(go(&app, "POST", "/api/range/connect").await.0, 200);
    let (s, v) = gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 5, "soap", &["rtu-1"]).await,
    )
    .await;
    assert_eq!(s, 200, "{v}");
    (app, st, d, f, p)
}

fn wbody(tag: &str) -> String {
    json!({ "tag": tag }).to_string()
}

#[tokio::test]
async fn unarmed_is_403() {
    let f = Arc::new(Fake::default());
    let p = real_provider(&f);
    let (app, _st, d) = app(&f, "unarmed");
    go(&app, "POST", "/api/range/connect").await;
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 403);
    assert!(v["error"].as_str().unwrap().starts_with("not_armed"), "{v}");
    assert!(p.writes.lock().unwrap().is_empty());
    assert_eq!(f.opens(), 0);
    // the refusal is in the audit file
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert!(text.contains("refused: not_armed"), "{text}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn arm_status_follows_the_server_clock() {
    let f = Arc::new(Fake::default());
    let (app, st, _d) = app(&f, "armstatus");
    let (s, v) = go(&app, "GET", "/api/range/arm").await;
    assert_eq!(s, 200);
    assert_eq!(v["armed"], false);
    assert!(
        v["now_ms"].is_u64() && v["hosts"] == json!([]) && v["expires_ms"].is_null(),
        "{v}"
    );
    gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 5, "soap", &["rtu-1"]).await,
    )
    .await;
    let (_, v) = go(&app, "GET", "/api/range/arm").await;
    assert_eq!(
        (&v["armed"], &v["hosts"]),
        (&true.into(), &json!(["rtu-1"]))
    );
    let (now, until) = (
        v["now_ms"].as_u64().unwrap(),
        v["expires_ms"].as_u64().unwrap(),
    );
    assert!(until > now && until - now <= 5 * 60_000, "{v}");
    // the status is read only and opens no socket
    assert_eq!(f.sockets(), 0);
    go(&app, "DELETE", "/api/range/arm").await;
    assert_eq!(go(&app, "GET", "/api/range/arm").await.1["armed"], false);
    drop(st);
}

#[tokio::test]
async fn arm_needs_range_name_ack() {
    let f = Arc::new(Fake::default());
    let p = real_provider(&f);
    let (app, _st, _d) = app(&f, "ack");
    go(&app, "POST", "/api/range/connect").await;
    for bad in ["", "Soap", "soap ", "other"] {
        let (s, _) = gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, bad, &["rtu-1"]).await,
        )
        .await;
        assert_eq!(s, 422, "{bad:?}");
    }
    assert_eq!(
        gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag))
            .await
            .0,
        403
    );
    // no host, or a host the range lacks
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &[]).await
        )
        .await
        .0,
        422
    );
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &["evil"]).await
        )
        .await
        .0,
        422
    );
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &["rtu-1"]).await
        )
        .await
        .0,
        200
    );
    go(&app, "POST", "/api/range/disconnect").await;
}

/// A page that checked one range cannot arm the next one, also when both have the same name and the same hosts.
#[tokio::test]
async fn arm_is_for_the_range_that_was_checked() {
    let f = Arc::new(Fake::default());
    let (app, _st, d) = app(&f, "armid");
    let old = arm(&app, 5, "soap", &["rtu-1"]).await;
    let b = json!({ "dir": SOAP }).to_string();
    assert_eq!(gob(&app, "POST", "/api/range/open", &b).await.0, 200);
    let no_id = json!({"minutes": 5, "ack": "soap", "hosts": ["rtu-1"]}).to_string();
    for bad in [old, no_id] {
        let (s, v) = gob(&app, "POST", "/api/range/arm", &bad).await;
        assert_eq!(s, 409, "{v}");
        assert_eq!(go(&app, "GET", "/api/range/arm").await.1["armed"], false);
    }
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert!(
        text.contains("arm refused: the range was replaced"),
        "{text}"
    );
    let now = arm(&app, 5, "soap", &["rtu-1"]).await;
    assert_eq!(gob(&app, "POST", "/api/range/arm", &now).await.0, 200);
}

#[tokio::test]
async fn arm_over_15_minutes_refused() {
    let f = Arc::new(Fake::default());
    let (app, _st, _d) = app(&f, "minutes");
    assert_eq!(MAX_MINUTES, 15);
    for m in [0, 16, 60] {
        assert_eq!(
            gob(
                &app,
                "POST",
                "/api/range/arm",
                &arm(&app, m, "soap", &["rtu-1"]).await
            )
            .await
            .0,
            422,
            "{m}"
        );
    }
    let (s, v) = gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 15, "soap", &["rtu-1"]).await,
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(v["hosts"], json!(["rtu-1"]));
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 1, "soap", &["rtu-1"]).await
        )
        .await
        .0,
        200
    );
}

#[test]
fn arm_expires_fake_clock() {
    let d = std::env::temp_dir().join(format!("ff-arm-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let gate = ArmGate::new(d.join("a.jsonl"));
    let r = load(Path::new(SOAP));
    let hosts = ["rtu-1".to_string()];
    let a = gate.arm(1_000, &r, 5, "soap", &hosts).unwrap();
    assert_eq!(a.until_ms, 1_000 + 300_000);
    assert_eq!(gate.status(1_000), Some(a.clone()));
    assert_eq!(gate.status(300_999), Some(a), "one ms before the end");
    assert_eq!(gate.status(301_000), None, "ends at the minute");
    assert_eq!(gate.status(0), None, "and stays ended");
    let text = std::fs::read_to_string(d.join("a.jsonl")).unwrap();
    assert!(
        text.contains("armed for 5 min") && text.contains("disarmed: expired"),
        "{text}"
    );
    // no audit file, no arm
    assert!(ArmGate::default().arm(0, &r, 5, "soap", &hosts).is_err());
    assert_eq!(ArmGate::default().status(0), None);
    // an unwritable audit file: not armed
    let bad = ArmGate::new(d.join("nodir").join("a.jsonl"));
    assert!(bad.arm(0, &r, 5, "soap", &hosts).is_err());
    assert_eq!(bad.status(1), None);
}

/// A disarm while Studio still reads the tag, before the WRITE, stops the WRITE.
#[tokio::test]
async fn a_disarm_during_the_reads_stops_the_write() {
    let (app, st, _d, f, p) = armed_app("disarm-late").await;
    let (gate, writes) = (st.range.arm.clone(), p.writes.clone());
    let (meta, sh) = (soap_meta(), p.sh.clone());
    f.on(PROV, move |req| {
        if req.starts_with("READ=") {
            gate.disarm("explicit");
        }
        if req.starts_with("WRITE=") {
            writes.lock().unwrap().push(req.into());
        }
        let reply = handle(req.as_bytes(), &meta, &sh);
        let text = String::from_utf8(reply).unwrap();
        Ok(text.trim_end_matches('\0').into())
    });
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 422, "{v}");
    assert!(v.to_string().contains("the arm record ended"), "{v}");
    assert!(p.writes.lock().unwrap().is_empty(), "no WRITE left Studio");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn disarm_on_sigterm_path() {
    let (app, st, d, _f, p) = armed_app("sigterm").await;
    // Studio stops: the arm record ends and polling stops
    st.range.stop();
    let (s, _) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 403);
    assert!(!st.range.hub.connected());
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert!(text.contains("disarmed: studio stopped"), "{text}");
    // an explicit disarm
    go(&app, "POST", "/api/range/connect").await;
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &["rtu-1"]).await
        )
        .await
        .0,
        200
    );
    assert_eq!(
        go(&app, "DELETE", "/api/range/arm").await,
        (200, json!({"armed": false}))
    );
    assert_eq!(
        gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag))
            .await
            .0,
        403
    );
    assert!(p.writes.lock().unwrap().is_empty());
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn scope_outside_arm_is_403() {
    let (app, _st, _d, _f, p) = armed_app("scope").await;
    // armed for rtu-1 only
    let (s, v) = gob(&app, "POST", "/api/range/rtu-2/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 403, "{v}");
    assert!(v["error"].as_str().unwrap().contains("scope"), "{v}");
    assert!(p.writes.lock().unwrap().is_empty());
    go(&app, "POST", "/api/range/disconnect").await;
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{SOAP}/{name}")).unwrap()
}

#[tokio::test]
async fn ssrf_refused() {
    let (app, _st, _d, f, p) = armed_app("ssrf").await;
    for ep in ["tcp://evil:1", "tcp://evil:1340", "tcp://evil.example:1"] {
        f.on(ep, |_| Ok("ACK=".into()));
    }
    // a host the range lacks: no socket opens
    let (s, _) = gob(&app, "POST", "/api/range/evil/test/write", &wbody(&p.tag)).await;
    assert!(s == 403 || s == 404, "{s}");
    // a POSTed range whose reach map names hosts, not addresses: the values are dropped with an error, and the
    // devices are dialed where the range says
    let body = json!({
        "scenario": fixture("scenario.yaml"),
        "topology": fixture("topology.yaml"),
        "configs": {"rtu-1": fixture("injects/override/rtu-1_config.xml")},
        "reach": {
            "reach": {"power-provider": "evil.example:1", "rtu-1": "evil:1"},
            "control": {"rtu-1": "tcp://evil:1340"},
        },
    })
    .to_string();
    let (s, v) = gob(&app, "POST", "/api/range", &body).await;
    assert_eq!(s, 200, "{v}");
    let bad: Vec<_> = (v["issues"].as_array().unwrap().iter())
        .filter(|i| i["msg"].as_str().unwrap().starts_with("range.yaml"))
        .collect();
    assert_eq!(bad.len(), 3, "{v}");
    assert_eq!(v["reach"]["reach"], json!({}), "{v}");
    go(&app, "POST", "/api/range/connect").await;
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &["rtu-1"]).await
        )
        .await
        .0,
        200
    );
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 200, "{v}");
    let seen = [
        f.opened.lock().unwrap().clone(),
        f.reached.lock().unwrap().clone(),
    ]
    .concat();
    assert!(
        !seen.is_empty() && seen.iter().all(|e| !e.contains("evil")),
        "{seen:?}"
    );
    // the hub refuses what the range does not list
    let r = load(Path::new(SOAP));
    let (hub, _) = hub();
    for ep in [
        "tcp://evil:1",
        "tcp://172.16.1.2:9999",
        "tcp://172.16.1.4:5555",
    ] {
        assert!(hub.open(&r, ep).is_err(), "{ep}");
        assert!(hub.reach(&r, ep).is_err(), "{ep}");
    }
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn refused_write_never_leaves_the_box() {
    let (app, _st, _d, f, p) = armed_app("refused").await;
    let r = load(Path::new(SOAP));
    let rtu = r.nodes.iter().find(|n| n.host == "rtu-1").unwrap();
    let input = rtu
        .config
        .as_ref()
        .unwrap()
        .tags
        .iter()
        .find(|t| !rtu.config.as_ref().unwrap().outputs.contains(t))
        .unwrap();
    // an input tag of the device, a tag nobody has, and an empty tag
    for tag in [input.as_str(), "no.such.tag", ""] {
        let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(tag)).await;
        assert_eq!(s, 422, "{tag:?} {v}");
    }
    // a tag whose value is not a number
    f.on(PROV, {
        let tag = p.tag.clone();
        move |req| match req {
            "QUERY=" => Ok(format!("ACK={tag},")),
            r if r.starts_with("READ=") => Ok("ACK=oops".into()),
            r => panic!("a refused write sent {r}"),
        }
    });
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 422, "{v}");
    assert!(v["error"].as_str().unwrap().contains("not a number"), "{v}");
    assert!(
        p.writes.lock().unwrap().is_empty(),
        "the WRITE counter is only on the real provider"
    );
    go(&app, "POST", "/api/range/disconnect").await;
}

/// The provider can say what QUERY cannot: a tag is read-only, or its value is outside its limits. Studio sends the one
/// WRITE, shows the refusal as a failure and the process image does not change.
#[tokio::test]
async fn a_provider_that_refuses_the_write_is_reported() {
    let (app, _st, d, f, p) = armed_app("providerrefuses").await;
    let mut ro = soap_meta();
    assert!(ro.writable.remove(&p.tag));
    // a binary tag that reads 5: the same value is outside what the tag takes
    for (meta, why) in [(ro, "read-only"), (soap_meta(), "not true/false/0/1")] {
        if why != "read-only" {
            let mut sh = p.sh.lock().unwrap();
            let at = sh.snap.iter_mut().find(|(t, _)| *t == p.tag).unwrap();
            at.1 = Mv::Analog(5.0);
        }
        p.writes.lock().unwrap().clear();
        route(&f, meta, &p.sh, &p.writes);
        let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
        assert_eq!(s, 502, "{why} {v}");
        assert!(v["error"].as_str().unwrap().contains(why), "{why} {v}");
        assert_eq!(p.writes.lock().unwrap().len(), 1, "{why}: sent once");
        assert!(p.sh.lock().unwrap().queue.is_empty(), "{why}");
        let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
        assert!(text.contains("failed:") && text.contains(why), "{text}");
    }
    go(&app, "POST", "/api/range/disconnect").await;
}

/// The arm ends on the server clock: the route that reads the clock, not the gate alone, refuses after it.
#[tokio::test]
async fn arm_expires_through_the_route() {
    let (app, st, d, _f, p) = armed_app("expiry").await;
    let (_, v) = go(&app, "GET", "/api/range/arm").await;
    let left = v["expires_ms"].as_u64().unwrap() - v["now_ms"].as_u64().unwrap();
    st.range.hub.advance(left - 5_000);
    assert_eq!(go(&app, "GET", "/api/range/arm").await.1["armed"], true);
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 200, "still armed five seconds before the end: {v}");
    st.range.hub.advance(10_000);
    // the write route is the first to see the time pass: the status route would end the arm record and hide a wrong clock
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 403, "{v}");
    assert!(v["error"].as_str().unwrap().starts_with("not_armed"), "{v}");
    // and the status route reads the same clock: arm again, let it run out, and ask it first
    gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 1, "soap", &["rtu-1"]).await,
    )
    .await;
    st.range.hub.advance(61_000);
    let (_, v) = go(&app, "GET", "/api/range/arm").await;
    assert_eq!(
        (&v["armed"], &v["hosts"]),
        (&false.into(), &json!([])),
        "{v}"
    );
    assert_eq!(
        p.writes.lock().unwrap().len(),
        1,
        "only the first test wrote"
    );
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert!(text.contains("disarmed: expired"), "{text}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn same_value_round_trip_changes_nothing() {
    let (app, _st, _d, _f, p) = armed_app("samevalue").await;
    let before = p.sh.lock().unwrap().snap.clone();
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["before"], v["after"]);
    assert_eq!(
        v["proves"], "ack",
        "the test shows an ACK, not that the process applied it"
    );
    // one WRITE went out, with the value that was read, and the process image is as it was
    let writes = p.writes.lock().unwrap().clone();
    let v0 = v["before"].as_str().unwrap();
    assert_eq!(writes, [format!("WRITE={}:{v0},", p.tag)]);
    // bennu only queues the write (no tick runs here), so the queue is what shows the process would not change: one entry,
    // for this tag, with the value the process has now
    let q = p.sh.lock().unwrap().queue.clone();
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].0, p.tag);
    let now = before.iter().find(|(t, _)| *t == p.tag).unwrap().1;
    assert_eq!(q[0].1, now, "the queued value is the one the process has");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn a_write_in_the_ledger_a_moment_ago_refuses_the_test() {
    let (app, st, d, f, p) = armed_app("recent").await;
    let ledger = Arc::new(Mutex::new(String::from("[]")));
    let l = ledger.clone();
    f.on("tcp://172.16.1.4:1340", move |req| {
        match req.strip_prefix("LOG=") {
            Some(_) => Ok(format!("ACK={}", l.lock().unwrap())),
            None => Ok(OK.into()),
        }
    });
    let (hub, r) = (st.range.hub.clone(), st.range.get().unwrap());
    // the poll thread of the connect would read the ledger on the real clock: the ticks below are the only polls
    hub.disconnect();
    hub.connect(|| None);
    let _c = hub.client();
    hub.tick(&r, 0); // the first read of a ledger is history
    let entry = json!([{"seq": 1, "t_ms": 5, "by": "ryan", "via": "tui", "tag": p.tag, "value": 1, "state": "acked"}]);
    *ledger.lock().unwrap() = entry.to_string();
    hub.tick(&r, 1_000);
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 409, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("written a moment ago"),
        "{v}"
    );
    assert!(p.writes.lock().unwrap().is_empty(), "nothing was sent");
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert!(text.contains("refused: the tag was written"), "{text}");
    // the window is 10 s from the poll that saw the entry
    assert!(hub.written_recently(&p.tag, 10_999));
    assert!(!hub.written_recently(&p.tag, 11_000));
    assert!(!hub.written_recently("other.tag", 1_000));
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn two_tests_of_one_tag_do_not_overlap() {
    let (app, _st, _d, f, p) = armed_app("overlap").await;
    let tag = p.tag.clone();
    f.on(PROV, move |req| match req {
        "QUERY=" => Ok(format!("ACK={tag},")),
        r if r.starts_with("READ=") => Ok("ACK=1".into()),
        _ => {
            std::thread::sleep(std::time::Duration::from_millis(300));
            Ok("ACK=".into())
        }
    });
    let body = wbody(&p.tag);
    let one = || gob(&app, "POST", "/api/range/rtu-1/test/write", &body);
    let (a, b) = tokio::join!(one(), one());
    let mut got = [a.0, b.0];
    got.sort();
    assert_eq!(got, [200, 409], "{a:?} {b:?}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[test]
fn a_tag_is_claimed_by_one_test_at_a_time() {
    let g = std::sync::Arc::new(ArmGate::default());
    let a = g.claim("x").unwrap();
    assert!(g.claim("x").is_none());
    assert!(g.claim("y").is_some());
    drop(a);
    assert!(g.claim("x").is_some());
}

#[test]
fn a_claim_outlives_the_borrow_that_made_it() {
    // A test that runs on in a blocking task after its client left holds the claim there.
    let c = std::sync::Arc::new(ArmGate::default()).claim("x").unwrap();
    let g2 = std::thread::spawn(move || c).join().unwrap();
    drop(g2);
}

#[tokio::test]
async fn round_trip_mismatch_is_reported() {
    let (app, _st, _d, f, p) = armed_app("mismatch").await;
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let tag = p.tag.clone();
    f.on(PROV, move |req| match req {
        "QUERY=" => Ok(format!("ACK={tag},")),
        r if r.starts_with("READ=") => Ok(format!(
            "ACK={}",
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
        )),
        _ => Ok("ACK=".into()),
    });
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        (&v["ok"], &v["before"], &v["after"]),
        (&false.into(), &"1".into(), &"2".into())
    );
    // the provider refuses the write: reported, and the second READ does not run
    f.on(PROV, {
        let tag = p.tag.clone();
        move |req| match req {
            "QUERY=" => Ok(format!("ACK={tag},")),
            r if r.starts_with("READ=") => Ok("ACK=1".into()),
            _ => Ok("ERR=read only".into()),
        }
    });
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 502, "{v}");
    assert!(v["error"].as_str().unwrap().contains("read only"), "{v}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn audit_line_for_arm_disarm_refusal_write() {
    let f = Arc::new(Fake::default());
    let p = real_provider(&f);
    let (app, _st, d) = app(&f, "audit");
    go(&app, "POST", "/api/range/connect").await;
    gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 5, "nope", &["rtu-1"]).await,
    )
    .await; // refused
    gob(
        &app,
        "POST",
        "/api/range/arm",
        &arm(&app, 5, "soap", &["rtu-1"]).await,
    )
    .await; // armed
    gob(
        &app,
        "POST",
        "/api/range/rtu-1/test/write",
        &wbody("no.such.tag"),
    )
    .await; // refused write
    gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await; // write
    go(&app, "DELETE", "/api/range/arm").await; // disarm
    gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await; // not armed
    let (s, v) = go(&app, "GET", "/api/range/audit").await;
    assert_eq!(s, 200);
    let lines: Vec<String> = v["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["line"].as_str().unwrap().to_string())
        .collect();
    let want = [
        "result=arm refused: type the name of the range",
        "result=armed for 5 min",
        "result=refused: ",
        "result=write attempt",
        "result=ok",
        "result=disarmed: explicit",
        "result=refused: not_armed",
    ];
    assert_eq!(lines.len(), want.len(), "{lines:#?}");
    for (l, w) in lines.iter().zip(want) {
        assert!(
            l.starts_with("audit: write t=") && l.contains("by=studio") && l.contains(w),
            "{l} / {w}"
        );
    }
    assert!(
        lines[4].contains(&format!("server={PROV}"))
            && lines[4].contains(&format!("points={}=", p.tag))
            && lines[3].contains(&format!("points={}=", p.tag)),
        "{}",
        lines[4]
    );
    // the same lines are in the file, one JSON object each
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    assert_eq!(text.lines().count(), want.len());
    assert!(text
        .lines()
        .all(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["t_ms"].as_u64().is_some())));
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn write_before_connect_is_409() {
    let f = Arc::new(Fake::default());
    let p = real_provider(&f);
    let (app, _st, _d) = app(&f, "noconnect");
    assert_eq!(
        gob(
            &app,
            "POST",
            "/api/range/arm",
            &arm(&app, 5, "soap", &["rtu-1"]).await
        )
        .await
        .0,
        200
    );
    let (s, _) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 409);
    assert_eq!(f.sockets(), 0);
}

#[tokio::test]
async fn no_audit_line_no_write() {
    let (app, _st, d, _f, p) = armed_app("auditfail").await;
    // the audit file becomes unwritable after the arm
    let path = d.join("range-audit.jsonl");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 422, "{v}");
    assert!(p.writes.lock().unwrap().is_empty(), "no WRITE left the box");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn replacing_the_range_ends_the_arm() {
    let (app, st, _d, _f, _p) = armed_app("replace").await;
    assert!(st.range.arm.status(st.range.hub.now_ms()).is_some());
    let (s, _) = go(&app, "POST", "/api/range/reload").await;
    assert_eq!(s, 200);
    assert!(st.range.arm.status(st.range.hub.now_ms()).is_none());
    go(&app, "POST", "/api/range/disconnect").await;
}

#[test]
fn an_unnamed_range_cannot_be_armed() {
    let d = std::env::temp_dir().join(format!("ff-arm-noname-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut r = load(Path::new(SOAP));
    r.name = String::new();
    let gate = ArmGate::new(d.join("a.jsonl"));
    assert!(gate.arm(0, &r, 5, "", &["rtu-1".to_string()]).is_err());
}

// ---- a value that a person typed --------------------------------------------------------------------------------

const VALUE: &str = "/api/range/rtu-1/write";

fn value_body(tag: &str, value: f64) -> String {
    json!({ "tag": tag, "value": value }).to_string()
}

/// `PROV` as a provider that runs: it applies its queue before it reads.
fn running(f: &Fake, p: &Prov) {
    let (meta, sh, writes) = (soap_meta(), p.sh.clone(), p.writes.clone());
    f.on(PROV, move |req| {
        if req.starts_with("WRITE=") {
            writes.lock().unwrap().push(req.into());
        } else {
            let mut sh = sh.lock().unwrap();
            for (tag, v) in std::mem::take(&mut sh.queue) {
                sh.snap.iter_mut().find(|(t, _)| *t == tag).unwrap().1 = v;
            }
        }
        let reply = String::from_utf8(handle(req.as_bytes(), &meta, &sh)).unwrap();
        Ok(reply.trim_end_matches('\0').into())
    });
}

/// The writes in the feed: tag, value, state, reason, source.
fn feed(
    hub: &ferrofire::studio::range_live::RangeHub,
) -> Vec<(String, Value, String, String, Source)> {
    let all = hub.events_since(0).0.into_iter();
    all.filter_map(|e| match e.ev {
        RangeEvent::Write {
            tag,
            value,
            state,
            reason,
            source,
            ..
        } => Some((tag, value, state, reason, source)),
        _ => None,
    })
    .collect()
}

#[tokio::test]
async fn a_value_that_a_person_typed_is_sent_read_back_audited_and_in_the_feed() {
    let (app, st, d, f, p) = armed_app("value").await;
    running(&f, &p);
    let was =
        p.sh.lock()
            .unwrap()
            .snap
            .iter()
            .find(|(t, _)| *t == p.tag)
            .unwrap()
            .1;
    let (now, was) = match was {
        Mv::Binary(b) => (!b, b),
        v => panic!("{} is {v:?}: this test needs a yes/no tag", p.tag),
    };
    let x = f64::from(u8::from(now));
    let (s, v) = gob(&app, "POST", VALUE, &value_body(&p.tag, x)).await;
    assert_eq!((s, &v["ok"]), (200, &true.into()), "{v}");
    let words = format!("was {}, reads {x} now", 1.0 - x);
    assert_eq!(v["said"], words, "{v}");
    // the provider got the form that it writes itself
    let sent = p.writes.lock().unwrap().clone();
    assert_eq!(sent, [format!("WRITE={}:{now},", p.tag)]);
    assert_eq!(
        feed(&st.range.hub),
        [(
            p.tag.clone(),
            json!(x),
            "acked".into(),
            words.clone(),
            Source::Studio
        )]
    );
    let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
    for want in [format!("write attempt: was {was}"), format!("ok: {words}")] {
        let line = text.lines().find(|l| l.contains(&want));
        let line = line.unwrap_or_else(|| panic!("no {want}: {text}"));
        assert!(
            line.contains(PROV) && line.contains(&format!("{}={now}", p.tag)),
            "{line}"
        );
    }
    // the next value may go at once, but a same-value test has to wait: it could put the old value back
    let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
    assert_eq!(s, 409, "{v}");
    let (s, v) = gob(&app, "POST", VALUE, &value_body(&p.tag, 1.0 - x)).await;
    assert_eq!(s, 200, "{v}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn a_same_value_test_is_in_the_feed_and_may_be_repeated() {
    let (app, st, _d, f, p) = armed_app("samefeed").await;
    running(&f, &p);
    for _ in 0..2 {
        let (s, v) = gob(&app, "POST", "/api/range/rtu-1/test/write", &wbody(&p.tag)).await;
        assert_eq!(s, 200, "{v}");
    }
    let got = feed(&st.range.hub);
    assert_eq!(got.len(), 2, "each send is a row: {got:?}");
    assert!(got.iter().all(|w| w.4 == Source::Studio && w.2 == "acked"));
    go(&app, "POST", "/api/range/disconnect").await;
}

/// Each refusal of a chosen value: no arm, another host, a value outside the limits, a tag that is no output. No WRITE goes out, no row
/// is in the feed, and the limits are checked before a socket opens.
#[tokio::test]
async fn a_value_that_may_not_go_never_leaves_the_box() {
    let (app, st, d, f, p) = armed_app("valuerefused").await;
    running(&f, &p);
    let opened = f.opens();
    for (uri, tag, x, code, why) in [
        (VALUE, p.tag.as_str(), 2.0, 422, "not true/false/0/1"),
        (VALUE, "no.such.tag", 1.0, 422, "takes a write"),
        (
            "/api/range/rtu-2/write",
            p.tag.as_str(),
            1.0,
            403,
            "outside the arm scope",
        ),
    ] {
        let (s, v) = gob(&app, "POST", uri, &value_body(tag, x)).await;
        assert_eq!(s, code, "{uri} {tag} {v}");
        assert!(v["error"].as_str().unwrap().contains(why), "{v}");
        let text = std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap();
        assert!(text.contains(why), "no audit line for {why}: {text}");
    }
    for bad in [
        json!({ "tag": p.tag }),
        json!({ "tag": p.tag, "value": "1" }),
    ] {
        assert_ne!(
            gob(&app, "POST", VALUE, &bad.to_string()).await.0,
            200,
            "{bad}"
        );
    }
    go(&app, "DELETE", "/api/range/arm").await;
    assert_eq!(
        gob(&app, "POST", VALUE, &value_body(&p.tag, 1.0)).await.0,
        403
    );
    assert!(p.writes.lock().unwrap().is_empty());
    assert_eq!(f.opens(), opened, "refused before a socket opens");
    assert_eq!(feed(&st.range.hub), []);
    go(&app, "POST", "/api/range/disconnect").await;
}

/// An arm gate with a file, armed for `host` of `r`.
fn armed_gate(name: &str, h: &RangeHub, r: &Range, host: &str) -> ArmGate {
    let d = std::env::temp_dir().join(format!("ff-send-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let gate = ArmGate::new(d.join("a.jsonl"));
    gate.arm(h.now_ms(), r, 5, &r.name, &[host.to_string()])
        .unwrap();
    gate
}

/// A range whose device `a` writes `x`, an arm gate with a file, and a provider that answers the reads in turn from `reads` (the
/// last one again and again).
fn reads(name: &str, logic: bool, reads: &'static [&'static str]) -> Outcome {
    let (h, f) = hub();
    let mut a = ctl("a", &["x"]);
    let c = a.config.as_mut().unwrap();
    (c.outputs, c.control_logic) = (c.tags.clone(), logic);
    let mut r = range(vec![a]);
    r.name = "bench".into();
    let n = std::sync::atomic::AtomicUsize::new(0);
    f.on(REP, move |req| match req {
        "QUERY=" => Ok("ACK=x,".into()),
        "WRITE=x:5," => Ok("ACK=".into()),
        _ => {
            let i = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(format!("ACK={}", reads[i.min(reads.len() - 1)]))
        }
    });
    h.connect(|| None);
    send(
        &h,
        &armed_gate(name, &h, &r, "a"),
        &r,
        ("a", "x"),
        Some(5.0),
    )
}

#[test]
fn the_words_after_a_send_say_what_the_tag_did() {
    let said = |o: Outcome| match o {
        Outcome::Done(t) => (t.ok(), t.said()),
        o => panic!("{o:?}"),
    };
    // the value shows at the second look
    let late = reads("late", false, &["0", "0", "5.000000"]);
    assert_eq!(said(late), (true, "was 0, reads 5 now".into()));
    // the scan cycle of an RTU with logic puts the old value back after a second or so
    let back = reads("back", true, &["0", "5", "5", "0"]);
    let words = "it read 5, then went back to 0: the logic of a sets this tag";
    assert_eq!(said(back), (false, words.into()));
    let kept = reads("kept", true, &["0", "5"]);
    assert_eq!(said(kept), (true, "was 0, reads 5 now".into()));
    let never = reads("never", false, &["0"]);
    let words = "the provider took it, but the tag still reads 0";
    assert_eq!(said(never), (false, words.into()));
}

/// `e2e-dead` serves no point for `start`, but `e2e-fd` of the same provider has a coil for it: the tag takes 0 and 1 from both.
#[test]
fn a_limit_of_a_tag_holds_for_every_device_of_its_provider() {
    let (h, f) = hub();
    h.connect(|| None);
    let r = load(Path::new("tests/fixtures/range/e2e"));
    let gate = armed_gate("limit", &h, &r, "e2e-dead");
    for x in [5.0, -3.5] {
        match send(&h, &gate, &r, ("e2e-dead", "start"), Some(x)) {
            Outcome::Refused(why) => assert!(why.contains("0/1"), "{why}"),
            o => panic!("{x}: {o:?}"),
        }
    }
    assert_eq!(f.opens(), 0, "refused before a socket opens");
}

// ---- the config push (spec 2026-12-24) -------------------------------------------------------------------------

const FILE: &str = "injects/override/rtu-1_config.xml";

/// A copy of the soap range whose `range.yaml` pushes rtu-1 to `live/config.xml`: the file with one comment more.
fn push_range(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ff-push-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(d.join("injects/override")).unwrap();
    std::fs::create_dir_all(d.join("live")).unwrap();
    let mut files = vec!["scenario.yaml".to_string(), "topology.yaml".into()];
    files.extend((1..=4).map(|i| format!("injects/override/rtu-{i}_config.xml")));
    for f in files {
        std::fs::copy(format!("{SOAP}/{f}"), d.join(f)).unwrap();
    }
    std::fs::write(
        d.join("live/config.xml"),
        format!("{}<!-- old -->", text(&d, FILE)),
    )
    .unwrap();
    // a host that is not a field device gets no push path
    std::fs::write(
        d.join("range.yaml"),
        "push:\n  rtu-1: live/config.xml\n  nobody: live/config.xml\n",
    )
    .unwrap();
    d
}

fn text(d: &Path, f: &str) -> String {
    std::fs::read_to_string(d.join(f)).unwrap()
}

fn sha(text: &str) -> String {
    use sha2::{Digest, Sha256};
    (Sha256::digest(text.as_bytes()).iter())
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Studio on `dir`: armed for rtu-1 and rtu-2 and connected, with no device answering.
async fn ready(name: &str, dir: &Path) -> (axum::Router, std::path::PathBuf) {
    let f = Arc::new(Fake::default());
    let (app, _st, d) = app_at(&f, name, dir);
    assert_eq!(go(&app, "POST", "/api/range/connect").await.0, 200);
    rearm(&app).await;
    (app, d)
}

async fn rearm(app: &axum::Router) {
    let body = arm(app, 5, "soap", &["rtu-1", "rtu-2"]).await;
    let (s, v) = gob(app, "POST", "/api/range/arm", &body).await;
    assert_eq!(s, 200, "{v}");
}

async fn push(app: &axum::Router, sha256: &str) -> (u16, Value) {
    let body = json!({ "sha256": sha256 }).to_string();
    gob(app, "POST", "/api/range/rtu-1/push", &body).await
}

async fn undo(app: &axum::Router) -> (u16, Value) {
    gob(app, "POST", "/api/range/rtu-1/push/undo", "{}").await
}

fn said(v: &Value) -> &str {
    v["error"].as_str().unwrap_or("")
}

fn audit_text(d: &Path) -> String {
    std::fs::read_to_string(d.join("range-audit.jsonl")).unwrap_or_default()
}

#[tokio::test]
async fn a_refused_push_leaves_the_target_as_it_was() {
    let dir = push_range("refused");
    let (old, new) = (text(&dir, "live/config.xml"), sha(&text(&dir, FILE)));
    let unchanged = || assert_eq!(text(&dir, "live/config.xml"), old);
    let f = Arc::new(Fake::default());
    let (app, _st, d) = app_at(&f, "push-refused", &dir);

    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 403, "{v}");
    assert_eq!(undo(&app).await.0, 403);
    let (s, _) = gob(&app, "POST", "/api/range/ghost/push", "{}").await;
    assert_eq!(s, 404, "an unknown host comes before the arm gate");
    rearm(&app).await;
    let (s, v) = gob(&app, "POST", "/api/range/rtu-3/push", "{}").await;
    assert_eq!(s, 403, "{v}");
    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 409, "{v}");
    assert!(said(&v).contains("Connect"), "{v}");
    let line = format!(
        "server=rtu-1 points={}",
        dir.join("live/config.xml").display()
    );
    let audit = audit_text(&d);
    assert!(
        audit.contains(&format!("{line} result=refused: not_armed")),
        "{audit}"
    );
    assert!(
        audit.contains(&format!("{line} result=refused: Studio is not connected")),
        "{audit}"
    );
    unchanged();

    assert_eq!(go(&app, "POST", "/api/range/connect").await.0, 200);
    let (s, v) = push(&app, &sha("seen before an edit")).await;
    assert_eq!(s, 409, "{v}");
    assert!(said(&v).contains("the file changed"), "{v}");
    assert!(audit_text(&d).contains("result=push refused: the file changed"));
    // rtu-2 is armed and has no push path
    let (s, v) = gob(&app, "POST", "/api/range/rtu-2/push", "{}").await;
    assert_eq!(s, 422, "{v}");
    assert!(said(&v).contains("no push path"), "{v}");
    assert_eq!(undo(&app).await.0, 409, "nothing was pushed");
    unchanged();

    // a file the device would refuse, and one over 2 MiB
    let good = text(&dir, FILE);
    for (bad, why) in [
        (
            "<SCEPTRE/>".to_string(),
            "the device would refuse this file",
        ),
        (" ".repeat(2 * 1024 * 1024 + 1), "over 2 MiB"),
    ] {
        std::fs::write(dir.join(FILE), &bad).unwrap();
        let (s, v) = push(&app, &sha(&bad)).await;
        assert_eq!(s, 422, "{v}");
        assert!(said(&v).contains(why), "{v}");
        unchanged();
    }
    std::fs::write(dir.join(FILE), &good).unwrap();

    // the audit file cannot be written: nothing is
    let path = d.join("range-audit.jsonl");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 422, "{v}");
    assert!(said(&v).contains("audit line failed"), "{v}");
    unchanged();
    std::fs::remove_dir(&path).unwrap();

    // the target holds these bytes, is a folder, is missing
    std::fs::write(dir.join("live/config.xml"), &good).unwrap();
    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 422, "{v}");
    assert!(said(&v).contains("nothing to push"), "{v}");
    std::fs::remove_file(dir.join("live/config.xml")).unwrap();
    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 422, "{v}");
    assert!(!dir.join("live/config.xml").exists(), "no new target");
    std::fs::create_dir(dir.join("live/config.xml")).unwrap();
    let (s, v) = push(&app, &new).await;
    assert_eq!(s, 422, "{v}");
    assert!(said(&v).contains("not a regular file"), "{v}");
    let (_, v) = go(&app, "GET", "/api/range/sync").await;
    let why = v["configs"]["rtu-1"]["push"]["why"].as_str().unwrap();
    assert!(why.contains("not a regular file"), "{v}");
    assert!(v["configs"]["rtu-2"]["push"].is_null(), "{v}");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn a_posted_range_cannot_name_a_push_path() {
    let dir = push_range("posted");
    let (old, new) = (text(&dir, "live/config.xml"), text(&dir, FILE));
    let (app, _d) = ready("push-posted", &dir).await;
    let view = go(&app, "GET", "/api/range").await.1;
    assert_eq!(view["push_hosts"], json!(["rtu-1"]));
    let issues = view["issues"].to_string();
    assert!(issues.contains("push: not a field device"), "{issues}");
    // an entry with no path drops the whole map, and says so
    std::fs::write(dir.join("range.yaml"), "push:\n  rtu-1: [1]\n").unwrap();
    let broken = ferrofire::studio::range::load(&dir);
    assert!(broken.push.is_empty());
    let said_why = |i: &ferrofire::studio::range::Issue| i.msg.starts_with("range.yaml: push:");
    assert!(broken.issues.iter().any(said_why));
    let push_map = json!({ "rtu-1": dir.join("live/config.xml") });
    let body = json!({
        "scenario": text(&dir, "scenario.yaml"),
        "topology": text(&dir, "topology.yaml"),
        "configs": { "rtu-1": new },
        "push": push_map,
        "reach": { "push": push_map },
    });
    let (s, v) = gob(&app, "POST", "/api/range", &body.to_string()).await;
    assert_eq!((s, &v["push_hosts"]), (200, &json!([])), "{v}");
    rearm(&app).await;
    let (s, v) = push(&app, &sha(&new)).await;
    assert_eq!(s, 422, "{v}");
    assert!(said(&v).contains("no push path"), "{v}");
    assert_eq!(text(&dir, "live/config.xml"), old);
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn push_then_undo_gives_the_old_bytes_back() {
    use std::os::unix::fs::PermissionsExt;
    let dir = push_range("undo");
    let live = dir.join("live/config.xml");
    std::fs::set_permissions(&live, std::fs::Permissions::from_mode(0o640)).unwrap();
    // the group the device reads through; only a user who may set it (root in the container) can test that it stays
    let group = std::os::unix::fs::chown(&live, None, Some(4321)).is_ok();
    let grouped = || {
        use std::os::unix::fs::MetadataExt;
        assert!(!group || std::fs::metadata(&live).unwrap().gid() == 4321);
    };
    let (old, new) = (text(&dir, "live/config.xml"), text(&dir, FILE));
    let (app, d) = ready("push-undo", &dir).await;
    let sync = || async { go(&app, "GET", "/api/range/sync").await.1["configs"]["rtu-1"].clone() };
    let c = sync().await;
    assert_eq!(c["push"], json!({ "path": live, "why": null }));
    assert_eq!(c["undo"], false);

    let (s, v) = push(&app, &sha(&new)).await;
    assert_eq!(
        (s, &v),
        (200, &json!({ "host": "rtu-1", "sha256": sha(&new) }))
    );
    assert_eq!(text(&dir, "live/config.xml"), new);
    assert_eq!(text(&dir, "live/config.xml.studio-undo"), old);
    let mode = std::fs::metadata(&live).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    grouped();
    assert_eq!(
        std::fs::read_dir(dir.join("live")).unwrap().count(),
        2,
        "no temp file"
    );
    assert_eq!(sync().await["undo"], true);
    let hashes = format!("old={},new={}", sha(&old), sha(&new));
    let audit = audit_text(&d);
    assert!(
        audit.contains(&format!("{hashes} result=push attempt")),
        "{audit}"
    );
    assert!(
        audit.contains(&format!("{hashes} result=push ok")),
        "{audit}"
    );

    let (s, v) = undo(&app).await;
    assert_eq!((s, &v["sha256"]), (200, &json!(sha(&old))), "{v}");
    assert_eq!(text(&dir, "live/config.xml"), old);
    grouped();
    assert_eq!(sync().await["undo"], false);
    assert!(audit_text(&d).contains("result=undo ok"));
    assert_eq!(undo(&app).await.0, 409, "one level only");
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn undo_never_loses_a_later_change() {
    let dir = push_range("later");
    let new = text(&dir, FILE);
    let (app, _d) = ready("push-later", &dir).await;
    assert_eq!(push(&app, &sha(&new)).await.0, 200);
    std::fs::write(dir.join("live/config.xml"), "edited by hand").unwrap();
    let (s, v) = undo(&app).await;
    assert_eq!(s, 409, "{v}");
    assert!(said(&v).contains("changed after the push"), "{v}");
    assert_eq!(text(&dir, "live/config.xml"), "edited by hand");

    // the range no longer names the target
    std::fs::write(dir.join("live/config.xml"), &new).unwrap();
    std::fs::write(dir.join("live/other.xml"), &new).unwrap();
    std::fs::write(dir.join("range.yaml"), "push:\n  rtu-1: live/other.xml\n").unwrap();
    assert_eq!(go(&app, "POST", "/api/range/reload").await.0, 200);
    rearm(&app).await;
    let (s, v) = undo(&app).await;
    assert_eq!(s, 409, "{v}");
    assert!(said(&v).contains("no longer names"), "{v}");
    assert_eq!(text(&dir, "live/config.xml"), new);
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn a_failed_backup_leaves_the_target_and_no_undo() {
    let dir = push_range("backup");
    let new = text(&dir, FILE);
    let (app, d) = ready("push-backup", &dir).await;
    assert_eq!(push(&app, &sha(&new)).await.0, 200);
    let next = format!("{new}<!-- next -->");
    std::fs::write(dir.join(FILE), &next).unwrap();
    // the backup cannot be written over a folder
    let back = dir.join("live/config.xml.studio-undo");
    std::fs::remove_file(&back).unwrap();
    std::fs::create_dir(&back).unwrap();
    let (s, v) = push(&app, &sha(&next)).await;
    assert_eq!(s, 502, "{v}");
    assert_eq!(text(&dir, "live/config.xml"), new);
    assert_eq!(
        std::fs::read_dir(dir.join("live")).unwrap().count(),
        2,
        "no temp file"
    );
    assert!(audit_text(&d).contains("result=push failed: "));
    assert_eq!(undo(&app).await.0, 409);
    go(&app, "POST", "/api/range/disconnect").await;
}

/// The compare and the rename use the file behind the link; the check uses the folder of the path as named, as the
/// device does for a relative ladder file.
#[tokio::test]
async fn a_symlink_target_stays_a_link_and_is_checked_beside_the_link() {
    let dir = push_range("link");
    let ladder = r#"{"vars": [], "rungs": []}"#;
    std::fs::write(dir.join("live/p.json"), ladder).unwrap();
    let file = text(&dir, FILE).replacen(
        "</field-device>",
        "<ladder><file>p.json</file></ladder></field-device>",
        1,
    );
    std::fs::write(dir.join(FILE), &file).unwrap();
    std::fs::create_dir(dir.join("elsewhere")).unwrap();
    std::fs::rename(dir.join("live/config.xml"), dir.join("elsewhere/real.xml")).unwrap();
    std::os::unix::fs::symlink("../elsewhere/real.xml", dir.join("live/config.xml")).unwrap();
    let old = text(&dir, "elsewhere/real.xml");
    let (app, _d) = ready("push-link", &dir).await;
    let (s, v) = push(&app, &sha(&file)).await;
    assert_eq!(s, 200, "{v}");
    let link = || std::fs::symlink_metadata(dir.join("live/config.xml")).unwrap();
    assert!(link().is_symlink());
    assert_eq!(text(&dir, "elsewhere/real.xml"), file);
    assert_eq!(text(&dir, "elsewhere/real.xml.studio-undo"), old);
    assert_eq!(undo(&app).await.0, 200);
    assert!(link().is_symlink());
    assert_eq!(text(&dir, "elsewhere/real.xml"), old);
    go(&app, "POST", "/api/range/disconnect").await;
}

/// `ferrofire watch` under a script firmware: after a push the running field device reports the new hash.
#[tokio::test]
async fn a_push_restarts_a_watched_device_on_the_new_config() {
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    struct Watch(Child);
    impl Drop for Watch {
        fn drop(&mut self) {
            // SIGTERM, so the watcher stops its firmware too
            let _ = Command::new("kill").arg(self.0.id().to_string()).status();
            let _ = self.0.wait();
        }
    }
    let port = || {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let (ctl, prov) = (format!("tcp://127.0.0.1:{}", port()), port());
    let dir = push_range("watch");
    let new = format!(
        "<SCEPTRE><field-device><name>d</name><cycle-time>20</cycle-time>\
        <tags><external-tag><name>sp</name><io>O0</io><type>analog</type></external-tag></tags>\
        <output><endpoint>tcp://127.0.0.1:{prov}</endpoint><analog><id>O0</id><name>p.sp</name></analog></output>\
        </field-device></SCEPTRE>"
    );
    let old = format!("{new}<!-- old -->");
    std::fs::write(dir.join(FILE), &new).unwrap();
    std::fs::write(dir.join("live/config.xml"), &old).unwrap();
    let fw = format!(
        "#!/bin/sh\nexec {} \"$@\" --control {ctl}\n",
        env!("CARGO_BIN_EXE_ferrofire")
    );
    std::fs::write(dir.join("fw"), fw).unwrap();
    let _watch = Watch(
        Command::new(env!("CARGO_BIN_EXE_ferrofire"))
            .args(["watch", "--poll-ms", "100", "--firmware"])
            .arg(dir.join("fw"))
            .arg("--file")
            .arg(dir.join("live/config.xml"))
            .arg("--run-dir")
            .arg(dir.join("run"))
            .current_dir(&dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let status = |want: String| {
        let ctl = ctl.clone();
        tokio::task::spawn_blocking(move || {
            let end = Instant::now() + Duration::from_secs(20);
            let zmq = zmq::Context::new();
            let mut got = String::new();
            while Instant::now() < end && !got.contains(&want) {
                let req = zmq.socket(zmq::REQ).unwrap();
                req.set_linger(0).unwrap();
                req.set_rcvtimeo(200).unwrap();
                req.connect(&ctl).unwrap();
                req.send("STATUS", 0).unwrap();
                got = req.recv_string(0).map_or(String::new(), |r| r.unwrap());
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(got.contains(&want), "want {want}, got {got}");
        })
    };
    status(sha(&old)).await.unwrap();
    let (app, _d) = ready("push-watch", &dir).await;
    let (s, v) = push(&app, &sha(&new)).await;
    assert_eq!(s, 200, "{v}");
    status(sha(&new)).await.unwrap();
    go(&app, "POST", "/api/range/disconnect").await;
}
