//! The value rules of `studio range check`, and first the fault that they are for, on a real provider and field device.

use crate::common::{dnp3, modbus, ports::free_port};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const WATERWAY: &str = "tests/fixtures/range/waterway";
const MODEL: &str = "data/models/waterway.yaml";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-values-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(dir: &Path, args: &[&str]) -> Kill {
    let mut c = Command::new(BIN);
    c.args(args)
        .current_dir(dir)
        .env("FERROFIRE_RUN_DIR", dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Kill(c.spawn().unwrap())
}

/// The write ledger of the device at `ctl` as `(tag, value, state, reason)`, once it has `n` writes and an end for each.
async fn ledger(ctl: &str, n: usize) -> Vec<(String, f64, String, String)> {
    let t = Instant::now();
    loop {
        let ep = ctl.to_string();
        // the requester has a runtime of its own
        let ask = move || {
            let mut c = ferrofire::transport::requester(&ep, 1000).unwrap();
            c.call(b"LOG=0\0").unwrap_or_default()
        };
        let r = tokio::task::spawn_blocking(ask).await.unwrap();
        let text = String::from_utf8(r).unwrap();
        let rows = text.trim_end_matches('\0').strip_prefix("ACK=");
        let rows: Vec<serde_json::Value> = rows
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        let s = |r: &serde_json::Value, k: &str| r[k].as_str().unwrap_or_default().to_string();
        if rows.len() == n && rows.iter().all(|r| s(r, "state") != "queued") {
            return (rows.iter())
                .map(|r| {
                    let x = r["value"].as_f64().unwrap();
                    (s(r, "tag"), x, s(r, "state"), s(r, "reason"))
                })
                .collect();
        }
        assert!(t.elapsed() < Duration::from_secs(20), "{text}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Counts 65 and 66 of a register over 0 to 1000 are the two nearest to 1. The provider refuses both for a yes/no input, and the
/// master sees no error. The DNP3 point of the same RTU takes 1.
#[tokio::test]
async fn a_register_over_0_to_1000_cannot_open_the_gate_and_dnp3_can() {
    let d = tmp("gate");
    let model = std::env::current_dir().unwrap().join(MODEL);
    let [rep, udp, mb, dnp, ctl] = [(); 5].map(|()| free_port());
    let xml = std::fs::read_to_string(format!("{WATERWAY}/rtu-1/config.xml")).unwrap();
    let mut local = xml.replace("<cycle-time>1000<", "<cycle-time>100<");
    for (ep, port) in [
        ("tcp://10.1.1.101:20000", format!("tcp://127.0.0.1:{dnp}")),
        ("tcp://10.1.1.101:502", format!("tcp://127.0.0.1:{mb}")),
        (
            "udp://172.16.1.101;239.0.0.1:40000",
            format!("udp://127.0.0.1:{udp}"),
        ),
        ("tcp://172.16.1.2:5555", format!("tcp://127.0.0.1:{rep}")),
    ] {
        assert!(local.contains(ep), "{ep}");
        local = local.replace(ep, &port);
    }
    std::fs::write(d.join("rtu.xml"), local).unwrap();
    let (server, publish) = (
        format!("tcp://127.0.0.1:{rep}"),
        format!("udp://127.0.0.1:{udp}"),
    );
    let model = model.to_str().unwrap();
    let ctl = format!("tcp://127.0.0.1:{ctl}");
    let _run = spawn(
        &d,
        &["run", model, "--server", &server, "--publish", &publish],
    );
    let rtu = d.join("rtu.xml");
    let args = ["field-device", "--file", rtu.to_str().unwrap()];
    let _rtu = spawn(&d, &[&args[..], &["--control", &ctl]].concat());

    // write single register 40000: the lower gate
    for (n, raw) in [65u16, 66].into_iter().enumerate() {
        let pdu = [&[6, 0x9C, 0x40][..], &raw.to_be_bytes()].concat();
        let reply = modbus::ask(mb, &modbus::good(n as u16, &pdu)).await;
        assert_eq!(reply[7..], pdu, "the master sees a write that worked");
        ledger(&ctl, n + 1).await;
    }
    let mut m = dnp3::Master::connect(dnp).await;
    let one = [&[41, 3, 0x17, 1, 3][..], &1f32.to_le_bytes(), &[0]].concat();
    m.request(5, &one).await.expect("a DNP3 answer");
    let got = ledger(&ctl, 3).await;
    let (x65, x66) = (65.0 * 1000.0 / 65535.0, 66.0 * 1000.0 / 65535.0);
    assert!(
        (got[0].1 - x65).abs() < 1e-9 && (got[1].1 - x66).abs() < 1e-9,
        "{got:?}"
    );
    for (row, x) in got.iter().zip(["0.991836", "1.007095"]) {
        assert_eq!(
            (row.0.as_str(), row.2.as_str()),
            ("var_rtu-1_O40000", "rejected")
        );
        assert!(
            row.3.contains(&format!("value {x} is not true/false/0/1")),
            "{row:?}"
        );
    }
    assert_eq!(
        (got[2].0.as_str(), got[2].1, got[2].2.as_str()),
        ("var_rtu-1_O3", 1.0, "acked")
    );
    std::fs::remove_dir_all(&d).ok();
}

// ---- the rules ---------------------------------------------------------------------------------------------------

use ferrofire::studio::range::load;
use ferrofire::studio::range_http::report;

/// The waterway range with the provider model and the gateway on `protocol`, after `edits`: `(file, from, to)`.
fn waterway(name: &str, protocol: &str, edits: &[(&str, &str, &str)]) -> PathBuf {
    let d = tmp(name);
    let cp = Command::new("cp")
        .args(["-R", &format!("{WATERWAY}/."), d.to_str().unwrap()])
        .status();
    assert!(cp.unwrap().success());
    std::fs::copy(MODEL, d.join("injects/waterway.yaml")).unwrap();
    if protocol == "modbus" {
        let f = |n: &str| d.join("injects").join(n);
        std::fs::rename(f("opc_gateway_modbus.json"), f("opc_gateway.json")).unwrap();
    }
    let model = (
        "waterway-scenario.yaml",
        "simulator: Simulink\n",
        "simulator: Simulink\n        model: /phenix/topologies/waterway-arm64/injects/waterway.yaml\n",
    );
    for (file, from, to) in [&[model], edits].concat() {
        let f = d.join(file);
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        std::fs::write(&f, text.replace(from, to)).unwrap();
    }
    d
}

/// The lines of the check of `dir`, which it then deletes.
fn lines(dir: &Path, warnings: bool) -> Vec<String> {
    let r = load(dir);
    std::fs::remove_dir_all(dir).ok();
    report(&r, None, warnings).lines()
}

/// The lines about `kind`, each as `<severity> <host> <tag>`.
fn found(lines: &[String], kind: &str) -> Vec<String> {
    (lines.iter())
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().take(4).collect();
            (w[2] == kind).then(|| format!("{} {} {}", w[0], w[1], w[3].trim_end_matches(':')))
        })
        .collect()
}

const DEVICE_LOGIC: &str = "info rtu-1: control logic; the moved tags are listed by time only";

fn check(dir: &Path, extra: &[&str]) -> (Option<i32>, String) {
    let args = ["studio", "range", "check", "--dir", dir.to_str().unwrap()];
    let o = Command::new(BIN).args(args).args(extra).output().unwrap();
    (o.status.code(), String::from_utf8(o.stdout).unwrap())
}

/// The gateway uses DNP3, which carries every value. The Modbus registers of the same RTUs cannot: that is no error while no
/// gateway uses them, and only `--warnings` says it.
#[test]
fn the_dnp3_waterway_has_no_value_error() {
    let d = waterway("dnp3", "dnp3", &[]);
    assert_eq!(check(&d, &[]), (Some(0), format!("{DEVICE_LOGIC}\n")));
    let (code, out) = check(&d, &["--warnings"]);
    assert_eq!(code, Some(0));
    let all: Vec<String> = out.lines().map(String::from).collect();
    assert!(all[1..].iter().all(|l| l.starts_with("warn ")), "{out}");
    assert_eq!(found(&all, "yes_no_value").len(), 4, "{out}");
    assert_eq!(found(&all, "outside_register").len(), 5, "{out}");
    std::fs::remove_dir_all(&d).ok();
}

/// The gateway on Modbus: no gate or valve opens, and a boat that sails down reads as one that stands still. The run of the model
/// has the logic of the RTUs in it, or the boat would never come to sail down.
#[test]
fn the_modbus_waterway_cannot_open_a_gate_or_show_a_boat_that_sails_down() {
    let d = waterway("modbus", "modbus", &[]);
    let (code, out) = check(&d, &[]);
    assert_eq!(code, Some(1), "{out}");
    let all: Vec<String> = out.lines().map(String::from).collect();
    assert_eq!(
        found(&all, "yes_no_value"),
        [
            "error rtu-1 lowergate.open",
            "error rtu-1 lowervalve.open",
            "error rtu-2 uppergate.open",
            "error rtu-2 uppervalve.open"
        ]
    );
    assert_eq!(
        found(&all, "outside_register"),
        [
            "error rtu-1 lowersensor.direction",
            "error rtu-1 locksensor.direction",
            "error rtu-1 boat.direction",
            "error rtu-2 uppersensor.direction",
            "error rtu-2 locksensor.direction"
        ]
    );
    assert_eq!(all.len(), 4 + 5 + 1, "{out}");
    assert_eq!(
        all[0],
        "error rtu-1 yes_no_value lowergate.open: expected exactly 0 and 1 on holding-register 40000 (0 to 1000) in \
         rtu-1/config.xml, got 1.007095 or 0.991836 for 1; dnp3-server analog-output 3 can do it"
    );
    let boat = all.iter().find(|l| l.contains(" boat.direction:")).unwrap();
    let (head, tail) = boat.split_once(", got -1 at ").unwrap();
    assert!(
        head.ends_with(
            "a value in the range on input-register 30009 (0 to 1000) in rtu-1/config.xml"
        ),
        "{boat}"
    );
    assert!(
        tail.ends_with(
            " s of the model run, which reads as 0; dnp3-server analog-input 11 can do it"
        ),
        "{boat}"
    );
    // the Studio Sync tab and the MCP tool show the same report
    let r = report(&load(&d), None, false);
    assert!(r.error && r.items.iter().filter(|i| i.severity == "error").count() == 9);
    std::fs::remove_dir_all(&d).ok();
}

const GATE: &str = "<address>40000</address>
                    <max-value>1000</max-value>
                    <min-value>0</min-value>";

/// A register with a count for 0 and one for 1 is no problem: over 0 to 1 the ends, over 0 to 65535 the counts 0 and 1.
#[test]
fn a_register_with_a_count_for_0_and_for_1_is_no_problem() {
    for (max, good) in [
        ("1", true),
        ("65535", true),
        ("0.5", false),
        ("3", true),
        ("7", false),
    ] {
        let to = GATE.replace("1000<", &format!("{max}<"));
        let d = waterway(
            &format!("fits{max}"),
            "modbus",
            &[("rtu-1/config.xml", GATE, &to)],
        );
        let l = lines(&d, false);
        let gate = "error rtu-1 lowergate.open".to_string();
        assert_eq!(
            !found(&l, "yes_no_value").contains(&gate),
            good,
            "0 to {max}: {l:?}"
        );
    }
}

/// Neither 0 nor 1 has a count: both are named. A range that ends below 1 gives its last counts.
#[test]
fn the_nearest_values_are_named() {
    for (min, max, want) in [
        (
            "-600",
            "1800",
            "got 0.009155 or -0.027466 for 0, 0.99794 or 1.034562 for 1;",
        ),
        ("0", "0.5", "got 0.5 or 0.499992 for 1;"),
    ] {
        let to = GATE
            .replace("1000<", &format!("{max}<"))
            .replace(">0<", &format!(">{min}<"));
        let d = waterway(
            &format!("near{max}"),
            "modbus",
            &[("rtu-1/config.xml", GATE, &to)],
        );
        let l = lines(&d, false);
        let gate = l
            .iter()
            .find(|l| l.contains("yes_no_value lowergate"))
            .unwrap();
        assert!(gate.contains(want), "{gate}");
    }
}

/// The point that can do it: DNP3, else a coil of the same server. With none of them the register is an error even when no
/// gateway uses it.
#[test]
fn a_register_that_no_gateway_uses_is_an_error_when_nothing_else_can() {
    let xml = std::fs::read_to_string(format!("{WATERWAY}/rtu-1/config.xml")).unwrap();
    let (a, b) = (xml.find("<dnp3-server>").unwrap(), "</dnp3-server>");
    let dnp3 = &xml[a..xml.find(b).unwrap() + b.len()];
    let d = waterway("alone", "dnp3", &[("rtu-1/config.xml", dnp3, "")]);
    let l = lines(&d, false);
    assert_eq!(
        found(&l, "yes_no_value"),
        ["error rtu-1 lowergate.open", "error rtu-1 lowervalve.open"]
    );
    assert_eq!(found(&l, "outside_register").len(), 3, "{l:?}");
    assert!(l.iter().all(|l| !l.contains("can do it")), "{l:?}");

    let coil = [
        ("rtu-1/config.xml", dnp3, ""),
        (
            "rtu-1/config.xml",
            "<tags>",
            "<tags><external-tag><name>bit</name><io>bit-io</io><type>binary</type></external-tag>",
        ),
        (
            "rtu-1/config.xml",
            "<modbus-server>",
            "<modbus-server><coil><address>7</address><tag>bit</tag></coil>",
        ),
        (
            "rtu-1/config.xml",
            "<output>",
            "<output><binary><id>bit-io</id><name>lowergate.open</name></binary>",
        ),
    ];
    let l = lines(&waterway("coil", "dnp3", &coil), true);
    let gate = l
        .iter()
        .find(|l| l.contains("yes_no_value lowergate"))
        .unwrap();
    assert!(
        gate.starts_with("warn ") && gate.ends_with("; modbus-server coil 7 can do it"),
        "{gate}"
    );
}

/// One line for each register that the gateway reads or writes with another scale, on a range with no model too.
#[test]
fn a_gateway_scale_that_is_not_the_range_of_the_register_is_an_error() {
    let scale = (
        "injects/opc_gateway.json",
        r#""host": "10.1.1.102","#,
        r#""host": "10.1.1.102", "scale": [0, 100],"#,
    );
    let no_model = (
        "waterway-scenario.yaml",
        "        model: ",
        "        no-model: ",
    );
    let l = lines(&waterway("scale", "modbus", &[scale, no_model]), true);
    let got = found(&l, "gateway_scale");
    assert_eq!(
        got.len(),
        8 + 2,
        "the 8 points that rtu-2 reads and the 2 that it writes: {l:?}"
    );
    assert!(got.iter().all(|g| g.starts_with("error rtu-2 ")), "{got:?}");
    let want = "error rtu-2 gateway_scale uppergate.open: expected the same scale on holding-register 40000 (0 to 1000) in \
                rtu-2/config.xml, got 0 to 100 for rtu-2.uppergate.open in injects/opc_gateway.json";
    assert!(l.iter().any(|l| l == want), "{l:?}");
    // the other rules need the model, and the check says so
    assert_eq!(l.len(), got.len() + 1, "{l:?}");
    assert_eq!(
        l[l.len() - 1],
        "info range: no model file for the provider in the range: yes/no inputs, values outside a register and coarse steps are \
         not checked"
    );
}

/// A range that does not start at 0 can miss it, and a step can be coarse for a small value: both only with `--warnings`.
#[test]
fn a_zero_that_reads_back_as_another_value_and_a_coarse_step_are_warnings() {
    let lock = "<address>30001</address>
                    <max-value>1000</max-value>
                    <min-value>0</min-value>";
    let to = |min: &str, max: &str| {
        lock.replace("1000<", &format!("{max}<"))
            .replace(">0<", &format!(">{min}<"))
    };
    let of = |name: &str, to: &str, warnings| {
        let l = lines(
            &waterway(name, "dnp3", &[("rtu-1/config.xml", lock, to)]),
            warnings,
        );
        let l: Vec<String> = l
            .into_iter()
            .filter(|l| l.contains(" lock.height:"))
            .collect();
        l
    };
    let megawatts = to("-600", "1800");
    assert_eq!(of("zero", &megawatts, false), [""; 0]);
    assert_eq!(
        of("zerow", &megawatts, true),
        ["warn rtu-1 zero_value lock.height: expected 0 to read back as 0 on input-register 30001 (-600 to 1800) in \
          rtu-1/config.xml, got -0.027466"]
    );
    // the lock goes from 5 to 15 m: 10 m are 655 steps of 0 to 1000, and 65 of 0 to 10000
    assert_eq!(of("fine", lock, true), [""; 0]);
    assert_eq!(
        of("coarse", &to("0", "10000"), true),
        ["warn rtu-1 coarse_step lock.height: expected 100 steps or more for the values 5 to 15 of the model run on \
          input-register 30001 (0 to 10000) in rtu-1/config.xml, got 66 steps of 0.152590"]
    );
    // 0 is not in 1 to 21: there is nothing to read back
    assert_eq!(of("nozero", &to("1", "21"), true), [""; 0]);
}

/// What the run leaves out is said: the ladder program of a device, a model that does not load. An RTU of another provider is not
/// judged by this model.
#[test]
fn the_check_says_what_it_did_not_look_at() {
    let xml = std::fs::read_to_string(format!("{WATERWAY}/rtu-1/config.xml")).unwrap();
    let (a, b) = (xml.find("<logic>").unwrap(), "</logic>");
    let logic = &xml[a..xml.find(b).unwrap() + b.len()];
    let ladder = [(
        "rtu-1/config.xml",
        logic,
        "<ladder><file>p.yaml</file></ladder>",
    )];
    let l = lines(&waterway("ladder", "modbus", &ladder), false);
    let want =
        "info rtu-1: the model run is without the logic of this device: it runs a ladder program";
    assert!(l.iter().any(|l| l == want), "{l:?}");
    assert_eq!(
        found(&l, "outside_register"),
        [""; 0],
        "no lower gate opens, so no boat comes back"
    );

    let bad = [("injects/waterway.yaml", "version: 1", "version: 9")];
    let l = lines(&waterway("bad", "modbus", &bad), false);
    assert!(
        l.iter()
            .any(|l| l.starts_with("info range: the provider model does not load (")),
        "{l:?}"
    );
    assert!(!l.iter().any(|l| l.starts_with("error")), "{l:?}");

    let sc = "infrastructure: waterway\n        logic: uppergate";
    let other = [
        ("waterway-scenario.yaml", sc, "infrastructure: waterway\n        nologic: uppergate"),
        ("waterway-scenario.yaml", "provider: waterway-provider\n        type: fd-server\n        dnp3:\n        - name: upperwater",
         "provider: other\n        type: fd-server\n        dnp3:\n        - name: upperwater"),
    ];
    let l = lines(&waterway("other", "modbus", &other), false);
    assert!(
        l.iter().any(|l| l.starts_with("error rtu-1 yes_no_value")),
        "{l:?}"
    );
    assert!(!l.iter().any(|l| l.starts_with("error rtu-2")), "{l:?}");
}

/// phenix writes the `config.xml` files at start, so a range directory often has none. A clean check would then hide that nobody
/// looked at the registers. A host with DNP3 alone has none to look at.
#[test]
fn a_modbus_host_with_no_config_is_named() {
    let only_dnp3 = (
        "waterway-scenario.yaml",
        "modbus:\n        - name: upperwater",
        "x:\n        - name: upperwater",
    );
    let d = waterway("noconfig", "modbus", &[only_dnp3]);
    for h in ["rtu-1", "rtu-2"] {
        std::fs::remove_dir_all(d.join(h)).unwrap();
    }
    let want =
        "info rtu-1: no config.xml that Studio can read: the Modbus registers are not checked";
    assert_eq!(lines(&d, false), [DEVICE_LOGIC, want]);
}

/// The limits come from the model of the provider, which refuses the rest. Without it, the registers of the device say what an
/// operator could send, and an on/off point that writes the tag takes 0 and 1 only.
#[test]
fn a_tag_takes_what_the_model_says_and_without_it_what_the_points_carry() {
    use ferrofire::model::Kind;
    use ferrofire::studio::range_values::{sendable, Takes};
    let takes = |name: &str, edits: &[(&str, &str, &str)], host: &str| {
        let d = waterway(name, "modbus", edits);
        let r = load(&d);
        std::fs::remove_dir_all(&d).ok();
        let n = r.nodes.iter().find(|n| n.host == host).unwrap();
        let got = |(t, (s, from)): (String, Takes)| (t, s.kind, s.min, s.max, from);
        sendable(&r, n).into_iter().map(got).collect::<Vec<_>>()
    };
    let no_model = (
        "waterway-scenario.yaml",
        "        model: /phenix/topologies/waterway-arm64/injects/waterway.yaml\n",
        "",
    );
    let gate = |kind, max, from| ("lowergate.open".to_string(), kind, 0.0, max, from);
    let valve = |kind, max, from| ("lowervalve.open".to_string(), kind, 0.0, max, from);

    let model = takes("limits-model", &[], "rtu-1");
    assert_eq!(model.len(), 2);
    assert!(
        model.iter().all(|t| (t.1, t.4) == (Kind::Binary, "model")),
        "{model:?}"
    );
    // the provider takes the outputs of both devices, the gateway has no provider
    let all = takes("limits-provider", &[], "waterway-provider");
    assert_eq!(all.len(), 4, "{all:?}");
    let gateway = takes("limits-gateway", &[], "opc");
    assert_eq!(gateway, []);
    // an output that only the provider computes takes no write: the model says so, and without it nobody does
    let height = (
        "rtu-1/config.xml",
        "<output>",
        "<output><analog><id>h</id><name>lock.height</name></analog>",
    );
    assert_eq!(takes("limits-noinput", &[height], "rtu-1").len(), 2);
    let any = &takes("limits-unknown", &[no_model, height], "rtu-1")[0];
    assert_eq!(
        (any.0.as_str(), any.3, any.4),
        ("lock.height", f64::INFINITY, "")
    );

    let device = takes("limits-device", &[no_model], "rtu-1");
    assert_eq!(
        device,
        [
            gate(Kind::Analog, 1000.0, "device"),
            valve(Kind::Analog, 1000.0, "device")
        ]
    );
    // a second register over the same tag widens the range, and a coil makes it a yes/no tag
    let register = (
        "rtu-1/config.xml",
        "<modbus-server>",
        "<modbus-server><holding-register><address>9</address><max-value>-5</max-value><min-value>2000</min-value><tag>var_rtu-1_O40000</tag></holding-register><coil><address>7</address><tag>var_rtu-1_O40001</tag></coil>",
    );
    // of two devices that write one tag, only what both let through may go, from both and from the provider
    let both = (
        "rtu-2/config.xml",
        "<output>",
        "<output><analog><id>x</id><name>lowergate.open</name></analog>",
    );
    let narrow = (
        "rtu-2/config.xml",
        "<modbus-server>",
        "<modbus-server><holding-register><address>9</address><max-value>5</max-value><min-value>-7</min-value><tag>var_x</tag></holding-register>",
    );
    let named = (
        "rtu-2/config.xml",
        "<tags>",
        "<tags><external-tag><name>var_x</name><io>x</io><type>analog</type></external-tag>",
    );
    for host in ["rtu-1", "rtu-2", "waterway-provider"] {
        let got = takes("limits-both", &[no_model, both, named, narrow], host);
        assert!(
            got.contains(&gate(Kind::Analog, 5.0, "device")),
            "{host}: {got:?}"
        );
        let loose = takes("limits-loose", &[no_model, both], host);
        assert!(
            loose.contains(&gate(Kind::Analog, 1000.0, "device")),
            "{host}: {loose:?}"
        );
    }
    let more = takes("limits-more", &[no_model, register], "rtu-1");
    assert_eq!((more[0].2, more[0].3), (-5.0, 2000.0), "{more:?}");
    assert_eq!(more[1].1, Kind::Binary, "{more:?}");
}
