//! The field device's datastore: external points (named by the provider), tags (aliases onto points, or device-local),
//! and the updated-tag queue that protocol writes and logic results go into. Types are fixed at load: a `bool` point
//! never holds a number and vice versa. A write only queues; the value lands in the store when the provider ACKs
//! (external) or at the end of the scan cycle (internal), exactly as the stock device does (SPEC 3.2).

mod rewind;
pub use rewind::Memory;

use super::ledger::{Contact, Contacts, Entry, Ledger, State, LOCAL};
use crate::hint::lock;
use crate::model::{Kind, Value};
use crate::rewind::PlantTime;
use foldhash::fast::RandomState;
use std::collections::{BTreeMap, HashMap as StdMap};
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

/// A map with a fast hasher; the keys are our own point names, so the default flood guard is not needed.
type HashMap<K, V> = StdMap<K, V, RandomState>;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a point the provider ACKed keeps the ACKed value against a stream value that differs (ww-1df.32). The provider ACKs
/// when it queues a write and applies it at its next engine tick, so datagrams published in between still carry the old value.
const ACK_HOLD: Duration = Duration::from_secs(2);

/// A commanded value and when the command came.
pub type Asked = (Value, Instant);

struct Point {
    value: Value,
    /// Unix seconds of the last provider update; 0 until the first.
    ts: u64,
    /// The ACKed value still waiting for the stream to show it, and when that wait ends.
    hold: Option<(Value, Instant)>,
}

/// The `(key, value)` settings a `REOPEN=` changes.
pub type Changes = Vec<(String, String)>;

/// Move one named client connection to these settings (the control port's `REOPEN=`): whether the new dial
/// connected, or why the settings were refused.
pub type Reopen = Arc<
    dyn Fn(Changes) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send>> + Send + Sync,
>;

/// The same value; a NaN is the same value as itself (a register of zero span unscales to NaN).
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Analog(x), Value::Analog(y)) => x == y || (x.is_nan() && y.is_nan()),
        _ => a == b,
    }
}

#[derive(Default)]
struct Inner {
    points: HashMap<String, Point>,
    /// External tag -> point name.
    alias: HashMap<String, String>,
    internal: HashMap<String, Value>,
    /// Every tag in declaration order (what `snapshot` returns).
    order: Vec<String>,
    /// Point -> index of the `<output>` element that lists it.
    owner: HashMap<String, usize>,
    queue: BTreeMap<String, Value>,
    /// Tag -> the value somebody last commanded (`command`, `write_via`) and when, until the client that owns the tag takes it
    /// (`update`).
    asked: HashMap<String, Asked>,
    dropped: u64,
    ledger: Ledger,
    contacts: Contacts,
    /// Scan cycles finished, and whether the last one saw every provider answer (or had nothing to send).
    cycles: u64,
    provider_ok: bool,
    /// Tag -> ledger entry of the write now in `queue` (only writes that came with a `by` and `via`).
    noted: HashMap<String, u64>,
    /// Tag -> the ledger entry and value that went to the provider in the last request.
    sent: HashMap<String, (u64, Value)>,
    /// Tag -> an entry that was in flight when a newer write replaced it: the provider's answer still belongs to it.
    replaced: HashMap<String, Vec<(u64, Value)>>,
    /// Tags nothing uses that were not written yet, and what becomes of a write (see `unread`).
    unread: HashMap<String, &'static str>,
    /// `(connection name, how to reopen it)`, from the client modules.
    reopen: Vec<(String, Reopen)>,
    /// What a device that may go back in plant time remembers (`allow_rewind`).
    past: Option<rewind::Past>,
}

const REPLACED: &str = "replaced by a newer write";

/// Why a protocol write was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum WriteError {
    UnknownTag,
    WrongKind,
}

/// What the control port's `STATUS` shows of the store.
#[derive(Debug, PartialEq, Eq)]
pub struct Health {
    pub cycles: u64,
    pub provider_ok: bool,
    /// Writes waiting for the provider.
    pub queued: usize,
    pub tags: usize,
}

/// What a load builds the store from: points, tag aliases and device-local tags.
#[derive(Default)]
pub struct Layout {
    /// `(point name, kind, owning output index)`.
    pub points: Vec<(String, Kind, Option<usize>)>,
    /// `(tag, point name)`.
    pub external: Vec<(String, String)>,
    /// `(tag, initial value)`.
    pub internal: Vec<(String, Value)>,
}

/// Shared handle; clone it into every task. One that `met` gave knows the host it writes for.
#[derive(Clone)]
pub struct Store(Arc<Mutex<Inner>>, Option<IpAddr>);

/// What a tag of `kind` holds before anything set it.
pub fn zero(kind: Kind) -> Value {
    match kind {
        Kind::Binary => Value::Binary(false),
        Kind::Analog => Value::Analog(0.0),
    }
}

/// The kind of tag that can hold `v`.
pub fn kind_of(v: Value) -> Kind {
    match v {
        Value::Binary(_) => Kind::Binary,
        Value::Analog(_) => Kind::Analog,
    }
}

fn from_wire(kind: Kind, x: f64) -> Option<Value> {
    match (kind, x) {
        (Kind::Analog, x) => Some(Value::Analog(x)),
        (Kind::Binary, x) if x == 0.0 || x == 1.0 => Some(Value::Binary(x == 1.0)),
        (Kind::Binary, _) => None,
    }
}

impl Store {
    /// A tag aliasing an unknown point must not reach here (the loader drops it); a point listed twice keeps the first kind.
    pub fn new(l: Layout) -> Store {
        let mut s = Inner::default();
        for (name, kind, owner) in l.points {
            s.points.entry(name.clone()).or_insert(Point {
                value: zero(kind),
                ts: 0,
                hold: None,
            });
            if let Some(o) = owner {
                s.owner.entry(name).or_insert(o);
            }
        }
        for (tag, point) in l.external {
            s.order.push(tag.clone());
            s.alias.insert(tag, point);
        }
        for (tag, v) in l.internal {
            s.order.push(tag.clone());
            s.internal.insert(tag, v);
        }
        Store(Arc::new(Mutex::new(s)), None)
    }

    pub fn get(&self, tag: &str) -> Option<Value> {
        lock(&self.0).get(tag)
    }

    /// `get` and `timestamp` of one tag under one lock and one lookup (a ReadSet asks for both per member).
    pub fn read(&self, tag: &str) -> (Option<Value>, Option<u64>) {
        let s = lock(&self.0);
        match s.alias.get(tag) {
            Some(point) => {
                let p = s.points.get(point);
                (p.map(|p| p.value), p.map(|p| p.ts))
            }
            None => (s.internal.get(tag).copied(), None),
        }
    }

    pub fn kind(&self, tag: &str) -> Option<Kind> {
        self.get(tag).map(kind_of)
    }

    /// The value of a binary tag; `None` for an unknown tag or an analog one.
    pub fn get_bool(&self, tag: &str) -> Option<bool> {
        if let Some(Value::Binary(b)) = self.get(tag) {
            return Some(b);
        }
        None
    }

    /// The value of an analog tag; `None` for an unknown tag or a binary one.
    pub fn get_f64(&self, tag: &str) -> Option<f64> {
        self.get(tag).and_then(|v| match v {
            Value::Analog(x) => Some(x),
            Value::Binary(_) => None,
        })
    }

    /// `get` for many tags under one lock (a Modbus read of 100 registers must not take the lock 100 times).
    pub fn get_many<'a>(&self, tags: impl IntoIterator<Item = &'a str>) -> Vec<Option<Value>> {
        let s = lock(&self.0);
        tags.into_iter().map(|t| s.get(t)).collect()
    }

    /// Unix seconds of the provider's last update of the point behind `tag`; `None` for an internal or unknown tag.
    pub fn timestamp(&self, tag: &str) -> Option<u64> {
        let s = lock(&self.0);
        Some(s.points.get(s.alias.get(tag)?)?.ts)
    }

    /// Queue a protocol write or logic result. Nothing changes in the store until the ACK / end of cycle.
    pub fn write(&self, tag: &str, v: Value) -> Result<(), WriteError> {
        self.put(tag, v, None, false)
    }

    /// `write` for a value somebody asks for (an operator, another device), not logic or a poll: a `fep` mode client sends it
    /// down even when the tag holds it already, because the device may have moved on since.
    pub fn command(&self, tag: &str, v: Value) -> Result<(), WriteError> {
        self.put(tag, v, None, true)
    }

    /// `command` for an operator write: it also gets a ledger entry (who, through which protocol) that follows the write to the provider.
    pub fn write_via(
        &self,
        tag: &str,
        v: Value,
        by: &str,
        via: &'static str,
    ) -> Result<(), WriteError> {
        self.put(tag, v, Some((by, via)), true)
    }

    /// A client on `from` reached the `via` server: remember it. What it writes through the returned handle is in the ledger under
    /// its address, because Modbus and DNP3 carry no name.
    pub fn met(&self, via: &'static str, from: IpAddr) -> Store {
        let from = from.to_canonical();
        lock(&self.0).contacts.met(via, from);
        Store(self.0.clone(), Some(from))
    }

    /// `met` for the other side of `s`. A client that is gone already has no address, and nothing to say.
    pub fn met_tcp(&self, via: &'static str, s: &tokio::net::TcpStream) -> Store {
        match s.peer_addr() {
            Ok(a) => self.met(via, a.ip()),
            Err(_) => self.clone(),
        }
    }

    /// The hosts that contacted the protocol servers, the last one last.
    pub fn contacts(&self) -> Vec<Contact> {
        lock(&self.0).contacts.all().to_vec()
    }

    pub fn add_reopen(&self, name: String, reopen: Reopen) {
        lock(&self.0).reopen.push((name, reopen));
    }

    /// Every connection called `name`.
    pub fn reopeners(&self, name: &str) -> Vec<Reopen> {
        let s = lock(&self.0);
        let named = s.reopen.iter().filter(|(n, _)| n == name);
        named.map(|(_, r)| r.clone()).collect()
    }

    /// Log the first write of each of these tags.
    pub fn watch_unread(&self, unread: super::unread::Unread) {
        lock(&self.0).unread = unread.into_iter().collect();
    }

    fn put(
        &self,
        tag: &str,
        v: Value,
        who: Option<(&str, &'static str)>,
        asked: bool,
    ) -> Result<(), WriteError> {
        let from = self.1.map(|a| a.to_string());
        let who = who.map(|(by, via)| (from.as_deref().unwrap_or(by), via));
        let mut s = lock(&self.0);
        let cur = s.get(tag).ok_or(WriteError::UnknownTag)?;
        if kind_of(cur) != kind_of(v) {
            return Err(WriteError::WrongKind);
        }
        if let Some(why) = s.unread.remove(tag) {
            tracing::warn!(
                "first write to `{}`: no <output>, <command>, <logic>, <ladder> or client uses it; the write {why}",
                crate::hint::show(tag)
            );
        }
        if asked {
            s.asked.insert(tag.to_string(), (v, Instant::now()));
        }
        if let Some((by, via)) = who.filter(|_| s.is_noop(tag, cur, v)) {
            s.ledger.repeat(by, via, tag, v);
            return Ok(());
        }
        s.enqueue(tag, v);
        if let Some((by, via)) = who {
            let seq = s.ledger.add(by, via, tag, v);
            s.noted.insert(tag.to_string(), seq);
        }
        Ok(())
    }

    /// End of a scan cycle; `provider_ok` is false while an output's last request got no reply.
    pub fn cycle_done(&self, provider_ok: bool) {
        let mut s = lock(&self.0);
        s.cycles += 1;
        s.provider_ok = provider_ok;
    }

    pub fn health(&self) -> Health {
        let s = lock(&self.0);
        Health {
            cycles: s.cycles,
            provider_ok: s.provider_ok,
            queued: s.queue.len(),
            tags: s.order.len(),
        }
    }

    /// Ledger entries with a sequence number above `seq`, oldest first.
    pub fn log_since(&self, seq: u64) -> Vec<Entry> {
        lock(&self.0).ledger.since(seq)
    }

    /// The provider did not answer for these queued tags: their ledger entries say so (the writes stay queued).
    pub fn no_reply<'a>(&self, tags: impl IntoIterator<Item = &'a str>) {
        let mut s = lock(&self.0);
        for t in tags {
            s.sent.remove(t);
            if let Some(old) = s.replaced.remove(t) {
                for (seq, _) in old {
                    s.ledger.set_state(seq, State::Rejected, REPLACED); // it never reached the provider
                }
                continue;
            }
            if let Some(&seq) = s.noted.get(t) {
                s.ledger
                    .set_state(seq, State::NoReply, "provider did not answer");
            }
        }
    }

    /// `write`, but only while the queue still holds `seen` for `tag` (`None`: nothing queued): a protocol write that landed since
    /// the caller read the queue is not overwritten. `Ok(false)`: it had, and nothing was queued.
    pub fn write_if_queued(
        &self,
        tag: &str,
        v: Value,
        seen: Option<Value>,
    ) -> Result<bool, WriteError> {
        let mut s = lock(&self.0);
        let now = s.queue.get(tag);
        let unchanged = match (now, seen.as_ref()) {
            (None, None) => true,
            (Some(a), Some(b)) => same(a, b),
            _ => false,
        };
        if !unchanged {
            return Ok(false);
        }
        let cur = s.get(tag).ok_or(WriteError::UnknownTag)?;
        if kind_of(cur) != kind_of(v) {
            return Err(WriteError::WrongKind);
        }
        s.enqueue(tag, v);
        Ok(true)
    }

    pub fn is_queued(&self, tag: &str) -> bool {
        lock(&self.0).queue.contains_key(tag)
    }

    /// The value queued for `tag`, not yet in the store.
    pub fn queued(&self, tag: &str) -> Option<Value> {
        lock(&self.0).queue.get(tag).copied()
    }

    /// Show `f` the value of `tag`, the one queued for it and the one last commanded, and queue what it returns, all under one
    /// lock: no other write is queued and none lands in between. `f` takes the command out once it has dealt with it, and must not
    /// call the store. An unknown tag or a value of the wrong kind queues nothing.
    /// ponytail: one command per tag, so of two clients with the same output tag only the first to look sends a repeated one.
    pub fn update(
        &self,
        tag: &str,
        f: impl FnOnce(Value, Option<Value>, &mut Option<Asked>) -> Option<Value>,
    ) {
        let mut s = lock(&self.0);
        let Some(now) = s.get(tag) else { return };
        let queued = s.queue.get(tag).copied();
        let mut asked = s.asked.get(tag).copied();
        let v = f(now, queued, &mut asked);
        if asked.is_none() {
            s.asked.remove(tag);
        }
        if let Some(v) = v.filter(|v| kind_of(*v) == kind_of(now)) {
            s.enqueue(tag, v);
        }
    }

    /// A number the provider published for `point` (`true`/`false` arrive as 1/0). A number that is not 0 or 1 for a binary
    /// point, or any value for an unknown point, is dropped and counted.
    /// ponytail: the datagram receiver hands over f64, so `true` for an analog point lands as 1.0 instead of being dropped.
    ///
    /// A point the provider just ACKed keeps the ACKed value until the stream shows it (which ends the wait) or `ACK_HOLD` runs out;
    /// a different value in between is stale and ignored (neither value nor timestamp changes), though not counted as dropped.
    pub fn publish(&self, point: &str, x: f64, now: u64) -> bool {
        self.publish_at(point, x, now, Instant::now())
    }

    /// `publish` for every `(point, value)` of one datagram: one lock and one clock read for all of them,
    /// so every tag of the datagram gets the same timestamp and hold time. `plant` is the plant time it carries: a device that
    /// went back takes nothing from the plant of before.
    pub fn publish_all<'a>(
        &self,
        pts: impl IntoIterator<Item = (&'a str, f64)>,
        now: u64,
        plant: Option<PlantTime>,
    ) {
        let (mut s, at) = (lock(&self.0), Instant::now());
        if s.past.as_mut().is_some_and(|p| !p.hears(plant)) {
            return;
        }
        for (point, x) in pts {
            put(&mut s, point, x, now, at);
        }
    }

    /// `publish` with the clock the hold runs on passed in.
    pub fn publish_at(&self, point: &str, x: f64, now: u64, at: Instant) -> bool {
        put(&mut lock(&self.0), point, x, now, at)
    }
}

fn put(s: &mut Inner, point: &str, x: f64, now: u64, at: Instant) -> bool {
    let Some(p) = s.points.get_mut(point) else {
        s.dropped += 1;
        return false;
    };
    let Some(value) = from_wire(kind_of(p.value), x) else {
        s.dropped += 1;
        return false;
    };
    match p.hold.take() {
        Some((held, until)) if at < until && !same(&held, &value) => p.hold = Some((held, until)),
        _ => {
            p.value = value;
            p.ts = now;
        }
    }
    true
}

impl Store {
    /// Published values dropped so far (unknown point or wrong kind).
    pub fn dropped(&self) -> u64 {
        lock(&self.0).dropped
    }

    /// Every tag and its current value, in declaration order.
    pub fn snapshot(&self) -> Vec<(String, Value)> {
        let s = lock(&self.0);
        s.order
            .iter()
            .filter_map(|t| Some((t.clone(), s.get(t)?)))
            .collect()
    }

    /// `(tag, point name)` of every tag that stands for a point of the provider.
    pub fn points(&self) -> Vec<(String, String)> {
        let s = lock(&self.0);
        s.alias
            .iter()
            .map(|(t, p)| (t.clone(), p.clone()))
            .collect()
    }

    /// Queued external writes for output `owner`: `(tag, point, value)` for the points it lists and the points no output lists.
    /// Binary points first, then analog, each in tag order (stock's `OutputModule` batch order; ww-d7p).
    pub fn pending(&self, owner: usize) -> Vec<(String, String, Value)> {
        self.pending_where(|o| o.is_none_or(|&o| o == owner))
    }

    /// `pending`, but only the points that list `owner` (a HELICS command carries no unowned point).
    pub fn pending_owned(&self, owner: usize) -> Vec<(String, String, Value)> {
        self.pending_where(|o| o == Some(&owner))
    }

    fn pending_where(&self, keep: impl Fn(Option<&usize>) -> bool) -> Vec<(String, String, Value)> {
        let mut s = lock(&self.0);
        let mut out: Vec<_> = s
            .queue
            .iter()
            .filter_map(|(tag, v)| {
                let point = s.alias.get(tag)?;
                keep(s.owner.get(point)).then(|| (tag.clone(), point.clone(), *v))
            })
            .collect();
        out.sort_by_key(|(_, _, v)| matches!(v, Value::Analog(_))); // stable
        for (tag, _, v) in &out {
            if let Some(&seq) = s.noted.get(tag) {
                s.sent.insert(tag.clone(), (seq, *v)); // from here on the provider may queue it
            }
        }
        out
    }

    /// The provider accepted `v` for `tag`: set the point, and clear the queue entry unless a newer write replaced it.
    /// The point then holds `v` against stale stream values (see `publish`); a newer ACK replaces the hold.
    pub fn ack(&self, tag: &str, v: Value) {
        self.ack_at(tag, v, Instant::now());
    }

    /// `ack` with the clock the hold runs on passed in.
    pub fn ack_at(&self, tag: &str, v: Value, at: Instant) {
        let mut s = lock(&self.0);
        if let Some(point) = s.alias.get(tag).cloned() {
            if let Some(p) = s.points.get_mut(&point) {
                p.value = v;
                p.hold = Some((v, at + ACK_HOLD));
            }
        }
        s.forget(tag, v, State::Acked, "");
    }

    /// The provider rejected `v` for `tag`: stock drops it from the queue and applies it all the same (ww-a7r: with a provider that
    /// answers `ERR=` the datastore holds the written value at once, so a DNP3 input on the same tag reads it and an output status
    /// keeps it). The point takes `v` with no hold; the queue entry goes unless a newer write replaced it.
    pub fn reject(&self, tag: &str, v: Value) {
        self.reject_why(tag, v, "provider rejected it");
    }

    /// `reject`, with the provider's words for the ledger.
    pub fn reject_why(&self, tag: &str, v: Value, why: &str) {
        let mut s = lock(&self.0);
        if s.queue.get(tag).is_some_and(|q| same(q, &v)) {
            if let Some(p) = s.alias.get(tag).cloned().and_then(|a| s.points.get_mut(&a)) {
                p.value = v;
            }
        }
        s.forget(tag, v, State::Rejected, why);
    }

    /// End of cycle: queued writes to device-local tags take effect.
    pub fn apply_internal(&self) {
        let mut s = lock(&self.0);
        let queue = std::mem::take(&mut s.queue);
        for (tag, v) in queue {
            match s.internal.get_mut(&tag) {
                Some(slot) => {
                    *slot = v;
                    if let Some(seq) = s.noted.remove(&tag) {
                        s.ledger.set_state(seq, State::Acked, LOCAL);
                    }
                }
                None => {
                    s.queue.insert(tag, v);
                }
            }
        }
    }
}

impl Inner {
    fn get(&self, tag: &str) -> Option<Value> {
        match self.alias.get(tag) {
            Some(point) => Some(self.points.get(point)?.value),
            None => self.internal.get(tag).copied(),
        }
    }

    /// Erase the queue entry iff it still holds `v` (compare-and-erase, SPEC 3.2). An entry that never compared equal (a NaN) would
    /// be sent to the provider for ever.
    /// The ledger entry of that write, if any, ends in `state`.
    fn forget(&mut self, tag: &str, v: Value, state: State, why: &str) {
        let old = self.replaced.entry(tag.to_string()).or_default();
        if let Some(i) = old.iter().position(|(_, fv)| same(fv, &v)) {
            let (seq, _) = old.remove(i);
            self.ledger.set_state(seq, state, why);
            if old.is_empty() {
                self.replaced.remove(tag);
            }
            return; // the answer belongs to that in-flight write: a queued write of the same value was not sent yet
        }
        if old.is_empty() {
            self.replaced.remove(tag);
        }
        if self.queue.get(tag).is_some_and(|q| same(q, &v)) {
            self.queue.remove(tag);
            if let Some(seq) = self.noted.remove(tag) {
                self.ledger.set_state(seq, state, why);
            }
        }
    }

    /// Queue `v`. A ledger entry of the write it replaces ends as rejected: that value will never reach the provider.
    /// Unless that write is in flight: the provider may queue it, so its entry waits for the answer (`replaced`).
    fn enqueue(&mut self, tag: &str, v: Value) {
        self.queue.insert(tag.to_string(), v);
        let Some(old) = self.noted.remove(tag) else {
            return;
        };
        match self.sent.remove(tag) {
            Some((seq, fv)) if seq == old => {
                self.replaced
                    .entry(tag.to_string())
                    .or_default()
                    .push((old, fv));
            }
            _ => self.ledger.set_state(old, State::Rejected, REPLACED),
        }
    }

    /// A write of `v` to a device-local tag that holds `cur`, with nothing queued for it, changes nothing.
    fn is_noop(&self, tag: &str, cur: Value, v: Value) -> bool {
        !self.alias.contains_key(tag) && !self.queue.contains_key(tag) && same(&cur, &v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::new(Layout {
            points: vec![
                ("in.a".into(), Kind::Analog, None),
                ("in.b".into(), Kind::Binary, None),
                ("out.a".into(), Kind::Analog, Some(0)),
                ("out2.a".into(), Kind::Analog, Some(1)),
            ],
            external: vec![
                ("ta".into(), "in.a".into()),
                ("tb".into(), "in.b".into()),
                ("to".into(), "out.a".into()),
                ("to2".into(), "out2.a".into()),
            ],
            internal: vec![
                ("n".into(), Value::Analog(7.0)),
                ("s".into(), Value::Binary(true)),
            ],
        })
    }

    #[test]
    fn many_reads_match_single_reads() {
        let s = store();
        let tags = ["ta", "tb", "n", "s", "nope"];
        assert_eq!(s.get_many(tags), tags.map(|t| s.get(t)).to_vec());
        assert_eq!(
            s.get_many(["n", "s"]),
            [Some(Value::Analog(7.0)), Some(Value::Binary(true))]
        );
    }

    #[test]
    fn typed_reads() {
        let s = store();
        assert_eq!(s.get_f64("ta"), Some(0.0));
        assert_eq!(s.get_bool("tb"), Some(false));
        assert_eq!(s.get_f64("tb"), None);
        assert_eq!(s.get_bool("ta"), None);
        assert_eq!(s.get_f64("n"), Some(7.0));
        assert_eq!(s.get_bool("s"), Some(true));
        assert_eq!(s.get("nope"), None);
        assert_eq!(s.kind("tb"), Some(Kind::Binary));
        assert_eq!(s.kind("n"), Some(Kind::Analog));
        assert_eq!(s.kind("nope"), None);
    }

    /// ww-1df.52: `read` is `get` and `timestamp` in one go, for an external tag, an internal one and an unknown one.
    #[test]
    fn read_is_get_and_timestamp_together() {
        let s = store();
        assert!(s.publish("in.a", 2.5, 99));
        for tag in ["ta", "tb", "n", "s", "nope"] {
            assert_eq!(s.read(tag), (s.get(tag), s.timestamp(tag)), "{tag}");
        }
        assert_eq!(s.read("ta"), (Some(Value::Analog(2.5)), Some(99)));
        assert_eq!(s.read("n").1, None, "an internal tag has no time");
    }

    #[test]
    fn publish_sets_value_and_time_and_drops_mismatches() {
        let s = store();
        assert!(s.publish("in.a", 2.5, 99));
        assert_eq!(s.get_f64("ta"), Some(2.5));
        assert_eq!(s.timestamp("ta"), Some(99));
        assert_eq!(s.timestamp("n"), None);
        assert_eq!(s.timestamp("nope"), None);
        assert!(!s.publish("in.b", 2.0, 100));
        assert!(!s.publish("in.b", 0.5, 100));
        assert!(!s.publish("nope", 1.0, 100));
        assert_eq!(s.dropped(), 3);
        assert_eq!(s.get_bool("tb"), Some(false));
        assert_eq!(s.get_f64("ta"), Some(2.5));
        assert_eq!(s.timestamp("ta"), Some(99));
        assert_eq!(s.timestamp("tb"), Some(0));
        assert!(s.publish("in.b", 1.0, 101));
        assert!(s.publish("in.b", 0.0, 102));
        assert_eq!(s.get_bool("tb"), Some(false));
        assert!(s.publish("in.b", 1.0, 103));
        assert_eq!(s.get_bool("tb"), Some(true));
    }

    #[test]
    fn write_queues_without_touching_the_store() {
        let s = store();
        assert_eq!(
            s.write("nope", Value::Analog(1.0)),
            Err(WriteError::UnknownTag)
        );
        assert_eq!(
            s.write("ta", Value::Binary(true)),
            Err(WriteError::WrongKind)
        );
        assert_eq!(
            s.write("n", Value::Binary(true)),
            Err(WriteError::WrongKind)
        );
        assert!(!s.is_queued("ta"));
        s.write("ta", Value::Analog(3.0)).unwrap();
        assert!(s.is_queued("ta"));
        assert_eq!(s.get_f64("ta"), Some(0.0));
    }

    #[test]
    fn write_if_queued_loses_to_a_write_that_landed_first() {
        let s = store();
        assert_eq!(s.write_if_queued("to", Value::Analog(1.0), None), Ok(true));
        // a second caller still believes nothing is queued
        assert_eq!(s.write_if_queued("to", Value::Analog(2.0), None), Ok(false));
        assert_eq!(s.queued("to"), Some(Value::Analog(1.0)));
        assert_eq!(
            s.write_if_queued("to", Value::Analog(3.0), Some(Value::Analog(1.0))),
            Ok(true)
        );
        assert_eq!(s.queued("to"), Some(Value::Analog(3.0)));
    }

    #[test]
    fn ack_sets_the_point_and_erases_only_the_same_value() {
        let s = store();
        s.write("to", Value::Analog(1.0)).unwrap();
        s.write("to", Value::Analog(2.0)).unwrap();
        s.ack("to", Value::Analog(1.0)); // a stale send: the newer write stays queued
        assert_eq!(s.get_f64("to"), Some(1.0));
        assert!(s.is_queued("to"));
        s.ack("to", Value::Analog(2.0));
        assert_eq!(s.get_f64("to"), Some(2.0));
        assert!(!s.is_queued("to"));
        s.ack("n", Value::Analog(9.0)); // not an external tag: nothing to set
        assert_eq!(s.get_f64("n"), Some(7.0));
    }

    #[test]
    fn reject_drops_only_the_same_value_and_applies_it() {
        let s = store();
        s.write("to", Value::Analog(1.0)).unwrap();
        s.reject("to", Value::Analog(5.0));
        assert!(s.is_queued("to"));
        assert_eq!(s.get_f64("to"), Some(0.0));
        s.reject("to", Value::Analog(1.0));
        assert!(!s.is_queued("to"));
        assert_eq!(s.get_f64("to"), Some(1.0), "applied all the same");
    }

    #[test]
    fn health_counts_cycles_queue_and_tags() {
        let s = store();
        assert_eq!(
            s.health(),
            Health {
                cycles: 0,
                provider_ok: false,
                queued: 0,
                tags: 6
            }
        );
        s.write("to", Value::Analog(1.0)).unwrap();
        s.cycle_done(true);
        s.cycle_done(false);
        assert_eq!(
            s.health(),
            Health {
                cycles: 2,
                provider_ok: false,
                queued: 1,
                tags: 6
            }
        );
    }

    fn states(s: &Store) -> Vec<(u64, State, String)> {
        s.log_since(0)
            .into_iter()
            .map(|e| (e.seq, e.state, e.reason))
            .collect()
    }

    #[test]
    fn write_via_adds_a_queued_entry_and_write_adds_none() {
        let s = store();
        s.write("to", Value::Analog(1.0)).unwrap();
        assert!(s.log_since(0).is_empty());
        assert_eq!(
            s.write_via("nope", Value::Analog(1.0), "me", "tui"),
            Err(WriteError::UnknownTag)
        );
        assert_eq!(
            s.write_via("tb", Value::Analog(1.0), "me", "tui"),
            Err(WriteError::WrongKind)
        );
        assert!(s.log_since(0).is_empty(), "a refused write is not logged");
        s.write_via("to", Value::Analog(2.0), "me", "tui").unwrap();
        let e = &s.log_since(0)[0];
        assert_eq!((e.by.as_str(), e.via, e.tag.as_str()), ("me", "tui", "to"));
        assert_eq!((e.value, e.state), (Value::Analog(2.0), State::Queued));
    }

    /// The states follow the real paths: ACK, ERR (with the reason), no reply, a newer write, end of cycle.
    #[test]
    fn ledger_states() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.write_via("to2", Value::Analog(2.0), "a", "tui").unwrap();
        s.write_via("ta", Value::Analog(3.0), "a", "tui").unwrap();
        s.write_via("n", Value::Analog(4.0), "a", "tui").unwrap();
        s.ack("to", Value::Analog(1.0));
        s.reject_why("to2", Value::Analog(2.0), "bad tag");
        s.no_reply(["ta", "nope"]);
        s.apply_internal();
        let got = states(&s);
        assert_eq!(got[0], (1, State::Acked, "".into()));
        assert_eq!(got[1], (2, State::Rejected, "bad tag".into()));
        assert_eq!(got[2].1, State::NoReply);
        assert_eq!(got[3], (4, State::Acked, "local".into()));
        assert!(s.is_queued("ta"), "no reply leaves it queued");
        s.ack("ta", Value::Analog(3.0));
        assert_eq!(states(&s)[2].1, State::Acked, "a later ACK wins");
    }

    #[test]
    fn plain_reject_has_a_reason_and_a_stale_ack_leaves_the_entry() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.ack("to", Value::Analog(9.0)); // not the queued value
        assert_eq!(states(&s)[0].1, State::Queued);
        s.reject("to", Value::Analog(1.0));
        assert_eq!(
            states(&s)[0],
            (1, State::Rejected, "provider rejected it".into())
        );
    }

    #[test]
    fn a_newer_write_rejects_the_entry_it_replaces() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.write_via("to", Value::Analog(2.0), "a", "tui").unwrap();
        s.ack("to", Value::Analog(1.0)); // stale send: must not touch entry 2
        let got = states(&s);
        assert_eq!(
            got[0],
            (1, State::Rejected, "replaced by a newer write".into())
        );
        assert_eq!(got[1].1, State::Queued);
        s.write("to", Value::Analog(3.0)).unwrap(); // a plain write replaces too
        assert_eq!(states(&s)[1].1, State::Rejected);
        assert_eq!(
            s.write_if_queued("to", Value::Analog(4.0), Some(Value::Analog(3.0))),
            Ok(true)
        );
        s.write_via("to2", Value::Analog(5.0), "a", "tui").unwrap();
        s.write_if_queued("to2", Value::Analog(6.0), Some(Value::Analog(5.0)))
            .unwrap();
        assert_eq!(states(&s)[2].1, State::Rejected);
    }

    #[test]
    fn a_write_replaced_while_in_flight_still_gets_the_provider_answer() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.pending(0); // sent
        s.write_via("to", Value::Analog(2.0), "a", "tui").unwrap();
        assert_eq!(states(&s)[0].1, State::Queued, "the provider has it");
        s.ack("to", Value::Analog(1.0));
        let got = states(&s);
        assert_eq!((got[0].1, got[1].1), (State::Acked, State::Queued));
        s.pending(0);
        s.write_via("to", Value::Analog(3.0), "a", "tui").unwrap();
        s.reject_why("to", Value::Analog(2.0), "bad");
        assert_eq!(states(&s)[1], (2, State::Rejected, "bad".into()));
        s.pending(0);
        s.write_via("to", Value::Analog(4.0), "a", "tui").unwrap();
        s.no_reply(["to"]); // never answered: the replaced write never arrived
        assert_eq!(states(&s)[2].1, State::Rejected);
    }

    #[test]
    fn an_answer_for_a_replaced_write_does_not_answer_an_equal_queued_write() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.pending(0); // A in flight
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap(); // B, same value, replaces A
        s.ack("to", Value::Analog(1.0)); // the answer to A
        let got = states(&s);
        assert_eq!((got[0].1, got[1].1), (State::Acked, State::Queued));
        assert!(s.is_queued("to"));
        s.pending(0);
        s.ack("to", Value::Analog(1.0)); // the answer to B
        assert_eq!(states(&s)[1].1, State::Acked);
        assert!(!s.is_queued("to"));
    }

    #[test]
    fn two_writes_replaced_in_flight_each_keep_their_ledger_entry() {
        let s = store();
        s.write_via("to", Value::Analog(1.0), "a", "tui").unwrap();
        s.pending(0); // A in flight
        s.write_via("to", Value::Analog(2.0), "a", "tui").unwrap(); // B replaces A
        s.pending(0); // B in flight
        s.write_via("to", Value::Analog(3.0), "a", "tui").unwrap(); // C replaces B
        s.ack("to", Value::Analog(1.0));
        s.reject_why("to", Value::Analog(2.0), "bad");
        let got = states(&s);
        assert_eq!(got[0].1, State::Acked);
        assert_eq!(got[1], (2, State::Rejected, "bad".into()));
        assert_eq!(got[2].1, State::Queued);
    }

    #[test]
    fn a_device_local_write_that_changes_nothing_is_logged_and_queues_nothing() {
        let s = store();
        s.write_via("n", Value::Analog(7.0), "a", "tui").unwrap();
        assert!(!s.is_queued("n"));
        let got = s.log_since(0);
        assert_eq!(states(&s), [(1, State::Acked, "local".into())]);
        assert_eq!((got[0].by.as_str(), got[0].via), ("a", "tui"));
        assert_eq!(
            (got[0].tag.as_str(), got[0].value),
            ("n", Value::Analog(7.0))
        );
        // back to the stored value: a real write, it replaces the queued one
        s.write_via("n", Value::Analog(1.0), "a", "tui").unwrap();
        s.write_via("n", Value::Analog(7.0), "a", "tui").unwrap();
        assert_eq!(s.log_since(0).len(), 3);
        assert_eq!(s.queued("n"), Some(Value::Analog(7.0)));
        s.write_via("to", Value::Analog(0.0), "a", "tui").unwrap(); // a provider tag: always sent
        assert_eq!(s.log_since(0).len(), 4);
        assert!(s.is_queued("to"));
    }

    #[test]
    fn pending_is_per_owner_plus_unowned_and_external_only() {
        let s = store();
        for t in ["ta", "to", "to2"] {
            s.write(t, Value::Analog(1.0)).unwrap();
        }
        s.write("n", Value::Analog(1.0)).unwrap();
        let names = |o| {
            s.pending(o)
                .into_iter()
                .map(|(t, p, _)| format!("{t}={p}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(0), ["ta=in.a", "to=out.a"]);
        assert_eq!(names(1), ["ta=in.a", "to2=out2.a"]);
        assert_eq!(s.pending(0)[1].2, Value::Analog(1.0));
    }

    #[test]
    fn pending_owned_skips_unowned_points() {
        let s = store();
        for t in ["ta", "to", "to2"] {
            s.write(t, Value::Analog(1.0)).unwrap();
        }
        let names = |o| {
            s.pending_owned(o)
                .into_iter()
                .map(|(t, _, _)| t)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(0), ["to"]);
        assert_eq!(names(1), ["to2"]);
        assert!(names(2).is_empty());
    }

    #[test]
    fn pending_lists_binaries_before_analogs() {
        let s = store();
        s.write("ta", Value::Analog(1.0)).unwrap();
        s.write("tb", Value::Binary(true)).unwrap();
        s.write("to", Value::Analog(1.0)).unwrap();
        let tags: Vec<_> = s.pending(0).into_iter().map(|(t, _, _)| t).collect();
        assert_eq!(tags, ["tb", "ta", "to"]);
    }

    #[test]
    fn update_shows_both_values_and_queues_the_answer_of_the_right_kind() {
        let s = store();
        s.write("n", Value::Analog(5.0)).unwrap();
        let was = s.get("n").unwrap();
        let seen = Some((was, Some(Value::Analog(5.0))));
        let mut shown = None;
        s.update("n", |now, queued, _| {
            shown = Some((now, queued));
            Some(Value::Analog(8.0))
        });
        assert_eq!(shown, seen);
        assert_eq!(s.queued("n"), Some(Value::Analog(8.0)));
        s.update("n", |_, _, _| None);
        s.update("n", |_, _, _| Some(Value::Binary(true)));
        assert_eq!(s.queued("n"), Some(Value::Analog(8.0)));
        s.update("nope", |_, _, _| panic!("no such tag"));
        assert!(!s.is_queued("nope"));
    }

    #[test]
    fn a_command_is_shown_until_it_is_taken_and_a_plain_write_is_none() {
        let s = store();
        let look = |take: bool| {
            let mut seen = None;
            s.update("s", |_, _, asked| {
                seen = asked.map(|(v, _)| v);
                if take {
                    *asked = None;
                }
                None
            });
            seen
        };
        let on = Value::Binary(true);
        s.write("s", on).unwrap();
        assert_eq!(look(false), None);
        assert!(s.command("s", Value::Analog(1.0)).is_err());
        assert_eq!(look(false), None, "a refused one counts for nothing");
        s.command("s", on).unwrap();
        assert_eq!(look(false), Some(on));
        assert_eq!(look(true), Some(on));
        assert_eq!(look(false), None);
        // an operator write that changes nothing queues nothing, and is a command all the same
        s.apply_internal();
        s.write_via("s", on, "me", "tui").unwrap();
        assert!(!s.is_queued("s"));
        assert_eq!(look(true), Some(on));
    }

    #[test]
    fn apply_internal_moves_only_local_tags() {
        let s = store();
        s.write("n", Value::Analog(1.5)).unwrap();
        s.write("to", Value::Analog(4.0)).unwrap();
        s.apply_internal();
        assert_eq!(s.get_f64("n"), Some(1.5));
        assert!(!s.is_queued("n"));
        assert!(s.is_queued("to"));
        assert_eq!(s.get_f64("to"), Some(0.0));
    }

    #[test]
    fn snapshot_is_in_declaration_order() {
        let s = store();
        s.publish("in.b", 1.0, 1);
        let snap = s.snapshot();
        let names: Vec<_> = snap.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(names, ["ta", "tb", "to", "to2", "n", "s"]);
        assert_eq!(snap[1].1, Value::Binary(true));
    }

    #[test]
    fn shared_point_name_shares_one_value() {
        let s = Store::new(Layout {
            points: vec![
                ("p".into(), Kind::Analog, None),
                ("p".into(), Kind::Binary, Some(0)),
            ],
            external: vec![("i".into(), "p".into()), ("o".into(), "p".into())],
            internal: vec![],
        });
        s.publish("p", 4.0, 1);
        assert_eq!(s.get_f64("o"), Some(4.0));
        assert_eq!(s.pending(5).len(), 0);
    }

    #[test]
    fn a_nan_write_is_cleared_by_its_ack_but_a_newer_value_stays() {
        let s = store();
        s.write("ta", Value::Analog(f64::NAN)).unwrap();
        s.ack("ta", Value::Analog(f64::NAN));
        assert!(!s.is_queued("ta"));
        s.write("ta", Value::Analog(f64::NAN)).unwrap();
        s.write("ta", Value::Analog(1.0)).unwrap();
        s.ack("ta", Value::Analog(f64::NAN));
        assert!(s.is_queued("ta"));
        s.reject("ta", Value::Analog(1.0));
        assert!(!s.is_queued("ta"));
    }

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn a_stale_publish_after_the_ack_keeps_the_acked_value_and_timestamp() {
        let (s, t0) = (store(), Instant::now());
        s.publish("out.a", 1.0, 5);
        s.ack_at("to", Value::Analog(2.0), t0);
        assert!(s.publish_at("out.a", 1.0, 6, ms(t0, 100)));
        assert_eq!((s.get_f64("to"), s.timestamp("to")), (Some(2.0), Some(5)));
        assert_eq!(s.dropped(), 0);
        assert!(s.publish_at("out.a", 1.0, 7, ms(t0, 1999)));
        assert_eq!(s.get_f64("to"), Some(2.0));
    }

    #[test]
    fn a_confirming_publish_clears_the_hold() {
        let (s, t0) = (store(), Instant::now());
        s.ack_at("to", Value::Analog(2.0), t0);
        s.publish_at("out.a", 2.0, 6, ms(t0, 100));
        assert_eq!((s.get_f64("to"), s.timestamp("to")), (Some(2.0), Some(6)));
        s.publish_at("out.a", 3.0, 7, ms(t0, 200)); // another writer, not held any more
        assert_eq!(s.get_f64("to"), Some(3.0));
    }

    #[test]
    fn after_the_deadline_the_stream_wins() {
        let (s, t0) = (store(), Instant::now());
        s.ack_at("to", Value::Analog(2.0), t0);
        s.publish_at("out.a", 1.0, 6, ms(t0, 2000));
        assert_eq!((s.get_f64("to"), s.timestamp("to")), (Some(1.0), Some(6)));
        s.ack_at("to", Value::Analog(2.0), t0);
        s.publish_at("out.a", 1.0, 7, ms(t0, 1999));
        assert_eq!(s.get_f64("to"), Some(2.0));
    }

    #[test]
    fn a_newer_ack_replaces_the_hold() {
        let (s, t0) = (store(), Instant::now());
        s.ack_at("to", Value::Analog(2.0), t0);
        s.ack_at("to", Value::Analog(3.0), ms(t0, 1500));
        s.publish_at("out.a", 2.0, 6, ms(t0, 2500)); // the old hold would have ended; the new one has not
        assert_eq!(s.get_f64("to"), Some(3.0));
        s.publish_at("out.a", 2.0, 7, ms(t0, 3500));
        assert_eq!(s.get_f64("to"), Some(2.0));
    }

    #[test]
    fn a_nan_stream_value_confirms_a_nan_ack() {
        let (s, t0) = (store(), Instant::now());
        s.ack_at("to", Value::Analog(f64::NAN), t0);
        s.publish_at("out.a", f64::NAN, 6, ms(t0, 100));
        assert_eq!(s.timestamp("to"), Some(6));
        s.publish_at("out.a", 4.0, 7, ms(t0, 200));
        assert_eq!(s.get_f64("to"), Some(4.0));
    }

    #[test]
    fn a_binary_point_is_held_too_and_a_bad_value_is_still_dropped() {
        let s = Store::new(Layout {
            points: vec![("p".into(), Kind::Binary, Some(0))],
            external: vec![("c".into(), "p".into())],
            internal: vec![],
        });
        let t0 = Instant::now();
        s.ack_at("c", Value::Binary(true), t0);
        s.publish_at("p", 0.0, 1, ms(t0, 10));
        assert_eq!(s.get_bool("c"), Some(true));
        assert!(!s.publish_at("p", 7.0, 2, ms(t0, 10)));
        assert_eq!(s.dropped(), 1);
        assert_eq!(s.get_bool("c"), Some(true));
        s.publish_at("p", 1.0, 3, ms(t0, 20));
        s.publish_at("p", 0.0, 4, ms(t0, 30));
        assert_eq!(s.get_bool("c"), Some(false));
    }
}
