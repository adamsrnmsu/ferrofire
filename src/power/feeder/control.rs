//! Regulator and capacitor controls in time mode, after OpenDSS's RegControl and CapControl: each sees the voltage (and
//! the kvar) of a solved step, arms a timer when it wants to act, drops it when the reason goes away, and acts on the
//! first step at or after the timer. The clock is the sum of the steps and is compared as it is, as OpenDSS does it: a
//! delay that is a whole number of steps can act one step later than it. `tags` reads the values and applies the actions.

use super::file::{CapControl, RegControl};

/// Slack on a tap's limit.
const EPS: f64 = 1e-6;

/// What a regulator is doing. `due` is the first step's timer, which a voltage back in band drops. `follow` holds the
/// `tapdelay` timers of the steps after it: OpenDSS cannot drop those (it keeps no handle to them), so one still fires,
/// and moves the tap if it wants to move at that time. `pending` is the steps wanted (the sign raises or lowers the tap).
pub struct Reg {
    pub cfg: RegControl,
    armed: bool,
    due: Option<f64>,
    follow: Vec<f64>,
    pending: f64,
}

/// A regulator's tap now, and its range.
#[derive(Clone, Copy)]
pub struct TapAt {
    pub tap: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl Reg {
    pub fn new(cfg: RegControl) -> Reg {
        Reg {
            cfg,
            armed: false,
            due: None,
            follow: vec![],
            pending: 0.0,
        }
    }

    /// Forget every timer: dead section, manual, or auto again.
    pub fn reset(&mut self) {
        self.follow.clear();
        self.settle();
    }

    /// The voltage is back: drop what can be dropped.
    fn settle(&mut self) {
        if self.armed {
            self.due = None;
            self.armed = false;
        }
        self.pending = 0.0;
    }

    /// The winding reads `volts` (on the `ptratio` base) at time `now`.
    pub fn sample(&mut self, volts: f64, at: TapAt, now: f64) {
        let c = &self.cfg;
        if (c.vreg - volts).abs() <= c.band / 2.0 {
            return self.settle();
        }
        let boost = (c.vreg - volts) * c.ptratio / c.base_volts;
        let mut steps = (boost / at.step).round_ties_even();
        if steps == 0.0 {
            steps = boost.signum();
        }
        let stuck =
            (steps > 0.0 && at.tap >= at.max - EPS) || (steps < 0.0 && at.tap <= at.min + EPS);
        // as OpenDSS: a tap at its limit starts no timer, but one that runs keeps running, so a reversal acts on it
        self.pending = steps;
        if !stuck && !self.armed {
            self.armed = true;
            // a first timer still waiting after a follow-up disarmed it: OpenDSS keeps both queued
            self.follow.extend(self.due.replace(now + c.delay));
        }
    }

    /// Whether a timer is due at `now`.
    pub fn due(&self, now: f64) -> bool {
        self.due.iter().chain(&self.follow).any(|t| *t <= now)
    }

    /// The new tap when a timer is due at `now`: one step, and another after `tapdelay` while it wants more.
    pub fn act(&mut self, mut at: TapAt, now: f64) -> Option<f64> {
        let mut fired = usize::from(self.due.take_if(|t| *t <= now).is_some());
        let waiting = self.follow.len();
        self.follow.retain(|t| *t > now);
        fired += waiting - self.follow.len();
        let was = at.tap;
        for _ in 0..fired {
            at.tap = self.fire(at, now);
        }
        (at.tap != was).then_some(at.tap)
    }

    fn fire(&mut self, at: TapAt, now: f64) -> f64 {
        if self.pending == 0.0 || self.cfg.maxtapchange == 0 {
            self.armed = false;
            return at.tap;
        }
        let dir = self.pending.signum();
        self.pending -= dir;
        if self.pending != 0.0 {
            self.follow.push(now + self.cfg.tapdelay);
        } else {
            self.armed = false;
        }
        (at.tap + dir * at.step).clamp(at.min, at.max)
    }
}

/// What a capacitor's control is doing: the state it will switch to, when, and when it last opened.
pub struct Cap {
    pub cfg: CapControl,
    due: Option<(f64, bool)>,
    opened: f64,
}

impl Cap {
    pub fn new(cfg: CapControl) -> Cap {
        Cap {
            cfg,
            due: None,
            opened: f64::NEG_INFINITY,
        }
    }

    pub fn reset(&mut self) {
        self.due = None;
    }

    /// The capacitor was opened at `now`: a close armed within `deadtime` of this waits longer.
    pub fn opened(&mut self, now: f64) {
        self.opened = now;
    }

    /// Whether the capacitor should be closed or open for `volts` and `kvar`; `None` leaves it as it is.
    fn wants(&self, volts: f64, kvar: f64, closed: bool) -> Option<bool> {
        let c = &self.cfg;
        let over = c.volt_override
            && if closed {
                volts > c.vmax
            } else {
                volts < c.vmin
            };
        let by_kvar = if closed {
            kvar < c.off_kvar
        } else {
            kvar > c.on_kvar
        };
        (over || by_kvar).then_some(!closed)
    }

    pub fn sample(&mut self, volts: f64, kvar: f64, closed: bool, now: f64) {
        let Some(close) = self.wants(volts, kvar, closed) else {
            return self.reset();
        };
        if self.due.is_none() {
            let c = &self.cfg;
            // as OpenDSS: a close armed inside the dead time waits out the rest of it, then the delay
            let wait = if close {
                c.delay + (c.deadtime - (now - self.opened)).max(0.0)
            } else {
                c.delayoff
            };
            self.due = Some((now + wait, close));
        }
    }

    /// Whether the timer is due at `now`.
    pub fn due(&self, now: f64) -> bool {
        self.due.is_some_and(|(t, _)| t <= now)
    }

    /// The state to switch to when the timer is due at `now`.
    pub fn act(&mut self, now: f64) -> Option<bool> {
        let (due, close) = self.due?;
        if due > now {
            return None;
        }
        self.due = None;
        if !close {
            self.opened(now);
        }
        Some(close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(tapdelay: f64) -> Reg {
        Reg::new(RegControl {
            transformer: "r".into(),
            winding: 2,
            vreg: 120.0,
            band: 2.0,
            ptratio: 20.0,
            ptphase: 1,
            base_volts: 2400.0,
            delay: 15.0,
            tapdelay,
            maxtapchange: 16,
        })
    }

    const AT: TapAt = TapAt {
        tap: 1.0,
        min: 0.9,
        max: 1.1,
        step: 0.00625,
    };

    #[test]
    fn a_tap_waits_the_delay_then_steps_every_tapdelay() {
        let mut r = reg(2.0);
        r.sample(117.0, AT, 10.0); // 3 V under is 2.5 % boost, 4 steps
        assert_eq!(r.act(AT, 24.9), None);
        assert_eq!(r.act(AT, 25.0), Some(1.00625));
        assert_eq!(r.act(AT, 26.9), None);
        assert_eq!(r.act(AT, 27.0), Some(1.00625));
        r.sample(119.5, AT, 27.0);
        assert_eq!(r.act(AT, 100.0), None, "back in band drops the timer");
    }

    #[test]
    fn the_band_edge_is_in_band_and_a_high_voltage_steps_down() {
        let mut r = reg(2.0);
        r.sample(119.0, AT, 0.0);
        r.sample(121.0, AT, 0.0);
        assert_eq!(r.act(AT, 100.0), None);
        r.sample(121.1, AT, 0.0); // under half a step of boost still moves one
        assert_eq!(r.act(AT, 15.0), Some(0.99375));
        assert_eq!(r.act(AT, 100.0), None, "one step was all it wanted");
        r.sample(121.1, AT, 100.0);
        assert!(r.act(AT, 115.0).is_some(), "still out: it arms again");
    }

    #[test]
    fn a_follow_up_step_outlives_a_voltage_back_in_band() {
        let mut r = reg(2.0);
        r.sample(117.0, AT, 0.0);
        assert!(r.act(AT, 15.0).is_some());
        r.sample(120.0, AT, 15.0); // in band: the follow-up at 17 s stays
        r.sample(123.0, AT, 16.0); // out again, high: the timer at 31 s is new, the one at 17 s now steps down
        assert_eq!(r.act(AT, 17.0), Some(0.99375));
        r.sample(120.0, AT, 17.0);
        assert_eq!(r.act(AT, 100.0), None);
        r.sample(117.0, AT, 100.0);
        r.reset();
        assert_eq!(r.act(AT, 200.0), None, "reset forgets every timer");
    }

    #[test]
    fn a_new_timer_keeps_the_one_a_follow_up_left_waiting() {
        let mut r = reg(2.0);
        r.sample(117.0, AT, 0.0);
        assert!(r.act(AT, 15.0).is_some()); // the follow-up is at 17 s
        r.sample(120.0, AT, 15.0);
        r.sample(123.0, AT, 16.0); // the timer at 31 s
        r.sample(121.1, AT, 16.0);
        assert!(r.act(AT, 17.0).is_some()); // one step wanted: the follow-up takes it and disarms
        r.sample(121.1, AT, 18.0); // a new timer, at 33 s
        assert!(!r.due(30.9));
        assert!(r.due(31.0));
        assert!(r.act(AT, 31.0).is_some(), "the timer at 31 s still fires");
    }

    #[test]
    fn a_limit_starts_no_timer() {
        for (tap, stuck, free, next) in [
            (AT.max - EPS, 110.0, 130.0, AT.max - EPS - AT.step),
            (AT.min + EPS, 130.0, 110.0, AT.min + EPS + AT.step),
        ] {
            let at = TapAt { tap, ..AT };
            let mut r = reg(2.0);
            r.sample(stuck, at, 0.0);
            r.sample(free, at, 10.0);
            assert_eq!(r.act(at, 15.0), None, "the stuck side starts no timer");
            assert_eq!(r.act(at, 25.0), Some(next));
        }
    }

    #[test]
    fn a_regulator_that_reaches_its_limit_stays_armed_and_reverses_on_the_pending_timer() {
        let top = TapAt { tap: AT.max, ..AT };
        let mut r = reg(2.0);
        r.sample(117.0, AT, 0.0);
        r.sample(110.0, top, 1.0);
        assert_eq!(r.act(top, 15.0), None);
        assert_eq!(r.act(top, 17.0), None, "it queues again every tapdelay");
        r.sample(130.0, top, 18.0);
        assert_eq!(r.act(top, 19.0), Some(AT.max - AT.step));
    }

    #[test]
    fn a_tap_at_its_limit_or_with_no_tap_changes_holds() {
        let top = TapAt { tap: 1.1, ..AT };
        let bottom = TapAt { tap: 0.9, ..AT };
        let mut r = reg(2.0);
        r.sample(110.0, top, 0.0);
        assert_eq!(r.act(top, 100.0), None);
        r.sample(130.0, bottom, 0.0);
        assert_eq!(r.act(bottom, 100.0), None);
        r.cfg.maxtapchange = 0;
        r.sample(110.0, AT, 0.0);
        assert_eq!(r.act(AT, 100.0), None);
    }

    fn cap(volt_override: bool) -> Cap {
        Cap::new(CapControl {
            capacitor: "c".into(),
            element: "line.l".into(),
            terminal: 1,
            on_kvar: 150.0,
            off_kvar: -225.0,
            volt_override,
            vmin: 7110.0,
            vmax: 7740.0,
            ptratio: 1.0,
            ptphase: 1,
            delay: 100.0,
            delayoff: 90.0,
            deadtime: 300.0,
        })
    }

    #[test]
    fn a_capacitor_switches_on_kvar_after_its_delay_and_respects_dead_time() {
        let mut c = cap(false);
        c.sample(7000.0, -225.0, true, 0.0); // at the setting: stays
        assert_eq!(c.act(1000.0), None);
        c.sample(7000.0, -226.0, true, 10.0);
        assert_eq!(c.act(99.0), None);
        assert!(!c.due(99.0));
        assert!(c.due(100.0));
        assert_eq!(c.act(100.0), Some(false));
        c.sample(7000.0, 150.0, false, 100.0);
        assert_eq!(c.act(1000.0), None);
        c.sample(7000.0, 151.0, false, 150.0);
        assert_eq!(
            c.act(499.0),
            None,
            "the 250 s left of the dead time, then the delay"
        );
        assert_eq!(c.act(500.0), Some(true));
        c.sample(7000.0, 151.0, false, 900.0);
        assert_eq!(
            c.act(1000.0),
            Some(true),
            "after the dead time the delay alone"
        );
    }

    #[test]
    fn a_voltage_override_beats_the_kvar_settings() {
        let mut c = cap(true);
        c.sample(7741.0, 0.0, true, 0.0);
        assert_eq!(c.act(90.0), Some(false));
        c.sample(7109.0, 0.0, false, 500.0);
        assert_eq!(c.act(600.0), Some(true));
        c.sample(7110.0, 0.0, false, 600.0);
        assert_eq!(c.act(2000.0), None, "vmin itself is not under it");
        c.sample(7740.0, 0.0, true, 2000.0);
        assert_eq!(c.act(3000.0), None, "vmax itself is not over it");
    }
}
