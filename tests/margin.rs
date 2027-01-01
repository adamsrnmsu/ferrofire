//! `ferrofire margin`: a tank whose times are known in closed form, judged by the real binary.

use ferrofire::blame::series;
use ferrofire::margin::{answer, Ask};
use ferrofire::model::Value;
use ferrofire::prove::{Chain, Limit, Rtu, Write};
use serde_json::Value as Json;
use std::path::PathBuf;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");

/// 50 m2 with an inflow of 0.5 m3/s that all drains away, so the level rests at 2.78 m. With the drain closed it rises 0.01 m each
/// second. The pump runs down in 100 s, so the level still rises half of 100 * 0.01 = 0.5 m after the pump is stopped.
/// `pumped` is the time at which the pump was stopped.
const TANK: &str = r#"
version: 1
dt: 0.1
params: {area: 50, q: 0.5}
inputs:
  pump.run:   {type: binary, default: true}
  drain.open: {type: analog, default: 1, min: 0, max: 1}
  level.sp:   {type: analog, default: 2, min: 0, max: 10}   # nothing reads it
states:
  pump.speed: {toward: {target: "pump.run ? 1 : 0", rate: 0.01}, init: 1}
  tank.level: {ode: "(1 - drain.open) * q * pump.speed / area", init: 2.78, min: 0, max: 20}
  pumped:     {ode: "pump.run ? 1 : 0", init: 0}
outputs:
  pump.run:   {type: binary}
  drain.open: {type: analog}
  level.sp:   {type: analog}
  tank.level: {type: analog}
"#;
const STEP: f64 = 0.1;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("ff-margin-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let d = Dir(d);
        d.put("model.yaml", TANK);
        d
    }

    fn put(&self, file: &str, text: &str) -> String {
        std::fs::write(self.0.join(file), text).unwrap();
        self.path(file)
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().into()
    }

    /// `margin` with the drain closed at 0 s, unless `more` has another event.
    fn margin(&self, limit: &str, action: &str, more: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        c.args(["margin", &self.path("model.yaml"), "--limit", limit]);
        c.args(["--action", action]).args(more);
        if !more.contains(&"--event") {
            c.args(["--event", "drain.open=0"]);
        }
        if !more.contains(&"--horizon") {
            c.args(["--horizon", "900"]);
        }
        c.output().unwrap()
    }

    fn json(&self, limit: &str, action: &str, more: &[&str]) -> Json {
        let o = self.margin(limit, action, &[more, &["--json"]].concat());
        assert!(o.status.success(), "{}", err(&o));
        serde_json::from_slice(&o.stdout).unwrap()
    }

    fn text(&self, limit: &str, action: &str, more: &[&str]) -> String {
        let o = self.margin(limit, action, more);
        assert!(o.status.success(), "{}", err(&o));
        String::from_utf8_lossy(&o.stdout).into()
    }

    fn refused(&self, limit: &str, action: &str, more: &[&str]) -> String {
        let o = self.margin(limit, action, more);
        assert_eq!(o.status.code(), Some(1), "{}", err(&o));
        assert!(o.stdout.is_empty(), "an error gives no verdict");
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

fn close(got: &Json, want: f64) {
    let got = got.as_f64().unwrap();
    assert!((got - want).abs() < 1.5 * STEP, "{got} is not {want}");
}

/// The RTU that can write the drain, with a scan of `cycle` ms.
fn rtu(cycle: u32, more: &str) -> String {
    format!(
        "<SCEPTRE><field-device><name>rtu-1</name><cycle-time>{cycle}</cycle-time><tags>\
         <external-tag><name>level</name><io>I0</io><type>analog</type></external-tag>\
         <external-tag><name>drain</name><io>O0</io><type>analog</type></external-tag></tags>\
         <input><endpoint>udp://*;239.0.0.1:40000</endpoint><analog><id>I0</id><name>tank.level</name></analog>\
         <binary><id>I1</id><name>pump.run</name></binary></input>\
         <output><endpoint>tcp://127.0.0.1:5555</endpoint><analog><id>O0</id><name>drain.open</name></analog></output>\
         {more}</field-device></SCEPTRE>"
    )
}

const DNP3: &str = "<comms><dnp3-server><endpoint>tcp://127.0.0.1:20000</endpoint><address>10</address></dnp3-server></comms>";

fn gateway(protocol: &str, poll: f64) -> String {
    let kind = ["input-register", "analog-input"][usize::from(protocol == "dnp3")];
    format!(
        r#"{{"poll_interval": {poll}, "rtus": [{{"name": "rtu-1", "host": "10.9.0.2", "protocol": "{protocol}",
            "points": [{{"node": "rtu-1.level", "read": {{"type": "{kind}", "address": 1}}}}]}}]}}"#
    )
}

/// `(delay, left, verdict)` of the person, the script and the RTU.
fn layers(j: &Json) -> Vec<(Option<f64>, Option<f64>, String)> {
    let rows = j["layers"].as_array().unwrap().iter();
    let of = |r: &Json| {
        let word = r["verdict"].as_str().unwrap().to_string();
        (r["delay"].as_f64(), r["left"].as_f64(), word)
    };
    rows.map(of).collect()
}

#[test]
fn the_times_of_the_tank_are_the_ones_of_the_closed_form() {
    let d = Dir::new("closed");
    // (9.5 - 2.78) / 0.01 = 672 s and (4.0 - 2.78) / 0.01 = 122 s; the pump needs 50 s of that to run down
    for (limit, breaks) in [("tank.level < 9.5", 672.0), ("tank.level < 4.0", 122.0)] {
        let j = d.json(limit, "pump.run=false", &[]);
        close(&j["breaks"], breaks);
        close(&j["last"], breaks - 50.0);
        assert_eq!(j["helps_again"], Json::Null);
        // the drain works at once, so the last moment is one step before the break
        let j = d.json(limit, "drain.open=1", &[]);
        close(&j["last"], breaks - STEP);
        close(&j["one_step_later_breaks"], breaks);
    }
    // times count from the event
    let late = ["--event", "drain.open=0@30.04"];
    let j = d.json("tank.level < 4.0", "pump.run=false", &late);
    close(&j["breaks"], 122.0);
    close(&j["last"], 72.0);
}

/// A run of the model that `margin` has no part in: the level with the pump stopped at the last moment, and one step later.
#[test]
fn a_direct_run_agrees_on_both_sides_of_the_last_moment() {
    let d = Dir::new("direct");
    let j = d.json("tank.level < 4.0", "pump.run=false", &[]);
    let last = j["last"].as_f64().unwrap();
    let top = |t: f64| {
        let writes = [
            (0.0, "drain.open".to_string(), Value::Analog(0.0)),
            (t, "pump.run".to_string(), Value::Binary(false)),
        ];
        let s = series(&d.path("model.yaml"), &writes, 0..5000, &["tank.level"]).unwrap();
        s[0].iter().copied().fold(0.0, f64::max)
    };
    assert!(top(last) < 4.0, "{}", top(last));
    assert!(top(last + STEP) >= 4.0, "{}", top(last + STEP));
}

#[test]
fn the_delays_of_the_files_add_up() {
    let d = Dir::new("chain");
    let xml = d.put("rtu.xml", &rtu(1000, ""));
    let gw = d.put("gw.json", &gateway("modbus", 0.5));
    let all = ["--rtu", &xml, "--opc", &gw, "--hmi-poll", "2"];
    let delays = |more: &[&str]| -> Vec<Option<f64>> {
        let j = d.json("tank.level < 4.0", "drain.open=1", more);
        let last = j["last"].as_f64().unwrap();
        for (delay, left, word) in layers(&j) {
            let Some(delay) = delay else {
                assert_eq!((left, word.as_str()), (None, "not judged"));
                continue;
            };
            assert!((left.unwrap() - (last - delay)).abs() < 1e-3);
            assert_eq!(word, "in time");
        }
        layers(&j).into_iter().map(|l| l.0).collect()
    };
    // publish 0.1, gateway poll 0.5 and five scans of 0.1, HMI 2, RTU 1, model step 0.1
    assert_eq!(delays(&all), [Some(4.2), Some(2.2), Some(1.2)]);
    // DNP3: the poll is a whole second, and the outstation takes the values over once a second
    d.put("gw.json", &gateway("dnp3", 0.5));
    assert_eq!(delays(&all), [Some(5.7), Some(3.7), Some(1.2)]);
    // no gateway: the HMI polls the RTU
    assert_eq!(
        delays(&["--rtu", &xml, "--hmi-poll", "2"]),
        [Some(3.2), None, Some(1.2)]
    );
    // so does an HMI that polls the outstation itself
    d.put("rtu.xml", &rtu(1000, DNP3));
    assert_eq!(
        delays(&["--rtu", &xml, "--hmi-poll", "2"]),
        [Some(4.2), None, Some(1.2)]
    );
    // logic leaves a write to its output alone until it is sent, a ladder program does not
    d.put("rtu.xml", &rtu(1000, "<logic>drain = level &gt; 3</logic>"));
    assert_eq!(delays(&all), [Some(5.7), Some(3.7), Some(1.2)]);
    d.put(
        "rtu.xml",
        &rtu(1000, "<ladder><file>p.yaml</file></ladder>"),
    );
    assert_eq!(delays(&all), [Some(6.7), Some(4.7), Some(1.2)]);
    // the slowest RTU that can write the drain counts; one that only reads it does not
    let slow = d.put("slow.xml", &rtu(3000, ""));
    let other = rtu(9000, "").replace("drain.open", "level.sp");
    let other = d.put("other.xml", &other.replace("pump.run", "drain.open"));
    let three = ["--rtu", &slow, "--rtu", &xml, "--rtu", &other];
    assert_eq!(delays(&three), [None, None, Some(3.2)]);
    assert_eq!(delays(&[]), [None, None, None]);
    // the publish period of the model
    d.put(
        "model.yaml",
        &TANK.replace("dt: 0.1", "dt: 0.1\npublish_rate: 0.5"),
    );
    assert_eq!(delays(&["--rtu", &slow]), [None, None, Some(3.6)]);
}

/// With `publish_full_rate` the all-tags endpoint sends a tag once in that time, a slice on each publish.
#[test]
fn a_tag_that_goes_out_seldom_makes_the_delay_longer() {
    let d = Dir::new("full");
    let xml = d.put("rtu.xml", &rtu(1000, ""));
    let gw = d.put("gw.json", &gateway("modbus", 1.0));
    let all = ["--rtu", &xml, "--opc", &gw, "--hmi-poll", "2"];
    let full = TANK.replace("dt: 0.1", "dt: 0.1\npublish_full_rate: 2");
    let judged = || -> Vec<_> {
        let l = layers(&d.json("tank.level < 2.8", "drain.open=1", &all));
        l.into_iter().map(|l| (l.0.unwrap(), l.2)).collect()
    };
    d.put("model.yaml", &full);
    let late = || "too late".to_string();
    assert_eq!(judged(), [(6.6, late()), (4.6, late()), (3.1, late())]);
    let t = d.text("tank.level < 2.8", "drain.open=1", &all);
    let sum = "3.1 = publish 2 + RTU scan 1 + model step 0.1\n";
    assert!(t.contains(sum), "{t}");
    // 0.26 s is three publishes
    d.put("model.yaml", &full.replace("rate: 2", "rate: 0.26"));
    assert_eq!(judged()[2], (1.4, "in time".to_string()));
    // the RTU has an endpoint of its own; the interface is not a part of its name
    let slice = |ep: &str| {
        let slices = format!("\npublish_slices: [{{endpoint: '{ep}', tags: [tank.level]}}]");
        d.put(
            "model.yaml",
            &full.replace("rate: 2", &format!("rate: 2{slices}")),
        )
    };
    slice("udp://10.1.1.2;239.0.0.1:40000");
    assert_eq!(judged()[2], (1.2, "in time".to_string()));
    slice("udp://*;239.0.0.2:40000");
    assert_eq!(judged()[2], (3.1, late()));
}

/// The chain that `prove` runs, which a test holds next to a live range: a write that comes right after a scan is in the plant one
/// scan and one step later, also when logic sets the same output.
#[test]
fn a_command_to_an_output_that_logic_sets_takes_one_scan() {
    let d = Dir::new("scan");
    let xml = d.put("rtu.xml", &rtu(1000, "<logic>drain = level &lt; 9</logic>"));
    let mut chain = Chain::load(&d.path("model.yaml"), &[Rtu::read(&xml).unwrap()]).unwrap();
    let write = Write {
        rtu: 0,
        tag: "drain".into(),
        value: Value::Analog(0.5),
        tick: 1,
    };
    let mut seen = vec![];
    chain.run(30, Some(&write), |k, m| {
        if m.get("drain.open") == Some(Value::Analog(0.5)) {
            seen.push(k);
        }
        true
    });
    // the scans are at tick 0, 10 and 20; the one at 20 sees the value and logic takes it back
    assert_eq!(seen, (11..21).collect::<Vec<_>>());
}

#[test]
fn an_event_that_is_faster_than_the_chain_is_too_late() {
    let d = Dir::new("fast");
    let xml = d.put("rtu.xml", &rtu(1000, ""));
    let gw = d.put("gw.json", &gateway("modbus", 1.0));
    let all = ["--rtu", &xml, "--opc", &gw, "--hmi-poll", "2"];
    // 0.02 m is 2 s: enough for the RTU (1.2 s), not for the script (2.7 s) or a person (4.7 s)
    let j = d.json("tank.level < 2.8", "drain.open=1", &all);
    let l = layers(&j);
    let words: Vec<_> = l.iter().map(|l| l.2.as_str()).collect();
    assert_eq!(words, ["too late", "too late", "in time"]);
    assert!(l[0].1.unwrap() < -2.0 && l[1].1.unwrap() < 0.0, "{l:?}");
    let t = d.text("tank.level < 2.8", "drain.open=1", &all);
    assert!(
        t.contains("- 4.7 = -2.") && t.contains(" s: too late\n"),
        "{t}"
    );
    assert!(t.starts_with("A person is 2."), "{t}");
    assert!(
        t.contains(" s too late to save it with drain.open=1.\n\n"),
        "{t}"
    );
    let sum = "4.7 = publish 0.1 + HMI poll 2 + gateway poll 1 + gateway scans 0.5 + RTU command 1 + model step 0.1";
    assert!(t.contains(sum), "{t}");
}

#[test]
fn the_text_says_what_a_person_has() {
    let d = Dir::new("text");
    let xml = d.put("rtu.xml", &rtu(1000, ""));
    let t = d.text(
        "tank.level < 4.0",
        "drain.open=1",
        &["--rtu", &xml, "--hmi-poll", "2"],
    );
    assert!(t.starts_with("A person has 118."), "{t}");
    assert!(
        t.contains(" s to notice, decide and do drain.open=1.\n\ndrain.open=0: `tank.level < 4.0` breaks 12"),
        "{t}"
    );
    // with no HMI poll there is no person to judge
    let t2 = d.text("tank.level < 4.0", "drain.open=1", &[]);
    assert!(t2.starts_with("There are 12"), "{t2}");
    assert!(
        t2.contains(" s to do drain.open=1, before the delays of the range.\n\n"),
        "{t2}"
    );
    assert!(
        t.contains("HMI person: 121.") || t.contains("HMI person: 122"),
        "{t}"
    );
    assert!(
        t.contains("- 3.2 = 118.") && t.contains(" s left to notice, decide and act\n"),
        "{t}"
    );
    assert!(
        t.contains("OPC script: not judged, it needs --opc\n"),
        "{t}"
    );
    assert!(
        t.contains("RTU logic: ") && t.contains(" s to spare: in time\n"),
        "{t}"
    );
}

#[test]
fn an_action_that_does_nothing_and_a_limit_that_holds_are_said() {
    let d = Dir::new("nothing");
    let j = d.json("tank.level < 4.0", "level.sp=9", &[]);
    assert_eq!(j["result"], "action never helps");
    close(&j["breaks"], 122.0);
    assert!(j["last"].is_null() && layers(&j).is_empty());
    let t = d.text("tank.level < 4.0", "level.sp=9", &[]);
    assert!(
        t.starts_with("Nobody can save it with level.sp=9.\n\n"),
        "{t}"
    );
    assert!(t.contains("level.sp=9 does not help"), "{t}");

    // 12.2 m after 942 s
    let j = d.json("tank.level < 12.2", "drain.open=1", &[]);
    assert_eq!(j["result"], "limit holds");
    assert!(j["breaks"].is_null() && layers(&j).is_empty());
    let t = d.text("tank.level < 12.2", "drain.open=1", &[]);
    assert!(t.starts_with("Nobody has to act.\n\n"), "{t}");
    assert!(t.contains("holds for the whole 900 s after it"), "{t}");
    let j = d.json("tank.level < 12.2", "drain.open=1", &["--horizon", "943"]);
    close(&j["breaks"], 942.0);
    // an action that only wins time is no help: at half the inflow the level is at 4 m after 244 s
    let j = d.json("tank.level < 4.0", "drain.open=0.5", &[]);
    assert_eq!(j["result"], "action never helps");
}

#[test]
fn success_that_is_not_monotonic_is_said() {
    let d = Dir::new("odd");
    // the pump must not be stopped between 50 s and 100 s
    let odd = "tank.level < 9.5 && (pump.run || pumped < 50.05 || pumped > 100)";
    let j = d.json(odd, "pump.run=false", &[]);
    assert_eq!(j["result"], "last moment");
    close(&j["last"], 50.0);
    assert!(j["helps_again"].as_f64().unwrap() > 100.0, "{j}");
    let t = d.text(odd, "pump.run=false", &[]);
    assert!(
        t.contains("not monotonic in time") && t.contains("is the first failure"),
        "{t}"
    );
    // nor before 100 s
    let odd = "tank.level < 9.5 && (pump.run || pumped > 100)";
    let j = d.json(odd, "pump.run=false", &[]);
    assert_eq!(j["result"], "action helps only later");
    assert!(j["last"].is_null() && layers(&j).is_empty());
    let t = d.text(odd, "pump.run=false", &[]);
    assert!(
        t.starts_with("There is no last moment for pump.run=false"),
        "{t}"
    );
    assert!(t.contains("no last moment and no verdict"), "{t}");
}

/// What Studio asks: the same answer, and the level with nobody acting and with the action at the last moment.
#[test]
fn the_curve_is_the_level_without_and_with_the_action() {
    let d = Dir::new("curve");
    let model = d.path("model.yaml");
    let ask = Ask {
        model: &model,
        inputs: false,
        event: "drain.open=0@30",
        limit: "tank.level < 4.0",
        action: "pump.run=false",
        rtus: &[],
        opc: None,
        hmi_poll: Some(2.0),
        horizon: 900.0,
        cost: Limit {
            threads: 1,
            until: None,
        },
    };
    let mut j = answer(&ask).unwrap();
    let c = j["curve"].take();
    j.as_object_mut().unwrap().remove("curve");
    let more = ["--event", ask.event, "--hmi-poll", "2"];
    assert_eq!(
        j,
        d.json(ask.limit, ask.action, &more),
        "the JSON of the command"
    );
    assert_eq!(c["tag"], "tank.level");
    let t = c["t"].as_array().unwrap();
    let top = |i: usize| {
        let v = c["lines"][i]["v"].as_array().unwrap();
        assert_eq!(v.len(), t.len());
        v.iter().map(|x| x.as_f64().unwrap()).fold(0.0, f64::max)
    };
    // 1.4 times the 122 s to the break
    assert_eq!(t[0], 0.0);
    assert!(
        (t.last().unwrap().as_f64().unwrap() - 170.8).abs() < 1.0,
        "{t:?}"
    );
    assert!(
        (top(0) - 4.488).abs() < 0.02,
        "it goes on to rise: {}",
        top(0)
    );
    assert!(top(1) < 4.0 && top(1) > 3.98, "it stays under: {}", top(1));
    assert_eq!(c["lines"][0]["act"], Json::Null);
    assert_eq!(c["lines"][1]["act"], j["last"]);

    let act = |action, limit| {
        let a = Ask {
            action,
            limit,
            ..ask
        };
        answer(&a).unwrap()["curve"].clone()
    };
    let never = act("level.sp=9", ask.limit);
    assert_eq!(never["lines"][1]["act"], 0.0, "at once, and it is no help");
    let holds = act("drain.open=1", "tank.level < 12.2");
    assert_eq!(holds["lines"].as_array().unwrap().len(), 1);
    assert_eq!(
        act("drain.open=1", "pump.run"),
        Json::Null,
        "a switch has no curve"
    );
    let cost = Limit {
        threads: 1,
        until: Some(std::time::Instant::now()),
    };
    let e = answer(&Ask { cost, ..ask }).unwrap_err();
    assert!(e.contains("took too long"), "{e}");
}

#[test]
fn bad_input_is_named() {
    let d = Dir::new("bad");
    let ok = ("tank.level < 4.0", "drain.open=1");
    let event = |e: &str| d.refused(ok.0, ok.1, &["--event", e]);
    assert!(event("drain.opn=0").contains("did you mean `drain.open`"));
    assert!(event("drain.open=7").contains("above its max"));
    assert!(event("drain.open").contains("expected tag=value"));
    assert!(event("drain.open=0,pump.run:1").contains("expected tag=value"));
    for t in ["-1", "x", "inf", ""] {
        assert!(
            event(&format!("drain.open=0@{t}")).contains("t in seconds from 0"),
            "{t}"
        );
    }
    assert!(d.refused(ok.0, "drain.open=1@5", &[]).contains("Bad value"));
    assert!(d.refused("tank.lvl < 4", ok.1, &[]).contains("tank.lvl"));
    // false before the event, so the event did not break it
    let e = d.refused("tank.level < 2", ok.1, &["--event", "drain.open=0@5"]);
    assert!(e.contains("is false 0.000 s into the run already"), "{e}");

    let xml = d.put("rtu.xml", &rtu(1000, ""));
    // the RTU reads the pump and cannot write it
    let e = d.refused(ok.0, "pump.run=false", &["--rtu", &xml]);
    assert!(e.contains("no RTU can do the action"), "{e}");
    assert!(d
        .refused(ok.0, ok.1, &["--rtu", "/no/such"])
        .contains("/no/such"));
    let gw = d.put("gw.json", "{}");
    assert!(d.refused(ok.0, ok.1, &["--opc", &gw]).contains("gw.json"));
    assert_eq!(
        d.margin(ok.0, ok.1, &["--hmi-poll", "0"]).status.code(),
        Some(2)
    );
}
