//! The live link of a range: one poll thread reads the provider (`READ=`), each field device (`STATUS`) and the tags of
//! each OPC UA gateway (`READ=` on its control port), and tells the browser through one broadcast of events. Nothing opens a socket before Connect, only while an SSE client listens, and
//! only to addresses the range lists. Requests time out after 1 s and at most 16 run at once, so a dead host costs one
//! timeout and blocks no other host.

use super::range::{health, Health, RNode, Range};
use super::range_source::{Read, Recent, Source, Sources};
use crate::probe::rows_of;
use crate::pull::{read_chunk, requests, update_msg};
use crate::transport::Requester;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;

/// Timeout of each request.
pub const TIMEOUT_MS: i32 = 1000;
/// Requests in flight at most.
pub const IN_FLIGHT: usize = 16;
const PERIOD: Duration = Duration::from_millis(500);
/// A `values` event goes out at most 4 times a second.
const VALUES_EVERY_MS: u64 = 250;
/// After a write is acked, tags are watched for this long.
const WINDOW_MS: u64 = 10_000;
/// Moved tags listed for each write.
const TOP: usize = 5;
/// Events kept for `GET /api/range/events`.
pub const LOG_CAP: usize = 500;
/// How far back `GET /api/range/history` reaches.
pub const HIST_MS: u64 = 120_000;
/// Points kept for each tag: a `values` event goes out 4 times a second at most.
pub const HIST_CAP: usize = 480;

/// How Studio reaches a node. The real one opens a ZMTP requester; tests use fakes.
pub trait Connector: Send + Sync {
    fn open(&self, endpoint: &str) -> Result<Box<dyn Requester>, String>;
    /// A TCP connect to `endpoint` (`tcp://host:port`) that sends nothing.
    fn reach(&self, endpoint: &str) -> Result<(), String>;
}

pub struct Net;

/// At most `IN_FLIGHT` requests of the hub run at once, whoever asks: the poll, a test, a sync or a reach.
struct Sem {
    free: Mutex<usize>,
    cv: Condvar,
}

/// A permit of the `Sem`, given back on drop.
struct Permit<'a>(&'a Sem);

impl Sem {
    fn take(&self) -> Permit<'_> {
        let mut n = self
            .cv
            .wait_while(self.free.lock().unwrap(), |n| *n == 0)
            .unwrap();
        *n -= 1;
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap() += 1;
        self.0.cv.notify_one();
    }
}

/// A requester whose calls each hold a permit.
struct Limited(Box<dyn Requester>, Arc<Sem>);

impl Requester for Limited {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let _p = self.1.take();
        self.0.call(req)
    }
}

/// The socket the poll keeps for one address. The lock holds a request and its reply together.
type Slot = Arc<Mutex<Option<Box<dyn Requester>>>>;

/// A requester on a kept socket. A socket that failed (a REQ is stuck after a lost reply) is dropped, so the next call
/// opens a new one.
struct Kept {
    conn: Arc<dyn Connector>,
    at: String,
    slot: Slot,
}

impl Requester for Kept {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let mut slot = self.slot.lock().unwrap();
        let mut q = match slot.take() {
            Some(q) => q,
            None => self.conn.open(&self.at)?,
        };
        let res = q.call(req);
        if res.is_ok() {
            *slot = Some(q);
        }
        res
    }
}

/// The reply of a device to `req`.
fn ask(q: Result<Box<dyn Requester>, String>, req: &str) -> Result<String, String> {
    update_msg(&q?.call(req.as_bytes())?)
}

/// What a field device says about itself (`STATUS`).
fn status_of(q: Result<Box<dyn Requester>, String>) -> Result<Value, String> {
    serde_json::from_str(&ask(q, "STATUS")?).map_err(|e| e.to_string())
}

/// `tcp://<ip>:<port>` as an address. A name is refused: a range can come from a POST, and a name would make Studio do a
/// DNS lookup for whoever wrote the range.
pub fn tcp_ip(endpoint: &str) -> Result<std::net::SocketAddr, String> {
    (endpoint.strip_prefix("tcp://"))
        .and_then(|a| a.parse().ok())
        .ok_or_else(|| format!("{endpoint} is not tcp://<ip address>:<port>"))
}

/// Make the close of `s` a reset. minimega 3.4.0 tells the guest about a reset, not about a normal close, so a connection through
/// `mm cc tunnel` stays open in the guest and holds the one master a DNP3 device has room for.
pub(super) fn close_with_reset(s: &std::net::TcpStream) {
    let _ = socket2::SockRef::from(s).set_linger(Some(Duration::ZERO));
}

impl Connector for Net {
    fn open(&self, endpoint: &str) -> Result<Box<dyn Requester>, String> {
        tcp_ip(endpoint)?;
        crate::transport::requester(endpoint, TIMEOUT_MS)
    }

    fn reach(&self, endpoint: &str) -> Result<(), String> {
        let sa = tcp_ip(endpoint)?;
        std::net::TcpStream::connect_timeout(&sa, Duration::from_millis(TIMEOUT_MS as u64))
            .map(|s| close_with_reset(&s))
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RangeEvent {
    Status {
        host: String,
        state: Health,
        detail: String,
    },
    /// Only the tags that changed.
    Values { values: BTreeMap<String, f64> },
    /// A write in the ledger of a field device, or one that Studio sent to the provider for `host` (`source` is `studio`). It comes
    /// again, with the same `seq`, when its state or its source changes.
    Write {
        seq: u64,
        t_ms: u64,
        host: String,
        by: String,
        via: String,
        tag: String,
        /// The name that the provider has for `tag`, when it is another one.
        #[serde(skip_serializing_if = "Option::is_none")]
        point: Option<String>,
        value: Value,
        state: String,
        #[serde(skip_serializing_if = "String::is_empty")]
        reason: String,
        /// Only for a command that repeats the value the tag held: the `seq` of the first one of the run, and how many there
        /// were. The event replaces the one of the same host, tag and `first`.
        #[serde(skip_serializing_if = "Option::is_none")]
        first: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        count: Option<u64>,
        /// Where the write came from. The event comes again when Studio learns more.
        source: Source,
    },
    /// A tag that moved after the write `write_seq` of `host` (observed change, not proof of cause).
    Moved {
        write_seq: u64,
        host: String,
        tag: String,
        before: f64,
        after: f64,
        dt_ms: u64,
        /// The change as a fraction of the span of the tag: the rank of the tag among the moved ones.
        rel: f64,
        /// No model says that the tag depends on the written one: it only moved in the time after the write.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        by_time: bool,
    },
    /// A host that has no business with the decoy `host` contacted it. It comes again, with the new count, when it does it again:
    /// that event replaces the one of the same `host`, `from` and `via`.
    Contact {
        host: String,
        from: String,
        via: String,
        first_ms: u64,
        t_ms: u64,
        count: u64,
    },
    /// So many writes came to `host` between two polls that `count` of them left its ledger unread.
    Missed { host: String, count: u64 },
    /// A client fell behind: it must load the range again.
    Resync,
}

type Run<'a> = (&'a str, &'a str, &'a str, u64);

impl RangeEvent {
    /// What a repeated command, or a contact that came again, shares with the event it replaces.
    fn run(&self) -> Option<Run<'_>> {
        match self {
            RangeEvent::Write {
                host, tag, first, ..
            } => Some((host, tag, "", (*first)?)),
            RangeEvent::Contact {
                host, from, via, ..
            } => Some((host, from, via, 0)),
            _ => None,
        }
    }
}

/// Before a repeated command or a contact goes into the log: the event it replaces goes, and these fill at most a quarter of the
/// log, so a client that repeats many tags in a loop leaves the other events in it.
fn make_room(log: &mut VecDeque<Stamped>, run: Option<Run>) {
    if run.is_none() {
        return;
    }
    log.retain(|old| old.ev.run() != run);
    let repeats = log.iter().filter(|e| e.ev.run().is_some()).count();
    if repeats >= LOG_CAP / 4 {
        let oldest = log.iter().position(|e| e.ev.run().is_some());
        if let Some(i) = oldest {
            log.remove(i);
        }
    }
}

/// An event with its number. The number grows by one for each event, so `since=<n>` can ask for the rest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stamped {
    pub n: u64,
    #[serde(flatten)]
    pub ev: RangeEvent,
}

/// What a client sees for a broadcast item: a lag means `resync`.
pub fn frame(r: Result<Stamped, BroadcastStreamRecvError>) -> Stamped {
    r.unwrap_or(Stamped {
        n: 0,
        ev: RangeEvent::Resync,
    })
}

/// `READ=` every tag. Returns the numeric values and the tags whose value is not a number.
pub fn read_values(
    req: &mut dyn Requester,
    tags: &[String],
) -> Result<(BTreeMap<String, f64>, Vec<String>), String> {
    let (mut vals, mut bad) = (BTreeMap::new(), vec![]);
    for q in requests(tags) {
        for row in rows_of(&read_chunk(req, &q)?)? {
            match crate::datagram::value(&row.value) {
                Some(x) => vals.insert(row.tag, x),
                None => {
                    bad.push(row.tag);
                    None
                }
            };
        }
    }
    Ok((vals, bad))
}

/// `read_values`, except a tag the provider does not have is left out (and noted in `gone`) instead of failing the read.
pub fn read_present(
    req: &mut dyn Requester,
    tags: &[String],
    gone: &mut BTreeSet<String>,
) -> Result<BTreeMap<String, f64>, String> {
    loop {
        let want: Vec<String> = tags
            .iter()
            .filter(|t| !gone.contains(*t))
            .cloned()
            .collect();
        match read_values(req, &want) {
            Ok((vals, _)) => return Ok(vals),
            Err(e) => {
                let t = (e.split_once("Tag '")).and_then(|(_, r)| r.split_once("' not found"));
                if !t.is_some_and(|(t, _)| gone.insert(t.into())) {
                    return Err(e);
                }
            }
        }
    }
}

/// A tag that moved: from `before` to `after`, `rel` is the change as a fraction of the span of the tag.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedTag {
    pub tag: String,
    pub before: f64,
    pub after: f64,
    pub rel: f64,
}

/// The moved rule (spec 8): a tag moved if `|after - before| > max(2 % of its span, 3 x its noise, 1e-6 of its size)`. `scale` gives the
/// span and the noise of a tag. The top 5 by relative change, biggest first.
/// ponytail: by itself this is correlation. `Deps::narrow` cuts `before` to what a write can reach, when a model is known.
pub fn moved(
    before: &BTreeMap<String, f64>,
    after: &BTreeMap<String, f64>,
    scale: impl Fn(&str) -> (f64, f64),
) -> Vec<MovedTag> {
    let mut v: Vec<MovedTag> = (after.iter())
        .filter_map(|(t, &a)| {
            let b = *before.get(t)?;
            let (span, noise) = scale(t);
            let d = (a - b).abs();
            // the floor: a 1-ulp difference of a tag that never changed is not a move
            let floor = 1e-6 * b.abs().max(1.0);
            (d > (0.02 * span).max(3.0 * noise).max(floor)).then(|| MovedTag {
                tag: t.clone(),
                before: b,
                after: a,
                rel: d / span.max(floor),
            })
        })
        .collect();
    v.sort_by(|a, b| b.rel.total_cmp(&a.rel).then_with(|| a.tag.cmp(&b.tag)));
    v.truncate(TOP);
    v
}

/// Holds back value changes so the `values` event goes out 4 times a second at most, with the tags that differ from
/// what the client already has.
#[derive(Default)]
pub struct ValuesOut {
    sent: BTreeMap<String, f64>,
    pending: BTreeMap<String, f64>,
    last_ms: Option<u64>,
}

impl ValuesOut {
    pub fn feed(
        &mut self,
        now: &BTreeMap<String, f64>,
        now_ms: u64,
    ) -> Option<BTreeMap<String, f64>> {
        for (t, x) in now {
            if self.sent.get(t) == Some(x) {
                self.pending.remove(t);
            } else {
                self.pending.insert(t.clone(), *x);
            }
        }
        // a test tick can come after a later real tick: an earlier time is not due, not an overflow
        let due = self
            .last_ms
            .is_none_or(|l| now_ms.saturating_sub(l) >= VALUES_EVERY_MS);
        if self.pending.is_empty() || !due {
            return None;
        }
        self.last_ms = Some(now_ms);
        self.sent.extend(self.pending.clone());
        Some(std::mem::take(&mut self.pending))
    }
}

/// What is known of one tag: its span since Connect, and how much it jitters (mean change between two polls).
#[derive(Clone, Copy)]
struct Stat {
    min: f64,
    max: f64,
    last: f64,
    noise: f64,
}

impl Stat {
    fn new(x: f64) -> Stat {
        Stat {
            min: x,
            max: x,
            last: x,
            noise: 0.0,
        }
    }

    fn feed(&mut self, x: f64) {
        // an on/off tag does not jitter: each change of it is one, however often it was switched
        let on_off = |v: f64| v == 0.0 || v == 1.0;
        let step = match on_off(x) && on_off(self.last) {
            true => 0.0,
            false => (x - self.last).abs(),
        };
        self.noise = 0.8 * self.noise + 0.2 * step;
        (self.min, self.max, self.last) = (self.min.min(x), self.max.max(x), x);
    }
}

/// An acked write whose effect is watched.
struct Watch {
    host: String,
    seq: u64,
    start_ms: u64,
    /// When the device took the write, on the clock of the hub.
    wrote_ms: u64,
    /// The values just before the write was seen, and the noise of each tag then.
    before: BTreeMap<String, f64>,
    noise: BTreeMap<String, f64>,
    /// What each tag was when it was last listed, so a tag is listed again only when it moves on.
    listed: BTreeMap<String, f64>,
    /// `before` holds every tag, not only those that depend on the written one.
    by_time: bool,
}

/// The writes of one device that Studio has seen.
#[derive(Default)]
struct HostLog {
    last: u64,
    /// `queued` and `no_reply` entries: their state can still change.
    open: BTreeMap<u64, String>,
    uptime_ms: u64,
    /// When the last reply was read.
    read_ms: u64,
    /// The first reply of the device was read: the entries in it are history and start no watch.
    seeded: bool,
    /// The last event of each of the newest rows, by its `seq` or that of the first one of a run: a source can come later.
    shown: Recent<RangeEvent>,
}

impl Live {
    /// A new ledger entry for `tag` (not one of the history that a device shows at the first read). Tags older than the
    /// window go, so a device that streams new tag names cannot grow the map for ever.
    /// ponytail: the window starts when a poll sees the entry, so a write just before a test and not yet polled is not seen.
    fn saw_write(&mut self, tag: String, now_ms: u64, history: bool) {
        if !history {
            self.last_write
                .retain(|_, t| now_ms.saturating_sub(*t) < WINDOW_MS);
            self.last_write.insert(tag, now_ms);
        }
    }
}

impl Live {
    /// The newest read of the provider made at or before `t`, else the oldest one there is.
    fn before(&self, t: u64) -> BTreeMap<String, f64> {
        (self.snaps.iter().rev().find(|(at, _)| *at <= t))
            .or(self.snaps.front())
            .map_or_else(BTreeMap::new, |(_, v)| v.clone())
    }

    /// Remember a read of the provider; reads older than the window go.
    fn keep(&mut self, at: u64, vals: &BTreeMap<String, f64>) {
        self.snaps.push_back((at, vals.clone()));
        while self
            .snaps
            .front()
            .is_some_and(|(t, _)| at.saturating_sub(*t) > WINDOW_MS)
        {
            self.snaps.pop_front();
        }
    }
}

impl Live {
    /// Keep the changed values at time `t`. The newest point at or before the cutoff stays: it is the value at the
    /// start of the window.
    fn record(&mut self, changed: &BTreeMap<String, f64>, t: u64) {
        let cut = t.saturating_sub(HIST_MS);
        for (tag, x) in changed {
            let h = self.hist.entry(tag.clone()).or_default();
            h.push_back((t, *x));
            while h.len() > HIST_CAP || h.get(1).is_some_and(|p| p.0 <= cut) {
                h.pop_front();
            }
        }
    }
}

impl HostLog {
    /// The device started again since the last read. A lower uptime shows it, and so does one that is shorter than the time
    /// since that read: Studio does not poll while no page is open.
    fn restarted(&self, uptime_ms: u64, now_ms: u64) -> bool {
        uptime_ms < self.uptime_ms || self.read_ms + uptime_ms < now_ms
    }

    /// The `LOG=` argument: below the oldest entry that is not final yet, else the newest seq seen.
    fn since(&self) -> u64 {
        self.open.keys().next().map_or(self.last, |s| s - 1)
    }
}

#[derive(Default)]
struct Live {
    logs: BTreeMap<String, HostLog>,
    sources: Sources,
    stats: BTreeMap<String, Stat>,
    watches: Vec<Watch>,
    n: u64,
    log: VecDeque<Stamped>,
    /// Time of the last good reply of each host.
    ok_ms: BTreeMap<String, u64>,
    /// What each host was last said to be: its state, and whether the detail was `ok`. A change of error text is not news.
    shown: BTreeMap<String, (Health, bool)>,
    values: BTreeMap<String, f64>,
    /// Each tag's changes of value as (unix ms, value), oldest first, for the impact plot.
    hist: BTreeMap<String, VecDeque<(u64, f64)>>,
    /// The last values of the gateway tags, keyed `<host>:<tag>`. They stay out of the moved rule: it is for provider tags.
    gateway: BTreeMap<String, f64>,
    /// The last reads of the provider with the time of each, oldest first, for the values before a write.
    snaps: VecDeque<(u64, BTreeMap<String, f64>)>,
    out: ValuesOut,
    /// When a ledger entry for each tag was last seen, on the clock of the poll.
    last_write: BTreeMap<String, u64>,
    /// By decoy: who contacted it, by which protocol, and how often. Only what its last `STATUS` said, so it cannot grow for ever.
    contacts: BTreeMap<String, BTreeMap<(String, String), u64>>,
    /// The `seq` of the last write that Studio sent.
    own: u64,
    /// The hosts that did not answer the last time. `retry` asks them, so that `tick` does not wait for their timeout.
    silent: BTreeSet<String>,
    /// Tags the provider said it does not have: they are not asked for again (that drift shows in Sync).
    /// ponytail: kept until Studio restarts; a tag the provider gains later is read after a restart.
    gone: BTreeSet<String>,
}

pub struct RangeHub {
    conn: Arc<dyn Connector>,
    tx: broadcast::Sender<Stamped>,
    t0: Instant,
    /// Unix milliseconds at `t0`: the clock of a ledger `t_ms` is the wall clock of the device.
    wall0_ms: u64,
    /// Milliseconds added to the clock: a test moves time on without waiting.
    skew_ms: AtomicU64,
    clients: AtomicUsize,
    connected: AtomicBool,
    /// Which connect the poll thread belongs to; a thread of an older connect ends.
    epoch: AtomicU64,
    sem: Arc<Sem>,
    /// The sockets of the poll, one for each address, from its first use until the range drops the address or
    /// `disconnect`. A test, a sync or a write
    /// opens its own, so a poll that waits does not hold it up.
    /// ponytail: each holds a few file descriptors; hundreds of devices need a higher `ulimit -n`.
    kept: Mutex<BTreeMap<String, Slot>>,
    st: Mutex<Live>,
}

impl Default for RangeHub {
    fn default() -> Self {
        Self::new(Arc::new(Net))
    }
}

/// Counts an open SSE stream; polling runs while one exists.
pub struct Client(Arc<RangeHub>);

impl Drop for Client {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, SeqCst);
    }
}

/// True when `ep` is an endpoint of the range: a provider, control or protocol port of a node. A `reach` address is not.
pub fn allowed(r: &Range, ep: &str) -> bool {
    r.nodes.iter().any(|n| {
        let e = &n.endpoints;
        [e.rep.as_deref(), e.control.as_deref()]
            .into_iter()
            .flatten()
            .chain(e.protocols.iter().map(|p| p.1.as_str()))
            .any(|x| x == ep)
    })
}

impl RangeHub {
    pub fn new(conn: Arc<dyn Connector>) -> RangeHub {
        RangeHub {
            conn,
            tx: broadcast::channel(256).0,
            t0: Instant::now(),
            wall0_ms: crate::clock::now().as_millis() as u64,
            skew_ms: AtomicU64::new(0),
            clients: AtomicUsize::new(0),
            connected: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            sem: Arc::new(Sem {
                free: Mutex::new(IN_FLIGHT),
                cv: Condvar::new(),
            }),
            kept: Mutex::default(),
            st: Mutex::default(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Stamped> {
        self.tx.subscribe()
    }

    /// Milliseconds since the hub started: the clock of health and values.
    pub fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64 + self.skew_ms.load(SeqCst)
    }

    /// The unix time of hub time 0, so a test can write a ledger time on the clock of the hub.
    #[doc(hidden)]
    pub fn wall0_ms(&self) -> u64 {
        self.wall0_ms
    }

    /// Move the clock on by `ms`, for tests of what depends on time (an arm that ends).
    #[doc(hidden)]
    pub fn advance(&self, ms: u64) {
        self.skew_ms.fetch_add(ms, SeqCst);
    }

    pub fn client(self: &Arc<Self>) -> Client {
        self.clients.fetch_add(1, SeqCst);
        Client(self.clone())
    }

    pub fn connected(&self) -> bool {
        self.connected.load(SeqCst)
    }

    /// Start polling `get()`'s range, if not started. The thread ends on `disconnect`.
    pub fn connect(self: &Arc<Self>, get: impl Fn() -> Option<Arc<Range>> + Send + Sync + 'static) {
        if self.connected.swap(true, SeqCst) {
            return;
        }
        // a device may have restarted while Studio was away: read its ledger again, as history
        let mut l = self.st.lock().unwrap();
        l.logs.clear();
        l.sources = Sources::default();
        // the page of the new session has not seen the state of the last one
        l.shown.clear();
        // the plot of the new session has none of the values of the last one
        l.hist.clear();
        drop(l);
        let (me, get) = (self.epoch.fetch_add(1, SeqCst) + 1, Arc::new(get));
        for poll in [Self::tick, Self::retry] {
            let (hub, get) = (self.clone(), get.clone());
            std::thread::spawn(move || {
                while hub.connected() && hub.epoch.load(SeqCst) == me {
                    if let Some(r) = get() {
                        poll(&hub, &r, hub.now_ms());
                    }
                    std::thread::sleep(PERIOD);
                }
            });
        }
    }

    pub fn disconnect(&self) {
        self.connected.store(false, SeqCst);
        let kept = std::mem::take(&mut *self.kept.lock().unwrap());
        // off this thread: a socket has a runtime of its own, which cannot be dropped in the async route
        std::thread::spawn(move || drop(kept));
    }

    /// Disconnect, and drop all that was read from the range so far: another one takes its place. The event numbers go on.
    /// The tags written a moment ago stay: the same range can come back within `WINDOW_MS`, and its write test must still wait.
    pub fn forget(&self) {
        self.disconnect();
        let mut l = self.st.lock().unwrap();
        *l = Live {
            n: l.n,
            last_write: std::mem::take(&mut l.last_write),
            ..Default::default()
        };
    }

    /// The current health of each host. A host that never answered is `unreachable`, a host that Studio never asks (no
    /// control endpoint, not the provider) is `not_polled`.
    pub fn healths(&self, r: &Range) -> BTreeMap<String, Health> {
        let (l, now) = (self.st.lock().unwrap(), self.now_ms());
        let provider = provider_of(r).map(|p| p.0);
        r.nodes
            .iter()
            .map(|n| (n.host.clone(), node_health(&l, n, now, provider)))
            .collect()
    }

    /// True when a device ledger showed a write to `tag` less than `WINDOW_MS` before `now_ms`.
    pub fn written_recently(&self, tag: &str, now_ms: u64) -> bool {
        let l = self.st.lock().unwrap();
        (l.last_write.get(tag)).is_some_and(|t| now_ms.saturating_sub(*t) < WINDOW_MS)
    }

    pub fn values(&self) -> BTreeMap<String, f64> {
        all_values(&self.st.lock().unwrap())
    }

    /// The changes of value of each tag in the last `HIST_MS`, as (unix ms, value), and the unix time now.
    pub fn history(&self) -> (BTreeMap<String, Vec<(u64, f64)>>, u64) {
        let l = self.st.lock().unwrap();
        let series = l
            .hist
            .iter()
            .map(|(t, h)| (t.clone(), h.iter().copied().collect()))
            .collect();
        (series, self.wall0_ms + self.now_ms())
    }

    /// The logged events after number `since`, and the number of the last event.
    pub fn events_since(&self, since: u64) -> (Vec<Stamped>, u64) {
        let l = self.st.lock().unwrap();
        let ev = l.log.iter().filter(|e| e.n > since).cloned().collect();
        (ev, l.n)
    }

    pub fn allowed(&self, r: &Range, ep: &str) -> bool {
        allowed(r, ep)
    }

    /// The address to dial for `ep`, if the range lists it.
    fn dial(&self, r: &Range, ep: &str) -> Result<String, String> {
        match allowed(r, ep) {
            true => Ok(r.dial(ep)),
            false => Err(format!("{ep} is not an address of the range")),
        }
    }

    fn limited(&self, q: Box<dyn Requester>) -> Box<dyn Requester> {
        Box::new(Limited(q, self.sem.clone()))
    }

    /// A requester for `ep`, if the range lists it.
    pub fn open(&self, r: &Range, ep: &str) -> Result<Box<dyn Requester>, String> {
        Ok(self.limited(self.conn.open(&self.dial(r, ep)?)?))
    }

    /// `open` for the poll: on the socket kept for the address. After `disconnect` nothing is kept, so a poll that
    /// was on its way leaves no socket behind.
    fn polled(&self, r: &Range, ep: &str) -> Result<Box<dyn Requester>, String> {
        let at = self.dial(r, ep)?;
        let slot = {
            let mut kept = self.kept.lock().unwrap();
            match self.connected() {
                true => kept.entry(at.clone()).or_default().clone(),
                false => Slot::default(),
            }
        };
        let conn = self.conn.clone();
        Ok(self.limited(Box::new(Kept { conn, at, slot })))
    }

    /// Close the kept sockets of addresses that `r` does not have: the range may change while Studio is connected.
    fn evict(&self, r: &Range) {
        let eps = (r.nodes.iter()).flat_map(|n| [&n.endpoints.rep, &n.endpoints.control]);
        let live: BTreeSet<String> = eps.flatten().map(|ep| r.dial(ep)).collect();
        let old = {
            let mut kept = self.kept.lock().unwrap();
            let (keep, old): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut *kept)
                .into_iter()
                .partition(|(at, _)| live.contains(at));
            *kept = keep;
            old
        };
        // outside the lock: closing a socket takes a moment
        drop(old);
    }

    /// The address a master of this process dials for `ep`, if the range lists it, and one of the request slots.
    pub(super) fn master_slot(
        &self,
        r: &Range,
        ep: &str,
    ) -> Result<(std::net::SocketAddr, impl Drop + '_), String> {
        Ok((tcp_ip(&self.dial(r, ep)?)?, self.sem.take()))
    }

    /// A TCP connect to `ep`, if the range lists it.
    pub fn reach(&self, r: &Range, ep: &str) -> Result<(), String> {
        let at = self.dial(r, ep)?;
        let _p = self.sem.take();
        self.conn.reach(&at)
    }

    /// The tags the provider at `rep` serves (`QUERY=`).
    pub fn query_tags(&self, r: &Range, rep: &str) -> Result<Vec<String>, String> {
        crate::probe::tag_list(&self.open(r, rep)?.call(b"QUERY=")?)
    }

    /// What a field device says about itself (`STATUS`).
    pub fn status(&self, r: &Range, control: &str) -> Result<Value, String> {
        status_of(self.open(r, control))
    }

    fn emit(&self, l: &mut Live, ev: RangeEvent) {
        l.n += 1;
        let s = Stamped { n: l.n, ev };
        if !matches!(s.ev, RangeEvent::Values { .. }) {
            make_room(&mut l.log, s.ev.run());
            if l.log.len() == LOG_CAP {
                l.log.pop_front();
            }
            l.log.push_back(s.clone());
        }
        let _ = self.tx.send(s);
    }

    fn watched(&self) -> bool {
        self.connected() && self.clients.load(SeqCst) > 0
    }

    /// The devices that did (`silent` false) or did not answer the last time.
    fn devices<'r>(&self, r: &'r Range, silent: bool) -> Vec<&'r RNode> {
        let l = self.st.lock().unwrap();
        (r.nodes.iter())
            .filter(|n| n.endpoints.control.is_some() && l.silent.contains(&n.host) == silent)
            .collect()
    }

    /// Poll the devices that did not answer the last time. Returns false, and opens nothing, unless connected with a client
    /// listening. Half of the requests stay free for `tick`.
    pub fn retry(&self, r: &Range, now_ms: u64) -> bool {
        if !self.watched() {
            return false;
        }
        let (fds, next) = (self.devices(r, true), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..(IN_FLIGHT / 2).min(fds.len()) {
                s.spawn(|| {
                    while let Some(n) = fds.get(next.fetch_add(1, SeqCst)) {
                        self.poll_fd(r, n, now_ms);
                    }
                });
            }
        });
        true
    }

    /// One poll of the provider and of every device but the silent ones (`retry`). Returns false, and opens nothing, unless
    /// connected with a client listening.
    pub fn tick(&self, r: &Range, now_ms: u64) -> bool {
        if !self.watched() {
            return false;
        }
        self.evict(r);
        let (fds, next) = (self.devices(r, false), AtomicUsize::new(0));
        // the provider is read while the devices are polled; what it says is applied after them, so a write seen in
        // this poll still starts its watch from the values of the poll before
        let fetched = std::thread::scope(|s| {
            let provider = s.spawn(|| self.fetch_provider(r, now_ms));
            for _ in 0..IN_FLIGHT.min(fds.len()) {
                s.spawn(|| {
                    while let Some(n) = fds.get(next.fetch_add(1, SeqCst)) {
                        self.poll_fd(r, n, now_ms);
                    }
                });
            }
            provider.join().unwrap()
        });
        if let Some(f) = fetched {
            self.apply_provider(f);
        }
        // one feed for each poll: a second feed would fall inside the cap and wait for the next poll
        let mut l = self.st.lock().unwrap();
        let all = all_values(&l);
        let at = self.stamp(now_ms);
        if let Some(changed) = l.out.feed(&all, at) {
            l.record(&changed, self.wall0_ms + at);
            self.emit(&mut l, RangeEvent::Values { values: changed });
        }
        true
    }

    /// The time of a reply: never before the start of the poll that asked.
    fn stamp(&self, now_ms: u64) -> u64 {
        now_ms.max(self.now_ms())
    }

    /// Record the answer of `host`, and say so when its state changed, or the detail went to or from `ok`.
    fn report(&self, host: &str, now_ms: u64, res: Result<String, String>) {
        let mut l = self.st.lock().unwrap();
        let detail = match res {
            Ok(d) => {
                l.ok_ms.insert(host.into(), now_ms);
                d
            }
            Err(e) => e,
        };
        let state = host_health(&l, host, now_ms);
        let key = (state, detail == "ok");
        if l.shown.get(host) != Some(&key) {
            l.shown.insert(host.into(), key);
            let host = host.into();
            self.emit(
                &mut l,
                RangeEvent::Status {
                    host,
                    state,
                    detail,
                },
            );
        }
    }

    fn poll_fd(&self, r: &Range, n: &RNode, now_ms: u64) {
        let ep = n.endpoints.control.as_deref().unwrap_or_default();
        let st = status_of(self.polled(r, ep));
        let res = (st.as_ref()).map(|s| device_detail(n, s));
        self.report(&n.host, self.stamp(now_ms), res.map_err(|e| e.clone()));
        if let Ok(s) = &st {
            self.contacts_seen(r, n, s);
            self.poll_log(r, n, ep, s["uptime_ms"].as_u64(), now_ms);
            if n.role == "opc-gateway" {
                self.read_gateway(r, n, ep);
            }
        }
        // last: from here on the other thread may poll this host
        let mut l = self.st.lock().unwrap();
        match st {
            Ok(_) => l.silent.remove(&n.host),
            Err(_) => l.silent.insert(n.host.clone()),
        };
    }

    /// A `contact` event for each host that contacted a decoy, new or again. Not for the hosts that the range links to it, and not for
    /// this Studio, whose Test connects to it.
    fn contacts_seen(&self, r: &Range, n: &RNode, status: &Value) {
        let Some(rows) = status["contacts"].as_array().filter(|_| n.decoy) else {
            return;
        };
        let known = known_to(r, n);
        let mut now = BTreeMap::new();
        let mut l = self.st.lock().unwrap();
        for c in rows {
            let text = |k: &str| c[k].as_str().unwrap_or_default().chars().take(64).collect();
            let (from, via, count): (String, String, _) = (text("from"), text("via"), &c["count"]);
            let (Ok(ip), Some(count)) = (from.parse(), count.as_u64()) else {
                continue;
            };
            if known.contains(&ip) || own_ip(r, n) == Some(ip) {
                continue;
            }
            let key = (from.clone(), via.clone());
            let old = l.contacts.get(&n.host).and_then(|c| c.get(&key)).copied();
            now.insert(key, count);
            if old == Some(count) {
                continue;
            }
            let ms = |k: &str| c[k].as_u64().unwrap_or_default();
            let ev = RangeEvent::Contact {
                host: n.host.clone(),
                from,
                via,
                first_ms: ms("first_ms"),
                t_ms: ms("t_ms"),
                count,
            };
            self.emit(&mut l, ev);
        }
        l.contacts.insert(n.host.clone(), now);
    }

    /// `READ=` of the tags of a gateway on its control port. The values are keyed `<host>:<tag>`: a provider tag never holds a
    /// `:` (`rows_of` cuts a reply row at the first one) and a host name has none, so no key is a provider tag.
    /// ponytail: one tag the gateway lacks fails the read, and the last values stay; read tag by tag if a file drifts.
    fn read_gateway(&self, r: &Range, n: &RNode, ep: &str) {
        let Some(c) = &n.config else { return };
        let tags: BTreeSet<&String> = c.tags.iter().chain(&c.outputs).collect();
        let tags: Vec<String> = tags.into_iter().cloned().collect();
        let Ok((vals, _)) = self
            .polled(r, ep)
            .and_then(|mut q| read_values(&mut *q, &tags))
        else {
            return;
        };
        let mut l = self.st.lock().unwrap();
        (l.gateway).extend(
            vals.into_iter()
                .map(|(t, x)| (format!("{}:{t}", n.host), x)),
        );
    }

    /// `LOG=` of one device: a `write` event for each new entry, and again when an entry changes state. An entry that
    /// ends `acked` starts a watch of the provider values. A device that restarted starts its log again.
    fn poll_log(&self, r: &Range, n: &RNode, ep: &str, uptime: Option<u64>, now_ms: u64) {
        let mut l = self.st.lock().unwrap();
        let log = l.logs.entry(n.host.clone()).or_default();
        if let Some(up) = uptime {
            if log.restarted(up, now_ms) {
                *log = HostLog::default();
            }
            log.uptime_ms = up;
        }
        let since = log.since();
        drop(l);
        let from = self.stamp(now_ms);
        // a device without the LOG verb answers an error: it has no ledger to show
        let Ok(text) = ask(self.polled(r, ep), &format!("LOG={since}")) else {
            return;
        };
        let Ok(Value::Array(entries)) = serde_json::from_str(&text) else {
            return;
        };
        let mut l = self.st.lock().unwrap();
        let log = l.logs.entry(n.host.clone()).or_default();
        log.read_ms = self.stamp(now_ms);
        let read = Read {
            host: &n.host,
            rows: &entries,
            from,
            to: log.read_ms,
            first: !std::mem::replace(&mut log.seeded, true),
            spoken: r.spoken(&n.host),
            gateway: n.role == "opc-gateway",
        };
        let told = l.sources.read(&r.routes, &read);
        if told.missed > 0 {
            let (host, count) = (n.host.clone(), told.missed);
            self.emit(&mut l, RangeEvent::Missed { host, count });
        }
        for e in &entries {
            self.entry_seen(&mut l, r, &n.host, e, now_ms, read.first);
        }
        for (host, id) in told.rows {
            self.source_seen(&mut l, &host, id);
        }
    }

    /// Send the last event of a row again when its source is not what the event says.
    fn source_seen(&self, l: &mut Live, host: &str, id: u64) {
        let now = l.sources.of(host, id);
        let Some(ev) = l.logs.get_mut(host).and_then(|g| g.shown.get_mut(id)) else {
            return;
        };
        if let RangeEvent::Write { source, .. } = ev {
            if std::mem::replace(source, now) != now {
                let ev = ev.clone();
                self.emit(l, ev);
            }
        }
    }

    fn entry_seen(
        &self,
        l: &mut Live,
        r: &Range,
        host: &str,
        e: &Value,
        now_ms: u64,
        history: bool,
    ) {
        let (Some(seq), Some(state)) = (e["seq"].as_u64(), e["state"].as_str()) else {
            return;
        };
        let log = l.logs.entry(host.into()).or_default();
        let known = log.open.get(&seq).cloned();
        let fresh = seq > log.last;
        if !fresh && known.as_deref().is_none_or(|k| k == state) {
            return;
        }
        log.last = log.last.max(seq);
        // a `no_reply` write can still be acked later, so it stays open like `queued`
        match state {
            "queued" | "no_reply" => log.open.insert(seq, state.into()),
            _ => log.open.remove(&seq),
        };
        // a device can send anything: cut each text to what a real one sends (`control.rs` keeps `by` to 32)
        let text = |k: &str, max: usize| {
            e[k].as_str()
                .unwrap_or_default()
                .chars()
                .take(max)
                .collect::<String>()
        };
        let tag = text("tag", 128);
        let point = r.point_of(host, &tag).map(String::from);
        let named = point.clone().unwrap_or_else(|| tag.clone());
        l.saw_write(named.clone(), now_ms, history);
        let first = e["first"].as_u64();
        let id = first.unwrap_or(seq);
        let ev = RangeEvent::Write {
            seq,
            t_ms: e["t_ms"].as_u64().unwrap_or_default(),
            host: host.into(),
            by: text("by", 64),
            via: text("via", 16),
            tag,
            point,
            value: e["value"].clone(),
            state: state.into(),
            reason: text("reason", 256),
            first,
            count: e["count"].as_u64(),
            source: l.sources.of(host, id),
        };
        let log = l.logs.entry(host.into()).or_default();
        log.shown.put(id, ev.clone());
        self.emit(l, ev);
        // an acked write with reason `local` took effect on the device only: the provider has nothing to move
        if state == "acked" && !(history && fresh) && text("reason", 256) != "local" {
            self.watch_write(l, r, (host, seq), e["t_ms"].as_u64(), now_ms, &named);
        }
    }

    /// Look for the tags that move after the write of `tag` by `host`. Not for a host of another provider: the values that Studio
    /// reads are not its values.
    fn watch_write(
        &self,
        l: &mut Live,
        r: &Range,
        (host, seq): (&str, u64),
        t_ms: Option<u64>,
        now_ms: u64,
        tag: &str,
    ) {
        let rep = provider_of(r).map(|p| p.1);
        let mut nodes = r.nodes.iter();
        if nodes.any(|n| n.host == host && n.endpoints.rep.as_deref() == rep) {
            self.start_watch(l, (host, seq), t_ms, now_ms, |before| {
                (r.deps.as_ref()).is_some_and(|d| d.narrow(tag, before))
            });
        }
    }

    /// Put a write that Studio sent to the provider in the feed: no ledger has it. `chosen`: it was not the value that the tag had,
    /// so a same-value test of the tag has to wait. A same-value
    /// test moves nothing, so what moves after it is not its work.
    pub fn wrote(&self, r: &Range, w: Sent, chosen: bool) {
        let (mut l, now) = (self.st.lock().unwrap(), self.now_ms());
        if chosen {
            l.saw_write(w.tag.into(), now, false);
        }
        let t_ms = self.wall0_ms + w.at_ms;
        // above every number that a ledger gives, so no row of the host has it
        l.own = t_ms.max(l.own + 1);
        let seq = l.own;
        let ev = RangeEvent::Write {
            seq,
            t_ms,
            host: w.host.into(),
            by: "studio".into(),
            via: "provider".into(),
            tag: w.tag.into(),
            point: None,
            value: serde_json::json!(w.value),
            state: w.state.into(),
            reason: w.reason,
            first: None,
            count: None,
            source: Source::Studio,
        };
        self.emit(&mut l, ev);
        if chosen && w.state == "acked" {
            self.watch_write(&mut l, r, (w.host, seq), Some(t_ms), now, w.tag);
        }
    }

    /// Watch the provider values after an acked write. `narrow` cuts them to what the write can reach, or says it cannot.
    fn start_watch(
        &self,
        l: &mut Live,
        (host, seq): (&str, u64),
        t_ms: Option<u64>,
        now_ms: u64,
        narrow: impl FnOnce(&mut BTreeMap<String, f64>) -> bool,
    ) {
        // The device stamps its own clock (unix ms). It can differ from ours. A clock that is behind only widens the span
        // (the stamp is held to the window). A write cannot be after the ack that is seen, so a stamp that is ahead is not
        // trusted: a poll can have read the moved value before the ack, so the span is the whole window.
        let mapped = t_ms.map_or(now_ms, |t| t.saturating_sub(self.wall0_ms));
        let oldest = now_ms.saturating_sub(WINDOW_MS);
        let wrote_ms = if mapped > now_ms {
            oldest
        } else {
            mapped.max(oldest)
        };
        let mut before = l.before(wrote_ms);
        let by_time = !narrow(&mut before);
        l.watches.push(Watch {
            host: host.into(),
            seq,
            start_ms: now_ms,
            wrote_ms,
            before,
            by_time,
            noise: l.stats.iter().map(|(t, s)| (t.clone(), s.noise)).collect(),
            listed: BTreeMap::new(),
        });
    }

    /// Tell what moved since each watched write, and drop the watches that ran out.
    fn watch(&self, l: &mut Live, vals: &BTreeMap<String, f64>, now_ms: u64) {
        l.watches
            .retain(|w| now_ms.saturating_sub(w.start_ms) <= WINDOW_MS);
        let mut events = vec![];
        for w in &mut l.watches {
            let scale = |t: &str| {
                let s = l.stats[t];
                (s.max - s.min, w.noise.get(t).copied().unwrap_or(0.0))
            };
            for m in moved(&w.before, vals, scale) {
                if w.listed.insert(m.tag.clone(), m.after) != Some(m.after) {
                    events.push(RangeEvent::Moved {
                        write_seq: w.seq,
                        host: w.host.clone(),
                        tag: m.tag,
                        before: m.before,
                        after: m.after,
                        dt_ms: now_ms - w.wrote_ms,
                        rel: m.rel,
                        by_time: w.by_time,
                    });
                }
            }
        }
        for e in events {
            self.emit(l, e);
        }
    }

    /// `READ=` of the tags of the devices of the provider. `None` when there is nothing to read.
    fn fetch_provider<'r>(&self, r: &'r Range, now_ms: u64) -> Option<Fetched<'r>> {
        let (host, rep) = provider_of(r)?;
        let tags: BTreeSet<String> = (r.config_tags_for(Some(rep)).into_iter())
            .map(|t| t.name)
            .collect();
        if tags.is_empty() {
            return None;
        }
        let tags: Vec<String> = tags.into_iter().collect();
        let mut gone = self.st.lock().unwrap().gone.clone();
        let res = self
            .polled(r, rep)
            .and_then(|mut q| read_present(&mut *q, &tags, &mut gone));
        self.st.lock().unwrap().gone = gone;
        Some(Fetched {
            host,
            at: self.stamp(now_ms),
            res,
        })
    }

    fn apply_provider(&self, f: Fetched) {
        let Fetched { host, at, res } = f;
        match res {
            Ok(vals) => {
                self.report(host, at, Ok("ok".into()));
                let mut l = self.st.lock().unwrap();
                for (t, x) in &vals {
                    (l.stats.entry(t.clone()))
                        .and_modify(|s| s.feed(*x))
                        .or_insert(Stat::new(*x));
                }
                self.watch(&mut l, &vals, at);
                l.keep(at, &vals);
                l.values = vals;
            }
            Err(e) => self.report(host, at, Err(e)),
        }
    }
}

/// A write that Studio sent to the provider.
pub struct Sent<'a> {
    pub host: &'a str,
    pub tag: &'a str,
    pub value: f64,
    /// As a ledger says it: `acked`, `rejected` or `no_reply`.
    pub state: &'static str,
    pub reason: String,
    /// When it was sent, on the clock of the hub.
    pub at_ms: u64,
}

/// What a device that answers says: `ok`, or what is wrong. A decoy that cannot say who contacts it must not look quiet.
fn device_detail(n: &RNode, status: &Value) -> String {
    match provider_ok(status) {
        Err(e) => e,
        Ok(()) if n.decoy && !status["contacts"].is_array() => {
            "this ferrofire is too old to say who contacts the decoy".into()
        }
        Ok(()) => "ok".into(),
    }
}

/// The addresses of the hosts that the range links to `n`: its provider, a gateway that polls it, a SCADA host.
fn known_to(r: &Range, n: &RNode) -> BTreeSet<IpAddr> {
    let peers: BTreeSet<&str> = (r.edges.iter())
        .filter_map(|e| match (e.from == n.host, e.to == n.host) {
            (true, _) => Some(e.to.as_str()),
            (_, true) => Some(e.from.as_str()),
            _ => None,
        })
        .collect();
    let linked = r.nodes.iter().filter(|p| peers.contains(p.host.as_str()));
    let ifaces = linked.flat_map(|p| &p.ifaces);
    ifaces.filter_map(|i| i.address.parse().ok()).collect()
}

/// The address that `n` sees when this Studio connects to its protocol ports, which the scenario names or its own config. Nothing
/// is sent: the system only picks the route.
fn own_ip(r: &Range, n: &RNode) -> Option<IpAddr> {
    let own = n.config.iter().flat_map(|c| &c.comms);
    let (_, port) = n.endpoints.protocols.iter().chain(own).next()?;
    let to = tcp_ip(&r.dial(port)).ok()?;
    let any: IpAddr = match to {
        SocketAddr::V4(_) => std::net::Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => std::net::Ipv6Addr::UNSPECIFIED.into(),
    };
    let s = std::net::UdpSocket::bind((any, 0)).ok()?;
    s.connect(to).ok()?;
    Some(s.local_addr().ok()?.ip())
}

/// The provider values and the gateway values, in one map.
fn all_values(l: &Live) -> BTreeMap<String, f64> {
    let mut all = l.gateway.clone();
    all.extend(l.values.clone());
    all
}

/// What one read of the provider brought, and when.
struct Fetched<'r> {
    host: &'r str,
    at: u64,
    res: Result<BTreeMap<String, f64>, String>,
}

/// The provider of the range: the host and its REP endpoint. One provider for each range is assumed.
pub fn provider_of(r: &Range) -> Option<(&str, &str)> {
    r.nodes.iter().find_map(|n| {
        let rep = n
            .endpoints
            .rep
            .as_deref()
            .filter(|_| n.role == "provider")?;
        Some((n.host.as_str(), rep))
    })
}

/// `Err` with the words for it when a device says it cannot reach its provider.
pub fn provider_ok(status: &Value) -> Result<(), String> {
    match status["provider_ok"] == true {
        true => Ok(()),
        false => Err("the device cannot reach its provider".into()),
    }
}

/// The health of `n`. `provider` is the host of the provider, which Studio reads although it has no control endpoint.
fn node_health(l: &Live, n: &RNode, now_ms: u64, provider: Option<&str>) -> Health {
    match n.endpoints.control.is_none() && provider != Some(n.host.as_str()) {
        true => Health::NotPolled,
        false => host_health(l, &n.host, now_ms),
    }
}

fn host_health(l: &Live, host: &str, now_ms: u64) -> Health {
    health(
        l.ok_ms
            .get(host)
            .map(|t| Duration::from_millis(now_ms.saturating_sub(*t))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A normal close reads as 0 bytes, a reset as an error.
    #[test]
    fn the_reach_step_closes_with_a_reset() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("tcp://{}", l.local_addr().unwrap());
        // accept first: macOS drops a connection that was reset before the accept
        let dev = std::thread::spawn(move || {
            let mut s = l.accept()?.0;
            std::io::Read::read(&mut s, &mut [0u8; 1])
        });
        Net.reach(&at).unwrap();
        let got = dev.join().unwrap().map_err(|e| e.kind());
        assert!(
            matches!(
                got,
                Err(std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted)
            ),
            "{got:?}"
        );
    }

    #[test]
    fn another_range_drops_the_feed_and_keeps_the_tags_written_a_moment_ago() {
        let hub = RangeHub::default();
        {
            let mut l = hub.st.lock().unwrap();
            l.n = 7;
            l.saw_write("start".into(), 5_000, false);
            l.gone.insert("old".into());
        }
        hub.forget();
        assert!(hub.written_recently("start", 5_000 + WINDOW_MS - 1));
        assert!(!hub.written_recently("start", 5_000 + WINDOW_MS));
        let l = hub.st.lock().unwrap();
        assert_eq!((l.n, l.gone.len()), (7, 0));
    }

    #[test]
    fn a_tag_seen_a_window_ago_is_dropped_and_history_is_not_kept() {
        let mut l = Live::default();
        l.saw_write("old".into(), 0, false);
        l.saw_write("hist".into(), 5_000, true);
        l.saw_write("new".into(), WINDOW_MS, false);
        let tags: Vec<_> = l.last_write.keys().cloned().collect();
        assert_eq!(tags, ["new"]);
        l.saw_write("next".into(), WINDOW_MS + 1, false);
        assert_eq!(l.last_write.len(), 2, "inside the window stays");
    }

    #[test]
    fn values_fed_at_an_earlier_time_wait_and_do_not_panic() {
        let mut o = ValuesOut::default();
        let v = |x: f64| BTreeMap::from([("t".to_string(), x)]);
        assert!(o.feed(&v(1.0), 5_000).is_some());
        assert_eq!(o.feed(&v(2.0), 0), None, "earlier than the last send");
        assert_eq!(o.feed(&v(2.0), 5_000 + VALUES_EVERY_MS), Some(v(2.0)));
    }

    fn one(x: f64) -> BTreeMap<String, f64> {
        BTreeMap::from([("t".to_string(), x)])
    }

    #[test]
    fn history_drops_points_past_the_window_but_keeps_the_one_that_starts_it() {
        let mut l = Live::default();
        for (i, t) in [0, 10_000, 20_000, 130_000].into_iter().enumerate() {
            l.record(&one(i as f64), t);
        }
        // cut is 10_000: the point at 10_000 stays as the start value, the one at 0 goes
        assert_eq!(l.hist["t"], [(10_000, 1.0), (20_000, 2.0), (130_000, 3.0)]);
        l.record(&one(4.0), 200_000);
        assert_eq!(
            l.hist["t"],
            [(20_000, 2.0), (130_000, 3.0), (200_000, 4.0)],
            "the newest point before the cut stays"
        );
        l.record(&one(5.0), 300_000);
        assert_eq!(
            l.hist["t"],
            [(130_000, 3.0), (200_000, 4.0), (300_000, 5.0)]
        );
    }

    #[test]
    fn history_keeps_one_point_at_most_a_cap() {
        let mut l = Live::default();
        for i in 0..HIST_CAP as u64 + 20 {
            l.record(&one(i as f64), 1_000 + i);
        }
        let h = &l.hist["t"];
        assert_eq!(h.len(), HIST_CAP);
        assert_eq!(h.front().unwrap().1, 20.0, "the oldest go first");
        assert_eq!(h.back().unwrap().1, HIST_CAP as f64 + 19.0);
    }
}
