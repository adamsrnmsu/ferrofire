//! The range live link with fake requesters: no sockets, no clock.
use crate::range_fake as fake;
use fake::*;
use ferrofire::studio::range::{Endpoints, Health, Iface, REdge, RNode, Range};
use ferrofire::studio::range_live::{
    frame, read_values, Connector, RangeEvent, RangeHub, Stamped, ValuesOut, LOG_CAP, TIMEOUT_MS,
};
use ferrofire::studio::range_source::Source;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn statuses(rx: &mut tokio::sync::broadcast::Receiver<Stamped>) -> Vec<(String, Health, String)> {
    let mut v = vec![];
    while let Ok(s) = rx.try_recv() {
        if let RangeEvent::Status {
            host,
            state,
            detail,
        } = s.ev
        {
            v.push((host, state, detail));
        }
    }
    v
}

#[test]
fn no_socket_before_connect() {
    let (h, f) = hub();
    let _c = h.client();
    let r = range(vec![ctl("a", &["x"])]);
    assert!(!h.tick(&r, 0), "not connected");
    assert_eq!(f.opens(), 0);
    h.connect(|| None);
    // connected, but nobody watches the stream
    drop(_c);
    assert!(!h.tick(&r, 0));
    assert_eq!(f.opens(), 0);
    h.disconnect();
}

#[test]
fn node_states_follow_replies() {
    let (h, f) = hub();
    let up = Arc::new(Mutex::new(true));
    let u = up.clone();
    f.on("tcp://a:1340", move |_| {
        if *u.lock().unwrap() {
            Ok(OK.into())
        } else {
            Err("timeout".into())
        }
    });
    f.on("tcp://b:1340", |_| Err("timeout".into()));
    f.on(
        "tcp://c:1340",
        |_| Ok(r#"ACK={"provider_ok":false}"#.into()),
    );
    let r = range(vec![ctl("a", &[]), ctl("b", &[]), ctl("c", &[])]);
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    h.tick(&r, 0);
    let mut s = statuses(&mut rx);
    s.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        s,
        [
            ("a".into(), Health::Ok, "ok".into()),
            ("b".into(), Health::Unreachable, "timeout".into()),
            (
                "c".into(),
                Health::Ok,
                "the device cannot reach its provider".into()
            ),
        ]
    );
    // the same answers say nothing new
    h.tick(&r, 500);
    assert!(statuses(&mut rx).is_empty());
    // a goes quiet: slow after 2 s, down after 5 s, ok again when it answers
    *up.lock().unwrap() = false;
    let mut at = |t| {
        h.tick(&r, t);
        h.retry(&r, t);
        statuses(&mut rx)
            .into_iter()
            .find(|s| s.0 == "a")
            .map(|s| s.1)
    };
    assert_eq!(
        at(1_000),
        Some(Health::Ok),
        "1.0 s old, but the detail is now the error"
    );
    assert_eq!(at(2_400), None, "1.9 s old: not slow yet");
    assert_eq!(at(2_500), Some(Health::Slow));
    assert_eq!(
        at(5_500),
        None,
        "5.0 s old is still slow, and nothing changed"
    );
    assert_eq!(at(5_600), Some(Health::Down));
    *up.lock().unwrap() = true;
    assert_eq!(at(7_000), Some(Health::Ok));
}

#[test]
fn a_host_that_does_not_answer_is_left_out_of_the_poll_until_it_does() {
    let (h, f) = hub();
    let (up, asked) = (Arc::new(Mutex::new(false)), Arc::new(Mutex::new(0)));
    let (u, a) = (up.clone(), asked.clone());
    f.on("tcp://a:1340", move |req| {
        *a.lock().unwrap() += usize::from(req == "STATUS");
        match *u.lock().unwrap() {
            true => Ok(OK.into()),
            false => Err("timeout".into()),
        }
    });
    let r = range(vec![ctl("a", &[])]);
    let c = h.client();
    h.connect(|| None);
    let asks = |poll: fn(&RangeHub, &Range, u64) -> bool, t| {
        let before = *asked.lock().unwrap();
        assert!(poll(&h, &r, t));
        *asked.lock().unwrap() - before
    };
    assert_eq!(asks(RangeHub::retry, 0), 0, "nothing is known to be dead");
    assert_eq!(asks(RangeHub::tick, 0), 1);
    assert_eq!(asks(RangeHub::tick, 500), 0, "dead: tick does not wait");
    assert_eq!(asks(RangeHub::retry, 500), 1);
    *up.lock().unwrap() = true;
    assert_eq!(asks(RangeHub::retry, 1_000), 1);
    assert_eq!(h.healths(&r)["a"], Health::Ok);
    assert_eq!(asks(RangeHub::retry, 1_500), 0);
    assert_eq!(asks(RangeHub::tick, 1_500), 1, "back in the poll");
    drop(c);
    assert!(!h.retry(&r, 2_000), "nobody watches");
}

#[test]
fn asking_dead_hosts_again_leaves_half_of_the_requests_free() {
    let (h, f) = hub();
    let names: Vec<String> = (0..20).map(|i| format!("h{i}")).collect();
    for n in &names {
        f.on(&format!("tcp://{n}:1340"), |_| {
            std::thread::sleep(Duration::from_millis(50));
            Err("timeout".into())
        });
    }
    let r = range(names.iter().map(|n| ctl(n, &[])).collect());
    let _c = h.client();
    h.connect(|| None);
    h.tick(&r, 0);
    f.peak.store(0, SeqCst);
    h.retry(&r, 500);
    let peak = f.peak.load(SeqCst);
    assert!((2..=8).contains(&peak), "{peak} calls at once");
}

#[test]
fn a_dead_host_says_so_once_when_only_the_error_text_changes() {
    let (h, f) = hub();
    let n = Arc::new(Mutex::new(0));
    let k = n.clone();
    f.on("tcp://b:1340", move |_| {
        *k.lock().unwrap() += 1;
        Err(if *k.lock().unwrap() % 2 == 0 {
            "timed out"
        } else {
            "No route to host"
        }
        .into())
    });
    let r = range(vec![ctl("b", &[])]);
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    let got: Vec<_> = (0..4)
        .flat_map(|i| {
            h.tick(&r, i * 500);
            statuses(&mut rx)
        })
        .collect();
    assert_eq!(
        got,
        [("b".into(), Health::Unreachable, "No route to host".into())]
    );
}

#[test]
fn a_new_session_says_the_state_again() {
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let r = range(vec![ctl("a", &[])]);
    let _c = h.client();
    let mut rx = h.subscribe();
    h.connect(|| None);
    h.tick(&r, 0);
    assert_eq!(statuses(&mut rx).len(), 1);
    h.disconnect();
    h.connect(|| None);
    h.tick(&r, 500);
    assert_eq!(statuses(&mut rx).len(), 1, "the new page needs the state");
}

#[test]
fn health_map_covers_every_host() {
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let r = range(vec![ctl("a", &[])]);
    let _c = h.client();
    h.connect(|| None);
    h.tick(&r, h.now_ms());
    let m = h.healths(&r);
    assert_eq!(m["a"], Health::Ok);
    assert_eq!(
        m["prov"],
        Health::Unreachable,
        "no tags to read, never polled"
    );
    // a host with no field-device endpoint is never polled: that is not a failure
    let mut plain = ctl("plain", &[]);
    (plain.role, plain.endpoints) = ("plain".into(), Endpoints::default());
    let mut r = r;
    r.nodes.push(plain);
    assert_eq!(h.healths(&r)["plain"], Health::NotPolled);
    assert_eq!(h.healths(&r)["a"], Health::Ok);
}

#[test]
fn values_event_only_changed_tags_and_rate_capped() {
    let m = |p: &[(&str, f64)]| {
        p.iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect::<BTreeMap<_, _>>()
    };
    let mut o = ValuesOut::default();
    assert_eq!(
        o.feed(&m(&[("a", 1.0), ("b", 2.0)]), 0),
        Some(m(&[("a", 1.0), ("b", 2.0)]))
    );
    assert_eq!(
        o.feed(&m(&[("a", 1.0), ("b", 2.0)]), 1_000),
        None,
        "nothing changed"
    );
    assert_eq!(
        o.feed(&m(&[("a", 5.0), ("b", 2.0)]), 1_100),
        Some(m(&[("a", 5.0)]))
    );
    // inside 250 ms of the last event the change waits, and goes out with the next one
    assert_eq!(o.feed(&m(&[("a", 5.0), ("c", 9.0)]), 1_349), None);
    assert_eq!(
        o.feed(&m(&[("a", 5.0), ("c", 9.0), ("d", 7.0)]), 1_350),
        Some(m(&[("c", 9.0), ("d", 7.0)]))
    );
    // a change that went back before it was sent is not sent
    assert_eq!(o.feed(&m(&[("a", 6.0)]), 1_400), None);
    assert_eq!(o.feed(&m(&[("a", 5.0)]), 1_700), None);
}

#[test]
fn provider_values_flow_as_events() {
    let (h, f) = hub();
    let v = Arc::new(Mutex::new("ACK=x:1.5,y:true,".to_string()));
    let w = v.clone();
    f.on(REP, move |req| {
        assert_eq!(req, "READ=x,y");
        Ok(w.lock().unwrap().clone())
    });
    let r = range(vec![ctl("a", &["x", "y"])]);
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    h.tick(&r, 0);
    let mut vals = vec![];
    let mut prov = None;
    while let Ok(s) = rx.try_recv() {
        match s.ev {
            RangeEvent::Values { values } => vals.push(values),
            RangeEvent::Status { host, state, .. } if host == "prov" => prov = Some(state),
            _ => {}
        }
    }
    assert_eq!(
        vals,
        [BTreeMap::from([("x".into(), 1.5), ("y".into(), 1.0)])]
    );
    assert_eq!(prov, Some(Health::Ok));
    *v.lock().unwrap() = "ACK=x:2.5,y:true,".into();
    h.tick(&r, 500);
    assert_eq!(rx.try_iter_values(), [BTreeMap::from([("x".into(), 2.5)])]);
    assert_eq!(h.values()["x"], 2.5);
}

#[test]
fn a_tag_the_provider_lacks_does_not_stop_the_poll() {
    let (h, f) = hub();
    let asked = Arc::new(Mutex::new(vec![]));
    let log = asked.clone();
    f.on(REP, move |req| {
        log.lock().unwrap().push(req.to_string());
        let tags = req.strip_prefix("READ=").unwrap_or_default();
        match tags.split(',').any(|t| t == "z") {
            true => Ok("ERR=Tag 'z' not found".into()),
            false => Ok(tags
                .split(',')
                .fold("ACK=".into(), |a, t| format!("{a}{t}:1.5,"))),
        }
    });
    let r = range(vec![ctl("a", &["x", "z", "y"])]);
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    h.tick(&r, 0);
    assert_eq!(h.values().keys().collect::<Vec<_>>(), ["x", "y"]);
    asked.lock().unwrap().clear();
    h.tick(&r, 500);
    assert_eq!(
        *asked.lock().unwrap(),
        ["READ=x,y"],
        "the missing tag is not asked for again"
    );
    let prov: Vec<_> = statuses(&mut rx)
        .into_iter()
        .filter(|s| s.0 == "prov")
        .collect();
    assert_eq!(prov.last().map(|s| s.1), Some(Health::Ok));
}

trait Drain {
    fn try_iter_values(&mut self) -> Vec<BTreeMap<String, f64>>;
}
impl Drain for tokio::sync::broadcast::Receiver<Stamped> {
    fn try_iter_values(&mut self) -> Vec<BTreeMap<String, f64>> {
        let mut v = vec![];
        while let Ok(s) = self.try_recv() {
            if let RangeEvent::Values { values } = s.ev {
                v.push(values);
            }
        }
        v
    }
}

#[test]
fn read_values_splits_numeric_and_bad() {
    let mut q = Req(
        Arc::new(|_| Ok("ACK=a:1,b:nope,c:false,".into())),
        Arc::new(Fake::default()),
    );
    let tags: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    let (vals, bad) = read_values(&mut q, &tags).unwrap();
    assert_eq!(vals, BTreeMap::from([("a".into(), 1.0), ("c".into(), 0.0)]));
    assert_eq!(bad, ["b"]);
}

#[tokio::test]
async fn lag_gives_resync() {
    use tokio_stream::wrappers::BroadcastStream;
    use tokio_stream::StreamExt;
    let (tx, rx) = tokio::sync::broadcast::channel(2);
    for n in 1..=5 {
        tx.send(Stamped {
            n,
            ev: RangeEvent::Values {
                values: BTreeMap::new(),
            },
        })
        .unwrap();
    }
    let mut s = BroadcastStream::new(rx);
    let first = frame(s.next().await.unwrap());
    assert_eq!(first.ev, RangeEvent::Resync);
    let next = frame(s.next().await.unwrap());
    assert_eq!(next.n, 4, "then the events that are still queued");
}

#[test]
fn dead_hosts_do_not_block() {
    let (h, f) = hub();
    let names: Vec<String> = (0..100).map(|i| format!("h{i}")).collect();
    for (i, n) in names.iter().enumerate() {
        if i % 10 == 0 {
            f.on(&format!("tcp://{n}:1340"), |_| {
                std::thread::sleep(Duration::from_millis(TIMEOUT_MS as u64));
                Err("timeout".into())
            });
        } else {
            f.on(&format!("tcp://{n}:1340"), |req| {
                if req == "STATUS" {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(OK.into())
            });
        }
    }
    // the provider is dead too: it waits a full timeout while the devices are polled
    f.on(REP, |_| {
        std::thread::sleep(Duration::from_millis(TIMEOUT_MS as u64));
        Err("timeout".into())
    });
    let r = range(names.iter().map(|n| ctl(n, &[])).collect());
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    let t = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| h.tick(&r, 0));
        // results arrive step by step: the live hosts show up while a dead one still waits
        std::thread::sleep(Duration::from_millis(200));
        let early = statuses(&mut rx);
        assert!(
            early.iter().filter(|e| e.1 == Health::Ok).count() >= 80,
            "{}",
            early.len()
        );
        assert!(
            early.iter().all(|e| e.1 == Health::Ok),
            "dead ones are still waiting"
        );
    });
    // 10 dead devices and the provider wait a timeout each, side by side: one after another they would take 11 s
    let bound = Duration::from_millis(TIMEOUT_MS as u64 + 500);
    assert!(t.elapsed() < bound, "{:?}", t.elapsed());
    let rest = statuses(&mut rx);
    assert_eq!(
        rest.iter().filter(|e| e.1 == Health::Unreachable).count(),
        10
    );
    let peak = f.peak.load(SeqCst);
    assert!((9..=16).contains(&peak), "{peak} calls at once");
}

#[test]
fn the_provider_is_polled_while_the_devices_are() {
    // a dead device waits 400 ms, a dead provider 800 ms (its read is tried twice): one cycle takes 800 ms, not 1200 ms
    let (h, f) = hub();
    let slow = |_: &str| -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(400));
        Err("timeout".into())
    };
    f.on("tcp://a:1340", slow);
    f.on(REP, slow);
    let r = range(vec![ctl("a", &["x"])]);
    let _c = h.client();
    h.connect(|| None);
    let t = Instant::now();
    h.tick(&r, 0);
    assert!(
        t.elapsed() < Duration::from_millis(1100),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn health_counts_from_the_reply_not_from_the_start_of_the_poll() {
    // the device answers after 2.1 s: from the start of the poll that reply is already slow
    let (h, f) = hub();
    f.on("tcp://a:1340", |req| {
        if req == "STATUS" {
            std::thread::sleep(Duration::from_millis(2100));
        }
        Ok(OK.into())
    });
    let r = range(vec![ctl("a", &[])]);
    let _c = h.client();
    h.connect(|| None);
    h.tick(&r, 0);
    assert_eq!(h.healths(&r)["a"], Health::Ok);
}

#[test]
fn one_limit_covers_every_request_of_the_hub() {
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| {
        std::thread::sleep(Duration::from_millis(30));
        Ok(OK.into())
    });
    let r = range(vec![ctl("a", &[])]);
    std::thread::scope(|s| {
        for _ in 0..40 {
            s.spawn(|| h.status(&r, "tcp://a:1340").unwrap());
        }
    });
    let peak = f.peak.load(SeqCst);
    assert!((2..=16).contains(&peak), "{peak} calls at once");
}

#[test]
fn polling_stops_with_last_sse_client() {
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let r = range(vec![ctl("a", &[])]);
    h.connect(|| None);
    let (c1, c2) = (h.client(), h.client());
    assert!(h.tick(&r, 0));
    drop(c1);
    assert!(h.tick(&r, 500), "one client is left");
    drop(c2);
    let n = f.opens();
    assert!(!h.tick(&r, 1_000));
    assert_eq!(f.opens(), n, "no socket opens with no client");
}

#[test]
fn a_page_that_closes_does_not_end_the_session_of_the_next_page() {
    // ferrofire-gpgu: only a disconnect request ends a session, never the close of a stream. A new page that opens
    // soon after the old one closed finds the session still on, and it polls as soon as its stream is counted.
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let r = range(vec![ctl("a", &[])]);
    h.connect(|| None);
    let old = h.client();
    assert!(h.tick(&r, 0));
    drop(old);
    assert!(
        h.connected(),
        "closing the old stream leaves the session on"
    );
    let _new = h.client();
    assert!(h.connected());
    assert!(h.tick(&r, 500), "the new page polls");
}

#[test]
fn address_outside_range_is_refused() {
    let (h, f) = hub();
    f.on("tcp://8.8.8.8:5555", |_| Ok(OK.into()));
    f.on(REP, |_| Ok(OK.into()));
    f.on("tcp://127.0.0.1:2222", |_| Ok(OK.into()));
    let mut r = range(vec![ctl("a", &[])]);
    r.reach.reach.insert("a".into(), "127.0.0.1:2222".into());
    // a reach address is not an address of the range: it only says where an endpoint of the range is dialed
    for ep in [
        "tcp://8.8.8.8:5555",
        "tcp://a:9999",
        "tcp://10.0.0.1:1340",
        "tcp://127.0.0.1:2222",
    ] {
        assert!(h.open(&r, ep).is_err(), "{ep}");
        assert!(!h.allowed(&r, ep), "{ep}");
    }
    assert_eq!(f.opens(), 0);
    for ep in [REP, "tcp://a:1340"] {
        assert!(h.open(&r, ep).is_ok(), "{ep}");
    }
}

#[test]
fn reach_rewrites_the_endpoint_that_is_dialed() {
    let (h, f) = hub();
    let mut r = range(vec![ctl("a", &["x"])]);
    r.reach.reach.insert("a".into(), "127.0.0.1:2222".into());
    r.reach.reach.insert("prov".into(), "127.0.0.1:3333".into());
    f.on("tcp://127.0.0.1:2222", |_| Ok(OK.into()));
    f.on("tcp://127.0.0.1:3333", |_| Ok("ACK=x,".into()));
    assert_eq!(h.status(&r, "tcp://a:1340").unwrap()["cycle"], 3);
    assert_eq!(h.query_tags(&r, REP).unwrap(), ["x"]);
    assert_eq!(
        *f.opened.lock().unwrap(),
        ["tcp://127.0.0.1:2222", "tcp://127.0.0.1:3333"]
    );
    h.reach(&r, "tcp://a:1340").unwrap();
    assert_eq!(*f.reached.lock().unwrap(), ["tcp://127.0.0.1:2222"]);
}

#[test]
fn reach_names_a_protocol_port_as_host_slash_protocol() {
    // `host` covers REP and control. `host/protocol` covers that protocol port. A protocol with no key is dialed as listed.
    let (h, f) = hub();
    let mut r = range(vec![ctl("a", &["x"])]);
    r.nodes[1].endpoints.protocols = vec![
        ("modbus".into(), "tcp://a:502".into()),
        ("dnp3".into(), "tcp://a:20000".into()),
    ];
    r.reach.reach.insert("a".into(), "127.0.0.1:2222".into());
    r.reach
        .reach
        .insert("a/modbus".into(), "127.0.0.1:2502".into());
    h.reach(&r, "tcp://a:502").unwrap();
    h.reach(&r, "tcp://a:20000").unwrap();
    h.reach(&r, "tcp://a:1340").unwrap();
    assert_eq!(
        *f.reached.lock().unwrap(),
        [
            "tcp://127.0.0.1:2502",
            "tcp://a:20000",
            "tcp://127.0.0.1:2222"
        ]
    );
}

/// Two providers: `a` is served by REP, `b` by REP2.
fn two_providers() -> Range {
    let mut r = range(vec![ctl("a", &["x"]), ctl("b", &["y"])]);
    r.nodes[2].endpoints.rep = Some(REP2.into());
    r.nodes.push(node(
        "prov2",
        "provider",
        Endpoints {
            rep: Some(REP2.into()),
            ..Default::default()
        },
        &[],
    ));
    r
}
const REP2: &str = "tcp://10.0.0.9:5555";

#[test]
fn a_second_provider_does_not_make_its_tags_gone() {
    let (h, f) = hub();
    let asked = Arc::new(Mutex::new(vec![]));
    let log = asked.clone();
    f.on(REP, move |req| {
        log.lock().unwrap().push(req.to_string());
        Ok("ACK=x:1,".into())
    });
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    f.on("tcp://b:1340", |_| Ok(OK.into()));
    let r = two_providers();
    let _c = h.client();
    h.connect(|| None);
    h.tick(&r, 0);
    h.tick(&r, 500);
    assert_eq!(*asked.lock().unwrap(), ["READ=x", "READ=x"]);
}

#[test]
fn sync_checks_the_devices_of_the_first_provider_only() {
    use ferrofire::studio::range::Query;
    let r = two_providers();
    let items = r.sync(&Query {
        tags: ["x".to_string()].into(),
    });
    assert!(
        items.iter().all(|i| i.kind != "missing_on_provider"),
        "{items:?}"
    );
}

#[test]
fn reconnect_runs_one_poll_thread() {
    let (h, f) = hub();
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let r = Arc::new(range(vec![ctl("a", &[])]));
    let _c = h.client();
    let mut rx = h.subscribe();
    let get = {
        let r = r.clone();
        move || Some(r.clone())
    };
    h.connect(get.clone());
    h.connect(get); // already connected: no second thread
    let t = Instant::now();
    loop {
        if !statuses(&mut rx).is_empty() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "no status event");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.disconnect();
    // the poll threads end and let go of the range
    let t = Instant::now();
    while Arc::strong_count(&r) > 1 {
        assert!(t.elapsed() < Duration::from_secs(5), "still polling");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[tokio::test]
async fn connect_then_sse_carries_range_events() {
    use tokio_stream::StreamExt;
    use tower::ServiceExt;
    let f = Arc::new(Fake::default());
    f.on("tcp://172.16.1.4:1340", |_| Ok(OK.into()));
    let (app, st, _d) = app(&f, "sse");
    // loaded, not connected: every host unreachable and no socket
    let (s, v) = go(&app, "GET", "/api/range").await;
    assert_eq!(
        (s, &v["connected"], &v["health"]["rtu-1"]),
        (200, &false.into(), &"unreachable".into())
    );
    let resp = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/events")
                .header("host", "localhost")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let mut body = resp.into_body().into_data_stream();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(f.opens(), 0, "a page listens, but nobody pressed Connect");
    assert_eq!(
        go(&app, "POST", "/api/range/connect").await,
        (200, serde_json::json!({"connected": true}))
    );
    let text = loop {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.next())
            .await
            .expect("no range event")
            .unwrap()
            .unwrap();
        let t = String::from_utf8_lossy(&chunk).to_string();
        // the hosts are polled at once, so rtu-1 is not always the first to report
        if t.contains("event: range") && t.contains(r#""host":"rtu-1""#) {
            break t;
        }
    };
    assert!(
        text.contains(r#""kind":"status""#) && text.contains(r#""host":"rtu-1""#),
        "{text}"
    );
    let (_, v) = go(&app, "GET", "/api/range").await;
    assert_eq!(
        (&v["connected"], &v["health"]["rtu-1"]),
        (&true.into(), &"ok".into())
    );
    let (s, v) = go(&app, "GET", "/api/range/events?since=0").await;
    assert_eq!(s, 200);
    assert!(v["events"].to_string().contains(r#""host":"rtu-1""#), "{v}");
    assert!(v["last"].as_u64().unwrap() >= 1);
    let (s, v) = go(&app, "GET", "/api/range/history").await;
    assert_eq!(s, 200);
    assert!(
        v["series"].is_object() && v["now_ms"].as_u64().unwrap() > 0,
        "{v}"
    );
    assert_eq!(
        go(&app, "GET", "/api/range/events?since=999").await.1["events"],
        serde_json::json!([])
    );
    // the page goes away: polling stops
    drop(body);
    // the poll thread may be inside a tick that began before the drop: let it finish (opens stop changing) before counting
    let mut n = f.opens();
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let now = f.opens();
        if now == n {
            break;
        }
        n = now;
    }
    std::thread::sleep(Duration::from_millis(1_200));
    assert_eq!(f.opens(), n, "no listener, no polling");
    assert_eq!(
        go(&app, "POST", "/api/range/disconnect").await.1["connected"],
        false
    );
    drop(st);
}

#[tokio::test]
async fn connect_without_a_range_is_404() {
    use clap::Parser;
    #[derive(Parser)]
    struct W {
        #[command(flatten)]
        a: ferrofire::studio::StudioArgs,
    }
    let d = std::env::temp_dir().join(format!("ff-live0-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let a = W::parse_from(["x", "--dir", d.to_str().unwrap()]).a;
    let app = ferrofire::studio::http::router(ferrofire::studio::state(&a).unwrap());
    for (m, u) in [
        ("POST", "/api/range/connect"),
        ("GET", "/api/range/events"),
        ("GET", "/api/range/history"),
    ] {
        assert_eq!(go(&app, m, u).await.0, 404, "{u}");
    }
}

// ---- the read-only test ladder and the sync route --------------------------------------------------------------

use ferrofire::studio::range_test::{ladder, Poll};

/// A device `a`: reads x and y, writes z, serves dnp3 and a control port.
fn dev() -> Range {
    let mut a = ctl("a", &["x", "y"]);
    a.endpoints.protocols = vec![("dnp3".into(), "tcp://a:20000".into())];
    a.config.as_mut().unwrap().outputs = vec!["z".into()];
    range(vec![a])
}

/// A provider that serves `tags`, each at 1, and a device control port with the given STATUS.
fn serve(f: &Fake, tags: &'static [&str], status: &'static str) {
    f.on(REP, move |req| match req.strip_prefix("READ=") {
        Some(t) => Ok(format!(
            "ACK={}",
            t.split(',').map(|t| format!("{t}:1,")).collect::<String>()
        )),
        None => Ok(format!(
            "ACK={}",
            tags.iter().map(|t| format!("{t},")).collect::<String>()
        )),
    });
    f.on("tcp://a:1340", move |_| Ok(status.into()));
}

fn steps(h: &RangeHub, r: &Range) -> Vec<(&'static str, bool)> {
    ladder(h, r, "a", Poll::Off)
        .unwrap()
        .iter()
        .map(|s| (s.step, s.ok))
        .collect()
}

#[test]
fn ladder_runs_every_step_that_has_its_inputs() {
    let (h, f) = hub();
    serve(&f, &["x", "y", "z"], OK);
    // a protocol port is closed: the provider and the control port are fine, so their steps still run
    f.closed.lock().unwrap().push("tcp://a:20000".into());
    let r = dev();
    let s = ladder(&h, &r, "a", Poll::Off).unwrap();
    assert_eq!(s.len(), 4, "{s:?}");
    assert!(!s[0].ok && s[0].detail.contains("tcp://a:20000: connection refused"));
    assert_eq!((s[0].status, s[0].kind), ("fail", Some("refused")));
    let hops: Vec<_> = s[0]
        .endpoints
        .iter()
        .map(|h| (h.endpoint.as_str(), h.status))
        .collect();
    assert_eq!(
        hops,
        [
            (REP, "ok"),
            ("tcp://a:1340", "ok"),
            ("tcp://a:20000", "refused")
        ]
    );
    assert!(s[1..].iter().all(|s| s.ok && s.status == "pass"));
    f.closed.lock().unwrap().clear();
    assert_eq!(
        steps(&h, &r),
        [
            ("reach", true),
            ("query", true),
            ("read_all", true),
            ("control", true)
        ]
    );
    // the provider fails QUERY: read_all has no tag list, the control port still answers
    f.on(REP, |_| Err("timeout".into()));
    let s = ladder(&h, &r, "a", Poll::Off).unwrap();
    let got: Vec<_> = s.iter().map(|s| (s.step, s.status)).collect();
    assert_eq!(
        got,
        [
            ("reach", "pass"),
            ("query", "fail"),
            ("read_all", "not_run"),
            ("control", "pass")
        ]
    );
    assert_eq!(
        (s[1].detail.as_str(), s[1].kind),
        ("timeout", Some("timeout"))
    );
    assert!(s[2].summary.contains("QUERY"));
}

#[test]
fn a_provider_that_does_not_connect_leaves_its_steps_not_run() {
    let (h, f) = hub();
    serve(&f, &["x", "y", "z"], OK);
    f.closed.lock().unwrap().push(REP.into());
    let s = ladder(&h, &dev(), "a", Poll::Off).unwrap();
    let got: Vec<_> = s.iter().map(|s| s.status).collect();
    assert_eq!(got, ["fail", "not_run", "not_run", "pass"]);
    assert!(s[1].summary.contains("did not accept a connection"));
    assert_eq!(s[1].endpoint.as_deref(), Some(REP));
    assert_eq!(f.opens(), 1, "only the control port was asked");
}

#[test]
fn ladder_reports_details_and_no_endpoint() {
    let (h, f) = hub();
    serve(&f, &["x", "y", "z"], OK);
    let s = ladder(&h, &dev(), "a", Poll::Off).unwrap();
    let d: Vec<&str> = s.iter().map(|s| s.detail.as_str()).collect();
    assert_eq!(d, ["3 endpoints", "3 tags", "3 of 3 tags read", "cycle 3"]);
    let t: Vec<_> = s.iter().map(|s| s.title).collect();
    assert_eq!(t[0], "Studio reaches the device");
    assert_eq!(t[3], "The device reports its status");
    // the provider host: reach and query only
    let p: Vec<_> = ladder(&h, &dev(), "prov", Poll::Off)
        .unwrap()
        .iter()
        .map(|s| s.step)
        .collect();
    assert_eq!(p, ["reach", "query"]);
    // a host with no endpoint has nothing to test
    let mut r = dev();
    r.nodes
        .push(node("plain", "plain", Endpoints::default(), &[]));
    let s = ladder(&h, &r, "plain", Poll::Off).unwrap();
    assert_eq!(s.len(), 1);
    assert!(!s[0].ok && s[0].detail.contains("no endpoint"));
    assert_eq!(s[0].kind, Some("no_endpoint"));
    assert!(ladder(&h, &r, "nope", Poll::Off).is_none());
}

#[test]
fn read_all_lists_missing_and_non_numeric() {
    let (h, f) = hub();
    f.on(REP, |req| match req {
        "QUERY=" => Ok("ACK=x,y,".into()),
        _ => Ok("ACK=x:1,y:abc,".into()),
    });
    f.on("tcp://a:1340", |_| Ok(OK.into()));
    let s = ladder(&h, &dev(), "a", Poll::Off).unwrap();
    assert_eq!(s.len(), 4, "control still runs after a failed read_all");
    assert_eq!(s[2].step, "read_all");
    assert!(!s[2].ok);
    assert_eq!(s[2].detail, "missing on the provider: z; not numeric: y");
    assert_eq!(
        (s[2].summary.as_str(), s[2].kind),
        ("1 of 3 tags read", Some("missing_on_provider"))
    );
    let items: Vec<_> = s[2].items.iter().map(|i| i.tag.as_str()).collect();
    assert_eq!(items, ["z", "y"]);
    assert!(s[2].items[0].error.contains("does not serve"));
    assert!(s[2].items[1].error.contains("not a number"));
    assert!(s[3].ok);
}

#[test]
fn control_step_needs_provider_ok() {
    let (h, f) = hub();
    serve(
        &f,
        &["x", "y", "z"],
        r#"ACK={"provider_ok":false,"cycle":9}"#,
    );
    let s = ladder(&h, &dev(), "a", Poll::Off).unwrap();
    assert_eq!((s[3].step, s[3].ok), ("control", false));
    assert_eq!(s[3].detail, "the device cannot reach its provider");
    // the control port does not answer
    f.on("tcp://a:1340", |_| Err("timeout".into()));
    assert_eq!(
        ladder(&h, &dev(), "a", Poll::Off).unwrap()[3].detail,
        "timeout"
    );
}

#[test]
fn reach_fails_on_closed_port() {
    use crate::common::ports;
    use ferrofire::studio::range_live::Net as Real;
    let port = ports::free_port();
    let ep = format!("tcp://127.0.0.1:{port}");
    assert!(Real.reach(&ep).is_err());
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert!(Real.reach(&ep).is_ok());
    drop(l);
    for bad in [
        "udp://127.0.0.1:5000",
        "tcp://nonsense",
        "127.0.0.1:80",
        "tcp://localhost:80",
        "tcp://evil.example:502",
    ] {
        assert!(Real.reach(bad).is_err(), "{bad}");
        assert!(Real.open(bad).is_err(), "{bad}: no lookup, no socket");
    }
}

fn soap_tags() -> Vec<String> {
    let r = ferrofire::studio::range::load(std::path::Path::new(SOAP));
    r.config_tags().into_iter().map(|t| t.name).collect()
}

fn provider_of_soap(f: &Fake, extra: &[&str], without: &str) {
    let mut tags: Vec<String> = soap_tags().into_iter().filter(|t| t != without).collect();
    tags.extend(extra.iter().map(|t| t.to_string()));
    f.on("tcp://172.16.1.2:5555", move |req| {
        match req.strip_prefix("READ=") {
            Some(t) => Ok(format!(
                "ACK={}",
                t.split(',').map(|t| format!("{t}:1,")).collect::<String>()
            )),
            None => Ok(format!(
                "ACK={}",
                tags.iter().map(|t| format!("{t},")).collect::<String>()
            )),
        }
    });
}

#[tokio::test]
async fn sync_route_groups_by_severity() {
    let f = Arc::new(Fake::default());
    provider_of_soap(&f, &["zz.extra"], "bus-alert.active");
    let (app, _st, _d) = app(&f, "sync");
    // not connected: the endpoint drift only, and no socket
    let (s, v) = go(&app, "GET", "/api/range/sync").await;
    assert_eq!(s, 200);
    assert_eq!((&v["live"], &v["error"]), (&false.into(), &false.into()));
    assert_eq!(
        v["groups"],
        serde_json::json!({"error": [], "warn": [], "info": []})
    );
    assert_eq!(f.sockets(), 0);
    go(&app, "POST", "/api/range/connect").await;
    let (_, v) = go(&app, "GET", "/api/range/sync").await;
    assert_eq!((&v["live"], &v["error"]), (&true.into(), &true.into()));
    let kinds = |g: &str| -> std::collections::BTreeSet<String> {
        v["groups"][g]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(kinds("error"), ["missing_on_provider".to_string()].into());
    assert!(v["groups"]["error"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| i["tag"] == "bus-alert.active" && i["severity"] == "error"));
    assert_eq!(kinds("warn"), Default::default());
    assert_eq!(v["groups"]["info"].as_array().unwrap().len(), 1);
    assert_eq!(v["groups"]["info"][0]["tag"], "zz.extra");
    // a provider that does not answer: the report says why and still lists the endpoint drift
    f.on("tcp://172.16.1.2:5555", |_| Err("timeout".into()));
    let (s, v) = go(&app, "GET", "/api/range/sync").await;
    assert_eq!(
        (s, &v["live"], &v["provider_error"]),
        (200, &false.into(), &"timeout".into())
    );
    go(&app, "POST", "/api/range/disconnect").await;
}

#[tokio::test]
async fn unknown_host_is_404_and_no_socket() {
    let f = Arc::new(Fake::default());
    provider_of_soap(&f, &[], "");
    f.on("tcp://172.16.1.4:1340", |_| Ok(OK.into()));
    let (app, _st, _d) = app(&f, "unknown");
    // the host is unknown, then known but Studio is not connected: nothing opens either way
    assert_eq!(go(&app, "POST", "/api/range/nope/test").await.0, 404);
    assert_eq!(go(&app, "POST", "/api/range/rtu-1/test").await.0, 409);
    go(&app, "POST", "/api/range/connect").await;
    assert_eq!(go(&app, "POST", "/api/range/nope/test").await.0, 404);
    assert_eq!(f.sockets(), 0);
    // connected: the ladder of rtu-1 runs
    let (s, v) = go(&app, "POST", "/api/range/rtu-1/test").await;
    assert_eq!(
        (s, &v["host"], &v["ok"]),
        (200, &"rtu-1".into(), &true.into())
    );
    let names: Vec<_> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["step"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["reach", "query", "read_all", "control"]);
    // a failed step makes ok false
    f.closed
        .lock()
        .unwrap()
        .push("tcp://172.16.1.4:1340".into());
    let (_, v) = go(&app, "POST", "/api/range/rtu-1/test").await;
    // the control port is down: reach fails and control does not run; the provider steps still ran
    let st = v["steps"].as_array().unwrap();
    let got: Vec<_> = st.iter().map(|s| s["status"].as_str().unwrap()).collect();
    assert_eq!(
        (&v["ok"], got),
        (&false.into(), vec!["fail", "pass", "pass", "not_run"])
    );
    go(&app, "POST", "/api/range/disconnect").await;
}

// ---- write and moved events ------------------------------------------------------------------------------------

use ferrofire::studio::range_live::{moved, Sent};
use serde_json::{json, Value};

fn entry(seq: u64, tag: &str, value: Value, state: &str) -> Value {
    json!({"seq": seq, "t_ms": 1000 + seq, "by": "ryan", "via": "tui", "tag": tag, "value": value,
           "state": state, "reason": if state == "rejected" { "out of range" } else { "" }})
}

/// A device `a` whose ledger the test edits, and a provider whose values it sets.
struct World {
    h: Arc<RangeHub>,
    r: Range,
    ledger: Arc<Mutex<Vec<Value>>>,
    asked: Arc<Mutex<Vec<String>>>,
    uptime: Arc<Mutex<u64>>,
    /// The time of the last tick: a ledger entry without a real `t_ms` is written then.
    at: u64,
    vals: Arc<Mutex<BTreeMap<String, f64>>>,
    rx: tokio::sync::broadcast::Receiver<Stamped>,
    _c: ferrofire::studio::range_live::Client,
}

fn world(tags: &[&str]) -> World {
    let (h, f) = hub();
    let ledger: Arc<Mutex<Vec<Value>>> = Arc::default();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let uptime = Arc::new(Mutex::new(1_000));
    let vals: Arc<Mutex<BTreeMap<String, f64>>> = Arc::new(Mutex::new(
        tags.iter().map(|t| (t.to_string(), 0.0)).collect(),
    ));
    let (l, a, u) = (ledger.clone(), asked.clone(), uptime.clone());
    f.on("tcp://a:1340", move |req| {
        a.lock().unwrap().push(req.into());
        match req.strip_prefix("LOG=") {
            None => Ok(format!(
                r#"ACK={{"provider_ok":true,"cycle":1,"uptime_ms":{}}}"#,
                u.lock().unwrap()
            )),
            Some(n) => {
                let n: u64 = n.parse().unwrap();
                let all = l.lock().unwrap();
                let rows: Vec<&Value> = all
                    .iter()
                    .filter(|e| e["seq"].as_u64().unwrap() > n)
                    .collect();
                Ok(format!("ACK={}", json!(rows)))
            }
        }
    });
    let v = vals.clone();
    f.on(REP, move |req| {
        let v = v.lock().unwrap();
        let rows: String = req
            .strip_prefix("READ=")
            .unwrap()
            .split(',')
            .map(|t| format!("{t}:{},", v[t]))
            .collect();
        Ok(format!("ACK={rows}"))
    });
    let r = range(vec![ctl("a", tags)]);
    let c = h.client();
    h.connect(|| None);
    let rx = h.subscribe();
    World {
        h,
        r,
        ledger,
        asked,
        uptime,
        at: 0,
        vals,
        rx,
        _c: c,
    }
}

impl World {
    fn tick(&mut self, t: u64) -> Vec<RangeEvent> {
        // the device runs on between two polls
        *self.uptime.lock().unwrap() += t.saturating_sub(self.at);
        self.at = t;
        self.h.tick(&self.r, t);
        let mut v = vec![];
        while let Ok(s) = self.rx.try_recv() {
            v.push(s.ev);
        }
        v
    }
    fn set(&self, tag: &str, x: f64) {
        self.vals.lock().unwrap().insert(tag.into(), x);
    }
    fn log(&self, mut e: Value) {
        if e["t_ms"].as_u64().unwrap() < 1_000_000 {
            e["t_ms"] = json!(self.h.wall0_ms() + self.at);
        }
        let mut l = self.ledger.lock().unwrap();
        l.retain(|o| o["seq"] != e["seq"]);
        l.push(e);
    }
}

fn writes(ev: &[RangeEvent]) -> Vec<&RangeEvent> {
    ev.iter()
        .filter(|e| matches!(e, RangeEvent::Write { .. }))
        .collect()
}

fn moves(ev: &[RangeEvent]) -> Vec<(u64, String, f64, f64, u64)> {
    ev.iter()
        .filter_map(|e| match e {
            RangeEvent::Moved {
                write_seq,
                tag,
                before,
                after,
                dt_ms,
                ..
            } => Some((*write_seq, tag.clone(), *before, *after, *dt_ms)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_repeated_command_replaces_the_event_of_the_one_before() {
    let mut w = world(&["x"]);
    w.log(entry(1, "x", json!(1.0), "acked"));
    let rep = |seq: u64, tag: &str, count: u64| {
        let mut e = entry(seq, tag, json!(1.0), "acked");
        (e["first"], e["count"], e["reason"]) = (json!(2), json!(count), json!("local"));
        e
    };
    w.log(rep(2, "x", 1));
    w.log(rep(3, "y", 1));
    w.tick(0);
    w.log(rep(6, "x", 4));
    let ev = w.tick(500);
    let RangeEvent::Write {
        seq, first, count, ..
    } = writes(&ev)[0]
    else {
        panic!()
    };
    assert_eq!((*seq, *first, *count), (6, Some(2), Some(4)));
    let kept: Vec<u64> = (w.h.events_since(0).0.iter())
        .filter_map(|e| match e.ev {
            RangeEvent::Write { seq, .. } => Some(seq),
            _ => None,
        })
        .collect();
    assert_eq!(kept, [1, 3, 6], "a loop cannot flush the log");
}

#[test]
fn repeats_of_many_tags_leave_the_other_events_in_the_log() {
    let mut w = world(&["x"]);
    w.log(entry(1, "x", json!(1.0), "acked"));
    for i in 2..1_000 {
        // each one starts a run of its own: another tag, or the same tag by somebody else
        let mut e = entry(i, &format!("t{}", i % 90), json!(1.0), "acked");
        (e["first"], e["count"]) = (json!(i), json!(1));
        (e["by"], e["reason"]) = (json!(format!("by{i}")), json!("local"));
        w.log(e);
    }
    w.tick(0);
    let kept: Vec<u64> = (w.h.events_since(0).0.iter())
        .filter_map(|e| match e.ev {
            RangeEvent::Write { seq, .. } => Some(seq),
            _ => None,
        })
        .collect();
    assert_eq!((kept[0], *kept.last().unwrap()), (1, 999));
    assert_eq!(kept.len(), 1 + LOG_CAP / 4);
}

#[test]
fn write_event_for_each_ledger_entry_once() {
    let mut w = world(&["x"]);
    w.log(entry(1, "x", json!(80.0), "acked"));
    let ev = w.tick(0);
    let RangeEvent::Write {
        seq,
        t_ms,
        host,
        by,
        via,
        tag,
        value,
        state,
        reason,
        point: None,
        first: None,
        count: None,
        source: Source::Control,
    } = writes(&ev)[0].clone()
    else {
        panic!()
    };
    assert_eq!(
        (
            seq,
            t_ms,
            host.as_str(),
            by.as_str(),
            via.as_str(),
            tag.as_str(),
            value,
            state.as_str(),
            reason.as_str()
        ),
        (
            1,
            w.h.wall0_ms(),
            "a",
            "ryan",
            "tui",
            "x",
            json!(80.0),
            "acked",
            ""
        )
    );
    assert_eq!(writes(&ev).len(), 1);
    // polled again and again: nothing new
    for t in [500, 1_000, 1_500] {
        assert!(writes(&w.tick(t)).is_empty());
    }
    w.log(entry(2, "x", json!(true), "acked"));
    let ev = w.tick(2_000);
    assert_eq!(writes(&ev).len(), 1);
    assert!(
        matches!(writes(&ev)[0], RangeEvent::Write { seq: 2, value, .. } if *value == json!(true))
    );
}

#[test]
fn a_device_cannot_send_long_text_into_a_write_event() {
    let mut w = world(&["x"]);
    let long = "é".repeat(1000);
    let mut e = entry(1, "x", json!(1.0), "rejected");
    for k in ["by", "via", "tag", "reason"] {
        e[k] = json!(long);
    }
    w.log(e);
    let ev = w.tick(0);
    let RangeEvent::Write {
        by,
        via,
        tag,
        reason,
        ..
    } = writes(&ev)[0].clone()
    else {
        panic!()
    };
    let n = |s: &str| s.chars().count();
    assert_eq!((n(&by), n(&via), n(&tag), n(&reason)), (64, 16, 128, 256));
}

#[test]
fn state_change_updates_the_same_seq() {
    let mut w = world(&["x"]);
    w.log(entry(1, "x", json!(5.0), "queued"));
    let st = |ev: &[RangeEvent]| -> Vec<(u64, String, String)> {
        writes(ev)
            .into_iter()
            .map(|e| match e {
                RangeEvent::Write {
                    seq, state, reason, ..
                } => (*seq, state.clone(), reason.clone()),
                _ => unreachable!(),
            })
            .collect()
    };
    assert_eq!(st(&w.tick(0)), [(1, "queued".into(), "".into())]);
    assert!(st(&w.tick(500)).is_empty(), "still queued");
    // a queued entry is asked for again, from just below it
    assert_eq!(w.asked.lock().unwrap().last().unwrap(), "LOG=0");
    w.log(entry(1, "x", json!(5.0), "rejected"));
    assert_eq!(
        st(&w.tick(1_000)),
        [(1, "rejected".into(), "out of range".into())]
    );
    assert!(st(&w.tick(1_500)).is_empty());
    assert_eq!(
        w.asked.lock().unwrap().last().unwrap(),
        "LOG=1",
        "a final entry is not asked for again"
    );
    // a rejected write starts no moved window
    w.set("x", 50.0);
    assert!(moves(&w.tick(2_000)).is_empty());
}

#[test]
fn restart_resets_the_log() {
    let mut w = world(&["x"]);
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.log(entry(2, "x", json!(2.0), "acked"));
    assert_eq!(writes(&w.tick(0)).len(), 2);
    // the device restarts: its uptime is lower and its ledger starts again at 1
    *w.uptime.lock().unwrap() = 10;
    w.ledger.lock().unwrap().clear();
    w.log(entry(1, "x", json!(9.0), "acked"));
    let ev = w.tick(500);
    assert_eq!(w.asked.lock().unwrap().last().unwrap(), "LOG=0");
    assert!(
        matches!(writes(&ev)[0], RangeEvent::Write { seq: 1, value, .. } if *value == json!(9.0))
    );
}

#[test]
fn moved_threshold_edges() {
    let m = |b: f64, a: f64, range: f64, noise: f64| {
        let before = BTreeMap::from([("t".to_string(), b)]);
        let after = BTreeMap::from([("t".to_string(), a)]);
        moved(&before, &after, |_| (range, noise)).len()
    };
    // 2 % of a range of 50 is 1.0: exactly at is not moved, just above is, just below is not
    assert_eq!(m(0.0, 1.0, 50.0, 0.0), 0);
    assert_eq!(m(0.0, 1.0 + 1e-9, 50.0, 0.0), 1);
    assert_eq!(m(0.0, 1.0 - 1e-9, 50.0, 0.0), 0);
    assert_eq!(m(1.0, 0.0, 50.0, 0.0), 0, "down as well");
    assert_eq!(m(1.0 + 1e-9, 0.0, 50.0, 0.0), 1);
    // noise of 1.0 makes the threshold 3.0, more than the 2 %
    assert_eq!(m(0.0, 3.0, 50.0, 1.0), 0);
    assert_eq!(m(0.0, 3.0 + 1e-9, 50.0, 1.0), 1);
    assert_eq!(m(0.0, 2.9, 50.0, 1.0), 0);
    // no change is never a move, even with no range and no noise
    assert_eq!(m(4.0, 4.0, 0.0, 0.0), 0);
    // a tag that was not in `before` is skipped
    let after = BTreeMap::from([("new".to_string(), 9.0)]);
    assert!(moved(&BTreeMap::new(), &after, |_| (10.0, 0.0)).is_empty());
}

#[test]
fn top_five_by_relative_change() {
    // seven tags move by 10 .. 70, each on a range of 100: the five biggest, biggest first
    let before: BTreeMap<String, f64> = (1..=7).map(|i| (format!("t{i}"), 0.0)).collect();
    let after: BTreeMap<String, f64> = (1..=7)
        .map(|i| (format!("t{i}"), i as f64 * 10.0))
        .collect();
    let got = moved(&before, &after, |_| (100.0, 0.0));
    let tags: Vec<&str> = got.iter().map(|m| m.tag.as_str()).collect();
    assert_eq!(tags, ["t7", "t6", "t5", "t4", "t3"]);
    assert_eq!((got[0].before, got[0].after), (0.0, 70.0));
    assert!((got[0].rel - 0.7).abs() < 1e-12);
    // relative to the range of each tag: a small move of a narrow tag beats a larger move of a wide one
    let before = BTreeMap::from([("wide".to_string(), 0.0), ("narrow".to_string(), 0.0)]);
    let after = BTreeMap::from([("wide".to_string(), 50.0), ("narrow".to_string(), 2.0)]);
    let got = moved(&before, &after, |t| {
        if t == "wide" {
            (1000.0, 0.0)
        } else {
            (2.0, 0.0)
        }
    });
    assert_eq!(
        got.iter().map(|m| m.tag.as_str()).collect::<Vec<_>>(),
        ["narrow", "wide"]
    );
    // equal changes sort by name
    let after = BTreeMap::from([("b".to_string(), 5.0), ("a".to_string(), 5.0)]);
    let before = BTreeMap::from([("b".to_string(), 0.0), ("a".to_string(), 0.0)]);
    let got = moved(&before, &after, |_| (10.0, 0.0));
    assert_eq!(
        got.iter().map(|m| m.tag.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
}

#[test]
fn a_write_then_a_value_step_gives_one_write_and_moved() {
    let mut w = world(&["x", "y", "quiet"]);
    assert!(moves(&w.tick(0)).is_empty());
    w.log(entry(1, "x", json!(80.0), "acked"));
    w.set("x", 80.0);
    let ev = w.tick(500);
    assert_eq!(writes(&ev).len(), 1);
    assert_eq!(moves(&ev), [(1, "x".to_string(), 0.0, 80.0, 500)]);
    // a second tag follows a second later; x is not told again
    w.set("y", 12.0);
    assert_eq!(
        moves(&w.tick(1_500)),
        [(1, "y".to_string(), 0.0, 12.0, 1_500)]
    );
    assert!(moves(&w.tick(2_000)).is_empty());
    // x changes again: told again, with the new value
    w.set("x", 90.0);
    assert_eq!(
        moves(&w.tick(2_500)),
        [(1, "x".to_string(), 0.0, 90.0, 2_500)]
    );
}

#[test]
fn a_provider_poll_between_write_and_ack_still_shows_the_move() {
    let mut w = world(&["x"]);
    w.tick(0);
    w.tick(500);
    // the write arrives at 600 (on the clock of the hub); the provider takes it, and a poll reads the new value
    // before the device shows the ack
    let t = w.h.wall0_ms() + 600;
    let mut e = entry(1, "x", json!(80.0), "queued");
    e["t_ms"] = json!(t);
    w.log(e.clone());
    w.set("x", 80.0);
    assert!(
        moves(&w.tick(1_000)).is_empty(),
        "queued: nothing watched yet"
    );
    e["state"] = json!("acked");
    w.log(e);
    // dt counts from the write, not from the ack seen
    assert_eq!(
        moves(&w.tick(1_500)),
        [(1, "x".to_string(), 0.0, 80.0, 900)]
    );
}

/// A write that the device stamped `t` after the time 0 of the hub, acked at the next tick.
fn dt_of_write_stamped(t: i64) -> Vec<(u64, String, f64, f64, u64)> {
    let mut w = world(&["x"]);
    w.tick(0);
    w.tick(20_000);
    let mut e = entry(1, "x", json!(80.0), "acked");
    e["t_ms"] = json!((w.h.wall0_ms() as i64 + t) as u64);
    w.log(e);
    w.set("x", 80.0);
    moves(&w.tick(20_500))
}

#[test]
fn a_device_clock_off_from_ours_is_held_inside_the_window() {
    // ahead: the write cannot be after the ack seen, so the stamp is not trusted: the span is the whole window
    assert_eq!(dt_of_write_stamped(90_000)[0].4, 10_000);
    // behind by a minute: no older than the window
    assert_eq!(dt_of_write_stamped(-40_000)[0].4, 10_000);
    // a write at 15 s: the read at 20 s is after it, so the read of 0 s is the one before
    assert_eq!(
        dt_of_write_stamped(15_000)[0],
        (1, "x".into(), 0.0, 80.0, 5_500)
    );
}

#[test]
fn a_clock_ahead_does_not_hide_a_move_that_a_poll_read_before_the_ack() {
    let mut w = world(&["x"]);
    w.tick(0);
    w.tick(500);
    // the device clock runs 5 s ahead: its stamp is after the ack that is seen
    let mut e = entry(1, "x", json!(80.0), "queued");
    e["t_ms"] = json!(w.h.wall0_ms() + 600 + 5_000);
    w.log(e.clone());
    w.set("x", 80.0);
    w.tick(1_000); // a poll reads the new value before the ack shows
    e["state"] = json!("acked");
    w.log(e);
    let got = moves(&w.tick(1_500));
    assert_eq!(got.len(), 1, "the move is shown");
    assert_eq!((got[0].2, got[0].3), (0.0, 80.0));
}

#[test]
fn a_read_a_window_old_is_kept() {
    let mut w = world(&["x"]);
    w.set("x", 5.0);
    w.tick(500);
    w.set("x", 80.0);
    w.tick(10_500);
    // the write is held to 1 000 (a window before the ack seen): the read at 500 is exactly one window old, and still there
    let mut e = entry(1, "x", json!(80.0), "acked");
    e["t_ms"] = json!(w.h.wall0_ms() + 700);
    w.log(e);
    assert_eq!(
        moves(&w.tick(11_000)),
        [(1, "x".to_string(), 5.0, 80.0, 10_000)]
    );
}

#[test]
fn the_read_at_the_write_time_is_the_one_before_it() {
    let mut w = world(&["x"]);
    w.tick(500);
    w.set("x", 5.0);
    w.tick(1_000);
    w.set("x", 80.0);
    w.tick(2_000);
    // stamped at 1 000, the time of the read that saw x at 5
    let mut e = entry(1, "x", json!(80.0), "acked");
    e["t_ms"] = json!(w.h.wall0_ms() + 1_000);
    w.log(e);
    assert_eq!(
        moves(&w.tick(2_500)),
        [(1, "x".to_string(), 5.0, 80.0, 1_500)]
    );
}

#[test]
fn window_ends_after_10s_fake_clock() {
    let mut w = world(&["x", "y"]);
    w.tick(0);
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.tick(1_000);
    // exactly 10 s after the ack: still watched
    w.set("x", 40.0);
    assert_eq!(moves(&w.tick(11_000)).len(), 1);
    // 1 ms later: not watched
    w.set("y", 40.0);
    assert!(moves(&w.tick(11_001)).is_empty());
}

#[test]
fn two_writes_overlap_both_listed() {
    let mut w = world(&["x", "z"]);
    w.tick(0);
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.tick(500);
    w.log(entry(2, "x", json!(2.0), "acked"));
    w.tick(1_000);
    w.set("z", 30.0);
    let mut m = moves(&w.tick(1_500));
    m.sort_by_key(|m| m.0);
    assert_eq!(
        m,
        [
            (1, "z".to_string(), 0.0, 30.0, 1_500),
            (2, "z".to_string(), 0.0, 30.0, 1_000)
        ]
    );
}

/// `x` drives `near` and `z` drives `far`; both drive `both`.
const DEPS: &str = "version: 1\ndt: 0.1\ninputs:\n  x: {type: analog}\n  z: {type: analog}\noutputs:\n  x: {type: analog}\n  z: {type: analog}\n  near: {type: analog, expr: x}\n  far: {type: analog, expr: z}\n  both: {type: analog, expr: x + z}\n";

/// (write, tag, by time only) of each moved event after a write to `x` and one to `z`, then a step of every tag.
fn two_writers(model: Option<&str>) -> Vec<(u64, String, bool)> {
    let tags = ["x", "z", "near", "far", "both"];
    let mut w = world(&tags);
    w.r.deps = model.map(|y| Arc::new(ferrofire::model::Model::load(y).unwrap().deps()));
    w.tick(0);
    w.log(entry(1, "x", json!(80.0), "acked"));
    w.log(entry(2, "z", json!(80.0), "acked"));
    w.tick(500);
    tags.iter().for_each(|t| w.set(t, 80.0));
    let mut got: Vec<_> = (w.tick(1_000).iter())
        .filter_map(|e| match e {
            RangeEvent::Moved {
                write_seq,
                tag,
                by_time,
                ..
            } => Some((*write_seq, tag.clone(), *by_time)),
            _ => None,
        })
        .collect();
    got.sort();
    got
}

#[test]
fn with_a_model_a_tag_is_listed_only_under_the_writes_it_depends_on() {
    let row = |s, t: &str| (s, t.to_string(), false);
    assert_eq!(
        two_writers(Some(DEPS)),
        [
            row(1, "both"),
            row(1, "near"),
            row(1, "x"),
            row(2, "both"),
            row(2, "far"),
            row(2, "z"),
        ]
    );
}

#[test]
fn without_a_model_for_the_tags_the_list_is_by_time_only() {
    for model in [
        None,
        Some("version: 1\ndt: 0.1\ninputs:\n  x: {type: analog}\n"),
    ] {
        let got = two_writers(model);
        assert_eq!(got.len(), 10, "{model:?}: every tag under both writes");
        assert!(got.iter().all(|m| m.2), "{got:?}");
    }
}

#[test]
fn a_moved_event_carries_the_relative_change() {
    let mut w = world(&["x", "big", "small"]);
    // each tag swings once over 0 .. 100, then rests long enough that its noise is gone
    for (i, v) in [0.0, 100.0, 0.0].into_iter().enumerate() {
        w.set("big", v);
        w.set("small", v);
        for k in 0..21 {
            w.tick((i as u64 * 21 + k) * 250);
        }
    }
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.tick(20_000);
    w.set("big", 100.0);
    w.set("small", 40.0);
    let rel: BTreeMap<String, f64> = (w.tick(20_500).iter())
        .filter_map(|e| match e {
            RangeEvent::Moved { tag, rel, .. } => Some((tag.clone(), *rel)),
            _ => None,
        })
        .collect();
    assert!(
        (rel["big"] - 1.0).abs() < 1e-9 && (rel["small"] - 0.4).abs() < 1e-9,
        "{rel:?}"
    );
}

#[test]
fn noise_hides_a_wobbling_tag() {
    let mut w = world(&["x", "wobble", "calm", "level"]);
    w.set("level", 50.0); // steady, far from 0
                          // wobble swings between 0 and 10 each poll: its noise is large, so a step of 10 is no news
    for (i, t) in (0..10).map(|i| (i, i * 500)) {
        w.set("wobble", if i % 2 == 0 { 0.0 } else { 10.0 });
        w.tick(t);
    }
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.tick(5_000);
    w.set("wobble", 0.0);
    w.set("calm", 10.0);
    w.set("level", 60.0);
    let m = moves(&w.tick(5_500));
    let mut tags: Vec<_> = m.iter().map(|m| m.1.as_str()).collect();
    tags.sort_unstable();
    assert_eq!(tags, ["calm", "level"]);
}

#[test]
fn an_on_off_tag_that_was_just_toggled_is_still_listed() {
    let mut w = world(&["start", "motor"]);
    // an operator stops and starts the motor a few times, then a write starts it: a poll reads it before the ack
    for (i, v) in [1.0, 0.0, 1.0, 0.0].into_iter().enumerate() {
        w.set("motor", v);
        w.tick(i as u64 * 500);
    }
    w.set("motor", 1.0);
    let mut e = entry(1, "start", json!(true), "queued");
    e["t_ms"] = json!(w.h.wall0_ms() + 1_600);
    w.log(e.clone());
    assert!(moves(&w.tick(2_000)).is_empty());
    e["state"] = json!("acked");
    w.log(e);
    assert_eq!(
        moves(&w.tick(2_500)),
        [(1, "motor".to_string(), 0.0, 1.0, 900)]
    );
}

#[test]
fn history_holds_each_change_with_its_wall_time() {
    let mut w = world(&["x", "y"]);
    w.tick(0);
    w.set("x", 5.0);
    w.tick(1_000);
    w.tick(2_000);
    let (h, now) = w.h.history();
    let t0 = w.h.wall0_ms();
    // the first poll is stamped with the real hub clock, a few ms after t0
    let vals = |tag: &str| h[tag].iter().map(|p| p.1).collect::<Vec<_>>();
    assert_eq!(vals("x"), [0.0, 5.0], "only changes are kept");
    assert_eq!(vals("y"), [0.0]);
    assert!((t0..t0 + 500).contains(&h["x"][0].0));
    assert_eq!(h["x"][1].0, t0 + 1_000, "the time of the poll that saw it");
    assert!(now >= t0, "the server clock is a unix time");
}

#[test]
fn history_starts_empty_on_a_new_connect() {
    let mut w = world(&["x"]);
    w.tick(0);
    assert!(!w.h.history().0.is_empty());
    w.h.disconnect();
    w.h.connect(|| None);
    assert!(
        w.h.history().0.is_empty(),
        "the last session's values are gone"
    );
}

#[test]
fn events_since_returns_at_most_500() {
    let mut w = world(&["x"]);
    for seq in 1..=600 {
        w.log(entry(seq, "x", json!(1.0), "acked"));
    }
    w.tick(0);
    let (all, last) = w.h.events_since(0);
    assert_eq!(all.len(), 500, "the ring keeps the last 500");
    let tail = all.last().unwrap().n;
    assert!(
        last >= tail,
        "the last number also counts the values events"
    );
    assert_eq!(
        all[0].n,
        tail - 499,
        "the oldest are dropped, the rest follow each other"
    );
    assert_eq!(w.h.events_since(tail - 3).0.len(), 3);
    assert!(w.h.events_since(last).0.is_empty());
}

#[test]
fn write_event_json_shape() {
    let e = Stamped {
        n: 7,
        ev: RangeEvent::Write {
            seq: 3,
            t_ms: 9,
            host: "a".into(),
            by: "ryan".into(),
            via: "tui".into(),
            tag: "x".into(),
            point: None,
            value: json!(true),
            state: "acked".into(),
            reason: String::new(),
            first: None,
            count: None,
            source: Source::NoSource,
        },
    };
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        json!({"n":7,"kind":"write","seq":3,"t_ms":9,"host":"a","by":"ryan","via":"tui","tag":"x","value":true,"state":"acked","source":"no_source"})
    );
    let m = Stamped {
        n: 8,
        ev: RangeEvent::Moved {
            write_seq: 3,
            host: "a".into(),
            tag: "y".into(),
            before: 1.0,
            after: 2.0,
            dt_ms: 40,
            rel: 0.5,
            by_time: false,
        },
    };
    assert_eq!(
        serde_json::to_value(&m).unwrap(),
        json!({"n":8,"kind":"moved","write_seq":3,"host":"a","tag":"y","before":1.0,"after":2.0,"dt_ms":40,"rel":0.5})
    );
}

#[test]
fn no_reply_then_acked_still_shows_and_watches() {
    let mut w = world(&["x"]);
    w.tick(0);
    w.log(entry(1, "x", json!(5.0), "no_reply"));
    let ev = w.tick(500);
    assert!(matches!(writes(&ev)[0], RangeEvent::Write { state, .. } if state == "no_reply"));
    // the write was queued after all: the ledger moves it to acked
    w.log(entry(1, "x", json!(5.0), "acked"));
    let ev = w.tick(1_000);
    assert!(matches!(writes(&ev)[0], RangeEvent::Write { state, .. } if state == "acked"));
    w.set("x", 50.0);
    assert_eq!(moves(&w.tick(1_500)).len(), 1, "the acked write is watched");
}

#[test]
fn history_on_the_first_poll_starts_no_watch() {
    let mut w = world(&["x"]);
    for s in 1..=3 {
        w.log(entry(s, "x", json!(1.0), "acked"));
    }
    assert_eq!(writes(&w.tick(0)).len(), 3, "old writes still show");
    w.set("x", 50.0);
    assert!(moves(&w.tick(500)).is_empty(), "but nothing is watched");
    // a write after that is watched
    w.log(entry(4, "x", json!(2.0), "acked"));
    w.tick(1_000);
    w.set("x", 90.0);
    assert_eq!(moves(&w.tick(1_500)).len(), 1);
}

#[test]
fn a_float_wobble_is_not_a_move() {
    let mut w = world(&["x"]);
    w.set("x", 0.9929999999999999);
    w.tick(0);
    w.log(entry(1, "x", json!(1.0), "acked"));
    w.tick(500);
    w.set("x", 0.993);
    assert!(moves(&w.tick(1_000)).is_empty());
}

#[test]
fn a_local_ack_starts_no_watch() {
    let mut w = world(&["x"]);
    w.tick(0);
    let mut e = entry(1, "x", json!(5.0), "acked");
    e["reason"] = json!("local");
    w.log(e);
    assert_eq!(writes(&w.tick(500)).len(), 1);
    w.set("x", 50.0);
    assert!(moves(&w.tick(1_000)).is_empty());
}

/// The device names its tags its own way. The write has both names, and a same-value test, which knows the name of the provider,
/// waits for it.
#[test]
fn a_write_has_the_name_that_the_provider_has_for_the_tag() {
    let mut w = world(&["x"]);
    let c = w.r.nodes[1].config.as_mut().unwrap();
    c.names = [("var_x".into(), "x".into()), ("y".into(), "y".into())].into();
    w.tick(0);
    w.log(entry(1, "var_x", json!(1.0), "acked"));
    w.log(entry(2, "y", json!(1.0), "acked"));
    let ev = w.tick(500);
    let points: Vec<_> = (writes(&ev).into_iter())
        .map(|e| serde_json::to_value(e).unwrap()["point"].clone())
        .collect();
    assert_eq!(
        points,
        [json!("x"), Value::Null],
        "the same name is not said twice"
    );
    assert!(w.h.written_recently("x", 500));
}

/// Studio reads the values of one provider. A device of another one, such as a decoy with a process of its own, moves none of them.
#[test]
fn a_write_to_the_device_of_another_provider_moves_no_tag_of_this_one() {
    let mut w = world(&["x"]);
    w.r.nodes[1].endpoints.rep = Some("tcp://10.0.0.9:5555".into());
    w.tick(0);
    w.log(entry(1, "x", json!(1.0), "acked"));
    let ev = w.tick(500);
    assert_eq!(writes(&ev).len(), 1);
    w.set("x", 7.0);
    assert_eq!(moves(&w.tick(1_000)), []);
}

/// A same-value test of Studio changes nothing, so a tag that moves right after it moved for another reason.
#[test]
fn only_a_value_that_studio_chose_can_move_a_tag() {
    for (chosen, moved) in [(true, 1), (false, 0)] {
        let mut w = world(&["x"]);
        w.tick(0);
        let sent = Sent {
            host: "a",
            tag: "x",
            value: 7.0,
            state: "acked",
            reason: String::new(),
            at_ms: 0,
        };
        w.h.wrote(&w.r, sent, chosen);
        w.set("x", 7.0);
        assert_eq!(moves(&w.tick(500)).len(), moved, "chosen: {chosen}");
    }
}

// ---- who contacts a decoy ---------------------------------------------------------------------------------------

/// `(from, via, count)` of each contact event since the last look.
fn contacts(rx: &mut tokio::sync::broadcast::Receiver<Stamped>) -> Vec<(String, String, u64)> {
    let mut v = vec![];
    while let Ok(s) = rx.try_recv() {
        if let RangeEvent::Contact {
            host,
            from,
            via,
            count,
            first_ms,
            t_ms,
        } = s.ev
        {
            assert_eq!((host.as_str(), first_ms, t_ms), ("a", 5, 9));
            v.push((from, via, count));
        }
    }
    v
}

/// The device `a` with a gateway at 10.0.0.50 that polls it, and what its STATUS says about contacts.
fn trap(decoy: bool, said: &Arc<Mutex<Value>>) -> (Arc<RangeHub>, Range) {
    let (h, f) = hub();
    let s = said.clone();
    f.on("tcp://a:1340", move |req| match req {
        "STATUS" | "STATUS=" => Ok(format!(
            "ACK={}",
            json!({ "provider_ok": true, "cycle": 3, "contacts": *s.lock().unwrap() })
        )),
        _ => Ok("ACK=[]".into()),
    });
    let mut a = ctl("a", &[]);
    a.decoy = decoy;
    a.endpoints.protocols = vec![("modbus".into(), "tcp://127.0.0.1:502".into())];
    let mut g = node("g", "opc-gateway", Endpoints::default(), &[]);
    g.ifaces = vec![Iface {
        name: "x".into(),
        vlan: "ot".into(),
        address: "10.0.0.50".into(),
    }];
    let mut r = range(vec![a, g]);
    r.edges = vec![REdge {
        from: "g".into(),
        to: "a".into(),
        kind: "connected",
    }];
    h.connect(|| None);
    (h, r)
}

fn contact(from: &str, via: &str, count: u64) -> Value {
    json!({ "from": from, "via": via, "first_ms": 5, "t_ms": 9, "count": count })
}

#[test]
fn a_host_that_contacts_a_decoy_is_an_event_and_its_own_peers_are_not() {
    let gateway = contact("10.0.0.50", "modbus", 900);
    // Studio itself reaches this device from 127.0.0.1
    let studio = contact("127.0.0.1", "modbus", 3);
    let bad = json!({ "from": "<b>", "via": "modbus", "count": 1 });
    let said = Arc::new(Mutex::new(json!([
        gateway,
        studio,
        bad,
        contact("10.0.0.66", "modbus", 1)
    ])));
    let (h, r) = trap(true, &said);
    let (_c, mut rx) = (h.client(), h.subscribe());
    let one = |via: &str, n| ("10.0.0.66".to_string(), via.to_string(), n);
    h.tick(&r, 0);
    assert_eq!(contacts(&mut rx), [one("modbus", 1)]);
    h.tick(&r, 500);
    assert_eq!(contacts(&mut rx), [], "nothing new");
    *said.lock().unwrap() = json!([
        contact("10.0.0.66", "modbus", 4),
        contact("10.0.0.66", "dnp3", 1)
    ]);
    h.tick(&r, 1_000);
    assert_eq!(contacts(&mut rx), [one("modbus", 4), one("dnp3", 1)]);
    // the log keeps the last count of each, so a port scan cannot push the writes out of it
    let kept = (h.events_since(0).0.iter())
        .filter(|e| matches!(e.ev, RangeEvent::Contact { .. }))
        .count();
    assert_eq!(kept, 2);
    h.disconnect();
}

/// A scenario may name no protocol port: then the config of the device says where Studio connects to it.
#[test]
fn studio_is_no_stranger_to_a_decoy_whose_ports_are_in_its_config_only() {
    let studio = contact("127.0.0.1", "modbus", 3);
    let said = Arc::new(Mutex::new(json!([studio])));
    let (h, mut r) = trap(true, &said);
    let ports = std::mem::take(&mut r.nodes[0].endpoints.protocols);
    r.nodes[0].config = ctl("a", &["x"]).config;
    r.nodes[0].config.as_mut().unwrap().comms = ports;
    let (_c, mut rx) = (h.client(), h.subscribe());
    h.tick(&r, 0);
    assert_eq!(contacts(&mut rx), []);
    h.disconnect();
}

#[test]
fn only_a_decoy_reports_its_contacts() {
    let said = Arc::new(Mutex::new(json!([contact("10.0.0.66", "modbus", 1)])));
    let (h, r) = trap(false, &said);
    let (_c, mut rx) = (h.client(), h.subscribe());
    h.tick(&r, 0);
    assert_eq!(contacts(&mut rx), []);
    h.disconnect();
}

#[test]
fn a_decoy_that_cannot_say_who_contacts_it_says_so() {
    let said = Arc::new(Mutex::new(Value::Null));
    for (decoy, words) in [(true, "too old"), (false, "ok")] {
        let (h, r) = trap(decoy, &said);
        let _c = h.client();
        h.tick(&r, 0);
        let found = h.events_since(0).0.into_iter().find_map(|e| match e.ev {
            RangeEvent::Status { host, detail, .. } if host == "a" => Some(detail),
            _ => None,
        });
        assert!(
            found.as_ref().is_some_and(|d| d.contains(words)),
            "{found:?}"
        );
        h.disconnect();
    }
}

// ---- the OPC UA gateway ----------------------------------------------------------------------------------------

/// A gateway `a`, as the loader makes it: a control port and an OPC UA port, no provider.
fn gateway() -> RNode {
    node(
        "a",
        "opc-gateway",
        Endpoints {
            control: Some("tcp://a:1340".into()),
            protocols: vec![("opcua".into(), "tcp://a:4840".into())],
            ..Default::default()
        },
        &["e2e-fd.start", "e2e-fd/status"],
    )
}

#[test]
fn a_gateway_ladder_is_reach_and_control_and_never_asks_the_provider() {
    let (h, f) = hub();
    serve(&f, &["x"], OK);
    let r = range(vec![gateway()]);
    let s = ladder(&h, &r, "a", Poll::Off).unwrap();
    let got: Vec<_> = s.iter().map(|s| (s.step, s.status)).collect();
    assert_eq!(got, [("reach", "pass"), ("control", "pass")]);
    let hops: Vec<_> = s[0].endpoints.iter().map(|h| h.endpoint.as_str()).collect();
    assert_eq!(hops, ["tcp://a:1340", "tcp://a:4840"]);
    assert_eq!(f.opens(), 1, "only the control port was asked");
}

#[test]
fn an_opc_ua_write_in_the_gateway_ledger_is_a_write_event_via_opcua_and_starts_no_watch() {
    let mut w = world(&["x"]);
    w.r = range(vec![gateway()]);
    w.log(
        json!({"by": "ferrofire-test", "reason": "local", "seq": 1, "state": "acked", "t_ms": 1,
                 "tag": "e2e-fd.start", "value": 500.0076, "via": "opcua"}),
    );
    let ev = w.tick(0);
    let got: Vec<_> = writes(&ev)
        .into_iter()
        .map(|e| match e {
            RangeEvent::Write { host, via, tag, .. } => (host.clone(), via.clone(), tag.clone()),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(got, [("a".into(), "opcua".into(), "e2e-fd.start".into())]);
    w.set("x", 9.0);
    assert!(moves(&w.tick(500)).is_empty());
}

/// The control port of gateway `a`, as `ferrofire opc --control` answers: `STATUS`, an empty `LOG=`, and `READ=` of one tag
/// (a batch is refused, as the stock interface does). `vals: None` makes every read fail. Returns what was asked.
fn serve_gateway(
    f: &Fake,
    vals: Arc<Mutex<Option<BTreeMap<String, f64>>>>,
) -> Arc<Mutex<Vec<String>>> {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let a = asked.clone();
    f.on("tcp://a:1340", move |req| {
        a.lock().unwrap().push(req.into());
        if req.starts_with("LOG=") {
            return Ok("ACK=[]".into());
        }
        let Some(t) = req.strip_prefix("READ=") else {
            return Ok(OK.into());
        };
        let v = vals.lock().unwrap();
        match v.as_ref().and_then(|v| v.get(t)) {
            Some(x) => Ok(format!("ACK={t}:{x}")),
            None => Ok(format!("ERR=Client does not have a mapping for tag '{t}'")),
        }
    });
    asked
}

fn gw_vals(p: &[(&str, f64)]) -> Arc<Mutex<Option<BTreeMap<String, f64>>>> {
    Arc::new(Mutex::new(Some(
        p.iter().map(|(t, x)| (t.to_string(), *x)).collect(),
    )))
}

fn m(p: &[(&str, f64)]) -> BTreeMap<String, f64> {
    p.iter().map(|(t, x)| (t.to_string(), *x)).collect()
}

#[test]
fn gateway_tags_are_read_on_its_control_port_as_host_colon_tag_in_one_values_event_with_the_provider(
) {
    let (h, f) = hub();
    f.on(REP, |req| {
        assert_eq!(req, "READ=x");
        Ok("ACK=x:1.5".into())
    });
    let fd_asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let fa = fd_asked.clone();
    f.on("tcp://f:1340", move |req| {
        fa.lock().unwrap().push(req.into());
        Ok(OK.into())
    });
    let vals = gw_vals(&[
        ("e2e-fd.start", 1.0),
        ("e2e-fd/status", 1.0),
        ("s/write", 7.0),
    ]);
    let asked = serve_gateway(&f, vals);
    let mut gw = gateway();
    // a shared read/write tag is in both lists; a split write tag is only an output
    gw.config.as_mut().unwrap().outputs = vec!["e2e-fd.start".into(), "s/write".into()];
    let r = range(vec![ctl("f", &["x"]), gw]);
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    h.tick(&r, 0);
    let want = m(&[
        ("x", 1.5),
        ("a:e2e-fd.start", 1.0),
        ("a:e2e-fd/status", 1.0),
        ("a:s/write", 7.0),
    ]);
    assert_eq!(
        rx.try_iter_values(),
        std::slice::from_ref(&want),
        "one event for the poll"
    );
    assert_eq!(h.values(), want, "the replay has both");
    let mut one: Vec<String> = (asked.lock().unwrap().iter())
        .filter(|q| q.starts_with("READ=") && !q.contains(','))
        .cloned()
        .collect();
    one.sort();
    assert_eq!(
        one,
        ["READ=e2e-fd.start", "READ=e2e-fd/status", "READ=s/write"]
    );
    assert!(
        !fd_asked
            .lock()
            .unwrap()
            .iter()
            .any(|q| q.starts_with("READ=")),
        "a field device is not read on its control port"
    );
}

#[test]
fn a_gateway_alone_sends_values_and_a_failed_read_keeps_them_while_the_provider_reads_on() {
    let (h, f) = hub();
    let x = Arc::new(Mutex::new(1.5));
    let xr = x.clone();
    f.on(REP, move |_| Ok(format!("ACK=x:{}", xr.lock().unwrap())));
    f.on("tcp://f:1340", |_| Ok(OK.into()));
    let vals = gw_vals(&[("e2e-fd.start", 1.0), ("e2e-fd/status", 0.0)]);
    serve_gateway(&f, vals.clone());
    let _c = h.client();
    h.connect(|| None);
    let mut rx = h.subscribe();
    // no provider tags: the provider is not read, the gateway still is
    h.tick(&range(vec![gateway()]), 0);
    let gw = m(&[("a:e2e-fd.start", 1.0), ("a:e2e-fd/status", 0.0)]);
    assert_eq!(rx.try_iter_values(), std::slice::from_ref(&gw));
    *vals.lock().unwrap() = None;
    *x.lock().unwrap() = 2.5;
    let r = range(vec![ctl("f", &["x"]), gateway()]);
    h.tick(&r, 500);
    let mut ev = vec![];
    while let Ok(s) = rx.try_recv() {
        ev.push(s.ev);
    }
    assert!(
        !ev.iter()
            .any(|e| matches!(e, RangeEvent::Status { host, .. } if host == "a")),
        "a failed read does not change the health of the gateway: {ev:?}"
    );
    assert!(
        ev.contains(&RangeEvent::Values {
            values: m(&[("x", 2.5)])
        }),
        "{ev:?}"
    );
    let mut all = gw;
    all.insert("x".into(), 2.5);
    assert_eq!(h.values(), all, "the last gateway values stay");
}

/// A copy of the soap range that a test may edit.
fn soap_copy(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ff-soap-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(d.join("injects/override")).unwrap();
    let mut files = vec!["scenario.yaml".to_string(), "topology.yaml".into()];
    files.extend((1..=4).map(|i| format!("injects/override/rtu-{i}_config.xml")));
    for f in files {
        std::fs::copy(format!("{SOAP}/{f}"), d.join(f)).unwrap();
    }
    d
}

fn sha(text: &str) -> String {
    use sha2::{Digest, Sha256};
    (Sha256::digest(text.as_bytes()).iter())
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[tokio::test]
async fn sync_compares_the_config_a_device_runs_with_its_file() {
    let dir = soap_copy("sha");
    let text = |i: u8| {
        std::fs::read_to_string(dir.join(format!("injects/override/rtu-{i}_config.xml"))).unwrap()
    };
    let loaded = ferrofire::studio::range::load(&dir);
    let f = Arc::new(Fake::default());
    // what each RTU says to STATUS
    let says = Arc::new(Mutex::new(BTreeMap::from([
        (
            1,
            Ok(format!(r#"ACK={{"config_sha256":"{}"}}"#, sha(&text(1)))),
        ),
        (
            2,
            Ok(format!(r#"ACK={{"config_sha256":"{}"}}"#, sha("old"))),
        ),
        (3, Ok(OK.to_string())),
        (4, Err("timeout".to_string())),
    ])));
    for i in 1..=4 {
        let node = loaded.nodes.iter().find(|n| n.host == format!("rtu-{i}"));
        let says = says.clone();
        f.on(
            node.unwrap().endpoints.control.as_deref().unwrap(),
            move |_| says.lock().unwrap()[&i].clone(),
        );
    }
    let (app, _st, _d) = app_at(&f, "sha", &dir);
    let sync = || async {
        let (s, v) = go(&app, "GET", "/api/range/sync").await;
        assert_eq!(s, 200);
        v["configs"].clone()
    };
    let is = |c: &serde_json::Value, host: &str, state: &str, why: &str| {
        assert_eq!(c[host]["state"], state, "{host}: {c}");
        let got = c[host]["why"].as_str().unwrap_or("");
        assert!(
            got.contains(why) && got.is_empty() == why.is_empty(),
            "{host}: {got}"
        );
    };

    let c = sync().await;
    assert_eq!(c.as_object().unwrap().len(), 4, "field devices only: {c}");
    is(&c, "rtu-1", "unknown", "not connected");
    assert_eq!(c["rtu-1"]["file_sha256"], sha(&text(1)));
    assert_eq!(f.opens(), 0, "no socket before Connect");

    assert_eq!(go(&app, "POST", "/api/range/connect").await.0, 200);
    let c = sync().await;
    is(&c, "rtu-1", "same", "");
    assert_eq!(c["rtu-1"]["device_sha256"], sha(&text(1)));
    is(&c, "rtu-2", "different", "");
    assert_eq!(c["rtu-2"]["device_sha256"], sha("old"));
    is(&c, "rtu-3", "unknown", "does not report a config hash");
    is(&c, "rtu-4", "unknown", "timeout");
    assert!(c["rtu-4"]["device_sha256"].is_null());

    // not a hash: the right length in the wrong letters, then too short
    for bad in ["Z".repeat(64), "ab".into()] {
        says.lock()
            .unwrap()
            .insert(3, Ok(format!(r#"ACK={{"config_sha256":"{bad}"}}"#)));
        is(
            &sync().await,
            "rtu-3",
            "unknown",
            "does not report a config hash",
        );
    }

    // the file is read again: an edit shows at once
    let file = dir.join("injects/override/rtu-1_config.xml");
    let held = text(1);
    std::fs::write(&file, format!("{held}<!-- edit -->")).unwrap();
    is(&sync().await, "rtu-1", "different", "");
    // and a file that cannot be read is unknown, never the text as loaded (which the device still runs)
    std::fs::write(&file, " ".repeat(2 * 1024 * 1024 + 1)).unwrap();
    is(&sync().await, "rtu-1", "unknown", "over 2 MiB");
    std::fs::remove_file(&file).unwrap();
    let c = sync().await;
    is(&c, "rtu-1", "unknown", "rtu-1_config.xml");
    assert!(c["rtu-1"]["file_sha256"].is_null());

    // a posted range has no directory: the held text stands for the file
    // (rtu-4 as an fd-client here: only an fd-server has a control endpoint)
    let scenario = std::fs::read_to_string(dir.join("scenario.yaml")).unwrap();
    let (head, rtu4) = scenario.split_once("hostname: rtu-4").unwrap();
    let rtu4 = rtu4.replacen("type: fd-server", "type: fd-client", 1);
    let body = serde_json::json!({
        "scenario": format!("{head}hostname: rtu-4{rtu4}"),
        "topology": std::fs::read_to_string(dir.join("topology.yaml")).unwrap(),
        "configs": { "rtu-1": held, "rtu-4": text(4) },
    });
    assert_eq!(
        gob(&app, "POST", "/api/range", &body.to_string()).await.0,
        200
    );
    let c = sync().await;
    is(&c, "rtu-1", "same", "");
    is(&c, "rtu-4", "unknown", "no control endpoint");
}
