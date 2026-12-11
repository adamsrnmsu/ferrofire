//! The write ledger: the last 256 operator writes (control port, Modbus, DNP3) and where each one stands. It is for display
//! only (spec 9.1): nothing gates a write on it, and it is lost when the device restarts.

use crate::model::Value;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

const RING: usize = 256;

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
}

#[derive(Default)]
pub struct Ledger {
    last: u64,
    ring: VecDeque<Entry>,
}

impl Ledger {
    /// Record a write in state `Queued`; returns its sequence number (1, 2, 3, ...).
    pub fn add(&mut self, by: &str, via: &'static str, tag: &str, value: Value) -> u64 {
        self.last += 1;
        if self.ring.len() == RING {
            self.ring.pop_front();
        }
        let t_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.ring.push_back(Entry {
            seq: self.last,
            t_ms,
            by: by.into(),
            via,
            tag: tag.into(),
            value,
            state: State::Queued,
            reason: String::new(),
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
