//! `ferrofire break`, `step` and `continue` end to end: a `ferrofire run`, a field device that also serves OPC UA, and the
//! commands, as processes over loopback.

use super::fd_rewind::{say, spawn, until, Kill};
use crate::common::ports::free_port;
use ferrofire::bennu::group_for;
use ferrofire::datagram::{Quality, Receiver};
use std::net::UdpSocket;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");

/// The pump fills the tank; `clock` is the model time.
const PLANT: &str = "version: 1
dt: 0.05
inputs:
  pump: {type: binary}
states:
  level: {ode: 'pump * 1.0', init: 0}
  clock: {ode: '1', init: 0}
outputs:
  pump: {type: binary}
  level: {type: analog}
  clock: {type: analog}
";
const TAGS: [&str; 5] = [
    "pump",
    "level",
    "clock",
    "ferrofire.lag_ms",
    "ferrofire.overruns",
];

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-brk-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// One of the three commands: whether it worked, and all it printed.
fn ferrofire(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
    let run = dir.join("run");
    let c = Command::new(BIN)
        .args(args)
        .env("FERROFIRE_RUN_DIR", run)
        .output();
    let o = c.unwrap();
    let text = [o.stdout, o.stderr].map(|b| String::from_utf8(b).unwrap());
    (o.status.success(), text.concat())
}

struct Range {
    dir: PathBuf,
    rep: String,
    ctl: String,
    opc: String,
    _children: Vec<Kill>,
}

impl Range {
    /// The plant publishes every third tick to an RTU and to `watch`.
    fn start(watch: u16) -> Range {
        let (d, udp, opc) = (dir("e2e"), free_port(), free_port());
        let [rep, ctl] = [free_port(), free_port()].map(|p| format!("tcp://127.0.0.1:{p}"));
        let xml = format!(
            "<SCEPTRE><field-device><name>rtu-1</name><cycle-time>50</cycle-time><tags>\
            <external-tag><name>cmd</name><io>O0</io><type>binary</type></external-tag>\
            <external-tag><name>rtu-1.level</name><io>I0</io><type>analog</type></external-tag></tags>\
            <comms><opcua-server><endpoint>tcp://127.0.0.1:{opc}</endpoint><node><tag>rtu-1.level</tag></node></opcua-server></comms>\
            <input><endpoint>udp://127.0.0.1:{udp}</endpoint><binary><id>O0</id><name>pump</name></binary>\
            <analog><id>I0</id><name>level</name></analog></input>\
            <output><endpoint>{rep}</endpoint><binary><id>O0</id><name>pump</name></binary></output></field-device></SCEPTRE>"
        );
        std::fs::write(d.join("rtu.xml"), xml).unwrap();
        std::fs::write(d.join("plant.yaml"), PLANT).unwrap();
        let [model, cfg] = ["plant.yaml", "rtu.xml"].map(|f| d.join(f).display().to_string());
        let to_rtu = format!("udp://127.0.0.1:{udp}");
        let to_watch = format!("udp://127.0.0.1:{watch}={}", TAGS.join(","));
        let run = [
            "run",
            &model,
            "--server",
            &rep,
            "--publish",
            &to_rtu,
            "--publish-tags",
            &to_watch,
            "--rate",
            "0.15",
        ];
        let children = vec![
            spawn(&d, &run),
            spawn(&d, &["field-device", "--file", &cfg, "--control", &ctl]),
        ];
        let r = Range {
            dir: d,
            rep,
            ctl,
            opc: format!("opc.tcp://127.0.0.1:{opc}"),
            _children: children,
        };
        until("the plant answers", || r.plant("level") == "0");
        until("the RTU answers", || {
            say(&r.ctl, "STATUS").contains("rtu-1")
        });
        let ready = std::net::TcpStream::connect;
        until("OPC UA", || ready(("127.0.0.1", opc)).is_ok());
        r
    }

    fn plant(&self, tag: &str) -> String {
        say(&self.rep, &format!("READ={tag}")).replace("ACK=", "")
    }

    fn level(&self) -> f64 {
        self.plant("level").parse().unwrap()
    }

    fn command(&self, on: bool) {
        let said = say(&self.ctl, &format!("BY=ann;WRITE=cmd:{on}"));
        assert!(said.starts_with("ACK="), "{said}");
    }

    fn does(&self, args: &[&str]) -> String {
        let (ok, said) = ferrofire(&self.dir, args);
        assert!(ok, "{args:?}: {said}");
        said
    }

    fn status(&self) -> String {
        self.does(&["break", "--status"])
    }
}

/// The plant time a stopped plant says it is at.
fn stopped_at(said: &str) -> f64 {
    let at = said
        .strip_prefix("stopped at ")
        .and_then(|s| s.split_once(" s: "));
    at.unwrap_or_else(|| panic!("{said}")).0.parse().unwrap()
}

/// The cells of the table's row for `tag`.
fn row(said: &str, tag: &str) -> Vec<String> {
    let mut rows = said
        .lines()
        .map(|l| l.split_whitespace().map(String::from).collect::<Vec<_>>());
    rows.find(|r| r.first().is_some_and(|t| t == tag))
        .unwrap_or_else(|| panic!("no {tag}: {said}"))
}

/// A published cycle: when it came, the points as text, and the trailer's `_ff.seq`.
#[derive(Clone)]
struct Frame {
    at: Instant,
    points: String,
    seq: u64,
}

impl Frame {
    fn value(&self, tag: &str) -> f64 {
        let points = self.points.split(',').filter_map(|p| p.split_once(':'));
        let mut found = points.filter(|(t, _)| *t == tag).map(|(_, v)| v);
        found.next().unwrap().parse().unwrap()
    }
}

type Frames = Arc<Mutex<Vec<Frame>>>;

/// Every datagram from now on, and whether a receiver ever called a tag stale.
fn watch(sock: UdpSocket, stop: Arc<AtomicBool>) -> (Frames, std::thread::JoinHandle<bool>) {
    let (frames, port) = (Frames::default(), sock.local_addr().unwrap().port());
    sock.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let out = frames.clone();
    let t = std::thread::spawn(move || {
        let mut rx = Receiver::new(&group_for(&format!("udp://127.0.0.1:{port}")), TAGS);
        let (mut b, mut stale) = ([0; 2000], false);
        while !stop.load(Relaxed) {
            let Ok(n) = sock.recv(&mut b) else { continue };
            rx.accept(&b[..n]).unwrap();
            stale |= TAGS
                .iter()
                .any(|t| rx.quality(t).unwrap().0 == Quality::Stale);
            let text = String::from_utf8_lossy(&b[1..n]).into_owned();
            let (points, rest) = text.split_once("_ff.seq:").unwrap();
            let seq = rest.split(',').next().unwrap().parse().unwrap();
            let points = points.to_string();
            let at = Instant::now();
            out.lock().unwrap().push(Frame { at, points, seq });
        }
        stale
    });
    (frames, t)
}

fn count(f: &Frames) -> usize {
    f.lock().unwrap().len()
}

#[test]
fn a_running_plant_stops_at_a_condition_steps_and_runs_on() {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (port, stop) = (
        sock.local_addr().unwrap().port(),
        Arc::new(AtomicBool::new(false)),
    );
    let (frames, watching) = watch(sock, stop.clone());
    let r = Range::start(port);
    let cond = "level > 0.52 && pump == 1"; // between two steps of 0.05
    let said = r.does(&["break", cond, "--fd", &r.ctl, "--opc", &r.opc]);
    assert!(
        said.starts_with("runs, at ") && said.contains(cond),
        "{said}"
    );

    r.command(true);
    until("it stops", || r.status().starts_with("stopped at "));
    let said = r.status();
    let at = stopped_at(&said);
    assert!(said.contains(cond), "{said}");
    // the first step over 0.52, in the REP copy and in the table
    let level = r.level();
    assert!((level - 0.55).abs() < 1e-9, "{level}");
    assert_eq!(r.plant("pump"), "true");
    // each layer as it was at that moment: at most one publish and one scan behind
    assert_eq!(row(&said, "TAG"), ["TAG", "MODEL", "rtu-1", "opc"]);
    let cells: Vec<f64> = row(&said, "level")[1..]
        .iter()
        .map(|v| v.parse().unwrap())
        .collect();
    assert!((cells[0] - level).abs() < 1e-5, "{said}");
    assert!(cells.iter().all(|c| (0.1..=cells[0]).contains(c)), "{said}");
    assert_eq!(row(&said, "pump"), ["pump", "true", "true", "-"]);
    assert!(
        said.contains("cmd=true by ann over control: acked"),
        "{said}"
    );
    assert!(
        said.contains("the provider answers, 0 writes queued"),
        "{said}"
    );

    // 50 frames: the same points, the state it stopped in, though that tick was not one that publishes
    std::thread::sleep(Duration::from_millis(250));
    let from = count(&frames);
    until("50 frames", || count(&frames) >= from + 50);
    let still = frames.lock().unwrap()[from..from + 50].to_vec();
    assert!(still.iter().all(|f| f.points == still[0].points));
    let took = still[49].at - still[0].at; // 49 periods of 0.15 s
    assert!(
        took > Duration::from_secs(6),
        "{took:?}: more than one a period"
    );
    assert!((still[0].value("level") - level).abs() < 1e-12);
    assert!((still[0].value("clock") - at).abs() < 1e-3);
    assert_eq!(r.status(), said, "the table of the stop is kept");

    // a write is acked and waits
    r.command(false);
    until("the write waits", || r.status().contains("pump=false"));
    let said = r.status();
    assert!(
        said.contains("wait for the next step: pump=false\n"),
        "{said}"
    );
    assert!(say(&r.ctl, "LOG=0").contains(r#""state":"acked","t_ms""#));
    assert!(say(&r.ctl, "STATUS").contains(r#""provider_ok":true"#));
    assert_eq!((r.plant("pump"), r.level()), ("true".into(), level));

    // 20 steps of 0.05 s, and the first one takes the write: the level does not move
    let said = r.does(&["step", "20"]);
    assert!((stopped_at(&said) - at - 1.0).abs() < 1e-9, "{at}: {said}");
    assert!(
        said.contains("the steps are done") && said.contains("no writes wait"),
        "{said}"
    );
    assert_eq!((r.plant("pump"), r.level()), ("false".into(), level));
    let all_say = |tag, v: &str| assert!(row(&said, tag)[1..].iter().all(|c| c == v), "{said}");
    all_say("level", "0.55"); // the RTU and its OPC UA server too, after a pause longer than any stale limit
    let from = count(&frames);
    until("the new state", || count(&frames) > from + 2);
    let last = frames.lock().unwrap().last().unwrap().clone();
    assert!((last.value("clock") - at - 1.0).abs() < 1e-3);
    // one more, so that it runs on from another tick of the publish period
    let said = r.does(&["step", "1"]);
    let at = stopped_at(&said);

    // it runs on at one second per second
    let said = r.does(&["continue"]);
    assert!(said.starts_with("runs, at "), "{said}");
    let from = Instant::now();
    std::thread::sleep(Duration::from_secs(2));
    let clock: f64 = r.plant("clock").parse().unwrap();
    let (ran, wall) = (clock - at, from.elapsed().as_secs_f64());
    assert!(ran > 0.5 && ran < wall + 0.3, "{ran} s in {wall} s");

    // the pump goes on again, the condition was false in between: it stops once more
    r.command(true);
    until("it stops again", || r.status().starts_with("stopped at "));
    r.does(&["continue"]);
    std::thread::sleep(Duration::from_millis(600));
    let said = r.status();
    assert!(
        said.starts_with("runs, at ") && said.contains("true now"),
        "{said}"
    );
    assert!(stopped_at(&r.does(&["break", "--now"])) > at);
    let said = r.does(&["break", "--clear"]);
    assert!(
        said.starts_with("stopped at ") && said.contains("no condition is set"),
        "{said}"
    );
    r.does(&["continue"]);

    stop.store(true, Relaxed);
    assert!(!watching.join().unwrap(), "a receiver called a tag stale");
    let frames = frames.lock().unwrap();
    for w in frames.windows(2) {
        assert_eq!(w[1].seq, w[0].seq + 1);
        let gap = w[1].at - w[0].at;
        assert!(gap < Duration::from_secs(1), "{gap:?}: the stream stopped");
        assert!(w[1].value("ferrofire.lag_ms") < 1000.0, "{}", w[1].points);
        let moved = w[1].value("clock") - w[0].value("clock");
        assert!((-1e-9..0.15 + 1e-9).contains(&moved), "{moved}: a jump");
    }
}

#[test]
fn what_cannot_stop_says_why() {
    let d = dir("no");
    let hw = "hardware:\n  - {name: d, endpoint: '127.0.0.1:1', points: {a: {address: 0}}}\n";
    std::fs::write(
        d.join("plant.yaml"),
        PLANT.replace("inputs:", &format!("{hw}inputs:")),
    )
    .unwrap();
    let (rep, udp) = (free_port(), free_port());
    let [rep, udp] = [
        format!("tcp://127.0.0.1:{rep}"),
        format!("udp://127.0.0.1:{udp}"),
    ];
    let model = d.join("plant.yaml").display().to_string();
    let _run = spawn(&d, &["run", &model, "--server", &rep, "--publish", &udp]);
    until("the plant answers", || say(&rep, "READ=level") == "ACK=0");
    let no = |args: &[&str], why: &str| {
        let (ok, said) = ferrofire(&d, args);
        assert!(!ok && said.contains(why), "{args:?}: {said}");
    };
    no(&["break", "--now"], "the plant drives hardware devices");
    no(&["break"], "required");
    no(&["break", "level > 1", "--now"], "cannot be used with");
    no(
        &["break", "--status", "--fd", "tcp://127.0.0.1:1"],
        "cannot be used with",
    );
    no(
        &["break", "--now", "--fd", "127.0.0.1:1"],
        "expected tcp://host:port",
    );
    no(&["step", "0"], "invalid value");
    no(
        &["continue", "--name", "opc"],
        "no running ferrofire process",
    );
}
