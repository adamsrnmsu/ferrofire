//! The field device as a HELICS federate (`fd::helics::spawn`): a value from a peer lands in the store and a queued write leaves
//! as one message, over a real broker in this process. Needs libhelics: skipped (loudly) unless $FERROFIRE_HELICS_LIB points
//! at it, which the ff-rust image sets.
#![cfg(feature = "helics")]

use ferrofire::fd::helics::{make_latest, spawn, Command, Format, HelicsCfg, MapPoint, Pace};
use ferrofire::fd::store::{Layout, Store};
use ferrofire::helics::ffi::Lib;
use ferrofire::helics::{Cli, Federate};
use ferrofire::model::{Kind, Value};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

fn point(name: &str, key: &str, kind: Kind) -> MapPoint {
    MapPoint {
        id: None,
        name: name.into(),
        kind,
        key: key.into(),
    }
}

fn store() -> Store {
    Store::new(Layout {
        points: vec![
            ("level".into(), Kind::Analog, None),
            ("cmd".into(), Kind::Analog, Some(0)),
        ],
        external: vec![
            ("t.level".into(), "level".into()),
            ("t.cmd".into(), "cmd".into()),
        ],
        internal: vec![],
    })
}

fn json(dir: &std::path::Path, file: &str, body: String) -> std::path::PathBuf {
    let p = dir.join(file);
    std::fs::write(&p, body).unwrap();
    p
}

/// A port whose successor is free too (the zmq broker binds `port` and `port + 1`).
/// Each call starts past the last (`NEXT`), as in tests/helics.rs: libhelics reuses an in-process core for an address it has
/// seen, and with a start from the process id alone the second exchange of a test got the first one's port back once its broker
/// had closed, so its device joined the old core ("Core has already moved to operating state"). Below 12000 for the reason
/// given there.
fn free_port_pair() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let free = |p: u16| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok();
    let start = 10000
        + (std::process::id() % 1500) as u16
        + NEXT.fetch_add(10, std::sync::atomic::Ordering::SeqCst);
    (start..11900)
        .find(|&p| free(p) && free(p + 1))
        .expect("no free port pair")
}

/// One device federate against one peer, `pace` the device's and `format` its command's; the peer must get `message`.
fn exchange(lib: &std::sync::Arc<Lib>, pace: Pace, format: Format, message: &str) {
    let port = free_port_pair();
    let broker = lib
        .broker(
            "zmq",
            &format!("ff-fd-{port}"),
            &format!("-f 2 --port={port} --local_interface=127.0.0.1"),
        )
        .unwrap();
    let dir = std::env::temp_dir().join(format!("ff-fd-helics-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let core = format!("\"core_type\":\"zmq\",\"core_init_string\":\"--broker_address=tcp://127.0.0.1:{port}\",\"period\":0.1");
    let rtu = json(
        &dir,
        "rtu.json",
        format!("{{\"name\":\"rtu\",{core},\"subscriptions\":[{{\"key\":\"ctl/level\",\"type\":\"double\"}}],\"endpoints\":[{{\"name\":\"out\",\"destination\":\"ctl/in\"}}]}}"),
    );
    let ctl = json(
        &dir,
        "ctl.json",
        format!("{{\"name\":\"ctl\",{core},\"publications\":[{{\"key\":\"ctl/level\",\"type\":\"double\",\"global\":true}}],\"endpoints\":[{{\"name\":\"in\"}}]}}"),
    );
    let cfg = HelicsCfg {
        config: rtu,
        library: None,
        pace,
        subs: vec![point("level", "ctl/level", Kind::Analog)],
        commands: vec![Command {
            endpoint: "out".into(),
            format,
            points: vec![point("cmd", "", Kind::Analog)],
        }],
    };
    let (s, stop) = (store(), CancellationToken::new());
    s.write("t.cmd", Value::Analog(2.5)).unwrap();
    let device = spawn(cfg, &Cli::default(), 0, 100, s.clone(), stop.clone()).unwrap();

    let mut f =
        ferrofire::helics::ffi::Fed::from_config(lib, &ctl, false, None, Box::new(|| false))
            .unwrap();
    f.enter_exec().unwrap();
    f.publish(0, Value::Analog(7.0)).unwrap();
    let (mut got, t0) = (None, Instant::now());
    for g in 1..=60 {
        f.request_time(g as f64 * 0.1).unwrap().unwrap();
        got = got.or(f.recv(0).unwrap());
        if got.is_some() && s.get("t.level") == Some(Value::Analog(7.0)) {
            break;
        }
    }
    f.finalize();
    drop(f);
    stop.cancel();
    assert_eq!(device.join().unwrap(), Ok(()));
    assert_eq!(got, Some(message.as_bytes().to_vec()));
    assert_eq!(s.get("t.level"), Some(Value::Analog(7.0)));
    assert!(s.queued("t.cmd").is_none() && s.get("t.cmd") == Some(Value::Analog(2.5)));
    assert!(t0.elapsed() < Duration::from_secs(20));
    drop(broker);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A device federate made from `rtu.json` (no delay in it) under `pace`, its `input_delay` read back after `make_latest`.
fn input_delay_under(lib: &std::sync::Arc<Lib>, pace: Pace) -> f64 {
    let port = free_port_pair();
    let broker = lib
        .broker(
            "zmq",
            &format!("ff-fd-{port}"),
            &format!("-f 1 --port={port} --local_interface=127.0.0.1"),
        )
        .unwrap();
    let dir = std::env::temp_dir().join(format!("ff-fd-helics-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let rtu = json(
        &dir,
        "rtu.json",
        format!("{{\"name\":\"rtu\",\"core_type\":\"zmq\",\"core_init_string\":\"--broker_address=tcp://127.0.0.1:{port}\"}}"),
    );
    let cfg = HelicsCfg {
        config: rtu.clone(),
        library: None,
        pace,
        subs: vec![],
        commands: vec![],
    };
    let mut fed =
        ferrofire::helics::ffi::Fed::from_config(lib, &rtu, false, None, Box::new(|| false))
            .unwrap();
    make_latest(&cfg, &fed).unwrap();
    let d = fed.input_delay().unwrap();
    fed.finalize();
    drop(fed);
    drop(broker);
    let _ = std::fs::remove_dir_all(&dir);
    d
}

#[test]
fn a_device_federate_reads_a_peers_value_and_sends_its_write_as_a_message() {
    if std::env::var_os("FERROFIRE_HELICS_LIB").is_none() {
        eprintln!("SKIPPED: FERROFIRE_HELICS_LIB is not set (the ff-rust image sets it)");
        return;
    }
    let lib = Lib::open(None).unwrap();
    exchange(&lib, Pace::Realtime, Format::Text, "cmd:2.500000");
    // the same exchange with the device event triggered (`latest`): it is granted times as the peer's data arrives
    exchange(&lib, Pace::Latest, Format::Text, "cmd:2.500000");
    // and with the command written as JSON
    exchange(
        &lib,
        Pace::Realtime,
        Format::Json,
        r#"[{"tag":"cmd","value":2.5}]"#,
    );
    // the flag and the 0.1 s default input delay are set under `latest` and not under `realtime` (one test: the port search is racy in parallel)
    assert_eq!(input_delay_under(&lib, Pace::Latest), 0.1);
    assert_eq!(input_delay_under(&lib, Pace::Realtime), 0.0);
    // SAFETY: every federate and broker of this process is finalized and freed above; nothing else opens libhelics here.
    unsafe { lib.close() };
}
