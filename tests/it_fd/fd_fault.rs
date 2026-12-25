//! A field device's Modbus holding register or DNP3 analog output mapped to a device block's `<id>.fault` tag: a client
//! writes a mode, the device forwards it over the bennu write path to a real `ferrofire run` provider, and the block's
//! output follows. All on 127.0.0.1. `sens.fault` is published (an `output` block on the sensor's `fault` port), so a read
//! is the provider's value. `valve.fault` is not, so a read is the device's own copy of the last write.

use crate::common;

use common::dnp3::Master;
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
  - {id: sf, type: output, params: {tag: sens.fault}}
wires:
  - {from: sens.fault, to: sf.in}
  - {from: u.out, to: sens.in}
  - {from: sens.out, to: y.in}
  - {from: c.out, to: valve.cmd}
  - {from: valve.position, to: pos.in}
";

/// Holding registers 0 and 1 write `sens.fault` (0..4) and `valve.fault` (0..3); input registers 0 and 1 read `y` (0..10) and `pos` (0..1).
/// DNP3 analog outputs 0 and 1 are the same two tags.
fn config(modbus: u16, dnp3: u16, prov: u16, publish: &str, log: &str) -> String {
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
        </modbus-server>\
        <dnp3-server><endpoint>tcp://127.0.0.1:{dnp3}</endpoint><address>10</address><event-logging>{log}.dnp3</event-logging>\
        <analog-output><address>0</address><tag>sf</tag><sgvar>Group40Var3</sgvar></analog-output>\
        <analog-output><address>1</address><tag>vf</tag><sgvar>Group40Var3</sgvar></analog-output>\
        </dnp3-server></comms>\
        <input><endpoint>{publish}</endpoint><analog><id>I0</id><name>meas</name></analog><analog><id>I1</id><name>posn</name></analog>\
        <analog><id>I2</id><name>sens.fault</name></analog></input>\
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

/// Direct operate of analog output `point` with a float32, status 0.
async fn operate(m: &mut Master, point: u8, mode: f32) {
    let mut ao = vec![41, 3, 0x17, 1, point];
    ao.extend_from_slice(&mode.to_le_bytes());
    ao.push(0);
    let r = m.request(5, &ao).await.unwrap();
    assert_eq!(r.last(), Some(&0), "operate refused: {r:02x?}");
}

/// The status (g40v3) of analog outputs 0 and 1.
async fn status(m: &mut Master) -> [f32; 2] {
    let r = m.request(1, &[40, 3, 6]).await.unwrap();
    assert_eq!(r[4..9], [40, 3, 0, 0, 1], "g40v3, points 0..=1: {r:02x?}");
    [10, 15].map(|i| f32::from_le_bytes(r[i..i + 4].try_into().unwrap()))
}

async fn until(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    let t = Instant::now();
    while !ok().await {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_fault_write_reaches_the_block_and_a_published_fault_tag_reads_back() {
    let dir = std::env::temp_dir().join(format!("ff-fdfault-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("m.yaml");
    std::fs::write(&model, MODEL).unwrap();
    let (modbus, dnp3, prov, udp) = (free_port(), free_port(), free_port(), free_port());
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
            dnp3,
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

    // DNP3 analog outputs reach the provider the same way
    let mut m = Master::connect(dnp3).await;
    operate(&mut m, 0, 2.0).await;
    until("sensor fail_high over DNP3", async || {
        near(read(modbus, 4, 0, 10.0).await, 9.0)
    })
    .await;
    operate(&mut m, 1, 3.0).await;
    until("valve fail_max over DNP3", async || {
        near(read(modbus, 4, 1, 1.0).await, 1.0)
    })
    .await;

    // another client writes both modes at the provider: only the published tag's read-back follows
    let server = format!("tcp://127.0.0.1:{prov}");
    let other = Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["probe", "--server", &server, "--timeout-ms", "5000"])
        .args(["write", "sens.fault=3", "valve.fault=2", "--confirm"])
        .status()
        .unwrap();
    assert!(other.success());
    until("valve fail_min", async || {
        read(modbus, 4, 1, 1.0).await < 0.01
    })
    .await;
    until("sens.fault read back over Modbus", async || {
        near(read(modbus, 3, 0, 4.0).await, 3.0)
    })
    .await;
    // sens: the provider's 3. valve: the device's own 3, not the provider's 2
    until("sens.fault read back over DNP3", async || {
        status(&mut m).await == [3.0, 3.0]
    })
    .await;
    assert!(
        near(read(modbus, 3, 1, 3.0).await, 3.0),
        "unpublished: the device's own copy"
    );

    stop.cancel();
    dev.join().unwrap().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
