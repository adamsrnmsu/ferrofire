//! One hardware device in the model: an I/O thread that speaks Modbus TCP to the device while the model ticks. The tick only calls
//! `latest` and `put`, which touch a mutex the thread holds for a few instructions and never across a socket call, so a silent or
//! dead device cannot slow a step.
//!
//! The thread connects, then every `period_ms` writes the outputs that changed (all of them, every 200 ms, with `watchdog`) and
//! polls the input points. A request that is not answered within `timeout_ms`, or any socket error, drops the connection: `ok` goes
//! false, inputs hold, and the thread reconnects after 1, 2, 4 ... 30 s, writing every output again once it is back. `disarm`
//! and dropping the `Device` write every output's `safe` value.

#[cfg(feature = "proto-serial")]
mod ams;

use super::{decode, encode, limit, DeviceSpec, Dir, Point, Table};
use crate::hint::lock;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// With `watchdog`, an output is written again after this long without a write.
const REWRITE: Duration = Duration::from_millis(200);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Most registers (or bits) one read asks for; the protocol allows 125 (2,000).
const MAX_READ: u16 = 120;

/// What the tick sees of a device.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The latest value of each `In` point, in order (its `initial` until the first answered poll).
    pub values: Vec<f64>,
    /// The last poll was answered.
    pub ok: bool,
    /// Time since the last answered poll (since the start before the first one).
    pub age_ms: f64,
}

struct State {
    ins: Vec<f64>,
    ok: bool,
    answered: Option<Instant>,
    /// The latest value handed over for each `Out` point, `None` before the first `put`.
    outs: Vec<Option<f64>>,
    disarm: bool,
    disarmed: bool,
    stop: bool,
}

struct Shared {
    st: Mutex<State>,
    cv: Condvar,
}

impl Shared {
    /// `stop`, `disarm` and `disarmed`.
    fn flags(&self) -> (bool, bool, bool) {
        let st = lock(&self.st);
        (st.stop, st.disarm, st.disarmed)
    }

    /// Sleep until `until`, or until a stop, or (`on_disarm`) a disarm that still has to be written.
    fn pause(&self, until: Instant, on_disarm: bool) {
        let mut st = lock(&self.st);
        while !st.stop && !(on_disarm && st.disarm && !st.disarmed) {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            st = self
                .cv
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// How long a disarm waits for the device to take the safe values.
fn disarm_wait(spec: &DeviceSpec, n_out: usize) -> Duration {
    match &spec.ams {
        // 2 s for a connect, then 14 lines of 210 bits (12 channels, `AT`, one already on its way)
        Some(a) => {
            Duration::from_secs(2) + Duration::from_secs_f64(14.0 * 210.0 / f64::from(a.baud))
        }
        None => Duration::from_millis(spec.timeout_ms) * (n_out as u32 + 2),
    }
}

/// The I/O thread of `spec`'s kind of link.
fn start(spec: DeviceSpec, sh: Arc<Shared>) -> JoinHandle<()> {
    #[cfg(feature = "proto-serial")]
    if let Some(a) = spec.ams.clone() {
        let w = ams::Worker::new(spec, a, sh);
        return std::thread::spawn(move || w.run());
    }
    let w = Worker::new(spec, sh);
    std::thread::spawn(move || w.run())
}

pub struct Device {
    sh: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    born: Instant,
    /// The longest a `disarm` waits for the writes to be answered.
    disarm_wait: Duration,
}

impl Device {
    /// Start the I/O thread. Nothing is opened before this call.
    pub fn spawn(spec: DeviceSpec) -> Device {
        let ins: Vec<f64> = (spec.points.iter())
            .filter(|p| p.dir == Dir::In)
            .map(|p| p.initial)
            .collect();
        let n_out = spec.points.len() - ins.len();
        let sh = Arc::new(Shared {
            st: Mutex::new(State {
                ins,
                ok: false,
                answered: None,
                outs: vec![None; n_out],
                disarm: false,
                disarmed: false,
                stop: false,
            }),
            cv: Condvar::new(),
        });
        let disarm_wait = disarm_wait(&spec, n_out);
        let thread = start(spec, sh.clone());
        Device {
            sh,
            thread: Some(thread),
            born: Instant::now(),
            disarm_wait,
        }
    }

    /// The latest values; never waits on the device.
    pub fn latest(&self) -> Reading {
        let st = lock(&self.sh.st);
        let since = st.answered.unwrap_or(self.born);
        Reading {
            values: st.ins.clone(),
            ok: st.ok,
            age_ms: since.elapsed().as_secs_f64() * 1000.0,
        }
    }

    /// Hand over the value of each `Out` point, in order; the latest one wins and the thread writes it at its next cycle.
    pub fn put(&self, outs: &[f64]) {
        let mut st = lock(&self.sh.st);
        for (slot, x) in st.outs.iter_mut().zip(outs) {
            *slot = Some(*x);
        }
    }

    /// Write every output's `safe` value and stop writing. Returns once they are written, or after `disarm_wait` if the device
    /// is down (the thread writes them as soon as it is back). Whether they were written.
    pub fn disarm(&self) -> bool {
        let mut st = lock(&self.sh.st);
        st.disarm = true;
        self.sh.cv.notify_all();
        let deadline = Instant::now() + self.disarm_wait;
        while !st.disarmed {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            st = self
                .sh
                .cv
                .wait_timeout(st, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    /// The safe values are written (without waiting).
    pub fn is_disarmed(&self) -> bool {
        lock(&self.sh.st).disarmed
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        lock(&self.sh.st).stop = true;
        self.sh.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Connect to the device and read each `In` point once, in order: a look at the device that writes nothing. Whatever stops
/// it (no connection, no answer, a refused read) comes back as the reason. A SEL AMS only has its port opened.
pub fn probe(spec: &DeviceSpec) -> Result<Vec<f64>, String> {
    #[cfg(feature = "proto-serial")]
    if let Some(a) = &spec.ams {
        return ams::open(spec, a).map(|_| vec![]);
    }
    let timeout = Duration::from_millis(spec.timeout_ms);
    let ins: Vec<&Point> = spec.points.iter().filter(|p| p.dir == Dir::In).collect();
    let mut c = Conn::open(&spec.endpoint, spec.unit_id, timeout)?;
    let mut vals: Vec<f64> = ins.iter().map(|p| p.initial).collect();
    for g in groups(&ins) {
        let words = c.read(&g, timeout).map_err(|e| match e {
            Fail::Down(why) => why,
            Fail::Refused(code) => format!("the device refused a read (exception {code})"),
        })?;
        for &(i, off) in &g.members {
            let from = usize::from(off);
            if let Some(w) = words.get(from..from + ins[i].ty.words()) {
                vals[i] = decode(ins[i], w);
            }
        }
    }
    Ok(vals)
}

// ---- Modbus TCP, just what a device needs ------------------------------------------------------------------------

enum Fail {
    /// The connection is unusable (timeout, reset, not Modbus/TCP): drop it.
    Down(String),
    /// The device answered with this exception code: the connection is fine.
    Refused(u8),
}

struct Conn {
    s: TcpStream,
    tid: u16,
    unit: u8,
}

fn down(e: impl ToString) -> Fail {
    Fail::Down(e.to_string())
}

impl Conn {
    fn open(endpoint: &str, unit: u8, timeout: Duration) -> Result<Conn, String> {
        let addr = endpoint.strip_prefix("tcp://").unwrap_or(endpoint);
        let first = addr
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or("the endpoint has no address")?;
        let s = TcpStream::connect_timeout(&first, timeout).map_err(|e| e.to_string())?;
        s.set_nodelay(true).map_err(|e| e.to_string())?;
        Ok(Conn { s, tid: 0, unit })
    }

    /// One request and its response PDU, within `timeout`. A late answer to an earlier request is skipped.
    fn xact(&mut self, pdu: &[u8], timeout: Duration) -> Result<Vec<u8>, Fail> {
        self.tid = self.tid.wrapping_add(1);
        let mut f = self.tid.to_be_bytes().to_vec();
        f.extend([0, 0]);
        f.extend(((pdu.len() + 1) as u16).to_be_bytes());
        f.push(self.unit);
        f.extend(pdu);
        let deadline = Instant::now() + timeout;
        self.s.set_write_timeout(Some(timeout)).map_err(down)?;
        self.s.write_all(&f).map_err(down)?;
        let mut buf: Vec<u8> = vec![];
        loop {
            if let Some(r) = take(&mut buf, self.tid)? {
                return Ok(r);
            }
            self.fill(&mut buf, deadline)?;
        }
    }

    /// Read more of the response into `buf`; nothing arriving before `deadline` is an error.
    fn fill(&mut self, buf: &mut Vec<u8>, deadline: Instant) -> Result<(), Fail> {
        let left = (deadline.checked_duration_since(Instant::now()))
            .ok_or_else(|| down("no answer in time"))?;
        self.s.set_read_timeout(Some(left)).map_err(down)?;
        let mut chunk = [0u8; 300];
        match self.s.read(&mut chunk) {
            Ok(0) => Err(down("the device closed the connection")),
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                Ok(())
            }
            // a signal (a child that ends) cuts the read short: the next call waits for what is left until `deadline`
            Err(e) if is_timeout(&e) || e.kind() == std::io::ErrorKind::Interrupted => Ok(()),
            Err(e) => Err(down(e)),
        }
    }

    /// The `qty` values (one per register, 0 or 1 per bit) read with function `fc` from `start`.
    fn read(&mut self, p: &Group, timeout: Duration) -> Result<Vec<u16>, Fail> {
        let (fc, a, q) = (
            p.table as u8 + 1,
            p.start.to_be_bytes(),
            p.qty.to_be_bytes(),
        );
        let r = self.xact(&[fc, a[0], a[1], q[0], q[1]], timeout)?;
        values(fc, usize::from(p.qty), &r)
    }

    fn write(&mut self, p: &Point, words: &[u16], timeout: Duration) -> Result<(), Fail> {
        let a = p.address.to_be_bytes();
        let pdu = match (p.table, words) {
            (Table::Coil, [v]) => vec![5, a[0], a[1], if *v != 0 { 0xFF } else { 0 }, 0],
            (_, [v]) => [vec![6, a[0], a[1]], v.to_be_bytes().to_vec()].concat(),
            _ => {
                let mut r = vec![16, a[0], a[1], 0, words.len() as u8, 2 * words.len() as u8];
                r.extend(words.iter().flat_map(|w| w.to_be_bytes()));
                r
            }
        };
        let r = self.xact(&pdu, timeout)?;
        match r.as_slice() {
            [f, code] if *f == pdu[0] | 0x80 => Err(Fail::Refused(*code)),
            [f, ..] if *f == pdu[0] => Ok(()),
            _ => Err(down("the answer is for another function")),
        }
    }
}

/// The PDU of the response to `tid` at the front of `buf`, once it is whole (frames of another id are dropped); an error if the
/// bytes are not Modbus/TCP.
fn take(buf: &mut Vec<u8>, tid: u16) -> Result<Option<Vec<u8>>, Fail> {
    while buf.len() >= 7 {
        let len = usize::from(u16::from_be_bytes([buf[4], buf[5]]));
        if buf[2..4] != [0, 0] || !(2..=254).contains(&len) {
            return Err(down("not Modbus/TCP"));
        }
        if buf.len() < 6 + len {
            break;
        }
        let frame: Vec<u8> = buf.drain(..6 + len).collect();
        if frame[..2] == tid.to_be_bytes() {
            return Ok(Some(frame[7..].to_vec()));
        }
    }
    Ok(None)
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

/// The values in a read response of function `fc` for `qty` items.
fn values(fc: u8, qty: usize, pdu: &[u8]) -> Result<Vec<u16>, Fail> {
    match pdu {
        [f, code] if *f == fc | 0x80 => Err(Fail::Refused(*code)),
        [f, n, data @ ..] if *f == fc && usize::from(*n) == data.len() => unpack(fc, qty, data),
        _ => Err(down("the answer does not fit the request")),
    }
}

/// `qty` bits (functions 1 and 2) or registers (3 and 4) from the data of a read response.
fn unpack(fc: u8, qty: usize, data: &[u8]) -> Result<Vec<u16>, Fail> {
    let short = || down("short read");
    if fc <= 2 {
        let bit = |i: usize| data.get(i / 8).map(|b| u16::from(b >> (i % 8) & 1));
        return (0..qty).map(bit).collect::<Option<_>>().ok_or_else(short);
    }
    let words: Vec<u16> = (data.iter().step_by(2).zip(data.iter().skip(1).step_by(2)))
        .map(|(h, l)| u16::from_be_bytes([*h, *l]))
        .collect();
    words.get(..qty).map(<[u16]>::to_vec).ok_or_else(short)
}

// ---- the I/O thread ---------------------------------------------------------------------------------------------

/// One read request covering the `In` points `members` (index into the in-list, offset in words from `start`).
struct Group {
    table: Table,
    start: u16,
    qty: u16,
    members: Vec<(usize, u16)>,
}

/// Contiguous `In` points of one table, as few reads as possible.
fn groups(points: &[&Point]) -> Vec<Group> {
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by_key(|&i| (points[i].table as u8, points[i].address));
    let mut out: Vec<Group> = vec![];
    for i in order {
        let p = points[i];
        let words = p.ty.words() as u16;
        let end = u32::from(p.address) + u32::from(words);
        let joined = out.last_mut().filter(|g| {
            g.table == p.table
                && p.address <= g.start + g.qty
                && end - u32::from(g.start) <= u32::from(MAX_READ)
        });
        match joined {
            Some(g) => {
                g.members.push((i, p.address - g.start));
                g.qty = g.qty.max((end - u32::from(g.start)) as u16);
            }
            None => out.push(Group {
                table: p.table,
                start: p.address,
                qty: words,
                members: vec![(i, 0)],
            }),
        }
    }
    out
}

/// `true` the first time it is called on `flag`, `false` after.
fn once(flag: &mut bool) -> bool {
    !std::mem::replace(flag, true)
}

struct Worker {
    spec: DeviceSpec,
    sh: Arc<Shared>,
    timeout: Duration,
    groups: Vec<Group>,
    /// The `Out` points of `spec.points`, in order.
    outs: Vec<Point>,
    ins: Vec<Point>,
    conn: Option<Conn>,
    retry_at: Instant,
    backoff: Duration,
    /// The last good words of each output, what was last written (and when), and whether a bad value was already reported.
    good: Vec<Option<Vec<u16>>>,
    sent: Vec<Option<(Vec<u16>, Instant)>>,
    warned: Vec<bool>,
    refused: Vec<bool>,
    /// Whether the output was already reported as held to its limit (it never resets: the first time only).
    clamped: Vec<bool>,
}

impl Worker {
    fn new(spec: DeviceSpec, sh: Arc<Shared>) -> Worker {
        let (ins, outs): (Vec<Point>, Vec<Point>) =
            (spec.points.iter().cloned()).partition(|p| p.dir == Dir::In);
        let n = outs.len();
        Worker {
            timeout: Duration::from_millis(spec.timeout_ms),
            groups: groups(&ins.iter().collect::<Vec<_>>()),
            outs,
            ins,
            conn: None,
            retry_at: Instant::now(),
            backoff: Duration::from_secs(1),
            good: vec![None; n],
            sent: vec![None; n],
            warned: vec![false; n],
            refused: vec![false; n],
            clamped: vec![false; n],
            spec,
            sh,
        }
    }

    fn run(mut self) {
        let mut next_poll = Instant::now();
        loop {
            let (stop, disarm, disarmed) = self.sh.flags();
            if stop {
                if !disarmed {
                    self.write_safe();
                }
                return;
            }
            if self.conn.is_none() {
                self.reconnect();
                continue;
            }
            let cycle = Instant::now();
            if disarm && !disarmed {
                self.write_safe();
            } else if !disarm {
                self.write_changed();
            }
            if self.conn.is_none() {
                continue; // a write lost it: back to the backoff, not a poll that would claim `ok`
            }
            let period = Duration::from_millis(self.spec.period_ms);
            next_poll = self.poll_when_due(cycle, next_poll, period);
            self.sh.pause(self.wake_at(next_poll), true);
        }
    }

    /// Poll if `next_poll` has come; returns when the next one is due.
    fn poll_when_due(&mut self, cycle: Instant, next_poll: Instant, period: Duration) -> Instant {
        if cycle < next_poll {
            return next_poll;
        }
        self.poll();
        (next_poll + period).max(cycle) // no drift; after a late pass, no burst of catch-up polls
    }

    /// When the next pass is due: the next poll, or with `watchdog` the first output that turns REWRITE old.
    fn wake_at(&self, next_poll: Instant) -> Instant {
        let rewrite = (self.sent.iter().flatten())
            .filter(|_| self.spec.watchdog)
            .map(|(_, at)| *at + REWRITE)
            .min();
        rewrite.map_or(next_poll, |r| r.min(next_poll))
    }

    /// Wait out the backoff (returns at once when it is over, or on a stop), then try to connect.
    fn reconnect(&mut self) {
        self.sh.pause(self.retry_at, false);
        self.connect();
    }

    /// Try to connect now (within `timeout`); a failure counts as lost.
    fn connect(&mut self) {
        match Conn::open(&self.spec.endpoint, self.spec.unit_id, self.timeout) {
            Ok(c) => {
                self.conn = Some(c);
                self.sent.fill(None);
            }
            Err(e) => self.lost(&e),
        }
    }

    /// The connection is gone (or never came): `ok` goes false, and the next try waits out the backoff.
    fn lost(&mut self, why: &str) {
        tracing::warn!(
            "hardware {}: {} is down ({why}); retrying in {} s",
            self.spec.name,
            self.spec.endpoint,
            self.backoff.as_secs()
        );
        self.conn = None;
        self.retry_at = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        lock(&self.sh.st).ok = false;
    }

    /// Write output `k` (`words`); `false` if the connection was lost doing it.
    fn send(&mut self, k: usize, words: Vec<u16>) -> bool {
        let Some(c) = self.conn.as_mut() else {
            return false;
        };
        match c.write(&self.outs[k], &words, self.timeout) {
            Ok(()) => {}
            Err(Fail::Refused(code)) => {
                if once(&mut self.refused[k]) {
                    tracing::warn!(
                        "hardware {}.{}: the device refused a write (exception {code})",
                        self.spec.name,
                        self.outs[k].name
                    );
                }
            }
            Err(Fail::Down(why)) => {
                self.lost(&why);
                return false;
            }
        }
        self.sent[k] = Some((words, Instant::now()));
        true
    }

    /// Take the value handed over for output `k` as its last good words; one that cannot be written (NaN, infinite, out of the
    /// type's range) leaves the last good one in place and is reported once.
    fn accept(&mut self, k: usize, x: f64) {
        self.note_clamp(k, x);
        match encode(&self.outs[k], x) {
            Some(w) => {
                self.good[k] = Some(w);
                self.warned[k] = false;
            }
            None if once(&mut self.warned[k]) => tracing::warn!(
                "hardware {}.{}: {x} cannot be written to the device; keeping the last good value",
                self.spec.name,
                self.outs[k].name
            ),
            None => {}
        }
    }

    /// Say once, the first time `x` is held to the limit of output `k`. `true`: it said so now.
    fn note_clamp(&mut self, k: usize, x: f64) -> bool {
        let held = limit(&self.outs[k], x);
        if held == x || x.is_nan() || !once(&mut self.clamped[k]) {
            return false;
        }
        let (lo, hi) = self.outs[k].limit.unwrap_or_default();
        tracing::warn!(
            "hardware {}.{}: {x} is outside the limit {lo} to {hi}; writing {held} instead",
            self.spec.name,
            self.outs[k].name
        );
        true
    }

    /// Output `k` has to be written: never was, changed, or (with `watchdog`) is 200 ms old.
    fn due(&self, k: usize, w: &[u16]) -> bool {
        match &self.sent[k] {
            None => true,
            Some((old, at)) => {
                old != w || (self.spec.watchdog && REWRITE.saturating_sub(at.elapsed()).is_zero())
            }
        }
    }

    /// Write each output that is due.
    fn write_changed(&mut self) {
        let wanted = lock(&self.sh.st).outs.clone();
        for (k, want) in wanted.into_iter().enumerate() {
            if let Some(x) = want {
                self.accept(k, x);
            }
            let Some(w) = self.good[k].clone() else {
                continue;
            };
            if self.due(k, &w) && !self.send(k, w) {
                return;
            }
        }
    }

    /// Write every output's `safe` value; once all are written the device counts as disarmed.
    /// With the connection lost, `reconnect_on_stop` first tries to connect once.
    fn write_safe(&mut self) {
        if self.conn.is_none() && self.spec.reconnect_on_stop {
            self.connect();
        }
        let done = self.conn.is_some()
            && (0..self.outs.len())
                .all(|k| encode(&self.outs[k], self.outs[k].safe).is_none_or(|w| self.send(k, w)));
        if !done {
            tracing::error!(
                "hardware {}: the safe values were NOT written to {}; the outputs may keep their last values",
                self.spec.name,
                self.spec.endpoint
            );
            return;
        }
        lock(&self.sh.st).disarmed = true;
        self.sh.cv.notify_all();
    }

    /// Read every input group; a whole answered poll updates the values and `ok`.
    fn poll(&mut self) {
        let mut vals: Vec<Option<f64>> = vec![None; self.ins.len()];
        let mut whole = true;
        for g in &self.groups {
            let Some(c) = self.conn.as_mut() else {
                return;
            };
            match c.read(g, self.timeout) {
                Ok(words) => {
                    for &(i, off) in &g.members {
                        let p = &self.ins[i];
                        let from = usize::from(off);
                        vals[i] = words.get(from..from + p.ty.words()).map(|w| decode(p, w));
                    }
                }
                Err(Fail::Refused(_)) => whole = false,
                Err(Fail::Down(why)) => return self.lost(&why),
            }
        }
        let mut st = lock(&self.sh.st);
        for (slot, v) in st.ins.iter_mut().zip(vals) {
            if let Some(v) = v {
                *slot = v;
            }
        }
        st.ok = whole;
        if whole {
            st.answered = Some(Instant::now());
            self.backoff = Duration::from_secs(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{Dir, Ty, WordOrder};

    fn pt(table: Table, address: u16, ty: Ty) -> Point {
        Point {
            name: format!("p{address}"),
            table,
            address,
            ty,
            order: WordOrder::Big,
            dir: Dir::In,
            initial: 0.0,
            safe: 0.0,
            limit: None,
        }
    }

    fn shape(g: &[Group]) -> Vec<(u8, u16, u16, usize)> {
        g.iter()
            .map(|g| (g.table as u8, g.start, g.qty, g.members.len()))
            .collect()
    }

    #[test]
    fn contiguous_points_of_one_table_share_a_read() {
        let (a, b, c) = (
            pt(Table::Holding, 2, Ty::F32),
            pt(Table::Holding, 0, Ty::F32),
            pt(Table::Holding, 4, Ty::U16),
        );
        let g = groups(&[&a, &b, &c]);
        assert_eq!(shape(&g), vec![(2, 0, 5, 3)]);
        assert_eq!(
            g[0].members,
            vec![(1, 0), (0, 2), (2, 4)],
            "offsets in words"
        );
        // a gap, another table, and the 120-register cap each start a new read
        let far = pt(Table::Holding, 6, Ty::U16);
        let other = pt(Table::Input, 5, Ty::U16);
        assert_eq!(
            shape(&groups(&[&b, &far, &other])),
            vec![(2, 0, 2, 1), (2, 6, 1, 1), (3, 5, 1, 1)]
        );
        let run: Vec<Point> = (0..121).map(|a| pt(Table::Holding, a, Ty::U16)).collect();
        let refs: Vec<&Point> = run.iter().collect();
        assert_eq!(shape(&groups(&refs[..120])), vec![(2, 0, 120, 120)]);
        assert_eq!(
            shape(&groups(&refs)),
            vec![(2, 0, 120, 120), (2, 120, 1, 1)]
        );
        let overlap = pt(Table::Holding, 1, Ty::U16);
        assert_eq!(shape(&groups(&[&b, &overlap])), vec![(2, 0, 2, 2)]);
    }

    fn words(r: Result<Vec<u16>, Fail>) -> Vec<u16> {
        r.ok().unwrap()
    }

    #[test]
    fn read_responses() {
        assert_eq!(
            words(values(3, 2, &[3, 4, 0x40, 0xA0, 0, 1])),
            vec![0x40A0, 1]
        );
        assert_eq!(
            words(values(1, 10, &[1, 2, 0b0000_0101, 0b10])),
            vec![1, 0, 1, 0, 0, 0, 0, 0, 0, 1]
        );
        assert!(matches!(values(3, 1, &[0x83, 2]), Err(Fail::Refused(2))));
        for bad in [
            &[4u8, 2, 0, 1][..],
            &[3, 2, 0, 1, 0],
            &[3, 2, 0],
            &[],
            &[3, 2, 0, 1],
        ] {
            let qty = if bad.len() == 4 && bad[0] == 3 { 2 } else { 1 };
            assert!(matches!(values(3, qty, bad), Err(Fail::Down(_))), "{bad:?}");
        }
        assert!(matches!(values(1, 9, &[1, 1, 0xFF]), Err(Fail::Down(_))));
    }

    #[test]
    fn frames_are_taken_by_transaction_id() {
        let frame = |tid: u16, pdu: &[u8]| {
            let mut f = tid.to_be_bytes().to_vec();
            f.extend([0, 0]);
            f.extend(((pdu.len() + 1) as u16).to_be_bytes());
            f.push(1);
            f.extend(pdu);
            f
        };
        let ok = |r: Result<Option<Vec<u8>>, Fail>| r.ok().unwrap();
        let mut buf = frame(1, &[3, 0]);
        buf.extend(frame(2, &[3, 2, 0, 7]));
        buf.extend(&frame(3, &[6])[..5]);
        assert_eq!(
            ok(take(&mut buf, 2)),
            Some(vec![3, 2, 0, 7]),
            "the late answer is skipped"
        );
        assert_eq!(ok(take(&mut buf, 3)), None, "a frame not whole yet");
        assert_eq!(buf.len(), 5);
        let mut bad = vec![0, 1, 0, 1, 0, 3, 1, 3, 0];
        assert!(matches!(take(&mut bad, 1), Err(Fail::Down(_))));
        let mut short = vec![0, 1, 0, 0, 0, 1, 1];
        assert!(matches!(take(&mut short, 1), Err(Fail::Down(_))));
        let mut huge = vec![0, 1, 0, 0, 1, 0, 1];
        assert!(matches!(take(&mut huge, 1), Err(Fail::Down(_))));
    }

    #[test]
    fn a_signal_during_the_wait_for_an_answer_is_not_a_device_down() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let mut c = Conn::open(&addr, 1, MS(5000)).unwrap();
        let (mut peer, _) = l.accept().unwrap();
        let got = crate::sys::under_signals(
            move || c.xact(&[3, 0, 0, 0, 1], MS(5000)).ok(),
            || {
                let _ = peer.write_all(&[0, 1, 0, 0, 0, 5, 1, 3, 2, 0, 7]);
            },
        );
        assert_eq!(got, Some(vec![3, 2, 0, 7]));
    }

    // ---- against a stub server on 127.0.0.1 that records every request and answers from a closure ----

    type Answer = Box<dyn FnMut(&[u8]) -> Option<Vec<u8>> + Send>;

    struct Stub {
        port: u16,
        log: Arc<Mutex<Vec<Vec<u8>>>>,
        /// When each logged request arrived, with its function code.
        at: Arc<Mutex<Vec<(u8, Instant)>>>,
        accepts: Arc<std::sync::atomic::AtomicUsize>,
        stop: Arc<std::sync::atomic::AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Stub {
        /// `answer` gets each request frame and returns the response PDU (`None`: no answer).
        fn start(mut answer: Answer) -> Stub {
            use std::sync::atomic::Ordering::SeqCst;
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.set_nonblocking(true).unwrap();
            let port = l.local_addr().unwrap().port();
            let log = Arc::new(Mutex::new(vec![]));
            let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (lg, ac, st) = (log.clone(), accepts.clone(), stop.clone());
            let at = Arc::new(Mutex::new(vec![]));
            let when = at.clone();
            let thread = std::thread::spawn(move || {
                while !st.load(SeqCst) {
                    let Ok((mut c, _)) = l.accept() else {
                        std::thread::sleep(MS(2));
                        continue;
                    };
                    ac.fetch_add(1, SeqCst);
                    c.set_nonblocking(false).unwrap();
                    c.set_read_timeout(Some(MS(10))).unwrap();
                    let mut buf: Vec<u8> = vec![];
                    while !st.load(SeqCst) {
                        let mut chunk = [0u8; 300];
                        match c.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            Err(e) if is_timeout(&e) => {}
                            Err(_) => break,
                        }
                        while buf.len() >= 7
                            && buf.len() >= 6 + usize::from(u16::from_be_bytes([buf[4], buf[5]]))
                        {
                            let n = 6 + usize::from(u16::from_be_bytes([buf[4], buf[5]]));
                            let req: Vec<u8> = buf.drain(..n).collect();
                            when.lock().unwrap().push((req[7], Instant::now()));
                            lg.lock().unwrap().push(req.clone());
                            if let Some(pdu) = answer(&req) {
                                let mut r = req[..4].to_vec();
                                r.extend(((pdu.len() + 1) as u16).to_be_bytes());
                                r.push(req[6]);
                                r.extend(pdu);
                                let _ = c.write_all(&r);
                            }
                        }
                    }
                }
            });
            Stub {
                port,
                log,
                at,
                accepts,
                stop,
                thread: Some(thread),
            }
        }

        /// Answers reads with registers 0x40A0, 0 (5.0 as float32) repeated, and echoes writes.
        fn echo() -> Stub {
            Stub::start(Box::new(|req| {
                Some(match req[7] {
                    3 | 4 => {
                        let q = usize::from(u16::from_be_bytes([req[10], req[11]]));
                        [
                            vec![req[7], (2 * q) as u8],
                            [0x40u8, 0xA0, 0, 0].repeat(q.div_ceil(2))[..2 * q].to_vec(),
                        ]
                        .concat()
                    }
                    1 | 2 => vec![req[7], 1, 0xFF],
                    _ => req[7..12].to_vec(),
                })
            }))
        }

        fn endpoint(&self) -> String {
            format!("127.0.0.1:{}", self.port)
        }

        fn requests(&self) -> Vec<Vec<u8>> {
            self.log.lock().unwrap().clone()
        }

        fn writes(&self) -> usize {
            self.requests()
                .iter()
                .filter(|r| matches!(r[7], 5 | 6 | 16))
                .count()
        }

        /// Wait for `n` requests with a function code in `fc` and return when each arrived; the 30 s bound only turns a hang
        /// into a failure.
        fn arrivals(&self, fc: &[u8], n: usize) -> Vec<Instant> {
            let end = Instant::now() + MS(30_000);
            loop {
                let at: Vec<Instant> = (self.at.lock().unwrap().iter())
                    .filter(|(f, _)| fc.contains(f))
                    .map(|&(_, t)| t)
                    .take(n)
                    .collect();
                if at.len() == n {
                    return at;
                }
                assert!(Instant::now() < end, "never reached {n}");
                std::thread::sleep(MS(2));
            }
        }

        fn accepts(&self) -> usize {
            self.accepts.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn out(table: Table, address: u16, ty: Ty, safe: f64) -> Point {
        Point {
            dir: Dir::Out,
            safe,
            ..pt(table, address, ty)
        }
    }

    fn spec(endpoint: String, points: Vec<Point>) -> DeviceSpec {
        DeviceSpec {
            name: "d".into(),
            endpoint,
            unit_id: 7,
            period_ms: 20,
            timeout_ms: 200,
            watchdog: false,
            reconnect_on_stop: true,
            points,
            ams: None,
        }
    }

    fn state(n_in: usize, n_out: usize) -> Arc<Shared> {
        Arc::new(Shared {
            st: Mutex::new(State {
                ins: vec![0.0; n_in],
                ok: false,
                answered: None,
                outs: vec![None; n_out],
                disarm: false,
                disarmed: false,
                stop: false,
            }),
            cv: Condvar::new(),
        })
    }

    /// A worker connected to `stub`, not running.
    fn worker(stub: &Stub, points: Vec<Point>) -> Worker {
        let (n_in, n_out) = (
            points.iter().filter(|p| p.dir == Dir::In).count(),
            points.iter().filter(|p| p.dir == Dir::Out).count(),
        );
        let mut w = Worker::new(spec(stub.endpoint(), points), state(n_in, n_out));
        w.reconnect();
        assert!(w.conn.is_some());
        w
    }

    #[test]
    fn once_is_true_the_first_time_only() {
        let mut f = false;
        assert!(once(&mut f));
        assert!(f);
        assert!(!once(&mut f));
    }

    #[test]
    fn a_pending_disarm_does_not_cut_a_backoff_short_and_send_needs_a_connection() {
        let stub = Stub::echo();
        let mut w = worker(&stub, vec![out(Table::Holding, 0, Ty::U16, 0.0)]);
        w.conn = None;
        assert!(!w.send(0, vec![1]), "no connection, no write");
        assert_eq!(stub.writes(), 0);
        lock(&w.sh.st).disarm = true;
        w.retry_at = Instant::now() + MS(300);
        let t0 = Instant::now();
        w.reconnect();
        assert!(
            t0.elapsed() >= MS(290),
            "waited out the backoff: {:?}",
            t0.elapsed()
        );
        assert!(w.conn.is_some());
    }

    #[test]
    fn requests_are_modbus_tcp_frames() {
        let stub = Stub::echo();
        let mut c = Conn::open(&stub.endpoint(), 7, MS(500)).unwrap();
        assert!(c.s.nodelay().unwrap());
        assert_eq!(c.tid, 0);
        let g = Group {
            table: Table::Holding,
            start: 0x0102,
            qty: 3,
            members: vec![],
        };
        assert_eq!(words(c.read(&g, MS(500))), vec![0x40A0, 0, 0x40A0]);
        let g = Group {
            table: Table::Discrete,
            start: 0x0304,
            qty: 2,
            members: vec![],
        };
        assert_eq!(words(c.read(&g, MS(500))), vec![1, 1]);
        let ok = |r: Result<(), Fail>| assert!(r.is_ok());
        ok(c.write(&out(Table::Coil, 0x0A0B, Ty::Bit, 0.0), &[1], MS(500)));
        ok(c.write(&out(Table::Coil, 0x0A0B, Ty::Bit, 0.0), &[0], MS(500)));
        ok(c.write(
            &out(Table::Holding, 0x0102, Ty::U16, 0.0),
            &[0x0506],
            MS(500),
        ));
        ok(c.write(
            &out(Table::Holding, 0x0102, Ty::F32, 0.0),
            &[0x0506, 0x0708],
            MS(500),
        ));
        let r = stub.requests();
        assert_eq!(
            r[0],
            vec![0, 1, 0, 0, 0, 6, 7, 3, 1, 2, 0, 3],
            "tid 1, protocol 0, length, unit, FC3, address, quantity"
        );
        assert_eq!(
            r[1],
            vec![0, 2, 0, 0, 0, 6, 7, 2, 3, 4, 0, 2],
            "tid counts up; a discrete input is FC2"
        );
        assert_eq!(r[2], vec![0, 3, 0, 0, 0, 6, 7, 5, 0x0A, 0x0B, 0xFF, 0]);
        assert_eq!(r[3], vec![0, 4, 0, 0, 0, 6, 7, 5, 0x0A, 0x0B, 0, 0]);
        assert_eq!(r[4], vec![0, 5, 0, 0, 0, 6, 7, 6, 1, 2, 5, 6]);
        assert_eq!(
            r[5],
            vec![0, 6, 0, 0, 0, 11, 7, 16, 1, 2, 0, 2, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn write_answers() {
        let reply = Arc::new(Mutex::new(vec![0x86u8, 2]));
        let r2 = reply.clone();
        let stub = Stub::start(Box::new(move |_| Some(r2.lock().unwrap().clone())));
        let mut c = Conn::open(&stub.endpoint(), 1, MS(500)).unwrap();
        let p = out(Table::Holding, 1, Ty::U16, 0.0);
        assert!(matches!(c.write(&p, &[1], MS(500)), Err(Fail::Refused(2))));
        *reply.lock().unwrap() = vec![3, 2, 0, 1];
        assert!(
            matches!(c.write(&p, &[1], MS(500)), Err(Fail::Down(_))),
            "the answer is for another function"
        );
        *reply.lock().unwrap() = vec![6, 0, 1, 0, 1];
        assert!(c.write(&p, &[1], MS(500)).is_ok());
        // nothing answering is a timeout, not a hang
        let silent = Stub::start(Box::new(|_| None));
        let mut c = Conn::open(&silent.endpoint(), 1, MS(500)).unwrap();
        let t0 = Instant::now();
        assert!(matches!(c.write(&p, &[1], MS(100)), Err(Fail::Down(_))));
        assert!(
            t0.elapsed() >= MS(90) && t0.elapsed() < MS(400),
            "{:?}",
            t0.elapsed()
        );
    }

    #[test]
    fn a_connection_that_is_not_modbus_is_down() {
        let mut short = vec![0, 1, 0, 0, 0, 1, 1];
        assert!(matches!(take(&mut short, 1), Err(Fail::Down(m)) if m == "not Modbus/TCP"));
        let mut huge = vec![0, 1, 0, 0, 1, 0, 1];
        assert!(matches!(take(&mut huge, 1), Err(Fail::Down(m)) if m == "not Modbus/TCP"));
        let mut proto = vec![0, 1, 0, 1, 0, 2, 1, 3];
        assert!(matches!(take(&mut proto, 1), Err(Fail::Down(m)) if m == "not Modbus/TCP"));
    }

    #[test]
    fn disarm_waits_for_a_device_that_is_down_but_not_for_ever() {
        // nothing listens: 3 outputs, 100 ms requests, so up to (3 + 2) x 100 ms
        let port = crate::test_ports::free_port();
        let points = (0..3)
            .map(|i| out(Table::Holding, i, Ty::U16, 0.0))
            .collect();
        let mut sp = spec(format!("127.0.0.1:{port}"), points);
        sp.timeout_ms = 100;
        let d = Device::spawn(sp);
        let t0 = Instant::now();
        assert!(!d.disarm(), "nothing was written");
        assert!(!d.is_disarmed());
        let took = t0.elapsed();
        assert!(took >= MS(450) && took < MS(900), "{took:?}");
    }

    #[test]
    fn backoff_doubles_to_30_s_and_resets_on_an_answer() {
        let stub = Stub::echo();
        let mut w = worker(&stub, vec![pt(Table::Holding, 0, Ty::U16)]);
        lock(&w.sh.st).ok = true;
        let mut seen = vec![];
        for _ in 0..7 {
            let before = Instant::now();
            w.lost("test");
            assert!(w.conn.is_none());
            assert!(!lock(&w.sh.st).ok, "ok goes false");
            seen.push((
                w.retry_at.duration_since(before).as_secs(),
                w.backoff.as_secs(),
            ));
            w.conn = None;
        }
        // the wait is the backoff before the doubling: 1, 2, 4, 8, 16, 30, 30
        assert_eq!(
            seen,
            vec![
                (1, 2),
                (2, 4),
                (4, 8),
                (8, 16),
                (16, 30),
                (30, 30),
                (30, 30)
            ]
        );
        w.retry_at = Instant::now();
        w.reconnect();
        assert!(w.conn.is_some());
        w.poll();
        assert_eq!(
            w.backoff,
            Duration::from_secs(1),
            "an answered poll resets it"
        );
        assert!(lock(&w.sh.st).ok);
    }

    #[test]
    fn pause_ends_on_a_stop_or_a_disarm_that_is_still_to_write() {
        let stub = Stub::echo();
        let w = worker(&stub, vec![out(Table::Holding, 0, Ty::U16, 0.0)]);
        let timed = |w: &Worker, connected: bool| {
            let t0 = Instant::now();
            w.sh.pause(t0 + MS(300), connected);
            t0.elapsed()
        };
        assert!(timed(&w, true) >= MS(290), "nothing to wake it");
        let sh = w.sh.clone();
        let poke = |f: fn(&mut State)| {
            let sh = sh.clone();
            std::thread::spawn(move || {
                std::thread::sleep(MS(50));
                f(&mut lock(&sh.st));
                sh.cv.notify_all();
            });
        };
        poke(|s| s.disarm = true);
        let t = timed(&w, true);
        assert!(
            t >= MS(40) && t < MS(250),
            "a disarm to write wakes it: {t:?}"
        );
        lock(&w.sh.st).disarmed = true;
        assert!(
            timed(&w, true) >= MS(290),
            "a disarm already written does not"
        );
        lock(&w.sh.st).disarmed = false;
        assert!(
            timed(&w, false) >= MS(290),
            "not while waiting out a backoff"
        );
        poke(|s| s.stop = true);
        let t = timed(&w, false);
        assert!(t >= MS(40) && t < MS(250), "a stop wakes it: {t:?}");
    }

    #[test]
    fn outputs_are_written_when_changed_and_every_200_ms_with_a_watchdog() {
        let stub = Stub::echo();
        let pts = vec![
            out(Table::Holding, 10, Ty::U16, 0.0),
            out(Table::Holding, 11, Ty::U16, 0.0),
        ];
        let mut w = worker(&stub, pts);
        lock(&w.sh.st).outs = vec![Some(5.0), Some(6.0)];
        w.write_changed();
        assert_eq!(stub.writes(), 2, "both, in one pass");
        w.write_changed();
        assert_eq!(stub.writes(), 2, "unchanged: nothing");
        lock(&w.sh.st).outs = vec![Some(5.0), Some(7.0)];
        w.write_changed();
        assert_eq!(stub.writes(), 3, "only the one that changed");
        assert_eq!(stub.requests().last().unwrap()[8..], [0, 11, 0, 7]);
        // a watchdog rewrites after 200 ms, not before
        w.spec.watchdog = true;
        w.write_changed();
        assert_eq!(stub.writes(), 3);
        std::thread::sleep(MS(220));
        w.write_changed();
        assert_eq!(stub.writes(), 5);
    }

    #[test]
    fn a_value_that_cannot_be_written_is_reported_once_and_the_last_good_one_stays() {
        let stub = Stub::echo();
        let mut w = worker(&stub, vec![out(Table::Holding, 10, Ty::U16, 0.0)]);
        assert!(!w.warned[0] && !w.refused[0], "nothing reported yet");
        w.accept(0, 4.0);
        assert!(!w.warned[0]);
        w.accept(0, f64::NAN);
        assert!(w.warned[0]);
        assert_eq!(w.good[0], Some(vec![4]));
        w.accept(0, 70000.0);
        assert_eq!(w.good[0], Some(vec![4]), "out of the type's range");
        w.accept(0, 5.0);
        assert!(!w.warned[0], "a good value clears it");
        assert_eq!(w.good[0], Some(vec![5]));
    }

    #[test]
    fn a_value_past_the_limit_is_written_held_and_reported_once() {
        let stub = Stub::echo();
        let mut p = out(Table::Holding, 10, Ty::F32, 0.0);
        p.limit = Some((0.0, 5.0));
        let mut w = worker(&stub, vec![p]);
        assert!(!w.note_clamp(0, 2.0), "inside: nothing to say");
        assert!(!w.clamped[0]);
        w.accept(0, 7.0);
        assert_eq!(w.good[0], encode(&w.outs[0], 5.0));
        assert!(w.clamped[0]);
        assert!(!w.note_clamp(0, 9.0), "said already");
        w.accept(0, -3.0);
        assert_eq!(w.good[0], encode(&w.outs[0], 0.0));
        w.accept(0, 2.0);
        assert!(w.clamped[0], "a value inside does not reset it");
        w.clamped[0] = false;
        assert!(!w.note_clamp(0, f64::NAN), "NaN is the other warning");
        assert!(!w.note_clamp(0, f64::INFINITY));
        assert!(w.note_clamp(0, -0.5));
        // on the wire: the value written is the limit
        lock(&w.sh.st).outs = vec![Some(7.0)];
        w.write_changed();
        assert_eq!(
            stub.requests().last().unwrap()[8..],
            [0, 10, 0, 2, 4, 0x40, 0xA0, 0, 0]
        );
    }

    #[test]
    fn safe_values_are_written_for_every_output_and_mark_the_device_disarmed() {
        let stub = Stub::echo();
        let pts = vec![
            out(Table::Holding, 10, Ty::U16, 3.0),
            out(Table::Holding, 11, Ty::U16, 4.0),
            pt(Table::Holding, 0, Ty::U16),
        ];
        let mut w = worker(&stub, pts);
        w.write_safe();
        let r = stub.requests();
        assert_eq!(
            (r[0][8..].to_vec(), r[1][8..].to_vec()),
            (vec![0, 10, 0, 3], vec![0, 11, 0, 4])
        );
        assert_eq!(r.len(), 2);
        assert!(lock(&w.sh.st).disarmed);
        // a refused write still counts as sent; a lost connection stops the pass
        w.conn = None;
        w.spec.reconnect_on_stop = false;
        lock(&w.sh.st).disarmed = false;
        w.write_safe();
        assert!(
            !lock(&w.sh.st).disarmed,
            "nothing written without a connection"
        );
        // by default a stop connects once first
        w.spec.reconnect_on_stop = true;
        w.write_safe();
        assert!(lock(&w.sh.st).disarmed, "reconnected, then written");
        assert_eq!(stub.writes(), 4);
        assert!(w.conn.is_some());
        // no device to reach: still not disarmed, and no hang
        w.conn = None;
        w.spec.endpoint = "127.0.0.1:1".into();
        lock(&w.sh.st).disarmed = false;
        w.write_safe();
        assert!(!lock(&w.sh.st).disarmed);
    }

    #[test]
    fn send_reports_whether_the_connection_survived() {
        let reply = Arc::new(Mutex::new(Some(vec![0x86u8, 2])));
        let r2 = reply.clone();
        let stub = Stub::start(Box::new(move |_| r2.lock().unwrap().clone()));
        let mut w = worker(&stub, vec![out(Table::Holding, 10, Ty::U16, 0.0)]);
        assert!(w.send(0, vec![1]), "a refusal leaves the connection up");
        assert!(w.refused[0]);
        assert_eq!(
            w.sent[0].as_ref().map(|s| s.0.clone()),
            Some(vec![1]),
            "and counts as written"
        );
        *reply.lock().unwrap() = None;
        w.spec.timeout_ms = 50;
        w.timeout = MS(50);
        assert!(!w.send(0, vec![2]), "no answer: down");
        assert!(w.conn.is_none());
    }

    #[test]
    fn a_refused_read_keeps_the_connection_and_the_old_value_and_a_real_nan_is_passed_on() {
        let mode = Arc::new(Mutex::new(0u8));
        let m2 = mode.clone();
        let stub = Stub::start(Box::new(move |req| {
            let pdu = match *m2.lock().unwrap() {
                0 => vec![3, 4, 0x40, 0x20, 0, 0],
                1 => vec![0x83, 2],
                _ => vec![3, 4, 0x7F, 0xC0, 0, 0],
            };
            (req[7] == 3).then_some(pdu)
        }));
        let mut w = worker(&stub, vec![pt(Table::Holding, 0, Ty::F32)]);
        w.poll();
        let now = lock(&w.sh.st).clone_in();
        assert_eq!(now, (vec![2.5], true));
        *mode.lock().unwrap() = 1;
        w.poll();
        assert_eq!(
            lock(&w.sh.st).clone_in(),
            (vec![2.5], false),
            "refused: not ok, value holds"
        );
        assert!(w.conn.is_some());
        *mode.lock().unwrap() = 2;
        w.poll();
        assert!(
            lock(&w.sh.st).clone_in().0[0].is_nan(),
            "a NaN the device really sends is the value"
        );
        assert_eq!(stub.accepts(), 1);
    }

    #[test]
    fn an_output_only_device_that_drops_on_write_is_down_and_backs_off() {
        // accepts, never answers a write: each write times out
        let stub = Stub::start(Box::new(|_| None));
        let mut sp = spec(stub.endpoint(), vec![out(Table::Holding, 5, Ty::U16, 0.0)]);
        sp.timeout_ms = 50;
        let d = Device::spawn(sp);
        d.put(&[1.0]);
        std::thread::sleep(MS(2500));
        // reconnects at ~1 s and ~3 s (1, 2, 4 ... backoff), not every second
        assert_eq!(stub.accepts(), 2);
        assert!(!d.latest().ok);
    }

    impl State {
        fn clone_in(&self) -> (Vec<f64>, bool) {
            (self.ins.clone(), self.ok)
        }
    }

    #[test]
    fn a_watchdog_device_is_rewritten_every_200_ms_whatever_the_period() {
        let stub = Stub::echo();
        let mut sp = spec(stub.endpoint(), vec![out(Table::Holding, 5, Ty::U16, 9.0)]);
        sp.period_ms = 600;
        sp.watchdog = true;
        let d = Device::spawn(sp);
        d.put(&[3.0]);
        let at = stub.arrivals(&[5, 6, 16], 5);
        let polls = stub.requests().iter().filter(|r| r[7] == 3).count();
        drop(d);
        // a slow machine only stretches the gaps, by 100 ms and more: the shortest one shows a rewrite well before the period,
        // and the span shows that the rewrites are not a busy loop. The next watchdog test has the 200 ms itself
        let gap = at.windows(2).map(|w| w[1] - w[0]).min().unwrap();
        assert!(gap < MS(450), "{gap:?} between writes at period 600");
        assert!(at[4] - at[0] > MS(600), "{:?} for 5 writes", at[4] - at[0]);
        assert_eq!(polls, 0, "no inputs, no polls");
    }

    #[test]
    fn the_next_poll_follows_the_period_with_no_drift_and_no_burst() {
        let stub = Stub::echo();
        let mut w = worker(&stub, vec![pt(Table::Holding, 0, Ty::U16)]);
        let (t, p) = (Instant::now(), MS(50));
        // not due: nothing is read and the due time stays
        assert_eq!(w.poll_when_due(t, t + MS(10), p), t + MS(10));
        assert!(stub.requests().is_empty());
        // a pass a little late: the next poll is one period after the due time, not after the pass
        assert_eq!(w.poll_when_due(t + MS(3), t, p), t + p);
        assert_eq!(stub.requests().len(), 1);
        // a pass more than a period late: no catch-up polls, the next one is due now
        assert_eq!(w.poll_when_due(t + MS(130), t, p), t + MS(130));
    }

    #[test]
    fn a_watchdog_pass_is_due_at_the_poll_or_the_first_rewrite() {
        let stub = Stub::echo();
        let mut w = worker(&stub, vec![out(Table::Holding, 5, Ty::U16, 0.0)]);
        let t = Instant::now();
        w.spec.watchdog = true;
        assert_eq!(w.wake_at(t + MS(500)), t + MS(500), "nothing sent yet");
        w.sent[0] = Some((vec![1], t));
        assert_eq!(w.wake_at(t + MS(500)), t + REWRITE, "the rewrite first");
        assert_eq!(w.wake_at(t + MS(50)), t + MS(50), "the poll first");
        w.spec.watchdog = false;
        assert_eq!(
            w.wake_at(t + MS(500)),
            t + MS(500),
            "no watchdog, no rewrite"
        );
    }

    #[test]
    fn the_thread_polls_at_its_period_and_a_disarm_does_not_wait_for_the_next_one() {
        let stub = Stub::echo();
        let mut sp = spec(
            stub.endpoint(),
            vec![
                pt(Table::Holding, 0, Ty::U16),
                out(Table::Holding, 5, Ty::U16, 9.0),
            ],
        );
        sp.period_ms = 50;
        let t = Instant::now();
        let d = Device::spawn(sp);
        let at = stub.arrivals(&[3], 6);
        // five periods lie between the first poll and the sixth; a slow machine only takes longer, so the shortest gap
        // shows the period
        assert!(at[5] - t >= MS(250), "6 polls in {:?} at 50 ms", at[5] - t);
        let gap = at.windows(2).map(|w| w[1] - w[0]).min().unwrap();
        assert!(gap < MS(150), "{gap:?} between polls at period 50");
        d.put(&[1.0]);
        stub.arrivals(&[5, 6, 16], 1);
        // a long period: disarm must not sit out the rest of it
        drop(d);
        let mut sp = spec(stub.endpoint(), vec![out(Table::Holding, 5, Ty::U16, 9.0)]);
        sp.period_ms = 5000;
        let d = Device::spawn(sp);
        std::thread::sleep(MS(100));
        let t0 = Instant::now();
        assert!(d.disarm());
        assert!(d.is_disarmed());
        assert!(t0.elapsed() < MS(1000), "{:?}", t0.elapsed());
        let writes = stub.writes();
        d.put(&[3.0]);
        std::thread::sleep(MS(100));
        assert_eq!(stub.writes(), writes, "disarmed means not driving");
        assert_eq!(
            stub.requests().iter().rev().find(|r| r[7] == 6).unwrap()[8..],
            [0, 5, 0, 9],
            "the last write is the safe value"
        );
    }
}
