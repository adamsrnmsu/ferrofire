//! Transport line: a first-in first-out ring of discrete items, each stored as the coordinate (distance moved by a
//! state that never decreases) at which it was put on. It leaves when the coordinate has moved `length` since then, so a
//! stop keeps every item in place and a ramp moves them by the integral of speed; nothing is resampled. An item leaves
//! on the first step end at which that holds, so it is late by less than one step (`speed * dt` of distance).

/// Slot count of a line: `in out on eye exit blocked rejected`.
pub const FIELDS: [&str; 7] = ["in", "out", "on", "eye", "exit", "blocked", "rejected"];

#[derive(Clone)]
pub struct Line {
    ring: Vec<f64>,
    head: usize,
    len: usize,
    length: f64,
    pitch: f64,
    window: f64,
    /// Running maximum of the coordinate: a falling or NaN coordinate is held here.
    seen: f64,
    prev: bool,
    rise: bool,
    start: f64,
    n_in: f64,
    n_out: f64,
    rejected: f64,
    exit: bool,
    blocked: bool,
    eye: bool,
}

impl Line {
    /// The ring is allocated here and never again. `coord` is the coordinate's value at t = 0.
    pub fn new(capacity: usize, length: f64, pitch: f64, window: f64, coord: f64) -> Line {
        Line {
            ring: vec![0.0; capacity],
            head: 0,
            len: 0,
            length,
            pitch,
            window,
            seen: coord,
            prev: false,
            rise: false,
            start: coord,
            n_in: 0.0,
            n_out: 0.0,
            rejected: 0.0,
            exit: false,
            blocked: false,
            eye: false,
        }
    }

    /// What a copy takes.
    pub fn bytes(&self) -> usize {
        size_of::<Line>() + size_of_val(&self.ring[..])
    }

    /// Instant-t reads, before the state advance: the put level and the coordinate.
    pub fn step_entry(&mut self, put: f64, coord: f64) {
        let p = put > 0.5;
        self.rise = p && !self.prev;
        self.prev = p;
        self.start = self.seen.max(coord);
    }

    /// After the advance and commits: take the item put on at the entry, then let items leave and look at the exit end.
    pub fn step_exit(&mut self, coord: f64) {
        let d1 = self.start.max(coord);
        self.seen = d1;
        self.exit = false;
        self.blocked = false;
        if self.rise {
            let cap = self.ring.len();
            let newest = self.ring[(self.head + self.len + cap - 1) % cap];
            if self.len < cap && (self.len == 0 || self.start - newest >= self.pitch) {
                self.ring[(self.head + self.len) % cap] = self.start;
                self.len += 1;
                self.n_in += 1.0;
            } else {
                self.rejected += 1.0;
                self.blocked = true;
            }
        }
        while self.len > 0 && d1 - self.ring[self.head] >= self.length {
            self.head = (self.head + 1) % self.ring.len();
            self.len -= 1;
            self.n_out += 1.0;
            self.exit = true;
        }
        // the head is the oldest item, so it is the first to reach the eye window
        self.eye = self.len > 0 && d1 - self.ring[self.head] >= self.length - self.window;
    }

    /// The slot values, in the order of `FIELDS`.
    pub fn values(&self) -> [f64; 7] {
        let b = |x: bool| x as u8 as f64;
        [
            self.n_in,
            self.n_out,
            self.len as f64,
            b(self.eye),
            b(self.exit),
            b(self.blocked),
            self.rejected,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(l: &mut Line, put: f64, coord: f64) -> [f64; 7] {
        l.step_entry(put, coord);
        l.step_exit(coord);
        l.values()
    }

    #[test]
    fn item_leaves_when_moved_length() {
        let mut l = Line::new(4, 1.0, 0.25, 0.25, 0.0);
        assert_eq!(run(&mut l, 1.0, 0.0)[2], 1.0);
        assert_eq!(run(&mut l, 0.0, 0.5)[3], 0.0);
        assert_eq!(run(&mut l, 0.0, 0.75)[3], 1.0); // eye: within window of the exit
        let v = run(&mut l, 0.0, 1.0);
        assert_eq!((v[1], v[2], v[3], v[4]), (1.0, 0.0, 0.0, 1.0));
        assert_eq!(run(&mut l, 0.0, 1.0)[4], 0.0); // exit lasts one step
    }

    #[test]
    fn no_alloc_after_load() {
        let mut l = Line::new(4096, 1.0, 1e-9, 0.1, 0.0);
        let cap = l.ring.capacity();
        for i in 0..100_000 {
            run(&mut l, (i % 2) as f64, i as f64 * 0.01);
        }
        assert_eq!(l.ring.capacity(), cap);
    }
}
