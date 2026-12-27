//! The `poll` steps of the range ladder: against the ferrofire DNP3 and IEC 104 servers on loopback, and for BACnet
//! (no server of our own without the Python module) against bytes captured from the stock bennu server
//! (`qa/conformance/stock/bacnet-server.pcap.gz`).

use crate::common::clients::{listening, Device};
use crate::common::ports::free_port;
use crate::range_fake::{gob, node};
use ferrofire::fd::proto::REGISTRY;
use ferrofire::model::Kind;
use ferrofire::studio::range::{load_text, Endpoints, Health, Range, Reach};
use ferrofire::studio::range_live::{Net, RangeEvent, RangeHub};
use ferrofire::studio::range_poll::{bacnet_reply, bacnet_request};
use ferrofire::studio::range_test::{ladder, Poll, Step};
use std::collections::BTreeMap;
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// `(analog-input address, its tag)` lets a test give Studio a point map that differs from the device's.
fn config(dnp3: u16, iec: u16, log: &str, ai: (u16, &str)) -> String {
    let points = |base: u16| {
        format!(
            "<binary-input><address>{}</address><tag>bi</tag></binary-input>\
             <binary-output><address>{}</address><tag>bo</tag></binary-output>\
             <analog-input><address>{}</address><tag>{}</tag></analog-input>\
             <analog-output><address>{}</address><tag>ao</tag></analog-output>",
            base,
            base + 1,
            base + ai.0,
            ai.1,
            base + 1,
        )
    };
    format!(
        "<SCEPTRE><field-device><name>rtu</name><cycle-time>100</cycle-time><tags>\
         <internal-tag><name>bi</name><status>true</status></internal-tag>\
         <internal-tag><name>bo</name><status>false</status></internal-tag>\
         <internal-tag><name>ai</name><value>300.7</value></internal-tag>\
         <internal-tag><name>ao</name><value>-3.25</value></internal-tag></tags><comms>\
         <dnp3-server><endpoint>tcp://127.0.0.1:{dnp3}</endpoint><address>10</address>\
         <event-logging>{log}.dnp3</event-logging>{}</dnp3-server>\
         <iec60870-5-104-server><endpoint>tcp://127.0.0.1:{iec}</endpoint><rpoll-rate>0</rpoll-rate><subtype>single</subtype>\
         <event-logging>{log}.iec</event-logging>{}</iec60870-5-104-server>\
         </comms></field-device></SCEPTRE>",
        points(0),
        points(100),
    )
}

/// A range of one device on loopback that serves `protocols`, each forwarded to the given port.
fn range(protocols: &[(&str, u16)], control: Option<u16>, xml: &str) -> Range {
    let keys: String = protocols
        .iter()
        .map(|p| format!("            {}: []\n", p.0))
        .collect();
    let scenario = format!(
        "apiVersion: phenix.sandia.gov/v2\nkind: Scenario\nmetadata:\n  name: t\nspec:\n  apps:\n    - name: sceptre\n      \
         hosts:\n        - hostname: rtu\n          metadata:\n            type: fd-server\n{keys}"
    );
    let topology = "apiVersion: phenix.sandia.gov/v1\nkind: Topology\nmetadata:\n  name: t\nspec:\n  nodes:\n    \
                    - general:\n        hostname: rtu\n      network:\n        interfaces:\n          \
                    - name: exp\n            address: 127.0.0.1\n            vlan: EXP\n";
    let reach = Reach {
        control: control
            .map(|c| ("rtu".to_string(), format!("tcp://127.0.0.1:{c}")))
            .into_iter()
            .collect(),
        reach: protocols
            .iter()
            .map(|p| (format!("rtu/{}", p.0), format!("127.0.0.1:{}", p.1)))
            .collect(),
    };
    let configs = BTreeMap::from([("rtu".to_string(), xml.to_string())]);
    load_text(&scenario, topology, &configs, &reach)
}

/// The `poll` steps of a ladder run.
fn polls(r: &Range) -> Vec<Step> {
    let hub = RangeHub::new(Arc::new(Net));
    let steps = ladder(&hub, r, "rtu", Poll::Iec104).unwrap();
    steps.into_iter().filter(|s| s.step == "poll").collect()
}

/// `polls` off the async runtime, as the route runs it.
async fn polled(r: Range) -> Vec<Step> {
    tokio::task::spawn_blocking(move || polls(&r))
        .await
        .unwrap()
}

struct Rtu {
    device: Device,
    dnp3: u16,
    iec: u16,
    control: u16,
    log: String,
}

/// The whole ferrofire field device, with its control port.
async fn rtu() -> Rtu {
    let (dnp3, iec, control) = (free_port(), free_port(), free_port());
    let log = std::env::temp_dir()
        .join(format!("ff-poll-{}-{dnp3}", std::process::id()))
        .display()
        .to_string();
    let xml = config(dnp3, iec, &log, (0, "ai"));
    let mut cfg =
        ferrofire::fd::config::Config::parse(&xml, REGISTRY, &Default::default()).expect("config");
    cfg.control = Some(format!("tcp://127.0.0.1:{control}"));
    let (store, stop) = (cfg.store.clone(), CancellationToken::new());
    let s2 = stop.clone();
    let thread = std::thread::spawn(move || ferrofire::fd::run(cfg, s2, false).unwrap());
    for p in [dnp3, iec, control] {
        listening(p, true).await;
    }
    // the outstation takes its values at its first sweep
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    Rtu {
        device: Device::of(store, stop, thread),
        dnp3,
        iec,
        control,
        log,
    }
}

impl Rtu {
    fn range(&self, ai: (u16, &str)) -> Range {
        range(
            &[("dnp3", self.dnp3), ("iec60870-5-104", self.iec)],
            Some(self.control),
            &config(self.dnp3, self.iec, &self.log, ai),
        )
    }

    /// The write ledger, the write queue and the event logs show no command.
    fn saw_no_write(&self) {
        assert!(self.device.store.log_since(0).is_empty(), "ledger");
        for tag in ["bi", "bo", "ai", "ao"] {
            assert!(!self.device.store.is_queued(tag), "{tag} is queued");
        }
        for ext in ["dnp3", "iec"] {
            let log = std::fs::read_to_string(format!("{}.{ext}", self.log)).unwrap_or_default();
            assert!(!log.to_lowercase().contains("command"), "{ext}: {log}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dnp3_and_iec104_read_what_the_device_holds_and_write_nothing() {
    let d = rtu().await;
    let s = polled(d.range((0, "ai"))).await;
    assert_eq!(s.len(), 2, "{s:?}");
    assert_eq!(s[0].title, "DNP3 master poll");
    assert_eq!(s[1].title, "IEC 104 master poll");
    for p in &s {
        assert_eq!(
            (p.status, p.summary.as_str()),
            ("pass", "4 of 4 points ok, 0 bad, 0 missing"),
            "{p:?}"
        );
    }
    d.saw_no_write();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_point_that_is_wrong_or_absent_is_reported() {
    let d = rtu().await;
    // Studio's config maps the analog input to another tag: the device serves 300.7 there, the tag holds -3.25
    for p in polled(d.range((0, "ao"))).await {
        assert_eq!((p.status, p.kind), ("fail", Some("poll_bad")), "{p:?}");
        assert_eq!(p.summary, "3 of 4 points ok, 1 bad, 0 missing");
        assert!(p.items[0].tag.starts_with("ao (analog-input "), "{p:?}");
        assert!(p.items[0].error.ends_with("the control port says -3.25"));
    }
    // and to an address the device does not serve
    for p in polled(d.range((7, "ai"))).await {
        assert_eq!((p.status, p.kind), ("fail", Some("poll_missing")), "{p:?}");
        assert_eq!(p.summary, "3 of 4 points ok, 0 bad, 1 missing");
        assert!(p.items[0].error.starts_with("missing: "), "{p:?}");
    }
    d.saw_no_write();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_master_outstation_that_has_its_master_closes_the_poll_and_says_so() {
    let d = rtu().await;
    let master = std::net::TcpStream::connect(("127.0.0.1", d.dnp3)).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let s = polled(d.range((0, "ai"))).await;
    assert_eq!((s[0].status, s[0].kind), ("fail", Some("poll_error")));
    assert!(s[0].summary.contains("one master only"), "{:?}", s[0]);
    drop(master);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_peer_times_out() {
    let (dnp3, iec) = (
        TcpListener::bind("127.0.0.1:0").unwrap(),
        TcpListener::bind("127.0.0.1:0").unwrap(),
    );
    let bacnet = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = |a: std::io::Result<std::net::SocketAddr>| a.unwrap().port();
    let (d, i, b) = (
        port(dnp3.local_addr()),
        port(iec.local_addr()),
        port(bacnet.local_addr()),
    );
    let xml = config(d, i, "/dev/null", (0, "ai")).replace(
        "</comms>",
        "<bacnet-server><binary-input><address>0</address><tag>bi</tag></binary-input></bacnet-server></comms>",
    );
    let r = range(&[("dnp3", d), ("iec104", i), ("bacnet", b)], None, &xml);
    let t0 = std::time::Instant::now();
    let s = polls(&r);
    assert_eq!(s.len(), 3);
    for p in s {
        assert_eq!((p.status, p.kind), ("fail", Some("timeout")), "{p:?}");
    }
    assert!(t0.elapsed().as_secs() < 30);
}

/// A UDP peer that answers each `ReadProperty` with the value part of a captured ack, keyed by the object identifier.
fn stock_bacnet(answers: &'static [(&'static str, &'static str)]) -> u16 {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = s.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut buf = [0u8; 100];
        while let Ok((n, from)) = s.recv_from(&mut buf) {
            let object: String = buf[11..15].iter().map(|b| format!("{b:02x}")).collect();
            if let Some((_, ack)) = answers.iter().find(|a| a.0 == object) {
                let mut ack = crate::common::unhex(ack);
                // the invoke id of this request
                ack[7] = buf[8];
                assert_eq!(n, 17);
                s.send_to(&ack, from).unwrap();
            }
        }
    });
    port
}

/// Acks of the stock server: binary-input 0 active, analog-input 0 reads 0.0, analog-output 2 reads 0.0, and object
/// analog-input 1000 does not exist.
const STOCK: &[(&str, &str)] = &[
    ("00c00000", "810a00140100300c0c0c00c0000019553e91003f"),
    ("00000000", "810a0017010030500c0c0000000019553e44000000003f"),
    ("00400002", "810a0017010030720c0c0040000219553e44000000003f"),
    ("000003e8", "810a000d010050ce0c9101911f"),
];

#[test]
fn bacnet_frames_are_those_of_the_stock_exchange() {
    // the request of the capture, which also offers segmented responses (02 44 where Studio sends 00 05)
    let stock = crate::common::unhex("810a001101040244500c0c000000001955");
    let ours = bacnet_request(0x50, (Kind::Analog, false, 0));
    assert_eq!(ours[..6], stock[..6]);
    assert_eq!(ours[6..8], [0x00, 0x05]);
    assert_eq!(ours[8..], stock[8..]);
    // object types of the other three tables
    assert_eq!(
        bacnet_request(1, (Kind::Analog, true, 2))[11..15],
        [0, 0x40, 0, 2]
    );
    assert_eq!(
        bacnet_request(1, (Kind::Binary, false, 1))[11..15],
        [0, 0xC0, 0, 1]
    );
    assert_eq!(
        bacnet_request(1, (Kind::Binary, true, 2))[11..15],
        [1, 0, 0, 2]
    );
    let reply = |i, h: &str| bacnet_reply(i, &crate::common::unhex(h));
    assert_eq!(reply(0x0c, STOCK[0].1), Some(Ok(0.0)));
    // the captured ack of binary-output 1: active
    let on = "810a00140100300b0c0c0140000119553e91013f";
    assert_eq!(reply(0x0b, on), Some(Ok(1.0)));
    let real = "810a001a0100300c0c0c0000000019553e4443fa40003f";
    assert_eq!(reply(0x0c, real), Some(Ok(500.5)));
    let double = "810a001a0100300c0c0c0000000019553e55084004000000000000 3f".replace(' ', "");
    assert_eq!(reply(0x0c, &double), Some(Ok(2.5)));
    let error = reply(0xce, STOCK[3].1).unwrap();
    assert_eq!(error, Err("error class 1, code 31".into()));
    assert_eq!(
        reply(9, "810a000901006009 05".replace(' ', "").as_str()),
        Some(Err("refused, reason 5".into()))
    );
    // another request's answer, a value of another type, and noise
    assert_eq!(reply(1, STOCK[0].1), None);
    assert!(reply(0x0c, "810a00140100300c0c0c00c0000019553e75013f")
        .unwrap()
        .is_err());
    assert_eq!(reply(0x0c, "810a0004"), None);
}

#[test]
fn bacnet_reads_each_point_and_reports_the_one_the_device_refuses() {
    let port = stock_bacnet(STOCK);
    let point = |k: &str, a: u16| format!("<{k}><address>{a}</address><tag>{k}{a}</tag></{k}>");
    let xml = format!(
        "<SCEPTRE><field-device><comms><bacnet-server>{}{}{}{}</bacnet-server></comms></field-device></SCEPTRE>",
        point("binary-input", 0),
        point("analog-input", 0),
        point("analog-output", 2),
        point("analog-input", 1000),
    );
    let r = range(&[("bacnet", port)], None, &xml);
    let s = polls(&r);
    assert_eq!(s[0].title, "BACnet master poll");
    assert_eq!(
        s[0].summary,
        "3 of 4 points ok, 0 bad, 1 missing; 3 with no control port value to compare"
    );
    assert_eq!(s[0].items[0].tag, "analog-input1000 (analog-input 1000)");
    assert_eq!(s[0].items[0].error, "missing: error class 1, code 31");
    // a UDP port is not part of the TCP `reach` step
    let steps = ladder(&RangeHub::new(Arc::new(Net)), &r, "rtu", Poll::Off).unwrap();
    assert!(steps.iter().all(|s| s.step != "poll"), "polled unasked");
    assert!(steps[0].endpoints.is_empty(), "{:?}", steps[0]);
}

#[test]
fn a_protocol_with_no_points_in_the_config_does_not_run() {
    let r = range(
        &[("dnp3", 1), ("modbus", 2)],
        None,
        "<SCEPTRE><field-device/></SCEPTRE>",
    );
    let s = polls(&r);
    assert_eq!(s.len(), 1, "Modbus is not polled: {s:?}");
    assert_eq!(s[0].status, "not_run");
    assert!(s[0].summary.contains("<dnp3-server>"), "{:?}", s[0]);
}

/// The route polls only when asked: `range_test` (MCP) and the arm dialog do not ask.
#[tokio::test]
async fn the_route_polls_only_with_poll_true() {
    let f = Arc::new(crate::range_fake::Fake::default());
    let (app, ..) = crate::range_fake::app(&f, "poll-route");
    let (s, _) = gob(&app, "POST", "/api/range/connect", "{}").await;
    assert_eq!(s, 200);
    for (query, polled) in [("", false), ("?poll=true", true)] {
        let uri = format!("/api/range/rtu-1/test{query}");
        let (s, v) = gob(&app, "POST", &uri, "{}").await;
        assert_eq!(s, 200, "{v}");
        let steps = v["steps"].as_array().unwrap();
        assert_eq!(steps.iter().any(|s| s["step"] == "poll"), polled, "{v}");
    }
}

/// The I-frames a started IEC 104 master gets in `ms`, each acknowledged so that the send window stays open.
fn reports(s: &mut std::net::TcpStream, seq: &mut u16, buf: &mut Vec<u8>, ms: u64) -> usize {
    use std::io::{Read, Write};
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    s.set_read_timeout(Some(std::time::Duration::from_millis(50)))
        .unwrap();
    let (mut n, mut chunk) = (0, [0u8; 4096]);
    while std::time::Instant::now() < end {
        match s.read(&mut chunk) {
            Ok(0) => panic!("the server closed the master"),
            Ok(k) => buf.extend_from_slice(&chunk[..k]),
            Err(_) => continue,
        }
        while buf.len() > 2 && buf.len() >= 2 + usize::from(buf[1]) {
            let frame: Vec<u8> = buf.drain(..2 + usize::from(buf[1])).collect();
            if frame[2] & 1 == 0 {
                (n, *seq) = (n + 1, (*seq + 1) & 0x7FFF);
                let [lo, hi] = (*seq << 1).to_le_bytes();
                s.write_all(&[0x68, 4, 1, 0, lo, hi]).unwrap();
            }
        }
    }
    n
}

/// The ferrofire server sends its periodic report to the connection opened last, and to none after any close. So
/// `reach` never connects to it, and only the separate choice costs the other master its reports.
#[tokio::test(flavor = "multi_thread")]
async fn a_live_iec104_master_keeps_its_reports_unless_iec104_is_asked_for() {
    use std::io::Write;
    let d = rtu().await;
    let (iec, r) = (d.iec, d.range((0, "ai")));
    tokio::task::spawn_blocking(move || {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", iec)).unwrap();
        s.write_all(&[0x68, 4, 0x07, 0, 0, 0]).unwrap();
        let (mut seq, mut buf) = (0, vec![]);
        assert!(reports(&mut s, &mut seq, &mut buf, 1000) > 0, "no reports");
        let hub = RangeHub::new(Arc::new(Net));
        for poll in [Poll::Off, Poll::On] {
            let steps = ladder(&hub, &r, "rtu", poll).unwrap();
            assert!(steps.iter().all(|s| s.title != "IEC 104 master poll"));
            reports(&mut s, &mut seq, &mut buf, 500);
            let n = reports(&mut s, &mut seq, &mut buf, 1000);
            assert!(n > 0, "no reports after {poll:?}");
        }
        let steps = ladder(&hub, &r, "rtu", Poll::Iec104).unwrap();
        assert!(steps
            .iter()
            .any(|s| s.title == "IEC 104 master poll" && s.ok));
        // what was on the way; then nothing, on a socket that stays open
        reports(&mut s, &mut seq, &mut buf, 500);
        assert_eq!(reports(&mut s, &mut seq, &mut buf, 2000), 0);
    })
    .await
    .unwrap();
}

/// A slow BACnet device: what there was no time to ask is not reported as something the device left out.
#[test]
fn bacnet_points_past_the_deadline_say_they_were_not_read() {
    let device = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = device.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut buf = [0u8; 100];
        while let Ok((_, from)) = device.recv_from(&mut buf) {
            std::thread::sleep(std::time::Duration::from_millis(700));
            let mut ack = crate::common::unhex(STOCK[0].1);
            ack[7] = buf[8];
            device.send_to(&ack, from).unwrap();
        }
    });
    let points: String = (0..10)
        .map(|a| format!("<binary-input><address>{a}</address><tag>t{a}</tag></binary-input>"))
        .collect();
    let xml = format!(
        "<SCEPTRE><field-device><comms><bacnet-server>{points}</bacnet-server></comms></field-device></SCEPTRE>"
    );
    let s = polls(&range(&[("bacnet", port)], None, &xml));
    let last = s[0].items.last().expect("points left over");
    assert_eq!(last.tag, "t9 (binary-input 9)");
    assert_eq!(last.error, "missing: not read: the poll ran out of time");
}

/// An outstation that uses link confirms: it resets the link, sends confirmed user data and waits for both ACKs.
#[test]
fn dnp3_acknowledges_a_link_reset_and_confirmed_user_data() {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let outstation = std::thread::spawn(move || {
        use ferrofire::fd::proto::dnp3::link::encode;
        let (mut s, _) = listener.accept().unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut buf = [0u8; 100];
        assert!(s.read(&mut buf).unwrap() > 10, "the READ request");
        // from outstation 10 to master 1: RESET_LINK_STATES, then CONFIRMED_USER_DATA with an empty response
        let ack = encode(0x80, 10, 1, &[]);
        for frame in [
            encode(0x40, 1, 10, &[]),
            encode(0x73, 1, 10, &[0xC0, 0xC0, 0x81, 0, 0]),
        ] {
            s.write_all(&frame).unwrap();
            let mut got = vec![0; ack.len()];
            s.read_exact(&mut got).unwrap();
            assert_eq!(got, ack);
        }
    });
    let got = ferrofire::studio::range_poll::dnp3(at, 10);
    outstation.join().unwrap();
    assert_eq!(got, Ok(Default::default()));
}

/// A forwarder in front of a peer, as the `mm cc` tunnel is: it counts the connections made and those still open.
#[derive(Default)]
struct Tunnel {
    port: u16,
    accepts: AtomicUsize,
    open: AtomicUsize,
    socks: Mutex<Vec<TcpStream>>,
}

impl Tunnel {
    fn to(peer: u16) -> Arc<Tunnel> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let t = Arc::new(Tunnel {
            port: l.local_addr().unwrap().port(),
            ..Default::default()
        });
        let me = t.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut p = TcpStream::connect(("127.0.0.1", peer)).unwrap();
                me.accepts.fetch_add(1, SeqCst);
                me.open.fetch_add(1, SeqCst);
                me.socks.lock().unwrap().push(c.try_clone().unwrap());
                let (mut c2, mut p2) = (c.try_clone().unwrap(), p.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut p2, &mut c2));
                let me = me.clone();
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c, &mut p);
                    let _ = p.shutdown(Shutdown::Both);
                    me.open.fetch_sub(1, SeqCst);
                });
            }
        });
        t
    }

    /// Drop every connection, as a device that restarts does.
    fn cut(&self) {
        for s in self.socks.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn accepts(&self) -> usize {
        self.accepts.load(SeqCst)
    }

    /// The connections still open once the closes that are on their way arrived.
    fn left(&self, want: usize) -> usize {
        let t0 = std::time::Instant::now();
        while self.open.load(SeqCst) != want && t0.elapsed().as_secs() < 3 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.open.load(SeqCst)
    }
}

#[test]
fn polls_keep_one_connection_for_each_endpoint_until_disconnect() {
    let (peer, mute) = (free_port(), Arc::new(AtomicBool::new(false)));
    let m = mute.clone();
    ferrofire::transport::serve(
        &format!("tcp://127.0.0.1:{peer}"),
        Box::new(move |req| {
            if m.load(SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            match req {
                b"STATUS" => b"ACK={\"provider_ok\":true,\"cycle\":1}\0".to_vec(),
                _ => b"ACK=[]\0".to_vec(),
            }
        }),
    )
    .unwrap();
    let (rep, control) = (Tunnel::to(peer), Tunnel::to(peer));
    let at = |t: &Tunnel| Some(format!("tcp://127.0.0.1:{}", t.port));
    let provider = Endpoints {
        rep: at(&rep),
        ..Default::default()
    };
    let rtu = Endpoints {
        rep: at(&rep),
        control: at(&control),
        ..Default::default()
    };
    let r = Range {
        name: "t".into(),
        nodes: vec![
            node("prov", "provider", provider, &[]),
            node("rtu", "fd-server", rtu, &["x"]),
        ],
        ..Default::default()
    };
    let hub = Arc::new(RangeHub::new(Arc::new(Net)));
    let _c = hub.client();
    hub.connect(|| None);
    let polls = |n: usize| {
        for _ in 0..n {
            assert!(hub.tick(&r, hub.now_ms()));
            hub.retry(&r, hub.now_ms());
        }
    };
    let made = || (rep.accepts(), control.accepts());
    polls(5);
    assert_eq!(made(), (1, 1), "after 5 polls");
    // ticks from several threads share the sockets, and each gets its own replies
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| polls(5));
        }
    });
    assert_eq!(made(), (1, 1), "after polls side by side");
    assert_eq!(hub.healths(&r)["rtu"], Health::Ok);
    // a lost reply leaves a REQ socket stuck: the next request has a new one
    mute.store(true, SeqCst);
    hub.tick(&r, hub.now_ms());
    mute.store(false, SeqCst);
    // the peer is still on the requests that were given up: wait until it answers
    let peer = format!("tcp://127.0.0.1:{peer}");
    let mut direct = ferrofire::transport::requester(&peer, 10_000).unwrap();
    direct.call(b"STATUS").unwrap();
    polls(2);
    // the provider read is tried twice (`read_chunk`), so its socket was replaced twice
    assert_eq!(made(), (3, 2), "after a timeout");
    assert_eq!((rep.left(1), control.left(1)), (1, 1), "old ones closed");
    // and so after a connection that was dropped
    rep.cut();
    control.cut();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let (mut rx, after) = (hub.subscribe(), made());
    polls(3);
    assert_eq!(made(), (after.0 + 1, after.1 + 1), "after a cut");
    let mut details = vec![];
    while let Ok(e) = rx.try_recv() {
        if let RangeEvent::Status { host, detail, .. } = e.ev {
            details.push((host, detail));
        }
    }
    println!("status events after the cut: {details:?}");
    // a new range without the device: its socket goes, the provider's stays
    let mut less = r.clone();
    less.nodes.truncate(1);
    let before = made();
    hub.tick(&less, hub.now_ms());
    assert_eq!((rep.left(1), control.left(0)), (1, 0), "after a new range");
    assert_eq!(made(), before, "after a new range");
    hub.disconnect();
    assert_eq!((rep.left(0), control.left(0)), (0, 0), "after disconnect");
}
