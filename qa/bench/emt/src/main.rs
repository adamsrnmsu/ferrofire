//! `emt`: how many EMT nodes fit a time step. See "Command" and "Errors" in
//! `docs/superpowers/specs/2026-12-24-emt-spike-design.md`.

use emt::feeder_ring;
use emt::run::{allowed_cpus, largest, lock_memory, run, summary, Summary, MAX_CPU, MAX_NODES};
use std::ffi::OsString;
use std::str::FromStr;
use std::time::Duration;

const MAX_STEPS: usize = 100_000_000;

#[derive(Debug)]
struct Args {
    threads: Vec<usize>,
    /// Empty until `--cpus` or the default fills it.
    cpus: Vec<usize>,
    dt_us: f64,
    steps: usize,
    allow: f64,
    nodes: Option<usize>,
    mlock: bool,
}

/// A number in `lo..=hi` (a NaN is in no range).
fn number<T: FromStr + PartialOrd + Copy>(flag: &str, s: &str, lo: T, hi: T) -> Result<T, String> {
    s.parse()
        .ok()
        .filter(|x| (lo..=hi).contains(x))
        .ok_or_else(|| format!("bad value for {flag}: {s:?}"))
}

fn list(flag: &str, s: &str, lo: usize, hi: usize) -> Result<Vec<usize>, String> {
    s.split(',').map(|x| number(flag, x, lo, hi)).collect()
}

fn cpu_list(s: &str) -> Result<Vec<usize>, String> {
    let cpus = list("--cpus", s, 0, MAX_CPU - 1)?;
    match (1..cpus.len()).find(|&k| cpus[..k].contains(&cpus[k])) {
        Some(k) => Err(format!("CPU {} is listed twice", cpus[k])),
        None => Ok(cpus),
    }
}

fn set(a: &mut Args, flag: &str, value: &str) -> Result<(), String> {
    match flag {
        "--threads" => list(flag, value, 1, MAX_CPU).map(|x| a.threads = x),
        "--cpus" => cpu_list(value).map(|x| a.cpus = x),
        "--dt-us" => number(flag, value, 1e-3, 1e6).map(|x| a.dt_us = x),
        "--steps" => number(flag, value, 1, MAX_STEPS).map(|x| a.steps = x),
        "--allow" => number(flag, value, 0.0, 1.0).map(|x| a.allow = x),
        "--nodes" => number(flag, value, 1, MAX_NODES).map(|x| a.nodes = Some(x)),
        _ => Err(format!("unknown argument {flag:?}")),
    }
}

fn text(x: OsString) -> Result<String, String> {
    x.into_string()
        .map_err(|x| format!("unreadable argument {x:?}"))
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut a = Args {
        threads: vec![1, 2, 4, 8],
        cpus: vec![],
        dt_us: 50.0,
        steps: 40_000,
        allow: 0.001,
        nodes: None,
        mlock: false,
    };
    while let Some(flag) = args.next() {
        let flag = text(flag)?;
        if flag == "--mlock" {
            a.mlock = true;
            continue;
        }
        let value = args.next().ok_or(format!("no value for {flag:?}"))?;
        set(&mut a, &flag, &text(value)?)?;
    }
    Ok(a)
}

/// More spinning threads than CPUs would share a core.
fn check_cpus(a: &Args) -> Result<(), String> {
    match a.threads.iter().find(|&&t| t > a.cpus.len()) {
        Some(t) => Err(format!("{t} threads but only {} CPUs", a.cpus.len())),
        None => Ok(()),
    }
}

fn measure(a: &Args, threads: usize, nodes: usize) -> Result<Summary, String> {
    let subs = feeder_ring(threads, nodes, a.dt_us * 1e-6)?;
    let dt = Duration::from_secs_f64(a.dt_us * 1e-6);
    let times = run(subs, Some(&a.cpus[..threads]), a.steps, dt, |_, _| {});
    Ok(summary(times, dt))
}

/// Spec decision 9: overruns are at most `allow` of the steps.
fn fits(s: &Summary, allow: f64) -> bool {
    s.overruns as f64 <= allow * s.steps as f64
}

/// The size and its times: `--nodes`, or the largest that fits. No times when nothing fits.
fn size(a: &Args, threads: usize) -> Result<(usize, Option<Summary>), String> {
    if let Some(n) = a.nodes {
        return Ok((n, Some(measure(a, threads, n)?)));
    }
    let mut best = None;
    let n = largest(|n| {
        let s = measure(a, threads, n)?;
        let fits = fits(&s, a.allow);
        if fits {
            best = Some(s);
        }
        Ok(fits)
    })?;
    Ok((n, best))
}

fn row(threads: usize, nodes: usize, times: Option<Summary>, steps: usize) -> String {
    let us = |ns: u64| format!("{:.1}", ns as f64 / 1000.0);
    let times = times.map_or("- | - | - | - | -".into(), |s| {
        let (p50, p99, p999, max) = (us(s.p50), us(s.p99), us(s.p999), us(s.max));
        format!("{p50} | {p99} | {p999} | {max} | {}", s.overruns)
    });
    let total = threads * nodes;
    format!("| {threads} | {nodes} | {total} | {times} | {steps} |")
}

const HEADER: &str = "\
| threads | nodes per thread | total nodes | p50 us | p99 us | p99.9 us | max us | overruns | steps |
|---|---|---|---|---|---|---|---|---|";

fn emt() -> Result<(), String> {
    let mut a = parse(std::env::args_os().skip(1))?;
    if a.cpus.is_empty() {
        a.cpus = allowed_cpus()?;
    }
    check_cpus(&a)?;
    if a.mlock {
        lock_memory()?;
    }
    report(&a)
}

/// One table row per thread count.
fn report(a: &Args) -> Result<(), String> {
    for (k, &threads) in a.threads.iter().enumerate() {
        let (nodes, times) = size(a, threads)?;
        if k == 0 {
            // After the first run, so a refused pin prints its one line only.
            println!("{HEADER}");
        }
        println!("{}", row(threads, nodes, times, a.steps));
    }
    Ok(())
}

fn main() {
    if let Err(e) = emt() {
        eprintln!("emt: {e}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Result<Args, String> {
        let a = parse(s.split_whitespace().map(OsString::from))?;
        check_cpus(&a).map(|()| a)
    }

    #[test]
    fn good_arguments() {
        let a =
            args("--threads 1,2 --cpus 5,1023 --dt-us 100 --steps 7 --allow 0 --nodes 3 --mlock")
                .unwrap();
        assert_eq!((a.threads, a.cpus), (vec![1, 2], vec![5, 1023]));
        assert_eq!((a.dt_us, a.steps, a.allow), (100.0, 7, 0.0));
        assert_eq!((a.nodes, a.mlock), (Some(3), true));
    }

    #[test]
    fn bad_arguments() {
        for (line, want) in [
            ("--cpus 2,3,2", "CPU 2 is listed twice"),
            ("--cpus 0,1024", "bad value for --cpus"),
            ("--cpus 0,", "bad value for --cpus"),
            ("--threads 2 --cpus 0", "2 threads but only 1 CPUs"),
            ("--threads 0 --cpus 0", "bad value for --threads"),
            ("--dt-us 0", "bad value for --dt-us"),
            ("--dt-us nan", "bad value for --dt-us"),
            ("--steps 0", "bad value for --steps"),
            ("--allow -1", "bad value for --allow"),
            ("--nodes 0", "bad value for --nodes"),
            ("--nodes", "no value for"),
            ("--wat 1", "unknown argument"),
        ] {
            let got = args(line).unwrap_err();
            assert!(got.contains(want), "{line}: {got}");
        }
    }

    #[test]
    fn fits_up_to_the_allowed_overruns() {
        let mut s = summary(vec![1; 1000], Duration::from_nanos(1));
        for (overruns, allow, want) in [
            (0, 0.0, true),
            (1, 0.0, false),
            (1, 0.001, true),
            (2, 0.001, false),
        ] {
            s.overruns = overruns;
            assert_eq!(fits(&s, allow), want, "{overruns} overruns, allow {allow}");
        }
    }

    #[test]
    fn no_size_fits_row() {
        assert_eq!(row(2, 0, None, 9), "| 2 | 0 | 0 | - | - | - | - | - | 9 |");
    }
}
