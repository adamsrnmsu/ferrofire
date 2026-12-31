//! Where a write in the ledger of an RTU came from. A write from the HMI is in two ledgers: the gateway takes it first, then
//! the RTU. So Studio lines up both ledgers for each RTU point, by value and by order. The times in the ledgers are not used:
//! each host has its own clock. What counts is when Studio asked and got the answer, on the clock of the hub.

use super::range::Route;
use crate::fd::ledger::{REPEATS, RING};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

/// A write that the gateway took is in the RTU, and seen there, within this time. An RTU write is called `no_source` only
/// after a read of the gateway ledger that began this long after it was seen.
pub const SETTLE_MS: u64 = 3_000;
/// The gateway gives up a repeated command that it could not deliver for this long (`fd::proto::client::RECENT`). A write that
/// a newer one replaced is kept as long, because the RTU can have it from just before.
const KEEP_MS: u64 = 10_000;

/// From harmless to bad: a row that stands for more than one write shows the worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Studio sent it to the provider itself. It is in no ledger.
    Studio,
    /// The gateway has the matching write of an OPC UA client.
    Hmi,
    /// It came in on a control port, of this device or of the gateway.
    Control,
    /// Studio cannot say, or not yet.
    Unknown,
    /// The gateway wrote this point at that place in the order, with another value.
    Changed,
    /// The gateway has no such write.
    NoSource,
}

/// The RTU, how the write reached it (`modbus`, `dnp3`) and its tag.
type Key = (String, &'static str, String);

fn key(r: &Route) -> Key {
    (r.rtu.clone(), r.via, r.point.clone())
}

fn is_to(r: &Route, k: &Key) -> bool {
    (&r.rtu, r.via, &r.point) == (&k.0, k.1, &k.2)
}

/// One good read of the ledger of `host`, asked at `from` and answered at `to`.
pub struct Read<'a> {
    pub host: &'a str,
    pub rows: &'a [Value],
    pub from: u64,
    pub to: u64,
    /// The first read of this ledger since Connect or since the device started: what is in it is history.
    pub first: bool,
    /// The protocols that the gateways speak with this host. Empty: no gateway file names it.
    pub spoken: Vec<&'static str>,
    /// This host is an OPC UA gateway. Any other device can have an OPC UA server too, and a write to that one skips the gateway.
    pub gateway: bool,
}

/// What a ledger entry says, as far as it matters here.
struct Row<'a> {
    seq: u64,
    tag: &'a str,
    via: &'a str,
    value: f64,
    rejected: bool,
    /// The first `seq` and the length of a run of repeats.
    run: Option<(u64, u64)>,
    /// It is new, and it came by a protocol that the gateways do not speak with this RTU. So none of them sent it.
    foreign: bool,
    /// An OPC UA client wrote it to the gateway.
    hmi: bool,
}

impl Row<'_> {
    fn of<'a>(e: &'a Value, r: &Read) -> Option<Row<'a>> {
        let (value, via) = (&e["value"], e["via"].as_str()?);
        Some(Row {
            seq: e["seq"].as_u64()?,
            tag: e["tag"].as_str()?,
            via,
            value: (value.as_bool().map(|b| f64::from(u8::from(b))))
                .or(value.as_f64())
                .unwrap_or(f64::NAN),
            rejected: e["state"] == "rejected",
            run: e["first"].as_u64().zip(e["count"].as_u64()),
            foreign: !(r.first || r.spoken.is_empty() || r.spoken.contains(&via)),
            hmi: r.gateway && via == "opcua",
        })
    }

    fn id(&self) -> u64 {
        self.run.map_or(self.seq, |r| r.0)
    }

    /// The source of a row by itself, without the rows of a gateway.
    fn own(&self) -> Source {
        match self.via {
            _ if self.hmi => Source::Hmi,
            "tui" | "control" => Source::Control,
            _ if self.foreign => Source::NoSource,
            _ => Source::Unknown,
        }
    }
}

/// How many rows of a host are remembered. Each poll can bring `RING` new ones, and a row must stay until its source is settled, or
/// a flood of writes to any point leaves a direct write "unknown": that is `SETTLE_MS` and some polls of half a second.
const KEPT: usize = 10 * RING;

/// The `KEPT` rows that were written last, by id. A run of repeats keeps its id for days, so the oldest id is not the oldest row.
pub(super) struct Recent<V>(VecDeque<(u64, V)>);

impl<V> Default for Recent<V> {
    fn default() -> Self {
        Recent(VecDeque::new())
    }
}

impl<V> Recent<V> {
    pub(super) fn get(&self, id: u64) -> Option<&V> {
        self.0.iter().find(|r| r.0 == id).map(|r| &r.1)
    }

    pub(super) fn get_mut(&mut self, id: u64) -> Option<&mut V> {
        self.0.iter_mut().find(|r| r.0 == id).map(|r| &mut r.1)
    }

    pub(super) fn put(&mut self, id: u64, v: V) {
        self.0.retain(|r| r.0 != id);
        self.0.push_back((id, v));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
    }
}

/// What is known of a row. It can stand for a run of repeats.
#[derive(Clone, Copy)]
struct Label {
    /// How many writes it stands for.
    count: u64,
    /// The worst source that is final. It stays.
    settled: Source,
    /// The worst source of the writes that are not settled: it can still get better.
    now: Source,
}

impl Label {
    const NEW: Label = Label {
        count: 0,
        settled: Source::Hmi,
        now: Source::Hmi,
    };
}

/// What was read of the ledger of one host.
#[derive(Default)]
struct Seen {
    last: u64,
    /// No row was missed since this time.
    since: u64,
    /// When the last good read began.
    asked: u64,
    rows: Recent<Label>,
}

impl Seen {
    /// Rows may have left the ring before Studio read them: all that it holds, or all the repeats it has room for, are new.
    fn lost(&self, rows: &[Row]) -> bool {
        let full = |n: usize, cap: usize, oldest: Option<&Row>| {
            n >= cap && oldest.is_some_and(|r| r.seq > self.last + 1)
        };
        let mut repeats = rows.iter().filter(|r| r.run.is_some());
        full(rows.len(), RING, rows.first())
            || full(repeats.clone().count(), REPEATS, repeats.next())
    }

    /// How many writes `row` brings that no read brought before.
    fn news(&mut self, row: &Row) -> u64 {
        if row.seq <= self.last {
            return 0;
        }
        self.last = row.seq;
        let old = *self.rows.get(row.id()).unwrap_or(&Label::NEW);
        let count = row.run.map_or(1, |r| r.1);
        self.rows.put(row.id(), Label { count, ..old });
        self.label(row.id(), row.own());
        count.saturating_sub(old.count)
    }

    /// Set the source of a row. Once it is bad it stays.
    fn label(&mut self, id: u64, s: Source) {
        if let Some(l) = self.rows.get_mut(id) {
            l.now = s;
            if s >= Source::Changed {
                l.settled = l.settled.max(s);
            }
        }
    }

    /// `s` is the last word on some of the writes of a row.
    fn settle(&mut self, id: u64, s: Source) {
        if let Some(l) = self.rows.get_mut(id) {
            l.settled = l.settled.max(s);
        }
    }

    /// Nothing more will be known of the writes that the row stands for.
    fn close(&mut self, id: u64) {
        if let Some(l) = self.rows.get_mut(id) {
            l.settled = l.settled.max(l.now);
        }
    }
}

/// When a write was made: after `after` (the read before did not have it; 0: there was none), and before `at` (this one has it).
#[derive(Clone, Copy)]
struct When {
    after: u64,
    at: u64,
}

/// The count of a 16-bit register that holds `x`.
fn count(x: f64, (min, max): (f64, f64)) -> f64 {
    (x - min) / (max - min) * 65535.0
}

/// A write of the gateway that no RTU write is known to be yet.
struct Sent {
    gateway: String,
    seq: u64,
    /// What went down the wire: the register count, or the value as a 32-bit float.
    wire: f64,
    /// The register range in the RTU.
    range: Option<(f64, f64)>,
    when: When,
    source: Source,
    repeat: bool,
    /// The RTU may have it already: in a row that Studio did not read, or with another value. It can still come, so an equal
    /// RTU write is not without a source, but Studio cannot say that this is the one.
    doubt: bool,
}

impl Sent {
    fn new(r: &Route, row: &Row, when: When, doubt: bool) -> Sent {
        let wire = match r.scale {
            // as the fep client truncates (`modbus::client::key`)
            Some([gw, _]) => (count(row.value, gw) + 1e-6).floor().clamp(0.0, 65535.0),
            None => f64::from(row.value as f32),
        };
        Sent {
            gateway: r.gateway.clone(),
            seq: row.seq,
            wire,
            range: r.scale.map(|s| s[1]),
            when,
            source: row.own(),
            repeat: row.run.is_some(),
            doubt,
        }
    }

    /// `t` can be this write: the value is the same, and this one was not made after `t` was seen.
    fn is(&self, t: &Took) -> bool {
        let wire = match self.range {
            Some(r) => count(t.value, r).round(),
            None => f64::from(t.value as f32),
        };
        self.when.after < t.when.at && self.wire == wire
    }

    /// `t` can be this write with another value: it was made just before.
    fn became(&self, t: &Took) -> bool {
        !self.doubt && self.when.after < t.when.at && t.when.after <= self.when.at + SETTLE_MS
    }

    /// The source of an RTU write that is equal to this one.
    fn source(&self) -> Source {
        match self.doubt {
            true => Source::Unknown,
            false => self.source,
        }
    }
}

/// A write in the ledger of the RTU.
struct Took {
    row: u64,
    value: f64,
    when: When,
}

/// How far the ledgers of one point are read.
struct Times {
    /// When the oldest last read of a gateway began, and that of the RTU.
    gateway: u64,
    rtu: u64,
    /// Before this a gateway write can be missing.
    clear: u64,
}

/// One RTU point: the writes in both ledgers that are not settled, in order.
#[derive(Default)]
struct Point {
    sent: Vec<Sent>,
    took: Vec<Took>,
    /// When Studio last found rows of the RTU missing. A gateway write from before that can be in them.
    flood: u64,
}

/// What is known of the writes that a row of the RTU stands for: the worst of all, and the worst of those that are settled.
struct Verdict {
    now: Source,
    settled: Option<Source>,
}

impl Point {
    /// Line up both lists so that the most RTU writes have a gateway write, in order (the longest common subsequence). Of
    /// equal gateway writes the last one counts: the gateway sends only the newest value when it is behind. An RTU write seen
    /// after `read`, the last read of the gateways, never takes the gateway write of one from before it: its own can still come.
    /// A gateway write in doubt counts less than any that is not, or the rows from before Connect leave a write of the HMI over.
    /// ponytail: n x m, at most 256 each; two gateways that write one point are taken in the order they were read.
    fn align(&self, read: u64) -> Vec<Option<usize>> {
        let (n, m) = (self.took.len(), self.sent.len());
        let is = |i: usize, k: usize| self.sent[k].is(&self.took[i]);
        // four kinds, the best is 3. One pair outweighs all pairs of the kinds below it: there are at most `RING` of each
        let worth = |i: usize, k: usize| {
            let kind = 2 * u32::from(self.took[i].when.at <= read) + u32::from(!self.sent[k].doubt);
            (RING + 1).pow(kind)
        };
        let mut best = vec![vec![0; m + 1]; n + 1];
        for i in (0..n).rev() {
            for k in (0..m).rev() {
                let pair = if is(i, k) {
                    worth(i, k) + best[i + 1][k + 1]
                } else {
                    0
                };
                best[i][k] = pair.max(best[i + 1][k]).max(best[i][k + 1]);
            }
        }
        let mut from = 0;
        (0..n)
            .map(|i| {
                let pair =
                    |k: &usize| is(i, *k) && worth(i, *k) + best[i + 1][k + 1] == best[i][from];
                let k = (from..m).rev().find(pair)?;
                from = k + 1;
                Some(k)
            })
            .collect()
    }

    /// The source of an RTU write with no equal gateway write, and the gateway write that it can be with another value. `gap`: the
    /// gateway writes between the ones of its neighbours.
    fn unmatched(&self, w: &Took, mut gap: Range<usize>, t: &Times) -> (Source, Option<usize>) {
        let seen = w.when.after >= t.clear && w.when.at + SETTLE_MS <= t.gateway;
        // the ledger has no number for a NaN or an infinity
        if !seen || w.value.is_nan() {
            return (Source::Unknown, None);
        }
        let k = gap.find(|&k| self.sent[k].became(w));
        let source = match k {
            None => Source::NoSource,
            // the RTU can still show the gateway write with its own value
            Some(k) if t.rtu < self.sent[k].when.at + SETTLE_MS => Source::Unknown,
            Some(_) => Source::Changed,
        };
        (source, k)
    }

    /// The source of each row in `took`. What is settled, and gateway writes that never went down, leave.
    fn judge(&mut self, t: &Times) -> BTreeMap<u64, Verdict> {
        let is = self.align(t.gateway);
        let mut sources = vec![];
        let (mut from, mut done, mut cut, mut late) = (0, 0, 0, 0);
        let mut changed = vec![];
        for (i, w) in self.took.iter().enumerate() {
            let next = is[i..].iter().flatten().next();
            let (source, k) = match is[i] {
                Some(k) => (self.sent[k].source(), Some(k)),
                None => self.unmatched(w, from..next.copied().unwrap_or(self.sent.len()), t),
            };
            from = k.map_or(from, |k| k + 1);
            sources.push(source);
            // when the last of the writes was seen that this source rests on
            late = w
                .when
                .at
                .max(k.map_or(late, |k| late.max(self.sent[k].when.at)));
            if late + SETTLE_MS <= t.gateway.min(t.rtu) {
                done = i + 1;
                match is[i] {
                    Some(k) => cut = k + 1,
                    None => changed.extend(k),
                }
            }
        }
        let paired: BTreeSet<usize> = is.into_iter().flatten().collect();
        let out = verdicts(&self.took, &sources, done);
        self.took.drain(..done);
        // "changed" is a guess from the order: the gateway may still have to send the write
        changed.iter().for_each(|&k| self.sent[k].doubt = true);
        self.prune(cut, &paired, t.rtu);
        out
    }

    /// Drop the gateway writes before `cut`, and the old ones that the RTU never took. A gateway gives up a repeat, but it sends
    /// a write when the RTU comes back, however late, unless a newer one took its place.
    fn prune(&mut self, cut: usize, paired: &BTreeSet<usize>, rtu: u64) {
        let given_up = |k: usize, s: &Sent| match s.repeat {
            true => Some(s.when.at),
            false => (self.sent[k + 1..].iter())
                .find(|o| !o.repeat && o.gateway == s.gateway)
                .map(|o| o.when.at),
        };
        let waits = |k, s: &Sent| given_up(k, s).is_none_or(|t| t + KEEP_MS >= rtu);
        let keep: Vec<bool> = (self.sent.iter().enumerate())
            .map(|(k, s)| k >= cut && (paired.contains(&k) || waits(k, s)))
            .collect();
        let mut keep = keep.into_iter();
        self.sent.retain(|_| keep.next() == Some(true));
    }

    /// Rows of a ledger are missing. What the RTU was seen to take is done with. A gateway write from before `until` that is left
    /// can be in the missing rows, or the gateway can still have to send it. Returns the rows of the RTU that are done with.
    fn missed(&mut self, until: u64) -> Vec<u64> {
        let taken = self.align(u64::MAX).into_iter().flatten().last();
        self.sent.drain(..taken.map_or(0, |k| k + 1));
        (self.sent.iter_mut()).for_each(|s| s.doubt |= s.when.after < until);
        self.took.drain(..).map(|w| w.row).collect()
    }

    /// So many writes came to the RTU that some rows left its ledger before the read at `at`. The gateway writes are all known, so
    /// a write that none of them equals has no source all the same. But the RTU may have had the ones that are left in a lost row.
    fn flooded(&mut self, at: u64) {
        let paired: BTreeSet<usize> = self.align(u64::MAX).into_iter().flatten().collect();
        for (k, s) in self.sent.iter_mut().enumerate() {
            s.doubt |= !paired.contains(&k);
        }
        self.flood = at;
    }
}

/// What the `sources` of the writes `took` say of each row. The first `done` of them are settled.
fn verdicts(took: &[Took], sources: &[Source], done: usize) -> BTreeMap<u64, Verdict> {
    let mut out: BTreeMap<u64, Verdict> = BTreeMap::new();
    for (i, (w, &s)) in took.iter().zip(sources).enumerate() {
        let settled = (i < done).then_some(s);
        let v = out.entry(w.row).or_insert(Verdict { now: s, settled });
        v.now = v.now.max(s);
        v.settled = v.settled.max(settled);
    }
    out
}

#[derive(Default)]
struct Points(BTreeMap<Key, Point>);

impl Points {
    /// Rows of `host`, read at `when`, are missing for the point of `x`. Returns the rows of the RTU that are done with.
    fn missed(&mut self, x: &Route, host: &str, when: When) -> Vec<u64> {
        let until = match x.rtu == host && when.after > 0 {
            // Studio read the RTU until it went off, so a write from some time after that was never in it
            true => when.after + SETTLE_MS,
            false => u64::MAX,
        };
        (self.0.get_mut(&key(x))).map_or(vec![], |p| p.missed(until))
    }

    /// Put `n` writes of `row`, a row of `host`, into the lists of the points that it is about. `gap`: rows before it are missing.
    /// Returns the rows of `host` that have a write which nobody will judge.
    fn take(
        &mut self,
        routes: &[&Route],
        host: &str,
        row: &Row,
        n: usize,
        (when, gap): (When, bool),
    ) -> Vec<u64> {
        for x in (routes.iter()).filter(|x| x.gateway == host && x.tag == row.tag) {
            let p = self.0.entry(key(x)).or_default();
            if row.rejected {
                // a newer write took its place before it went down
                p.sent.retain(|s| s.seq != row.seq || s.gateway != host);
            } else {
                let doubt = gap || when.after < p.flood;
                push(&mut p.sent, n, || Sent::new(x, row, when, doubt));
            }
        }
        // two gateways can write one point: the RTU has one row for each write all the same. What it had before Studio read it
        // for the first time can be days old, and matches nothing
        let to =
            |x: &&&Route| when.after > 0 && x.rtu == host && x.via == row.via && x.point == row.tag;
        let Some(x) = routes.iter().find(to) else {
            return vec![row.id()];
        };
        let took = &mut self.0.entry(key(x)).or_default().took;
        let old = push(took, n, || Took {
            row: row.id(),
            value: row.value,
            when,
        });
        old.into_iter().map(|w| w.row).collect()
    }
}

/// Add `n` of the same and keep the newest `RING`. Returns the ones that had to go.
fn push<T>(v: &mut Vec<T>, n: usize, new: impl Fn() -> T) -> Vec<T> {
    v.extend((0..n).map(|_| new()));
    v.drain(..v.len().saturating_sub(RING)).collect()
}

/// What a read of a ledger says.
pub struct Told {
    /// The host and the id of each row that it says something about.
    pub rows: Vec<(String, u64)>,
    /// How many writes left the ledger since the last read, so that nobody saw them.
    pub missed: u64,
}

/// The writes of all gateways and RTUs, lined up.
#[derive(Default)]
pub struct Sources {
    hosts: BTreeMap<String, Seen>,
    points: Points,
}

impl Sources {
    /// The source of a row of `host`, by its id (the `seq`, or the first `seq` of a run of repeats).
    pub fn of(&self, host: &str, id: u64) -> Source {
        let row = self.hosts.get(host).and_then(|h| h.rows.get(id));
        row.map_or(Source::Unknown, |l| l.settled.max(l.now))
    }

    /// Take in one read of a ledger.
    pub fn read(&mut self, routes: &[Route], r: &Read) -> Told {
        let rows: Vec<Row> = (r.rows.iter()).filter_map(|e| Row::of(e, r)).collect();
        let mine: Vec<&Route> = (routes.iter())
            .filter(|x| x.gateway == r.host || x.rtu == r.host)
            .collect();
        let seen = self.hosts.entry(r.host.into()).or_default();
        let when = When {
            after: seen.asked,
            at: r.to,
        };
        if r.first {
            *seen = Seen::default();
        }
        seen.asked = r.from;
        let last = seen.last;
        // of rows that Studio did not see it cannot say what they match
        let gap = r.first || seen.lost(&rows);
        if gap {
            self.gap(&mine, r, when);
        }
        let seen = self.hosts.entry(r.host.into()).or_default();
        let (mut out, mut new) = (vec![], 0u64);
        for row in &rows {
            let n = seen.news(row);
            new = new.saturating_add(n);
            let n = n.min(RING as u64) as usize;
            let done = self.points.take(&mine, r.host, row, n, (when, gap));
            if n > 0 {
                out.push((r.host.to_string(), row.id()));
                done.into_iter().for_each(|id| seen.close(id));
            }
        }
        // each write has a number, so a number that no row stands for is a write that is gone
        let missed = match r.first {
            true => 0,
            false => (seen.last - last).saturating_sub(new),
        };
        let keys: BTreeSet<Key> = (mine.into_iter().map(key))
            .filter(|k| self.points.0.contains_key(k))
            .collect();
        out.extend(keys.into_iter().flat_map(|k| self.judge(routes, k)));
        Told { rows: out, missed }
    }

    /// Rows are missing before the ones of the read `r`, for the points `mine`.
    fn gap(&mut self, mine: &[&Route], r: &Read, when: When) {
        for x in mine {
            if !r.first && x.gateway != r.host {
                (self.points.0.entry(key(x)).or_default()).flooded(r.to);
                continue;
            }
            let done = self.points.missed(x, r.host, when);
            let rtu = self.hosts.entry(x.rtu.clone()).or_default();
            done.into_iter().for_each(|id| rtu.close(id));
            self.hosts.entry(r.host.into()).or_default().since = r.to;
        }
    }

    /// Say what is known now of the writes of one point. Returns the host and the id of each row.
    fn judge(&mut self, routes: &[Route], k: Key) -> Vec<(String, u64)> {
        let read = |h: &str| self.hosts.get(h).map_or((0, 0), |s| (s.asked, s.since));
        let (rtu, since) = read(&k.0);
        let mut t = Times {
            gateway: u64::MAX,
            rtu,
            clear: since + SETTLE_MS,
        };
        for x in routes.iter().filter(|x| is_to(x, &k)) {
            let (asked, since) = read(&x.gateway);
            t.gateway = t.gateway.min(asked);
            t.clear = t.clear.max(since + SETTLE_MS);
        }
        let told = self.points.0.entry(k.clone()).or_default().judge(&t);
        let seen = self.hosts.entry(k.0.clone()).or_default();
        (told.into_iter())
            .map(|(id, v)| {
                seen.label(id, v.now);
                v.settled.into_iter().for_each(|s| seen.settle(id, s));
                (k.0.clone(), id)
            })
            .collect()
    }
}
