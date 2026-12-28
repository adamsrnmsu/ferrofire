//! Going back in plant time (`REWIND=` on the control port, docs/field-device-config.md "Go back in plant time"). A device
//! with `<control rewind="true"/>` keeps what it knew at the first scan of each plant second. The plant time comes with the
//! datagrams (`_ff.pt` and `_ff.back`), so the device needs no clock of its own. After a rewind it neither scans nor takes values
//! until the plant has gone back too.

use super::{Inner, State, Store};
use crate::hint::lock;
use crate::model::{Checkpoint, Ring, Value};
use crate::rewind::{PlantTime, HOLD};
use std::time::Instant;
use tokio::sync::oneshot;

/// The plant time of the moment a device went back to, or why it did not.
pub type Landed = Result<f64, String>;

/// What `<logic>` and `<ladder>` remember between two scans: the delay timers, and the model with its first-scan flag.
pub struct Memory {
    pub timers: Vec<Option<i64>>,
    pub ladder: Option<(Checkpoint, bool)>,
}

/// One moment of a device. The maps of a running store gain and lose no key, so their values are in the same order each time.
struct Moment {
    at: Instant,
    points: Vec<Value>,
    /// The ACKed values that waited for the stream: which point, the value, until when.
    holds: Vec<(usize, Value, Instant)>,
    internal: Vec<Value>,
    memory: Memory,
}

#[derive(Default)]
pub(super) struct Past {
    ring: Ring<Moment>,
    /// The newest plant time heard.
    plant: Option<PlantTime>,
    /// Back, and the plant is not yet: the plant time of before the rewind, and when to stop waiting.
    wait: Option<(PlantTime, Instant)>,
    asked: Option<(f64, oneshot::Sender<Landed>)>,
}

impl Past {
    /// Whether the device takes a datagram of this plant time. After a rewind the plant says that it went back. A provider that
    /// was started again does not count that, but its time is earlier. Without a rewind, a time that is a little older than the
    /// newest came late; only a plant that went back is a second or more behind.
    pub(super) fn hears(&mut self, heard: Option<PlantTime>) -> bool {
        let Some((t, back)) = heard else { return true };
        if self
            .wait
            .is_some_and(|((before, n), _)| back == n && t >= before)
        {
            return false;
        }
        self.wait = None;
        let late = self.plant.filter(|p| t > p.0 - 1.0);
        self.plant = Some((late.map_or(t, |p| t.max(p.0)), back));
        true
    }
}

impl Inner {
    fn moment(&self, memory: Memory) -> Moment {
        let points = || self.points.values();
        let hold = |(i, p): (usize, &super::Point)| p.hold.map(|(v, until)| (i, v, until));
        Moment {
            at: Instant::now(),
            points: points().map(|p| p.value).collect(),
            holds: points().enumerate().filter_map(hold).collect(),
            internal: self.internal.values().copied().collect(),
            memory,
        }
    }

    fn put_back(&mut self, m: &Moment, now: Instant) {
        for (p, v) in self.points.values_mut().zip(&m.points) {
            (p.value, p.hold) = (*v, None);
        }
        for (i, v, until) in &m.holds {
            if let Some(p) = self.points.values_mut().nth(*i) {
                p.hold = Some((*v, *until + (now - m.at)));
            }
        }
        for (slot, v) in self.internal.values_mut().zip(&m.internal) {
            *slot = *v;
        }
        self.queue.clear();
        self.asked.clear();
        self.sent.clear();
        let replaced = self.replaced.drain().flat_map(|(_, old)| old);
        let open = replaced.map(|(seq, _)| seq);
        for seq in open.chain(self.noted.drain().map(|(_, seq)| seq)) {
            let why = "dropped by a rewind";
            self.ledger.set_state(seq, State::Rejected, why);
        }
    }
}

impl Store {
    /// Remember a moment per plant second from now on (`<control rewind="true"/>`).
    pub fn allow_rewind(&self) {
        lock(&self.0).past = Some(Past::default());
    }

    /// The oldest plant time this device can go back to and the newest it heard; `None`: it is not allowed to go back.
    pub fn rewind_span(&self) -> Option<(Option<f64>, Option<f64>)> {
        let s = lock(&self.0);
        s.past
            .as_ref()
            .map(|p| (p.ring.oldest(), p.plant.map(|h| h.0)))
    }

    /// Ask the scan thread to put the device back to plant time `t`. It answers between two scans.
    pub fn ask_rewind(&self, t: f64) -> Result<oneshot::Receiver<Landed>, String> {
        let mut s = lock(&self.0);
        let past = s.past.as_mut();
        let past = past.ok_or(r#"REWIND is off: the config needs <control rewind="true"/>"#)?;
        let (tx, rx) = oneshot::channel();
        past.asked = Some((t, tx));
        Ok(rx)
    }

    pub fn rewind_asked(&self) -> bool {
        let s = lock(&self.0);
        s.past.as_ref().is_some_and(|p| p.asked.is_some())
    }

    /// Before a scan: remember this moment if it is the first of its plant second.
    pub fn keep_moment(&self, memory: impl FnOnce() -> Memory) {
        let mut s = lock(&self.0);
        let past = s.past.as_mut();
        let due = past.and_then(|p| p.plant.filter(|h| p.ring.due(h.0)));
        if let Some((t, _)) = due {
            let m = s.moment(memory());
            if let Some(p) = s.past.as_mut() {
                p.ring.push(t, m);
            }
        }
    }

    /// Forget every moment: a new ladder program cannot take the old one's memory.
    pub fn forget_moments(&self) {
        if let Some(p) = lock(&self.0).past.as_mut() {
            p.ring.clear();
        }
    }

    /// Answer `ask_rewind`: put the store back, and hand the memory of the logic to `restore`. Whether the device went back.
    pub fn go_back(&self, restore: impl FnOnce(&Memory)) -> bool {
        let mut s = lock(&self.0);
        let Some(mut past) = s.past.take() else {
            return false;
        };
        let Some((to, answer)) = past.asked.take() else {
            s.past = Some(past);
            return false;
        };
        let now = Instant::now();
        let landed = match past.plant {
            Some((p, _)) if p >= to => past.ring.back_to(to).map(|(at, m)| {
                s.put_back(m, now);
                restore(&m.memory);
                at
            }),
            _ => Err(format!("the device has not heard plant time {to:.3} s")),
        };
        let back = landed.is_ok();
        if let Some(heard) = past.plant.filter(|_| back) {
            let before = past.wait.map_or(heard, |w| w.0);
            past.wait = Some((before, now + HOLD));
            past.plant = Some((to, before.1));
        }
        s.past = Some(past);
        let _ = answer.send(landed); // the asker may be gone
        back
    }

    /// Whether the device and the plant are at the same time, so that a scan makes sense. A device that went back alone goes on
    /// after `HOLD`, and says so.
    pub fn with_plant(&self) -> bool {
        self.with_plant_at(Instant::now())
    }

    fn with_plant_at(&self, now: Instant) -> bool {
        let mut s = lock(&self.0);
        let Some(past) = s.past.as_mut() else {
            return true;
        };
        match past.wait {
            Some((_, until)) if now < until => false,
            Some(_) => {
                tracing::error!("control: this device went back, but the plant did not in {} s; the device runs on", HOLD.as_secs());
                past.wait = None;
                past.ring.clear();
                true
            }
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Layout;
    use super::*;
    use crate::fd::ledger::State;
    use crate::model::Kind;
    use std::time::Duration;

    fn device() -> Store {
        let s = Store::new(Layout {
            points: ["a", "b", "c"]
                .map(|p| (p.into(), Kind::Analog, None))
                .into(),
            external: ["a", "b", "c"].map(|p| (p.into(), p.into())).into(),
            internal: vec![
                ("n".into(), Value::Analog(1.0)),
                ("m".into(), Value::Analog(2.0)),
            ],
        });
        s.allow_rewind();
        s
    }

    fn keep(s: &Store) {
        s.keep_moment(|| Memory {
            timers: vec![],
            ladder: None,
        });
    }

    fn back(s: &Store, t: f64) -> Landed {
        let mut rx = s.ask_rewind(t).unwrap();
        assert!(s.rewind_asked());
        s.go_back(|_| ());
        assert!(!s.rewind_asked());
        rx.try_recv().unwrap()
    }

    fn values(s: &Store) -> Vec<f64> {
        ["a", "b", "c", "n", "m"]
            .iter()
            .map(|t| s.get_f64(t).unwrap())
            .collect()
    }

    #[test]
    fn values_and_holds_come_back_and_what_waited_is_dropped() {
        let v = Value::Analog;
        let s = device();
        s.publish_all([("a", 1.0), ("b", 2.0), ("c", 3.0)], 7, Some((1.0, 0)));
        s.ack("b", v(20.0)); // the stream does not show it yet
        s.write("n", v(5.0)).unwrap();
        s.apply_internal();
        keep(&s);
        let kept = values(&s);
        assert_eq!(kept, [1.0, 20.0, 3.0, 5.0, 2.0]);

        s.publish_all([("a", 9.0), ("b", 20.0), ("c", 9.0)], 8, Some((2.0, 0)));
        s.ack("c", v(30.0)); // a hold of after the moment
        for (t, x) in [("n", 6.0), ("m", 7.0)] {
            s.write(t, v(x)).unwrap();
        }
        s.apply_internal();
        s.write_via("a", v(4.0), "me", "tui").unwrap();
        s.pending(0); // in flight
        s.write_via("a", v(5.0), "me", "tui").unwrap(); // and replaced
        s.write_via("b", v(6.0), "me", "tui").unwrap();
        assert_eq!(back(&s, 1.0), Ok(1.0));

        assert_eq!(values(&s), kept);
        assert_eq!(s.health().queued, 0);
        let log = s.log_since(0);
        let ends: Vec<_> = log.iter().map(|e| (e.state, e.reason.as_str())).collect();
        assert_eq!(ends, [(State::Rejected, "dropped by a rewind"); 3]);
        s.update("a", |_, queued, asked| {
            assert!(queued.is_none() && asked.is_none());
            None
        });
        // the ACKed `b` waits for the stream again, `c` does not
        s.publish_all([("b", 2.0), ("c", 3.5)], 9, Some((1.0, 0)));
        assert_eq!(values(&s)[..3], [1.0, 20.0, 3.5]);
        s.ack("a", v(4.0)); // the late answer to a dropped write is no news to the ledger
        assert_eq!(s.log_since(0)[0].state, State::Rejected);
    }

    #[test]
    fn a_hold_has_the_time_left_that_it_had() {
        let s = device();
        s.publish_all([], 0, Some((1.0, 0)));
        let now = Instant::now();
        s.ack_at("a", Value::Analog(5.0), now);
        let mut g = lock(&s.0);
        let m = g.moment(Memory {
            timers: vec![],
            ladder: None,
        });
        let left = m.holds[0].2 - m.at;
        let later = m.at + Duration::from_secs(60);
        g.put_back(&m, later);
        assert_eq!(g.points["a"].hold.unwrap().1, later + left);
        assert!(g.points["b"].hold.is_none());
    }

    #[test]
    fn after_a_rewind_only_the_plant_that_went_back_is_heard() {
        let s = device();
        let say = |x: f64, t: Option<f64>| {
            s.publish_all([("a", x)], 0, t.map(|t| (t, 0)));
            s.get_f64("a").unwrap()
        };
        for t in [1.0, 2.0, 3.0] {
            say(t, Some(t));
            keep(&s);
        }
        assert_eq!(say(3.5, Some(3.5)), 3.5);
        assert_eq!(back(&s, 2.0), Ok(2.0));
        assert_eq!(say(8.0, Some(3.5)), 2.0, "the held plant");
        assert_eq!(say(8.0, Some(4.0)), 2.0);
        assert!(!s.with_plant());
        // a second rewind while it waits: the same plant is still the old one
        assert_eq!(back(&s, 1.0), Ok(1.0));
        assert_eq!(say(8.0, Some(3.5)), 1.0);
        assert_eq!(
            say(6.0, None),
            6.0,
            "a provider without plant time is another one"
        );
        assert!(!s.with_plant());
        assert_eq!(say(1.1, Some(1.1)), 1.1);
        assert!(s.with_plant());
        assert_eq!(say(9.0, Some(3.5)), 9.0);
    }

    /// A plant that publishes seldom says the same time before and after a rewind, or a later one.
    #[test]
    fn a_plant_that_says_it_went_back_is_heard_at_any_time() {
        let s = device();
        let say = |x: f64, heard| {
            s.publish_all([("a", x)], 0, Some(heard));
            keep(&s);
            (s.get_f64("a").unwrap(), s.with_plant())
        };
        for t in [6.0, 8.0] {
            say(t, (t, 0));
        }
        assert_eq!(back(&s, 8.0), Ok(8.0), "the last time it heard");
        assert_eq!(say(5.0, (8.0, 0)), (8.0, false), "the held plant");
        assert_eq!(say(5.0, (8.0, 1)), (5.0, true));
        assert_eq!(say(6.0, (10.0, 1)), (6.0, true));
        assert_eq!(back(&s, 9.0), Ok(10.0));
        assert_eq!(say(7.0, (10.0, 1)), (6.0, false));
        assert_eq!(back(&s, 8.0), Ok(8.0), "a second time while it waits");
        assert_eq!(say(7.0, (10.0, 1)), (8.0, false));
        assert_eq!(say(7.0, (12.0, 2)), (7.0, true));
        assert_eq!(s.rewind_span(), Some((Some(6.0), Some(12.0))));
    }

    #[test]
    fn a_late_datagram_is_not_a_plant_that_went_back() {
        let s = device();
        assert!(!s.go_back(|_| ()), "nobody asked");
        for t in [1.0, 2.0, 3.0] {
            s.publish_all([], 0, Some((t, 0)));
            keep(&s);
        }
        s.publish_all([], 0, Some((2.95, 0)));
        keep(&s);
        assert_eq!(s.rewind_span(), Some((Some(1.0), Some(3.0))));
        s.publish_all([], 0, Some((2.0, 0))); // a second is
        keep(&s);
        assert_eq!(s.rewind_span(), Some((Some(2.0), Some(2.0))));
        s.forget_moments();
        assert_eq!(s.rewind_span(), Some((None, Some(2.0))));
    }

    #[test]
    fn a_device_that_went_back_alone_goes_on_after_a_while() {
        let s = device();
        s.publish_all([], 0, Some((1.0, 0)));
        keep(&s);
        s.publish_all([], 0, Some((2.0, 0)));
        back(&s, 1.0).unwrap();
        let now = Instant::now();
        assert!(!s.with_plant_at(now + HOLD - Duration::from_secs(5)));
        assert!(s.with_plant_at(now + HOLD + Duration::from_secs(1)));
        assert!(s.with_plant(), "for good");
        assert_eq!(s.rewind_span(), Some((None, Some(1.0))));
        // the wait ends at its last moment, not after it
        s.publish_all([], 0, Some((2.0, 0)));
        keep(&s);
        back(&s, 2.0).unwrap(); // the newest time heard is one to go to
        let until = lock(&s.0).past.as_ref().unwrap().wait.unwrap().1;
        assert!(s.with_plant_at(until));
    }

    #[test]
    fn without_permission_nothing_is_kept() {
        let s = Store::new(Layout::default());
        s.publish_all([], 0, Some((1.0, 0)));
        s.keep_moment(|| unreachable!());
        s.forget_moments();
        assert!(s.with_plant() && !s.rewind_asked() && !s.go_back(|_| ()));
        assert_eq!(s.rewind_span(), None);
        assert!(s.ask_rewind(1.0).is_err());
    }
}
