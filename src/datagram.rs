//! The receiving side of ferrofire datagram v1 (docs/datagram-v1.md "Failure behaviour"): what a DISH-style
//! subscriber (the bench client, a future Rust field device) does with each datagram. Nothing a sender or the
//! network can do makes it panic; a datagram it cannot use is a `Reject`, never a crash.

use crate::bennu::unframe;
use crate::rewind::PlantTime;
use foldhash::fast::RandomState;
use std::collections::{HashMap, VecDeque};

/// How many recent `_ff.seq` values are remembered for duplicate detection; a seq this far behind the newest is dropped unseen.
const WINDOW: u64 = 256;

/// So many datagrams in a row that are too far behind, each newer than the last one, are the provider: what is remembered is wrong
/// (one forged datagram can do that).
const LATE: u64 = 20;

/// Why a datagram was ignored.
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// Not a RADIO frame, or the body is not UTF-8.
    Garbage,
    /// Another endpoint's group.
    WrongGroup,
    /// A duplicate or an older datagram than one already seen.
    Stale,
}

/// How current a tag's held value is.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Quality {
    Good,
    /// Not refreshed for `stale_after` publish periods: the last value is held, not live.
    Stale,
}

pub struct Receiver {
    group: String,
    /// Subscribed tag -> its number in `names` (a fast hasher: the tag names are ours, so no flooding guard is needed).
    known: HashMap<String, usize, RandomState>,
    names: Vec<String>,
    /// Newest `_ff.seq` and `_ff.t` seen.
    newest: Option<(u64, u64)>,
    /// The last `WINDOW` seqs accepted: a repeat of one is a duplicate.
    seen: VecDeque<u64>,
    /// How many datagrams came in a row, each with a higher `_ff.seq` than the one before, and the `_ff.seq` of the last one.
    rising: (u64, u64),
    /// Newest `_ff.cyc` applied per tag number: an older cycle's value never overwrites it.
    cyc: Vec<Option<u64>>,
    /// Newest `_ff.cyc` seen in any datagram: a tag's age is how far it is behind this.
    head: u64,
    stale_after: u64,
    /// Datagrams skipped between consecutive `_ff.seq` values (a late arrival of one takes it back).
    gaps: u64,
    /// `_ff.pt` and `_ff.back` of the last datagram.
    plant: Option<PlantTime>,
}

impl Receiver {
    pub fn new<'a>(group: &str, known: impl IntoIterator<Item = &'a str>) -> Receiver {
        let mut map = HashMap::with_hasher(RandomState::default());
        let mut names = vec![];
        for t in known {
            map.entry(t.to_string()).or_insert_with(|| {
                names.push(t.to_string());
                names.len() - 1
            });
        }
        Receiver {
            group: group.into(),
            cyc: vec![None; names.len()],
            known: map,
            names,
            newest: None,
            seen: VecDeque::new(),
            rising: Default::default(),
            head: 0,
            stale_after: 3,
            gaps: 0,
            plant: None,
        }
    }

    /// Datagrams missing from the `_ff.seq` run so far.
    pub fn gaps(&self) -> u64 {
        self.gaps
    }

    /// The plant time that the last datagram carried (a provider that runs with `--rewind`).
    pub fn plant(&self) -> Option<PlantTime> {
        self.plant
    }

    /// The newest `_ff.cyc` seen in any datagram (0 before one with a trailer).
    pub fn head(&self) -> u64 {
        self.head
    }

    /// Missed publish periods after which a held value turns `Stale` (default 3).
    pub fn set_stale_after(&mut self, periods: u64) {
        self.stale_after = periods;
    }

    /// `(quality, age in publish periods)` of a tag; `None` until a value with a `_ff.cyc` has been applied.
    /// Time passing with no datagram at all does not advance the age: a caller that needs that watches for silence itself.
    pub fn quality(&self, tag: &str) -> Option<(Quality, u64)> {
        let age = self.head - self.cyc[*self.known.get(tag)?]?;
        let q = if age >= self.stale_after {
            Quality::Stale
        } else {
            Quality::Good
        };
        Some((q, age))
    }

    /// The `(tag, value)` pairs this datagram contributes: only subscribed tags, `true`/`false` as 1/0, bad pairs skipped.
    /// Chunks of one cycle may arrive in any order. A datagram is stale when its `_ff.seq` was already seen (or is `WINDOW` behind
    /// the newest); a tag whose value is from an older `_ff.cyc` than the one applied is dropped. A lower seq with a newer `_ff.t`
    /// is a restarted provider: everything remembered is forgotten. So it is after `LATE` datagrams in a row that are too far behind.
    /// Datagrams without the trailer (a stock provider) are never stale.
    pub fn accept(&mut self, d: &[u8]) -> Result<Vec<(String, f64)>, Reject> {
        let pts = self.accept_ids(d)?;
        Ok(pts
            .into_iter()
            .map(|(i, x)| (self.names[i].clone(), x))
            .collect())
    }

    /// `accept` with each tag as its number (see `name`): no `String` is made for a tag.
    pub fn accept_ids(&mut self, d: &[u8]) -> Result<Vec<(usize, f64)>, Reject> {
        let (seq, cyc, t, out) = self.points(self.body_of(d)?);
        match seq {
            Some(seq) if self.duplicate(seq, t) => Err(Reject::Stale),
            Some(_) => self.newest_cycle(cyc, out),
            None => Ok(out),
        }
    }

    /// The name of tag number `id` from `accept_ids`.
    pub fn name(&self, id: usize) -> &str {
        &self.names[id]
    }

    /// The trailer (`_ff.seq`, `_ff.cyc`, `_ff.t`) and the subscribed `(tag, value)` pairs of a body.
    #[allow(clippy::type_complexity)]
    fn points(&mut self, body: &str) -> (Option<u64>, Option<u64>, u64, Vec<(usize, f64)>) {
        let (mut seq, mut cyc, mut t, mut out) = (None, None, 0, vec![]);
        let (mut plant, mut back) = (None, 0);
        for (name, val) in body.split(',').filter_map(|p| p.split_once(':')) {
            match name {
                "_ff.seq" => seq = val.parse().ok(),
                "_ff.cyc" => cyc = val.parse().ok(),
                "_ff.t" => t = val.parse().unwrap_or(0),
                "_ff.pt" => plant = value(val),
                "_ff.back" => back = val.parse().unwrap_or(0),
                _ => {
                    if let Some(&id) = self.known.get(name) {
                        out.extend(value(val).map(|v| (id, v)))
                    }
                }
            }
        }
        self.plant = plant.map(|t| (t, back));
        (seq, cyc, t, out)
    }

    /// Keep the values not older than the cycle already applied for their tag; some offered and none kept = stale.
    fn newest_cycle(
        &mut self,
        cyc: Option<u64>,
        mut out: Vec<(usize, f64)>,
    ) -> Result<Vec<(usize, f64)>, Reject> {
        let Some(cyc) = cyc else { return Ok(out) };
        // the seq is current, so this is no late datagram: the newest cycle is wrong
        if self.head.saturating_sub(cyc) >= WINDOW {
            self.cyc.fill(None);
            self.head = 0;
        }
        self.head = self.head.max(cyc);
        let before = out.len();
        out.retain(|&(id, _)| self.cyc[id].is_none_or(|c| cyc >= c));
        for &(id, _) in &out {
            self.cyc[id] = Some(cyc);
        }
        match out.is_empty() && before > 0 {
            true => Err(Reject::Stale),
            false => Ok(out),
        }
    }

    /// The body text of a datagram for our group, as UTF-8. The NUL is optional: pybennu sends none (ww-y87). The trailing comma is
    /// optional too, as for stock's InputModule: pybennu adds one only when it chunks a message over its MTU, so its HELICS, OPAL-RT
    /// and Siren providers end on a bare point (ww-9o1). UDP delivers a datagram whole, and every receiver's buffer holds the largest
    /// one, so a missing comma is never a cut.
    fn body_of<'a>(&self, d: &'a [u8]) -> Result<&'a str, Reject> {
        let (group, body) = unframe(d).ok_or(Reject::Garbage)?;
        if group != self.group {
            return Err(Reject::WrongGroup);
        }
        let body = body.strip_suffix(&[0]).unwrap_or(body);
        std::str::from_utf8(body).map_err(|_| Reject::Garbage)
    }

    /// This datagram is from another run of the provider than what is remembered: its clock moved on and its counter did not, or
    /// `LATE` of them in a row are too far behind.
    fn other_run(&mut self, seq: u64, t: u64) -> bool {
        // a datagram that is not behind has a higher seq than all that are, so one between them starts the count again
        let (n, last) = self.rising;
        self.rising = (if seq > last { n + 1 } else { 1 }, seq);
        let (s, lt) = self.newest.unwrap_or((seq, t));
        let behind = s.saturating_sub(seq) >= WINDOW;
        (behind && self.rising.0 >= LATE) || (seq <= s && t > lt)
    }

    /// Has this seq been seen (or is it too far behind)? If not, remember it.
    fn duplicate(&mut self, seq: u64, t: u64) -> bool {
        if self.other_run(seq, t) {
            self.seen.clear();
            self.cyc.fill(None);
            self.head = 0;
            self.newest = None;
        }
        let (s, lt) = self.newest.unwrap_or((seq, t));
        if s.saturating_sub(seq) >= WINDOW || self.seen.contains(&seq) {
            return true;
        }
        if seq > s {
            self.gaps = self.gaps.saturating_add(seq - s - 1);
        } else if seq < s {
            self.gaps = self.gaps.saturating_sub(1);
        }
        self.newest = Some((s.max(seq), lt.max(t)));
        self.seen.truncate(WINDOW as usize - 1);
        self.seen.push_front(seq);
        false
    }
}

/// `1.5` -> 1.5, `true` -> 1, `false` -> 0; anything else (or not finite) is not a number.
pub(crate) fn value(s: &str) -> Option<f64> {
    match s {
        "true" => Some(1.0),
        "false" => Some(0.0),
        _ => s.parse().ok().filter(|v: &f64| v.is_finite()),
    }
}
