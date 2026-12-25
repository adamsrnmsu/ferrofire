//! `ferrofire bench`: time the engine's whole tick (writes, step, snapshot, format, chunk, send) per event class
//! against a loopback sink, with no sleeping, and say whether the model fits its `dt`.

use crate::bennu::{
    datagrams_msg, full_every, full_period, group_for, tick_and_publish, Shared, Target,
};
use crate::hint::lock;
use crate::model::{Kind, Model, Value, WriteSpec};
use serde::Serialize;
use std::collections::HashSet;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(clap::Args, Debug)]
pub struct BenchArgs {
    /// Model file
    #[arg(value_name = "MODEL.YAML")]
    pub model: String,
    /// Tick length in seconds (default: the model's)
    #[arg(long)]
    pub dt: Option<f64>,
    /// Seconds of model time for the steady class
    #[arg(long, default_value_t = 60.0)]
    pub seconds: f64,
    /// Print the report as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Host {
    pub arch: String,
    pub cpu: String,
    pub cores: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Class {
    pub name: String,
    pub ticks: usize,
    pub p50_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub non_converged: usize,
    pub bytes_per_publish: f64,
    pub datagrams_per_publish: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Report {
    pub model: String,
    pub host: Host,
    /// Milliseconds, like every other figure in the report.
    pub dt: f64,
    pub load_ms: f64,
    pub pass: bool,
    pub classes: Vec<Class>,
    /// The largest lag a real-time engine would have built up over all the ticks, in order.
    pub lag_ms: f64,
    /// Tags a write to which the model refuses (driven by a wire); left out of the events.
    pub refused_writes: Vec<String>,
    /// The most iterations one feeder solve took; n/a for a model that does not iterate.
    pub max_iterations: Option<u32>,
    /// A feeder with controls, which has the longer p99 limit (`p99_share`); absent in an old report.
    #[serde(default)]
    pub controls: bool,
}

/// CPU model from the text of `/proc/cpuinfo`: `model name`, else `CPU part`, else `unknown`.
pub fn cpu_of(cpuinfo: &str) -> String {
    let field = |key: &str| {
        cpuinfo.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key).then(|| v.trim().to_string())
        })
    };
    field("model name")
        .or_else(|| field("CPU part"))
        .unwrap_or_else(|| "unknown".into())
}

pub fn host() -> Host {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    Host {
        arch: std::env::consts::ARCH.into(),
        cpu: cpu_of(&info),
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
    }
}

/// The p99 limit as a share of dt: 25%, or 30% for a feeder with regulator or capacitor controls.
pub fn p99_share(controls: bool) -> f64 {
    if controls {
        0.30
    } else {
        0.25
    }
}

/// The pass rule: every class has max < 50% of dt and p99 < `p99_share` of dt, and only the cold tick may fail to
/// converge.
pub fn passes(r: &Report) -> bool {
    let p99 = r.dt * p99_share(r.controls);
    r.classes.iter().all(|c| {
        c.max_ms < r.dt * 0.5 && c.p99_ms < p99 && (c.name == "cold" || c.non_converged == 0)
    })
}

/// Nearest-rank percentile `p` (0..=1) of `v`; 0 for no samples.
pub fn percentile(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let rank = (p * s.len() as f64).ceil() as usize;
    s.get(rank.saturating_sub(1)).copied().unwrap_or(0.0)
}

/// The largest lag of an engine that gains `dt` per tick and spends `ticks[i]` on tick i, never ahead of the clock.
pub fn max_lag(ticks: &[f64], dt: f64) -> f64 {
    let mut lag: f64 = 0.0;
    let mut worst: f64 = 0.0;
    for t in ticks {
        lag = (lag + t - dt).max(0.0);
        worst = worst.max(lag);
    }
    worst
}

/// A write of 10% more than `orig` (1.0 when it is 0), held inside the tag's limits.
pub fn moved(orig: f64, spec: &WriteSpec) -> f64 {
    let v = if orig == 0.0 { 1.0 } else { orig * 1.1 };
    v.max(spec.min).min(spec.max)
}

struct Tick {
    secs: f64,
    ok: bool,
    bytes: usize,
    datagrams: usize,
    iters: Option<usize>,
}

/// Writes queued before a tick, then how many ticks to run (the first carries the writes).
type Event = (Vec<(String, Value)>, usize);

/// Swallows what the publisher sends, so the sends are real and nothing fills up.
struct Sink {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sink {
    fn start() -> Result<Sink, String> {
        let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("bench sink: {e}"))?;
        sock.set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        let port = sock.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            while !flag.load(Ordering::Relaxed) {
                let _ = sock.recv(&mut buf);
            }
        });
        Ok(Sink {
            port,
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The engine's own tick, driven by hand.
struct Rig {
    model: Model,
    sh: Mutex<Shared>,
    targets: Vec<Target>,
    snap: Vec<(String, Value)>,
    group: String,
    k: u64,
}

/// The targets `run` would build: the all-tags set spread over the model's full-set clock, and its explicit slices.
fn targets_for(model: &Model, endpoint: &str) -> Result<Vec<Target>, String> {
    let n = full_every(model.dt, full_period(None, model))?;
    let order: Vec<String> = model.tags().map(|(t, _)| t.to_string()).collect();
    let mut targets = vec![Target::all_spread(
        crate::transport::publisher(endpoint)?,
        n,
    )];
    for s in model.publish_slices.iter().filter(|s| !s.tags.is_empty()) {
        let out = crate::transport::publisher(endpoint)?;
        targets.push(Target::slice(out, s.tags.iter().cloned().collect(), &order));
    }
    Ok(targets)
}

impl Rig {
    fn new(model: Model, endpoint: &str) -> Result<Rig, String> {
        Ok(Rig {
            targets: targets_for(&model, endpoint)?,
            model,
            sh: Mutex::new(Shared::default()),
            snap: vec![],
            group: group_for(endpoint),
            k: 0,
        })
    }

    /// One timed tick with `writes` queued first. The size of what went out is worked out after the clock stops.
    fn tick(&mut self, writes: &[(String, Value)]) -> Tick {
        lock(&self.sh).queue.extend_from_slice(writes);
        let t = Instant::now();
        tick_and_publish(
            &mut self.model,
            &self.sh,
            &self.targets,
            &mut self.snap,
            self.k,
            1,
        );
        let secs = t.elapsed().as_secs_f64();
        let sent: Vec<Vec<Vec<u8>>> = (self.targets.iter())
            .filter_map(|t| t.message(&self.snap, self.k))
            .map(|m| datagrams_msg(&self.group, &m, 0, 0, 0))
            .collect();
        self.k += 1;
        Tick {
            secs,
            ok: self.model.converged(),
            bytes: sent.iter().flatten().map(Vec::len).sum(),
            datagrams: sent.iter().map(Vec::len).sum(),
            iters: self.model.iterations(),
        }
    }

    fn run(&mut self, events: &[Event]) -> Vec<Tick> {
        let mut out = vec![];
        for (writes, n) in events {
            for i in 0..*n {
                out.push(self.tick(if i == 0 { writes } else { &[] }));
            }
        }
        out
    }
}

/// What the bench can write: its binary and analog tags (with their current value and limits), and the tags the
/// model refuses writes to.
pub struct Writables {
    pub binary: Vec<(String, bool)>,
    pub analog: Vec<(String, f64, WriteSpec)>,
    pub refused: Vec<String>,
}

/// Scan the model's tags once, in O(tags): every lookup is by name in a map.
pub fn writables(m: &Model) -> Writables {
    let mut w = Writables {
        binary: vec![],
        analog: vec![],
        refused: vec![],
    };
    let inputs: HashSet<&str> = m.input_tags().collect();
    let is_input = |t: &str| inputs.contains(t);
    for (tag, _) in m.tags() {
        let (Some(spec), true) = (m.write_spec(tag), m.writable(tag)) else {
            if m.write_refusal(tag).is_some() {
                w.refused.push(tag.to_string());
            }
            continue;
        };
        match (spec.kind, m.get(tag)) {
            (Kind::Binary, Some(Value::Binary(b))) => w.binary.push((tag.to_string(), b)),
            // a power tag at 0 is a default (`turns_ratio` 0 means 1, `resistance` 1.0 is a different network), not a
            // setting to move 10% from
            (Kind::Analog, Some(Value::Analog(x))) if x != 0.0 || is_input(tag) => {
                w.analog.push((tag.to_string(), x, spec))
            }
            _ => {}
        }
    }
    w
}

fn one(tag: &str, v: Value) -> Vec<(String, Value)> {
    vec![(tag.to_string(), v)]
}

/// Each binary tag flipped for a tick and flipped back for one.
fn toggle_events(w: &Writables) -> Vec<Event> {
    let flip = |(t, b): &(String, bool)| {
        [
            (one(t, Value::Binary(!b)), 1),
            (one(t, Value::Binary(*b)), 1),
        ]
    };
    w.binary.iter().flat_map(flip).collect()
}

/// Each analog tag moved 10% for a tick and restored for one.
fn step_events(w: &Writables) -> Vec<Event> {
    let go = |(t, x, s): &(String, f64, WriteSpec)| {
        [
            (one(t, Value::Analog(moved(*x, s))), 1),
            (one(t, Value::Analog(*x)), 1),
        ]
    };
    w.analog.iter().flat_map(go).collect()
}

/// Every analog tag moved together for 10 ticks, then restored for 10.
fn swing_events(w: &Writables) -> Vec<Event> {
    if w.analog.is_empty() {
        return vec![];
    }
    let all = |f: &dyn Fn(&(String, f64, WriteSpec)) -> f64| {
        w.analog
            .iter()
            .map(|a| (a.0.clone(), Value::Analog(f(a))))
            .collect()
    };
    vec![
        (all(&|(_, x, s)| moved(*x, s)), 10),
        (all(&|(_, x, _)| *x), 10),
    ]
}

/// Every second binary writable named `load*` set false together for 10 ticks, then put back for 10.
pub fn load_events(w: &Writables) -> Vec<Event> {
    let loads: Vec<_> = (w.binary.iter())
        .filter(|(t, _)| t.starts_with("load"))
        .step_by(2)
        .collect();
    if loads.is_empty() {
        return vec![];
    }
    let all = |f: &dyn Fn(bool) -> bool| {
        (loads.iter())
            .map(|(t, b)| (t.clone(), Value::Binary(f(*b))))
            .collect()
    };
    vec![(all(&|_| false), 10), (all(&|b| b), 10)]
}

fn class(name: &str, ticks: &[Tick]) -> Class {
    let ms: Vec<f64> = ticks.iter().map(|t| t.secs * 1e3).collect();
    let mean =
        |f: fn(&Tick) -> usize| ticks.iter().map(|t| f(t) as f64).sum::<f64>() / ticks.len() as f64;
    Class {
        name: name.into(),
        ticks: ticks.len(),
        p50_ms: percentile(&ms, 0.5),
        p99_ms: percentile(&ms, 0.99),
        max_ms: percentile(&ms, 1.0),
        non_converged: ticks.iter().filter(|t| !t.ok).count(),
        bytes_per_publish: mean(|t| t.bytes),
        datagrams_per_publish: mean(|t| t.datagrams),
    }
}

fn load(path: &str) -> Result<(Model, f64), String> {
    let t = Instant::now();
    let m = crate::bennu::load_model(Some(path))?;
    Ok((m, t.elapsed().as_secs_f64() * 1e3))
}

fn set_dt(m: &mut Model, a: &BenchArgs) -> Result<(), String> {
    if let Some(dt) = a.dt {
        if dt.is_nan() || dt <= 0.0 {
            return Err("bench: --dt must be > 0".into());
        }
        m.dt = dt;
    }
    if a.seconds.is_nan() || a.seconds < 0.0 {
        return Err("bench: --seconds must be >= 0".into());
    }
    Ok(())
}

pub fn bench(a: &BenchArgs) -> Result<Report, String> {
    let (mut model, load_ms) = load(&a.model)?;
    set_dt(&mut model, a)?;
    let (dt, controls) = (model.dt, model.controlled());
    let sink = Sink::start()?;
    let mut rig = Rig::new(model, &format!("udp://127.0.0.1:{}", sink.port))?;
    let mut runs = vec![
        ("cold", rig.run(&[(vec![], 1)])),
        (
            "steady",
            rig.run(&[(vec![], (a.seconds / dt).round().max(1.0) as usize)]),
        ),
    ];
    let w = writables(&rig.model);
    for (name, events) in [
        ("toggle", toggle_events(&w)),
        ("step", step_events(&w)),
        ("swing", swing_events(&w)),
        ("loads", load_events(&w)),
    ] {
        if !events.is_empty() {
            runs.push((name, rig.run(&events)));
        }
    }
    let secs: Vec<f64> = runs
        .iter()
        .flat_map(|(_, t)| t.iter().map(|t| t.secs))
        .collect();
    let mut r = Report {
        model: a.model.clone(),
        host: host(),
        dt: dt * 1e3,
        load_ms,
        pass: false,
        classes: runs.iter().map(|(n, t)| class(n, t)).collect(),
        lag_ms: max_lag(&secs, dt) * 1e3,
        refused_writes: w.refused,
        max_iterations: runs
            .iter()
            .flat_map(|(_, t)| t.iter().filter_map(|t| t.iters))
            .max()
            .map(|n| n as u32),
        controls,
    };
    r.pass = passes(&r);
    Ok(r)
}

/// The report as an operator reads it.
pub fn table(r: &Report) -> String {
    let h = &r.host;
    let mut s = format!(
        "{}: dt {} ms, load {:.1} ms; {} ({} cores, {})\n",
        r.model, r.dt, r.load_ms, h.cpu, h.cores, h.arch
    );
    s += "class      ticks   p50 ms   p99 ms   max ms  non-conv  bytes/pub  dgrams/pub\n";
    for c in &r.classes {
        s += &format!(
            "{:<8} {:>7} {:>8.3} {:>8.3} {:>8.3} {:>9} {:>10.0} {:>11.1}\n",
            c.name,
            c.ticks,
            c.p50_ms,
            c.p99_ms,
            c.max_ms,
            c.non_converged,
            c.bytes_per_publish,
            c.datagrams_per_publish
        );
    }
    let iters = r.max_iterations.map_or("n/a".into(), |n| n.to_string());
    s += &format!("max lag {:.3} ms; max iterations {iters}\n", r.lag_ms);
    if !r.refused_writes.is_empty() {
        s += &format!("refused writes: {}\n", r.refused_writes.join(", "));
    }
    let p99 = (p99_share(r.controls) * 100.0).round();
    s += &if r.pass {
        format!("PASS (max < 50% of dt, p99 < {p99}% of dt, converged)\n")
    } else {
        format!("FAIL (need max < 50% of dt, p99 < {p99}% of dt, converged outside cold start)\n")
    };
    s
}

/// Run the bench and print the report; the exit status (0 pass, 1 fail or error).
pub fn main(a: BenchArgs) -> i32 {
    match bench(&a) {
        Ok(r) => {
            let text = if a.json {
                serde_json::to_string_pretty(&r).unwrap_or_default() + "\n"
            } else {
                table(&r)
            };
            print!("{text}");
            i32::from(!r.pass)
        }
        Err(e) => {
            eprintln!("Error: {e}");
            1
        }
    }
}

/// The lines `ferrofire check` prints for a worst tick predicted at `x_ms` against a tick of `dt` seconds; it warns
/// above the bench's p99 limit, `p99_share` of `controls`.
pub fn prediction_lines(x_ms: f64, dt: f64, controls: bool) -> Vec<String> {
    let share = x_ms / (dt * 1e3);
    let mut lines = vec![format!(
        "Info: predicted worst tick {x_ms:.1} ms ({:.0}% of dt {dt})",
        share * 100.0
    )];
    let limit = p99_share(controls);
    if share > limit {
        lines.push(format!(
            "Warn: predicted worst tick {x_ms:.1} ms is above {}% of dt {dt}; run ferrofire bench",
            (limit * 100.0).round()
        ));
    }
    lines
}

/// What `ferrofire check` says about a feeder model's worst tick: one refactor, `ITER_CAP` iterations, one derive and one
/// publish tick (the slices and one full-set share) timed on this host. Nothing for a model that is not a feeder.
/// It loads its own copy of the model (from `yaml`, with `dir` for relative paths, at tick `dt`), so the timed
/// ticks never move the model the caller goes on to run.
pub fn predict(yaml: &str, dir: Option<&std::path::Path>, dt: f64) -> Result<Vec<String>, String> {
    let mut m = Model::load_in(yaml, dir)?;
    m.dt = dt;
    let m = &mut m;
    let Some(cost) = m.grid_cost()? else {
        return Ok(vec![]);
    };
    let sink = Sink::start()?;
    let targets = targets_for(m, &format!("udp://127.0.0.1:{}", sink.port))?;
    let (sh, mut snap) = (Mutex::new(Shared::default()), vec![]);
    tick_and_publish(m, &sh, &targets, &mut snap, 0, 1); // the first tick builds the snapshot copy
    let t = Instant::now();
    tick_and_publish(m, &sh, &targets, &mut snap, 1, 1);
    let publish = t.elapsed().as_secs_f64();
    Ok(prediction_lines(
        cost.worst(publish) * 1e3,
        m.dt,
        m.controlled(),
    ))
}
