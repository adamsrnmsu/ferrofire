//! `ferrofire run` as a HELICS federate (docs/helics.md). This module is safe code: the `helics:` section of a
//! model, its validation against the model, the `Federate` trait and the grant loop. The libhelics calls live in
//! `ffi` (feature `helics`), behind the trait, so every branch here is tested with a scripted fake federate.

#[cfg(feature = "helics")]
pub mod ffi;

use crate::hint::{did_you_mean, show};
use crate::model::{Kind, Model, Value, WriteSpec};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A grant at or past this is HELICS saying the federation is over (`HELICS_TIME_MAXTIME` is 9223372036.85).
const END_OF_TIME: f64 = 9.0e9;

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pace {
    /// Step as fast as grants arrive.
    #[default]
    Lockstep,
    /// Also hold each grant to the wall clock.
    Wall,
}

/// One `subscribe:` entry: a peer's publication key feeds a model input.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubDef {
    pub key: String,
    pub tag: String,
}

/// One `publish:` entry: a model tag is published under a global key.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PubDef {
    pub tag: String,
    pub key: String,
}

/// The `helics:` section of a `model.yaml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelicsDef {
    pub name: Option<String>,
    /// Default `zmq`; not allowed with `config:`.
    pub core: Option<String>,
    pub broker: Option<String>,
    pub period: Option<f64>,
    #[serde(default)]
    pub pace: Pace,
    pub library: Option<String>,
    /// A HELICS JSON or TOML config (relative to the model file): the federate is created from it and owns name, core, broker,
    /// period and the interfaces; `subscribe`, `publish` and `commands` only map its keys to model tags.
    pub config: Option<String>,
    #[serde(default)]
    pub subscribe: Vec<SubDef>,
    #[serde(default)]
    pub publish: Vec<PubDef>,
    /// Endpoints (of the config) whose messages are `point:value,...` writes, judged like a REP `WRITE=`.
    #[serde(default)]
    pub commands: Vec<String>,
}

/// Writes to model inputs: tag and value.
pub type Writes = Vec<(String, Value)>;

/// A subscription resolved against the model: the write it makes is judged by `spec` like a REP write.
#[derive(Debug, Clone, PartialEq)]
pub struct Sub {
    pub key: String,
    pub tag: String,
    pub spec: WriteSpec,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pub {
    pub key: String,
    pub tag: String,
    pub kind: Kind,
}

/// How the federate is made.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Register the `subscribe`/`publish` keys ourselves (a value federate).
    Registered,
    /// Create it from a HELICS config; `name` is the `--helics-name` override.
    Config {
        path: std::path::PathBuf,
        name: Option<String>,
    },
}

/// A `HelicsDef` checked against its model.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub name: String,
    pub core: String,
    pub broker: Option<String>,
    pub library: Option<String>,
    /// Seconds of federate time per grant, and the model steps that make up one.
    pub period: f64,
    pub steps: usize,
    pub pace: Pace,
    pub subs: Vec<Sub>,
    pub pubs: Vec<Pub>,
    pub source: Source,
    /// Endpoint names whose messages are writes (`Federate::recv` index = position here).
    pub commands: Vec<String>,
}

/// `period` as a whole number of model steps of `dt` (default one), or why it is not.
fn steps_of(period: Option<f64>, dt: f64) -> Result<(f64, usize), String> {
    let period = period.unwrap_or(dt);
    let steps = (period / dt).round();
    if !(period > 0.0 && steps >= 1.0 && (steps * dt - period).abs() <= 1e-9 * period) {
        return Err(format!(
            "helics: period {period} must be a positive multiple of dt {dt}"
        ));
    }
    Ok((period, steps as usize))
}

fn unknown_tag<'a>(what: &str, tag: &str, known: impl Iterator<Item = &'a str>) -> String {
    let hint = did_you_mean(tag, known);
    format!("helics: {what} tag '{}' is unknown{hint}", show(tag))
}

fn resolve_sub(model: &Model, d: &SubDef) -> Result<Sub, String> {
    let Some(spec) = model.write_spec(&d.tag) else {
        return Err(unknown_tag("subscribe", &d.tag, model.input_tags()));
    };
    if !model.writable(&d.tag) {
        return Err(format!(
            "helics: subscribe tag '{}' is not writable (only inputs and writable power tags take a subscription)",
            show(&d.tag)
        ));
    }
    Ok(Sub {
        key: d.key.clone(),
        tag: d.tag.clone(),
        spec,
    })
}

fn resolve_pub(model: &Model, d: &PubDef) -> Result<Pub, String> {
    let (_, kind) = model
        .tags()
        .find(|(t, _)| *t == d.tag)
        .ok_or_else(|| unknown_tag("publish", &d.tag, model.tags().map(|(t, _)| t)))?;
    Ok(Pub {
        key: d.key.clone(),
        tag: d.tag.clone(),
        kind,
    })
}

impl HelicsDef {
    /// Check the section against `model`. `default_name` is the federate name when the section gives none.
    pub fn plan(&self, model: &Model, default_name: &str) -> Result<Plan, String> {
        let source = self.source()?;
        // with `config:` there is no YAML period; the engine reads the real one from the federate
        let (period, steps) = steps_of(self.period, model.dt)?;
        Ok(Plan {
            name: self.name.clone().unwrap_or_else(|| default_name.into()),
            core: self.core.clone().unwrap_or_else(|| "zmq".into()),
            broker: self.broker.clone(),
            library: self.library.clone(),
            period,
            steps,
            pace: self.pace,
            subs: self
                .subscribe
                .iter()
                .map(|d| resolve_sub(model, d))
                .collect::<Result<_, _>>()?,
            pubs: self
                .publish
                .iter()
                .map(|d| resolve_pub(model, d))
                .collect::<Result<_, _>>()?,
            source,
            commands: self.commands.clone(),
        })
    }

    /// `config:` and what may go with it.
    fn source(&self) -> Result<Source, String> {
        let Some(config) = &self.config else {
            return if self.commands.is_empty() {
                Ok(Source::Registered)
            } else {
                Err(
                    "helics: commands: needs config: (the endpoints come from the HELICS config)"
                        .into(),
                )
            };
        };
        let set = [
            ("name", self.name.is_some()),
            ("core", self.core.is_some()),
            ("broker", self.broker.is_some()),
            ("period", self.period.is_some()),
        ];
        if let Some((what, _)) = set.iter().find(|(_, set)| *set) {
            return Err(format!(
                "helics: `{what}` cannot be given with config:; set it in the HELICS config"
            ));
        }
        if self.pace == Pace::Wall {
            return Err("helics: pace: wall cannot be used with config:; use `real_time` in the HELICS JSON".into());
        }
        Ok(Source::Config {
            path: config.into(),
            name: None,
        })
    }
}

/// `ferrofire run` flags that override the section.
#[derive(Debug, Default, clap::Args)]
pub struct Cli {
    /// HELICS broker address (overrides `helics: broker:`), e.g. tcp://broker:23404
    #[arg(long = "helics-broker", value_name = "ADDR")]
    pub broker: Option<String>,
    /// Federate name (overrides `helics: name:`; default: the model file's name)
    #[arg(long = "helics-name", value_name = "NAME")]
    pub name: Option<String>,
    /// libhelics.so to load (overrides `helics: library:` and $FERROFIRE_HELICS_LIB)
    #[arg(long = "helics-lib", value_name = "PATH")]
    pub lib: Option<String>,
}

/// The federate this run joins: the model's `helics:` section with the flags applied, or None for a plain run.
pub fn plan_for(model: &Model, cli: &Cli, path: Option<&str>) -> Result<Option<Plan>, String> {
    let Some(def) = &model.helics else {
        let given = cli.broker.is_some() || cli.name.is_some() || cli.lib.is_some();
        return if given {
            Err("--helics-* flags need a helics: section in the model".into())
        } else {
            Ok(None)
        };
    };
    let stem = path
        .and_then(|p| std::path::Path::new(p).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("ferrofire");
    // the section is checked as written; the flags apply to the plan (`--helics-name` is not a YAML `name:`)
    let mut plan = def.plan(model, stem)?;
    plan.broker = cli.broker.clone().or(plan.broker);
    plan.library = cli.lib.clone().or(plan.library);
    if let Some(n) = &cli.name {
        plan.name = n.clone();
    }
    if let Source::Config { path: cfg, name } = &mut plan.source {
        *name = cli.name.clone();
        if let Some(dir) = path.and_then(|p| std::path::Path::new(p).parent()) {
            *cfg = dir.join(&*cfg); // an absolute config path replaces the directory
        }
        std::fs::File::open(&*cfg)
            .map_err(|e| format!("helics: cannot read config {}: {e}", cfg.display()))?;
    }
    Ok(Some(plan))
}

/// The engine of `ferrofire run`: the plain real-time one, or, for a model with a `helics:` section, the grant loop.
pub fn run_engine(
    cli: &Cli,
    path: Option<&str>,
    model: &mut Model,
    sh: &std::sync::Mutex<crate::bennu::Shared>,
    targets: &[crate::bennu::Target],
    every: u64,
) -> Result<(), String> {
    let ran = match plan_for(model, cli, path) {
        Ok(None) => {
            crate::bennu::engine(model, sh, targets, every);
            Ok(())
        }
        Ok(Some(plan)) => {
            crate::rewind::no_desk("the plant is a HELICS federate: the whole federation would stop with it, and its time cannot go back");
            engine(model, sh, targets, every, &plan)
        }
        Err(e) => Err(e),
    };
    if ran.is_err() {
        // the REP thread `run` joins afterwards only ends on a stop
        crate::bennu::STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    ran
}

/// The grant loop over libhelics, ticking and publishing like the plain engine.
#[cfg(feature = "helics")]
fn engine(
    model: &mut Model,
    sh: &std::sync::Mutex<crate::bennu::Shared>,
    targets: &[crate::bennu::Target],
    every: u64,
    plan: &Plan,
) -> Result<(), String> {
    use std::sync::atomic::Ordering::SeqCst;
    fn stopped() -> bool {
        crate::bennu::STOP.load(SeqCst)
    }
    let lib = ffi::Lib::open(plan.library.as_deref())?;
    let (mut fed, plan): (Box<dyn Federate>, Plan) = match &plan.source {
        Source::Registered => (
            Box::new(ffi::Fed::from_plan(&lib, plan, stopped)?),
            plan.clone(),
        ),
        Source::Config { path, name } => config_fed(&lib, plan, path, name.as_deref(), model.dt)?,
    };
    let plan = &plan;
    let how = match &plan.source {
        Source::Registered => format!("federate {} ({} core)", plan.name, plan.core),
        Source::Config { path, .. } => format!("federate from {}", path.display()),
    };
    println!(
        "Info: helics {}: {how}, period {}s, {} subscriptions, {} publications, {} command endpoints",
        lib.version(),
        plan.period,
        plan.subs.len(),
        plan.pubs.len(),
        plan.commands.len()
    );
    let (mut snap, mut k) = (vec![], 0u64);
    let mut tick = |m: &mut Model, writes: Vec<(String, Value)>| {
        let started = std::time::Instant::now();
        crate::hint::lock(sh).queue.extend(writes);
        crate::bennu::tick_and_publish(m, sh, targets, &mut snap, k, every);
        // the broker paces a federate, so there is no wall-clock due time to lag behind: lag stays 0
        crate::bennu::record_health(m, started, std::time::Duration::ZERO);
        k += 1;
    };
    run_federate(model, plan, &mut *fed, &stopped, &mut tick)
}

/// A federate from the plan's HELICS config (a private copy with the flags applied, removed as soon as it is read), its period
/// read back (a positive multiple of `dt`), and the plan's keys and endpoints found among its interfaces.
#[cfg(feature = "helics")]
fn config_fed(
    lib: &std::sync::Arc<ffi::Lib>,
    plan: &Plan,
    path: &std::path::Path,
    name: Option<&str>,
    dt: f64,
) -> Result<(Box<dyn Federate>, Plan), String> {
    let copy = patched_config(path, name, plan.broker.as_deref())?;
    let stop = Box::new(|| crate::bennu::STOP.load(std::sync::atomic::Ordering::SeqCst));
    // realtime comes from the JSON (`real_time`), never from here
    let made = ffi::Fed::from_config(lib, &copy, false, Some(dt), stop);
    let _ = std::fs::remove_file(&copy);
    let fed = made?;
    let (period, steps) = steps_of(Some(fed.period()?), dt)?;
    let w = wire(plan, &fed.subs(), &fed.pubs(), &fed.endpoints())?;
    let plan = Plan {
        period,
        steps,
        ..plan.clone()
    };
    Ok((Box::new(Mapped { inner: fed, w }), plan))
}

/// Unreachable in practice (a model with a `helics:` section does not load without the feature).
#[cfg(not(feature = "helics"))]
fn engine(
    _: &mut Model,
    _: &std::sync::Mutex<crate::bennu::Shared>,
    _: &[crate::bennu::Target],
    _: u64,
    _: &Plan,
) -> Result<(), String> {
    Err("this build has no `helics` feature".into())
}

/// Set when a stop request cut a blocked HELICS call short: libhelics then cannot be shut down cleanly.
static ABANDONED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Last thing `ferrofire run` does: when a federate was abandoned mid-call, libhelics' exit handlers wait for it forever,
/// so leave without them (everything ferrofire owns is already stopped and flushed).
pub fn finish() {
    if ABANDONED.load(std::sync::atomic::Ordering::SeqCst) {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        crate::sys::exit_now(0);
    }
}

/// The calls the grant loop makes on a federate; `ffi::Fed` is the libhelics one. `i` indexes `Plan::subs` / `Plan::pubs`.
pub trait Federate {
    fn enter_exec(&mut self) -> Result<(), String>;
    /// The subscription's value when it changed since the last read.
    fn read(&mut self, i: usize) -> Result<Option<Value>, String>;
    fn publish(&mut self, i: usize, v: Value) -> Result<(), String>;
    /// Block until `t` is granted; `None` when the wait was cut short by a stop request.
    fn request_time(&mut self, t: f64) -> Result<Option<f64>, String>;
    /// One message waiting at endpoint `i`, taken (read once); `None` when there is none.
    fn recv(&mut self, i: usize) -> Result<Option<Vec<u8>>, String>;
    /// Send `data` from endpoint `i` to its default or target destination.
    fn send(&mut self, i: usize, data: &[u8]) -> Result<(), String>;
    fn finalize(&mut self);
}

/// `text` (a JSON object) with `name` and the broker address set.
fn override_json(text: &str, name: Option<&str>, broker: Option<&str>) -> Result<String, String> {
    let mut v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("not plain JSON: {e}"))?;
    let o = v.as_object_mut().ok_or("not a JSON object")?;
    if let Some(n) = name {
        o.insert("name".into(), n.into());
    }
    if let Some(b) = broker {
        // keep the file's other core options; any broker address it already had is replaced
        let kept: Vec<&str> = o
            .get("core_init_string")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .split_whitespace()
            .filter(|t| !t.starts_with("--broker_address"))
            .collect();
        let init = [kept.join(" "), format!("--broker_address={b}")]
            .join(" ")
            .trim()
            .to_string();
        o.insert("core_init_string".into(), init.into());
    }
    Ok(v.to_string())
}

/// A private copy of the HELICS JSON config `path` with `name` and the broker (`core_init_string`: `--broker_address=...`;
/// `federate_init_string` did not reach the core in HELICS 3.6.1, a federate with a non-default broker port failed to connect)
/// replaced, for the `--helics-name` and `--helics-broker` flags (`helicsCreateCombinationFederateFromConfig` takes only a file).
/// A new 0600 file, never overwriting; the caller removes it right after the create call. TOML cannot be patched: an
/// override with one is an error. With neither override the copy is byte for byte.
pub fn patched_config(
    path: &std::path::Path,
    name: Option<&str>,
    broker: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("json");
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("helics: cannot read {}: {e}", path.display()))?;
    let out = if name.is_none() && broker.is_none() {
        text
    } else if ext.eq_ignore_ascii_case("toml") {
        return Err(format!(
            "helics: --helics-name/--helics-broker need a JSON config; {} is TOML",
            path.display()
        ));
    } else {
        override_json(&text, name, broker)
            .map_err(|e| format!("helics: {}: {e}", path.display()))?
    };
    let copy = std::env::temp_dir().join(format!(
        "ff-helics-{}-{}.{ext}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&copy)
        .and_then(|mut f| f.write_all(out.as_bytes()))
        .map_err(|e| {
            let _ = std::fs::remove_file(&copy); // no partial copy left behind
            format!("helics: cannot write {}: {e}", copy.display())
        })?;
    Ok(copy)
}

/// Where the plan's keys and endpoints sit in a federate made from a config: `subs[i]` is the federate's subscription for
/// `plan.subs[i]`, likewise `pubs` and `cmds` (for `plan.commands`).
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
#[derive(Debug, PartialEq)]
pub struct Wiring {
    pub subs: Vec<usize>,
    pub pubs: Vec<usize>,
    pub cmds: Vec<usize>,
}

/// Position of `key` among `names`: an exact match, else one whose part after the federate name (`fed/local`) is `key`.
pub(crate) fn find_name<'a>(
    key: &str,
    names: impl Iterator<Item = &'a str> + Clone,
) -> Option<usize> {
    names.clone().position(|n| n == key).or_else(|| {
        names
            .clone()
            .position(|n| n.split_once('/').is_some_and(|(_, l)| l == key))
    })
}

/// Find every subscribe/publish key and command endpoint of `plan` among the federate's interfaces, with the kinds agreeing.
/// Errors name the key, before the federate enters executing mode.
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
pub fn wire(
    plan: &Plan,
    subs: &[(String, Kind)],
    pubs: &[(String, Kind)],
    endpoints: &[String],
) -> Result<Wiring, String> {
    let missing = |what: &str, key: &str, names: &mut dyn Iterator<Item = &str>, in_what: &str| {
        let hint = did_you_mean(key, names);
        format!(
            "helics: {what} '{}' is not {in_what} in the HELICS config{hint}",
            show(key)
        )
    };
    let resolve = |what: &str, key: &str, kind: Kind, have: &[(String, Kind)], in_what: &str| {
        let i = find_name(key, have.iter().map(|h| h.0.as_str()))
            .ok_or_else(|| missing(what, key, &mut have.iter().map(|h| h.0.as_str()), in_what))?;
        if have[i].1 != kind {
            return Err(format!(
                "helics: {what} '{}' is {:?} in the HELICS config but the model tag is {kind:?}",
                show(key),
                have[i].1
            ));
        }
        Ok(i)
    };
    Ok(Wiring {
        subs: (plan.subs.iter())
            .map(|s| resolve("subscribe key", &s.key, s.spec.kind, subs, "a subscription"))
            .collect::<Result<_, _>>()?,
        pubs: (plan.pubs.iter())
            .map(|p| resolve("publish key", &p.key, p.kind, pubs, "a publication"))
            .collect::<Result<_, _>>()?,
        cmds: (plan.commands.iter())
            .map(|c| {
                find_name(c, endpoints.iter().map(String::as_str)).ok_or_else(|| {
                    missing(
                        "commands endpoint",
                        c,
                        &mut endpoints.iter().map(String::as_str),
                        "an endpoint",
                    )
                })
            })
            .collect::<Result<_, _>>()?,
    })
}

/// A federate whose interfaces are in the config's order, seen through the plan's indices.
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
pub struct Mapped<F> {
    pub inner: F,
    pub w: Wiring,
}

impl<F: Federate> Federate for Mapped<F> {
    fn enter_exec(&mut self) -> Result<(), String> {
        self.inner.enter_exec()
    }
    fn read(&mut self, i: usize) -> Result<Option<Value>, String> {
        self.inner.read(self.w.subs[i])
    }
    fn publish(&mut self, i: usize, v: Value) -> Result<(), String> {
        self.inner.publish(self.w.pubs[i], v)
    }
    fn request_time(&mut self, t: f64) -> Result<Option<f64>, String> {
        self.inner.request_time(t)
    }
    fn recv(&mut self, i: usize) -> Result<Option<Vec<u8>>, String> {
        self.inner.recv(self.w.cmds[i])
    }
    fn send(&mut self, i: usize, data: &[u8]) -> Result<(), String> {
        self.inner.send(self.w.cmds[i], data)
    }
    fn finalize(&mut self) {
        self.inner.finalize()
    }
}

/// The scripted federate the HELICS tests share (this module's and `fd::helics`').
#[cfg(test)]
pub(crate) mod fake {
    use super::{Federate, Value};
    use std::collections::VecDeque;

    /// Scripted peer: `incoming[g][i]` is what subscription `i` shows after grant `g`; `inbox[i]` queues the messages endpoint
    /// `i` will hand out; records publishes, sends and requests.
    #[derive(Default)]
    pub struct Fake {
        pub incoming: Vec<Vec<Option<Value>>>,
        pub inbox: Vec<VecDeque<Vec<u8>>>,
        pub granted: usize,
        pub published: Vec<(usize, Value)>,
        pub sent: Vec<(usize, Vec<u8>)>,
        pub requests: Vec<f64>,
        pub finalized: bool,
        pub end_after: Option<usize>,
        pub fail_publish: bool,
    }

    impl Federate for Fake {
        fn enter_exec(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn read(&mut self, i: usize) -> Result<Option<Value>, String> {
            Ok(self.incoming.get(self.granted).and_then(|r| r[i]))
        }
        fn publish(&mut self, i: usize, v: Value) -> Result<(), String> {
            if self.fail_publish {
                return Err("boom".into());
            }
            self.published.push((i, v));
            Ok(())
        }
        fn request_time(&mut self, t: f64) -> Result<Option<f64>, String> {
            self.requests.push(t);
            self.granted += 1;
            Ok(Some(if self.end_after == Some(self.granted) {
                9.2e9
            } else {
                t
            }))
        }
        fn recv(&mut self, i: usize) -> Result<Option<Vec<u8>>, String> {
            Ok(self.inbox.get_mut(i).and_then(VecDeque::pop_front))
        }
        fn send(&mut self, i: usize, data: &[u8]) -> Result<(), String> {
            self.sent.push((i, data.to_vec()));
            Ok(())
        }
        fn finalize(&mut self) {
            self.finalized = true;
        }
    }
}

/// A command warning repeats after this long.
const CMD_WARN_EVERY: Duration = Duration::from_secs(10);
/// Most (endpoint, reason) pairs remembered; past it the table starts over (reasons carry the peer's text, so they are unbounded).
const CMD_WARN_CAP: usize = 256;

/// What the loop reads from the peers: which refusals were already warned about, and the model's write rules.
pub struct Intake {
    /// Subscriptions warned about (once each).
    subs: HashSet<usize>,
    /// (command endpoint, reason) -> when it was last warned about.
    cmds: HashMap<(usize, String), Instant>,
    meta: crate::bennu::Meta,
}

impl Intake {
    pub fn new(model: &Model) -> Intake {
        Intake {
            subs: HashSet::new(),
            cmds: HashMap::new(),
            meta: crate::bennu::Meta::of(model),
        }
    }

    /// True when a refusal of a message at command endpoint `i` for `reason` should be warned about at `now`.
    fn warn_cmd(&mut self, i: usize, reason: &str, now: Instant) -> bool {
        if self.cmds.len() >= CMD_WARN_CAP {
            self.cmds.clear();
        }
        let last = self.cmds.get(&(i, reason.to_string()));
        if last.is_some_and(|t| now.saturating_duration_since(*t) < CMD_WARN_EVERY) {
            return false;
        }
        self.cmds.insert((i, reason.to_string()), now);
        true
    }
}

/// A command message judged like a REP `WRITE=` body: all of its points apply, or none. A message that opens with `[` is the
/// JSON list form, any other is `point:value,point:value`.
fn judge(meta: &crate::bennu::Meta, msg: &[u8]) -> Result<Writes, String> {
    if msg.len() > crate::bennu::MAX_REQUEST {
        return Err(format!(
            "message too large ({} bytes, limit {})",
            msg.len(),
            crate::bennu::MAX_REQUEST
        ));
    }
    let text = std::str::from_utf8(msg).map_err(|_| "message is not UTF-8".to_string())?;
    let text = text.trim_end_matches('\0');
    let checked = match text.trim_start().starts_with('[') {
        true => crate::bennu::check_write_json(meta, text),
        false => crate::bennu::check_write_text(meta, text),
    };
    checked.map_err(|e| e.msg)
}

/// What the peers sent since the last grant, as writes the model would accept: subscription values that changed (a refused one
/// is warned about once per subscription), then each command message in arrival order.
fn collect_writes(
    plan: &Plan,
    fed: &mut dyn Federate,
    intake: &mut Intake,
) -> Result<Writes, String> {
    let mut writes = vec![];
    for (i, s) in plan.subs.iter().enumerate() {
        let Some(v) = fed.read(i)? else { continue };
        match s.spec.check(&s.tag, v) {
            Ok(()) => writes.push((s.tag.clone(), v)),
            Err(e) if intake.subs.insert(i) => println!("Warn: helics {}: {e}", s.key),
            Err(_) => {}
        }
    }
    collect_commands(plan, fed, intake, &mut writes)?;
    Ok(writes)
}

/// Drain every command endpoint into `writes`; a refused message is dropped whole, with a rate-limited warning per endpoint
/// and reason.
fn collect_commands(
    plan: &Plan,
    fed: &mut dyn Federate,
    intake: &mut Intake,
    writes: &mut Writes,
) -> Result<(), String> {
    for (i, endpoint) in plan.commands.iter().enumerate() {
        while let Some(msg) = fed.recv(i)? {
            match judge(&intake.meta, &msg) {
                Ok(w) => writes.extend(w),
                Err(e) if intake.warn_cmd(i, &e, Instant::now()) => {
                    println!("Warn: helics {endpoint}: refused a message: {e}")
                }
                Err(_) => {}
            }
        }
    }
    Ok(())
}

fn publish_state(plan: &Plan, model: &Model, fed: &mut dyn Federate) -> Result<(), String> {
    for (i, p) in plan.pubs.iter().enumerate() {
        if let Some(v) = model.get(&p.tag) {
            fed.publish(i, model.held_value(&p.tag, v))?;
        }
    }
    Ok(())
}

/// One grant per iteration: read what the peers published, publish the state at this instant, step the model
/// `plan.steps` times (`tick` also applies the writes, REP ones first so these win), then block until the next grant.
/// Ends on `stop`, on the federation finishing, or on a HELICS error; the federate is finalized either way.
pub fn run_federate(
    model: &mut Model,
    plan: &Plan,
    fed: &mut dyn Federate,
    stop: &dyn Fn() -> bool,
    tick: &mut dyn FnMut(&mut Model, Writes),
) -> Result<(), String> {
    let res = grants(model, plan, fed, stop, tick);
    fed.finalize();
    res
}

fn grants(
    model: &mut Model,
    plan: &Plan,
    fed: &mut dyn Federate,
    stop: &dyn Fn() -> bool,
    tick: &mut dyn FnMut(&mut Model, Writes),
) -> Result<(), String> {
    fed.enter_exec()?;
    let (t0, mut intake, mut grant) = (Instant::now(), Intake::new(model), 0u64);
    while !stop() {
        let writes = collect_writes(plan, fed, &mut intake)?;
        publish_state(plan, model, fed)?;
        tick(model, writes);
        for _ in 1..plan.steps {
            tick(model, vec![]);
        }
        grant += 1;
        if !next_grant(plan, fed, grant, t0)? {
            break;
        }
    }
    Ok(())
}

/// Block until grant number `grant` (and, with `pace: wall`, its wall-clock time since `t0`). False when the run is over:
/// a stop request cut the wait short, or the federation finished.
fn next_grant(
    plan: &Plan,
    fed: &mut dyn Federate,
    grant: u64,
    t0: Instant,
) -> Result<bool, String> {
    let target = grant as f64 * plan.period;
    match fed.request_time(target)? {
        Some(g) if g < END_OF_TIME => {}
        _ => return Ok(false),
    }
    if plan.pace == Pace::Wall {
        let due = t0 + Duration::from_secs_f64(target);
        crate::bennu::sleep_until(due, Duration::from_millis(5));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::fake::Fake;
    use super::*;
    use std::cell::RefCell;

    const MODEL: &str = "version: 1\ndt: 0.5\ninputs:\n  pump.run: {type: binary, default: false}\n  valve.open: {type: analog, default: 0.5, min: 0, max: 1}\nstates:\n  tank.level: {ode: 'valve.open - 0.25', init: 1.0, min: 0, max: 10}\noutputs:\n  tank.level: {type: analog}\n";

    fn model_with(helics: &str) -> Result<Model, String> {
        Model::load(&format!("{MODEL}helics:\n{helics}"))
    }

    const FULL: &str = "  name: tank\n  period: 1.0\n  subscribe:\n    - {key: ctl/valve, tag: valve.open}\n    - {key: ctl/run, tag: pump.run}\n  publish:\n    - {tag: tank.level, key: tank/level}\n";

    #[test]
    fn config_resolves_against_the_model() {
        let m = model_with(FULL).unwrap();
        let p = m.helics.as_ref().unwrap().plan(&m, "x").unwrap();
        assert_eq!(
            (p.name.as_str(), p.core.as_str(), p.steps, p.period),
            ("tank", "zmq", 2, 1.0)
        );
        assert_eq!(p.subs[0].spec.kind, Kind::Analog);
        assert_eq!(p.subs[1].spec.kind, Kind::Binary);
        assert_eq!(p.pubs[0].kind, Kind::Analog);
        assert_eq!(p.pace, Pace::Lockstep);
        // no name: the caller's default; no period: one step
        let m = model_with("  publish: [{tag: tank.level, key: k}]\n").unwrap();
        let p = m.helics.as_ref().unwrap().plan(&m, "stem").unwrap();
        assert_eq!((p.name.as_str(), p.steps, p.period), ("stem", 1, 0.5));
    }

    #[test]
    fn config_errors_name_the_problem() {
        let err = |h: &str| model_with(h).err().unwrap();
        assert!(
            err("  subscribe: [{key: k, tag: valve.opn}]\n").contains("did you mean `valve.open`")
        );
        assert!(err("  subscribe: [{key: k, tag: tank.level}]\n").contains("not writable"));
        assert!(err("  publish: [{tag: tank.lvl, key: k}]\n")
            .contains("publish tag 'tank.lvl' is unknown"));
        assert!(err("  period: 0.7\n").contains("multiple of dt"));
        assert!(err("  period: 0.25\n").contains("multiple of dt"));
        assert!(err("  bogus: 1\n").contains("unknown field"));
        assert!(err("  core: [1]\n").contains("model:"));
    }

    #[test]
    fn cli_flags_override_the_section() {
        let m = model_with(FULL).unwrap();
        let cli = Cli {
            broker: Some("tcp://b:1".into()),
            name: Some("n".into()),
            lib: Some("/x.so".into()),
        };
        let p = plan_for(&m, &cli, Some("d/tank.yaml")).unwrap().unwrap();
        assert_eq!(
            (p.name.as_str(), p.broker.as_deref(), p.library.as_deref()),
            ("n", Some("tcp://b:1"), Some("/x.so"))
        );
        let m = model_with("  publish: [{tag: tank.level, key: k}]\n").unwrap();
        let p = plan_for(&m, &Cli::default(), Some("d/tank.yaml"))
            .unwrap()
            .unwrap();
        assert_eq!((p.name.as_str(), p.broker), ("tank", None));
        // a plain model: no plan, and flags without a section are an error
        let plain = Model::load(MODEL).unwrap();
        assert_eq!(plan_for(&plain, &Cli::default(), None), Ok(None));
        assert!(plan_for(&plain, &cli, None)
            .unwrap_err()
            .contains("need a helics: section"));
    }

    #[test]
    fn steps_of_accepts_exact_multiples_only() {
        assert_eq!(steps_of(None, 0.1), Ok((0.1, 1)));
        assert_eq!(steps_of(Some(0.3), 0.1), Ok((0.3, 3))); // 0.3 / 0.1 is not exactly 3
        assert!(steps_of(Some(-1.0), 0.1).is_err());
        assert!(steps_of(Some(f64::NAN), 0.1).is_err());
    }

    #[test]
    fn fake_delivers_each_message_once() {
        let mut f = Fake {
            inbox: vec![
                [b"a:1".to_vec(), b"b:2".to_vec()].into(),
                Default::default(),
            ],
            ..Fake::default()
        };
        assert_eq!(f.recv(0), Ok(Some(b"a:1".to_vec())));
        assert_eq!(f.recv(0), Ok(Some(b"b:2".to_vec())));
        assert_eq!(f.recv(0), Ok(None));
        assert_eq!(f.recv(1), Ok(None));
        assert_eq!(f.recv(5), Ok(None));
        f.send(1, b"x:1").unwrap();
        assert_eq!(f.sent, vec![(1, b"x:1".to_vec())]);
    }

    fn scratch(tag: &str, ext: &str, body: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ff-pc-{}-{tag}.{ext}", std::process::id()));
        std::fs::write(&p, body).unwrap();
        p
    }

    fn json_of(p: &std::path::Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn patched_config_replaces_name_and_broker_and_keeps_the_rest() {
        let src = scratch(
            "a",
            "json",
            r#"{"name":"old","period":0.1,"core_init_string":"--x --broker_address=old","endpoints":[{"name":"e"}]}"#,
        );
        let out = patched_config(&src, Some("rtu7"), Some("tcp://b:1")).unwrap();
        let v = json_of(&out);
        assert_eq!(v["name"], "rtu7");
        assert_eq!(v["core_init_string"], "--x --broker_address=tcp://b:1");
        assert_eq!(v["period"], 0.1);
        assert_eq!(v["endpoints"][0]["name"], "e");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // only the name: the broker setting stays
        let out2 = patched_config(&src, Some("n"), None).unwrap();
        let v = json_of(&out2);
        assert_eq!(
            (v["name"].as_str(), v["core_init_string"].as_str()),
            (Some("n"), Some("--x --broker_address=old"))
        );
        // only the broker: the name stays
        let out3 = patched_config(&src, None, Some("b")).unwrap();
        let v = json_of(&out3);
        assert_eq!(
            (v["name"].as_str(), v["core_init_string"].as_str()),
            (Some("old"), Some("--x --broker_address=b"))
        );
        // no override: a byte-for-byte copy at a new path; every copy is its own file
        let same = patched_config(&src, None, None).unwrap();
        assert_eq!(std::fs::read(&same).unwrap(), std::fs::read(&src).unwrap());
        assert!(out != out2 && out2 != out3 && out3 != same && same != src);
        for p in [src, out, out2, out3, same] {
            std::fs::remove_file(p).unwrap();
        }
    }

    #[test]
    fn patched_config_rejects_toml_and_bad_json() {
        let t = scratch("t", "toml", "name = \"x\"\n");
        let e = patched_config(&t, Some("n"), None).unwrap_err();
        assert!(e.contains("TOML"), "{e}");
        // TOML untouched is fine, and keeps its extension
        let c = patched_config(&t, None, None).unwrap();
        assert_eq!(c.extension().unwrap(), "toml");
        let j = scratch("j", "json", "[1]");
        assert!(patched_config(&j, Some("n"), None)
            .unwrap_err()
            .contains("not a JSON object"));
        std::fs::write(&j, "{nope").unwrap();
        assert!(patched_config(&j, Some("n"), None)
            .unwrap_err()
            .contains("not plain JSON"));
        let gone = std::env::temp_dir().join("ff-pc-nonexistent.json");
        assert!(patched_config(&gone, None, None)
            .unwrap_err()
            .contains("cannot read"));
        for p in [t, c, j] {
            std::fs::remove_file(p).unwrap();
        }
    }

    fn drive(
        m: &mut Model,
        fed: &mut Fake,
        stop_after: usize,
    ) -> (Result<(), String>, Vec<Writes>) {
        let plan = m.helics.clone().unwrap().plan(m, "t").unwrap();
        let log = RefCell::new(vec![]);
        let n = RefCell::new(0usize);
        let res = run_federate(
            m,
            &plan,
            fed,
            &|| *n.borrow() >= stop_after,
            &mut |m: &mut Model, w: Vec<(String, Value)>| {
                *n.borrow_mut() += 1;
                m.apply_writes(&w);
                m.step(m.dt);
                log.borrow_mut().push(w);
            },
        );
        (res, log.into_inner())
    }

    #[test]
    fn loop_applies_updates_publishes_and_steps_per_grant() {
        let mut m = model_with(FULL).unwrap();
        let mut f = Fake {
            incoming: vec![
                vec![None, None],
                vec![Some(Value::Analog(1.0)), Some(Value::Binary(true))],
                vec![None, None],
            ],
            ..Fake::default()
        };
        let (res, log) = drive(&mut m, &mut f, 6); // 2 ticks per grant: 3 grants
        assert_eq!(res, Ok(()));
        assert!(f.finalized);
        assert_eq!(f.requests, vec![1.0, 2.0, 3.0]);
        assert_eq!(log.len(), 6);
        assert!(log[0].is_empty() && log[1].is_empty()); // grant 0: nothing yet; a second tick carries no writes
        assert_eq!(
            log[2],
            vec![
                ("valve.open".into(), Value::Analog(1.0)),
                ("pump.run".into(), Value::Binary(true))
            ]
        );
        assert!(log[3].is_empty());
        // published at t = 0 (level 1.0) and t = 1 (two steps of 0.5 s at 0.25 /s)
        let levels: Vec<_> = f.published.iter().map(|(_, v)| *v).collect();
        assert_eq!(levels[0], Value::Analog(1.0));
        assert_eq!(levels[1], Value::Analog(1.25));
        assert_eq!(m.time, 3.0);
    }

    #[test]
    fn out_of_limit_value_is_dropped_and_warned_once() {
        let mut m = model_with(FULL).unwrap();
        let bad = vec![Some(Value::Analog(7.0)), None];
        let mut f = Fake {
            incoming: vec![bad.clone(), bad],
            ..Fake::default()
        };
        let (_, log) = drive(&mut m, &mut f, 4);
        assert!(log.iter().all(|w| w.is_empty()));
        let plan = m.helics.clone().unwrap().plan(&m, "t").unwrap();
        let mut intake = Intake::new(&m);
        f.granted = 0;
        assert!(collect_writes(&plan, &mut f, &mut intake)
            .unwrap()
            .is_empty());
        assert_eq!(intake.subs.len(), 1);
    }

    #[test]
    fn federation_end_and_errors_finalize() {
        let mut m = model_with(FULL).unwrap();
        let mut f = Fake {
            end_after: Some(2),
            ..Fake::default()
        };
        let (res, log) = drive(&mut m, &mut f, 100);
        assert_eq!((res, log.len(), f.finalized), (Ok(()), 4, true));
        let mut f = Fake {
            fail_publish: true,
            ..Fake::default()
        };
        let (res, _) = drive(&mut m, &mut f, 100);
        assert_eq!(res, Err("boom".into()));
        assert!(f.finalized);
    }

    #[test]
    fn a_publication_that_is_not_finite_sends_the_last_finite_value() {
        let mut m = Model::load("version: 1\ndt: 0.1\ninputs:\n  u: {type: analog, default: 200}\noutputs:\n  y: {type: analog, expr: 'u > 100 ? 0/0 : u'}\nhelics:\n  publish: [{tag: y, key: k}]\n").unwrap();
        let plan = m.helics.clone().unwrap().plan(&m, "t").unwrap();
        let (sh, mut snap) = (std::sync::Mutex::default(), vec![]);
        let mut f = Fake::default();
        // bad before any good value, good, bad
        for (k, u) in [200.0, 7.0, 200.0].into_iter().enumerate() {
            m.apply_writes(&[("u".to_string(), Value::Analog(u))]);
            crate::bennu::tick_and_publish(&mut m, &sh, &[], &mut snap, k as u64, 1);
            publish_state(&plan, &m, &mut f).unwrap();
        }
        let sent: Vec<_> = f.published.iter().map(|(_, v)| *v).collect();
        assert_eq!(sent, [0.0, 7.0, 7.0].map(Value::Analog));
    }

    #[test]
    fn wall_pace_holds_each_grant_to_the_clock() {
        let mut m = Model::load(&format!("{MODEL}helics:\n  pace: wall\n  period: 0.5\n  publish: [{{tag: tank.level, key: k}}]\n")).unwrap();
        let t = Instant::now();
        let _ = drive(&mut m, &mut Fake::default(), 2);
        assert!(t.elapsed() >= Duration::from_millis(990));
    }

    // ---- config mode and command endpoints -----------------------------------------------------------------------

    /// `MODEL` with its inputs also published, as the REP (which only takes published tags) needs for a write.
    fn cmd_model(helics: &str) -> Result<Model, String> {
        let outputs = "  valve.open: {type: analog}\n  pump.run: {type: binary}\n";
        Model::load(&format!("{MODEL}{outputs}helics:\n{helics}"))
    }

    const CFG: &str = "  config: tank.json\n  subscribe: [{key: ctl/valve, tag: valve.open}]\n  publish: [{tag: tank.level, key: tank/level}]\n  commands: [tank/cmd]\n";

    #[test]
    fn old_section_plans_exactly_as_before() {
        let m = model_with(FULL).unwrap();
        let p = m.helics.as_ref().unwrap().plan(&m, "x").unwrap();
        let want = Plan {
            name: "tank".into(),
            core: "zmq".into(),
            broker: None,
            library: None,
            period: 1.0,
            steps: 2,
            pace: Pace::Lockstep,
            subs: vec![
                Sub {
                    key: "ctl/valve".into(),
                    tag: "valve.open".into(),
                    spec: m.write_spec("valve.open").unwrap(),
                },
                Sub {
                    key: "ctl/run".into(),
                    tag: "pump.run".into(),
                    spec: m.write_spec("pump.run").unwrap(),
                },
            ],
            pubs: vec![Pub {
                key: "tank/level".into(),
                tag: "tank.level".into(),
                kind: Kind::Analog,
            }],
            source: Source::Registered,
            commands: vec![],
        };
        assert_eq!(p, want);
    }

    #[test]
    fn config_mode_plans_and_rejects_what_the_json_owns() {
        let m = cmd_model(CFG).unwrap();
        let p = m.helics.as_ref().unwrap().plan(&m, "stem").unwrap();
        assert_eq!(
            p.source,
            Source::Config {
                path: "tank.json".into(),
                name: None
            }
        );
        assert_eq!(
            (p.commands.as_slice(), p.steps),
            (&["tank/cmd".to_string()][..], 1)
        );
        for (key, val) in [
            ("name", "x"),
            ("core", "tcp"),
            ("broker", "tcp://b:1"),
            ("period", "0.5"),
        ] {
            let e = cmd_model(&format!("{CFG}  {key}: {val}\n")).err().unwrap();
            assert!(
                e.contains(&format!("`{key}`")) && e.contains("set it in the HELICS config"),
                "{e}"
            );
        }
        let e = cmd_model(&format!("{CFG}  pace: wall\n")).err().unwrap();
        assert!(e.contains("use `real_time` in the HELICS JSON"), "{e}");
        assert!(cmd_model(&format!("{CFG}  pace: lockstep\n")).is_ok());
    }

    #[test]
    fn commands_without_config_is_an_error() {
        let e = model_with("  commands: [tank/cmd]\n").err().unwrap();
        assert!(e.contains("commands") && e.contains("config:"), "{e}");
    }

    #[test]
    fn plan_for_resolves_the_config_and_applies_the_flags() {
        let dir = std::env::temp_dir().join(format!("ff-pf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tank.json"), "{}").unwrap();
        let file = dir.join("tank.yaml").display().to_string();
        let m = cmd_model(CFG).unwrap();
        let cli = Cli {
            broker: Some("tcp://b:1".into()),
            name: Some("n".into()),
            lib: Some("/x.so".into()),
        };
        let p = plan_for(&m, &cli, Some(&file)).unwrap().unwrap();
        assert_eq!(
            p.source,
            Source::Config {
                path: dir.join("tank.json"),
                name: Some("n".into())
            }
        );
        assert_eq!(
            (p.name.as_str(), p.broker.as_deref(), p.library.as_deref()),
            ("n", Some("tcp://b:1"), Some("/x.so"))
        );
        let p = plan_for(&m, &Cli::default(), Some(&file)).unwrap().unwrap();
        assert_eq!((p.name.as_str(), p.broker), ("tank", None));
        assert!(matches!(p.source, Source::Config { name: None, .. }));
        // an absolute config path stays as written; a missing file is named
        let abs = dir.join("tank.json").display().to_string();
        let m2 = cmd_model(&CFG.replace("tank.json", &abs)).unwrap();
        let p = plan_for(&m2, &Cli::default(), Some("/elsewhere/m.yaml"))
            .unwrap()
            .unwrap();
        assert_eq!(
            p.source,
            Source::Config {
                path: abs.into(),
                name: None
            }
        );
        std::fs::remove_file(dir.join("tank.json")).unwrap();
        let e = plan_for(&m, &Cli::default(), Some(&file)).unwrap_err();
        assert!(
            e.contains("cannot read config") && e.contains("tank.json"),
            "{e}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn kinds(v: &[(&str, Kind)]) -> Vec<(String, Kind)> {
        v.iter().map(|(s, k)| (s.to_string(), *k)).collect()
    }

    #[test]
    fn wire_matches_keys_by_full_or_local_name_in_any_order() {
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let w = wire(
            &plan,
            &kinds(&[("other", Kind::Binary), ("ctl/valve", Kind::Analog)]),
            &kinds(&[("x", Kind::Analog), ("tank/level", Kind::Analog)]),
            &names(&["tank/a", "tank/cmd"]),
        )
        .unwrap();
        assert_eq!((w.subs, w.pubs, w.cmds), (vec![1], vec![1], vec![1]));
        // local names; an exact name wins over a local one
        let w = wire(
            &plan,
            &kinds(&[("ctl/valve", Kind::Analog)]),
            &kinds(&[
                ("fed/tank/level", Kind::Analog),
                ("tank/level", Kind::Analog),
            ]),
            &names(&["tank/cmd"]),
        )
        .unwrap();
        assert_eq!(w.pubs, vec![1]);
        let plan2 = Plan {
            commands: vec!["cmd".into()],
            subs: vec![],
            pubs: vec![Pub {
                key: "level".into(),
                tag: "tank.level".into(),
                kind: Kind::Analog,
            }],
            ..plan
        };
        let w = wire(
            &plan2,
            &[],
            &kinds(&[("tank/level", Kind::Analog)]),
            &names(&["tank/cmd"]),
        )
        .unwrap();
        assert_eq!((w.pubs, w.cmds), (vec![0], vec![0]));
    }

    #[test]
    fn wire_errors_name_the_key() {
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let sub = kinds(&[("ctl/valve", Kind::Analog)]);
        let publ = kinds(&[("tank/level", Kind::Analog)]);
        let ep = names(&["tank/cmd"]);
        let e = wire(&plan, &kinds(&[("ctl/valv", Kind::Analog)]), &publ, &ep).unwrap_err();
        assert!(
            e.contains("subscribe key 'ctl/valve'") && e.contains("did you mean `ctl/valv`"),
            "{e}"
        );
        let e = wire(&plan, &kinds(&[("ctl/valve", Kind::Binary)]), &publ, &ep).unwrap_err();
        assert!(
            e.contains("subscribe key 'ctl/valve'") && e.contains("Binary") && e.contains("Analog"),
            "{e}"
        );
        let e = wire(&plan, &sub, &[], &ep).unwrap_err();
        assert!(e.contains("publish key 'tank/level'"), "{e}");
        let e = wire(&plan, &sub, &kinds(&[("tank/level", Kind::Binary)]), &ep).unwrap_err();
        assert!(
            e.contains("publish key 'tank/level'") && e.contains("Binary"),
            "{e}"
        );
        let e = wire(&plan, &sub, &publ, &names(&["tank/cmd2"])).unwrap_err();
        assert!(
            e.contains("commands endpoint 'tank/cmd'") && e.contains("did you mean `tank/cmd2`"),
            "{e}"
        );
    }

    #[test]
    fn mapped_federate_translates_indices() {
        let inner = Fake {
            incoming: vec![vec![Some(Value::Analog(1.0)), Some(Value::Analog(2.0))]],
            inbox: vec![Default::default(), [b"x:1".to_vec()].into()],
            ..Fake::default()
        };
        let mut f = Mapped {
            inner,
            w: Wiring {
                subs: vec![1],
                pubs: vec![1],
                cmds: vec![1],
            },
        };
        f.enter_exec().unwrap();
        assert_eq!(f.read(0), Ok(Some(Value::Analog(2.0))));
        f.publish(0, Value::Analog(3.0)).unwrap();
        f.send(0, b"s").unwrap();
        assert_eq!(f.recv(0), Ok(Some(b"x:1".to_vec())));
        assert_eq!(f.recv(0), Ok(None));
        assert_eq!(f.request_time(1.0), Ok(Some(1.0)));
        f.finalize();
        assert_eq!(f.inner.published, vec![(1, Value::Analog(3.0))]);
        assert_eq!(f.inner.sent, vec![(1, b"s".to_vec())]); // command 0 is the federate's endpoint 1
        assert!(f.inner.finalized);
    }

    fn cmd_fake(msgs: &[&str]) -> Fake {
        Fake {
            inbox: vec![msgs.iter().map(|s| s.as_bytes().to_vec()).collect()],
            ..Fake::default()
        }
    }

    fn pull(msgs: &[&str]) -> (Writes, Intake) {
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let mut intake = Intake::new(&m);
        let w = collect_writes(&plan, &mut cmd_fake(msgs), &mut intake).unwrap();
        (w, intake)
    }

    #[test]
    fn a_message_is_applied_as_a_write() {
        let (w, _) = pull(&["valve.open:0.75,pump.run:true"]);
        assert_eq!(
            w,
            vec![
                ("valve.open".into(), Value::Analog(0.75)),
                ("pump.run".into(), Value::Binary(true))
            ]
        );
        // a trailing NUL is tolerated, an empty message writes nothing
        let (w, i) = pull(&["valve.open:0.5\0", ""]);
        assert_eq!(w, vec![("valve.open".into(), Value::Analog(0.5))]);
        assert!(i.cmds.is_empty());
    }

    #[test]
    fn a_json_message_is_applied_as_a_write() {
        let (w, i) = pull(&[
            r#"[{"tag":"valve.open","value":0.75},{"tag":"pump.run","value":true,"ts":7}]"#,
            " [{\"tag\": \"valve.open\", \"value\": 1}]\0", // whitespace, an integer and a trailing NUL are tolerated
            "[]",                                           // an empty list writes nothing
        ]);
        assert_eq!(
            w,
            vec![
                ("valve.open".into(), Value::Analog(0.75)),
                ("pump.run".into(), Value::Binary(true)),
                ("valve.open".into(), Value::Analog(1.0))
            ]
        );
        assert!(i.cmds.is_empty());
    }

    #[test]
    fn a_refused_json_message_applies_nothing() {
        for bad in [
            r#"[{"tag":"nope.tag","value":1}]"#,      // unknown
            r#"[{"tag":"tank.level","value":1}]"#,    // read-only (a state)
            r#"[{"tag":"valve.open","value":"1"}]"#,  // a string is not a value
            r#"[{"tag":"valve.open","value":null}]"#, // what a device sends for a value with no JSON form
            r#"[{"tag":"valve.open"}]"#,              // no value
            r#"[{"tag":"valve.open","value":7}]"#,    // out of range
            r#"[{"tag":"pump.run","value":true},{"tag":"valve.open","value":7}]"#, // all or nothing
            r#"[{"value":1}]"#,                       // no tag
            r#"[{"tag":7,"value":1}]"#,               // the tag is not a string
            r#"["valve.open:1"]"#,                    // not an object
            r#"[{"tag":"valve.open","value":1}"#,     // not closed
        ] {
            let (w, i) = pull(&[bad, bad]);
            assert!(w.is_empty(), "{bad}: {w:?}");
            assert_eq!(i.cmds.len(), 1, "{bad}: warned once");
        }
    }

    #[test]
    fn messages_apply_after_values_and_in_order() {
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let mut f = cmd_fake(&["valve.open:0.1", "valve.open:0.2"]);
        f.incoming = vec![vec![Some(Value::Analog(0.9))]];
        let w = collect_writes(&plan, &mut f, &mut Intake::new(&m)).unwrap();
        let vals: Vec<_> = w.iter().map(|(_, v)| *v).collect();
        assert_eq!(
            vals,
            vec![Value::Analog(0.9), Value::Analog(0.1), Value::Analog(0.2)]
        );
    }

    #[test]
    fn a_refused_message_applies_nothing_and_warns_once() {
        for bad in [
            "nope.tag:1",                 // unknown
            "tank.level:1",               // read-only (a state)
            "valve.open:abc",             // bad value
            "valve.open:7",               // out of range
            "pump.run:true,valve.open:7", // one good, one bad: all or nothing
            "valve.open",                 // malformed
        ] {
            let (w, i) = pull(&[bad, bad, bad]);
            assert!(w.is_empty(), "{bad}: {w:?}");
            assert_eq!(
                i.cmds.len(),
                1,
                "{bad}: warned once per endpoint and reason"
            );
        }
        // different reasons on one endpoint each warn; a good message after a bad one still applies
        let (w, i) = pull(&["valve.open:7", "valve.open:abc", "valve.open:0.4"]);
        assert_eq!(w, vec![("valve.open".into(), Value::Analog(0.4))]);
        assert_eq!(i.cmds.len(), 2);
        // not UTF-8, and too large
        let mut f = cmd_fake(&[]);
        f.inbox[0].push_back(vec![0xff, 0xfe]);
        f.inbox[0].push_back(vec![b'a'; crate::bennu::MAX_REQUEST + 1]);
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let mut i = Intake::new(&m);
        assert!(collect_writes(&plan, &mut f, &mut i).unwrap().is_empty());
        let mut why: Vec<_> = i.cmds.keys().map(|k| k.1.clone()).collect();
        why.sort();
        assert!(
            why[0].starts_with("message is not UTF-8")
                || why[1].starts_with("message is not UTF-8"),
            "{why:?}"
        );
        assert!(why.iter().any(|w| w.contains("too large")), "{why:?}");
    }

    #[test]
    fn a_command_warning_repeats_only_after_the_interval() {
        let m = cmd_model(CFG).unwrap();
        let mut i = Intake::new(&m);
        let t = Instant::now();
        assert!(i.warn_cmd(0, "r", t));
        assert!(!i.warn_cmd(0, "r", t + CMD_WARN_EVERY - Duration::from_millis(1)));
        assert!(i.warn_cmd(0, "r", t + CMD_WARN_EVERY));
        assert!(i.warn_cmd(1, "r", t));
        assert!(i.warn_cmd(0, "other", t));
        // the table is bounded
        for n in 0..(2 * CMD_WARN_CAP) {
            i.warn_cmd(0, &format!("reason {n}"), t);
        }
        assert!(i.cmds.len() <= CMD_WARN_CAP);
    }

    #[test]
    fn a_message_is_read_once() {
        let m = cmd_model(CFG).unwrap();
        let plan = m.helics.as_ref().unwrap().plan(&m, "t").unwrap();
        let mut f = cmd_fake(&["valve.open:0.4"]);
        let mut i = Intake::new(&m);
        assert_eq!(collect_writes(&plan, &mut f, &mut i).unwrap().len(), 1);
        assert!(collect_writes(&plan, &mut f, &mut i).unwrap().is_empty());
    }

    #[test]
    fn commands_reach_the_model_through_the_loop() {
        let mut m = cmd_model(CFG).unwrap();
        let mut f = cmd_fake(&["valve.open:0.75"]);
        let (res, log) = drive(&mut m, &mut f, 2);
        assert_eq!(res, Ok(()));
        assert_eq!(log[0], vec![("valve.open".into(), Value::Analog(0.75))]);
        assert!(log[1].is_empty());
    }
}
