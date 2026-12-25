//! The RTU and FEP `config.xml` Studio writes from a diagram (`studio::devices`): the op that stores them, what is refused,
//! and the generated files run by the real binary between a provider and a master.

use crate::common::clients::*;
use ferrofire::model::diagram::{parse, to_yaml, Device, Diagram};
use ferrofire::model::Value::{Analog, Binary};
use ferrofire::studio::actions::{bundle, device_configs, validate, Bases};
use ferrofire::studio::workspace::{apply_ops, Op};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
/// The tank example, and its two buttons published too, so that the provider takes writes to them.
fn tank() -> String {
    let y = include_str!("../../docs/examples/tank-start-stop.yaml");
    let y = y.replace(
        "\nwires:\n",
        "\n  - {id: o_start, type: output, params: {tag: start, kind: binary}}\n  - {id: o_stop, type: output, params: {tag: stop, kind: binary}}\nwires:\n  - {from: start_in.out, to: o_start.in}\n  - {from: stop_in.out, to: o_stop.in}\n",
    );
    assert!(y.contains("o_stop.in"));
    y
}
/// Three buses and a breaker nothing drives: its line's `branch-1_2-3.active` is published and writable.
const GRID: &str = "
version: 2
dt: 0.1
blocks:
  - {id: b1, type: bus, params: {number: 1, type: slack}}
  - {id: b2, type: bus, params: {number: 2, type: pq}}
  - {id: b3, type: bus, params: {number: 3, type: pq}}
  - {id: l12, type: line, params: {r: 0.01, x: 0.05}}
  - {id: l23, type: line, params: {r: 0.02, x: 0.08}}
  - {id: br, type: breaker, params: {on: l23}}
  - {id: g1, type: generator, params: {vg: 1.0}}
  - {id: ld, type: load, params: {p_mw: 0.4, q_mvar: 0.2}}
wires:
  - {from: b1.t, to: l12.a}
  - {from: l12.b, to: b2.t}
  - {from: b2.t, to: l23.a}
  - {from: b3.t, to: l23.b}
  - {from: g1.t, to: b1.t}
  - {from: ld.t, to: b3.t}
";

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-devices-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn set(d: &mut Diagram, devices: Value) -> Result<(), String> {
    let op: Op = serde_json::from_value(json!({"op": "set_devices", "devices": devices})).unwrap();
    apply_ops(d, &[op])
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

fn with(yaml: &str, devices: Value) -> Diagram {
    let mut d = parse(yaml).unwrap();
    set(&mut d, devices).unwrap();
    d
}

fn points(tags: &[&str]) -> Vec<Value> {
    tags.iter().map(|t| json!({ "tag": t })).collect()
}

fn configs(d: &Diagram) -> Result<std::collections::BTreeMap<String, String>, String> {
    device_configs(d, Path::new("."))
}

#[test]
fn a_diagram_without_devices_is_written_as_before() {
    let d = parse(&tank()).unwrap();
    assert!(!to_yaml(&d).contains("devices"));
    let mut with = d.clone();
    set(&mut with, json!([])).unwrap();
    assert_eq!(to_yaml(&with), to_yaml(&d));
    assert_eq!(configs(&d), Ok(Default::default()));
}

#[test]
fn the_file_stores_the_point_numbers_and_a_later_tag_renumbers_none() {
    let rtu = |tags: &[&str]| json!([{"name": "r", "kind": "rtu", "protocol": "modbus", "points": points(tags)}]);
    let mut d = with(&tank(), rtu(&["motor", "start"]));
    set(&mut d, rtu(&["tank.level", "motor", "start"])).unwrap();
    let back = parse(&to_yaml(&d)).unwrap();
    assert_eq!(back.devices, d.devices);
    let at: Vec<_> = (back.devices[0].points.iter())
        .map(|p| (p.tag.as_str(), p.at))
        .collect();
    assert_eq!(
        at,
        [
            ("tank.level", Some(2)),
            ("motor", Some(0)),
            ("start", Some(1))
        ]
    );
}

#[test]
fn a_refused_set_devices_leaves_the_diagram_as_it_was() {
    let mut d = parse(&tank()).unwrap();
    let e = set(
        &mut d,
        json!([{"name": "r", "kind": "rtu", "protocol": "iec104"}]),
    )
    .unwrap_err();
    assert!(e.contains("protocol `iec104` is not supported"), "{e}");
    assert!(d.devices.is_empty());
}

#[test]
fn an_input_no_output_block_publishes_is_refused_with_what_to_do() {
    let d = with(
        include_str!("../../docs/examples/tank-start-stop.yaml"),
        json!([{"name": "r", "kind": "rtu", "protocol": "dnp3", "points": points(&["start"])}]),
    );
    let e = configs(&d).unwrap_err();
    assert!(
        e.starts_with("device `r`: tag `start` is not published"),
        "{e}"
    );
}

#[test]
fn the_picker_lists_what_a_device_can_serve() {
    let d = parse(include_str!("../../docs/examples/tank-start-stop.yaml")).unwrap();
    let tags = |d: &Diagram| {
        let t = ferrofire::studio::actions::device_tags(d, Path::new(".")).unwrap();
        t.into_iter()
            .map(|t| (t.tag, t.writable))
            .collect::<Vec<_>>()
    };
    let read = [("tank.level", false), ("motor", false), ("alarm", false)]
        .map(|(t, w)| (t.to_string(), w));
    assert_eq!(tags(&d), read, "start and stop are not published");
    let pressed = tags(&parse(&tank()).unwrap());
    assert!(pressed.contains(&("start".into(), true)), "{pressed:?}");
}

#[test]
fn a_tag_that_is_gone_is_a_warning_and_no_config_is_written() {
    let d = with(
        &tank(),
        json!([{"name": "r", "kind": "rtu", "protocol": "dnp3", "points": points(&["motor", "nope"])}]),
    );
    let issues = validate(&d, Path::new("."));
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].severity, Some("warning"));
    assert_eq!(issues[0].message, GONE);
    assert_eq!(configs(&d), Err(GONE.into()));
}

const GONE: &str = "device `r`: tag `nope` is not published: it does not exist, or the diagram's `publish` list leaves it out";

/// The field device's loader takes such a register in a server, and it then reads and writes a wrong value.
#[test]
fn a_modbus_register_without_a_range_is_refused() {
    let rtu = |protocol: &str, min: i32, max: i32| {
        json!({"name": "r", "kind": "rtu", "protocol": protocol,
        "listen": "tcp://0.0.0.0:1502", "points": [{"tag": "tank.level", "min": min, "max": max}]})
    };
    for (min, max) in [(5, 5), (3000, 2000)] {
        let d = with(&tank(), json!([rtu("modbus", min, max)]));
        let e = configs(&d).unwrap_err();
        assert!(
            e.starts_with("device `r`: tag `tank.level`: its Modbus range"),
            "{e}"
        );
        assert_eq!(validate(&d, Path::new("."))[0].message, e);
    }
    // DNP3 has no range, but a Modbus FEP takes the one of the point
    let fep = json!({"name": "f", "kind": "fep", "protocol": "modbus", "polls": ["r"]});
    configs(&with(&tank(), json!([rtu("dnp3", 5, 5)]))).unwrap();
    let e = configs(&with(&tank(), json!([rtu("dnp3", 5, 5), fep]))).unwrap_err();
    assert!(e.starts_with("device `f`: tag `tank.level`"), "{e}");
}

#[test]
fn a_fep_reaches_an_rtu_where_it_listens() {
    let d = with(
        &tank(),
        json!([
            {"name": "r", "kind": "rtu", "protocol": "modbus", "listen": "tcp://10.0.0.5:1502", "points": points(&["motor"])},
            {"name": "f", "kind": "fep", "protocol": "dnp3", "polls": ["r"]},
        ]),
    );
    let xml = &configs(&d).unwrap()["f"];
    assert!(
        xml.contains("<endpoint>tcp://10.0.0.5:1502</endpoint>"),
        "{xml}"
    );
}

#[test]
fn two_rtus_of_one_fep_may_not_share_a_tag() {
    let rtu = |n: &str| json!({"name": n, "kind": "rtu", "protocol": "modbus", "points": points(&["motor"])});
    let d = with(
        &tank(),
        json!([rtu("a"), apart(rtu("b")), {"name": "f", "kind": "fep", "protocol": "dnp3", "polls": ["a", "b"]}]),
    );
    assert_eq!(
        configs(&d),
        Err("device `f`: tag `motor` is on both `a` and `b`".into())
    );
}

fn apart(mut rtu: Value) -> Value {
    rtu["listen"] = json!("tcp://0.0.0.0:1502");
    rtu
}

/// On the default ports the second server would fail to bind, and the FEP would read the first one twice.
#[test]
fn a_fep_may_not_reach_two_servers_at_one_address() {
    let rtu = |n: &str, tag: &str| json!({"name": n, "kind": "rtu", "protocol": "modbus", "points": points(&[tag])});
    let fep = |protocol: &str, polls: &[&str]| json!({"name": "f", "kind": "fep", "protocol": protocol, "polls": polls});
    let refused = |devices: Value| {
        let d = with(&tank(), devices);
        let e = configs(&d).unwrap_err();
        let warned = validate(&d, Path::new("."));
        assert_eq!(warned[0].message, e);
        e
    };
    let two = [rtu("a", "motor"), rtu("b", "alarm")];
    let both = "device `a`: it and `b` are both reached at 127.0.0.1:502";
    let e = refused(json!([two[0], two[1], fep("dnp3", &["a", "b"])]));
    assert!(e.starts_with(both), "{e}");
    // the other one need not be polled: whichever starts first has the port
    let mut local = two[1].clone();
    local["host"] = json!("localhost");
    let e = refused(json!([two[0], local, fep("dnp3", &["a"])]));
    assert!(e.starts_with(both), "{e}");
    let e = refused(json!([two[0], fep("modbus", &["a"])]));
    assert!(
        e.starts_with("device `f`: it listens on port 502, where it also reaches `a`"),
        "{e}"
    );
    // another machine, or no FEP, is fine
    let mut far = two[1].clone();
    far["host"] = json!("10.0.0.2");
    for devices in [
        json!([two[0], far, fep("dnp3", &["a", "b"])]),
        json!([two[0], two[1]]),
        json!([two[0], apart(two[1].clone()), fep("dnp3", &["a", "b"])]),
    ] {
        configs(&with(&tank(), devices)).unwrap();
    }
}

#[test]
fn a_renamed_block_takes_the_device_tags_with_it() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c1, type: constant, params: {value: 2}}\n  - {id: o, type: output, params: {tag: c1.out}}\nwires:\n  - {from: c1.out, to: o.in}\n";
    let mut d = with(
        y,
        json!([
            {"name": "r", "kind": "rtu", "protocol": "modbus", "points": points(&["c1.out"])},
            {"name": "f", "kind": "fep", "protocol": "dnp3", "polls": ["r"]},
        ]),
    );
    let op = json!({"op": "rename_block", "id": "c1", "to": "level"});
    apply_ops(&mut d, &[serde_json::from_value(op).unwrap()]).unwrap();
    for device in &d.devices {
        assert_eq!(device.points[0].tag, "level.out");
        assert_eq!(device.points[0].at, Some(0));
    }
    assert!(configs(&d).unwrap()["f"].contains("<tag>level.out</tag>"));
}

#[test]
fn a_replaced_diagram_is_numbered_and_checked() {
    use ferrofire::studio::workspace::Workspace;
    let at = dir("replace");
    let mut ws = Workspace::open(&at).unwrap();
    let rtu = |tags: &[&str]| json!([{"name": "r", "kind": "rtu", "protocol": "modbus", "points": points(tags)}]);
    let new = |devices: Value| {
        let mut d = parse(&tank()).unwrap();
        d.devices = serde_json::from_value(devices).unwrap();
        d
    };
    ws.create("t", Some(new(rtu(&["motor"])))).unwrap();
    ws.replace("t", None, new(rtu(&["alarm", "motor"])))
        .unwrap();
    let (stored, _) = ws.snapshot("t", None).unwrap();
    let numbers: Vec<_> = stored.devices[0].points.iter().map(|p| p.at).collect();
    assert_eq!(numbers, [Some(1), Some(0)]);
    let bad = json!([{"name": "r", "kind": "rtu", "protocol": "iec104"}]);
    assert!(ws.replace("t", None, new(bad.clone())).is_err());
    assert!(ws.create("u", Some(new(bad.clone()))).is_err());
    // a hand-written list that is stored already does not stop another edit, or its Undo
    std::fs::write(at.join("h.yaml"), to_yaml(&new(bad.clone()))).unwrap();
    let mut ws = Workspace::open(&at).unwrap();
    ws.replace("h", None, new(bad)).unwrap();
}

#[test]
fn a_tag_with_a_carriage_return_is_refused() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: sp}}\n  - {id: o, type: output, params: {tag: \"a\\r\\nb\"}}\nwires:\n  - {from: i.out, to: o.in}\n";
    let d = with(
        y,
        json!([{"name": "r", "kind": "rtu", "protocol": "dnp3", "points": [{"tag": "a\r\nb"}]}]),
    );
    let e = configs(&d).unwrap_err();
    assert!(e.contains("has a control character"), "{e}");
}

#[test]
fn a_register_takes_its_range_from_the_point_then_the_tag_then_the_device() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: sp, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: out}}\n  - {id: p, type: output, params: {tag: sp}}\nwires:\n  - {from: i.out, to: o.in}\n  - {from: i.out, to: p.in}\n";
    let d = with(
        y,
        json!([{"name": "r", "kind": "rtu", "protocol": "modbus", "points": [{"tag": "sp"}, {"tag": "out", "max": 7}]}]),
    );
    let xml = &configs(&d).unwrap()["r"];
    assert!(xml.contains("<holding-register><address>0</address><tag>sp</tag><min-value>0</min-value><max-value>10</max-value>"), "{xml}");
    assert!(xml.contains("<input-register><address>1</address><tag>out</tag><min-value>-1000</min-value><max-value>7</max-value>"), "{xml}");
    // every published tag is subscribed; only a writable one is written
    let (input, output) = xml.split_once("<output>").unwrap();
    let input = input.split_once("<input>").unwrap().1;
    assert!(
        input.contains("<name>out</name>") && input.contains("<name>sp</name>"),
        "{xml}"
    );
    assert!(
        output.contains("<name>sp</name>") && !output.contains("<name>out</name>"),
        "{xml}"
    );
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_puts_each_config_beside_the_provider_and_drops_a_removed_one() {
    let d = dir("bundle");
    let rtu = |n: &str| json!({"name": n, "kind": "rtu", "protocol": "dnp3", "points": points(&["motor"])});
    let mut tank = with(&tank(), json!([rtu("a"), rtu("b")]));
    let arch = if cfg!(target_arch = "x86_64") {
        ferrofire::bundle::Arch::X86_64
    } else {
        ferrofire::bundle::Arch::Aarch64
    };
    let bases = Bases::default().with_host();
    let out = bundle("t", &tank, &d, arch, &bases).unwrap();
    let file = |n: &str| out.parent().unwrap().join(format!("t.{n}.xml"));
    assert_eq!(
        std::fs::read_to_string(file("a")).unwrap(),
        configs(&tank).unwrap()["a"]
    );
    assert!(file("b").exists());
    set(&mut tank, json!([rtu("b")])).unwrap();
    bundle("t", &tank, &d, arch, &bases).unwrap();
    assert!(!file("a").exists() && file("b").exists() && out.exists());
    // a device that does not generate stops the bundle
    set(
        &mut tank,
        json!([{"name": "c", "kind": "rtu", "protocol": "dnp3", "points": points(&["nope"])}]),
    )
    .unwrap();
    let e = bundle("t", &tank, &d, arch, &bases).unwrap_err();
    assert!(
        e.starts_with("device `c`: tag `nope` is not published"),
        "{e}"
    );
    assert!(file("b").exists(), "nothing was touched");
}

// ---- the generated files, run -------------------------------------------------------------------------------------

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(dir: &Path, args: &[&str]) -> Proc {
    Proc(
        Command::new(BIN)
            .args(args)
            .current_dir(dir)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn probe(dir: &Path, server: &str, tags: &str) -> String {
    let o = Command::new(BIN)
        .args([
            "probe",
            "--server",
            server,
            "--timeout-ms",
            "5000",
            "read",
            tags,
        ])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// A provider of `yaml`, an RTU with `tags` and a FEP that polls it, both from the generated files, and the config of a
/// master of the FEP.
struct Range {
    dir: PathBuf,
    server: String,
    master: String,
    _procs: Vec<Proc>,
}

async fn range(name: &str, yaml: &str, tags: &[&str], rtu: &str, fep: &str) -> Range {
    let dir = dir(name);
    let (server, publish) = (
        format!("tcp://127.0.0.1:{}", free_port()),
        format!("udp://127.0.0.1:{}", free_port()),
    );
    let (rtu_port, fep_port) = (free_port(), free_port());
    let d = with(
        yaml,
        json!([
            {"name": "rtu", "kind": "rtu", "protocol": rtu, "listen": format!("tcp://127.0.0.1:{rtu_port}"),
             "server": server, "publish": publish, "points": points(tags)},
            {"name": "fep", "kind": "fep", "protocol": fep, "listen": format!("tcp://127.0.0.1:{fep_port}"), "polls": ["rtu"]},
        ]),
    );
    std::fs::write(dir.join("model.yaml"), to_yaml(&d)).unwrap();
    for (device, xml) in configs(&d).unwrap() {
        std::fs::write(dir.join(format!("{device}.xml")), xml).unwrap();
    }
    let mut procs = vec![run(
        &dir,
        &[
            "run",
            "model.yaml",
            "--server",
            &server,
            "--publish",
            &publish,
        ],
    )];
    for (device, port) in [("rtu", rtu_port), ("fep", fep_port)] {
        let file = dir.join(format!("{device}.xml"));
        procs.push(run(
            &dir,
            &["field-device", "--strict", "--file", file.to_str().unwrap()],
        ));
        listening(port, true).await;
    }
    // a master: a `fep` client of our own that reads the FEP with the FEP's own point table
    let served = &std::fs::read_to_string(dir.join("fep.xml")).unwrap();
    let served = served
        .split_once(&format!("<{fep}-server>"))
        .unwrap()
        .1
        .split_once(&format!("</{fep}-server>"))
        .unwrap()
        .0;
    let points: String = served
        .lines()
        .filter(|l| l.contains("<tag>"))
        .map(|l| {
            l.replace("<sgvar>Group40Var3</sgvar>", "")
                .replace("<sgvar>Group30Var5</sgvar><egvar>Group32Var7</egvar>", "")
        })
        .collect();
    let (head, address) = match fep {
        "dnp3" => (
            "<address>1</address><scan-rate>1</scan-rate>",
            "<address>10</address>",
        ),
        _ => ("", ""),
    };
    let master = format!(
        "<SCEPTRE><field-device><name>master</name><cycle-time>100</cycle-time><comms><{fep}-client><mode>fep</mode>{head}\
         <{fep}-connection><endpoint>tcp://127.0.0.1:{fep_port}</endpoint>{address}{points}</{fep}-connection>\
         </{fep}-client></comms></field-device></SCEPTRE>"
    );
    Range {
        dir,
        server,
        master,
        _procs: procs,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_master_reads_the_tank_and_starts_its_pump_through_a_modbus_rtu_and_a_dnp3_fep() {
    let tags = ["tank.level", "motor", "start", "stop"];
    let r = range("tank", &tank(), &tags, "modbus", "dnp3").await;
    let m = device(&r.master);
    assert_eq!(m.store.get("motor"), Some(Binary(false)));
    m.store.write("start", Binary(true)).unwrap();
    until(
        "the master to see the pump run",
        Duration::from_secs(10),
        || m.store.get("motor") == Some(Binary(true)),
    )
    .await;
    until(
        "the master to see water",
        Duration::from_secs(20),
        || matches!(m.store.get("tank.level"), Some(Analog(x)) if x > 0.01),
    )
    .await;
    let read = probe(&r.dir, &r.server, "start,motor");
    assert!(
        read.contains("start=true") && read.contains("motor=true"),
        "{read}"
    );
}

/// `branch-1_2-3.active` is published and writable: the RTU subscribes to it and writes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_master_reads_a_closed_breaker_and_opens_it_through_a_dnp3_rtu_and_a_modbus_fep() {
    let r = range("grid", GRID, &["branch-1_2-3.active"], "dnp3", "modbus").await;
    let m = device(&r.master);
    until(
        "the master to see the breaker closed",
        Duration::from_secs(10),
        || m.store.get("branch-1_2-3.active") == Some(Binary(true)),
    )
    .await;
    m.store.write("branch-1_2-3.active", Binary(false)).unwrap();
    until(
        "the provider to open the breaker",
        Duration::from_secs(10),
        || probe(&r.dir, &r.server, "branch-1_2-3.active").contains("branch-1_2-3.active=false"),
    )
    .await;
    assert_eq!(m.store.get("branch-1_2-3.active"), Some(Binary(false)));
}

#[test]
fn a_device_list_reads_as_the_api_sends_it() {
    let d: Device =
        serde_json::from_value(json!({"name": "f", "kind": "fep", "protocol": "dnp3"})).unwrap();
    assert!(d.points.is_empty() && d.polls.is_empty());
}
