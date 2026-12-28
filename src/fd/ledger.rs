//! The write ledger: the last 256 operator writes (control port, Modbus, DNP3) and where each one stands. It is for display
//! only (spec 9.1): nothing gates a write on it, and it is lost when the device restarts.

use super::store::same;
use crate::model::Value;
use std::collections::VecDeque;

/// The reason of a write that took effect here and never went to the provider.
pub const LOCAL: &str = "local";

/// The most entries the ledger holds.
pub const RING: usize = 256;
/// The most entries of the ring that repeats may fill, so a client that writes the same values in a loop leaves the real
/// writes in it.
pub const REPEATS: usize = RING / 4;

/// Serializes as `queued`, `acked`, `rejected`, `no_reply`: the words `LOG=` and the UI use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// In the store's queue, not yet sent to the provider.
    Queued,
    /// The provider answered `ACK=`: it queued the write (not yet "applied").
    Acked,
    /// The provider answered `ERR=`, or a newer write replaced this one in the queue.
    Rejected,
    /// The provider did not answer; the write stays queued and is sent again next cycle.
    NoReply,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    /// Unix milliseconds when the write arrived.
    pub t_ms: u64,
    /// A label only, not authentication.
    pub by: String,
    /// `tui`, `modbus` or `dnp3`.
    pub via: &'static str,
    pub tag: String,
    pub value: Value,
    pub state: State,
    pub reason: String,
    /// `None` for a write that was queued.
    pub repeat: Option<Repeat>,
}

/// A command for a value the device-local tag already held. A run of them (the same tag, value, `by` and `via`, and no real
/// write of the tag in between) is one entry: each one takes the place of the last, with a new `seq` so a reader sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeat {
    /// The `seq` of the first one of the run: what tells a reader which row the entry replaces.
    pub first: u64,
    pub count: u64,
}

#[derive(Default)]
pub struct Ledger {
    last: u64,
    ring: VecDeque<Entry>,
}

impl Ledger {
    /// Record a write in state `Queued`; returns its sequence number (1, 2, 3, ...).
    pub fn add(&mut self, by: &str, via: &'static str, tag: &str, value: Value) -> u64 {
        self.push(by, via, tag, value, None)
    }

    /// Record a command that changes nothing. It is `Acked` at once: there is nothing to queue.
    pub fn repeat(&mut self, by: &str, via: &'static str, tag: &str, value: Value) {
        let run = self.run(by, via, tag, value);
        let old = run.and_then(|i| self.ring.remove(i)?.repeat);
        let mut repeats = (0..self.ring.len()).filter(|&i| self.ring[i].repeat.is_some());
        if let (Some(oldest), REPEATS) = (repeats.next(), repeats.count() + 1) {
            self.ring.remove(oldest);
        }
        let first = old.map_or(self.last + 1, |r| r.first);
        let count = old.map_or(0, |r| r.count) + 1;
        let seq = self.push(by, via, tag, value, Some(Repeat { first, count }));
        self.set_state(seq, State::Acked, LOCAL);
    }

    /// Where the entry is that a repeat takes the place of.
    fn run(&self, by: &str, via: &str, tag: &str, value: Value) -> Option<usize> {
        let of_tag = self.ring.iter().enumerate().rev();
        of_tag
            .filter(|(_, e)| e.tag == tag)
            .take_while(|(_, e)| e.repeat.is_some())
            .find(|(_, e)| e.by == by && e.via == via && same(&e.value, &value))
            .map(|(i, _)| i)
    }

    fn push(
        &mut self,
        by: &str,
        via: &'static str,
        tag: &str,
        value: Value,
        repeat: Option<Repeat>,
    ) -> u64 {
        self.last += 1;
        if self.ring.len() == RING {
            self.ring.pop_front();
        }
        let t_ms = crate::clock::now().as_millis() as u64;
        self.ring.push_back(Entry {
            seq: self.last,
            t_ms,
            by: by.into(),
            via,
            tag: tag.into(),
            value,
            state: State::Queued,
            reason: String::new(),
            repeat,
        });
        self.last
    }

    /// An entry that left the ring is gone: nothing happens.
    pub fn set_state(&mut self, seq: u64, state: State, reason: &str) {
        if let Some(e) = self.ring.iter_mut().rev().find(|e| e.seq == seq) {
            e.state = state;
            e.reason = reason.into();
        }
    }

    /// The entries with a sequence number above `seq`, oldest first.
    pub fn since(&self, seq: u64) -> Vec<Entry> {
        self.ring.iter().filter(|e| e.seq > seq).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(l: &mut Ledger, tag: &str) -> u64 {
        l.add("me", "tui", tag, Value::Analog(1.0))
    }

    #[test]
    fn ring_is_bounded_and_seq_increases() {
        let mut l = Ledger::default();
        let seqs: Vec<u64> = (0..300).map(|_| add(&mut l, "t")).collect();
        assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1));
        assert_eq!(seqs[0], 1);
        let all = l.since(0);
        assert_eq!(all.len(), 256);
        assert_eq!(all[0].seq, 45);
        assert_eq!(all[255].seq, 300);
    }

    #[test]
    fn since_returns_newer_only() {
        let mut l = Ledger::default();
        for _ in 0..3 {
            add(&mut l, "t");
        }
        let got: Vec<u64> = l.since(1).iter().map(|e| e.seq).collect();
        assert_eq!(got, [2, 3]);
        assert!(l.since(3).is_empty());
    }

    #[test]
    fn entry_holds_what_was_added_and_set_state_changes_one() {
        let mut l = Ledger::default();
        let a = l.add("ann", "modbus", "x", Value::Binary(true));
        let b = add(&mut l, "y");
        l.set_state(a, State::Rejected, "no");
        l.set_state(99, State::Acked, ""); // gone or never there: ignored
        let e = l.since(0);
        assert_eq!(
            (e[0].by.as_str(), e[0].via, e[0].tag.as_str()),
            ("ann", "modbus", "x")
        );
        assert_eq!(e[0].value, Value::Binary(true));
        assert_eq!((e[0].state, e[0].reason.as_str()), (State::Rejected, "no"));
        assert_eq!((e[1].seq, e[1].state), (b, State::Queued));
        assert!(e[0].t_ms > 1_700_000_000_000);
    }

    /// `(seq, first, count)` of the repeats.
    fn repeats(l: &Ledger) -> Vec<(u64, u64, u64)> {
        let all = l.since(0).into_iter();
        all.filter_map(|e| e.repeat.map(|r| (e.seq, r.first, r.count)))
            .collect()
    }

    #[test]
    fn a_run_of_repeats_is_one_entry_and_a_real_write_ends_it() {
        let mut l = Ledger::default();
        let on = Value::Binary(true);
        l.repeat("ann", "tui", "x", on);
        l.repeat("ann", "tui", "y", on);
        l.repeat("ann", "tui", "x", on);
        l.repeat("ann", "tui", "x", on);
        assert_eq!(repeats(&l), [(2, 2, 1), (4, 1, 3)]);
        let e = &l.since(3)[0];
        assert_eq!((e.state, e.reason.as_str()), (State::Acked, "local"));
        // another person, another way in and another value are runs of their own
        l.repeat("bob", "tui", "x", on);
        l.repeat("ann", "dnp3", "x", on);
        l.repeat("ann", "tui", "x", Value::Binary(false));
        l.repeat("ann", "tui", "x", on);
        let runs = [(2, 2, 1), (5, 5, 1), (6, 6, 1), (7, 7, 1), (8, 1, 4)];
        assert_eq!(repeats(&l), runs);
        assert_eq!(l.add("ann", "tui", "x", on), 9);
        l.repeat("ann", "tui", "x", on);
        assert_eq!(repeats(&l)[4..], [(8, 1, 4), (10, 10, 1)]);
    }

    #[test]
    fn repeats_leave_the_real_writes_in_the_ring() {
        let mut l = Ledger::default();
        for i in 0..65 {
            l.repeat("m", "modbus", &format!("r{i}"), Value::Analog(1.0));
        }
        let kept = repeats(&l);
        assert_eq!((kept.len(), kept[0]), (64, (2, 2, 1)), "the oldest went");
        let mut l = Ledger::default();
        let real: Vec<u64> = (0..192).map(|_| add(&mut l, "t")).collect();
        for i in 0..300 {
            l.repeat("m", "modbus", &format!("r{i}"), Value::Analog(1.0));
        }
        let all = l.since(0);
        assert_eq!(all.len(), 256);
        assert!(all[..192].iter().map(|e| e.seq).eq(real));
        assert_eq!(
            (all[192].tag.as_str(), all[255].tag.as_str()),
            ("r236", "r299")
        );
    }

    #[test]
    fn state_names() {
        let names = [State::Queued, State::Acked, State::Rejected, State::NoReply]
            .map(|s| serde_json::to_string(&s).unwrap());
        assert_eq!(
            names,
            ["\"queued\"", "\"acked\"", "\"rejected\"", "\"no_reply\""]
        );
    }
}
