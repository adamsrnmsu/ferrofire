//! The SEL AMS link of a hardware device (`ams:`, docs/superpowers/specs/2026-12-24-sel-ams-design.md): ASCII lines on a serial
//! port, one `AN01` line per changed channel. Checked against a simulated AMS only.

use super::{once, Shared, MAX_BACKOFF};
use crate::hint::lock;
use crate::hw::{limit, Ams, DeviceSpec, Point};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_serial::SerialPort;

/// The setup state of Siren's driver (`DEFAULT_STATE` of `sel_ams.py`), sent between `AT` and `ET`.
const DEFAULT_STATE: &str = "NT
    FS01
    SN01
    TTFFFFFFFE
    AS10000000000003C
    AS20000000009603C
    AS30000000004B03C
    AS40000000000003C
    AS50000000009603C
    AS60000000004B03C
    AS70000000000003C
    AS80000000000003C
    AS90000000000003C
    ASA0000000000003C
    ASB0000000000003C
    ASC0000000000003C
    MC1
    RS048D
    RI0000
    OC000
    FI100
    IT100
    FI200
    IT200
    FI300
    IT300
    FI400
    IT400
    FI500
    IT500
    FI600
    IT600
    NS0101010101010101";

/// A link that ran this long before it was lost is retried after 1 s again.
const STEADY: Duration = Duration::from_secs(30);

type Port = Box<dyn SerialPort>;

/// Open the port, exclusive, with the device's timeout. Nothing is written.
pub(super) fn open(spec: &DeviceSpec, ams: &Ams) -> Result<Port, String> {
    tokio_serial::new(&spec.endpoint, ams.baud)
        // the port's default is zero: a write to a full buffer would fail at once
        .timeout(Duration::from_millis(spec.timeout_ms))
        .open_native()
        .map(|p| Box::new(p) as Port)
        .map_err(|e| e.to_string())
}

/// The frame field of `x`: part 0 is the magnitude in counts, 1 the angle in tenths of a degree, 2 the frequency in Hz.
/// `None`: `x` cannot be sent.
fn field(part: usize, p: &Point, scale: f64, x: f64) -> Option<u32> {
    if !x.is_finite() {
        return None;
    }
    match part {
        0 => Some((limit(p, x) * scale).round() as u32),
        1 => Some((x * 10.0).round())
            .filter(|d| d.is_finite())
            .map(|d| d.rem_euclid(3600.0) as u32),
        _ => Some(x.round())
            .filter(|f| (0.0..=255.0).contains(f))
            .map(|f| f as u32),
    }
}

fn frame(ch: u8, [mag, ang, freq]: [u32; 3]) -> String {
    format!("AN01{ch:X}{mag:08X}{ang:04X}{freq:02X}")
}

/// The digit of each `ER01`, `ER02`, `ER05` and `ER08` in what arrived, each found once; `tail` keeps the last bytes (at
/// most 3) for one that is split between two reads.
fn scan(tail: &mut Vec<u8>, new: &[u8]) -> Vec<u8> {
    tail.extend_from_slice(new);
    let (mut found, mut i) = (vec![], 0);
    while i + 4 <= tail.len() {
        match tail[i..i + 4] {
            [b'E', b'R', b'0', c @ (b'1' | b'2' | b'5' | b'8')] => {
                found.push(c);
                i += 4;
            }
            _ => i += 1,
        }
    }
    tail.drain(..i);
    found
}

/// The wait before the next try, `next` being the doubled one: 1 s again after a link that ran `STEADY`.
fn wait_after(ran: Option<Duration>, next: Duration) -> Duration {
    if ran.is_some_and(|r| r >= STEADY) {
        Duration::from_secs(1)
    } else {
        next
    }
}

pub(super) struct Worker {
    spec: DeviceSpec,
    ams: Ams,
    sh: Arc<Shared>,
    port: Option<Port>,
    retry_at: Instant,
    backoff: Duration,
    up_since: Option<Instant>,
    tail: Vec<u8>,
    /// Per point (three to a channel): the last good field, and whether a bad value or a clamp was already reported.
    good: Vec<Option<u32>>,
    warned: Vec<bool>,
    clamped: Vec<bool>,
    /// Per channel: the line last written on this connection.
    sent: Vec<Option<String>>,
    er_warned: bool,
    /// A pending disarm already ended a backoff early.
    hurried: bool,
}

impl Worker {
    pub(super) fn new(spec: DeviceSpec, ams: Ams, sh: Arc<Shared>) -> Worker {
        let (n, channels) = (spec.points.len(), ams.channels.len());
        Worker {
            spec,
            ams,
            sh,
            port: None,
            retry_at: Instant::now(),
            backoff: Duration::from_secs(1),
            up_since: None,
            tail: vec![],
            good: vec![None; n],
            warned: vec![false; n],
            clamped: vec![false; n],
            sent: vec![None; channels],
            er_warned: false,
            hurried: false,
        }
    }

    pub(super) fn run(mut self) {
        loop {
            let (stop, disarm, disarmed) = self.sh.flags();
            if stop {
                if !disarmed {
                    self.write_safe();
                }
                return;
            }
            if self.port.is_none() {
                // a disarm ends one wait early: after an `ER05` the outputs may still be live
                self.sh.pause(self.retry_at, !self.hurried);
                self.hurried |= self.sh.flags().1;
                // at a stop, `reconnect_on_stop` alone says whether to try again
                if !self.sh.flags().0 {
                    self.connect();
                }
                continue;
            }
            self.listen();
            if self.port.is_some() {
                self.output(disarm, disarmed);
            }
            let period = Duration::from_millis(self.spec.period_ms);
            self.sh.pause(Instant::now() + period, self.port.is_some());
        }
    }

    /// The values, or after a disarm the zero output once.
    fn output(&mut self, disarm: bool, disarmed: bool) {
        if !disarm {
            self.write_changed();
        } else if !disarmed {
            self.write_safe();
        }
    }

    /// A disarm or a stop is asked for: no more setup, no more values.
    fn asked(&self) -> bool {
        let (stop, disarm, _) = self.sh.flags();
        stop || disarm
    }

    fn connect(&mut self) {
        match open(&self.spec, &self.ams) {
            Ok(p) => {
                self.port = Some(p);
                self.up_since = Some(Instant::now());
                self.tail.clear();
                self.setup();
            }
            Err(e) => self.lost(&e),
        }
    }

    /// `AT`, the setup state, `ET`, up to the first disarm or stop. `ok` once all of it is written.
    fn setup(&mut self) {
        let lines = ["AT"].into_iter().chain(DEFAULT_STATE.split_whitespace());
        for line in lines.chain(["ET"]) {
            if self.asked() || !self.send(line) {
                return;
            }
        }
        self.sent.fill(None);
        lock(&self.sh.st).ok = true;
    }

    fn lost(&mut self, why: &str) {
        self.backoff = wait_after(self.up_since.take().map(|t| t.elapsed()), self.backoff);
        tracing::warn!(
            "hardware {}: {} is down ({why}); retrying in {} s",
            self.spec.name,
            self.spec.endpoint,
            self.backoff.as_secs()
        );
        self.port = None;
        self.retry_at = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        lock(&self.sh.st).ok = false;
    }

    /// Write one line and drain the port; `false` if the link is (now) lost.
    fn send(&mut self, line: &str) -> bool {
        if let Some(p) = self.port.as_mut() {
            let line = format!("{line}\r\n");
            if let Err(e) = p.write_all(line.as_bytes()).and_then(|()| p.flush()) {
                self.lost(&e.to_string());
            }
        }
        self.port.is_some()
    }

    /// The bytes that have arrived; never waits for more.
    fn read(&mut self) -> std::io::Result<Vec<u8>> {
        let Some(p) = self.port.as_mut() else {
            return Ok(vec![]);
        };
        let mut buf = vec![0; p.bytes_to_read()? as usize];
        p.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Act on what has arrived.
    fn listen(&mut self) {
        let new = match self.read() {
            Ok(new) => new,
            Err(e) => return self.lost(&e.to_string()),
        };
        if !new.is_empty() {
            lock(&self.sh.st).answered = Some(Instant::now());
        }
        let said = scan(&mut self.tail, &new);
        self.heard(said);
    }

    /// The AMS said `ER0<c>` for each `c`: 5 and 8 lose the link, 1 and 2 are reported once.
    fn heard(&mut self, said: Vec<u8>) {
        for c in said.into_iter().map(char::from) {
            if matches!(c, '5' | '8') {
                return self.lost(&format!("the AMS reported ER0{c}"));
            }
            if once(&mut self.er_warned) {
                tracing::warn!("hardware {}: the AMS reported ER0{c}", self.spec.name);
            }
        }
    }

    /// Take the value handed over for point `k`; one that cannot be sent leaves the last good one and is reported once.
    fn accept(&mut self, k: usize, x: f64) {
        let p = &self.spec.points[k];
        let held = limit(p, x);
        if held != x && x.is_finite() && once(&mut self.clamped[k]) {
            tracing::warn!(
                "hardware {}.{}: {x} is outside the limit; writing {held} instead",
                self.spec.name,
                p.name
            );
        }
        match field(k % 3, p, self.ams.channels[k / 3].scale, x) {
            Some(v) => {
                self.good[k] = Some(v);
                self.warned[k] = false;
            }
            None if once(&mut self.warned[k]) => tracing::warn!(
                "hardware {}.{}: {x} cannot be sent to the AMS; keeping the last good value",
                self.spec.name,
                p.name
            ),
            None => {}
        }
    }

    /// The line of channel `c` (an index), once all three of its values are known.
    fn line_of(&self, c: usize) -> Option<String> {
        let v = &self.good[3 * c..3 * c + 3];
        Some(frame(self.ams.channels[c].ch, [v[0]?, v[1]?, v[2]?]))
    }

    /// Write the line of each channel that changed.
    fn write_changed(&mut self) {
        let wanted = lock(&self.sh.st).outs.clone();
        for (k, want) in wanted.into_iter().enumerate() {
            if let Some(x) = want {
                self.accept(k, x);
            }
        }
        for c in 0..self.ams.channels.len() {
            let line = self.line_of(c);
            if line == self.sent[c] {
                continue;
            }
            let Some(l) = line else { continue };
            if self.asked() || !self.send(&l) {
                return;
            }
            self.sent[c] = Some(l);
        }
    }

    /// Zero output: magnitude 0 on all 12 channels, then `AT`. With the link lost, `reconnect_on_stop` first tries once.
    fn write_safe(&mut self) {
        if self.port.is_none() && self.spec.reconnect_on_stop {
            self.connect();
        }
        let zero = (1..=12).map(|ch| frame(ch, [0, 0, 60]));
        if !zero.chain(["AT".to_string()]).all(|l| self.send(&l)) {
            tracing::error!(
                "hardware {}: the zero output was NOT written to {}; the outputs may still be live",
                self.spec.name,
                self.spec.endpoint
            );
            return;
        }
        lock(&self.sh.st).disarmed = true;
        self.sh.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::super::State;
    use super::*;
    use crate::fd::unread::tests::capture;
    use crate::hw::{AmsChannel, Dir, Table, Ty, WordOrder};
    use std::sync::{Condvar, Mutex};

    #[test]
    fn errors_are_found_once_each_and_across_reads() {
        let mut tail = vec![];
        assert_eq!(scan(&mut tail, b"ER05"), b"5");
        assert_eq!(scan(&mut tail, b"\r\n"), b"");
        assert_eq!(scan(&mut tail, b"xxER01ER02yER08ER03E"), b"128");
        assert_eq!(scan(&mut tail, b"R0"), b"");
        assert_eq!(tail, b"ER0");
        assert_eq!(scan(&mut tail, b"5"), b"5");
        assert!(tail.is_empty());
        assert_eq!(scan(&mut tail, b"abcdefg"), b"");
        assert_eq!(tail, b"efg");
    }

    /// A worker of one channel with no port, `reconnect_on_stop` off.
    fn worker() -> Worker {
        let point = |name: &str, limit| Point {
            name: name.into(),
            table: Table::Holding,
            address: 0,
            ty: Ty::F32,
            order: WordOrder::Big,
            dir: Dir::Out,
            initial: 0.0,
            safe: 0.0,
            limit,
        };
        let spec = DeviceSpec {
            name: "src".into(),
            endpoint: "/dev/none".into(),
            unit_id: 1,
            period_ms: 20,
            timeout_ms: 200,
            watchdog: false,
            reconnect_on_stop: false,
            points: vec![
                point("ch1_mag", Some((0.0, 1.0))),
                point("ch1_ang", None),
                point("ch1_freq", None),
            ],
            ams: None,
        };
        let ams = Ams {
            baud: 9600,
            channels: vec![AmsChannel { ch: 1, scale: 10.0 }],
        };
        let st = State {
            ins: vec![],
            ok: false,
            answered: None,
            outs: vec![None; 3],
            disarm: false,
            disarmed: false,
            stop: false,
        };
        let sh = Shared {
            st: Mutex::new(st),
            cv: Condvar::new(),
        };
        Worker::new(spec, ams, Arc::new(sh))
    }

    #[test]
    fn a_clamp_a_bad_value_and_er01_are_each_reported_once() {
        let mut w = worker();
        let log = capture(|| {
            // NaN from the start, then inside the limit: no clamp to report
            w.accept(0, f64::NAN);
            w.accept(0, f64::NAN);
            w.accept(0, 0.5);
        });
        assert_eq!(log.matches("cannot be sent").count(), 1, "{log}");
        assert_eq!(log.matches("outside the limit").count(), 0, "{log}");
        let log = capture(|| {
            w.accept(0, 2.0);
            w.accept(0, 3.0);
            // a good value in between: the next bad one is news again
            w.accept(0, f64::NAN);
            w.heard(b"12".to_vec());
            w.heard(b"1".to_vec());
        });
        assert_eq!(log.matches("outside the limit").count(), 1, "{log}");
        assert_eq!(log.matches("cannot be sent").count(), 1, "{log}");
        assert_eq!(log.matches("reported ER0").count(), 1, "{log}");
        assert_eq!(w.good[0], Some(10));
    }

    #[test]
    fn with_no_port_the_zero_output_is_not_claimed() {
        let mut w = worker();
        let log = capture(|| w.write_safe());
        assert!(log.contains("NOT written"), "{log}");
        assert!(!w.sh.flags().2, "not disarmed");
    }

    #[test]
    fn only_a_link_that_ran_30_s_is_retried_after_1_s_again() {
        let (s, next) = (Duration::from_secs, Duration::from_secs(8));
        assert_eq!(wait_after(None, next), next);
        assert_eq!(wait_after(Some(s(29)), next), next);
        assert_eq!(wait_after(Some(s(30)), next), s(1));
        assert_eq!(wait_after(Some(s(31)), next), s(1));
    }
}
