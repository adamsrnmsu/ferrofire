//! Hardware blocks in version 2 diagrams (docs/hil.md): lowering to the `hardware:` key, ports, refusals, and a diagram driving
//! a fake of the UNO Q map on 127.0.0.1. No test here opens any other address.

use crate::common;

use common::fake_labjack::FakeT4;
use ferrofire::model::{Model, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;

fn err(yaml: &str) -> String {
    Model::load(yaml).err().expect("should fail")
}
fn diagram(blocks: &str, wires: &str) -> String {
    format!("version: 2\ndt: 0.02\nblocks: [{blocks}]\nwires: [{wires}]\n")
}
fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}
fn wait(what: &str, within: Duration, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + within;
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(MS(5));
    }
}
/// Step every 10 ms until `done`, for at most 3 s.
fn step_until(m: &mut Model, mut done: impl FnMut(&Model) -> bool) {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        m.step(0.02);
        if done(m) {
            return;
        }
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(MS(10));
    }
}

/// A `labjack_t4` block `t` on the fake, an output `y` of `t.ain0` and constants into `dac0` and `fio4`.
fn t4_diagram(t4: &FakeT4, params: &str) -> String {
    diagram(
        &format!(
            "{{id: t, type: labjack_t4, params: {{endpoint: '127.0.0.1:{}', {params}}}}}, \
             {{id: v, type: constant, params: {{value: 2.5}}}}, \
             {{id: one, type: constant, params: {{value: 1}}}}, \
             {{id: y, type: output, params: {{tag: 'y', kind: analog}}}}",
            t4.port()
        ),
        "{from: t.ain0, to: y.in}, {from: v.out, to: t.dac0}, {from: one.out, to: t.fio4}",
    )
}

#[test]
fn labjack_t4_lowers_to_the_t4_map() {
    let t4 = FakeT4::start();
    let mut m = Model::load(&t4_diagram(&t4, "fio4_dir: out, fio6_dir: in")).unwrap();
    assert!(
        m.hardware_specs()[0].reconnect_on_stop,
        "a diagram device reconnects at a stop"
    );
    // AIN0 (address 0, float32) read, DAC0 (1000, float32) and FIO4 (2004, uint16) written
    t4.set_ain(0, 1.5);
    t4.set_fio(6, true);
    m.enable_hardware();
    step_until(&mut m, |m| {
        m.peek("t.ain0") == Some(1.5) && m.peek("t.fio6") == Some(1.0)
    });
    wait("DAC0 and FIO4", Duration::from_secs(2), || {
        t4.dac(0) == 2.5 && t4.fio_out(4)
    });
    assert_eq!(t4.raw(2004), 1);
    assert_eq!(t4.raw(1000), 0x4020, "float32 2.5, high word first");
    assert_eq!(m.peek("t.ok"), Some(1.0));
    m.stop_hardware();
    assert_eq!(t4.dac(0), 0.0, "safe is 0");
}

#[test]
fn labjack_t4_polls_the_other_ain_and_fio_pins() {
    let t4 = FakeT4::start();
    let yaml = diagram(
        &format!(
            "{{id: t, type: labjack_t4, params: {{endpoint: 'tcp://127.0.0.1:{}', period_ms: 20, unit_id: 1}}}}",
            t4.port()
        ),
        "",
    );
    let mut m = Model::load(&yaml).unwrap();
    for (i, v) in [(1, 1.25), (2, 2.5), (3, 3.75)] {
        t4.set_ain(i, v);
    }
    t4.set_fio(4, true);
    t4.set_fio(7, true);
    m.enable_hardware();
    step_until(&mut m, |m| m.peek("t.ain3") == Some(3.75));
    assert_eq!(m.peek("t.ain1"), Some(1.25));
    assert_eq!(m.peek("t.ain2"), Some(2.5));
    assert_eq!(m.peek("t.fio4"), Some(1.0));
    assert_eq!(m.peek("t.fio5"), Some(0.0));
    assert_eq!(m.peek("t.fio7"), Some(1.0));
    assert_eq!(t4.writes(), 0, "nothing is wired to an output");
}

#[test]
fn ports_follow_the_points() {
    let pts = "{name: a, address: 10, type: f32, initial: 4.5}, {name: b, address: 20, type: u16, dir: out, safe: 7}";
    let wired = diagram(
        &format!(
            "{{id: d, type: modbus_device, params: {{endpoint: '127.0.0.1:9', points: [{pts}]}}}}, \
             {{id: k, type: constant, params: {{value: 3}}}}, \
             {{id: ya, type: output, params: {{tag: ya}}}}, \
             {{id: yok, type: output, params: {{tag: yok}}}}, \
             {{id: yage, type: output, params: {{tag: yage}}}}"
        ),
        "{from: k.out, to: d.b}, {from: d.a, to: ya.in}, {from: d.ok, to: yok.in}, {from: d.age_ms, to: yage.in}",
    );
    // simulate never enables hardware: `a` reads its initial value and nothing is written (the endpoint is not even reachable)
    let mut m = Model::load(&wired).unwrap();
    for _ in 0..5 {
        m.step(0.02);
    }
    assert_eq!(analog(&m, "ya"), 4.5);
    assert_eq!(analog(&m, "yok"), 0.0);
    assert_eq!(m.hardware_count(), 1);
    // `a` has no input port, `b` no output port; both name the port in the error
    let bad_in = wired.replace("to: d.b}", "to: d.a}");
    assert!(err(&bad_in).contains("d.a"), "{}", err(&bad_in));
    let bad_out = wired.replace("from: d.a,", "from: d.b,");
    assert!(err(&bad_out).contains("d.b"), "{}", err(&bad_out));
    // an `out` point nothing drives is allowed (and left out of the device), an `in` point nothing reads too
    let loose = diagram(
        &format!(
            "{{id: d, type: modbus_device, params: {{endpoint: '127.0.0.1:9', points: [{pts}]}}}}"
        ),
        "",
    );
    Model::load(&loose).unwrap();
}

#[test]
fn modbus_device_defaults_and_options_reach_the_device() {
    let t4 = FakeT4::start();
    let yaml = diagram(
        &format!(
            "{{id: d, type: modbus_device, params: {{endpoint: '127.0.0.1:{}', unit_id: 1, period_ms: 20, watchdog: 1, points: [\
             {{name: a, address: 0, type: f32, order: big}}, \
             {{name: lit, address: 4, type: u32, order: little, initial: 2}}, \
             {{name: dac, address: 1000, type: f32, dir: out, safe: 0.25}}]}}}}, \
             {{id: k, type: constant, params: {{value: 1.5}}}}",
            t4.port()
        ),
        "{from: k.out, to: d.dac}",
    );
    let mut m = Model::load(&yaml).unwrap();
    assert_eq!(m.peek("d.lit"), Some(2.0), "initial before the first poll");
    t4.set_ain(0, 0.5);
    m.enable_hardware();
    step_until(&mut m, |m| m.peek("d.a") == Some(0.5));
    wait("the DAC", Duration::from_secs(2), || t4.dac(0) == 1.5);
    // watchdog: rewritten without the model changing it
    let before = t4.writes();
    std::thread::sleep(MS(700));
    assert!(t4.writes() >= before + 2, "{} writes", t4.writes() - before);
    m.stop_hardware();
    assert_eq!(t4.dac(0), 0.25, "safe");
}

#[test]
fn duplicate_devices_and_points_are_refused() {
    let dev = |id: &str, ep: &str, unit: &str| {
        format!(
            "{{id: {id}, type: modbus_device, params: {{endpoint: '{ep}', {unit} points: [{{name: x, address: 0}}]}}}}"
        )
    };
    let e = err(&diagram(
        &format!(
            "{}, {}",
            dev("one", "127.0.0.1:502", ""),
            dev("two", "tcp://127.0.0.1:502", "unit_id: 1,")
        ),
        "",
    ));
    assert!(
        e.contains("one") && e.contains("two") && e.contains("127.0.0.1:502"),
        "{e}"
    );
    // another unit id on the same endpoint (a gateway) or another endpoint is fine
    Model::load(&diagram(
        &format!(
            "{}, {}",
            dev("one", "127.0.0.1:502", ""),
            dev("two", "127.0.0.1:502", "unit_id: 2,")
        ),
        "",
    ))
    .unwrap();
    Model::load(&diagram(
        &format!(
            "{}, {}",
            dev("one", "127.0.0.1:502", ""),
            dev("two", "127.0.0.1:503", "")
        ),
        "",
    ))
    .unwrap();
    // a preset and a modbus_device on one device clash too
    let e = err(&diagram(
        &format!(
            "{}, {{id: lj, type: labjack_t4, params: {{endpoint: '127.0.0.1:502'}}}}",
            dev("one", "127.0.0.1:502", "")
        ),
        "",
    ));
    assert!(e.contains("one") && e.contains("lj"), "{e}");
    let e = err(&diagram(
        "{id: d, type: modbus_device, params: {endpoint: '127.0.0.1:9', points: [{name: x, address: 0}, {name: x, address: 1}]}}",
        "",
    ));
    assert!(
        e.contains("d") && e.contains("`x`") && e.contains("duplicate"),
        "{e}"
    );
}

#[test]
fn bad_hardware_params_are_refused() {
    let one = |ty: &str, params: &str| {
        err(&diagram(
            &format!("{{id: d, type: {ty}, params: {{{params}}}}}"),
            "",
        ))
    };
    let pt = |p: &str| {
        one(
            "modbus_device",
            &format!("endpoint: '127.0.0.1:9', points: [{{name: x, address: 0, {p}}}]"),
        )
    };
    assert!(
        pt("table: foo").contains("table `foo`"),
        "{}",
        pt("table: foo")
    );
    assert!(pt("type: float").contains("type `float`"));
    assert!(pt("dir: sideways").contains("dir `sideways`"));
    assert!(pt("order: middle").contains("order `middle`"));
    assert!(one(
        "modbus_device",
        "endpoint: '127.0.0.1:9', points: [{name: ok, address: 0}]"
    )
    .contains("point name `ok`"));
    assert!(one(
        "modbus_device",
        "endpoint: '127.0.0.1:9', points: [{name: age_ms, address: 0}]"
    )
    .contains("age_ms"));
    assert!(one(
        "modbus_device",
        "endpoint: '127.0.0.1:9', points: [{name: Up, address: 0}]"
    )
    .contains("point name `Up`"));
    assert!(one("modbus_device", "endpoint: '127.0.0.1:9', points: []").contains("`points`"));
    assert!(one(
        "modbus_device",
        "endpoint: '', points: [{name: x, address: 0}]"
    )
    .contains("endpoint"));
    assert!(one("modbus_device", "points: [{name: x, address: 0}]").contains("endpoint"));
    let p = "endpoint: '127.0.0.1:9', points: [{name: x, address: 0}]";
    assert!(one("modbus_device", &format!("{p}, period_ms: 0")).contains("period_ms"));
    assert!(one("modbus_device", &format!("{p}, period_ms: 60001")).contains("period_ms"));
    assert!(one("modbus_device", &format!("{p}, period_ms: 1.5")).contains("period_ms"));
    assert!(one("modbus_device", &format!("{p}, unit_id: 256")).contains("unit_id"));
    assert!(one("modbus_device", &format!("{p}, unit_id: -1")).contains("unit_id"));
    assert!(one("modbus_device", &format!("{p}, watchdog: 2")).contains("watchdog"));
    assert!(one("labjack_t4", "endpoint: '127.0.0.1:9', fio5_dir: up").contains("fio5_dir"));
    assert!(one("labjack_t4", "endpoint: '127.0.0.1:9', bogus: 1").contains("bogus"));
    // the limits themselves are fine
    for ok in [
        "period_ms: 1",
        "period_ms: 60000",
        "unit_id: 0",
        "unit_id: 255",
        "watchdog: 1",
    ] {
        Model::load(&diagram(
            &format!("{{id: d, type: modbus_device, params: {{{p}, {ok}}}}}"),
            "",
        ))
        .unwrap();
    }
}

#[test]
fn an_out_point_on_a_read_only_table_is_refused_by_the_model() {
    let e = err(&diagram(
        "{id: d, type: modbus_device, params: {endpoint: '127.0.0.1:9', points: [{name: x, address: 0, table: input, dir: out}]}}, {id: k, type: constant, params: {value: 1}}",
        "{from: k.out, to: d.x}",
    ));
    assert!(e.contains("d.x"), "{e}");
}

// ---- a fake of the UNO Q map -------------------------------------------------------------------------------------

/// The UNO Q's Modbus map on 127.0.0.1: A0..A3 float32 input registers at 0, 2, 4, 6; DAC0 float32 holding at 1000; D2..D5
/// discrete inputs at 2002..2005; D6..D9 coils at 2006..2009. Registers are keyed by (table 0 coil, 1 discrete, 2 holding,
/// 3 input; address). Reads and writes of anything else answer exception 2.
struct FakeUno {
    port: u16,
    regs: Arc<Mutex<BTreeMap<(u8, u16), u16>>>,
    stop: Arc<AtomicBool>,
    /// Connections accepted.
    accepts: Arc<AtomicUsize>,
    /// Every write as (function code, start address), in order.
    written: Arc<Mutex<Vec<(u8, u16)>>>,
}
impl FakeUno {
    fn start() -> FakeUno {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let mut m = BTreeMap::new();
        for k in 0..8 {
            m.insert((3, k), 0);
        }
        m.insert((2, 1000), 0);
        m.insert((2, 1001), 0);
        for n in 2..6 {
            m.insert((1, 2000 + n), 0);
        }
        for n in 6..10 {
            m.insert((0, 2000 + n), 0);
        }
        let regs = Arc::new(Mutex::new(m));
        let stop = Arc::new(AtomicBool::new(false));
        let accepts = Arc::new(AtomicUsize::new(0));
        let written = Arc::new(Mutex::new(vec![]));
        let (r, s, a, w) = (regs.clone(), stop.clone(), accepts.clone(), written.clone());
        std::thread::spawn(move || {
            while !s.load(SeqCst) {
                match l.accept() {
                    Ok((c, _)) => {
                        a.fetch_add(1, SeqCst);
                        let (r, s, w) = (r.clone(), s.clone(), w.clone());
                        std::thread::spawn(move || serve(c, r, s, w));
                    }
                    Err(_) => std::thread::sleep(MS(2)),
                }
            }
        });
        FakeUno {
            port,
            regs,
            stop,
            accepts,
            written,
        }
    }
    fn set(&self, table: u8, addr: u16, v: u16) {
        self.regs.lock().unwrap().insert((table, addr), v);
    }
    fn get(&self, table: u8, addr: u16) -> u16 {
        self.regs.lock().unwrap()[&(table, addr)]
    }
    fn writes_to(&self, addr: u16) -> usize {
        (self.written.lock().unwrap().iter())
            .filter(|w| w.1 == addr)
            .count()
    }
    fn set_a(&self, i: u16, volts: f32) {
        let b = volts.to_bits();
        self.set(3, 2 * i, (b >> 16) as u16);
        self.set(3, 2 * i + 1, b as u16);
    }
    fn dac0(&self) -> f32 {
        f32::from_bits(u32::from(self.get(2, 1000)) << 16 | u32::from(self.get(2, 1001)))
    }
}
impl Drop for FakeUno {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
    }
}

fn serve(
    mut c: std::net::TcpStream,
    r: Arc<Mutex<BTreeMap<(u8, u16), u16>>>,
    stop: Arc<AtomicBool>,
    written: Arc<Mutex<Vec<(u8, u16)>>>,
) {
    c.set_nonblocking(false).unwrap();
    c.set_read_timeout(Some(MS(10))).unwrap();
    let (mut buf, mut chunk) = (vec![], [0u8; 512]);
    while !stop.load(SeqCst) {
        match c.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
        while buf.len() >= 7 && buf.len() >= 6 + usize::from(u16::from_be_bytes([buf[4], buf[5]])) {
            let len = usize::from(u16::from_be_bytes([buf[4], buf[5]]));
            let frame: Vec<u8> = buf.drain(..6 + len).collect();
            if matches!(frame[7], 5 | 6 | 15 | 16) {
                let start = u16::from_be_bytes([frame[8], frame[9]]);
                written.lock().unwrap().push((frame[7], start));
            }
            let pdu = answer(&mut r.lock().unwrap(), &frame[7..]);
            let mut out = frame[..4].to_vec();
            out.extend(((pdu.len() + 1) as u16).to_be_bytes());
            out.push(frame[6]);
            out.extend(pdu);
            if c.write_all(&out).is_err() {
                return;
            }
        }
    }
}

fn answer(r: &mut BTreeMap<(u8, u16), u16>, pdu: &[u8]) -> Vec<u8> {
    let fc = pdu[0];
    let word = |i: usize| u16::from_be_bytes([pdu[i], pdu[i + 1]]);
    let no = |code| vec![fc | 0x80, code];
    match fc {
        1..=4 => {
            let (start, qty, table) = (word(1), word(3), fc - 1);
            // function 1 reads coils (table 0), 2 discrete inputs (1), 3 holding (2), 4 input registers (3)
            let Some(v) = (0..qty)
                .map(|k| r.get(&(table, start + k)).copied())
                .collect::<Option<Vec<u16>>>()
            else {
                return no(2);
            };
            if fc <= 2 {
                let mut bytes = vec![0u8; usize::from(qty).div_ceil(8)];
                for (k, x) in v.iter().enumerate() {
                    bytes[k / 8] |= u8::from(*x != 0) << (k % 8);
                }
                [vec![fc, bytes.len() as u8], bytes].concat()
            } else {
                [
                    vec![fc, (qty * 2) as u8],
                    v.iter().flat_map(|x| x.to_be_bytes()).collect(),
                ]
                .concat()
            }
        }
        5 | 6 => {
            let table = if fc == 5 { 0 } else { 2 };
            let v = if fc == 5 {
                u16::from(word(3) == 0xFF00)
            } else {
                word(3)
            };
            match r.get_mut(&(table, word(1))) {
                Some(x) => *x = v,
                None => return no(2),
            }
            pdu.to_vec()
        }
        15 | 16 => {
            let (start, qty) = (word(1), word(3));
            let table = if fc == 15 { 0 } else { 2 };
            if !(0..qty).all(|k| r.contains_key(&(table, start + k))) {
                return no(2);
            }
            for k in 0..qty {
                let v = if fc == 15 {
                    u16::from(pdu[6 + usize::from(k) / 8] >> (k % 8) & 1)
                } else {
                    word(6 + 2 * usize::from(k))
                };
                r.insert((table, start + k), v);
            }
            pdu[..5].to_vec()
        }
        _ => no(1),
    }
}

#[test]
fn diagram_drives_the_fake() {
    let uno = FakeUno::start();
    let yaml = std::fs::read_to_string("data/models/hil-loopback.yaml")
        .unwrap()
        .replace("127.0.0.1:5020", &format!("127.0.0.1:{}", uno.port));
    let mut m = Model::load(&yaml).unwrap();
    assert_eq!(m.hardware_count(), 1);
    // not enabled: nothing is written, the inputs hold their initial values
    m.apply_writes(&[("dac_volts".into(), Value::Analog(1.5))]);
    for _ in 0..5 {
        m.step(0.02);
    }
    assert_eq!(uno.dac0(), 0.0);
    assert_eq!(
        uno.accepts.load(SeqCst),
        0,
        "no socket before enable_hardware"
    );
    assert!(uno.written.lock().unwrap().is_empty());
    uno.set_a(2, 1.25);
    uno.set(1, 2002, 1);
    m.enable_hardware();
    m.apply_writes(&[
        ("dac_volts".into(), Value::Analog(1.5)),
        ("d6_set".into(), Value::Binary(true)),
    ]);
    step_until(&mut m, |m| m.get("a2_volts") == Some(Value::Analog(1.25)));
    assert_eq!(m.get("d2_read"), Some(Value::Binary(true)));
    assert_eq!(m.get("uno_ok"), Some(Value::Binary(true)));
    wait("DAC0 and D6", Duration::from_secs(2), || {
        uno.dac0() == 1.5 && uno.get(0, 2006) == 1
    });
    assert_eq!(uno.writes_to(2007), 0, "D7 is not wired, so never written");
    // the watchdog flag of the preset: the unchanged output is rewritten
    uno.set(2, 1001, 0);
    wait("a rewrite", Duration::from_secs(2), || uno.dac0() == 1.5);
    m.stop_hardware();
    assert_eq!(uno.dac0(), 0.0, "safe");
    assert_eq!(uno.get(0, 2006), 0, "safe");
}

/// Word order end to end: `little` puts the low word first, on a read and on a write.
#[test]
fn word_order_little_reads_and_writes_low_word_first() {
    let uno = FakeUno::start();
    let yaml = diagram(
        &format!(
            "{{id: d, type: modbus_device, params: {{endpoint: '127.0.0.1:{}', points: [\
             {{name: lit, address: 4, table: input, type: u32, order: little}}, \
             {{name: big, address: 6, table: input, type: u32, order: big}}, \
             {{name: w, address: 1000, type: u32, order: little, dir: out}}]}}}}, \
             {{id: k, type: constant, params: {{value: 65538}}}}, \
             {{id: yl, type: output, params: {{tag: yl}}}}, \
             {{id: yb, type: output, params: {{tag: yb}}}}",
            uno.port
        ),
        "{from: k.out, to: d.w}, {from: d.lit, to: yl.in}, {from: d.big, to: yb.in}",
    );
    let mut m = Model::load(&yaml).unwrap();
    // 65538 = 0x0001_0002: low word 2, high word 1
    for (a, v) in [(4, 2), (5, 1), (6, 2), (7, 1)] {
        uno.set(3, a, v);
    }
    uno.set(2, 1000, 0xFFFF);
    uno.set(2, 1001, 0xFFFF);
    m.enable_hardware();
    step_until(&mut m, |m| m.peek("d.lit") == Some(65538.0));
    assert_eq!(
        m.peek("d.big"),
        Some(131073.0),
        "0x0002_0001 high word first"
    );
    wait("the write", Duration::from_secs(2), || {
        uno.get(2, 1000) != 0xFFFF
    });
    assert_eq!(
        (uno.get(2, 1000), uno.get(2, 1001)),
        (2, 1),
        "low word first"
    );
    m.stop_hardware();
}

/// An `out` point nothing drives is left out of the device: never written, not even its `safe` on stop.
#[test]
fn an_unwired_out_point_is_never_written_not_even_its_safe_value() {
    let uno = FakeUno::start();
    let yaml = diagram(
        &format!(
            "{{id: d, type: modbus_device, params: {{endpoint: '127.0.0.1:{}', points: [\
             {{name: a, address: 0, table: input, type: f32}}, \
             {{name: u, address: 1000, type: u16, dir: out, safe: 7}}]}}}}, \
             {{id: ya, type: output, params: {{tag: ya}}}}",
            uno.port
        ),
        "{from: d.a, to: ya.in}",
    );
    let mut m = Model::load(&yaml).unwrap();
    uno.set_a(0, 1.5);
    m.enable_hardware();
    step_until(&mut m, |m| m.peek("d.a") == Some(1.5));
    m.stop_hardware();
    assert_eq!(uno.accepts.load(SeqCst), 1, "it did poll");
    assert!(uno.written.lock().unwrap().is_empty());
    assert_eq!(uno.get(2, 1000), 0);
}

#[test]
fn an_empty_points_list_says_so() {
    let e = err(&diagram(
        "{id: d, type: modbus_device, params: {endpoint: '127.0.0.1:9', points: []}}",
        "",
    ));
    assert!(e.contains("`points` must not be empty"), "{e}");
}

#[test]
fn a_safe_value_outside_its_type_is_refused() {
    let e = err(&diagram(
        "{id: d, type: modbus_device, params: {endpoint: '127.0.0.1:9', points: [{name: x, address: 0, type: u16, safe: -1}]}}",
        "",
    ));
    assert!(e.contains("safe") && e.contains("`x`"), "{e}");
}
