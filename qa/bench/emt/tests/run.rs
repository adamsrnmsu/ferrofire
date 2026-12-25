//! Threaded run, statistics and size search. Nothing here depends on timing or on free cores.

use emt::run::{largest, run, summary, Summary, MAX_NODES};
use emt::{feeder_ring, step_all, Subsystem};
use std::sync::Mutex;
use std::time::Duration;

const DT: f64 = 5e-5;

fn bits(s: &Subsystem) -> impl Iterator<Item = u64> + '_ {
    s.voltages().iter().map(|v| v.to_bits())
}

#[test]
fn threads_are_bit_identical_to_serial() {
    let (subsystems, steps) = (4, 1000);
    let mut serial = feeder_ring(subsystems, 5, DT).unwrap();
    let mut want = vec![vec![]; subsystems];
    for _ in 0..steps {
        step_all(&mut serial);
        for (w, s) in want.iter_mut().zip(&serial) {
            w.extend(bits(s));
        }
    }
    let got: Vec<Mutex<Vec<u64>>> = (0..subsystems).map(|_| Mutex::default()).collect();
    let subs = feeder_ring(subsystems, 5, DT).unwrap();
    let times = run(subs, None, steps, Duration::ZERO, |k, s| {
        got[k].lock().unwrap().extend(bits(s));
    });
    assert_eq!(times.len(), steps);
    for (k, (got, want)) in got.into_iter().zip(want).enumerate() {
        assert!(got.into_inner().unwrap() == want, "subsystem {k}");
    }
}

#[test]
fn percentiles_and_overruns() {
    // 1 to 2000 in a scrambled order.
    let times = (0..2000).map(|k| (k * 7) % 2000 + 1).collect();
    let want = Summary {
        p50: 1000,
        p99: 1980,
        p999: 1998,
        max: 2000,
        overruns: 5, // 1996 to 2000: a time equal to dt is not one
        steps: 2000,
    };
    assert_eq!(summary(times, Duration::from_nanos(1995)), want);
}

#[test]
fn size_search() {
    for limit in [0, 1, 2, 3, 7, 8, 100, 1025, MAX_NODES, usize::MAX] {
        let mut fitted = 0;
        let got = largest(|n| {
            assert!((1..=MAX_NODES).contains(&n));
            let fits = n <= limit;
            if fits {
                assert!(n > fitted, "fits went down: {fitted} then {n}");
                fitted = n;
            }
            Ok(fits)
        });
        assert_eq!(got, Ok(limit.min(MAX_NODES)));
    }
    assert_eq!(largest(|_| Err("no".into())), Err("no".into()));
}
