//! The field device bridging a LabJack T4 (docs/hil.md part 1), against a fake T4 on 127.0.0.1: 32-bit float points, fast scans,
//! both directions, and the shipped example config against a running `ferrofire run`. No test here opens any other address.

use crate::common;

use common::clients::*;
use common::fake_labjack::FakeT4;
use ferrofire::fd::config::{Config, Opts};
use ferrofire::fd::proto::REGISTRY;
use ferrofire::model::Value::{Analog, Binary};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const MS: fn(u64) -> Duration = Duration::from_millis;

/// A FEP of the T4's pins, polling every 20 ms with a 10 ms cycle (the cycle is also how often changes go down).
fn t4_xml(port: u16, scan: &str) -> String {
    format!(
        r#"<SCEPTRE><field-device><name>t4</name><cycle-time>10</cycle-time>
<comms><modbus-client><mode>fep</mode>
 <modbus-connection><endpoint>tcp://127.0.0.1:{port}</endpoint><unit-id>1</unit-id><scan-rate>{scan}</scan-rate><status-tag>t4_up</status-tag>
  <input-register><address>0</address><type>f32</type><tag>ain0</tag></input-register>
  <holding-register><address>1000</address><type>f32</type><tag>dac0</tag></holding-register>
  <holding-register><address>1002</address><type>f32</type><word-order>big</word-order><tag>dac1</tag></holding-register>
  <holding-register><address>2004</address><type>binary</type><tag>fio4</tag></holding-register>
  <holding-register><address>2006</address><type>binary</type><tag>fio6</tag></holding-register>
 </modbus-connection>
</modbus-client></comms></field-device></SCEPTRE>"#
    )
}

/// `within` is 3 scans: `until` allows three times that for a loaded host, and a passing step returns at once.
const THREE_SCANS: Duration = Duration::from_millis(60);

#[tokio::test(flavor = "multi_thread")]
async fn fep_reads_and_writes_t4_floats() {
    let t4 = FakeT4::start();
    let fd = device(&t4_xml(t4.port(), "0.02"));
    let s = &fd.store;
    until("the session up", THREE_SCANS, || {
        s.get_bool("t4_up") == Some(true)
    })
    .await;
    // nothing is written until something changes locally: a polled value is never written back
    t4.set_ain(0, 2.5);
    until("AIN0 as tag ain0", THREE_SCANS, || {
        s.get_f64("ain0") == Some(2.5)
    })
    .await;
    t4.set_fio(6, true);
    until("FIO6 as tag fio6", THREE_SCANS, || {
        s.get_bool("fio6") == Some(true)
    })
    .await;
    assert_eq!(t4.writes(), 0, "inputs are never written back");
    s.write("dac0", Analog(1.25)).unwrap();
    until("tag dac0 on DAC0", THREE_SCANS, || t4.dac(0) == 1.25).await;
    s.write("fio4", Binary(true)).unwrap();
    until("tag fio4 on FIO4", THREE_SCANS, || t4.fio_out(4)).await;
    s.write("dac1", Analog(3.3)).unwrap();
    until("tag dac1 on DAC1", THREE_SCANS, || {
        t4.dac(1) == f64::from(3.3f32)
    })
    .await;
    assert_eq!(t4.dac(0), 1.25, "the other DAC is as it was");
    s.write("fio4", Binary(false)).unwrap();
    until("FIO4 low again", THREE_SCANS, || !t4.fio_out(4)).await;
    // the tag keeps what was asked for, while the device holds the float32
    assert_eq!(s.get_f64("dac1"), Some(3.3));
    // and the value read back from the device does not replace it
    tokio::time::sleep(MS(100)).await;
    assert_eq!(s.get_f64("dac1"), Some(3.3));
}

#[tokio::test(flavor = "multi_thread")]
async fn little_word_order_reaches_the_wire_both_ways() {
    let t4 = FakeT4::start();
    let xml = t4_xml(t4.port(), "0.02")
        .replace(
            "<type>f32</type><tag>ain0",
            "<type>f32</type><word-order>little</word-order><tag>ain0",
        )
        .replace(
            "<type>f32</type><tag>dac0",
            "<type>f32</type><word-order>little</word-order><tag>dac0",
        );
    let fd = device(&xml);
    let s = &fd.store;
    until("the session up", THREE_SCANS, || {
        s.get_bool("t4_up") == Some(true)
    })
    .await;
    // 2.5 is 0x4020_0000: the low word first puts 0x0000 at AIN0 and 0x4020 after it
    t4.set_raw(0, 0x0000);
    t4.set_raw(1, 0x4020);
    until("AIN0 read low word first", THREE_SCANS, || {
        s.get_f64("ain0") == Some(2.5)
    })
    .await;
    // 1.25 is 0x3FA0_0000
    s.write("dac0", Analog(1.25)).unwrap();
    until("DAC0 written low word first", THREE_SCANS, || {
        t4.raw(1001) == 0x3FA0
    })
    .await;
    assert_eq!(t4.raw(1000), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_32_bit_point_is_one_read_and_one_write_of_two_registers() {
    let t4 = FakeT4::start();
    let fd = device(&t4_xml(t4.port(), "0.02"));
    let s = &fd.store;
    until("the session up", THREE_SCANS, || {
        s.get_bool("t4_up") == Some(true)
    })
    .await;
    let before = t4.writes();
    s.write("dac0", Analog(0.5)).unwrap();
    until("DAC0", THREE_SCANS, || t4.dac(0) == 0.5).await;
    assert_eq!(t4.writes() - before, 1, "two registers, one FC16");
    // a value a float32 cannot hold is refused once, not written: the device keeps 0.5
    s.write("dac0", Analog(f64::INFINITY)).unwrap();
    tokio::time::sleep(MS(150)).await;
    assert_eq!(t4.dac(0), 0.5);
    assert_eq!(t4.writes() - before, 1);
}

#[test]
fn scan_rate_floor() {
    let parse = |scan: &str| Config::parse(&t4_xml(1, scan), REGISTRY, &Opts::default());
    for bad in ["0.005", "0.0099", "0"] {
        let e = parse(bad)
            .err()
            .unwrap_or_else(|| panic!("{bad} parsed"))
            .to_string();
        assert!(e.contains("0.01") && e.contains(bad), "{e}");
    }
    assert!(parse("0.01").is_ok(), "0.01 s is the floor itself");
    assert!(parse("0.02").is_ok());
    // a config without <type> is as it was
    let old = t4_xml(1, "0.02").replace("<type>f32</type>", "");
    assert!(Config::parse(&old, REGISTRY, &Opts::default()).is_ok());
}

/// `ferrofire run` of a model with the two tags of the SOAP rig, stopped on drop.
struct Sim(Child);

impl Drop for Sim {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const MODEL: &str = "version: 1
dt: 0.05
inputs:
  branch-1_243-244.active: {type: binary, default: true}
  generator-1_bus-243.mw: {type: analog, default: 0, min: 0, max: 100}
outputs:
  generator-1_bus-243.mw: {type: analog}
  branch-1_243-244.active: {type: binary}
";

#[tokio::test(flavor = "multi_thread")]
async fn soap_example_bridges_both_ways() {
    let (rep, udp) = (free_port(), free_port());
    let model = std::env::temp_dir().join(format!("hil-fd-{}.yaml", std::process::id()));
    std::fs::write(&model, MODEL).unwrap();
    let sim = Sim(Command::new(BIN)
        .args(["run", model.to_str().unwrap()])
        .args(["--server", &format!("tcp://127.0.0.1:{rep}")])
        .args(["--publish", &format!("udp://*;127.0.0.1:{udp}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    let t4 = FakeT4::start();
    t4.set_fio(6, true);
    t4.set_ain(0, 2.0); // 2 V of 5 is 40 of 100
    let example = include_str!("../examples/hil/soap-labjack-t4.xml");
    assert_eq!(
        example.matches("tcp://T4_IP_PLACEHOLDER:502").count(),
        1,
        "the example names one placeholder endpoint"
    );
    let xml = example
        .replace(
            "tcp://T4_IP_PLACEHOLDER:502",
            &format!("tcp://127.0.0.1:{}", t4.port()),
        )
        .replace("tcp://172.16.1.2:5555", &format!("tcp://127.0.0.1:{rep}"))
        .replace("udp://239.0.0.1:40000", &format!("udp://127.0.0.1:{udp}"));
    assert!(
        !xml.contains("tcp://T4_IP_PLACEHOLDER"),
        "the example names one placeholder endpoint"
    );
    let _fd = device(&xml);
    // the model's own value, read over its REP until it is what is wanted (the field device's tags follow the ACK of a write, the
    // model applies it at its next step)
    let model_has = |tag: &'static str, want: &'static [&'static str]| async move {
        for _ in 0..400 {
            let got = String::from_utf8(command(rep, &format!("READ={tag}")).await).unwrap();
            if want.iter().any(|w| got.starts_with(w)) {
                return got;
            }
            tokio::time::sleep(MS(25)).await;
        }
        panic!("{tag} never became one of {want:?}");
    };
    let five = Duration::from_secs(5);
    // AIN0 = 2 V reaches the model as mw 40 and, published back, DAC0 = 40 * 5 / 100 = 2 V; the branch is closed (FIO6 high)
    model_has("generator-1_bus-243.mw", &["ACK=40"]).await;
    until("DAC0 at 2.0 V", five, || t4.dac(0) == 2.0).await;
    until("FIO4 high", five, || t4.fio_out(4)).await;
    // FIO6 low opens the branch in the model, and FIO4 follows it back out
    t4.set_fio(6, false);
    model_has("branch-1_243-244.active", &["ACK=0", "ACK=false"]).await;
    until("FIO4 low", five, || !t4.fio_out(4)).await;
    // AIN0 at 4 V is mw 80, so DAC0 goes to 4.0 V
    t4.set_ain(0, 4.0);
    until("DAC0 at 4.0 V", five, || t4.dac(0) == 4.0).await;
    drop(sim);
    let _ = std::fs::remove_file(model);
}

/// A T4 that never answers must not move the model: the example's logic holds the model's own values while `t4_up` is 0.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_t4_leaves_the_model_alone() {
    let (rep, udp) = (free_port(), free_port());
    let model = std::env::temp_dir().join(format!("hil-fd-dead-{}.yaml", std::process::id()));
    std::fs::write(&model, MODEL.replace("default: 0,", "default: 50,")).unwrap();
    let sim = Sim(Command::new(BIN)
        .args(["run", model.to_str().unwrap()])
        .args(["--server", &format!("tcp://127.0.0.1:{rep}")])
        .args(["--publish", &format!("udp://*;127.0.0.1:{udp}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    let dead = free_port(); // nothing listens here
    let xml = include_str!("../examples/hil/soap-labjack-t4.xml")
        .replace(
            "tcp://T4_IP_PLACEHOLDER:502",
            &format!("tcp://127.0.0.1:{dead}"),
        )
        .replace("tcp://172.16.1.2:5555", &format!("tcp://127.0.0.1:{rep}"))
        .replace("udp://239.0.0.1:40000", &format!("udp://127.0.0.1:{udp}"));
    let _fd = device(&xml);
    tokio::time::sleep(Duration::from_secs(2)).await;
    for (tag, want) in [
        ("generator-1_bus-243.mw", &["ACK=50"][..]),
        ("branch-1_243-244.active", &["ACK=1", "ACK=true"]),
    ] {
        let got = String::from_utf8(command(rep, &format!("READ={tag}")).await).unwrap();
        assert!(
            want.iter().any(|w| got.starts_with(w)),
            "{tag} moved to {got} with the T4 down"
        );
    }
    drop(sim);
    let _ = std::fs::remove_file(model);
}

// ---- delay, measured (make no claims in CI: `make test-one T=hil_fd ARGS="-- --ignored --nocapture"`) -------------------------

const TAGS: &str = "branch-1_243-244.active,generator-1_bus-243.mw";

/// The simulation publishing every 0.1 s to two receivers: `watch` (the test) and `fd` (the field device).
fn publishing_sim(rep: u16, watch: u16, fd: u16) -> (Sim, std::path::PathBuf) {
    let model = std::env::temp_dir().join(format!("hil-fd-m-{}.yaml", std::process::id()));
    std::fs::write(&model, MODEL).unwrap();
    let sim = Sim(Command::new(BIN)
        .args(["run", model.to_str().unwrap(), "--rate", "0.1"])
        .args(["--server", &format!("tcp://127.0.0.1:{rep}")])
        .args([
            "--publish-tags",
            &format!("udp://*;127.0.0.1:{watch}={TAGS}"),
        ])
        .args(["--publish-tags", &format!("udp://*;127.0.0.1:{fd}={TAGS}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    (sim, model)
}

/// The latest published value of the model's `mw` (and when it arrived), seen on UDP port `port`.
fn watch_mw(port: u16) -> std::sync::Arc<std::sync::Mutex<(std::time::Instant, f64)>> {
    let seen = std::sync::Arc::new(std::sync::Mutex::new((std::time::Instant::now(), f64::NAN)));
    let (s, sock) = (
        seen.clone(),
        std::net::UdpSocket::bind(("127.0.0.1", port)).unwrap(),
    );
    std::thread::spawn(move || {
        let mut buf = [0u8; 2000];
        while let Ok(n) = sock.recv(&mut buf) {
            let Some((_, body)) = ferrofire::bennu::unframe(&buf[..n]) else {
                continue;
            };
            let body = String::from_utf8_lossy(body);
            let mw = body
                .split(',')
                .find_map(|kv| kv.strip_prefix("generator-1_bus-243.mw:"))
                .and_then(|v| v.trim_end_matches('\0').parse::<f64>().ok());
            if let Some(mw) = mw {
                *s.lock().unwrap() = (std::time::Instant::now(), mw);
            }
        }
    });
    seen
}

/// Print `what`: n, p50, p99, max in ms.
fn report(what: &str, mut ms: Vec<f64>) {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |q: f64| ms[((ms.len() as f64 * q).ceil() as usize).clamp(1, ms.len()) - 1];
    println!(
        "{what}: n={} p50={:.1} ms p99={:.1} ms max={:.1} ms",
        ms.len(),
        at(0.5),
        at(0.99),
        ms[ms.len() - 1]
    );
}

/// 300 changes of AIN0 (1 V and 4 V alternating, at random phases of the publish period): the time until the model's published
/// `generator-1_bus-243.mw` shows it (20 or 80), through the shipped example config at its 20 ms scan.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement: prints the delay, asserts only that every sample arrived"]
async fn measure_device_input_to_published_value() {
    let (rep, watch, fd_udp) = (free_port(), free_port(), free_port());
    let (sim, model) = publishing_sim(rep, watch, fd_udp);
    let seen = watch_mw(watch);
    let t4 = FakeT4::start();
    t4.set_fio(6, true);
    t4.set_ain(0, 1.0);
    let xml = include_str!("../examples/hil/soap-labjack-t4.xml")
        .replace(
            "tcp://T4_IP_PLACEHOLDER:502",
            &format!("tcp://127.0.0.1:{}", t4.port()),
        )
        .replace("tcp://172.16.1.2:5555", &format!("tcp://127.0.0.1:{rep}"))
        .replace(
            "udp://239.0.0.1:40000",
            &format!("udp://127.0.0.1:{fd_udp}"),
        );
    let _fd = device(&xml);
    let wait = |want: f64| {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (at, mw) = *seen.lock().unwrap();
            if mw == want {
                return Some(at);
            }
            assert!(std::time::Instant::now() < end, "mw never became {want}");
            std::thread::sleep(MS(1));
        }
    };
    wait(20.0);
    let mut ms = vec![];
    for i in 0..300u64 {
        // a pseudo-random pause so the change lands at every phase of the 0.1 s publish
        tokio::time::sleep(MS(70 + (i * 37) % 97)).await;
        let (volts, want) = if i % 2 == 0 { (4.0, 80.0) } else { (1.0, 20.0) };
        let t0 = std::time::Instant::now();
        t4.set_ain(0, volts);
        let at = tokio::task::block_in_place(|| wait(want)).unwrap();
        ms.push(at.duration_since(t0).as_secs_f64() * 1e3);
    }
    report("device input to the model's published value", ms);
    drop(sim);
    let _ = std::fs::remove_file(model);
}

/// 300 `WRITE`s of `mw` to the model's REP (20 and 80 alternating): the time until DAC0 holds the scaled value (1 or 4 V), the
/// field device only mapping the published value to the DAC.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement: prints the delay, asserts only that every sample arrived"]
async fn measure_model_write_to_device_output() {
    let (rep, watch, fd_udp) = (free_port(), free_port(), free_port());
    let (sim, model) = publishing_sim(rep, watch, fd_udp);
    let _seen = watch_mw(watch);
    let t4 = FakeT4::start();
    let xml = include_str!("../examples/hil/soap-labjack-t4.xml")
        .replace(
            "tcp://T4_IP_PLACEHOLDER:502",
            &format!("tcp://127.0.0.1:{}", t4.port()),
        )
        .replace("tcp://172.16.1.2:5555", &format!("tcp://127.0.0.1:{rep}"))
        .replace(
            "udp://239.0.0.1:40000",
            &format!("udp://127.0.0.1:{fd_udp}"),
        )
        .replace(
            "      branch_to_sim = t4_up * fio6 + (1 - t4_up) * branch_to_sim\n      mw_to_sim = t4_up * ain0 * 20 + (1 - t4_up) * mw_to_sim\n",
            "",
        );
    let _fd = device(&xml);
    let mut ms = vec![];
    for i in 0..300u64 {
        tokio::time::sleep(MS(70 + (i * 37) % 97)).await;
        let (mw, volts) = if i % 2 == 0 { (80, 4.0) } else { (20, 1.0) };
        let t0 = std::time::Instant::now();
        let r = command(rep, &format!("WRITE=generator-1_bus-243.mw:{mw}.000000")).await;
        assert_eq!(r, b"ACK=\0");
        let end = t0 + Duration::from_secs(5);
        while t4.dac(0) != volts {
            assert!(std::time::Instant::now() < end, "DAC0 never became {volts}");
            tokio::time::sleep(MS(1)).await;
        }
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    report("model write to device output", ms);
    drop(sim);
    let _ = std::fs::remove_file(model);
}
