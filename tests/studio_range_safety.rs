//! The safety rules of the range (spec 13): the one write Studio can send is the same-value round trip, and it needs an arm
//! record. Fake requesters, and a real bennu provider in process for the round trip.
#[path = "common/range_fake.rs"]
mod fake;
use fake::*;
use ferrofire::bennu::{handle, Meta, Shared};
use ferrofire::model::{Model, Value as Mv};
use ferrofire::studio::range::load;
use ferrofire::studio::range_arm::{ArmGate, MAX_MINUTES};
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

fn arm(minutes: u64, ack: &str, hosts: &[&str]) -> String {
    json!({"minutes": minutes, "ack": ack, "hosts": hosts}).to_string()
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
    let (s, v) = gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"])).await;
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
    gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"])).await;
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
        let (s, _) = gob(&app, "POST", "/api/range/arm", &arm(5, bad, &["rtu-1"])).await;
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
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &[]))
            .await
            .0,
        422
    );
    assert_eq!(
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["evil"]))
            .await
            .0,
        422
    );
    assert_eq!(
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"]))
            .await
            .0,
        200
    );
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn arm_over_15_minutes_refused() {
    let f = Arc::new(Fake::default());
    let (app, _st, _d) = app(&f, "minutes");
    assert_eq!(MAX_MINUTES, 15);
    for m in [0, 16, 60] {
        assert_eq!(
            gob(&app, "POST", "/api/range/arm", &arm(m, "soap", &["rtu-1"]))
                .await
                .0,
            422,
            "{m}"
        );
    }
    let (s, v) = gob(&app, "POST", "/api/range/arm", &arm(15, "soap", &["rtu-1"])).await;
    assert_eq!(s, 200);
    assert_eq!(v["hosts"], json!(["rtu-1"]));
    assert_eq!(
        gob(&app, "POST", "/api/range/arm", &arm(1, "soap", &["rtu-1"]))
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
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"]))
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
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"]))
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
    gob(&app, "POST", "/api/range/arm", &arm(1, "soap", &["rtu-1"])).await;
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
    gob(&app, "POST", "/api/range/arm", &arm(5, "nope", &["rtu-1"])).await; // refused
    gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"])).await; // armed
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
        gob(&app, "POST", "/api/range/arm", &arm(5, "soap", &["rtu-1"]))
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
