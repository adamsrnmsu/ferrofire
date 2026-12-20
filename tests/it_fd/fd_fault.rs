//! A field device's Modbus holding register mapped to a device block's `<id>.fault` tag: a Modbus client writes a mode, the
//! device forwards it over the bennu write path to a real `ferrofire run` provider, and the block's output follows. All on
//! 127.0.0.1. The fault tag is not in QUERY and so not published: read back over Modbus is the device's own copy of the write.

use crate::common;

use common::modbus::{ask, free_port, good};
use ferrofire::fd::config::{Config, Opts};
use ferrofire::fd::proto;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const MODEL: &str = "version: 2
dt: 0.05
blocks:
  - {id: u, type: input, params: {tag: u, default: 5, min: 0, max: 10}}
  - {id: c, type: input, params: {tag: c, default: 0.5, min: 0, max: 1}}
  - {id: sens, type: sensor, params: {min: 1, max: 9}}
  - {id: valve, type: actuator, params: {min: 0, max: 1, stroke_s: 0.2}}
  - {id: y, type: output, params: {tag: meas}}
  - {id: pos, type: output, params: {tag: posn}}
wires:
  - {from: u.out, to: sens.in}
  - {from: sens.out, to: y.in}
  - {from: c.out, to: valve.cmd}
  - {from: valve.position, to: pos.in}
";

/// Holding registers 0 and 1 write `sens.fault` (0..4) and `valve.fault` (0..3); input registers 0 and 1 read `y` (0..10) and `pos` (0..1).
fn config(modbus: u16, prov: u16, publish: &str, log: &str) -> String {
    format!(
        "<SCEPTRE><field-device><name>d</name><cycle-time>20</cycle-time><tags>\
        <external-tag><name>sf</name><io>O0</io><type>analog</type></external-tag>\
        <external-tag><name>vf</name><io>O1</io><type>analog</type></external-tag>\
        <external-tag><name>y</name><io>I0</io><type>analog</type></external-tag>\
        <external-tag><name>pos</name><io>I1</io><type>analog</type></external-tag></tags>\
        <comms><modbus-server><endpoint>tcp://127.0.0.1:{modbus}</endpoint><event-logging>{log}</event-logging>\
        <holding-register><address>0</address><min-value>0</min-value><max-value>4</max-value><tag>sf</tag></holding-register>\
        <holding-register><address>1</address><min-value>0</min-value><max-value>3</max-value><tag>vf</tag></holding-register>\
        <input-register><address>0</address><min-value>0</min-value><max-value>10</max-value><tag>y</tag></input-register>\
        <input-register><address>1</address><min-value>0</min-value><max-value>1</max-value><tag>pos</tag></input-register>\
        </modbus-server></comms>\
        <input><endpoint>{publish}</endpoint><analog><id>I0</id><name>meas</name></analog><analog><id>I1</id><name>posn</name></analog></input>\
        <output><endpoint>tcp://127.0.0.1:{prov}</endpoint>\
        <analog><id>O0</id><name>sens.fault</name></analog><analog><id>O1</id><name>valve.fault</name></analog></output>\
        </field-device></SCEPTRE>"
    )
}

/// A register's value scaled back over `0..=max`.
async fn read(port: u16, func: u8, addr: u8, max: f64) -> f64 {
    let r = ask(port, &good(1, &[func, 0, addr, 0, 1])).await;
    f64::from(u16::from_be_bytes([r[9], r[10]])) / 65535.0 * max
}

async fn write(port: u16, addr: u8, mode: f64, max: f64) {
    let raw = (mode / max * 65535.0).round() as u16;
    let r = ask(port, &good(2, &[6, 0, addr, (raw >> 8) as u8, raw as u8])).await;
    assert_eq!(r[7], 6, "write refused: {r:?}");
}

async fn until(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    let t = Instant::now();
    while !ok().await {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn modbus_write_to_a_fault_register_reaches_the_provider_and_the_block() {
    let dir = std::env::temp_dir().join(format!("ff-fdfault-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("m.yaml");
    std::fs::write(&model, MODEL).unwrap();
    let (modbus, prov, udp) = (free_port(), free_port(), free_port());
    let publish = format!("udp://127.0.0.1:{udp}");
    let _provider = Kill(
        Command::new(env!("CARGO_BIN_EXE_ferrofire"))
            .args(["run", model.to_str().unwrap(), "--server"])
            .arg(format!("tcp://127.0.0.1:{prov}"))
            .args(["--publish", &publish, "--rate", "0.05"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let cfg = Config::parse(
        &config(
            modbus,
            prov,
            &publish,
            &dir.join("modbus.log").display().to_string(),
        ),
        proto::REGISTRY,
        &Opts::default(),
    )
    .unwrap();
    let stop = CancellationToken::new();
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false)
    });
    let near = |a: f64, b: f64| (a - b).abs() < 0.01 * b.max(1.0);

    // healthy: the sensor passes u = 5 through, the valve holds its 0.5 command
    until("sensor ok at 5", async || {
        near(read(modbus, 4, 0, 10.0).await, 5.0)
    })
    .await;
    until("valve at 0.5", async || {
        near(read(modbus, 4, 1, 1.0).await, 0.5)
    })
    .await;

    // fail_high (2): the sensor reads its max, 9
    write(modbus, 0, 2.0, 4.0).await;
    until("sensor fail_high reads max", async || {
        near(read(modbus, 4, 0, 10.0).await, 9.0)
    })
    .await;
    assert!(
        near(read(modbus, 3, 0, 4.0).await, 2.0),
        "the device's own copy of the write"
    );
    // fail_low (3): min, 1
    write(modbus, 0, 3.0, 4.0).await;
    until("sensor fail_low reads min", async || {
        near(read(modbus, 4, 0, 10.0).await, 1.0)
    })
    .await;
    // back to ok
    write(modbus, 0, 0.0, 4.0).await;
    until("sensor ok again", async || {
        near(read(modbus, 4, 0, 10.0).await, 5.0)
    })
    .await;

    // the actuator: fail_max (3) drives the valve to 1 though its command is 0.5; fail_min (2) to 0
    write(modbus, 1, 3.0, 3.0).await;
    until("valve fail_max", async || {
        near(read(modbus, 4, 1, 1.0).await, 1.0)
    })
    .await;
    write(modbus, 1, 2.0, 3.0).await;
    until("valve fail_min", async || {
        read(modbus, 4, 1, 1.0).await < 0.01
    })
    .await;

    stop.cancel();
    dev.join().unwrap().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
