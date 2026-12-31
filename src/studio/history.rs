//! The recent values of a run, so a page that opens on a run in progress draws a plot that goes on, not one that starts
//! anew.

use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// Simulated seconds kept: as far back as a run can go (`model::BACK`).
const SECONDS: f64 = 600.0;
/// Most values kept. A run with many tags keeps fewer samples, further apart, over the same time.
const MAX_VALUES: usize = 500_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct History {
    pub tags: Vec<String>,
    pub t: VecDeque<f64>,
    /// One row per entry of `t`, one value per tag; null where the tag had none.
    pub rows: VecDeque<Vec<f32>>,
    /// One sample in `1 + thin` is kept, and `wait` more go by before the next one.
    #[serde(skip)]
    thin: usize,
    #[serde(skip)]
    wait: usize,
}

impl History {
    pub fn push(&mut self, t: f64, values: &BTreeMap<String, f64>) {
        if self.t.back() == Some(&t) {
            return; // an event between two samples (a disarm) repeats the last one
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        self.wait = self.thin;
        if !values.keys().eq(&self.tags) {
            self.retag(values);
        }
        self.t.push_back(t);
        self.rows
            .push_back(values.values().map(|v| *v as f32).collect());
        while self.t.front().is_some_and(|old| *old < t - SECONDS) {
            self.t.pop_front();
            self.rows.pop_front();
        }
        if self.rows.len() * self.tags.len() > MAX_VALUES {
            self.halve();
        }
    }

    /// The run went back to `t`: what came after it is no more.
    pub fn cut(&mut self, t: f64) {
        let n = self.t.partition_point(|x| *x <= t);
        self.t.truncate(n);
        self.rows.truncate(n);
        self.wait = 0;
    }

    /// Drop every second sample, the newest one stays, and take half as many from here on.
    fn halve(&mut self) {
        let odd = self.t.len() % 2;
        let mut k = 0..;
        self.t.retain(|_| k.next().is_some_and(|k| k % 2 != odd));
        let mut k = 0..;
        self.rows.retain(|_| k.next().is_some_and(|k| k % 2 != odd));
        self.thin = self.thin * 2 + 1;
        self.wait = self.thin;
    }

    /// The tags changed (a ladder program was applied): old samples keep the values of the tags that are still there.
    fn retag(&mut self, values: &BTreeMap<String, f64>) {
        let tags: Vec<String> = values.keys().cloned().collect();
        let old = |t: &String| self.tags.iter().position(|x| x == t);
        let from: Vec<Option<usize>> = tags.iter().map(old).collect();
        for row in &mut self.rows {
            *row = (from.iter())
                .map(|i| i.map_or(f32::NAN, |i| row[i]))
                .collect();
        }
        self.tags = tags;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: f64, n: usize) -> BTreeMap<String, f64> {
        (0..n).map(|i| (format!("x{i:06}"), t)).collect()
    }

    #[test]
    fn keeps_the_last_600_s() {
        let mut h = History::default();
        for k in 0..=7000 {
            h.push(k as f64 / 10.0, &at(k as f64, 1));
        }
        assert_eq!((h.t.front(), h.t.back()), (Some(&100.0), Some(&700.0)));
        assert_eq!(h.rows.len(), h.t.len());
        assert_eq!(h.rows.back(), Some(&vec![7000.0]));
        h.push(700.0, &at(9.0, 1));
        assert_eq!(h.t.len(), 6001, "the same time again is no new sample");
    }

    #[test]
    fn a_run_that_goes_back_loses_what_came_after() {
        let mut h = History::default();
        for k in 0..=50 {
            h.push(k as f64 / 10.0, &at(k as f64, 1));
        }
        h.cut(3.0);
        assert_eq!((h.t.back(), h.rows.back()), (Some(&3.0), Some(&vec![30.0])));
        h.push(3.1, &at(7.0, 1));
        assert_eq!((h.t.len(), h.rows.len()), (32, 32));
        assert_eq!(h.rows.back(), Some(&vec![7.0]));
    }

    #[test]
    fn many_tags_keep_the_whole_time_with_fewer_samples() {
        let mut h = History::default();
        let n = 2000;
        for k in 0..=1200 {
            h.push(k as f64 / 10.0, &at(k as f64, n));
        }
        assert!(h.rows.len() * n <= MAX_VALUES, "{} rows", h.rows.len());
        assert!(h.rows.len() * n > MAX_VALUES / 4, "{} rows", h.rows.len());
        assert!(*h.t.front().unwrap() < 1.0 && *h.t.back().unwrap() > 119.0);
        let gaps: Vec<f64> = (h.t.iter().zip(h.t.iter().skip(1)))
            .map(|(a, b)| ((b - a) * 10.0).round())
            .collect();
        assert!(gaps.iter().all(|g| *g == gaps[0]), "{gaps:?}");
        // each row still belongs to its time
        for (t, row) in h.t.iter().zip(&h.rows) {
            assert_eq!(f64::from(row[0]), (t * 10.0).round());
        }
    }

    #[test]
    fn a_changed_tag_list_keeps_the_values_of_the_old_tags() {
        let mut h = History::default();
        let v = |xs: &[(&str, f64)]| xs.iter().map(|(k, x)| (k.to_string(), *x)).collect();
        h.push(0.0, &v(&[("a", 1.0), ("c", 3.0)]));
        h.push(1.0, &v(&[("b", 2.0), ("c", 4.0)]));
        assert_eq!(h.tags, ["b", "c"]);
        assert!(h.rows[0][0].is_nan());
        assert_eq!((h.rows[0][1], h.rows[1].clone()), (3.0, vec![2.0, 4.0]));
        let j = serde_json::to_value(&h).unwrap();
        assert_eq!(j["rows"][0], serde_json::json!([null, 3.0]));
    }
}
