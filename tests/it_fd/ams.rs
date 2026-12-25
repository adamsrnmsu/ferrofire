//! A SEL AMS in the model's `hardware:` list (ferrofire-ijx) against a simulated peer on a pty that records every byte.
//! No real AMS was used: nothing here shows what one accepts.
#![cfg(feature = "proto-serial")]

use ferrofire::hw;
use ferrofire::model::diagram::{block_ports, parse, Dir};
use ferrofire::model::{Model, Value};
#[cfg(feature = "studio")]
use ferrofire::studio::run::hardware_check;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt, WriteHalf};
use tokio_serial::{SerialPort, SerialStream};

const MS: fn(u64) -> Duration = Duration::from_millis;

/// `DEFAULT_STATE` of Siren's `sel_ams.py` between `AT` and `ET`.
const SETUP: [&str; 37] = [
    "AT",
    "NT",
    "FS01",
    "SN01",
    "TTFFFFFFFE",
    "AS10000000000003C",
    "AS20000000009603C",
    "AS30000000004B03C",
    "AS40000000000003C",
    "AS50000000009603C",
    "AS60000000004B03C",
    "AS70000000000003C",
    "AS80000000000003C",
    "AS90000000000003C",
    "ASA0000000000003C",
    "ASB0000000000003C",
    "ASC0000000000003C",
    "MC1",
    "RS048D",
    "RI0000",
    "OC000",
    "FI100",
    "IT100",
    "FI200",
    "IT200",
    "FI300",
    "IT300",
    "FI400",
    "IT400",
    "FI500",
    "IT500",
    "FI600",
    "IT600",
    "NS0101010101010101",
    "ET",
    // the first values of `yaml`'s two channels
    "AN01117C7BE3109603C",
    "AN015000001F400003C",
];

fn lines(l: &[&str]) -> String {
    l.iter().map(|l| format!("{l}\r\n")).collect()
}

/// Magnitude 0 on all 12 channels, then `AT`.
fn zero() -> String {
    let z: String = "123456789ABC"
        .chars()
        .map(|c| format!("AN01{c}0000000000003C\r\n"))
        .collect();
    z + "AT\r\n"
}

/// The AMS end of the line. `_held` keeps the pty alive while the device's port is closed.
struct Peer {
    path: String,
    got: Arc<Mutex<Vec<u8>>>,
    tx: WriteHalf<SerialStream>,
    reader: tokio::task::JoinHandle<()>,
    _held: SerialStream,
}

impl Peer {
    fn new() -> Peer {
        let (master, held) = SerialStream::pair().expect("pty pair");
        let path = held.name().expect("pty name");
        let got = Arc::new(Mutex::new(vec![]));
        let (mut rx, tx) = tokio::io::split(master);
        let log = got.clone();
        let reader = tokio::spawn(async move {
            let mut b = [0u8; 512];
            while let Ok(n @ 1..) = rx.read(&mut b).await {
                log.lock().unwrap().extend_from_slice(&b[..n]);
            }
        });
        Peer {
            path,
            got,
            tx,
            reader,
            _held: held,
        }
    }

    fn text(&self) -> String {
        String::from_utf8(self.got.lock().unwrap().clone()).unwrap()
    }

    async fn say(&mut self, s: &str) {
        self.tx.write_all(s.as_bytes()).await.unwrap();
    }

    /// Everything received, once it is `want` (or what there is after 5 s), and nothing more for 100 ms.
    fn expect(&self, want: &str) {
        let end = Instant::now() + MS(5000);
        while self.text().len() < want.len() && Instant::now() < end {
            std::thread::sleep(MS(5));
        }
        std::thread::sleep(MS(100));
        assert_eq!(self.text(), want);
    }
}

/// Channel 1 from the inputs `u` and `a` (the README's values at first), channel 5 from `v` and `f`.
fn yaml(path: &str) -> String {
    format!(
        "version: 1
dt: 0.05
inputs:
  u: {{type: analog, default: 398966321}}
  a: {{type: analog, default: 240}}
  v: {{type: analog, default: 0.25}}
  f: {{type: analog, default: 60}}
hardware:
  - name: src
    endpoint: {path}
    period_ms: 10
    ams:
      channels:
        1: {{scale: 1, max: 400000000, mag: 'sqrt(u) * sqrt(u)', ang: a}}
        5: {{scale: 1000, max: 0.5, mag: 'v * 2', freq: f}}
"
    )
}

fn model(path: &str) -> Model {
    Model::load(&yaml(path)).unwrap()
}

fn write(m: &mut Model, tag: &str, x: f64) {
    assert!(m.apply_writes(&[(tag.into(), Value::Analog(x))]).is_empty());
    m.step(0.05);
}

/// An enabled model that has sent the setup and its first values.
fn running(peer: &Peer) -> (Model, String) {
    let mut m = model(&peer.path);
    m.step(0.05);
    m.enable_hardware();
    m.step(0.05);
    let sent = lines(&SETUP);
    peer.expect(&sent);
    (m, sent)
}

fn ok(m: &mut Model) -> f64 {
    m.step(0.05);
    m.peek("src.ok").unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn setup_then_one_line_per_changed_channel() {
    let peer = Peer::new();
    let (mut m, mut sent) = running(&peer);
    assert_eq!(ok(&mut m), 1.0);
    // the same values, and a change below one count: nothing
    write(&mut m, "v", 0.25);
    write(&mut m, "v", 0.2500001);
    peer.expect(&sent);
    let mut step = |tag: &str, x: f64, line: &str| {
        write(&mut m, tag, x);
        if !line.is_empty() {
            sent += &lines(&[line]);
        }
        peer.expect(&sent);
    };
    // -120 degrees is 240: no change
    step("a", -120.0, "");
    step("a", 450.0, "AN01117C7BE3103843C");
    // clamp to 0..max
    step("u", 1e9, "AN01117D7840003843C");
    // NaN keeps the last magnitude
    step("u", -1.0, "");
    step("u", 0.0, "AN0110000000003843C");
    step("v", -1.0, "AN0150000000000003C");
    step("v", 9.0, "AN015000001F400003C");
    step("a", 0.0, "AN0110000000000003C");
    // the frequency is rounded, and held to the last good one outside 0..255
    step("f", 50.4, "AN015000001F4000032");
    step("f", 256.0, "");
    step("f", -1.0, "");
    step("f", 255.0, "AN015000001F40000FF");
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn changed_values_are_looked_for_every_period() {
    let peer = Peer::new();
    let y = yaml(&peer.path).replace("period_ms: 10", "period_ms: 1500");
    let mut m = Model::load(&y).unwrap();
    m.step(0.05);
    m.enable_hardware();
    m.step(0.05);
    let sent = lines(&SETUP);
    peer.expect(&sent);
    write(&mut m, "v", 0.1);
    let sent = sent + &lines(&["AN015000000C800003C"]);
    peer.expect(&sent);
    // just after a pass: the next one is a whole period away
    write(&mut m, "v", 0.2);
    std::thread::sleep(MS(500));
    assert_eq!(peer.text(), sent);
    peer.expect(&(sent + &lines(&["AN0150000019000003C"])));
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn disarm_zeroes_and_ends_all_setup() {
    let mut peer = Peer::new();
    let (mut m, sent) = running(&peer);
    assert!(m.disarm_hardware(), "written");
    let sent = sent + &zero();
    peer.expect(&sent);
    write(&mut m, "v", 0.1);
    peer.expect(&sent);
    // the link is lost and comes back: no setup, no `ET`, nothing
    peer.say("ER05").await;
    std::thread::sleep(MS(1500));
    assert_eq!(ok(&mut m), 0.0);
    peer.expect(&sent);
    drop(m);
    peer.expect(&sent);
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn a_stop_zeroes() {
    let peer = Peer::new();
    let (mut m, sent) = running(&peer);
    m.stop_hardware();
    peer.expect(&(sent + &zero()));
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn a_disarm_before_the_port_is_there_sends_only_zero() {
    let peer = Peer::new();
    let link = std::env::temp_dir().join(format!("ff-ams-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    let mut m = model(link.to_str().unwrap());
    m.enable_hardware();
    m.step(0.05);
    let start = Instant::now();
    assert!(!m.disarm_hardware(), "no port yet");
    // 2 s plus 14 lines of 210 bits at 9600 baud
    assert!(
        (MS(2300)..MS(2900)).contains(&start.elapsed()),
        "{:?}",
        start.elapsed()
    );
    std::os::unix::fs::symlink(&peer.path, &link).unwrap();
    // tries at 0 s (and once more for the disarm), 2 and 6 s: only one wait is cut short
    peer.expect(&zero());
    assert!(start.elapsed() >= MS(2900), "{:?}", start.elapsed());
    let _ = std::fs::remove_file(&link);
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn a_disarm_during_a_backoff_is_written_at_once() {
    let mut peer = Peer::new();
    let (mut m, sent) = running(&peer);
    peer.say("ER08").await;
    std::thread::sleep(MS(100));
    assert_eq!(ok(&mut m), 0.0);
    let start = Instant::now();
    assert!(m.disarm_hardware(), "written");
    assert!(start.elapsed() < MS(500), "{:?}", start.elapsed());
    peer.expect(&(sent + &zero()));
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn errors_from_the_ams_and_a_dead_line() {
    let mut peer = Peer::new();
    let (mut m, mut sent) = running(&peer);
    std::thread::sleep(MS(300));
    m.step(0.05);
    assert!(m.peek("src.age_ms").unwrap() >= 300.0, "nothing heard yet");
    // warnings only; then `ER05` split over two reads
    peer.say("ER01 ER02\r\n").await;
    std::thread::sleep(MS(100));
    m.step(0.05);
    assert!(
        m.peek("src.age_ms").unwrap() < 250.0,
        "since the last bytes"
    );
    peer.expect(&sent);
    assert_eq!(ok(&mut m), 1.0);
    peer.say("ER0").await;
    std::thread::sleep(MS(100));
    let at = Instant::now();
    peer.say("5").await;
    std::thread::sleep(MS(100));
    assert_eq!(ok(&mut m), 0.0);
    sent += &lines(&SETUP);
    peer.expect(&sent);
    assert!(at.elapsed() >= MS(1000), "the first wait is 1 s");
    // again soon after that setup: the wait has doubled
    let at = Instant::now();
    peer.say("ER05\r\n").await;
    std::thread::sleep(MS(1500));
    peer.expect(&sent);
    sent += &lines(&SETUP);
    peer.expect(&sent);
    assert!(at.elapsed() >= MS(2000), "{:?}", at.elapsed());
    // the line goes away: the next write fails
    peer.reader.abort();
    let _ = (&mut peer.reader).await;
    drop(peer.tx);
    std::thread::sleep(MS(100));
    write(&mut m, "v", 0.1);
    std::thread::sleep(MS(200));
    assert_eq!(ok(&mut m), 0.0);
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn without_enable_hardware_or_as_a_check_nothing_is_written() {
    let peer = Peer::new();
    let mut m = model(&peer.path);
    m.step(0.05);
    std::thread::sleep(MS(100));
    assert_eq!(ok(&mut m), 0.0);
    let spec = m.hardware_specs().remove(0);
    let points: Vec<_> = (spec.points.iter())
        .map(|p| (p.name.as_str(), p.address, p.safe, p.limit))
        .collect();
    assert_eq!(
        points[..3],
        [
            ("ch1_mag", 0, 0.0, Some((0.0, 400_000_000.0))),
            ("ch1_ang", 0, 0.0, None),
            ("ch1_freq", 0, 60.0, None),
        ]
    );
    assert_eq!(hw::probe(&spec), Ok(vec![]));
    peer.expect("");
    let gone = model("/dev/no-such-port").hardware_specs().remove(0);
    assert!(hw::probe(&gone).is_err());
}

#[test]
fn a_bad_entry_does_not_load() {
    let load = |hardware: &str| {
        let y = format!("version: 1\ndt: 0.05\nhardware:\n{hardware}");
        Model::load(&y).map(|_| ()).map_err(|e| e.to_string())
    };
    let one = |ams: &str| {
        load(&format!(
            "  - {{name: src, endpoint: /dev/x, ams: {ams}}}\n"
        ))
    };
    let ch = |c: &str| one(&format!("{{channels: {{{c}}}}}"));
    let good = "scale: 2, max: 1, mag: '1'";
    assert_eq!(ch(&format!("1: {{{good}}}, 12: {{{good}}}")), Ok(()));
    // max * scale is exactly the largest count
    assert_eq!(ch("1: {scale: 1, max: 4294967295, mag: '1'}"), Ok(()));
    for (c, want) in [
        (format!("0: {{{good}}}"), "channel 0 is not 1 to 12"),
        (format!("13: {{{good}}}"), "channel 13 is not 1 to 12"),
        (format!("x: {{{good}}}"), "channel x is not 1 to 12"),
        (
            format!("1: {{{good}}}, 01: {{{good}}}"),
            "channel 1 is listed twice",
        ),
        (String::new(), "at least one channel"),
        ("1: {max: 1, mag: '1'}".into(), "scale"),
        ("1: {scale: 1, mag: '1'}".into(), "max"),
        ("1: {scale: 1, max: 1}".into(), "mag"),
        (format!("1: {{{good}, phase: 1}}"), "phase"),
        ("1: {scale: 0, max: 1, mag: '1'}".into(), "above 0"),
        ("1: {scale: 1, max: 0, mag: '1'}".into(), "above 0"),
        ("1: {scale: -1, max: -1, mag: '1'}".into(), "above 0"),
        ("1: {scale: .nan, max: 1, mag: '1'}".into(), "above 0"),
        ("1: {scale: 2, max: 4294967295, mag: '1'}".into(), "at most"),
    ] {
        let e = ch(&c).unwrap_err();
        assert!(e.contains(want), "{c}: {e}");
    }
    let e = one(&format!("{{baud: 0, channels: {{1: {{{good}}}}}}}")).unwrap_err();
    assert!(e.contains("baud above 0"), "{e}");
    let ams = format!("ams: {{channels: {{1: {{{good}}}}}}}");
    for (keys, want) in [
        ("", "exactly one of `points` and `ams`"),
        (&*format!("{ams}, points: {{}}"), "exactly one of"),
        (&*format!("{ams}, watchdog: true"), "no watchdog"),
        (&*format!("{ams}, unit_id: 2"), "no watchdog and no unit_id"),
    ] {
        let e = load(&format!("  - {{name: src, endpoint: /dev/x, {keys}}}\n")).unwrap_err();
        assert!(e.contains(want) && e.contains("src"), "{keys}: {e}");
    }
    let dev = |n: &str, path: &str| format!("  - {{name: {n}, endpoint: {path}, {ams}}}\n");
    let e = load(&(dev("a", "/dev/x") + &dev("b", "/dev/x"))).unwrap_err();
    assert!(e.contains("b: another `ams` entry"), "{e}");
    assert_eq!(load(&(dev("a", "/dev/x") + &dev("b", "/dev/X"))), Ok(()));
    let modbus = "  - {name: m, endpoint: /dev/x, points: {}}\n";
    assert_eq!(load(&(modbus.to_string() + &dev("b", "/dev/x"))), Ok(()));
    assert_eq!(load(&(dev("b", "/dev/x") + modbus)), Ok(()));
}

// The `sel_ams` diagram block. Still a simulated AMS only.

/// A `sel_ams` block `id` on `path` with channels 1 and 5.
fn block(id: &str, path: &str) -> String {
    format!(
        "  - {{id: {id}, type: sel_ams, params: {{endpoint: '{path}', channels: [{{ch: 1, scale: 1, max: 400000000}}, {{ch: 5, scale: 1000, max: 0.5}}]}}}}\n"
    )
}

/// Block `src` with channel 1 wired to the README's values; channel 5 is not wired.
fn diagram(path: &str) -> String {
    format!(
        "version: 2
dt: 0.05
blocks:
{}  - {{id: m, type: constant, params: {{value: 398966321}}}}
  - {{id: a, type: constant, params: {{value: 240}}}}
  - {{id: f, type: constant, params: {{value: 60}}}}
wires:
  - {{from: m.out, to: src.ch1_mag}}
  - {{from: a.out, to: src.ch1_ang}}
  - {{from: f.out, to: src.ch1_freq}}
",
        block("src", path)
    )
}

#[test]
fn the_block_has_three_inputs_per_channel_and_lowers_to_an_ams_entry() {
    let d = parse(&diagram("/dev/x")).unwrap();
    let ports: Vec<_> = block_ports(&d, &d.blocks[0])
        .unwrap()
        .into_iter()
        .map(|(n, p)| (n, p.dir, p.optional))
        .collect();
    let mut want = vec![
        ("ok".to_string(), Dir::Out, false),
        ("age_ms".to_string(), Dir::Out, false),
    ];
    for ch in [1, 5] {
        for part in ["mag", "ang", "freq"] {
            want.push((format!("ch{ch}_{part}"), Dir::In, true));
        }
    }
    assert_eq!(ports, want);
    let spec = Model::load(&diagram("/dev/x"))
        .unwrap()
        .hardware_specs()
        .remove(0);
    assert_eq!(
        (spec.name.as_str(), spec.endpoint.as_str(), spec.period_ms),
        ("src", "/dev/x", 20)
    );
    assert!(spec.reconnect_on_stop && !spec.watchdog);
    let ams = spec.ams.expect("an AMS");
    assert_eq!(ams.baud, 9600);
    assert_eq!(
        ams.channels,
        [
            hw::AmsChannel { ch: 1, scale: 1.0 },
            hw::AmsChannel {
                ch: 5,
                scale: 1000.0
            }
        ]
    );
    assert_eq!(spec.points.len(), 6);
    assert_eq!(spec.points[3].limit, Some((0.0, 0.5)));
    let other = diagram("/dev/x").replace("endpoint:", "baud: 19200, endpoint:");
    let spec = Model::load(&other).unwrap().hardware_specs().remove(0);
    assert_eq!(spec.ams.unwrap().baud, 19200);
}

#[test]
fn a_bad_block_does_not_load_and_is_named() {
    let load = |params: &str| {
        let y = format!(
            "version: 2\ndt: 0.05\nblocks:\n  - {{id: src, type: sel_ams, params: {{{params}}}}}\n"
        );
        Model::load(&y).map(|_| ()).map_err(|e| e.to_string())
    };
    let ch = |c: &str| load(&format!("endpoint: /dev/x, channels: [{c}]"));
    let good = "{ch: 12, scale: 2, max: 1}";
    assert_eq!(ch(good), Ok(()));
    for (c, want) in [
        ("{ch: 13, scale: 1, max: 1}", "from 1 to 12, not 13"),
        ("{ch: 0, scale: 1, max: 1}", "from 1 to 12, not 0"),
        ("{ch: 1.5, scale: 1, max: 1}", "from 1 to 12, not 1.5"),
        ("{scale: 1, max: 1}", "from 1 to 12, not missing"),
        ("{ch: 1, max: 1}", "channel 1 has no `scale`"),
        ("{ch: 1, scale: 1}", "channel 1 has no `max`"),
        (&*format!("{good}, {good}"), "channel 12 is listed twice"),
        ("{ch: 1, scale: 0, max: 1}", "above 0"),
        ("", "`channels` must not be empty"),
        ("1", "`channels` must be a list of channels"),
    ] {
        let e = ch(c).unwrap_err();
        assert!(e.contains(want) && e.contains("src"), "{c}: {e}");
    }
    for (params, want) in [
        (format!("endpoint: '', channels: [{good}]"), "`endpoint`"),
        (
            format!("endpoint: /dev/x, baud: 0, channels: [{good}]"),
            "`baud`",
        ),
        ("endpoint: /dev/x".to_string(), "channels"),
    ] {
        let e = load(&params).unwrap_err();
        assert!(e.contains(want) && e.contains("src"), "{params}: {e}");
    }
}

#[test]
fn two_blocks_on_one_port_do_not_load() {
    let two = |a: &str, b: &str| {
        let y = format!(
            "version: 2\ndt: 0.05\nblocks:\n{}{}",
            block("one", a),
            block("two", b)
        );
        Model::load(&y).map(|_| ()).map_err(|e| e.to_string())
    };
    let e = two("/dev/x", "/dev/x").unwrap_err();
    assert!(e.contains("two") && e.contains("/dev/x"), "{e}");
    assert_eq!(two("/dev/x", "/dev/X"), Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn a_diagram_drives_the_ams() {
    let peer = Peer::new();
    let mut m = Model::load(&diagram(&peer.path)).unwrap();
    m.step(0.05);
    m.enable_hardware();
    m.step(0.05);
    // the setup, then the README's channel 1 and the unwired channel 5 at 0, 0 degrees, 60 Hz
    let mut want = SETUP[..35].to_vec();
    want.extend(["AN01117C7BE3109603C", "AN0150000000000003C"]);
    peer.expect(&lines(&want));
}

#[cfg(feature = "studio")]
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn the_studio_check_opens_the_port_and_writes_nothing() {
    let peer = Peer::new();
    let dir = std::env::temp_dir();
    let d = parse(&diagram(&peer.path)).unwrap();
    let dev = hardware_check(&d, &dir).unwrap().remove(0);
    assert!(dev.ok, "{dev:?}");
    assert_eq!(dev.note, Some("port opened, AMS not asked"));
    peer.expect("");
    let gone = parse(&diagram("/dev/no-such-port")).unwrap();
    let dev = hardware_check(&gone, &dir).unwrap().remove(0);
    assert!(!dev.ok && dev.error.is_some(), "{dev:?}");
    assert_eq!(dev.note, Some("port not opened"));
}
