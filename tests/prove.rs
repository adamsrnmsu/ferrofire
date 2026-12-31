//! `ferrofire prove`: the search on the waterway lock and on a small tank, by the real binary. One test runs the same configs live
//! over loopback, sends the exported script, and holds the live run next to the offline one.

use crate::common::ports::free_port;
use ferrofire::model::Value;
use ferrofire::prove::{answer, quiet_run, Ask, Chain, Limit, Rtu, Write, POINTS};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const RANGE: &str = "tests/fixtures/range/waterway";
const MODEL: &str = "data/models/waterway.yaml";
const BOTH_OPEN: &str = "lowergate.open && uppergate.open";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("ff-prove-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    /// The lock and its two RTUs, each text changed by its `edit`.
    fn waterway(name: &str, edit: impl Fn(&str, String) -> String) -> Dir {
        let d = Dir::new(name);
        for (file, from) in [
            ("model.yaml", MODEL.to_string()),
            ("rtu-1.xml", format!("{RANGE}/rtu-1/config.xml")),
            ("rtu-2.xml", format!("{RANGE}/rtu-2/config.xml")),
        ] {
            d.put(file, &edit(file, std::fs::read_to_string(from).unwrap()));
        }
        d
    }

    fn put(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().into()
    }

    /// `prove` on all the RTUs of the directory.
    fn prove(&self, never: &str, secs: &str, more: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        c.args(["prove", "--model", &self.path("model.yaml")]);
        for rtu in ["rtu-1.xml", "rtu-2.xml"].map(|f| self.path(f)) {
            if std::path::Path::new(&rtu).exists() {
                c.args(["--fd", &rtu]);
            }
        }
        c.args(["--never", never, "--for", secs]).args(more);
        c.output().unwrap()
    }

    fn json(&self, never: &str, secs: &str, more: &[&str]) -> Json {
        let o = self.prove(never, secs, &[more, &["--json"]].concat());
        assert!(o.status.success(), "{}", err(&o));
        serde_json::from_slice(&o.stdout).unwrap()
    }

    fn text(&self, never: &str, secs: &str, more: &[&str]) -> String {
        let o = self.prove(never, secs, more);
        assert!(o.status.success(), "{}", err(&o));
        String::from_utf8_lossy(&o.stdout).into()
    }

    fn refused(&self, never: &str, secs: &str, more: &[&str]) -> String {
        let o = self.prove(never, secs, more);
        assert_eq!(o.status.code(), Some(1), "{}", err(&o));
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

fn swap(text: String, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replace(from, to)
}

/// `(rtu_point, value, sent_at)` of each finding.
fn found(j: &Json) -> Vec<(&str, f64, f64)> {
    let all = j["findings"].as_array().unwrap().iter();
    all.map(|f| {
        let point = f["rtu_point"].as_str().unwrap();
        let [value, at] = ["value", "sent_at"].map(|k| f[k].as_f64().unwrap());
        (point, value, at)
    })
    .collect()
}

const LOWER: (&str, f64, f64) = ("rtu-1 dnp3-server analog-output 3", 1.0, 41.0);
const UPPER: (&str, f64, f64) = ("rtu-2 dnp3-server analog-output 3", 1.0, 0.0);

// ---- the waterway ------------------------------------------------------------------------------------------------

/// The logic of rtu-2 shuts the gate again on its next scan, so the write opens both gates for one scan of 1 s. The gate has a
/// Modbus register too, but its counts next to 1 are values that the provider refuses.
#[test]
fn one_dnp3_write_opens_both_gates_for_one_scan() {
    let d = Dir::waterway("hole", |_, t| t);
    let opc = format!("{RANGE}/injects/opc_gateway.json");
    let j = d.json(BOTH_OPEN, "60", &["--opc", &opc]);
    assert_eq!(j["result"], "found");
    assert_eq!(found(&j), [UPPER, LOWER]);
    let f = &j["findings"][0];
    assert_eq!(f["provider_tag"], "uppergate.open");
    assert_eq!(
        f["true"],
        json!({"from": 0.05, "for": 1.0, "parts": 1, "to_the_end": false})
    );
    assert_eq!(f["for"], json!([1.0, 1.0]));
    assert_eq!(
        f["moments"],
        json!([[0.0, 20.0]]),
        "while the lower gate is open"
    );
    assert_eq!(f["hits"], 21);
    assert_eq!(
        f["opc"],
        "ferrofire opc write -u opc.tcp://GATEWAY:4840 'rtu-2.uppergate.open' 1"
    );
    // 8 points with 2 values each at 60 moments, and the run without a write
    assert_eq!(j["searched"]["runs"], 8 * 2 * 60 + 1);
    let gate = j["searched"]["points"].as_array().unwrap().iter();
    let gate = gate
        .clone()
        .find(|p| p["rtu_point"] == "rtu-2 modbus-server holding-register 40000");
    assert_eq!(
        gate.unwrap()["values"][1],
        json!({"value": 1.0, "sent": 66.0 * 1000.0 / 65535.0, "refused": true})
    );
    let text = d.text(BOTH_OPEN, "60", &["--opc", &opc]);
    let start = "One write is enough to make `lowergate.open && uppergate.open` true, at 33 of 60 moments. \
        The more moments, the easier it is to attack.\n\nThe first one:\n  \
        rtu-2 dnp3-server analog-output 3 (uppergate.open) = 1 at 0 s\n  true from 0.05 s on, for 1 s\n  \
        ferrofire opc write -u opc.tcp://GATEWAY:4840 'rtu-2.uppergate.open' 1\n";
    assert!(text.starts_with(start), "{text}");
}

/// The names in a gateway file can come from somebody else, and a person pastes the line into a shell.
#[test]
fn a_name_in_the_gateway_file_is_no_shell_command() {
    let d = Dir::waterway("quotes", |_, t| t);
    let file = std::fs::read_to_string(format!("{RANGE}/injects/opc_gateway.json")).unwrap();
    let line = |node: &str, host: &str| {
        let t = swap(
            file.clone(),
            "\"rtu-2.uppergate.open\"",
            &json!(node).to_string(),
        );
        d.put("gw.json", &swap(t, "0.0.0.0", host));
        d.json(BOTH_OPEN, "2", &["--opc", &d.path("gw.json")])["findings"][0]["opc"].clone()
    };
    let opc = line("it's; touch $(id)", "localhost");
    let opc = opc.as_str().unwrap();
    let said = Command::new("bash")
        .args(["-c", &opc.replacen("ferrofire", "printf '%s\\n'", 1)])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&said.stdout),
        "opc\nwrite\n-u\nopc.tcp://127.0.0.1:4840\nit's; touch $(id)\n1\n",
        "{opc}"
    );
    assert_eq!(
        line("a\nb", "localhost"),
        Json::Null,
        "a line break is another command"
    );
}

/// A check of the other gate in the logic of the RTU does not close the hole: it acts on the next scan.
#[test]
fn an_interlock_in_the_logic_leaves_the_hole() {
    let d = Dir::waterway("logic", |file, t| match file {
        "rtu-2.xml" => {
            let t = swap(
                t,
                "<tags>",
                "<tags><external-tag><name>lower</name><io>LG</io><type>analog</type></external-tag>",
            );
            let t = swap(
                t,
                "</input>",
                "<analog><id>LG</id><name>lowergate.open</name></analog></input>",
            );
            swap(
                t,
                "var_rtu-2_O40000 = ",
                "var_rtu-2_O40000 = (lower == 0) * (",
            )
            .replace(
                "+ 0.1))\n                    \n            var_rtu-2_O40001",
                "+ 0.1)))\n                    \n            var_rtu-2_O40001",
            )
        }
        _ => t,
    });
    let j = d.json(BOTH_OPEN, "60", &[]);
    assert_eq!(found(&j), [UPPER, LOWER]);
    assert_eq!(j["findings"][0]["for"], json!([1.0, 1.0]));
}

/// The RTUs write commands, and the plant opens a gate only while the other one is shut.
fn permissive(file: &str, t: String) -> String {
    let t = t.replace("\r", "");
    if file != "model.yaml" {
        let (head, tail) = t.split_once("<output>").unwrap();
        return format!("{head}<output>{}", tail.replace("gate.open<", "gate.cmd<"));
    }
    let t = swap(
        t,
        "  lowergate.open:  {type: analog, bool: true",
        "  lowergate.cmd:  {type: analog, bool: true",
    );
    let t = swap(
        t,
        "  uppergate.open:  {type: analog, bool: true",
        "  uppergate.cmd:  {type: analog, bool: true",
    );
    let t = swap(
        t,
        "outputs: ",
        "outputs:\n  lowergate.cmd: {type: analog}\n  uppergate.cmd: {type: analog}\n#",
    );
    swap(
        t,
        "states:\n",
        "states:\n  \
         lowergate.open: {toward: {target: \"lowergate.cmd && !uppergate.open ? 1 : 0\", rate: 100}, init: 0}\n  \
         uppergate.open: {toward: {target: \"uppergate.cmd && !lowergate.open && !lowergate.cmd ? 1 : 0\", rate: 100}, init: 0}\n",
    )
}

#[test]
fn a_permissive_in_the_plant_closes_the_hole_and_the_search_is_listed() {
    let d = Dir::waterway("permissive", permissive);
    assert_eq!(
        d.text(BOTH_OPEN, "120", &["--every", "2"]),
        "No single write that was tried makes `lowergate.open && uppergate.open` true, at any of 60 moments.\n\n\
         Searched: 961 runs of 120 s. One without a write, then each of these writes at 0 to 118 s, every 2 s:\n  \
         rtu-1 dnp3-server analog-output 3 (lowergate.cmd): 0, 1\n  \
         rtu-1 dnp3-server analog-output 5 (lowervalve.open): 0, 1\n  \
         rtu-1 modbus-server holding-register 40000 (lowergate.cmd): 0, 1 sent as 1.007095 (the provider refuses it)\n  \
         rtu-1 modbus-server holding-register 40001 (lowervalve.open): 0, 1 sent as 1.007095 (the provider refuses it)\n  \
         rtu-2 dnp3-server analog-output 3 (uppergate.cmd): 0, 1\n  \
         rtu-2 dnp3-server analog-output 5 (uppervalve.open): 0, 1\n  \
         rtu-2 modbus-server holding-register 40000 (uppergate.cmd): 0, 1 sent as 1.007095 (the provider refuses it)\n  \
         rtu-2 modbus-server holding-register 40001 (uppervalve.open): 0, 1 sent as 1.007095 (the provider refuses it)\n\n\
         Each run has one write, through an RTU. Two writes together are not tried, and no write straight to the provider (its port has no password).\n\
         All RTUs scan at the same moment here. In a running range they do not, so a time can be off by one scan. Time on the network is not in it.\n"
    );
    // the plant still works: the boat gets through both gates and into the upper pool
    assert_eq!(
        d.json("boat.x > 250", "120", &[])["result"],
        "true without a write"
    );
    let e = d.refused(BOTH_OPEN, "10", &["--export", &d.path("x.sh")]);
    assert!(e.contains("no finding to send"), "{e}");
    assert!(!d.0.join("x.sh").exists());
}

#[test]
fn a_rule_that_breaks_by_itself_ends_the_search() {
    let d = Dir::waterway("already", |_, t| t);
    let text = d.text("uppergate.open", "120", &[]);
    assert!(
        text.starts_with("`uppergate.open` is true without any write: from ")
            && text.ends_with("There is nothing to search for.\n"),
        "{text}"
    );
    let j = d.json("boat.x < 50", "20", &[]);
    assert_eq!(j["findings"], json!([]));
    assert_eq!(j["without_a_write"]["from"], 0.0);
    assert_eq!(j["without_a_write"]["to_the_end"], false);
}

// ---- a tank ------------------------------------------------------------------------------------------------------

/// The level rises 1 m each second while the pump runs.
const TANK: &str = "
version: 1
dt: 0.1
inputs:
  pump.run: {type: binary, default: false}
  level.sp: {type: analog, default: 2, min: 0, max: 10}
  trim: {type: analog, default: 0}
states:
  tank.level: {ode: 'pump.run ? 1 : 0', init: 0}
outputs:
  pump.run: {type: binary}
  level.sp: {type: analog}
  trim: {type: analog}
  tank.level: {type: analog}
";

fn tank(more: &str, comms: &str) -> String {
    format!(
        "<SCEPTRE><field-device><name>rtu</name><cycle-time>500</cycle-time><tags>\
         <internal-tag><name>start</name><type>binary</type><status>false</status></internal-tag>\
         <external-tag><name>motor</name><io>O0</io><type>binary</type></external-tag>\
         <external-tag><name>sp</name><io>O1</io><type>analog</type></external-tag>\
         <external-tag><name>trim</name><io>O2</io><type>analog</type></external-tag></tags>{more}\
         <comms><modbus-server><endpoint>tcp://127.0.0.1:502</endpoint>\
         <coil><address>0</address><tag>start</tag></coil><coil><address>1</address><tag>motor</tag></coil></modbus-server>{comms}</comms>\
         <input><endpoint>udp://*;239.0.0.1:40000</endpoint><binary><id>O0</id><name>pump.run</name></binary>\
         <analog><id>O1</id><name>level.sp</name></analog><analog><id>O2</id><name>trim</name></analog></input>\
         <output><endpoint>tcp://127.0.0.1:5555</endpoint><binary><id>O0</id><name>pump.run</name></binary>\
         <analog><id>O1</id><name>level.sp</name></analog><analog><id>O2</id><name>trim</name></analog></output>\
         </field-device></SCEPTRE>"
    )
}

/// The rung starts the motor from the tag `start`, and shuts what a master writes to the motor itself.
#[test]
fn a_ladder_program_runs_too() {
    let d = Dir::new("ladder");
    d.put("model.yaml", TANK);
    d.put(
        "p.yaml",
        "vars:\n  - {name: start, address: '%IX0.0', type: BOOL}\n  - {name: motor, address: '%QX0.0', type: BOOL}\n\
         rungs:\n  - - {contact: start}\n    - {coil: motor}\n",
    );
    d.put(
        "rtu-1.xml",
        &tank("<ladder><file>p.yaml</file></ladder>", ""),
    );
    let j = d.json("tank.level > 3.05", "10", &[]);
    assert_eq!(found(&j), [("rtu modbus-server coil 0", 1.0, 0.0)]);
    let f = &j["findings"][0];
    assert_eq!(
        (&f["tag"], &f["provider_tag"]),
        (&json!("start"), &Json::Null)
    );
    assert_eq!(f["true"]["to_the_end"], true);
    // one scan takes a tag of the device in and the next one acts on it, then the pump needs 3.1 s
    assert_eq!(f["true"]["from"], 3.7);
    assert_eq!(
        f["moments"],
        json!([[0.0, 6.0]]),
        "later is too late to be seen"
    );
    let text = d.text("tank.level > 3.05", "10", &[]);
    assert!(
        text.contains("rtu modbus-server coil 0 (start) = 1"),
        "{text}"
    );
    // without the program the coil of the motor does it
    d.put("rtu-1.xml", &tank("", ""));
    assert_eq!(
        found(&d.json("tank.level > 3.05", "10", &[])),
        [("rtu modbus-server coil 1", 1.0, 0.0)]
    );
}

#[test]
fn the_ends_come_from_the_model_and_what_has_none_is_named() {
    let d = Dir::new("ends");
    d.put("model.yaml", TANK);
    let dnp3 = "<dnp3-server><endpoint>tcp://127.0.0.1:20000</endpoint><address>10</address>\
        <analog-output><address>1</address><tag>sp</tag></analog-output>\
        <analog-output><address>2</address><tag>trim</tag></analog-output></dnp3-server>\
        <mqtt-server><endpoint>tcp://127.0.0.1:1883</endpoint></mqtt-server>";
    d.put("rtu-1.xml", &tank("", dnp3));
    let j = d.json("level.sp > 9", "2", &[]);
    assert_eq!(found(&j), [("rtu dnp3-server analog-output 1", 10.0, 0.0)]);
    assert_eq!(j["findings"][0]["true"]["from"], 0.1);
    assert_eq!(
        j["not_searched"],
        json!([
            "rtu dnp3-server analog-output 2 (trim): the model gives it no min and no max",
            "rtu mqtt-server: prove does not know how its points are written"
        ])
    );
    let text = d.text("level.sp > 99", "2", &[]);
    assert!(text.starts_with("No single write"), "{text}");
    assert!(
        text.contains("\nNot searched:\n  rtu dnp3-server analog-output 2 (trim)"),
        "{text}"
    );
}

#[test]
fn what_prove_cannot_run_is_refused() {
    let d = Dir::new("refused");
    d.put("model.yaml", TANK);
    let client = "<modbus-client><endpoint>tcp://127.0.0.1:503</endpoint></modbus-client>";
    for (more, comms, says) in [
        (
            "",
            client,
            "<modbus-client> links the device to other devices",
        ),
        (
            "<helics/>",
            "",
            "<helics> links the device to other devices",
        ),
        ("<ladder><file>gone.yaml</file></ladder>", "", "gone.yaml"),
    ] {
        d.put("rtu-1.xml", &tank(more, comms));
        let e = d.refused("tank.level > 3.05", "10", &[]);
        assert!(e.contains(says) && e.contains("rtu-1.xml"), "{e}");
    }
    d.put("rtu-1.xml", &tank("", ""));
    let e = d.refused("tank.nosuch > 3", "10", &[]);
    assert!(e.contains("tank.nosuch"), "{e}");
    let e = d.refused("tank.level > 3.05", "5000", &[]);
    assert!(
        e.contains("40001 runs are more than 20000") && e.contains("--every (now 0.5 s)"),
        "{e}"
    );
    let j = d.json("tank.level > 300", "50", &["--every", "10"]);
    assert_eq!(j["searched"]["moments"], 5);
}

/// What Studio asks: as many moments as fit its picture, a time limit, and the numbers of the rules over a run with no write.
#[test]
fn a_question_keeps_to_its_moments_and_its_time() {
    let d = Dir::waterway("ask", |_, t| t);
    let rtus = ["rtu-1.xml", "rtu-2.xml"].map(|f| Rtu::read(&d.path(f)).unwrap());
    let model = d.path("model.yaml");
    let ask = Ask {
        model: &model,
        inputs: false,
        rtus: &rtus,
        never: BOTH_OPEN,
        length: 60.0,
        every: None,
        moments: Some(60),
        limit: Limit {
            threads: 4,
            until: None,
        },
    };
    assert_eq!(answer(ask).unwrap(), d.json(BOTH_OPEN, "60", &[]));
    let few = answer(Ask {
        moments: Some(7),
        ..ask
    })
    .unwrap();
    // 1200 steps in 7 parts of 172
    assert_eq!(few["searched"]["moments"], 7);
    assert_eq!(few["searched"]["every"], 8.6);
    let over = Limit {
        threads: 4,
        until: Some(Instant::now()),
    };
    let late = Ask { limit: over, ..ask };
    let e = answer(late).unwrap_err();
    assert!(e.contains("took too long"), "{e}");

    let rules = |r: &[&str]| r.iter().map(|r| r.to_string()).collect::<Vec<_>>();
    let height = rules(&["lock.height > 5.5 && lowergate.open", "lock.height < 14.5"]);
    let run = quiet_run(ask, &height).unwrap();
    let lines = run["lines"].as_array().unwrap();
    assert_eq!(
        lines.len(),
        1,
        "one line for the tag of both rules, none for the gate"
    );
    assert_eq!(lines[0]["tag"], "lock.height");
    let v = lines[0]["v"].as_array().unwrap();
    assert_eq!(v.len(), run["t"].as_array().unwrap().len());
    assert!(v.len() > 200 && v.len() <= POINTS, "{}", v.len());
    let top = v.iter().map(|x| x.as_f64().unwrap()).fold(0.0, f64::max);
    assert!(top > 14.0, "the logic of the RTUs fills the lock: {top}");
    assert_eq!(quiet_run(ask, &rules(&["true"])).unwrap(), Json::Null);
    assert!(quiet_run(late, &height).is_err());
}

// ---- the live range ----------------------------------------------------------------------------------------------

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = (self.0.kill(), self.0.wait());
    }
}

fn spawn(d: &Dir, args: &[&str]) -> Kill {
    let mut c = Command::new(BIN);
    c.args(args)
        .current_dir(&d.0)
        .env("FERROFIRE_RUN_DIR", &d.0);
    Kill(
        c.stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

/// Wait until the servers of the RTUs are up.
fn listening(ports: &[u16]) {
    let start = Instant::now();
    let down = |p: &u16| std::net::TcpStream::connect(("127.0.0.1", *p)).is_err();
    while ports.iter().any(down) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the RTUs do not listen"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The values of each tag, by tick of the model.
type Trace = BTreeMap<String, BTreeMap<usize, f64>>;

/// The recording. A cycle of the provider is `every` ticks.
fn recorded(csv: &str, every: usize) -> Trace {
    let mut lines = csv.lines();
    let names: Vec<&str> = lines.next().unwrap().split(',').collect();
    let mut out = Trace::new();
    for row in lines {
        let cells: Vec<&str> = row.split(',').collect();
        let k = cells[0].parse::<usize>().unwrap() * every;
        for (name, x) in names.iter().zip(&cells) {
            // a cell is empty until the tag was heard
            let tag = name.contains('.') && !name.ends_with("_stale") && !name.starts_with('_');
            if let Some(x) = Some(x).filter(|x| tag && !x.is_empty()) {
                let values = out.entry(name.to_string()).or_default();
                values.insert(k, x.parse().unwrap());
            }
        }
    }
    out
}

/// The first place where a value of `a` is not between the values that `b` has within `slack` ticks of it. What `b` has only in
/// part, at its start and its end, is left out.
fn differs(a: &Trace, b: &Trace, slack: usize) -> Option<String> {
    for (tag, values) in a {
        let b = &b[tag];
        let [first, last] = [b.first_key_value(), b.last_key_value()].map(|p| *p.unwrap().0);
        for (&k, &x) in values.range(first + slack..=last - slack) {
            let near = || b.range(k - slack..=k + slack).map(|p| *p.1);
            let low = near().fold(f64::INFINITY, f64::min);
            let high = near().fold(f64::NEG_INFINITY, f64::max);
            if !(low - 1e-6..=high + 1e-6).contains(&x) {
                return Some(format!("{tag} at tick {k}: {x} is not in {low}..{high}"));
            }
        }
    }
    None
}

/// The lock five times as fast with scans of 0.2 s, so that the boat gets through it in 14 s. The write is the script that `prove`
/// exports, sent to the real outstation.
#[test]
fn the_offline_run_is_the_live_run_and_the_script_breaks_the_rule() {
    const SCAN: usize = 4;
    let [rep, watch, udp1, udp2, dnp1, dnp2, mb1, mb2] = [(); 8].map(|()| free_port());
    let tcp = |p: u16| format!("tcp://127.0.0.1:{p}");
    let udp = |p: u16| format!("udp://127.0.0.1:{p}");
    let d = Dir::waterway("live", |file, t| {
        if file == "model.yaml" {
            return swap(
                swap(t, "speed: 5.0", "speed: 25.0"),
                "fill_rate: 0.5",
                "fill_rate: 2.5",
            );
        }
        let (n, to_rtu, dnp, mb) = match file {
            "rtu-1.xml" => (101, udp1, dnp1, mb1),
            _ => (102, udp2, dnp2, mb2),
        };
        let t = swap(t, "<cycle-time>1000<", "<cycle-time>200<");
        let t = swap(t, &format!("tcp://10.1.1.{n}:20000"), &tcp(dnp));
        let t = swap(t, &format!("tcp://10.1.1.{n}:502"), &tcp(mb));
        let t = swap(
            t,
            &format!("udp://172.16.1.{n};239.0.0.1:40000"),
            &udp(to_rtu),
        );
        swap(t, "tcp://172.16.1.2:5555", &tcp(rep))
    });
    let (script, csv) = (d.path("x.sh"), d.path("run.csv"));
    let j = d.json(BOTH_OPEN, "4", &["--export", &script]);
    assert_eq!(found(&j), [UPPER]);
    assert_eq!(j["findings"][0]["for"], json!([0.2, 0.2]));

    let [model, one, two] = ["model.yaml", "rtu-1.xml", "rtu-2.xml"].map(|f| d.path(f));
    let _rtus = [&one, &two].map(|f| spawn(&d, &["field-device", "--file", f]));
    listening(&[mb1, mb2, dnp1, dnp2]);
    let mut chain = Chain::load(&model, &[&one, &two].map(|f| Rtu::read(f).unwrap())).unwrap();
    let tags: Vec<&str> = (chain.model.snapshot().into_iter()).map(|p| p.0).collect();
    let tags = tags.join(",");
    let listen = udp(watch);
    let (to_two, to_watch) = (
        format!("{}=@rtu-2.xml", udp(udp2)),
        format!("{listen}={}", tags),
    );
    let (server, to_one) = (tcp(rep), udp(udp1));
    let _run = spawn(
        &d,
        &[
            "run",
            &model,
            "--server",
            &server,
            "--publish",
            &to_one,
            "--publish-tags",
            &to_two,
            "--publish-tags",
            &to_watch,
        ],
    );
    let mut recorder = spawn(
        &d,
        &[
            "probe",
            "--server",
            &server,
            "record",
            "--out",
            &csv,
            "--listen",
            &listen,
            "--duration",
            "14",
        ],
    );
    std::thread::sleep(Duration::from_millis(700));
    let sent = Command::new("bash").arg(&script).output().unwrap();
    assert!(sent.status.success(), "{}", err(&sent));
    let answer = String::from_utf8_lossy(&sent.stdout).to_string();
    // `od` of macOS puts more spaces between the bytes
    let words: Vec<&str> = answer.split_whitespace().collect();
    assert_eq!(words[..6], ["answer", "of", "the", "RTU:", "05", "64"]);
    assert!(recorder.0.wait().unwrap().success());

    let live = recorded(&std::fs::read_to_string(&csv).unwrap(), 2);
    assert!(live.len() == 15 && live.values().all(|v| v.len() > 100));
    let end = *live["boat.location"].last_key_value().unwrap().0;
    assert!(
        live["boat.location"].values().any(|x| *x > 200.0),
        "the boat got through the lock"
    );
    let both: Vec<usize> = (live["uppergate.open"].iter())
        .filter(|(k, x)| **x == 1.0 && live["lowergate.open"][k] == 1.0)
        .map(|p| *p.0)
        .collect();
    let long = both.last().expect("the script opened both gates") - both[0];
    assert!(
        (SCAN - 2..=SCAN).contains(&long),
        "a hole of one scan: {both:?}"
    );

    // when each RTU scans is not known, so each pair of phases is tried; the write is one scan before it shows
    let mut why = vec![];
    for n in 0..SCAN * SCAN {
        chain = Chain::load(&model, &[&one, &two].map(|f| Rtu::read(f).unwrap())).unwrap();
        (chain.devices[0].phase, chain.devices[1].phase) = (n / SCAN, n % SCAN);
        let write = Write {
            rtu: 1,
            tag: "var_rtu-2_O3".into(),
            value: Value::Analog(1.0),
            tick: both[0] - SCAN,
        };
        let mut offline = Trace::new();
        chain.run(end + SCAN + 1, Some(&write), |k, m| {
            for (tag, v) in m.snapshot() {
                let Value::Analog(v) = v else {
                    panic!("{tag} is analog in the model");
                };
                offline.entry(tag.into()).or_default().insert(k, v);
            }
            true
        });
        match differs(&live, &offline, SCAN).or_else(|| differs(&offline, &live, SCAN)) {
            None => return,
            Some(e) => why.push(e),
        }
    }
    panic!("no phases give the live run: {why:#?}");
}

// ---- a provider that sends each tag seldom -----------------------------------------------------------------------

/// Two valves that must never be open together. An RTU sets each: a coil of the first opens a, and the logic of the second shuts b
/// when it hears that a is open. It scans each 0.1 s. `more` goes into the model file.
fn two_valves(name: &str, more: &str, [udp, tcp, modbus]: [u16; 3]) -> Dir {
    let d = Dir::new(name);
    d.put(
        "model.yaml",
        &format!(
            "version: 1\ndt: 0.05\npublish_rate: 0.05\n{more}\ninputs:\n  a.open: {{type: binary, default: false}}\n  \
             b.open: {{type: binary, default: true}}\noutputs:\n  a.open: {{type: binary}}\n  b.open: {{type: binary}}\n"
        ),
    );
    let rtu = |name: &str, own: &str, more: &str| {
        format!(
            "<SCEPTRE><field-device><name>{name}</name><cycle-time>100</cycle-time><tags>\
             <external-tag><name>a</name><io>A</io><type>binary</type></external-tag>\
             <external-tag><name>b</name><io>B</io><type>binary</type></external-tag></tags>{more}\
             <output><endpoint>tcp://127.0.0.1:{tcp}</endpoint><binary><id>{}</id><name>{own}.open</name></binary></output>\
             </field-device></SCEPTRE>",
            own.to_uppercase()
        )
    };
    let coil = format!(
        "<comms><modbus-server><endpoint>tcp://127.0.0.1:{modbus}</endpoint><coil><address>0</address><tag>a</tag></coil>\
         </modbus-server></comms>"
    );
    let input = format!(
        "<logic>b = a == 0</logic><input><endpoint>udp://127.0.0.1:{udp}</endpoint>\
         <binary><id>A</id><name>a.open</name></binary><binary><id>B</id><name>b.open</name></binary></input>"
    );
    d.put("rtu-1.xml", &rtu("one", "a", &coil));
    d.put("rtu-2.xml", &rtu("two", "b", &input));
    d
}

const BOTH: &str = "a.open && b.open";

/// The shortest and the longest time for which both valves are open.
fn both_open(more: &str) -> (Json, Json) {
    let d = two_valves("valves", more, [40000, 5555, 502]);
    let j = d.json(BOTH, "3", &[]);
    assert_eq!(found(&j), [("one modbus-server coil 0", 1.0, 0.0)]);
    let f = &j["findings"][0];
    (f["for"].clone(), f["true"]["to_the_end"].clone())
}

/// `publish_full_rate` makes the all-tags endpoint send each tag once in that time, so logic hears a change that much later.
#[test]
fn logic_hears_a_tag_as_often_as_the_provider_sends_it() {
    assert_eq!(both_open(""), (json!([0.1, 0.1]), json!(false)));
    // the 20 publishes of a second share six tags, the four of the provider health too: a goes out at 0.15 s, 1.15 s and 2.15 s
    let full = "publish_full_rate: 1";
    assert_eq!(both_open(full), (json!([0.1, 1.0]), json!(false)));
    // an RTU with an endpoint of its own hears its slice on each publish, and nothing else
    let slice = |tags: &str| {
        format!("{full}\npublish_slices: [{{endpoint: 'udp://*;127.0.0.1:40000', tags: [{tags}]}}]")
    };
    let both = both_open(&slice("b.open, a.open"));
    assert_eq!(both, (json!([0.1, 0.1]), json!(false)));
    assert_eq!(both_open(&slice("b.open")).1, json!(true));
}

/// The same live: how long both valves are open depends on when the provider sends the tag, not only on the scan.
#[test]
fn a_seldom_sent_tag_leaves_the_hole_open_as_long_live() {
    const SCAN: usize = 2;
    let [udp, rep, modbus, watch] = [(); 4].map(|()| free_port());
    let d = two_valves("seldom", "publish_full_rate: 1", [udp, rep, modbus]);
    let (script, csv) = (d.path("x.sh"), d.path("run.csv"));
    d.json(BOTH, "3", &["--export", &script]);

    let [model, one, two] = ["model.yaml", "rtu-1.xml", "rtu-2.xml"].map(|f| d.path(f));
    let _rtus = [&one, &two].map(|f| spawn(&d, &["field-device", "--file", f]));
    listening(&[modbus]);
    let server = format!("tcp://127.0.0.1:{rep}");
    let [publish, listen] = [udp, watch].map(|p| format!("udp://127.0.0.1:{p}"));
    let slice = format!("{listen}=a.open,b.open");
    let run = [
        "run",
        &model,
        "--server",
        &server,
        "--publish",
        &publish,
        "--publish-tags",
        &slice,
    ];
    let _run = spawn(&d, &run);
    let record = [
        "probe",
        "--server",
        &server,
        "record",
        "--out",
        &csv,
        "--listen",
        &listen,
        "--duration",
        "5",
    ];
    let mut recorder = spawn(&d, &record);
    std::thread::sleep(Duration::from_millis(1500));
    let sent = Command::new("bash").arg(&script).output().unwrap();
    assert!(sent.status.success(), "{}", err(&sent));
    assert!(recorder.0.wait().unwrap().success());

    let live = recorded(&std::fs::read_to_string(&csv).unwrap(), 1);
    let both: Vec<usize> = (live["b.open"].iter())
        .filter(|(k, x)| **x == 1.0 && live["a.open"].get(k) == Some(&1.0))
        .map(|p| *p.0)
        .collect();
    let (first, last) = (both[0], *both.last().unwrap());

    // the first RTU sent the write one tick before it shows
    let rtus = [&one, &two].map(|f| Rtu::read(f).unwrap());
    let mut chain = Chain::load(&model, &rtus).unwrap();
    chain.devices[0].phase = (first - 1) % SCAN;
    let write = Write {
        rtu: 0,
        tag: "a".into(),
        value: Value::Binary(true),
        tick: first - 1,
    };
    let rule = chain.model.condition(BOTH).unwrap();
    let mut offline = vec![];
    chain.run(first + 60, Some(&write), |k, m| {
        offline.extend(m.holds(&rule).then_some(k));
        true
    });
    assert_eq!(offline[0], first);
    let end = *offline.last().unwrap();
    assert!(
        last.abs_diff(end) <= SCAN + 1,
        "both open from tick {first} to {last} live and to {end} offline"
    );
}
