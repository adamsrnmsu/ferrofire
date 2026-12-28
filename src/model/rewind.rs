//! Going back in plant time: checkpoints of a plain model, and the ring that keeps one per plant second.

use super::{Held, Model};
use std::collections::VecDeque;

/// The most seconds a plant can go back.
pub const BACK: u32 = 600;

/// The entries of a ring: one per second of `BACK`, the one that begins it, and a few to spare for a field device, whose
/// entries lie a little after the provider's.
const KEEP: usize = BACK as usize + 10;

/// `t` in whole milliseconds, as a datagram carries it (`_ff.pt`): the sum of many `dt` can end just below a whole second.
fn ms(t: f64) -> f64 {
    (t * 1e3).round() / 1e3
}

/// The last plant seconds as `(plant time, what was true then)`, oldest first, one entry per second.
pub struct Ring<T>(VecDeque<(f64, T)>);

impl<T> Default for Ring<T> {
    fn default() -> Self {
        Ring(VecDeque::with_capacity(KEEP)) // it never grows past what `keep_past` says
    }
}

impl<T> Ring<T> {
    /// Whether the plant second of `t` has no entry yet. A second before the newest entry's belongs to another run of the
    /// plant (a provider that restarted, or that went back alone): the entries of the old run go.
    pub fn due(&mut self, t: f64) -> bool {
        let now = ms(t).floor();
        if self.newest().is_some_and(|n| now < n.floor()) {
            self.clear();
        }
        self.newest().is_none_or(|n| now > n.floor())
    }

    pub fn push(&mut self, t: f64, x: T) {
        if self.0.len() == KEEP {
            self.0.pop_front();
        }
        self.0.push_back((ms(t), x));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn oldest(&self) -> Option<f64> {
        self.0.front().map(|e| e.0)
    }

    fn newest(&self) -> Option<f64> {
        self.0.back().map(|e| e.0)
    }

    /// The time of the newest entry that is not after `t`.
    pub fn before(&self, t: f64) -> Result<f64, String> {
        let at = self.0.iter().rev().map(|e| e.0).find(|at| *at <= ms(t));
        at.ok_or_else(|| self.lacks(t))
    }

    /// What was true at `t`, with the time it was kept at: the first entry from `t` on, because an entry is made before
    /// anything that saw its time. Later entries go, and this one stands for `t` from now on.
    pub fn back_to(&mut self, t: f64) -> Result<(f64, &T), String> {
        let at = ms(t);
        let found = self.0.iter().position(|e| e.0 >= at);
        let Some(i) = found.filter(|_| self.oldest() <= Some(at)) else {
            return Err(self.lacks(t));
        };
        self.0.truncate(i + 1);
        let e = &mut self.0[i];
        Ok((std::mem::replace(&mut e.0, at), &e.1))
    }

    fn lacks(&self, t: f64) -> String {
        match (self.oldest(), self.newest()) {
            (Some(a), Some(b)) => {
                format!("no checkpoint for plant time {t:.3} s: they go from {a:.3} s to {b:.3} s")
            }
            _ => "no checkpoint was made yet".into(),
        }
    }
}

/// A plain model at one moment. Every expression is a function of the values alone, so the values are all of its state.
pub struct Checkpoint {
    time: f64,
    v: Vec<f64>,
    held: Held,
}

impl Model {
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            time: self.time,
            v: self.v.clone(),
            held: self.held.clone(),
        }
    }

    pub fn restore(&mut self, c: &Checkpoint) {
        self.time = c.time;
        self.v.clone_from(&c.v);
        self.held.clone_from(&c.held);
    }

    /// Keep a checkpoint per plant second from now on. Returns the most bytes they can take, or why this model cannot go
    /// back: a part of its state is not in its values.
    pub fn keep_past(&mut self) -> Result<usize, String> {
        let more = [
            (self.power.is_some(), "a power section"),
            (self.water.is_some(), "a water network"),
            (!self.lines.is_empty(), "transport lines"),
            (!self.hardware.is_empty(), "hardware devices"),
            (self.helics.is_some(), "a helics section"),
        ];
        if let Some((_, what)) = more.iter().find(|m| m.0) {
            return Err(format!(
                "the model has {what}, and only a plain model can go back"
            ));
        }
        self.past = Some(Ring::default());
        let held = self.published.len() * size_of::<(f64, bool)>();
        let one = size_of::<(f64, Checkpoint)>() + size_of_val(&self.v[..]) + held;
        Ok(KEEP * one)
    }

    pub fn keeps_past(&self) -> bool {
        self.past.is_some()
    }

    /// The start of a step: the writes of this moment are in and nothing has moved yet.
    pub(super) fn keep_moment(&mut self) {
        let Some(mut past) = self.past.take() else {
            return;
        };
        if past.due(self.time) {
            past.push(self.time, self.checkpoint());
        }
        self.past = Some(past);
    }

    /// Where `seconds` back from the last finished step lands: that step's time and the checkpoint's.
    pub fn look_back(&self, seconds: u32) -> Result<(f64, f64), String> {
        let past = self.past.as_ref();
        let past = past.ok_or("rewind is off: start the provider with `ferrofire run --rewind`")?;
        let now = self.time - self.dt;
        Ok((now, past.before(now - f64::from(seconds))?))
    }

    /// Put the model back to its checkpoint at `t` (a time from `look_back`). The next step is the one that was taken there.
    pub fn back_to(&mut self, t: f64) -> Result<(), String> {
        let mut past = self.past.take().unwrap_or_default();
        let done = past.back_to(t).map(|(_, c)| self.restore(c));
        self.past = Some(past);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;

    fn ring(times: &[f64]) -> Ring<usize> {
        let mut r = Ring::default();
        for (i, t) in times.iter().enumerate() {
            r.push(*t, i);
        }
        r
    }

    #[test]
    fn one_entry_per_plant_second_even_when_the_sum_of_dt_falls_short() {
        let (mut r, mut t, mut kept) = (Ring::default(), 0.0, vec![]);
        for _ in 0..=30 {
            if r.due(t) {
                r.push(t, ());
                kept.push(t);
            }
            t += 0.1; // 0.9999999999999999 after ten
        }
        assert!(kept[1] < 1.0, "{kept:?}");
        assert_eq!(
            r.0.iter().map(|e| e.0).collect::<Vec<_>>(),
            [0.0, 1.0, 2.0, 3.0]
        );
        assert!(!r.due(3.999) && r.due(4.0) && r.due(3.9996));
    }

    #[test]
    fn a_ring_is_bounded_and_drops_its_oldest() {
        let mut r = ring(&[]);
        for i in 0..KEEP + 5 {
            r.push(i as f64, i);
        }
        assert_eq!((r.0.len(), r.oldest()), (KEEP, Some(5.0)));
        assert!(r.0.len() > BACK as usize + 1);
    }

    #[test]
    fn before_is_the_newest_entry_not_after_the_time() {
        let r = ring(&[1.0, 2.0, 3.0]);
        assert_eq!(
            (r.before(2.9), r.before(3.0), r.before(99.0)),
            (Ok(2.0), Ok(3.0), Ok(3.0))
        );
        assert_eq!(r.before(1.9999), Ok(2.0), "the same millisecond");
        let e = r.before(0.5).unwrap_err();
        assert_eq!(
            e,
            "no checkpoint for plant time 0.500 s: they go from 1.000 s to 3.000 s"
        );
        assert_eq!(
            ring(&[]).before(1.0).unwrap_err(),
            "no checkpoint was made yet"
        );
    }

    /// A field device's entries lie after the whole second, and a long scan cycle skips some.
    #[test]
    fn back_to_takes_the_first_entry_from_the_time_on_and_forgets_what_came_after() {
        let mut r = ring(&[1.0, 2.4, 5.1, 6.1]);
        assert_eq!(r.back_to(4.0), Ok((5.1, &2)));
        assert_eq!(
            (r.newest(), r.0.len()),
            (Some(4.0), 3),
            "it stands for 4 s now"
        );
        assert!(r.due(5.0));
        assert_eq!(r.back_to(1.0), Ok((1.0, &0)));
        assert_eq!(r.0.len(), 1);
        for t in [0.9, 1.1] {
            assert!(r
                .back_to(t)
                .unwrap_err()
                .contains("from 1.000 s to 1.000 s"));
        }
        assert_eq!(r.0.len(), 1, "a refusal changes nothing");
    }

    #[test]
    fn a_plant_that_went_back_on_its_own_empties_the_ring() {
        let mut r = ring(&[1.0, 2.0, 3.2]);
        assert!(!r.due(3.0), "the same second is no step back");
        assert_eq!(r.0.len(), 3);
        assert!(r.due(2.9));
        assert_eq!(r.oldest(), None);
    }

    /// Integrators with limits, a rate-limited state, a body that bounces, noise from a clock and an input that is NaN.
    const PLANT: &str = "version: 1
dt: 0.1
substeps: 2
inputs:
  valve: {type: analog, default: 0.3}
  gate: {type: binary}
  bad: {type: analog, default: 1}
states:
  clock: {ode: '1', init: 0}
  level: {ode: 'valve - 0.05 * level + 0.01 * gauss(3, floor(clock * 10 + 0.5))', init: 2, min: 0, max: 5}
  speed: {toward: {target: 'gate * 10', rate: '0.7'}, init: 0}
bodies:
  cart: {speed: 'speed', init: {x: 1, dir: 1}, bounce: [0, 20]}
outputs:
  valve: {type: analog}
  gate: {type: binary}
  level: {type: analog}
  speed: {type: analog}
  cart.x: {type: analog}
  odd: {type: analog, expr: 'sqrt(bad)'}
  mix: {type: analog, expr: 'level * speed + cart.x'}
";

    /// One tick as the provider does it: writes, what is published, the step.
    fn tick(m: &mut Model, writes: &[(f64, &str, Value)]) -> Vec<(String, Value)> {
        let due = |w: &&(f64, &str, Value)| (w.0 - m.time).abs() < 0.05;
        let now: Vec<_> = writes
            .iter()
            .filter(due)
            .map(|w| (w.1.to_string(), w.2))
            .collect();
        assert!(m.apply_writes(&now).is_empty());
        let mut out: Vec<_> = m
            .snapshot()
            .into_iter()
            .map(|(t, v)| (t.to_string(), v))
            .collect();
        m.held.apply(&mut out, |_| ());
        m.step(m.dt);
        out
    }

    #[test]
    fn a_minute_back_and_the_same_writes_give_the_same_values() {
        let a = Value::Analog;
        let writes = [
            (7.0, "gate", Value::Binary(true)),
            (31.3, "valve", a(0.1)),
            (60.0, "valve", a(0.25)),
            (64.7, "gate", Value::Binary(false)),
            (70.0, "bad", a(-1.0)),
            (90.2, "gate", Value::Binary(true)),
            (101.0, "bad", a(4.0)),
        ];
        let mut m = Model::load(PLANT).unwrap();
        m.keep_past().unwrap();
        let first: Vec<_> = (0..=1200).map(|_| tick(&mut m, &writes)).collect();
        let (now, to) = m.look_back(60).unwrap();
        assert!((now - 120.0).abs() < 1e-6 && to == 60.0, "{now} {to}");
        m.back_to(to).unwrap();
        assert!((m.time - 60.0).abs() < 1e-6);
        // the write of 60.0 s is in the checkpoint: the plant had it at that moment
        let later: Vec<_> = writes.iter().copied().filter(|w| w.0 > 60.0).collect();
        for (i, want) in first.iter().enumerate().skip(600) {
            assert_eq!(&tick(&mut m, &later), want, "tick {i}");
        }
        assert!(first[600] != first[1200]);
        // the seconds since are kept again, and the ones before are still there
        assert_eq!(m.look_back(100).unwrap().1, 20.0);
        assert_eq!(m.look_back(1).unwrap().1, 119.0);
    }

    #[test]
    fn other_writes_after_the_rewind_give_other_values() {
        let mut m = Model::load(PLANT).unwrap();
        m.keep_past().unwrap();
        let first: Vec<_> = (0..=50).map(|_| tick(&mut m, &[])).collect();
        m.back_to(m.look_back(3).unwrap().1).unwrap();
        let again: Vec<_> = (0..=30)
            .map(|_| tick(&mut m, &[(3.0, "valve", Value::Analog(0.9))]))
            .collect();
        assert_eq!(first[20], again[0]);
        assert!(first[50] != again[30]);
    }

    #[test]
    fn the_past_is_off_unless_asked_for_and_says_what_it_takes() {
        let mut m = Model::load(PLANT).unwrap();
        m.step(0.1);
        assert!(!m.keeps_past());
        assert!(m
            .look_back(1)
            .unwrap_err()
            .contains("ferrofire run --rewind"));
        let bytes = m.keep_past().unwrap();
        assert!(m.keeps_past());
        let one = 8 * m.v.len() + 16 * m.published.len();
        let head = bytes / KEEP - one;
        assert!(
            bytes.is_multiple_of(KEEP) && (8..128).contains(&head),
            "{bytes}"
        );
        assert!(m.look_back(1).unwrap_err().contains("no checkpoint"));
        assert!(m.back_to(1.0).unwrap_err().contains("no checkpoint"));
        assert!(m.keeps_past());
    }

    /// Every bundled model that can go back does so exactly: edge memories, timers and program state are values too.
    #[test]
    fn the_bundled_plain_models_go_back_exactly() {
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data/models"));
        let mut plain = vec![];
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap().path();
            let text = std::fs::read_to_string(&f).unwrap();
            // the feeder of ieee8500 is made by a tool and not in the repo; a power model cannot go back anyway
            if text.contains("/target/") {
                continue;
            }
            let mut m = Model::load_in(&text, Some(dir)).unwrap();
            if m.keep_past().is_err() {
                continue;
            }
            let ticks = (12.0 / m.dt) as usize;
            let go = |m: &mut Model| {
                let mut out: Vec<_> = m
                    .snapshot()
                    .into_iter()
                    .map(|(t, v)| (t.to_string(), v))
                    .collect();
                m.held.apply(&mut out, |_| ());
                m.step(m.dt);
                out
            };
            let first: Vec<_> = (0..ticks).map(|_| go(&mut m)).collect();
            let to = m.look_back(5).unwrap().1;
            m.back_to(to).unwrap();
            let from = (m.time / m.dt).round() as usize;
            for (i, want) in first.iter().enumerate().skip(from) {
                assert_eq!(&go(&mut m), want, "{}: tick {i}", f.display());
            }
            plain.push(f.file_stem().unwrap().to_string_lossy().into_owned());
        }
        for want in ["waterway", "tank-start-stop"] {
            assert!(plain.iter().any(|p| p == want), "{plain:?}");
        }
    }

    #[test]
    fn a_model_with_more_state_than_its_values_is_refused_by_name() {
        let refused = |yaml: &str, dir: Option<&str>| {
            let mut m = Model::load_in(yaml, dir.map(std::path::Path::new)).unwrap();
            let e = m.keep_past().unwrap_err();
            assert!(!m.keeps_past());
            e
        };
        let e = refused(
            include_str!("../../data/models/pump-station.yaml"),
            Some("data/models"),
        );
        assert!(e.contains("a power section"), "{e}");
        let line = "version: 1\ndt: 0.1\nstates:\n  d: {ode: '1', init: 0}\nlines:\n  belt: {coord: d, length: 2, put: '1'}\n";
        assert!(refused(line, None).contains("transport lines"));
        let hw = "version: 1\ndt: 0.1\nhardware:\n- {name: b, endpoint: 'tcp://127.0.0.1:1', points: {x: {address: 1}}}\n";
        assert!(refused(hw, None).contains("hardware devices"));
        let pipes = "version: 2\ndt: 1\nblocks:\n- {id: up, type: reservoir, params: {head: 50}}\n- {id: dn, type: reservoir, params: {head: 20}}\n- {id: p, type: pipe, params: {length: 100, diameter: 0.3, c: 120}}\nwires:\n- {from: p.a, to: up.w}\n- {from: p.b, to: dn.w}\n";
        assert!(refused(pipes, None).contains("a water network"));
        let helics = "version: 1\ndt: 0.1\nstates:\n  x: {ode: '1', init: 0}\noutputs:\n  x: {type: analog}\nhelics:\n  publish: [{tag: x, key: k}]\n";
        assert!(refused(helics, None).contains("a helics section"));
        assert!(Model::load(crate::WATERWAY_YAML)
            .unwrap()
            .keep_past()
            .is_ok());
    }
}
