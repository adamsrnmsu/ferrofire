//! `ferrofire prove`: can one write break a safety rule? It runs the model and the logic of the real field device configs in one
//! process, in the order of a running range, and tries each writable point of the devices at each scan.

use crate::bennu::{
    check_write_text, chunk, exit_on_err, full_every, full_period, load_model, publish_period,
    resolve_slice, slice_at,
};
use crate::blame::{read, tick_of};
use crate::fd::config::text;
use crate::fd::offline::{Device, Provider};
use crate::fd::proto::modbus::device::Range;
use crate::fd::scan::item;
use crate::gt::positive;
use crate::model::{Kind, Model, Value, WriteSpec};
use crate::opc::config::Config as Gateway;
use crate::studio::range::{addr_of, serves};
use crate::studio::range_poll::{servers, Addr, Server, MODBUS};
use crate::studio::range_values::{counts, sent};
use crate::top::number;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// More runs than this are refused.
const MAX_RUNS: usize = 20_000;

/// Why a search with a time limit ended without an answer.
const SLOW: &str = "This search took too long and was stopped. Ask about a shorter time.";

const NOTE: &str =
    "Each run has one write, through an RTU. Two writes together are not tried, and no write straight to the provider (its port has no password).
All RTUs scan at the same moment here. In a running range they do not, so a time can be off by one scan. Time on the network is not in it.";

const USAGE: &str = "ferrofire prove --model MODEL.YAML --fd CONFIG.XML... --never 'EXPRESSION' --for SECONDS [--every S] [--opc OPC_GATEWAY.JSON] [--export FILE.SH] [--json]";

#[derive(clap::Args)]
pub struct Cli {
    /// Model file
    #[arg(long, value_name = "MODEL.YAML")]
    model: String,
    /// config.xml of a field device, repeatable: its logic and ladder program run, and its writable points are tried
    #[arg(long = "fd", value_name = "CONFIG.XML", required = true)]
    fds: Vec<String>,
    /// What must never be true, in the expression language and the names of the model file, for example 'lowergate.open && uppergate.open'
    #[arg(long, value_name = "EXPRESSION")]
    never: String,
    /// Seconds of plant time in each run, from the start of the plant
    #[arg(long = "for", value_name = "SECONDS", value_parser = positive)]
    length: f64,
    /// Seconds between two moments at which a write is tried (default: the shortest scan cycle of the field devices)
    #[arg(long, value_name = "SECONDS", value_parser = positive)]
    every: Option<f64>,
    /// opc_gateway.json of the OPC UA gateway: print the `ferrofire opc write` line of a write that the gateway can send
    #[arg(long, value_name = "OPC_GATEWAY.JSON")]
    opc: Option<String>,
    /// Write the first finding to this file, as a bash script that sends it to the RTU over Modbus or DNP3
    #[arg(long, value_name = "FILE.SH")]
    export: Option<String>,
    /// Print one JSON object
    #[arg(long)]
    json: bool,
}

pub fn main(cli: Cli) {
    exit_on_err("prove", USAGE, run(&cli));
}

fn run(a: &Cli) -> Result<(), String> {
    let gateway = a.opc.as_deref().map(gateway_of).transpose()?;
    let rtus: Vec<Rtu> = (a.fds.iter().map(|f| Rtu::read(f))).collect::<Result<_, _>>()?;
    let ask = Ask {
        model: &a.model,
        inputs: false,
        rtus: &rtus,
        never: &a.never,
        length: a.length,
        every: a.every,
        moments: None,
        limit: Limit {
            threads: std::thread::available_parallelism().map_or(1, usize::from),
            until: None,
        },
    };
    let r = Search::new(ask)?.report(gateway)?;
    match a.json {
        true => println!("{}", r.json()),
        false => print!("{}", r.text()),
    }
    a.export.as_deref().map_or(Ok(()), |f| r.export(f))
}

fn gateway_of(path: &str) -> Result<Gateway, String> {
    Gateway::parse(&read(path)?).map_err(|e| format!("{path}: {}", e.0))
}

// ---- the question ------------------------------------------------------------------------------------------------

/// Can one write through one of `rtus` make `never` true within `length` seconds of plant time?
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    /// The path of the model file.
    pub model: &'a str,
    /// The model publishes its inputs too (`Model::publish_inputs`).
    pub inputs: bool,
    pub rtus: &'a [Rtu],
    pub never: &'a str,
    pub length: f64,
    /// Seconds between two moments at which a write is tried; `None`: the shortest scan cycle of the field devices.
    pub every: Option<f64>,
    /// The most moments to try: the time between two of them gets longer to keep to it, and to stay under the most runs. `None`:
    /// too many runs are refused.
    pub moments: Option<usize>,
    pub limit: Limit,
}

/// What a question may cost.
#[derive(Clone, Copy)]
pub struct Limit {
    pub threads: usize,
    pub until: Option<Instant>,
}

impl Ask<'_> {
    fn chain(&self) -> Result<Chain, String> {
        let mut m = load_model(Some(self.model))?;
        if self.inputs {
            m.publish_inputs();
        }
        Chain::of(m, Path::new(self.model).parent(), self.rtus)
    }
}

impl Limit {
    /// `Err` when the time is up.
    pub fn check(&self) -> Result<(), String> {
        match self.until.is_some_and(|t| Instant::now() >= t) {
            true => Err(SLOW.into()),
            false => Ok(()),
        }
    }
}

/// The answer as `prove --json` prints it.
pub fn answer(ask: Ask) -> Result<Json, String> {
    Ok(Search::new(ask)?.report(None)?.json())
}

/// The number tags that `rules` name, over a run with no write: `{t, lines: [{tag, v}]}`, or null when they name none.
pub fn quiet_run(ask: Ask, rules: &[String]) -> Result<Json, String> {
    let mut chain = ask.chain()?;
    let mut tags: Vec<String> = vec![];
    for tag in rules.iter().flat_map(|r| numbers_in(&chain.model, r)) {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    if tags.is_empty() {
        return Ok(Json::Null);
    }
    let (steps, dt) = (tick_of(ask.length, chain.model.dt) + 1, chain.model.dt);
    let each = steps.div_ceil(POINTS);
    let (mut t, mut lines) = (vec![], vec![vec![]; tags.len()]);
    let mut late = Ok(());
    chain.run(steps, None, |k, m| {
        if k.is_multiple_of(each) {
            t.push(secs(k, dt));
            for (line, tag) in lines.iter_mut().zip(&tags) {
                line.push(m.get(tag).map(number));
            }
        }
        late = ask.limit.check();
        late.is_ok()
    });
    late?;
    let lines = tags.iter().zip(lines);
    let lines: Vec<Json> = lines.map(|(tag, v)| json!({"tag": tag, "v": v})).collect();
    Ok(json!({"t": t, "lines": lines}))
}

/// The most points of a line for a picture.
pub const POINTS: usize = 400;

/// The published number tags that an expression names, in its order. A tag that is only ever 0 or 1 is a switch, not a number.
pub fn numbers_in(m: &Model, rule: &str) -> Vec<String> {
    let words = rule.split(|c: char| !(c.is_ascii_alphanumeric() || "_.-".contains(c)));
    let number = |t: &&str| {
        let switch = (m.write_spec(t)).is_some_and(|s| s.kind == Kind::Binary);
        matches!(m.get(t), Some(Value::Analog(_))) && !switch
    };
    words.filter(number).map(String::from).collect()
}

// ---- the range in one process ------------------------------------------------------------------------------------

/// The config.xml of a field device.
#[derive(Clone)]
pub struct Rtu {
    pub path: String,
    pub xml: String,
}

impl Rtu {
    /// Read `path`. A device that talks to other devices is refused: what it would hear from them is not in the run.
    pub fn read(path: &str) -> Result<Rtu, String> {
        Rtu::of(path, &read(path)?)
    }

    /// The same for the text of a file; `path` names it, and its directory has the ladder program.
    pub fn of(path: &str, xml: &str) -> Result<Rtu, String> {
        let xml = crate::fd::config::normalise(xml);
        let doc = roxmltree::Document::parse(&xml).map_err(|e| format!("{path}: {e}"))?;
        let alone = |n: &roxmltree::Node| n.tag_name().name().ends_with("-server");
        let comms = doc.descendants().filter(|n| n.has_tag_name("comms"));
        let mut links = comms.flat_map(|c| c.children().filter(|n| n.is_element()));
        let link = (links.find(|n| !alone(n)))
            .or_else(|| doc.descendants().find(|n| n.has_tag_name("helics")));
        if let Some(n) = link {
            return Err(format!(
                "{path}: <{}> links the device to other devices, and prove runs only the provider and the device itself",
                n.tag_name().name()
            ));
        }
        Ok(Rtu {
            path: path.into(),
            xml,
        })
    }
}

/// One write to a field device: `value` to its tag `tag` on tick `tick`.
pub struct Write {
    pub rtu: usize,
    pub tag: String,
    pub value: Value,
    pub tick: usize,
}

/// The provider tags that a field device subscribes to, by how often they come.
#[derive(Default)]
struct Heard {
    /// Its endpoint has a slice in the model file: they come on each publish.
    slices: HashSet<String>,
    /// It is on the all-tags endpoint: each publish has a chunk of them.
    all: HashSet<String>,
}

impl Heard {
    /// What `d` hears of the provider of `m`, whose file is in `base`.
    fn of(d: &Device, m: &Model, base: Option<&Path>) -> Result<Heard, String> {
        let mut out = Heard::default();
        for i in &d.cfg.inputs {
            let mine = i.points.iter().cloned();
            match slice_at(m, &i.endpoint) {
                Some(s) => {
                    let tags = resolve_slice(s, base)?.tags;
                    out.slices.extend(mine.filter(|p| tags.contains(p)));
                }
                None => out.all.extend(mine),
            }
        }
        Ok(out)
    }
}

/// A provider and its field devices on one plant clock.
pub struct Chain {
    pub model: Model,
    provider: Provider,
    pub devices: Vec<Device>,
    /// One for each device.
    heard: Vec<Heard>,
    /// Ticks from one publish to the next.
    publish: usize,
    /// Publishes in which the all-tags endpoint sends each tag once.
    rounds: u64,
}

impl Chain {
    pub fn load(model: &str, rtus: &[Rtu]) -> Result<Chain, String> {
        Chain::of(load_model(Some(model))?, Path::new(model).parent(), rtus)
    }

    /// The same for a loaded model whose file is in `base`.
    fn of(model: Model, base: Option<&Path>, rtus: &[Rtu]) -> Result<Chain, String> {
        let provider = Provider::of(&model);
        let device = |r: &Rtu| {
            let path = PathBuf::from(&r.path);
            let dir = path.parent().unwrap_or(&path);
            Device::load(&r.xml, Some(dir), model.dt, &provider)
                .map_err(|e| format!("{}: {e}", r.path))
        };
        let devices: Vec<Device> = rtus.iter().map(device).collect::<Result<_, _>>()?;
        let heard = devices.iter().map(|d| Heard::of(d, &model, base));
        let period = publish_period(None, &model)?;
        Ok(Chain {
            heard: heard.collect::<Result<_, _>>()?,
            devices,
            publish: ((period / model.dt).round() as usize).max(1),
            rounds: full_every(period, full_period(None, &model))?,
            provider,
            model,
        })
    }

    /// Run `steps` ticks in the order of a running range. The provider takes the writes that came since its last tick; `each`
    /// sees the plant; the devices hear what the publish has for them; `write` gets into the datastore of its device as a protocol
    /// puts it there; the devices whose scan is due run their logic and send what is queued; the model steps. The run ends early
    /// when `each` says `false`.
    pub fn run(
        &mut self,
        steps: usize,
        write: Option<&Write>,
        mut each: impl FnMut(usize, &Model) -> bool,
    ) {
        let m = &mut self.model;
        let start = Instant::now();
        let mut snap: Vec<(String, Value)> = (m.snapshot().into_iter())
            .map(|(t, v)| (t.to_string(), v))
            .collect();
        let len = snap.len() + crate::health::TAGS.len(); // `run` sends the health tags after those of the model
        for k in 0..steps {
            m.apply_writes(&self.provider.take());
            m.fill_values(&mut snap);
            m.held.apply(&mut snap, |_| {});
            if !each(k, m) {
                return;
            }
            let at = start + Duration::from_secs_f64(k as f64 * m.dt);
            if k.is_multiple_of(self.publish) {
                let now = chunk(len, self.rounds, (k / self.publish) as u64);
                for (d, h) in self.devices.iter().zip(&self.heard) {
                    let tags = snap.iter().enumerate();
                    let mine = tags.filter(|(i, (t, _))| {
                        h.slices.contains(t) || (now.contains(i) && h.all.contains(t))
                    });
                    d.hear(mine.map(|(_, (t, v))| (t.as_str(), *v)), at);
                }
            }
            if let Some(w) = write.filter(|w| w.tick == k) {
                let store = &self.devices[w.rtu].cfg.store;
                let _ = store.write_via(&w.tag, w.value, "prove", "prove"); // the search has only tags of the right kind
            }
            for d in self.devices.iter_mut().filter(|d| d.due(k)) {
                d.scan(at);
            }
            m.step(m.dt);
        }
    }
}

// ---- the writable points -----------------------------------------------------------------------------------------

/// A value to try on a point.
struct Try {
    /// The value that is wanted, and what is left of it after the protocol: a Modbus register has 65536 steps.
    want: f64,
    value: Value,
    raw: u16,
    /// The provider refuses it.
    refused: bool,
}

/// A point of a field device that a master can write.
struct Point {
    rtu: usize,
    /// `rtu-2 dnp3-server analog-output 3`
    label: String,
    server: Server,
    /// `host:port` of a TCP server.
    host: Option<String>,
    at: Addr,
    tag: String,
    /// The provider tag; `None` for a tag that stays in the device.
    to: Option<String>,
    tries: Vec<Try>,
}

/// The two ends of what a point can be set to: 0 and 1 for a yes/no, else the limits of the model, else those of the register. An
/// end that nobody gives is not finite.
fn ends(kind: Kind, spec: Option<&WriteSpec>, range: Option<&Range>) -> [f64; 2] {
    if kind == Kind::Binary || spec.is_some_and(|s| s.kind == Kind::Binary) {
        return [0.0, 1.0];
    }
    let of = |limit: Option<f64>, register: Option<f64>| {
        (limit.filter(|x| x.is_finite()))
            .or(register)
            .unwrap_or(f64::NAN)
    };
    [
        of(spec.map(|s| s.min), range.map(|r| r.min.min(r.max))),
        of(spec.map(|s| s.max), range.map(|r| r.max.max(r.min))),
    ]
}

/// `x` as a master sends it: a Modbus register takes the nearest count that the provider accepts, the other protocols a 32-bit float.
fn carried(kind: Kind, spec: Option<&WriteSpec>, range: Option<&Range>, x: f64) -> (Value, u16) {
    match (kind, range) {
        (Kind::Binary, _) => (Value::Binary(x != 0.0), 0),
        (Kind::Analog, None) => (Value::Analog(f64::from(x as f32)), 0),
        (Kind::Analog, Some(r)) => {
            let off = |n: u16| {
                let v = sent(r, n);
                let refused = spec.is_some_and(|s| s.check("", Value::Analog(v)).is_err());
                (refused, (v - x).abs())
            };
            let near = counts(r, x).into_iter();
            let n = near.min_by(|a, b| {
                off(*a)
                    .partial_cmp(&off(*b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let n = n.unwrap_or_default();
            (Value::Analog(r.unscale(n)), n)
        }
    }
}

/// The writable points of the devices, and what of them the search leaves out.
fn points(rtus: &[Rtu], chain: &Chain) -> Result<(Vec<Point>, Vec<String>), String> {
    let (mut out, mut left) = (vec![], vec![]);
    for (i, (r, d)) in rtus.iter().zip(&chain.devices).enumerate() {
        let doc = roxmltree::Document::parse(&r.xml).map_err(|e| format!("{}: {e}", r.path))?;
        let names: BTreeMap<String, String> = d.cfg.store.points().into_iter().collect();
        for comms in doc.descendants().filter(|n| n.has_tag_name("comms")) {
            let nodes = comms.children().filter(roxmltree::Node::is_element);
            for (node, s) in nodes.zip(servers(comms)) {
                let name = format!("{} {}", d.cfg.name, s.element);
                if s.points.is_empty() {
                    left.push(format!(
                        "{name}: prove does not know how its points are written"
                    ));
                }
                let host =
                    text(node, "endpoint").and_then(|e| Some(e.strip_prefix("tcp://")?.into()));
                // of two points at one address the later one counts, as in the device
                let all: BTreeMap<Addr, &String> = s.points.iter().map(|(a, t)| (*a, t)).collect();
                for (at, tag) in all.into_iter().filter(|(at, _)| at.1) {
                    if d.cfg.store.kind(tag) != Some(at.0) {
                        continue; // the device has no such tag and skips the point
                    }
                    let mut p = Point {
                        rtu: i,
                        label: format!("{name} {}", s.name(at)),
                        server: s.clone(),
                        host: host.clone(),
                        at,
                        tag: tag.clone(),
                        to: names.get(tag).cloned(),
                        tries: vec![],
                    };
                    left.extend(p.fill(&chain.provider));
                    out.push(p);
                }
            }
        }
    }
    Ok((out, left))
}

impl Point {
    /// Find the values to try. Says so when an end of the range is not known.
    fn fill(&mut self, provider: &Provider) -> Option<String> {
        let meta = &provider.meta;
        let spec = self.to.as_ref().and_then(|t| meta.specs.get(t));
        let range = (self.server.ranges.get(&self.at)).map(|&(min, max)| Range { min, max });
        let ends = ends(self.at.0, spec, range.as_ref());
        for want in ends.into_iter().filter(|x| x.is_finite()) {
            let (value, raw) = carried(self.at.0, spec, range.as_ref(), want);
            let refused = (self.to.as_ref())
                .is_some_and(|t| check_write_text(meta, &item(t, &value)).is_err());
            self.tries.push(Try {
                want,
                value,
                raw,
                refused,
            });
        }
        let missing = match ends.map(f64::is_finite) {
            [true, true] => return None,
            [false, true] => "min",
            [true, false] => "max",
            [false, false] => "min and no max",
        };
        Some(format!("{}: the model gives it no {missing}", self.name()))
    }

    /// The point and the tag that it sets.
    fn name(&self) -> String {
        let name = format!("{} ({})", self.label, self.to.as_ref().unwrap_or(&self.tag));
        name.replace(char::is_control, " ")
    }
}

// ---- the search --------------------------------------------------------------------------------------------------

/// When the rule was broken in a run, in ticks.
#[derive(Clone, Default, Debug, PartialEq)]
struct Broken {
    from: usize,
    /// How long in all, and in how many parts.
    ticks: usize,
    parts: usize,
    /// Still broken on the last tick.
    open: bool,
}

impl Broken {
    fn see(&mut self, k: usize, broken: bool) {
        if broken && self.ticks == 0 {
            self.from = k;
        }
        self.parts += usize::from(broken && !self.open);
        self.ticks += usize::from(broken);
        self.open = broken;
    }
}

/// A write that breaks the rule, with the ticks at which it does.
struct Row {
    point: usize,
    try_: usize,
    hits: Vec<(usize, Broken)>,
}

struct Search<'a> {
    ask: Ask<'a>,
    points: Vec<Point>,
    left: Vec<String>,
    dt: f64,
    steps: usize,
    /// Ticks between two moments of a write.
    every: usize,
}

impl Search<'_> {
    fn new(ask: Ask) -> Result<Search, String> {
        ask.limit.check()?; // before the model is read: one question can ask for many searches
        let chain = ask.chain()?;
        chain.model.condition(ask.never)?;
        let (points, left) = points(ask.rtus, &chain)?;
        let dt = chain.model.dt;
        let scan = chain.devices.iter().map(|d| d.every).min().unwrap_or(1);
        let mut s = Search {
            every: (ask.every).map_or(scan, |s| ((s / dt).round() as usize).max(1)),
            steps: tick_of(ask.length, dt) + 1,
            ask,
            points,
            left,
            dt,
        };
        if let Some(n) = ask.moments {
            let most = n.min(MAX_RUNS.saturating_sub(1) / s.tries().max(1));
            s.every = s.every.max((s.steps - 1).div_ceil(most.max(1)));
        }
        let runs = s.runs();
        match runs > MAX_RUNS {
            true => Err(format!(
                "{runs} runs are more than {MAX_RUNS}: give a longer --every (now {} s), a shorter --for or fewer --fd",
                s.secs(s.every)
            )),
            false => Ok(s),
        }
    }

    fn secs(&self, ticks: usize) -> f64 {
        secs(ticks, self.dt)
    }

    /// The ticks at which a write is tried. One on the last tick would do nothing.
    fn moments(&self) -> Vec<usize> {
        (0..self.steps - 1).step_by(self.every).collect()
    }

    fn tries(&self) -> usize {
        self.points.iter().map(|p| p.tries.len()).sum()
    }

    /// The runs of the whole search, the one without a write too.
    fn runs(&self) -> usize {
        self.tries() * self.moments().len() + 1
    }

    /// Run the range from its start with this write: when the rule was broken, if it was.
    // ponytail: every run starts at 0 s, so the time before the write is run again each time. Start from a saved state if that gets slow.
    fn broken(&self, write: Option<&Write>) -> Result<Option<Broken>, String> {
        let mut late = self.ask.limit.check();
        late.clone()?;
        let mut chain = self.ask.chain()?;
        let rule = chain.model.condition(self.ask.never)?;
        let mut b = Broken::default();
        chain.run(self.steps, write, |k, m| {
            b.see(k, m.holds(&rule));
            late = self.ask.limit.check();
            late.is_ok()
        });
        late.map(|()| Some(b).filter(|b| b.ticks > 0))
    }

    /// Every write at every moment. The rows are in the order in which the writes first break the rule.
    fn rows(&self) -> Result<Vec<Row>, String> {
        let (mut jobs, moments) = (vec![], self.moments());
        for (point, p) in self.points.iter().enumerate() {
            jobs.extend((0..p.tries.len()).map(|t| (point, t)));
        }
        let n = moments.len();
        let progress = Progress::new(jobs.len() * n);
        let found = parallel(self.ask.limit.threads, jobs.len() * n, |i| {
            let ((point, t), tick) = (jobs[i / n], moments[i % n]);
            let p = &self.points[point];
            let write = Write {
                rtu: p.rtu,
                tag: p.tag.clone(),
                value: p.tries[t].value,
                tick,
            };
            progress.step();
            self.broken(Some(&write))
        });
        let mut found = found.into_iter();
        let mut rows = vec![];
        for (point, try_) in jobs {
            let mut hits = vec![];
            for (&tick, b) in moments.iter().zip(found.by_ref().take(n)) {
                hits.extend(b?.map(|b| (tick, b)));
            }
            rows.push(Row { point, try_, hits });
        }
        rows.retain(|r| !r.hits.is_empty());
        rows.sort_by_key(|r| (r.hits[0].0, r.hits[0].1.from));
        Ok(rows)
    }

    fn report(self, gateway: Option<Gateway>) -> Result<Report, String> {
        let found = match self.broken(None)? {
            Some(b) => Found::Already(b),
            None => Found::Rows(self.rows()?),
        };
        Ok(Report {
            rule: self.ask.never.into(),
            length: self.ask.length,
            dt: self.dt,
            every: self.every,
            moments: self.moments(),
            runs: self.runs(),
            points: self.points,
            left: self.left,
            gateway,
            found,
        })
    }
}

/// `ticks` in seconds, to the millisecond.
fn secs(ticks: usize, dt: f64) -> f64 {
    (ticks as f64 * dt * 1000.0).round() / 1000.0
}

/// `work` for each of `0..n`, on `threads` threads. The results are in order.
fn parallel<T: Send>(threads: usize, n: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let one = || {
        let mine =
            std::iter::from_fn(|| Some(next.fetch_add(1, Ordering::Relaxed)).filter(|i| *i < n));
        mine.map(|i| (i, work(i))).collect::<Vec<_>>()
    };
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..threads).map(|_| s.spawn(one)).collect();
        let done = threads.into_iter().map(|t| t.join());
        done.flat_map(|r| r.unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    all.sort_by_key(|r| r.0);
    all.into_iter().map(|r| r.1).collect()
}

/// A line on stderr every few seconds of a long search.
struct Progress {
    total: usize,
    done: AtomicUsize,
    start: Instant,
    said: Mutex<Instant>,
}

impl Progress {
    fn new(total: usize) -> Progress {
        let start = Instant::now();
        Progress {
            total,
            done: AtomicUsize::new(0),
            start,
            said: Mutex::new(start),
        }
    }

    /// One more run began.
    fn step(&self) {
        let done = self.done.fetch_add(1, Ordering::Relaxed);
        let mut said = crate::hint::lock(&self.said);
        if said.elapsed() < Duration::from_secs(5) {
            return;
        }
        *said = Instant::now();
        let left = self.start.elapsed().as_secs_f64() / done as f64 * (self.total - done) as f64;
        eprintln!(
            "prove: {done} of {} runs, about {left:.0} s left",
            self.total
        );
    }
}

// ---- the answer --------------------------------------------------------------------------------------------------

enum Found {
    /// The rule breaks with no write at all.
    Already(Broken),
    Rows(Vec<Row>),
}

struct Report {
    rule: String,
    length: f64,
    dt: f64,
    every: usize,
    moments: Vec<usize>,
    runs: usize,
    points: Vec<Point>,
    left: Vec<String>,
    gateway: Option<Gateway>,
    found: Found,
}

impl Report {
    fn secs(&self, ticks: usize) -> f64 {
        secs(ticks, self.dt)
    }

    fn rows(&self) -> &[Row] {
        match &self.found {
            Found::Already(_) => &[],
            Found::Rows(r) => r,
        }
    }

    fn row(&self, r: &Row) -> (&Point, &Try) {
        let p = &self.points[r.point];
        (p, &p.tries[r.try_])
    }

    /// `rtu-2 dnp3-server analog-output 3 (uppergate.open) = 1`
    fn write(&self, r: &Row) -> String {
        let (p, t) = self.row(r);
        format!("{} = {}", p.name(), t.want)
    }

    /// `from 0.05 s on, for 1 s`
    fn when(&self, b: &Broken) -> String {
        let parts = match b.parts {
            1 => String::new(),
            n => format!(" in {n} parts"),
        };
        let open = match b.open {
            true => ", and still at the end of the run",
            false => "",
        };
        let (from, long) = (self.secs(b.from), self.secs(b.ticks));
        format!("from {from} s on, for {long} s{parts}{open}")
    }

    /// The moments of the hits as `(first, last)` of each unbroken series.
    fn spans(&self, r: &Row) -> Vec<(f64, f64)> {
        let mut out: Vec<(usize, usize)> = vec![];
        for &(k, _) in &r.hits {
            match out.last_mut() {
                Some(s) if s.1 + self.every == k => s.1 = k,
                _ => out.push((k, k)),
            }
        }
        out.iter()
            .map(|s| (self.secs(s.0), self.secs(s.1)))
            .collect()
    }

    /// `0 to 22 s, 97 s`
    fn moments_of(&self, r: &Row) -> String {
        let span = |(a, b): (f64, f64)| match a == b {
            true => format!("{a} s"),
            false => format!("{a} to {b} s"),
        };
        let spans: Vec<String> = self.spans(r).into_iter().map(span).collect();
        spans.join(", ")
    }

    /// The shortest and the longest time for which the rule was broken.
    fn lengths(&self, r: &Row) -> [f64; 2] {
        let all = || r.hits.iter().map(|h| h.1.ticks);
        [all().min(), all().max()].map(|t| self.secs(t.unwrap_or_default()))
    }

    /// The line that sends the write through the gateway, when it has a node for the point.
    fn opc(&self, r: &Row) -> Option<String> {
        let ((p, t), g) = (self.row(r), self.gateway.as_ref()?);
        let host = p.host.as_ref()?.rsplit_once(':')?.0;
        let mut rtus = (g.rtus.iter()).filter(|x| x.host == host && serves(&p.server, x));
        let node = rtus.find_map(|x| {
            let at = |q: &&crate::opc::config::Point| q.write.is_some_and(|w| addr_of(w) == p.at);
            Some(&x.points.iter().find(at)?.node)
        })?;
        let host = match g.host.as_str() {
            "0.0.0.0" => "GATEWAY",
            h => h,
        };
        let url = format!("opc.tcp://{host}:{}", g.port); // the parser of the gateway file made the host an IP address
        let line = format!("ferrofire opc write -u {url} {} {}", quoted(node), t.want);
        // a line break is one more command, and an escape sequence can hide what the line does
        (!line.contains(char::is_control)).then_some(line)
    }

    /// The moments at which at least one of the writes breaks the rule.
    fn weak(&self) -> usize {
        let hits = self.rows().iter().flat_map(|r| &r.hits);
        hits.map(|h| h.0).collect::<HashSet<_>>().len()
    }

    /// The answer in one sentence, then what it stands on.
    fn text(&self) -> String {
        let (rule, moments) = (&self.rule, self.moments.len());
        let mut out = match (&self.found, self.rows()) {
            (Found::Already(b), _) => {
                return format!(
                    "`{rule}` is true without any write: {}. There is nothing to search for.\n",
                    self.when(b)
                )
            }
            (_, []) => format!(
                "No single write that was tried makes `{rule}` true, at any of {moments} moments.\n"
            ),
            (_, [first, ..]) => {
                let (tick, b) = &first.hits[0];
                let mut s = format!(
                    "One write is enough to make `{rule}` true, at {} of {moments} moments. The more moments, the easier it is to attack.\n\n\
                     The first one:\n  {} at {} s\n  true {}\n",
                    self.weak(),
                    self.write(first),
                    self.secs(*tick),
                    self.when(b)
                );
                s.extend(self.opc(first).map(|l| format!("  {l}\n")));
                s
            }
        };
        if !self.rows().is_empty() {
            out += "\nAll the writes that do it:\n";
        }
        for r in self.rows() {
            let [short, long] = self.lengths(r);
            out += &format!(
                "  {}\n    sent at {} ({} of {} moments), true for {}\n",
                self.write(r),
                self.moments_of(r),
                r.hits.len(),
                self.moments.len(),
                match short == long {
                    true => format!("{short} s"),
                    false => format!("{short} to {long} s"),
                }
            );
        }
        out + &self.searched() + "\n" + NOTE + "\n"
    }

    /// Exactly what was tried, and what was not.
    fn searched(&self) -> String {
        let last = self.moments.last().copied().unwrap_or_default();
        let mut out = format!(
            "\nSearched: {} runs of {} s. One without a write, then each of these writes at 0 to {} s, every {} s:\n",
            self.runs,
            self.length,
            self.secs(last),
            self.secs(self.every)
        );
        for p in &self.points {
            let one = |t: &Try| {
                let mut s = t.want.to_string();
                if number(t.value) != t.want {
                    s += &format!(" sent as {}", item("", &t.value).trim_start_matches(':'));
                }
                if t.refused {
                    s += " (the provider refuses it)";
                }
                s
            };
            let tries: Vec<String> = p.tries.iter().map(one).collect();
            out += &format!("  {}: {}\n", p.name(), tries.join(", "));
        }
        if !self.left.is_empty() {
            out += &format!("Not searched:\n  {}\n", self.left.join("\n  "));
        }
        out
    }

    fn json(&self) -> Json {
        let broken = |b: &Broken| json!({"from": self.secs(b.from), "for": self.secs(b.ticks), "parts": b.parts, "to_the_end": b.open});
        let what = |p: &Point| json!({"rtu_point": p.label, "tag": p.tag, "provider_tag": p.to});
        let finding = |r: &Row| {
            let (p, t) = self.row(r);
            let mut j = what(p);
            j["value"] = json!(t.want);
            j["sent_at"] = json!(self.secs(r.hits[0].0));
            j["true"] = broken(&r.hits[0].1);
            j["moments"] = json!(self.spans(r));
            j["hits"] = json!(r.hits.len());
            j["for"] = json!(self.lengths(r));
            j["opc"] = json!(self.opc(r));
            j
        };
        let point = |p: &Point| {
            let one =
                |t: &Try| json!({"value": t.want, "sent": number(t.value), "refused": t.refused});
            let mut j = what(p);
            j["values"] = p.tries.iter().map(one).collect();
            j
        };
        let (result, already) = match &self.found {
            Found::Already(b) => ("true without a write", Some(broken(b))),
            Found::Rows(r) if r.is_empty() => ("none found", None),
            Found::Rows(_) => ("found", None),
        };
        json!({
            "never": self.rule, "result": result, "without_a_write": already,
            "findings": self.rows().iter().map(finding).collect::<Vec<_>>(),
            "searched": {
                "runs": self.runs, "for": self.length, "every": self.secs(self.every), "moments": self.moments.len(),
                "points": self.points.iter().map(point).collect::<Vec<_>>(),
            },
            "not_searched": self.left, "note": NOTE,
        })
    }

    /// Write the first finding that has a script to `path`.
    fn export(&self, path: &str) -> Result<(), String> {
        let script = (self.rows().iter().find_map(|r| self.script(r)))
            .ok_or("--export: no finding to send over Modbus/TCP or DNP3, so there is no script")?;
        std::fs::write(path, script).map_err(|e| format!("{path}: {e}"))?;
        eprintln!("prove: `bash {path}` sends the write");
        Ok(())
    }

    /// A script that sends the write to the RTU as a master does.
    fn script(&self, r: &Row) -> Option<String> {
        let (p, t) = self.row(r);
        let (host, port) = p.host.as_ref()?.rsplit_once(':')?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
        // the text of a config goes into a shell script: only an address may
        if !host.chars().all(plain) || port.parse::<u16>().is_err() {
            return None;
        }
        let hex = |f: Vec<u8>| f.iter().map(|b| format!("\\x{b:02x}")).collect::<String>();
        let send = (frames(p, t)?.into_iter())
            .map(|f| format!("printf '{}' >&3 || true\nsleep 0.3\n", hex(f)));
        let says = [
            format!(
                "{}: `{}` is then true for {} s.",
                self.write(r),
                self.rule,
                self.secs(r.hits[0].1.ticks)
            ),
            format!(
                "It works when it is sent {} after the start of the plant.",
                self.moments_of(r)
            ),
        ];
        let says = says.map(|l| format!("# {}\n", l.replace(char::is_control, " ")));
        Some(format!(
            "#!/usr/bin/env bash\n# Made by `ferrofire prove`. It sends one write to the RTU as a master does.\n{}\
             # usage: bash THIS_FILE [HOST:PORT] [SECONDS TO WAIT FIRST]\nset -eu\ntrap '' PIPE\n\
             at=${{1:-{host}:{port}}}\nanswer=$(mktemp)\ntrap 'rm -f \"$answer\"' EXIT\nsleep \"${{2:-0}}\"\n\
             exec 3<>\"/dev/tcp/${{at%:*}}/${{at##*:}}\"\ncat <&3 >\"$answer\" &\n{}sleep 0.5\n\
             kill $! 2>/dev/null || true\nwait $! 2>/dev/null || true\n\
             [ -s \"$answer\" ] || {{ echo 'no answer: a DNP3 RTU serves one master, so with a gateway on it send the write through the gateway (ferrofire opc write)' >&2; exit 1; }}\n\
             echo 'answer of the RTU:'\nod -An -v -tx1 \"$answer\"\n",
            says.concat(),
            send.collect::<String>()
        ))
    }
}

/// `s` as one word of a shell command, whatever it holds.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The frames that write `t` to `p`: one Modbus request, or a DNP3 SELECT and its OPERATE, which every output takes.
fn frames(p: &Point, t: &Try) -> Option<Vec<Vec<u8>>> {
    let (kind, _, address) = p.at;
    let on = number(t.value) != 0.0;
    match p.server.element.as_str() {
        MODBUS => {
            let (function, word) = match kind {
                Kind::Binary => (5, if on { 0xFF00 } else { 0 }),
                Kind::Analog => (6, t.raw),
            };
            let mut f = vec![0, 1, 0, 0, 0, 6, 1, function];
            f.extend(address.to_be_bytes());
            f.extend(u16::to_be_bytes(word));
            Some(vec![f])
        }
        #[cfg(feature = "proto-dnp3")]
        "dnp3-server" => {
            use crate::fd::proto::dnp3::{app, link, master, transport};
            let object = match kind {
                Kind::Binary => master::crob(address, on),
                Kind::Analog => master::ao_f32(address, number(t.value)),
            };
            let mut n = 0;
            let mut frame = |(seq, func)| {
                let whole = app::request(seq, func, &object);
                let parts = transport::segment(&whole, &mut n).into_iter();
                parts
                    .flat_map(|s| link::encode(master::MASTER_DATA, p.server.link, 1, &s))
                    .collect()
            };
            Some(
                [(0, app::func::SELECT), (1, app::func::OPERATE)]
                    .map(&mut frame)
                    .to_vec(),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_whose_time_is_up_does_not_read_the_model() {
        let ask = Ask {
            model: "no-such-model.yaml",
            inputs: false,
            rtus: &[],
            never: "1",
            length: 1.0,
            every: None,
            moments: None,
            limit: Limit {
                threads: 1,
                until: Some(Instant::now()),
            },
        };
        assert_eq!(answer(ask).unwrap_err(), SLOW);
    }

    const THOUSAND: Range = Range {
        min: 0.0,
        max: 1000.0,
    };

    fn spec(kind: Kind, min: f64, max: f64) -> WriteSpec {
        WriteSpec {
            kind,
            min,
            max,
            modes: false,
        }
    }

    #[test]
    fn the_ends_of_a_point_come_from_the_model_and_then_from_the_register() {
        let (yes, inf) = (spec(Kind::Binary, -9.0, 9.0), f64::INFINITY);
        assert_eq!(ends(Kind::Binary, None, None), [0.0, 1.0]);
        assert_eq!(ends(Kind::Analog, Some(&yes), Some(&THOUSAND)), [0.0, 1.0]);
        let s = spec(Kind::Analog, -2.0, 8.0);
        assert_eq!(ends(Kind::Analog, Some(&s), Some(&THOUSAND)), [-2.0, 8.0]);
        let s = spec(Kind::Analog, -2.0, inf);
        assert_eq!(
            ends(Kind::Analog, Some(&s), Some(&THOUSAND)),
            [-2.0, 1000.0]
        );
        let turned = Range {
            min: 50.0,
            max: -50.0,
        };
        assert_eq!(ends(Kind::Analog, None, Some(&turned)), [-50.0, 50.0]);
        let [low, high] = ends(Kind::Analog, Some(&s), None);
        assert!(low == -2.0 && high.is_nan());
    }

    #[test]
    fn a_register_takes_the_nearest_count_that_the_provider_accepts() {
        let sent = |s: Option<&WriteSpec>, r, x| carried(Kind::Analog, s, r, x);
        // 0.02 per count: 10 is at 655.35, and 656 is above the limit
        let top = spec(Kind::Analog, 0.0, 10.0);
        let r = Range {
            min: 0.0,
            max: 1000.0,
        };
        let (v, raw) = sent(Some(&top), Some(&r), 10.0);
        assert_eq!(raw, 655);
        assert_eq!(v, Value::Analog(r.unscale(655)));
        assert_eq!(sent(None, Some(&r), 10.0).1, 655);
        let low = spec(Kind::Analog, 10.0, 20.0);
        assert_eq!(
            sent(Some(&low), Some(&r), 10.0).1,
            656,
            "655 is under the limit"
        );
        let gate = spec(Kind::Binary, 0.0, 1.0);
        assert_eq!(sent(Some(&gate), Some(&r), 1.0).1, 66, "both are refused");
        assert_eq!(sent(None, None, 0.1).0, Value::Analog(f64::from(0.1f32)));
        let coil = carried(Kind::Binary, None, None, 1.0);
        assert_eq!(coil, (Value::Binary(true), 0));
    }

    #[test]
    fn broken_time_is_added_up() {
        let see = |s: &str| {
            let mut b = Broken::default();
            s.chars().enumerate().for_each(|(k, c)| b.see(k, c == 'x'));
            (b.from, b.ticks, b.parts, b.open)
        };
        assert_eq!(see("...."), (0, 0, 0, false));
        assert_eq!(see(".xx."), (1, 2, 1, false));
        assert_eq!(see("x.xx"), (0, 3, 2, true));
    }

    #[test]
    fn parallel_work_keeps_its_order() {
        assert_eq!(
            parallel(4, 1000, |i| i * 2),
            (0..1000).map(|i| i * 2).collect::<Vec<_>>()
        );
        assert!(parallel(4, 0, |i| i).is_empty());
    }

    #[test]
    fn modbus_frames_are_function_5_and_6() {
        let point = |kind| Point {
            rtu: 0,
            label: String::new(),
            server: Server {
                element: MODBUS.into(),
                link: 0,
                port: None,
                points: vec![],
                ranges: Default::default(),
            },
            host: None,
            at: (kind, true, 40000),
            tag: String::new(),
            to: None,
            tries: vec![],
        };
        let one = |value, raw| Try {
            want: 1.0,
            value,
            raw,
            refused: false,
        };
        let sent = |kind, t| frames(&point(kind), &t).unwrap().concat();
        assert_eq!(
            sent(Kind::Binary, one(Value::Binary(true), 0)),
            [0, 1, 0, 0, 0, 6, 1, 5, 0x9C, 0x40, 0xFF, 0]
        );
        assert_eq!(
            sent(Kind::Binary, one(Value::Binary(false), 0))[10..],
            [0, 0]
        );
        assert_eq!(
            sent(Kind::Analog, one(Value::Analog(1.0), 0x0142)),
            [0, 1, 0, 0, 0, 6, 1, 6, 0x9C, 0x40, 1, 0x42]
        );
    }
}
