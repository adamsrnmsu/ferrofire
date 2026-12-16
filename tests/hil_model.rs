//! Hardware devices in the model (docs/hil.md part 2), against a fake T4 on 127.0.0.1. No test here opens any other address.

mod common;

use common::fake_labjack::FakeT4;
use common::ports::free_port;
use ferrofire::model::{Model, Value};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const MS: fn(u64) -> Duration = Duration::from_millis;

/// A model whose device `t4` is the fake: AIN0 (`ain0`) in, DAC0 (`dac0`) and FIO4 (`fio4`) out. `dac` and `fio` are the
/// expressions of the two outputs; `t` is model time, `u` an input a test can write.
fn yaml(port: u16, extra: &str, dac: &str, fio: &str) -> String {
    format!(
        "version: 1
dt: 0.05
states:
  t: {{ode: 1, init: 0}}
inputs:
  u: {{type: analog, default: 4}}
hardware:
  - name: t4
    endpoint: 127.0.0.1:{port}
    period_ms: 20
    {extra}
    points:
      ain0: {{table: holding, address: 0, type: f32, initial: -1}}
      dac0: {{table: holding, address: 1000, type: f32, dir: out, expr: '{dac}', safe: 0.5}}
      fio4: {{table: holding, address: 2004, type: bit, dir: out, expr: '{fio}', safe: 0}}
outputs:
  ain: {{type: analog, expr: t4.ain0}}
"
    )
}

fn model(t4: &FakeT4, extra: &str, dac: &str, fio: &str) -> Model {
    Model::load(&yaml(t4.port(), extra, dac, fio)).unwrap()
}

/// Step every `every` of wall time until `done`, for at most `within`; the time of the step that satisfied it.
fn step_until(
    m: &mut Model,
    every: Duration,
    within: Duration,
    mut done: impl FnMut(&Model) -> bool,
) -> Option<Instant> {
    let (start, mut next) = (Instant::now(), Instant::now());
    while start.elapsed() < within {
        m.step(0.05);
        if done(m) {
            return Some(Instant::now());
        }
        next += every;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    None
}

fn up(m: &mut Model) {
    assert!(
        step_until(m, MS(10), Duration::from_secs(3), |m| m.peek("t4.ok")
            == Some(1.0))
        .is_some()
    );
}

fn wait(what: &str, within: Duration, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + within;
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(MS(5));
    }
}

fn p99(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[(v.len() * 99).div_ceil(100) - 1]
}

#[test]
fn inputs_reach_the_model_within_a_tick_and_a_scan() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "0", "0");
    assert_eq!(
        m.peek("t4.ain0"),
        Some(-1.0),
        "the initial value until the first poll"
    );
    m.enable_hardware();
    up(&mut m);
    // a tick every 50 ms (dt); a change lands at any phase of it
    let mut seen = vec![];
    let mut next = Instant::now();
    for i in 0..200u32 {
        let want = f64::from(f32::from(i as u16 % 40) + 0.5);
        std::thread::sleep(MS(7 + u64::from(i) * 13 % 31));
        let t0 = Instant::now();
        t4.set_ain(0, want);
        let at = loop {
            m.step(0.05);
            if m.peek("t4.ain0") == Some(want) {
                break Instant::now();
            }
            next += MS(50);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            assert!(
                t0.elapsed() < Duration::from_secs(2),
                "{want} never arrived"
            );
        };
        next = next.max(Instant::now());
        seen.push((at - t0).as_secs_f64() * 1000.0);
    }
    let p = p99(seen);
    eprintln!("input to model, p99 {p:.1} ms (bound: one 50 ms tick plus one 20 ms scan, 15 ms for the scheduler)");
    assert!(p <= 85.0, "p99 {p} ms");
}

#[test]
fn outputs_reach_the_device() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "0.5 * t", "u > 5");
    m.enable_hardware();
    up(&mut m);
    // p99 of 40 samples is the slowest one, so a single stall of this process (another container compiling on the host) fails
    // a run. A stall passes; a slower scan or scheduler path is slow in every run. Fail only when three runs in a row miss.
    let mut ps = vec![];
    for _ in 0..3 {
        let mut seen = vec![];
        for _ in 0..40 {
            m.step(0.05);
            let want = f64::from((0.5 * m.peek("t").unwrap()) as f32);
            let t0 = Instant::now();
            wait(
                "DAC0 to follow the expression",
                Duration::from_secs(2),
                || t4.dac(0) == want,
            );
            seen.push((t0.elapsed()).as_secs_f64() * 1000.0);
            std::thread::sleep(MS(30));
        }
        let p = p99(seen);
        eprintln!("model to device, p99 {p:.1} ms after the step (bound: one 20 ms scan, plus 15 ms for the scheduler)");
        ps.push(p);
        if p <= 35.0 {
            break;
        }
    }
    assert!(ps.last().is_some_and(|&p| p <= 35.0), "p99 {ps:?} ms");
    assert!(!t4.fio_out(4));
    m.apply_writes(&[("u".into(), Value::Analog(6.0))]);
    m.step(0.05);
    wait("FIO4 high", Duration::from_secs(2), || t4.fio_out(4));
}

#[test]
fn silent_device_never_blocks_the_tick() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "1", "0");
    m.enable_hardware();
    t4.set_ain(0, 2.5);
    assert!(step_until(&mut m, MS(10), Duration::from_secs(3), |m| m
        .peek("t4.ain0")
        == Some(2.5))
    .is_some());
    assert_eq!(m.peek("t4.ok"), Some(1.0));
    t4.silent(true);
    let silenced = Instant::now();
    let worst = (0..100)
        .map(|_| {
            let t0 = Instant::now();
            m.step(0.05);
            let took = t0.elapsed();
            std::thread::sleep(MS(1));
            took
        })
        .max()
        .unwrap();
    let mut slow = Duration::ZERO;
    // down after the 200 ms request timeout (one period and some slack on top), not after a second
    let down = step_until(
        &mut m,
        MS(5),
        MS(400).saturating_sub(silenced.elapsed()),
        |m| {
            let t0 = Instant::now();
            let gone = m.peek("t4.ok") == Some(0.0);
            slow = slow.max(t0.elapsed());
            gone
        },
    );
    assert!(
        down.is_some(),
        "ok still true {:?} after the device went silent",
        silenced.elapsed()
    );
    t4.set_ain(0, 9.0);
    for _ in 0..40 {
        let t0 = Instant::now();
        m.step(0.05);
        assert!(t0.elapsed() < MS(1), "a step took {:?}", t0.elapsed());
        std::thread::sleep(MS(5));
    }
    assert!(worst < MS(1), "worst step {worst:?}");
    assert_eq!(m.peek("t4.ain0"), Some(2.5), "inputs hold");
    assert_eq!(m.peek("t4.ok"), Some(0.0));
}

#[test]
fn reconnect_rewrites_outputs() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "1.5", "0");
    m.enable_hardware();
    up(&mut m);
    wait("DAC0 written", Duration::from_secs(2), || t4.dac(0) == 1.5);
    // the device restarts: it forgets its outputs and drops every connection
    t4.set_raw(1000, 0);
    t4.set_raw(1001, 0);
    let (writes, accepts) = (t4.writes(), t4.accepts());
    t4.reset_connections();
    assert!(
        step_until(&mut m, MS(10), Duration::from_secs(2), |m| m.peek("t4.ok")
            == Some(0.0))
        .is_some()
    );
    assert!(
        step_until(&mut m, MS(10), Duration::from_secs(6), |m| m.peek("t4.ok")
            == Some(1.0))
        .is_some()
    );
    wait("DAC0 rewritten", Duration::from_secs(2), || {
        t4.dac(0) == 1.5
    });
    assert!(t4.writes() > writes);
    assert!(t4.accepts() > accepts);
}

#[test]
fn watchdog_rewrites_every_250_ms() {
    for (watchdog, extra) in [(true, "watchdog: true"), (false, "")] {
        let t4 = FakeT4::start();
        let mut m = model(&t4, extra, "1.5", "0");
        m.enable_hardware();
        up(&mut m);
        wait("outputs written", Duration::from_secs(2), || {
            t4.dac(0) == 1.5
        });
        std::thread::sleep(MS(300));
        let before = t4.writes();
        // when each write lands, sampled every 5 ms for a second and a half
        let (t0, mut seen, mut stamps) = (Instant::now(), before, vec![]);
        while t0.elapsed() < MS(1500) {
            m.step(0.05);
            let n = t4.writes();
            if n > seen {
                stamps.push(Instant::now());
                seen = n;
            }
            std::thread::sleep(MS(5));
        }
        let grew = seen - before;
        if watchdog {
            let gap = stamps.windows(2).map(|w| w[1] - w[0]).max().unwrap();
            assert!(stamps.len() >= 5, "{} writes seen", stamps.len());
            assert!(gap <= MS(250), "{gap:?} between rewrites");
        } else {
            assert_eq!(grew, 0, "an unchanged output is not written again");
        }
    }
}

/// Every log line the process writes, from a subscriber installed once.
static LOG: Mutex<Vec<u8>> = Mutex::new(vec![]);

struct Sink;
impl std::io::Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn nan_output_is_not_written() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let s = tracing_subscriber::fmt()
            .with_writer(|| Sink)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(s).unwrap();
    });
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "sqrt(u)", "0");
    m.enable_hardware();
    up(&mut m);
    wait("DAC0 at 2", Duration::from_secs(2), || t4.dac(0) == 2.0);
    m.apply_writes(&[("u".into(), Value::Analog(-1.0))]);
    for _ in 0..20 {
        m.step(0.05);
        std::thread::sleep(MS(20));
    }
    assert!(m.peek("t4.dac0").unwrap().is_nan(), "the expression is NaN");
    assert_eq!(t4.dac(0), 2.0, "the last good value stays");
    let log = String::from_utf8(LOG.lock().unwrap().clone()).unwrap();
    let warns: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("WARN") && l.contains("t4.dac0") && l.contains("cannot be written"))
        .collect();
    assert_eq!(warns.len(), 1, "one WARN names the point: {log}");
    // a good value is written again
    m.apply_writes(&[("u".into(), Value::Analog(9.0))]);
    m.step(0.05);
    wait("DAC0 at 3", Duration::from_secs(2), || t4.dac(0) == 3.0);
}

#[test]
fn safe_values_on_stop_and_disarm() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "1.5", "1");
    m.enable_hardware();
    up(&mut m);
    wait("outputs driven", Duration::from_secs(2), || {
        t4.dac(0) == 1.5 && t4.fio_out(4)
    });
    assert!(!m.hardware_disarmed());
    assert!(m.disarm_hardware());
    assert!(m.hardware_disarmed());
    assert_eq!(
        t4.dac(0),
        0.5,
        "disarm returns after the safe values are written"
    );
    assert!(!t4.fio_out(4));
    // disarmed means not driving: the expressions (1.5 and 1) are not written again, though the device is still read
    t4.set_ain(0, 3.0);
    t4.set_raw(2004, 0);
    t4.set_raw(1000, 0);
    t4.set_raw(1001, 0);
    assert!(step_until(&mut m, MS(10), Duration::from_secs(2), |m| m
        .peek("t4.ain0")
        == Some(3.0))
    .is_some());
    std::thread::sleep(MS(150));
    assert!(
        !t4.fio_out(4) && t4.dac(0) == 0.0,
        "nothing wrote after the disarm"
    );
    // a stop writes them as well
    let mut m = model(&t4, "", "1.5", "1");
    m.enable_hardware();
    up(&mut m);
    wait("outputs driven", Duration::from_secs(2), || {
        t4.dac(0) == 1.5 && t4.fio_out(4)
    });
    m.stop_hardware();
    assert_eq!(t4.dac(0), 0.5);
    assert!(!t4.fio_out(4));
    let n = t4.accepts();
    m.step(0.05);
    std::thread::sleep(MS(100));
    assert_eq!(t4.accepts(), n, "a stopped device is not reopened");
}

fn tmp_model(t4: &FakeT4, tag: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("hil-model-{tag}-{}.yaml", std::process::id()));
    std::fs::write(&path, yaml(t4.port(), "", "1.5", "1")).unwrap();
    path
}

fn cli(args: &[&str]) -> std::process::Output {
    Command::new(BIN).args(args).output().unwrap()
}

#[test]
fn disabled_hardware_opens_nothing() {
    let t4 = FakeT4::start();
    let mut m = model(&t4, "", "1.5", "1");
    for _ in 0..40 {
        m.step(0.05);
        std::thread::sleep(MS(5));
    }
    assert_eq!(
        (m.peek("t4.ok"), m.peek("t4.ain0"), m.hardware_count()),
        (Some(0.0), Some(-1.0), 1)
    );
    m.disarm_hardware();
    m.stop_hardware();
    let path = tmp_model(&t4, "off");
    let p = path.to_str().unwrap();
    assert!(cli(&["check", p, "--steps", "5"]).status.success());
    assert!(cli(&["explain", p, "ain"]).status.success());
    std::thread::sleep(MS(200));
    assert_eq!(t4.accepts(), 0);
    assert_eq!(t4.writes(), 0);
    let _ = std::fs::remove_file(path);
}

/// `ferrofire run` of the model on 127.0.0.1 ports of its own, killed on drop.
struct Sim(Child);
impl Drop for Sim {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(path: &std::path::Path, flags: &[&str]) -> Sim {
    Sim(Command::new(BIN)
        .args(["run", path.to_str().unwrap()])
        .args(["--server", &format!("tcp://127.0.0.1:{}", free_port())])
        .args(["--publish", &format!("udp://*;127.0.0.1:{}", free_port())])
        .args(flags)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap())
}

#[test]
fn no_hardware_flag() {
    let t4 = FakeT4::start();
    let path = tmp_model(&t4, "flag");
    let sim = run(&path, &["--no-hardware"]);
    std::thread::sleep(MS(1500));
    assert_eq!((t4.accepts(), t4.writes()), (0, 0));
    drop(sim);
    // and without the flag the same model drives the device, and a stop sets the safe values
    let mut sim = run(&path, &[]);
    wait(
        "DAC0 driven by ferrofire run",
        Duration::from_secs(5),
        || t4.dac(0) == 1.5 && t4.fio_out(4),
    );
    assert!(t4.accepts() >= 1);
    let pid = sim.0.id().to_string();
    assert!(Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .unwrap()
        .success());
    wait("DAC0 safe after the stop", Duration::from_secs(5), || {
        t4.dac(0) == 0.5 && !t4.fio_out(4)
    });
    let _ = sim.0.wait();
    let _ = std::fs::remove_file(path);
}

#[test]
fn an_output_past_its_min_and_max_is_written_held_to_them() {
    let t4 = FakeT4::start();
    let y = yaml(t4.port(), "", "u * 2", "0").replace(
        "dir: out, expr: 'u * 2', safe: 0.5",
        "dir: out, expr: 'u * 2', safe: 0.5, min: 0, max: 5",
    );
    let mut m = Model::load(&y).unwrap();
    m.enable_hardware();
    up(&mut m);
    // u is 4, so the expression is 8: past max
    wait("DAC0 held to 5", Duration::from_secs(2), || {
        m.step(0.05);
        t4.dac(0) == 5.0
    });
    m.apply_writes(&[("u".into(), Value::Analog(-3.0))]);
    wait("DAC0 held to 0", Duration::from_secs(2), || {
        m.step(0.05);
        t4.dac(0) == 0.0
    });
}

#[test]
fn config_errors_name_the_point() {
    let load = |points: &str| {
        Model::load(&format!(
            "version: 1\ndt: 0.1\nhardware:\n  - name: d\n    endpoint: 127.0.0.1:1\n    points:\n{points}"
        ))
        .err()
        .unwrap_or_default()
    };
    assert!(load("      a: {address: 0, dir: out}\n")
        .contains("hardware d.a: an `out` point needs an expr"));
    assert!(load("      a: {address: 0, expr: '1'}\n")
        .contains("hardware d.a: an `in` point has no expr"));
    assert!(
        load("      a: {address: 0, table: input, dir: out, expr: '1'}\n")
            .contains("d.a: a discrete input or input register cannot be written")
    );
    assert!(load("      a: {address: 0, table: coil, type: f32}\n")
        .contains("d.a: a coil or discrete input is a bit"));
    assert!(load("      a: {address: 0, dir: out, expr: nope}\n").contains("hardware d.a: `nope`"));
    assert!(load("      a: {address: 0, min: 5, max: 1}\n")
        .contains("hardware d.a: min 5 is above max 1"));
    assert!(load("      a: {address: 0}\n      a: {address: 1}\n").contains("a"));
    assert_eq!(
        load("      a: {address: 0}\n"),
        "",
        "a plain input point loads"
    );
    let dup = "version: 1\ndt: 0.1\nhardware:\n  - {name: d, endpoint: 'x:1', points: {a: {address: 0}}}\n  - {name: d, endpoint: 'x:2', points: {a: {address: 0}}}\n";
    assert!(Model::load(dup).err().unwrap().contains("already defined"));
    let at = |extra: &str| {
        format!("version: 1\ndt: 0.1\nhardware:\n  - {{name: d, endpoint: 'x:1', {extra}, points: {{}}}}\n")
    };
    assert!(Model::load(&at("timeout_ms: 0"))
        .err()
        .unwrap()
        .contains("timeout_ms"));
    assert!(Model::load(
        "version: 1\ndt: 0.1\nhardware:\n  - {name: d, endpoint: '', points: {}}\n"
    )
    .err()
    .unwrap()
    .contains("endpoint"));
    assert!(
        Model::load(&at("period_ms: 1, timeout_ms: 1")).is_ok(),
        "1 ms is a valid period and timeout"
    );
    let zero = "version: 1\ndt: 0.1\nhardware:\n  - {name: d, endpoint: 'x:1', period_ms: 0, points: {}}\n";
    assert!(Model::load(zero).err().unwrap().contains("period_ms"));
}

/// The step starts from the device's latest values: a state that integrates an output of an input reads this step's input, not
/// the one before.
#[test]
fn a_step_reads_the_inputs_of_its_own_tick() {
    let t4 = FakeT4::start();
    let mut m = Model::load(&format!(
        "version: 1
dt: 0.5
states:
  x: {{ode: 'y', init: 0}}
hardware:
  - name: t4
    endpoint: 127.0.0.1:{}
    points:
      ain0: {{address: 0, type: f32}}
outputs:
  y: {{type: analog, expr: t4.ain0}}
",
        t4.port()
    ))
    .unwrap();
    m.enable_hardware();
    t4.set_ain(0, 2.0);
    assert!(step_until(&mut m, MS(10), Duration::from_secs(3), |m| m
        .peek("t4.ain0")
        == Some(2.0))
    .is_some());
    t4.set_ain(0, 6.0);
    std::thread::sleep(MS(150)); // the thread has it; the model has not stepped since
    let before = m.peek("x").unwrap();
    m.step(0.5);
    assert_eq!(
        m.peek("x").unwrap() - before,
        3.0,
        "integrated 6 over 0.5 s"
    );
}

#[test]
fn reconnect_on_stop_defaults_to_true_and_can_be_turned_off() {
    let t4 = FakeT4::start();
    let flag = |extra: &str| model(&t4, extra, "1.5", "0").hardware_specs()[0].reconnect_on_stop;
    assert!(flag(""));
    assert!(!flag("reconnect_on_stop: false"));
}
