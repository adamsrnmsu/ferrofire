//! Threads, the step barrier, pinning, pacing and the statistics (spec decisions 6 to 9). Linux only.

use crate::Subsystem;
use std::hint::spin_loop;
use std::io::Write;
use std::sync::atomic::{
    AtomicUsize,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::time::{Duration, Instant};

/// CPU numbers are below this: the size of glibc's `cpu_set_t`.
pub const MAX_CPU: usize = 1024;
type CpuSet = [u64; MAX_CPU / 64];

/// The size search stops here.
// ponytail: fixed cap so that a huge --dt-us cannot double until memory runs out; raise it if a machine gets there.
pub const MAX_NODES: usize = 1 << 20;

extern "C" {
    fn sched_setaffinity(pid: i32, size: usize, mask: *const CpuSet) -> i32;
    fn sched_getaffinity(pid: i32, size: usize, mask: *mut CpuSet) -> i32;
    fn mlockall(flags: i32) -> i32;
}

fn os_error(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

/// Every CPU this process may use.
pub fn allowed_cpus() -> Result<Vec<usize>, String> {
    let mut set: CpuSet = [0; MAX_CPU / 64];
    // SAFETY: `set` is writable and its size is passed; pid 0 is the caller.
    if unsafe { sched_getaffinity(0, size_of::<CpuSet>(), &mut set) } != 0 {
        return Err(os_error("sched_getaffinity"));
    }
    Ok((0..MAX_CPU)
        .filter(|c| set[c / 64] >> (c % 64) & 1 == 1)
        .collect())
}

/// Lock all present and future memory of the process.
pub fn lock_memory() -> Result<(), String> {
    const MCL_CURRENT_AND_FUTURE: i32 = 3;
    // SAFETY: takes a flag word only.
    if unsafe { mlockall(MCL_CURRENT_AND_FUTURE) } != 0 {
        return Err(os_error("mlockall"));
    }
    Ok(())
}

/// Pin the calling thread. A refusal ends the process: a plain return would leave the other threads spinning at the
/// barrier for ever. `cpu` is below `MAX_CPU`.
fn pin_or_exit(cpu: usize) {
    let mut set: CpuSet = [0; MAX_CPU / 64];
    set[cpu / 64] = 1 << (cpu % 64);
    // SAFETY: `set` is readable and its size is passed; pid 0 is the calling thread.
    if unsafe { sched_setaffinity(0, size_of::<CpuSet>(), &set) } != 0 {
        let why = os_error("sched_setaffinity");
        exit_line(&format!("CPU {cpu}: {why}"));
    }
}

/// One line, exit 2. For failures once threads may be running: they would spin at the barrier for ever.
fn exit_line(why: &str) -> ! {
    // The lock is held to the exit, so a second refused thread cannot print a second line.
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "emt: {why}");
    std::process::exit(2);
}

/// All `n` threads spin until the last one arrives.
struct Barrier {
    n: usize,
    count: AtomicUsize,
    generation: AtomicUsize,
}

impl Barrier {
    fn wait(&self) {
        let generation = self.generation.load(Acquire);
        if self.count.fetch_add(1, AcqRel) + 1 == self.n {
            self.count.store(0, Relaxed);
            self.generation.store(generation.wrapping_add(1), Release);
        } else {
            while self.generation.load(Acquire) == generation {
                spin_loop();
            }
        }
    }
}

/// Run `steps` steps, one thread per subsystem, thread `k` pinned to `cpus[k]` if given (as many as subsystems).
/// Step starts are `dt` apart (zero: as fast as possible). `observe(k, subsystem)` runs on thread `k` after each of
/// its steps. Returns for each step the nanoseconds from its tick to all threads done.
pub fn run(
    subs: Vec<Subsystem>,
    cpus: Option<&[usize]>,
    steps: usize,
    dt: Duration,
    observe: impl Fn(usize, &Subsystem) + Sync,
) -> Vec<u64> {
    let barrier = Barrier {
        n: subs.len(),
        count: AtomicUsize::new(0),
        generation: AtomicUsize::new(0),
    };
    let (barrier, observe) = (&barrier, &observe);
    let worker = move |k: usize, mut sub: Subsystem| {
        if let Some(cpus) = cpus {
            pin_or_exit(cpus[k]); // before the first wait
        }
        // Thread 0 keeps the time. The fill is not zero, so the pages are touched before the run.
        let mut times = vec![u64::MAX; if k == 0 { steps } else { 0 }];
        times.clear();
        barrier.wait();
        let mut tick = Instant::now();
        for _ in 0..steps {
            if k == 0 {
                while Instant::now() < tick {
                    spin_loop();
                }
            }
            barrier.wait();
            sub.step();
            observe(k, &sub);
            barrier.wait();
            if k == 0 {
                let now = Instant::now();
                times.push((now - tick).as_nanos() as u64);
                tick = (tick + dt).max(now); // one long stall counts once
            }
        }
        times
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = subs
            .into_iter()
            .enumerate()
            .map(|(k, sub)| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || worker(k, sub))
                    .unwrap_or_else(|e| exit_line(&format!("thread spawn: {e}")))
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().expect("a step thread panicked"))
            .collect()
    })
}

/// Step times of one run, in nanoseconds.
#[derive(Debug, PartialEq)]
pub struct Summary {
    pub p50: u64,
    pub p99: u64,
    pub p999: u64,
    pub max: u64,
    pub overruns: usize,
    pub steps: usize,
}

/// Nearest-rank percentiles; a time above `dt` is an overrun. `times` must not be empty.
pub fn summary(mut times: Vec<u64>, dt: Duration) -> Summary {
    times.sort_unstable();
    let steps = times.len();
    let rank = |per_mille: usize| times[(steps * per_mille).div_ceil(1000) - 1];
    Summary {
        p50: rank(500),
        p99: rank(990),
        p999: rank(999),
        max: rank(1000),
        overruns: times
            .iter()
            .filter(|&&t| u128::from(t) > dt.as_nanos())
            .count(),
        steps,
    }
}

/// The largest size from 1 to `MAX_NODES` that fits, by doubling and then bisecting; 0 when 1 does not fit. Every
/// size that fits is larger than the ones that fitted before it.
pub fn largest(mut fits: impl FnMut(usize) -> Result<bool, String>) -> Result<usize, String> {
    let (mut good, mut bad) = (0, MAX_NODES + 1);
    while bad - good > 1 {
        let doubling = bad > MAX_NODES;
        let n = if doubling {
            (2 * good).clamp(1, MAX_NODES)
        } else {
            good + (bad - good) / 2
        };
        if fits(n)? {
            good = n;
        } else {
            bad = n;
        }
    }
    Ok(good)
}
