//! `ferrofire blame`: a recorded run of a tank, made by the engine and the recorder without sockets or waiting, judged by the
//! real binary. One test runs a provider and a field device, records them and collects the writes from the device.

use crate::common::group;
use crate::common::ports::free_port;
use ferrofire::bennu::{datagrams_msg, group_for, load_model, tick_and_publish, Shared, Target};
use ferrofire::model::Value;
use ferrofire::probe::Recorder;
use ferrofire::transport::{requester, Publisher, Requester};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");

/// The tank of the pump station: 50 m2, an orifice with cv 0.3, a pump of 0.5 m3/s. With the valve open the level rests where the
/// orifice takes what the pump gives: (0.5 / 0.3)^2 = 2.7778 m. With the valve closed it rises 0.5 / 50 = 0.01 m each second.
const TANK: &str = r#"
version: 1
dt: 0.1
params: {area: 50, cv: 0.3, q: 0.5}
inputs:
  pump.run:   {type: binary, default: true}
  valve.open: {type: analog, default: 1, min: 0, max: 1}
  level.sp:   {type: analog, default: 2, min: 0, max: 10}   # nothing reads it
states:
  tank.level: {ode: "(pump.flow - valve.flow) / area", init: 2.7777777777777777, min: 0, max: 10}
outputs:
  pump.run:   {type: binary}
  valve.open: {type: analog}
  level.sp:   {type: analog}
  pump.flow:  {type: analog, expr: "pump.run ? q : 0"}
  valve.flow: {type: analog, expr: "valve.open * cv * sqrt(max(tank.level, 0))"}
  tank.level: {type: analog}
"#;
const REST: f64 = 25.0 / 9.0;

type W<'a> = (f64, &'a str, Value);
const CLOSE: Value = Value::Analog(0.0);
const STOP: Value = Value::Binary(false);

struct Tap(Arc<Mutex<Vec<String>>>);

impl Publisher for Tap {
    fn publish(&self, msg: &str) {
        self.0.lock().unwrap().push(msg.into());
    }
    fn describe(&self) -> String {
        "tap".into()
    }
}

/// A directory of its own with the model, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str, model: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("ff-blame-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("model.yaml"), model).unwrap();
        Dir(d)
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }

    /// Run the model for `secs` seconds as the engine does, with `writes` at their seconds, publishing on each `every`-th tick. The
    /// recorder hears it from second `from` on.
    fn record(&self, writes: &[W], (from, secs): (f64, f64), every: u64) {
        let mut m = load_model(Some(&self.path("model.yaml"))).unwrap();
        let (sh, log) = (Mutex::new(Shared::default()), Arc::default());
        let all = Target::all(Box::new(Tap(Arc::clone(&log))));
        let tags: Vec<String> = m.tags().map(|(t, _)| t.to_string()).collect();
        let g = group_for("udp://239.0.0.1:40000");
        let mut rec = Recorder::new(&g, tags, 3);
        let (mut csv, mut snap) = (rec.header() + "\n", vec![]);
        for k in 0..(secs / m.dt).round() as u64 + 1 {
            let now = k as f64 * m.dt;
            for (_, tag, v) in writes.iter().filter(|w| (w.0 - now).abs() < m.dt / 2.0) {
                sh.lock().unwrap().queue.push((tag.to_string(), *v));
            }
            tick_and_publish(&mut m, &sh, std::slice::from_ref(&all), &mut snap, k, every);
            let msgs = std::mem::take(&mut *log.lock().unwrap());
            for d in msgs
                .iter()
                .flat_map(|m| datagrams_msg(&g, m, k / every, k / every, 1 + k))
            {
                if now >= from - 1e-9 {
                    csv.extend(rec.feed(&d, now - from).map(|r| r + "\n"));
                }
            }
        }
        csv.extend(rec.finish().map(|r| r + "\n"));
        self.put("run.csv", &csv);
    }

    /// The write log: `writes` with their times counted from second `from`.
    fn log(&self, writes: &[W], from: f64) {
        let line = |w: &W| {
            let v = match w.2 {
                Value::Binary(b) => b.to_string(),
                Value::Analog(x) => x.to_string(),
            };
            format!(
                "{{\"t\": {}, \"tag\": \"{}\", \"value\": {v}, \"by\": \"eve\"}}\n",
                w.0 - from,
                w.1
            )
        };
        self.put("writes.jsonl", &writes.iter().map(line).collect::<String>());
    }

    fn blame(&self, metric: &str, more: &[&str]) -> Output {
        let file = |n: &str| self.path(n);
        let (model, log, trace) = (file("model.yaml"), file("writes.jsonl"), file("run.csv"));
        Command::new(BIN)
            .args(["blame", "--model", &model, "--log", &log, "--trace", &trace])
            .args(["--metric", metric])
            .args(more)
            .output()
            .unwrap()
    }

    /// The metric with all writes, and `(without, effect)` of each write.
    fn verdict(&self, metric: &str) -> (f64, Vec<(f64, f64)>) {
        let o = self.blame(metric, &["--json"]);
        assert!(o.status.success(), "{}", err(&o));
        let j: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        let f = |v: &serde_json::Value| v.as_f64().unwrap();
        let rows = j["writes"].as_array().unwrap().iter();
        (
            f(&j["value"]),
            rows.map(|r| (f(&r["without"]), f(&r["effect"]))).collect(),
        )
    }

    /// The one line that says why it was refused.
    fn refused(&self, metric: &str, more: &[&str]) -> String {
        let o = self.blame(metric, more);
        assert_eq!(
            o.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&o.stdout)
        );
        assert!(o.stdout.is_empty(), "a refusal blames nothing");
        err(&o)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into()
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 0.002, "{got} is not {want}");
}

/// Valve closed at `t0`, a setpoint that nothing reads 3 s later, pump stopped at `t0 + 300`.
fn attack(t0: f64) -> [W<'static>; 3] {
    [
        (t0, "valve.open", CLOSE),
        (t0 + 3.0, "level.sp", Value::Analog(9.0)),
        (t0 + 300.0, "pump.run", STOP),
    ]
}

/// By hand: the valve is shut for the whole run, so the tank rises 0.01 m/s for the 300 s that the pump runs (+3.00 m) and holds.
/// Without the first write it stays at rest. Without the last one the pump runs on to second 680: 6.80 m, so the stop saved 3.80 m.
#[test]
fn each_write_gets_what_it_did_to_the_tank() {
    let d = Dir::new("tank", TANK);
    d.record(&attack(0.0), (0.0, 680.0), 1);
    d.log(&attack(0.0), 0.0);
    let (all, rows) = d.verdict("max(tank.level)");
    close(all, REST + 3.0);
    for ((without, effect), want) in rows.iter().zip([REST, REST + 3.0, REST + 6.8]) {
        close(*without, want);
        close(*effect, REST + 3.0 - want);
    }
    assert_eq!(rows[1].1, 0.0, "the dead setpoint does nothing at all");

    // the level never falls below its rest, and at the end it stands where it was when the pump stopped
    let (lowest, rows) = d.verdict("min(tank.level)");
    close(lowest, REST);
    // without the valve closed, the tank drains after the pump stops: sqrt(h) falls by cv / (2 area) = 0.003 each second
    close(rows[0].0, (5.0f64 / 3.0 - 0.003 * 380.0).powi(2));
    close(d.verdict("last(tank.level)").1[2].0, REST + 6.8);

    let o = d.blame("max(tank.level)", &[]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("max(tank.level) = 5.7778 with all 3 writes"),
        "{out}"
    );
    assert!(out.contains("+3.0000  valve.open=0 (eve)"), "{out}");
    assert!(
        out.contains("+0.0000  level.sp=9") && out.contains("-3.8000  pump.run=false"),
        "{out}"
    );
    assert!(
        out.contains("only together") && out.contains("can each look harmless"),
        "{out}"
    );
}

/// The provider ran for 20 s before the recording, and publishes every second tick: the cycle number gives the time of the model.
#[test]
fn a_recording_that_began_later_is_placed_by_its_cycle_number() {
    let d = Dir::new("late", TANK);
    let writes = attack(35.0);
    d.record(&writes, (20.0, 400.0), 2);
    d.log(&writes, 20.0);
    let (all, rows) = d.verdict("max(tank.level)");
    close(all, REST + 3.0);
    close(rows[0].1, 3.0);
    close(rows[2].0, REST + 3.65);
    // a write from before the recording has a time below 0, and counts as well
    let writes = attack(10.0);
    d.record(&writes, (20.0, 400.0), 2);
    d.log(&writes, 20.0);
    close(d.verdict("max(tank.level)").1[0].1, 3.0);
}

/// The first row of the recording came 0.09 s late, so its clock says 0.0987 s for a cycle of 0.1 s. `collect` puts a write half a
/// cycle before the row that shows it, by that clock. Forty cycles on, the two clocks are half a cycle apart.
#[test]
fn a_recording_whose_first_row_came_late_still_fits() {
    let d = Dir::new("jitter", TANK);
    d.record(
        &[(1.5, "valve.open", CLOSE), (4.5, "pump.run", STOP)],
        (0.0, 7.0),
        1,
    );
    let csv = std::fs::read_to_string(d.path("run.csv")).unwrap();
    let late = |(n, line): (usize, &str)| {
        let mut cells: Vec<String> = line.split(',').map(String::from).collect();
        if n > 1 {
            cells[1] = (cells[1].parse::<f64>().unwrap() - 0.09).to_string();
        }
        cells.join(",") + "\n"
    };
    d.put(
        "run.csv",
        &csv.lines().enumerate().map(late).collect::<String>(),
    );
    let at = |cycle: f64| (cycle - 0.5) * (7.0 - 0.09) / 70.0;
    d.log(
        &[
            (at(15.0), "valve.open", CLOSE),
            (at(45.0), "pump.run", STOP),
        ],
        0.0,
    );
    close(d.verdict("max(tank.level)").0, REST + 0.03);
}

#[test]
fn a_model_or_a_log_that_does_not_fit_the_recording_is_refused() {
    let d = Dir::new("refuse", TANK);
    let writes = attack(5.0);
    d.record(&writes, (0.0, 400.0), 1);
    d.log(&writes, 0.0);
    close(d.verdict("max(tank.level)").1[0].1, 3.0);

    d.put("model.yaml", &TANK.replace("cv: 0.3", "cv: 0.33"));
    let e = d.refused("max(tank.level)", &[]);
    assert!(
        e.contains("does not match the recording") && e.contains("`valve.flow` at"),
        "{e}"
    );
    let loose = d.blame("max(tank.level)", &["--tolerance", "0.5"]);
    assert!(loose.status.success(), "{}", err(&loose));

    d.put("model.yaml", TANK);
    d.log(&writes[..2], 0.0);
    let e = d.refused("max(tank.level)", &[]);
    assert!(e.contains("`pump.run`") || e.contains("`pump.flow`"), "{e}");

    // an RTU sends at the end of its scan cycle, so a time that is off by a second still fits; ten seconds do not
    let late = |by: f64| writes.map(|(t, tag, v)| (t + by, tag, v));
    d.log(&late(1.0), 0.0);
    close(d.verdict("max(tank.level)").1[0].1, 3.0);
    d.log(&late(10.0), 0.0);
    d.refused("max(tank.level)", &[]);
}

/// The provider publishes the last finite value of a tag that has none, and 0 before there was one. So does the replay.
#[test]
fn a_value_that_is_not_finite_is_held_as_the_provider_holds_it() {
    let odd = "\n  root: {type: analog, expr: \"sqrt(3.05 - 2 * clock)\"}\n  late: {type: analog, expr: \"sqrt(clock - 3.05)\"}\n";
    let model = TANK.replace("states:", "states:\n  clock: {ode: \"1\", init: 0}");
    let d = Dir::new("held", &(model.trim_end().to_string() + odd));
    d.record(&[], (2.0, 5.0), 1);
    d.log(&[], 0.0);
    close(d.verdict("last(root)").0, 0.05f64.sqrt()); // its value at 1.5 s, before the recording
    close(d.verdict("min(late)").0, 0.0);
    close(d.verdict("max(late)").0, 1.95f64.sqrt());
}

#[test]
fn bad_input_is_named() {
    let d = Dir::new("bad", TANK);
    d.record(&[], (0.0, 5.0), 1);
    let line = |s: &str| {
        d.put("writes.jsonl", &format!("\n{s}\n"));
        d.refused("max(tank.level)", &[])
    };
    let e = line(r#"{"t": 1, "tag": "valve.opn", "value": 0}"#);
    assert!(
        e.contains("line 2") && e.contains("did you mean `valve.open`"),
        "{e}"
    );
    assert!(line(r#"{"t": 1, "tag": "valve.open", "value": 7}"#).contains("above its max"));
    assert!(line(r#"{"tag": "valve.open", "value": 0}"#).contains("no `t`"));
    assert!(line("junk").contains("line 2"));

    d.put("writes.jsonl", "");
    assert!(d
        .refused("max(tank.temp)", &[])
        .contains("`tank.temp` must be a tag"));
    for bad in ["avg(tank.level)", "tank.level", "max(tank.level"] {
        let o = d.blame(bad, &[]);
        assert_eq!(o.status.code(), Some(2), "{bad}");
        assert!(err(&o).contains("expected max(tag)"), "{bad}");
    }
    assert_eq!(
        d.blame("max(tank.level)", &["--tolerance", "nan"])
            .status
            .code(),
        Some(2)
    );
    let o = Command::new(BIN).arg("blame").output().unwrap();
    assert!(
        !o.status.success() && err(&o).contains("--model"),
        "{}",
        err(&o)
    );
}

/// The log has text of whoever wrote to a control port.
#[test]
fn the_name_of_a_writer_cannot_forge_a_row() {
    let d = Dir::new("forge", TANK);
    d.record(&[], (0.0, 5.0), 1);
    let line = serde_json::json!({"t": 1, "tag": "level.sp", "value": 2, "by": "eve\u{1b}[2K\n 9.0", "via": "t\rx"});
    d.put("writes.jsonl", &format!("{line}\n"));
    let o = d.blame("max(tank.level)", &[]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("level.sp=2 (eve?[2K? 9.0, t?x)\n"), "{out}");
}

#[test]
fn an_rtu_with_logic_is_refused() {
    let d = Dir::new("logic", TANK);
    d.record(&[], (0.0, 5.0), 1);
    d.log(&[], 0.0);
    d.put("rtu.xml", &device(1, "", ""));
    let ok = d.blame("max(tank.level)", &["--fd-config", &d.path("rtu.xml")]);
    assert!(ok.status.success(), "{}", err(&ok));
    for logic in [
        "<logic>stop = level &gt; 3</logic>",
        "<ladder><file>p.xml</file></ladder>",
    ] {
        d.put("rtu.xml", &device(1, "", logic));
        let e = d.refused("max(tank.level)", &["--fd-config", &d.path("rtu.xml")]);
        assert!(e.contains("`rtu-1` has logic or a ladder program"), "{e}");
    }
}

// ---- a real run ------------------------------------------------------------------------------------------------

/// An RTU whose tags have other names than the provider's.
fn device(rep: u16, publish: &str, more: &str) -> String {
    format!(
        "<SCEPTRE><field-device><name>rtu-1</name><cycle-time>200</cycle-time><tags>\
         <external-tag><name>level</name><io>I0</io><type>analog</type></external-tag>\
         <external-tag><name>valve</name><io>O0</io><type>analog</type></external-tag>\
         <external-tag><name>stop</name><io>O1</io><type>binary</type></external-tag>\
         <internal-tag><name>note</name><value>0</value></internal-tag></tags>\
         <input><endpoint>{publish}</endpoint><analog><id>I0</id><name>tank.level</name></analog></input>\
         <output><endpoint>tcp://127.0.0.1:{rep}</endpoint><analog><id>O0</id><name>valve.open</name></analog>\
         <binary><id>O1</id><name>pump.run</name></binary></output>{more}</field-device></SCEPTRE>"
    )
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = (self.0.kill(), self.0.wait());
    }
}

fn start(args: &[&str]) -> Kill {
    let mut c = Command::new(BIN);
    c.args(args).stdout(Stdio::null()).stderr(Stdio::null());
    Kill(c.spawn().unwrap())
}

fn say(req: &mut dyn Requester, line: &str) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match req.call(line.as_bytes()) {
            Ok(r) if r.starts_with(b"ACK=") => return String::from_utf8_lossy(&r).into(),
            r if Instant::now() > end => panic!("{line}: {r:?}"),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

#[test]
fn the_writes_of_a_real_run_are_collected_from_the_device_and_judged() {
    let d = Dir::new("live", TANK);
    let publish = format!("udp://{}:{}", group("239.0.0.9"), free_port());
    let (rep, ctl) = (free_port(), free_port());
    let (server, control) = (
        format!("tcp://127.0.0.1:{rep}"),
        format!("tcp://127.0.0.1:{ctl}"),
    );
    d.put("rtu.xml", &device(rep, &publish, ""));
    let (model, xml, csv) = (d.path("model.yaml"), d.path("rtu.xml"), d.path("run.csv"));
    let provider = || {
        let run = start(&["run", &model, "--server", &server, "--publish", &publish]);
        say(&mut *requester(&server, 1000).unwrap(), "QUERY=");
        run
    };
    let first = provider();
    let _rtu = start(&["field-device", "--file", &xml, "--control", &control]);
    let mut dev = requester(&control, 1000).unwrap();
    say(&mut *dev, "STATUS");
    // a drill before this one: the device stays up, and does not send its write to the next provider
    say(&mut *dev, "BY=eve;WRITE=valve:0.5");
    let end = Instant::now() + Duration::from_secs(10);
    while !say(&mut *dev, "LOG=0").contains("\"acked\"") {
        assert!(Instant::now() < end, "no ack");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(first);
    std::thread::sleep(Duration::from_secs(1));
    let _run = provider();
    let rec = Command::new(BIN)
        .args([
            "probe",
            "--server",
            &server,
            "record",
            "--out",
            &csv,
            "--listen",
            &publish,
            "--duration",
            "7",
        ])
        .spawn()
        .unwrap();
    let mut rec = Kill(rec);
    std::thread::sleep(Duration::from_millis(1500));
    say(&mut *dev, "BY=eve;WRITE=valve:0");
    say(&mut *dev, "WRITE=note:1"); // never leaves the device
    std::thread::sleep(Duration::from_millis(2500));
    say(&mut *dev, "BY=ann;WRITE=stop:false");
    assert!(rec.0.wait().unwrap().success());

    let o = Command::new(BIN)
        .args([
            "blame", "collect", "--fd", &control, "--map", &xml, "--trace", &csv,
        ])
        .output()
        .unwrap();
    let said = err(&o);
    assert!(o.status.success(), "{said}");
    assert!(
        said.contains("rtu-1: 2 writes, left out: 1 from before the provider of the recording started; 1 stayed in the device"),
        "{said}"
    );
    assert!(
        said.contains("from 2 writes that show in the recording"),
        "{said}"
    );
    let log = String::from_utf8_lossy(&o.stdout);
    assert!(
        log.lines().count() == 2 && log.contains("\"valve.open\"") && log.contains("\"pump.run\""),
        "{log}"
    );
    d.put("writes.jsonl", &log);

    // the level rises 0.01 m/s between the two writes, and would have risen to the end of the recording without the second
    let t: Vec<f64> = (log.lines())
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["t"]
                .as_f64()
                .unwrap()
        })
        .collect();
    let (_, rows) = d.verdict("max(tank.level)");
    close(rows[0].1, 0.01 * (t[1] - t[0]));
    assert!(rows[1].1 < -0.01, "{rows:?}");
}
