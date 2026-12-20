//! Provider health tags: the counters, the 10 s log limit and the tag types.
use ferrofire::health::{Health, TAGS};
use ferrofire::model::Value;
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;

#[test]
fn health_counts_late_ticks() {
    let mut h = Health::default();
    let now = Instant::now();
    assert!(h.converged, "a fresh provider has not failed to converge");
    for ms in [50, 150, 90] {
        h.record(MS(ms), MS(ms / 10), 0.1, true, now);
    }
    assert_eq!(h.overruns, 1);
    assert_eq!(h.worst_tick_ms, 150.0);
    assert_eq!(h.lag_ms, 9.0, "the last tick's lag");
    h.record(MS(100), MS(0), 0.1, false, now);
    assert_eq!(h.overruns, 1, "a tick of exactly dt is on time");
    assert!(!h.converged);
    h.record(MS(20), MS(0), 0.1, true, now);
    assert!(h.converged);
    assert_eq!(h.worst_tick_ms, 150.0, "the worst never falls");
}

#[test]
fn health_rate_limits_the_log_line() {
    let mut h = Health::default();
    let t0 = Instant::now();
    let mut lines = vec![];
    // 200 late ticks 10 ms apart (2 s), then one at 9.9 s, one at exactly 10 s, one at 10.5 s
    for i in 0..200u32 {
        lines.extend(h.record(MS(150), MS(50), 0.1, true, t0 + MS(10) * i));
    }
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0],
        "Warn: tick took 150.0 ms (dt 100 ms); 1 late ticks, lag 50.0 ms"
    );
    assert!(h
        .record(MS(150), MS(50), 0.1, true, t0 + MS(9_999))
        .is_none());
    let l = h
        .record(MS(150), MS(50), 0.1, true, t0 + MS(10_000))
        .unwrap();
    assert!(l.contains("202 late ticks"), "{l}");
    assert!(h
        .record(MS(150), MS(50), 0.1, true, t0 + MS(10_500))
        .is_none());
    // on-time ticks never log, however long since the last line
    assert!(h
        .record(MS(50), MS(0), 0.1, true, t0 + MS(60_000))
        .is_none());
    assert_eq!(h.overruns, 203);
}

#[test]
fn health_values_are_typed() {
    let mut h = Health::default();
    h.record(MS(150), MS(25), 0.1, false, Instant::now());
    let v = h.values();
    assert_eq!(v.map(|(n, _)| n), TAGS);
    assert_eq!(v[0].1, Value::Analog(1.0));
    assert_eq!(v[1].1, Value::Analog(25.0));
    assert_eq!(v[2].1, Value::Analog(150.0));
    assert_eq!(v[3].1, Value::Binary(false));
}
