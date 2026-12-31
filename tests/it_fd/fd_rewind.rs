//! `ferrofire rewind` end to end: a `ferrofire run --rewind`, a field device with a seal-in rung and a timer, and the client, as
//! three processes over loopback.

use crate::common::ports::free_port;
use ferrofire::transport::{requester, Requester};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");

/// The pump fills the tank; the RTU decides about the pump.
const PLANT: &str = "version: 1
dt: 0.05
inputs:
  pump: {type: binary}
  running: {type: binary}
states:
  level: {ode: 'pump * 1.0', init: 0}
outputs:
  pump: {type: binary}
  running: {type: binary}
  level: {type: analog}
";

const LADDER: &str = "vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: stop, address: '%IX0.1', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: run, address: '%QX0.1', type: BOOL}
rungs:
  - - parallel: [[{contact: start}], [{contact: motor}]]
    - {contact: stop, nc: true}
    - {coil: motor}
  - - {contact: motor}
    - {timer: TON, instance: t1, preset_ms: 1000}
    - {coil: run}
";

/// Seconds between two publishes: seven ticks, so a whole second is seldom a tick that publishes.
const PERIOD: f64 = 0.35;
const REWIND: &str = "<control rewind=\"true\"/>";

pub(super) struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        // SIGTERM first: a process that is killed leaves no coverage, and `make crap` then sees the code that ran in it as untested
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let t = Instant::now();
        while matches!(self.0.try_wait(), Ok(None)) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Range {
    dir: PathBuf,
    rep: String,
    ctl: String,
    _children: Vec<Kill>,
}

pub(super) fn spawn(dir: &Path, args: &[&str]) -> Kill {
    let mut c = Command::new(BIN);
    c.args(args).env("FERROFIRE_RUN_DIR", dir.join("run"));
    let log = std::fs::File::create(dir.join(format!("{}.log", args[0]))).unwrap();
    c.stdout(log.try_clone().unwrap()).stderr(log);
    Kill(c.spawn().unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-rwd-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("plant.yaml"), PLANT).unwrap();
    std::fs::write(d.join("p.yaml"), LADDER).unwrap();
    d
}

/// A provider with `flags`, publishing every `period` seconds to an RTU whose config holds `control`, and to `watch`.
fn range(name: &str, period: f64, flags: &[&str], control: &str, watch: u16) -> Range {
    let (d, udp) = (dir(name), free_port());
    let [rep, ctl] = [free_port(), free_port()].map(|p| format!("tcp://127.0.0.1:{p}"));
    let own = ["start", "stop"].map(|n| {
        format!("<internal-tag><name>{n}</name><type>binary</type><status>false</status></internal-tag>")
    });
    let xml = format!(
        "<SCEPTRE><field-device><name>rtu</name><cycle-time>100</cycle-time>{control}<tags>{}\
        <external-tag><name>motor</name><io>O0</io><type>binary</type></external-tag>\
        <external-tag><name>run</name><io>O1</io><type>binary</type></external-tag></tags>\
        <ladder><file>p.yaml</file></ladder>\
        <input><endpoint>udp://127.0.0.1:{udp}</endpoint><binary><id>O0</id><name>pump</name></binary>\
        <binary><id>O1</id><name>running</name></binary></input>\
        <output><endpoint>{rep}</endpoint><binary><id>O0</id><name>pump</name></binary>\
        <binary><id>O1</id><name>running</name></binary></output></field-device></SCEPTRE>",
        own.concat()
    );
    std::fs::write(d.join("rtu.xml"), xml).unwrap();
    let [model, cfg] = ["plant.yaml", "rtu.xml"].map(|f| d.join(f).display().to_string());
    let (to_rtu, to_watch) = (
        format!("udp://127.0.0.1:{udp}"),
        format!(
            "udp://127.0.0.1:{watch}={}",
            "pump,running,level,ferrofire.lag_ms,ferrofire.overruns"
        ),
    );
    let mut run = vec!["run", &model, "--server", &rep, "--publish", &to_rtu];
    let period = period.to_string();
    run.extend(["--publish-tags", &to_watch, "--rate", &period]);
    run.extend(flags);
    let children = vec![
        spawn(&d, &run),
        spawn(&d, &["field-device", "--file", &cfg, "--control", &ctl]),
    ];
    let r = Range {
        dir: d,
        rep,
        ctl,
        _children: children,
    };
    until("the RTU works with the plant", || {
        r.device("STATUS").contains(r#""provider_ok":true"#) && r.plant("READ=pump") == "ACK=false"
    });
    r
}

pub(super) fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn say(ep: &str, line: &str) -> String {
    let mut c: Box<dyn Requester> = requester(ep, 1000).unwrap();
    let r = c.call(format!("{line}\0").as_bytes()).unwrap_or_default();
    String::from_utf8(r)
        .unwrap()
        .trim_end_matches(['\0', ','])
        .to_string()
}

impl Range {
    fn device(&self, line: &str) -> String {
        say(&self.ctl, line)
    }
    fn plant(&self, line: &str) -> String {
        say(&self.rep, line)
    }
    fn pulse(&self, tag: &str) {
        for v in [true, false] {
            assert!(self.device(&format!("WRITE={tag}:{v}")).starts_with("ACK="));
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    /// Whether it worked, and all it printed.
    fn rewind(&self, args: &[&str]) -> (bool, String) {
        let run = self.dir.join("run");
        let c = Command::new(BIN)
            .arg("rewind")
            .args(args)
            .env("FERROFIRE_RUN_DIR", run)
            .output();
        let o = c.unwrap();
        let text = [o.stdout, o.stderr].map(|b| String::from_utf8(b).unwrap());
        (o.status.success(), text.concat())
    }
}

/// `(_ff.seq, _ff.cyc, _ff.pt, lag in ms, pump, when it came in s)` of every datagram, until `stop`.
fn watch(sock: UdpSocket, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<Vec<[f64; 6]>> {
    sock.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    std::thread::spawn(move || {
        let (mut b, mut out, t0) = ([0; 2000], vec![], Instant::now());
        while !stop.load(Relaxed) {
            let Ok(n) = sock.recv(&mut b) else { continue };
            let text = String::from_utf8_lossy(&b[1..n]).into_owned();
            let field = |k: &str| {
                let at = text.split_once(&format!("{k}:"));
                let at = at.and_then(|(_, r)| r.split(',').next()?.parse().ok());
                at.unwrap_or(f64::NAN)
            };
            let pump = f64::from(u8::from(text.contains("pump:true")));
            let [seq, cyc, pt, lag] =
                ["_ff.seq", "_ff.cyc", "_ff.pt", "ferrofire.lag_ms"].map(field);
            out.push([seq, cyc, pt, lag, pump, t0.elapsed().as_secs_f64()]);
        }
        out
    })
}

/// The operator stops the pump; the next publish shows it.
fn stop_pump(r: &Range) {
    r.pulse("stop");
    until("the pump is off", || r.plant("READ=pump") == "ACK=false");
    std::thread::sleep(Duration::from_secs_f64(1.5 * PERIOD));
}

#[test]
fn the_plant_and_its_rtu_go_back_together_and_the_plant_alone_does_not_stay_back() {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (port, stop) = (
        sock.local_addr().unwrap().port(),
        Arc::new(AtomicBool::new(false)),
    );
    let seen = watch(sock, stop.clone());
    let r = range("e2e", PERIOD, &["--rewind"], REWIND, port);
    std::thread::sleep(Duration::from_millis(1100));
    r.pulse("start");
    until("the timer", || r.plant("READ=running") == "ACK=true");
    // a rewind of 2 s lands up to 3 s back, and the timer is to be done there
    std::thread::sleep(Duration::from_millis(3100));
    let level = |r: &Range| {
        let t = r.plant("READ=level");
        t.trim_start_matches("ACK=").parse::<f64>().unwrap()
    };
    stop_pump(&r);
    let full = level(&r);

    // both go back: the motor is sealed in again, and stays on with no new pulse
    let (ok, said) = r.rewind(&["2", "--fd", &r.ctl]);
    assert!(ok, "{said}");
    for part in ["plant: held at ", ": back at ", "plant: back at "] {
        assert!(said.contains(part), "{said}");
    }
    assert!(level(&r) < full, "{said}");
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(900) {
        assert_eq!(r.plant("READ=pump"), "ACK=true", "{said}");
        assert_eq!(r.plant("READ=running"), "ACK=true", "{said}");
        std::thread::sleep(Duration::from_millis(30));
    }
    until("the tank is fuller than before", || level(&r) > full);
    assert!(r.device("STATUS").contains(r#""provider_ok":true"#));

    // the negative control: the plant alone goes back, and the RTU stops the pump again
    std::thread::sleep(Duration::from_millis(1100));
    stop_pump(&r);
    let (ok, said) = r.rewind(&["2"]);
    assert!(ok, "{said}");
    until("the RTU sends its old command", || {
        r.plant("READ=pump") == "ACK=false"
    });

    // the RTU lost its past with that, so it cannot go where the plant can
    let (ok, said) = r.rewind(&["3", "--fd", &r.ctl]);
    assert!(
        !ok && said.contains("it cannot go back to") && said.contains("nothing was put back"),
        "{said}"
    );

    stop.store(true, Relaxed);
    let seen = seen.join().unwrap();
    let mut backward = vec![];
    for w in seen.windows(2) {
        let ([seq, cyc, pt, ..], next) = (w[0], w[1]);
        assert!(
            next[0] == seq + 1.0 && next[1] == cyc + 1.0,
            "{w:?}: no receiver drops one"
        );
        assert!(next[3] < 1000.0, "{w:?}: the lag jumped");
        assert!(next[5] - w[0][5] < 1.5, "{w:?}: the stream stopped");
        let publishes = pt / PERIOD;
        assert!(
            (publishes - publishes.round()).abs() < 0.01,
            "{w:?}: another tick publishes"
        );
        if next[2] < pt {
            backward.push([w[0][4], next[4]]);
        }
    }
    let off_then_on = [0.0, 1.0];
    assert_eq!(
        backward, [off_then_on; 2],
        "the pump at each step back in plant time"
    );
}

/// With 2 s between two publishes, the first one after a rewind has the same plant time as the last one before it.
#[test]
fn a_device_goes_back_with_a_plant_that_publishes_seldom() {
    let r = range("slow", 2.0, &["--rewind"], REWIND, free_port());
    let status = || {
        let said = r.device("STATUS");
        serde_json::from_str::<serde_json::Value>(&said["ACK=".len()..]).unwrap()
    };
    // held at about 5.4 s the plant goes back to 4 s and publishes there; held at about 6.4 s it goes to 5 s, and publishes at 6 s
    for (heard, held_after) in [(4.0, 1.4), (6.0, 0.4)] {
        until("the plant time", || {
            status()["rewind"]["to"].as_f64() >= Some(heard)
        });
        std::thread::sleep(Duration::from_secs_f64(held_after));
        let (ok, said) = r.rewind(&["1", "--fd", &r.ctl]);
        assert!(ok, "{said}");
        let now = status();
        assert_eq!(now["rewind"]["waits"], false, "{said}{now}");
        until("the RTU scans again", || status()["cycle"] != now["cycle"]);
    }
    r.pulse("start");
    until("the pump runs", || r.plant("READ=pump") == "ACK=true");
}

#[test]
fn a_provider_or_a_device_that_does_not_keep_its_past_says_so() {
    let r = range("off", PERIOD, &[], "", free_port());
    let (ok, said) = r.rewind(&["1"]);
    assert!(
        !ok && said.contains("start the provider with `ferrofire run --rewind`"),
        "{said}"
    );
    let (ok, said) = r.rewind(&["1", "--fd", &r.ctl]);
    assert!(!ok && said.contains("<control rewind=\"true\"/>"), "{said}");
    for bad in ["0", "601", "x"] {
        assert!(!r.rewind(&[bad]).0);
    }
}

#[test]
fn a_model_that_cannot_go_back_is_refused_at_the_start() {
    let model = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/feeder/ieee13.e2e.yaml"
    );
    let o = Command::new(BIN)
        .args(["run", model, "--rewind"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && said.contains("--rewind: the model has a distribution feeder"),
        "{said}"
    );
}
