//! How fast a run goes against the wall clock: its speed, pause and single steps, what the computer really reaches, and when
//! the next step is due. Every step is `dt` long at any speed, so the results do not depend on it.

use serde::Serialize;
use std::time::{Duration, Instant};

/// The speeds a run can have, in seconds of the run per second.
pub const SLOWEST: f64 = 0.1;
pub const FASTEST: f64 = 50.0;
/// How long a paused run sleeps when nobody wakes it.
const ASLEEP: Duration = Duration::from_secs(1);

/// What an event says about the time of its run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clock {
    /// Seconds of the run per second, as asked for: 1 is real time.
    pub speed: f64,
    /// The same as it was over about the last second: less than `speed` when the computer cannot keep up.
    pub reached: f64,
    pub paused: bool,
    /// The oldest moment that can still be looked at.
    pub from: Option<f64>,
    /// Why the run cannot go on from an earlier moment, when it cannot.
    pub no_back: Option<String>,
    /// Why the run has to stay at real time, when it has to.
    pub locked: Option<&'static str>,
}

/// Step `k` is due at `t0 + (k - k0) * dt / speed`. A change of the speed moves `t0`, so the steps before it are not made up for.
pub struct Pace {
    pub dt: f64,
    /// Steps done.
    pub k: u64,
    speed: f64,
    paused: bool,
    /// Seconds between two events.
    publish: f64,
    t0: Instant,
    k0: u64,
    /// The longest step since the last event, in milliseconds.
    pub worst: f64,
    /// Steps so far that finished after their deadline plus `dt`.
    pub overruns: u64,
    /// Where `reached` is measured from.
    mark: (Instant, u64),
    reached: f64,
}

impl Pace {
    pub fn new(dt: f64, publish: Duration) -> Pace {
        let now = Instant::now();
        Pace {
            dt,
            k: 0,
            speed: 1.0,
            paused: false,
            publish: publish.as_secs_f64(),
            t0: now,
            k0: 0,
            worst: 0.0,
            overruns: 0,
            mark: (now, 0),
            reached: 1.0,
        }
    }

    /// Seconds of the run so far.
    pub fn t(&self) -> f64 {
        self.k as f64 * self.dt
    }

    /// The steps done at time `t` of the run.
    pub fn steps(&self, t: f64) -> u64 {
        (t / self.dt).round() as u64
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn clock(&self) -> Clock {
        Clock {
            speed: self.speed,
            reached: self.reached,
            paused: self.paused,
            from: None,
            no_back: None,
            locked: None,
        }
    }

    /// Go on from step `k`, at this speed, or stand still there.
    pub fn go(&mut self, k: u64, speed: f64, paused: bool, now: Instant) {
        (self.k, self.speed, self.paused) = (k, speed, paused);
        (self.t0, self.k0) = (now, k);
        (self.mark, self.reached) = ((now, k), speed);
    }

    /// `go` from here, with what is not asked for as it is.
    pub fn set(&mut self, speed: Option<f64>, paused: Option<bool>) -> Result<(), String> {
        let speed = speed.unwrap_or(self.speed);
        if !(SLOWEST..=FASTEST).contains(&speed) {
            return Err(format!("the speed goes from {SLOWEST} to {FASTEST}"));
        }
        let paused = paused.unwrap_or(self.paused);
        self.go(self.k, speed, paused, Instant::now());
        Ok(())
    }

    fn due(&self, k: u64) -> Instant {
        let steps = (k - self.k0) as f64;
        self.t0 + Duration::from_secs_f64(steps * self.dt / self.speed)
    }

    /// How long until the next step; none when it is due.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        match self.paused {
            true => Some(ASLEEP),
            false => (self.due(self.k).checked_duration_since(now)).filter(|d| !d.is_zero()),
        }
    }

    /// A step is done. True when an event is due: about one per publish period, at any speed.
    pub fn stepped(&mut self, began: Instant, done: Instant) -> bool {
        self.k += 1;
        self.worst = self.worst.max((done - began).as_secs_f64() * 1e3);
        self.overruns += u64::from(done > self.due(self.k));
        let took = (done - self.mark.0).as_secs_f64();
        if took >= 1.0 {
            self.reached = (self.k - self.mark.1) as f64 * self.dt / took;
            self.mark = (done, self.k);
        }
        let every = (self.publish * self.speed / self.dt).round() as u64;
        self.k.is_multiple_of(every.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pace(dt: f64) -> Pace {
        Pace::new(dt, Duration::from_millis(100))
    }

    fn after(p: &Pace, s: f64) -> Instant {
        p.t0 + Duration::from_secs_f64(s)
    }

    /// Seconds from `t0` to the next step.
    fn next(p: &Pace) -> f64 {
        p.wait(p.t0).map_or(0.0, |d| d.as_secs_f64())
    }

    #[test]
    fn a_step_is_due_each_dt_over_the_speed() {
        let mut p = pace(0.1);
        assert_eq!(p.wait(p.t0), None, "the first step is due at once");
        let t0 = p.t0;
        p.stepped(t0, t0);
        assert!((next(&p) - 0.1).abs() < 1e-9);
        p.set(Some(10.0), None).unwrap();
        assert_eq!(p.wait(p.t0), None, "a new speed starts from here");
        let t0 = p.t0;
        p.stepped(t0, t0);
        assert!((next(&p) - 0.01).abs() < 1e-9);
        assert_eq!(p.wait(after(&p, 0.01)), None);
    }

    #[test]
    fn a_new_speed_does_not_make_up_for_the_steps_before_it() {
        let mut p = pace(0.1);
        // ten seconds late: at the same speed a hundred steps would be due at once
        p.go(5, 0.5, false, p.t0 + Duration::from_secs(10));
        let t0 = p.t0;
        assert!(!p.stepped(t0, t0) || p.k == 6);
        assert_eq!((p.k, p.overruns), (6, 0));
        assert!((next(&p) - 0.2).abs() < 1e-9);
    }

    #[test]
    fn a_step_that_ends_after_the_next_one_was_due_is_an_overrun() {
        let mut p = pace(0.1);
        let (t0, late) = (p.t0, after(&p, 0.15));
        p.stepped(t0, after(&p, 0.05));
        assert_eq!(p.overruns, 0);
        p.set(Some(2.0), None).unwrap();
        assert_eq!(p.t(), 0.1);
        let begin = p.t0;
        p.stepped(begin, after(&p, 0.06));
        assert_eq!(p.overruns, 1, "0.1 s of the run is 0.05 s at 2x");
        assert!((p.worst - 60.0).abs() < 1e-6 && late > t0);
    }

    #[test]
    fn what_the_computer_reaches_is_measured() {
        let mut p = pace(0.1);
        p.set(Some(10.0), None).unwrap();
        assert_eq!(p.clock().reached, 10.0, "as asked, until it is measured");
        // 40 ms a step where 10 ms are needed
        for k in 1..=30 {
            let end = after(&p, f64::from(k) * 0.04);
            p.stepped(end, end);
        }
        let c = p.clock();
        assert!((c.reached - 2.5).abs() < 1e-6, "{c:?}");
        assert_eq!(c.speed, 10.0);
        assert!(p.overruns > 25);
        p.set(Some(1.0), None).unwrap();
        assert_eq!(p.clock().reached, 1.0);
    }

    #[test]
    fn events_come_as_often_at_any_speed() {
        let events = |speed: f64| {
            let mut p = pace(0.05);
            p.set(Some(speed), None).unwrap();
            let t0 = p.t0;
            (0..200).filter(|_| p.stepped(t0, t0)).count()
        };
        assert_eq!(events(1.0), 100, "0.1 s is two steps");
        assert_eq!(events(10.0), 10);
        assert_eq!(events(0.1), 200, "each step, when they are further apart");
    }

    #[test]
    fn a_paused_run_waits_until_it_goes_on() {
        let mut p = pace(0.01);
        p.set(None, Some(true)).unwrap();
        assert!(p.paused() && p.wait(after(&p, 99.0)).is_some());
        p.set(None, Some(false)).unwrap();
        assert_eq!(p.wait(p.t0), None);
        assert_eq!(p.clock().speed, 1.0);
    }

    #[test]
    fn a_speed_out_of_range_changes_nothing() {
        let mut p = pace(0.1);
        for bad in [0.0, 0.09, 51.0, -1.0, f64::NAN, f64::INFINITY] {
            let e = p.set(Some(bad), Some(true)).unwrap_err();
            assert!(e.contains("0.1 to 50"), "{e}");
        }
        assert!(!p.paused() && p.clock().speed == 1.0);
        p.set(Some(SLOWEST), None).unwrap();
        p.set(Some(FASTEST), None).unwrap();
    }
}
