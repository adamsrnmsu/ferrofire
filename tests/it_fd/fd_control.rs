//! The fd control port end to end: a `WRITE=` on `--control` reaches the provider as an ordinary `WRITE=`, and `LOG=` and `STATUS`
//! show where it went. The provider is a fake REP socket that records what it gets.

use crate::common::ports;
use ports::free_port;

use ferrofire::fd::config::{Config, Opts};
use ferrofire::fd::proto;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use zeromq::{Socket, SocketRecv, SocketSend};

fn device(prov: u16) -> String {
    format!(
        "<SCEPTRE><field-device><name>d</name><cycle-time>20</cycle-time>\
        <tags><external-tag><name>co</name><io>O0</io><type>binary</type></external-tag>\
        <external-tag><name>sp</name><io>O1</io><type>analog</type></external-tag></tags>\
        <output><endpoint>tcp://127.0.0.1:{prov}</endpoint><binary><id>O0</id><name>p.co</name></binary>\
        <analog><id>O1</id><name>p.sp</name></analog></output>\
        </field-device></SCEPTRE>"
    )
}

/// A provider that records every request and answers `reply`.
fn provider(
    port: u16,
    reply: &'static str,
    stop: CancellationToken,
) -> (Seen, std::thread::JoinHandle<()>) {
    let rep = zmq::Context::new().socket(zmq::REP).unwrap();
    rep.set_rcvtimeo(50).unwrap();
    rep.bind(&format!("tcp://127.0.0.1:{port}")).unwrap();
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    let t = std::thread::spawn(move || {
        while !stop.is_cancelled() {
            if let Ok(b) = rep.recv_bytes(0) {
                log.lock().unwrap().push(
                    String::from_utf8_lossy(&b)
                        .trim_end_matches('\0')
                        .to_string(),
                );
                rep.send(reply, 0).unwrap();
            }
        }
    });
    (seen, t)
}

async fn ask(req: &mut zeromq::ReqSocket, text: &str) -> String {
    req.send(text.as_bytes().to_vec().into()).await.unwrap();
    let m = tokio::time::timeout(Duration::from_secs(5), req.recv())
        .await
        .unwrap()
        .unwrap();
    String::from_utf8_lossy(m.get(0).unwrap())
        .trim_end_matches('\0')
        .to_string()
}

async fn client(ep: &str) -> zeromq::ReqSocket {
    let mut req = zeromq::ReqSocket::new();
    for _ in 0..100 {
        if req.connect(ep).await.is_ok() {
            return req;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no connect to {ep}");
}

type Rig = (
    String,
    Seen,
    CancellationToken,
    Vec<std::thread::JoinHandle<()>>,
);
type Seen = Arc<Mutex<Vec<String>>>;

/// Start the device with a control port; returns what the provider saw, the stop token and the threads.
fn start(reply: &'static str) -> Rig {
    let (prov, ctl) = (free_port(), free_port());
    let stop = CancellationToken::new();
    let (seen, pt) = provider(prov, reply, stop.clone());
    let mut cfg = Config::parse(&device(prov), proto::REGISTRY, &Opts::default()).unwrap();
    let ep = format!("tcp://127.0.0.1:{ctl}");
    cfg.control = Some(ep.clone());
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false).unwrap()
    });
    (ep, seen, stop, vec![pt, dev])
}

fn stop_all(stop: CancellationToken, threads: Vec<std::thread::JoinHandle<()>>) {
    stop.cancel();
    threads.into_iter().for_each(|t| t.join().unwrap());
}

async fn log_until(req: &mut zeromq::ReqSocket, state: &str) -> serde_json::Value {
    let t = Instant::now();
    loop {
        let v: serde_json::Value =
            serde_json::from_str(ask(req, "LOG=0").await.strip_prefix("ACK=").unwrap()).unwrap();
        // every write: the second one can still be queued when the first is answered
        let w = v.as_array().unwrap();
        if (!w.is_empty() && w.iter().all(|w| w["state"] == state))
            || t.elapsed() > Duration::from_secs(5)
        {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn control_write_reaches_provider() {
    let (ep, seen, st, threads) = start("ACK=\0");
    let mut req = client(&ep).await;
    assert!(ask(&mut req, "VIA=tui;BY=ann;WRITE=co:true")
        .await
        .starts_with("ACK="));
    assert!(ask(&mut req, "WRITE=sp:2.5").await.starts_with("ACK="));
    let v = log_until(&mut req, "acked").await;
    // both writes may share one request: `WRITE=p.co:true,p.sp:2.500000`
    let sent = seen.lock().unwrap().join(" ");
    assert!(
        sent.contains("WRITE=p.co:true") && sent.contains("p.sp:2.500000"),
        "{sent}"
    );
    let (a, b) = (&v[0], &v[1]);
    assert_eq!(
        (a["by"].as_str(), a["via"].as_str(), a["tag"].as_str()),
        (Some("ann"), Some("tui"), Some("co"))
    );
    assert_eq!(
        (a["value"].as_bool(), a["state"].as_str()),
        (Some(true), Some("acked"))
    );
    assert_eq!(
        (b["by"].as_str(), b["value"].as_f64()),
        (Some("control"), Some(2.5))
    );
    let s: serde_json::Value =
        serde_json::from_str(ask(&mut req, "STATUS").await.strip_prefix("ACK=").unwrap()).unwrap();
    assert_eq!(
        (
            s["name"].as_str(),
            s["tags"].as_u64(),
            s["provider_ok"].as_bool()
        ),
        (Some("d"), Some(2), Some(true))
    );
    assert!(s["cycle"].as_u64().unwrap() > 0);
    let points = ask(&mut req, "POINTS").await;
    assert_eq!(points, r#"ACK={"co":"p.co","sp":"p.sp"}"#);
    stop_all(st, threads);
}

#[tokio::test]
async fn a_provider_err_shows_as_rejected_with_its_words() {
    let (ep, _, st, threads) = start("ERR=nope\0");
    let mut req = client(&ep).await;
    ask(&mut req, "WRITE=co:true").await;
    let v = log_until(&mut req, "rejected").await;
    assert_eq!(
        (v[0]["state"].as_str(), v[0]["reason"].as_str()),
        (Some("rejected"), Some("nope"))
    );
    stop_all(st, threads);
}

/// `STATUS` carries the SHA-256 of the file that `fd::load` read, not of what is in the file later.
#[tokio::test]
async fn status_carries_the_sha256_of_the_loaded_file() {
    use sha2::{Digest, Sha256};
    let (prov, ctl) = (free_port(), free_port());
    let xml = device(prov);
    let file = std::env::temp_dir().join(format!("ff-fdsha-{}.xml", std::process::id()));
    std::fs::write(&file, &xml).unwrap();
    let mut cfg =
        ferrofire::fd::load(file.to_str().unwrap(), proto::REGISTRY, &Opts::default()).unwrap();
    std::fs::write(&file, format!("{xml}<!-- later -->")).unwrap();
    let ep = format!("tcp://127.0.0.1:{ctl}");
    cfg.control = Some(ep.clone());
    let stop = CancellationToken::new();
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false).unwrap()
    });
    let mut req = client(&ep).await;
    let reply = ask(&mut req, "STATUS").await;
    let v: serde_json::Value = serde_json::from_str(reply.strip_prefix("ACK=").unwrap()).unwrap();
    let want: String = (Sha256::digest(xml.as_bytes()).iter())
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(v["config_sha256"], want.as_str());
    stop_all(stop, vec![dev]);
    std::fs::remove_file(&file).unwrap();
}
