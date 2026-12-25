//! fd-ladder task 5: a ladder program on a field device, driven over Modbus on 127.0.0.1, against the same program in a plc
//! block. The device's cycle is wall time, so the comparison is by the order of the changes the device sends the provider
//! (motor on, alarm on, motor off, alarm off), not by a clock; the scan-for-scan pin is `fd::ladder::tests`.

use crate::common;

use common::modbus::{ask, free_port, good};
use ferrofire::bennu::{frame, group_for};
use ferrofire::fd::config::{Config, Opts};
use ferrofire::fd::proto;
use ferrofire::model::diagram::ladder::Program;
use ferrofire::model::{Model, Value};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

const CYCLE_MS: u64 = 20;
/// Coil addresses: start, stop, motor, alarm.
const COILS: [&str; 4] = ["start", "stop", "motor", "alarm"];

/// The seal-in plus alarm timer, as studio's program form; `PT` is the preset in ms.
const TANK: &str = "vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: stop, address: '%IX0.1', type: BOOL}
  - {name: high, address: '%IX0.2', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: alarm, address: '%QX0.1', type: BOOL}
rungs:
  - - parallel: [[{contact: start}], [{contact: motor}]]
    - {contact: stop, nc: true}
    - {coil: motor}
  - - {contact: high}
    - {timer: TON, instance: t1, preset_ms: PT}
    - {coil: alarm}
";

fn config(dir: &std::path::Path, ladder: &str, modbus: u16, udp: u16, prov: u16) -> String {
    let log = dir.join("modbus.log").display().to_string();
    let tags: String = COILS
        .iter()
        .enumerate()
        .map(|(i, n)| {
            format!("<external-tag><name>{n}</name><io>O{i}</io><type>binary</type></external-tag>")
        })
        .collect();
    let coils: String = COILS
        .iter()
        .enumerate()
        .map(|(i, n)| format!("<coil><address>{i}</address><tag>{n}</tag></coil>"))
        .collect();
    let points: String = COILS
        .iter()
        .enumerate()
        .map(|(i, n)| format!("<binary><id>O{i}</id><name>p.{n}</name></binary>"))
        .collect();
    format!(
        "<SCEPTRE><field-device><name>d</name><cycle-time>{CYCLE_MS}</cycle-time>\
        <tags>{tags}<external-tag><name>high</name><io>I0</io><type>binary</type></external-tag></tags>\
        <comms><modbus-server><endpoint>tcp://127.0.0.1:{modbus}</endpoint><event-logging>{log}</event-logging>{coils}</modbus-server></comms>\
        <input><endpoint>udp://127.0.0.1:{udp}</endpoint><binary><id>I0</id><name>p.high</name></binary></input>\
        <output><endpoint>tcp://127.0.0.1:{prov}</endpoint>{points}</output>{ladder}\
        </field-device></SCEPTRE>"
    )
}

/// A provider that ACKs every WRITE and records the `motor`/`alarm` items in arrival order.
fn provider(
    port: u16,
    stop: CancellationToken,
    seen: Arc<Mutex<Vec<(String, bool)>>>,
) -> std::thread::JoinHandle<()> {
    let rep = zmq::Context::new().socket(zmq::REP).unwrap();
    rep.set_rcvtimeo(100).unwrap();
    rep.bind(&format!("tcp://127.0.0.1:{port}")).unwrap();
    std::thread::spawn(move || {
        while !stop.is_cancelled() {
            let Ok(req) = rep.recv_bytes(0) else { continue };
            let text = String::from_utf8_lossy(&req)
                .trim_end_matches('\0')
                .to_string();
            for item in text.trim_start_matches("WRITE=").split(',') {
                let Some((point, v)) = item.split_once(':') else {
                    continue;
                };
                let name = point.trim_start_matches("p.");
                if name == "motor" || name == "alarm" {
                    seen.lock().unwrap().push((name.to_string(), v == "true"));
                }
            }
            rep.send("ACK=\0", 0).unwrap();
        }
    })
}

/// The program in a plc block (`scan: 1` at the device's dt): the sequence of `(output, value)` changes for the script
/// start pulse, `high` on until the alarm rises, stop, `high` off.
fn reference(p: &Program, pt_cap: usize) -> Vec<(String, bool)> {
    let prog = serde_json::to_string(p).unwrap();
    let yaml = format!(
        "version: 2\ndt: {}\nprograms:\n  p: {prog}\nblocks:
  - {{id: plc1, type: plc, params: {{program: p, scan: 1}}}}
  - {{id: i1, type: input, params: {{tag: start, kind: binary, default: 0}}}}
  - {{id: i2, type: input, params: {{tag: stop, kind: binary, default: 0}}}}
  - {{id: i3, type: input, params: {{tag: high, kind: binary, default: 0}}}}
  - {{id: o1, type: output, params: {{tag: motor, kind: binary}}}}
  - {{id: o2, type: output, params: {{tag: alarm, kind: binary}}}}
wires:
  - {{from: i1.out, to: plc1.start}}
  - {{from: i2.out, to: plc1.stop}}
  - {{from: i3.out, to: plc1.high}}
  - {{from: plc1.motor, to: o1.in}}
  - {{from: plc1.alarm, to: o2.in}}
",
        CYCLE_MS as f64 / 1000.0
    );
    let mut m = Model::load(&yaml).unwrap();
    let (mut seq, mut last) = (vec![], [false, false]);
    let mut run = |m: &mut Model, steps: usize, until: Option<usize>| {
        for _ in 0..steps {
            m.step(CYCLE_MS as f64 / 1000.0);
            for (i, n) in ["motor", "alarm"].iter().enumerate() {
                let now = m.get(n) == Some(Value::Binary(true));
                if now != last[i] {
                    seq.push((n.to_string(), now));
                    last[i] = now;
                }
            }
            if until.is_some_and(|i| last[i]) {
                return;
            }
        }
    };
    let w = |m: &mut Model, t: &str, v: bool| m.apply_writes(&[(t.into(), Value::Binary(v))]);
    run(&mut m, 3, None);
    w(&mut m, "start", true);
    run(&mut m, 3, None);
    w(&mut m, "start", false);
    run(&mut m, 3, None);
    w(&mut m, "high", true);
    run(&mut m, pt_cap, Some(1));
    w(&mut m, "stop", true);
    run(&mut m, 3, None);
    w(&mut m, "high", false);
    run(&mut m, 3, None);
    seq
}

async fn coil(port: u16, i: usize) -> bool {
    ask(port, &good(1, &[1, 0, i as u8, 0, 1])).await[9] == 1
}

async fn write_coil(port: u16, i: usize, on: bool) {
    let v = if on { 0xFF } else { 0 };
    ask(port, &good(2, &[5, 0, i as u8, v, 0])).await;
}

async fn until(port: u16, i: usize, want: bool, what: &str) {
    let t = Instant::now();
    while coil(port, i).await != want {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        // each look is a new connection: without a pause they use up macOS's 16k ephemeral ports in TIME_WAIT
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Run the device with `ladder_xml` and the program file in `file`, drive it, and compare with the plc block.
async fn drive(name: &str, file: (&str, &[u8]), ladder_xml: &str, p: &Program, pt_cap: usize) {
    let dir = std::env::temp_dir().join(format!("ff-fdladder-e2e-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file.0), file.1).unwrap();
    let (modbus, udp, prov) = (free_port(), free_port(), free_port());
    let (stop, seen) = (CancellationToken::new(), Arc::new(Mutex::new(vec![])));
    let prov_thread = provider(prov, stop.clone(), seen.clone());
    let xml = config(&dir, ladder_xml, modbus, udp, prov);
    let cfg = Config::parse_in(&xml, &dir, proto::REGISTRY, &Opts::default()).unwrap();
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false)
    });
    // `high` is a stream from the provider; the test flips it.
    let (high, ep) = (
        Arc::new(AtomicBool::new(false)),
        format!("udp://127.0.0.1:{udp}"),
    );
    let sender = std::thread::spawn({
        let (done, high) = (stop.clone(), high.clone());
        move || {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            while !done.is_cancelled() {
                let body = format!("p.high:{},\0", high.load(Relaxed));
                let _ = s.send_to(&frame(&group_for(&ep), body.as_bytes()), ("127.0.0.1", udp));
                std::thread::sleep(Duration::from_millis(3));
            }
        }
    });
    let (start, stp, motor, alarm) = (0, 1, 2, 3);
    write_coil(modbus, start, true).await;
    until(modbus, motor, true, "motor on after start").await;
    write_coil(modbus, start, false).await;
    // the seal-in holds the motor with start released; give it a few cycles to drop if it were going to
    tokio::time::sleep(Duration::from_millis(CYCLE_MS * 5)).await;
    assert!(
        coil(modbus, motor).await,
        "seal-in dropped when start was released"
    );
    assert!(!coil(modbus, alarm).await);
    high.store(true, Relaxed);
    until(modbus, alarm, true, "alarm on after PT").await;
    write_coil(modbus, stp, true).await;
    until(modbus, motor, false, "motor off after stop").await;
    assert!(
        coil(modbus, alarm).await,
        "alarm follows high, not the motor"
    );
    high.store(false, Relaxed);
    until(modbus, alarm, false, "alarm off after high drops").await;
    stop.cancel();
    dev.join().unwrap().unwrap();
    prov_thread.join().unwrap();
    sender.join().unwrap();
    let want = reference(p, pt_cap);
    // the first scan sends every %Q once (both false here), whatever the order, so a restart re-syncs the provider
    let mut seen = seen.lock().unwrap().clone();
    let mut first: Vec<_> = seen.drain(..2).collect();
    first.sort();
    assert_eq!(first, [("alarm".into(), false), ("motor".into(), false)]);
    assert_eq!(seen, want, "device changes vs the plc block's");
    assert_eq!(want.len(), 4, "{want:?}");
}

#[tokio::test]
async fn seal_in_over_modbus_matches_the_plc_block() {
    let text = TANK.replace("PT", "600");
    let d = ferrofire::model::diagram::parse(&format!(
        "version: 2\ndt: 0.02\nprograms:\n  p:\n{}blocks: []\nwires: []\n",
        text.lines()
            .map(|l| format!("    {l}\n"))
            .collect::<String>()
    ))
    .unwrap();
    let p = d.programs["p"].clone();
    let json = serde_json::to_vec_pretty(&p).unwrap();
    drive(
        "json",
        ("tank.json", &json),
        "<ladder><file>tank.json</file></ladder>",
        &p,
        200,
    )
    .await;
}

/// `tests/fixtures/tc6/start_stop_ton.xml` is hand-written from memory of the PLCopen schema, not a file OpenPLC Editor saved
/// (unverified, bead ferrofire-d5o); it stands in for one. PT is 3 s there, so 150 scans at 20 ms.
#[tokio::test]
async fn openplc_style_tc6_file_runs_the_same_way() {
    let xml = std::fs::read("tests/fixtures/tc6/start_stop_ton.xml").unwrap();
    let all = ferrofire::model::diagram::tc6::import(std::str::from_utf8(&xml).unwrap()).unwrap();
    let p = all[0].1.clone();
    drive(
        "tc6",
        ("start_stop.xml", &xml),
        "<ladder><file>start_stop.xml</file></ladder>",
        &p,
        400,
    )
    .await;
}

/// `tests/fixtures/tc6/export_tank.xml` is what studio's export writes (the same bytes `tests/tc6.rs` pins). The device
/// must run it as it runs the program in a plc block.
#[tokio::test]
async fn studio_tc6_export_runs_the_same_way() {
    let xml = std::fs::read("tests/fixtures/tc6/export_tank.xml").unwrap();
    let all = ferrofire::model::diagram::tc6::import(std::str::from_utf8(&xml).unwrap()).unwrap();
    let p = all[0].1.clone();
    drive(
        "export",
        ("export_tank.xml", &xml),
        "<ladder><file>export_tank.xml</file></ladder>",
        &p,
        400,
    )
    .await;
}

/// No `<ladder>`: the device serves a Modbus write as it always did.
#[tokio::test]
async fn stock_config_without_ladder_still_serves_modbus() {
    let dir = std::env::temp_dir().join(format!("ff-fdladder-e2e-{}-stock", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (modbus, udp, prov) = (free_port(), free_port(), free_port());
    let (stop, seen) = (CancellationToken::new(), Arc::new(Mutex::new(vec![])));
    let prov_thread = provider(prov, stop.clone(), seen);
    let cfg = Config::parse(
        &config(&dir, "", modbus, udp, prov),
        proto::REGISTRY,
        &Opts::default(),
    )
    .unwrap();
    assert!(cfg.ladder.is_none());
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false)
    });
    write_coil(modbus, 2, true).await;
    until(modbus, 2, true, "a written coil reads back").await;
    stop.cancel();
    dev.join().unwrap().unwrap();
    prov_thread.join().unwrap();
}

/// `ferrofire watch` with the real binary as firmware, and its stderr (the device's log goes there too).
struct Watched {
    dir: std::path::PathBuf,
    child: std::process::Child,
}

impl Watched {
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("err")).unwrap_or_default()
    }

    fn count(&self, what: &str) -> usize {
        self.log().matches(what).count()
    }

    /// The waits are long: the watcher hashes the debug binary (hundreds of MB) on every poll.
    async fn wait(&self, what: &str, n: usize) {
        let t = Instant::now();
        while self.count(what) < n {
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "{what}:\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        // SIGTERM so the watcher stops its device too
        let _ = std::process::Command::new("kill")
            .arg(self.child.id().to_string())
            .status();
        let _ = self.child.wait();
    }
}

/// One request on an open Modbus connection; panics when the device closed it.
async fn on(s: &mut TcpStream, pdu: &[u8]) -> Vec<u8> {
    s.write_all(&good(1, pdu)).await.unwrap();
    let mut head = [0; 7];
    s.read_exact(&mut head).await.expect("connection open");
    let mut body = vec![0; u16::from_be_bytes([head[4], head[5]]) as usize - 1];
    s.read_exact(&mut body).await.unwrap();
    body
}

async fn bit(s: &mut TcpStream, i: u8) -> bool {
    on(s, &[1, 0, i, 0, 1]).await[2] == 1
}

#[tokio::test]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: misses its wall-clock TON bound on a loaded Mac"
)]
async fn watch_swaps_a_new_ladder_without_a_restart() {
    const PT: Duration = Duration::from_secs(8);
    let dir = std::env::temp_dir().join(format!("ff-fdladder-swap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let v1 = TANK.replace("PT", "8000");
    // v2 drops the seal-in's stop contact for an alarm interlock: with alarm on, the motor drops
    let v2 = v1.replace("{contact: stop, nc: true}", "{contact: alarm, nc: true}") + "...\n";
    std::fs::write(dir.join("tank.yaml"), &v1).unwrap();
    let (modbus, udp, prov) = (free_port(), free_port(), free_port());
    let (stop, seen) = (CancellationToken::new(), Arc::new(Mutex::new(vec![])));
    let prov_thread = provider(prov, stop.clone(), seen.clone());
    let ladder = "<ladder><file>tank.yaml</file></ladder>";
    let xml = config(&dir, ladder, modbus, udp, prov);
    std::fs::write(dir.join("config.xml"), &xml).unwrap();
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["watch", "--poll-ms", "50", "--firmware"])
        .arg(env!("CARGO_BIN_EXE_ferrofire"))
        .arg("--file")
        .arg(dir.join("config.xml"))
        .arg("--run-dir")
        .arg(dir.join("run"))
        .current_dir(&dir)
        .stderr(std::fs::File::create(dir.join("err")).unwrap())
        .spawn()
        .unwrap();
    let w = Watched {
        dir: dir.clone(),
        child,
    };
    let ep = format!("udp://127.0.0.1:{udp}");
    let sender = std::thread::spawn({
        let done = stop.clone();
        move || {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            while !done.is_cancelled() {
                let body = frame(&group_for(&ep), b"p.high:true,\0");
                let _ = s.send_to(&body, ("127.0.0.1", udp));
                std::thread::sleep(Duration::from_millis(3));
            }
        }
    });
    w.wait("watch: started", 1).await;
    let t = Instant::now();
    let mut s = loop {
        if let Ok(s) = TcpStream::connect(("127.0.0.1", modbus)).await {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "{}", w.log());
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    // `high` has been streaming since before the device started, so the TON runs from about now
    on(&mut s, &[5, 0, 0, 0xFF, 0]).await;
    let timing = Instant::now();
    while !bit(&mut s, 2).await {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    on(&mut s, &[5, 0, 0, 0, 0]).await;
    tokio::time::sleep(PT / 2).await;
    assert!(!bit(&mut s, 3).await, "alarm before the swap");

    // a half-written file: refused, the old program keeps running, and the watcher does not ask again
    // (cut at the end of a line, where the rest is a valid shorter program)
    let half = v2.find("  - - {contact: high}").unwrap();
    std::fs::write(dir.join("tank.yaml"), &v2[..half]).unwrap();
    w.wait("new program refused, the old one runs on", 1).await;
    assert!(w.log().contains("tank.yaml"), "{}", w.log());
    assert!(bit(&mut s, 2).await, "motor kept by the old program");

    // on a slow machine the TON may be done already, and the check after the swap would prove nothing
    assert!(!bit(&mut s, 3).await, "alarm before the swap");
    std::fs::write(dir.join("tank.yaml"), &v2).unwrap();
    w.wait("ladder: the new program runs", 1).await;
    let swapped = Instant::now();
    // the TON kept its elapsed time: it fires well before a whole PT after the swap
    while !bit(&mut s, 3).await {
        assert!(
            swapped.elapsed() < PT * 3 / 4,
            "TON restarted at the swap, {:?} after its start\n{}",
            timing.elapsed(),
            w.log()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // and the new logic is what runs
    while bit(&mut s, 2).await {
        assert!(
            swapped.elapsed() < PT,
            "v2 interlock never dropped the motor"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // one signal is one load: nothing more is read on the later cycles
    assert_eq!(w.count("new program refused"), 1, "{}", w.log());
    assert_eq!(w.count("ladder: the new program runs"), 1, "{}", w.log());
    assert_eq!(w.count("watch: started"), 1, "{}", w.log());
    assert_eq!(w.count("watch: restart"), 0, "{}", w.log());

    let mut xml = xml;
    xml.push_str("<!-- changed -->");
    std::fs::write(dir.join("config.xml"), xml).unwrap();
    w.wait("watch: restart: config changed", 1).await;
    w.wait("watch: started", 2).await;
    let mut head = [0; 1];
    assert!(
        matches!(s.read(&mut head).await, Ok(0) | Err(_)),
        "the old device is gone"
    );
    drop(w);
    stop.cancel();
    prov_thread.join().unwrap();
    sender.join().unwrap();
}
