//! The live run: a compiled model stepping on its own thread at its `dt` of wall clock, with values broadcast as
//! `RunEvent`s and writes from the browser or an agent checked one by one. A run belongs to no subscriber: it goes on
//! until it is stopped, its diagram is deleted, or it fails.

use super::actions::{self, Issue, SimRequest, Source, TagInfo, TimedWrite};
use super::history::History;
use super::pace::{Clock, Pace};
use super::ripple::{Reach, Ripple, Wave};
use super::workspace::{Event, EventKind};
use crate::hw::{self, Dir as HwDir};
use crate::model::diagram::{ladder, Diagram, Dir, Param};
use crate::model::{Kind, Model, Value, WriteSpec};
use crate::power::Snap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::{self, error::RecvError};

/// Runs at once, across all diagrams.
const MAX_RUNS: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunEvent {
    pub name: String,
    pub rev: u64,
    /// Simulated seconds.
    pub t: f64,
    /// The longest step since the last event, in milliseconds.
    pub step_ms: f64,
    /// Steps so far that finished after their deadline plus `dt`.
    pub overruns: u64,
    /// Every published tag and model input, binary as 0 or 1.
    pub values: BTreeMap<String, f64>,
    /// Every block output port, keyed `block.port`.
    pub ports: BTreeMap<String, f64>,
    /// Whether the run drives hardware: `off`, `armed` (outputs are written) or `disarming` (a device is down, it gets its `safe` values when it is back) or `disarmed` (they hold their `safe` values).
    pub hardware: &'static str,
    /// What the plc blocks show live (variables, timer and counter members, power per element); absent without one.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ladder: BTreeMap<String, f64>,
    /// What the last write switched and reached, for some seconds after it; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ripple: Option<Ripple>,
    /// How fast the run goes, and how far back it can be looked at.
    pub clock: Clock,
    /// Set once, on the final event: `stopped`, `deleted` or `error: ...`.
    pub stopped: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Refusal {
    pub tag: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    NotRunning,
    Gone,
    AlreadyRunning,
    TooMany,
    Load(Issue),
    /// A model too big to stream to a browser.
    Refused(String),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NotRunning => f.write_str("no live run for this diagram"),
            Self::Gone => f.write_str("the diagram was deleted"),
            Self::AlreadyRunning => f.write_str("this diagram is already running"),
            Self::TooMany => write!(f, "{MAX_RUNS} runs are going: stop one first"),
            Self::Load(i) => f.write_str(&i.message),
            Self::Refused(m) => f.write_str(m),
        }
    }
}

/// Most tags a studio run publishes: every event carries all of them, and a browser stalls well before the 8500
/// feeder's 367,942.
pub const MAX_STUDIO_TAGS: usize = 50_000;

pub fn check_tag_count(n: usize) -> Result<(), RunError> {
    if n <= MAX_STUDIO_TAGS {
        return Ok(());
    }
    Err(RunError::Refused(format!(
        "this model has {n} tags, over studio's limit of {MAX_STUDIO_TAGS}: run it with `ferrofire run` and watch it with `ferrofire top`"
    )))
}

/// How often to publish: `ms` clamped to 50..=1000, 100 when absent.
pub fn publish_interval(ms: Option<u64>) -> Duration {
    Duration::from_millis(ms.unwrap_or(100).clamp(50, 1000))
}

/// `f`, with a panic turned into its message.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
        match (p.downcast_ref::<&str>(), p.downcast_ref::<String>()) {
            (Some(s), _) => s.to_string(),
            (_, Some(s)) => s.clone(),
            _ => "panicked".to_string(),
        }
    })
}

/// `Run::hw`: no hardware in this run; armed; a disarm was asked for; disarmed (and `HW_DISARMING` below).
const HW_OFF: u8 = 0;
const HW_ARMED: u8 = 1;
const HW_DISARM: u8 = 2;
const HW_DISARMED: u8 = 3;
/// A disarm was asked for and a device is down: its safe values are written when it is back.
const HW_DISARMING: u8 = 4;
/// The longest a read job waits for the run thread.
const SNAP_WAIT: Duration = Duration::from_secs(1);
/// The longest `disarm` waits for the safe values to be written.
const DISARM_WAIT: Duration = Duration::from_secs(30);
/// About the most bytes the past of one run takes. A model too big for `model::BACK` seconds in it keeps fewer.
const PAST_BYTES: usize = 64 << 20;
/// Why the clock of a run that drives hardware, or did, cannot be changed.
const REAL_TIME: &str =
    "This run is connected to hardware, so it stays at real time and cannot be paused or taken back.";

fn hw_name(s: u8) -> &'static str {
    match s {
        HW_OFF => "off",
        HW_DISARMED => "disarmed",
        HW_DISARMING => "disarming",
        _ => "armed",
    }
}

/// A disarm is `disarmed` only once every device has the safe values; a device that is down is `disarming` until it has.
fn hw_next(m: &mut Model, s: u8) -> u8 {
    match s {
        // ponytail: this waits on the engine thread (timeout x (outputs + 2) per device) once; a thread of its own if that hurts
        HW_DISARM if m.disarm_hardware() => HW_DISARMED,
        HW_DISARM => HW_DISARMING,
        HW_DISARMING if m.hardware_disarmed() => HW_DISARMED,
        s => s,
    }
}

struct Run {
    stop: AtomicBool,
    hw: AtomicU8,
    reason: Mutex<String>,
    writes: Mutex<Vec<(String, Value)>>,
    latest: Mutex<Option<RunEvent>>,
    history: Mutex<History>,
    /// The tags of the model that steps now; `apply` changes them.
    tags: Mutex<Vec<TagInfo>>,
    /// What the run was started from and the revision it steps, held through a whole `apply`, so two take turns. An
    /// `apply` changes only what `only_programs` ignores, so the source never needs an update.
    src: Mutex<(Source, u64)>,
    handle: Mutex<Option<JoinHandle<()>>>,
    /// Waiting read jobs: the run thread calls each between two steps.
    jobs: Mutex<Vec<Job>>,
}

type SnapReply = Result<Snap, &'static str>;
/// What another thread wants of the live run, called by the run thread between two steps.
type Job = Box<dyn FnOnce(&mut Live) + Send>;

impl Run {
    /// Have the run thread call `job` between two steps. A run that ends drops the job, which ends its caller's wait.
    fn send(&self, job: Job) {
        let mut jobs = self.jobs.lock().unwrap();
        if !self.stop.load(Ordering::Acquire) {
            jobs.push(job);
        }
        drop(jobs);
        self.wake();
    }

    fn wake(&self) {
        if let Some(h) = self.handle.lock().unwrap().as_ref() {
            h.thread().unpark();
        }
    }

    /// Outputs are being written (a disarm not yet acted on counts).
    fn armed(&self) -> bool {
        matches!(self.hw.load(Ordering::Acquire), HW_ARMED | HW_DISARM)
    }

    fn ask_disarm(&self) {
        let armed = (self.hw)
            .compare_exchange(HW_ARMED, HW_DISARM, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        if armed {
            self.wake();
        }
    }
}

type Table = Arc<Mutex<HashMap<String, Arc<Run>>>>;

pub struct Runs {
    tx: broadcast::Sender<RunEvent>,
    table: Table,
    /// Set while an N-1 analysis runs: only one at a time.
    n1_busy: Arc<AtomicBool>,
    /// Per lesson diagram, each distinct `(tag, value)` the learner wrote since it was started, for Check.
    wrote: Mutex<HashMap<String, Vec<(String, f64)>>>,
}

/// Holds the one N-1 slot. The slot opens again when this drops, also on a panic.
pub struct N1Slot(Arc<AtomicBool>);

impl Drop for N1Slot {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// What an event is made of.
struct Probe {
    name: String,
    rev: u64,
    tags: Vec<String>,
    /// (`block.port`, the model symbol that holds its value)
    ports: Vec<(String, String)>,
    /// (`ladder` key, the model symbol that holds its value)
    ladder: Vec<(String, String)>,
    /// How the diagram hangs together; none for a run-only model.
    reach: Option<Reach>,
    wave: Option<Wave>,
    /// Why the model cannot go back, when it cannot.
    no_back: Option<String>,
}

impl Probe {
    fn new(name: &str, rev: u64, m: &Model, tags: &[TagInfo], src: &Source) -> Probe {
        Probe {
            name: name.to_string(),
            rev,
            tags: tags.iter().map(|t| t.tag.clone()).collect(),
            ports: out_ports(src),
            ladder: live_ladder(src),
            reach: match src {
                Source::Diagram(d) => Some(Reach::new(d)),
                Source::Model { .. } => None,
            },
            wave: None,
            no_back: m.goes_back().err(),
        }
    }

    /// The event of the model as it is, at the time of `pace`.
    fn event(&self, m: &Model, pace: &Pace, hw: u8) -> RunEvent {
        let value = |sym: &str| m.peek(sym);
        let (ports, ladder) = (self.ports.iter(), self.ladder.iter());
        RunEvent {
            name: self.name.clone(),
            rev: self.rev,
            t: pace.t(),
            step_ms: pace.worst,
            overruns: pace.overruns,
            values: (self.tags.iter())
                .filter_map(|t| Some((t.clone(), value(t)?)))
                .collect(),
            ports: ports
                .filter_map(|(key, sym)| Some((key.clone(), value(sym)?)))
                .collect(),
            hardware: hw_name(hw),
            ladder: ladder
                .filter_map(|(key, sym)| Some((key.clone(), value(sym)?)))
                .collect(),
            ripple: None,
            clock: self.clock(m, pace, hw),
            stopped: None,
        }
    }

    fn clock(&self, m: &Model, pace: &Pace, hw: u8) -> Clock {
        Clock {
            from: m.past_from(),
            no_back: self.no_back.clone(),
            locked: (hw != HW_OFF).then_some(REAL_TIME),
            ..pace.clock()
        }
    }
}

/// A run as its thread has it.
struct Live {
    m: Model,
    p: Probe,
    pace: Pace,
    run: Arc<Run>,
    tx: broadcast::Sender<RunEvent>,
}

impl Live {
    /// Put the queued writes in, and step once unless the run stands `still`. A write that changed a value starts a ripple.
    fn step(&mut self, queued: &[(String, Value)], still: bool) {
        let before = (!queued.is_empty()).then(|| self.event(HW_OFF));
        let m = &mut self.m;
        m.apply_writes(queued);
        if !still {
            m.step(self.pace.dt);
        }
        let Some(before) = before else { return };
        let mut tags: Vec<String> = (queued.iter().map(|w| w.0.clone()))
            .filter(|t| m.peek(t) != before.values.get(t).copied())
            .collect();
        tags.sort();
        tags.dedup();
        if let (false, Some(reach)) = (tags.is_empty(), &self.p.reach) {
            self.p.wave = Some(reach.wave(tags, before.ports));
        }
    }

    fn event(&self, hw: u8) -> RunEvent {
        self.p.event(&self.m, &self.pace, hw)
    }

    /// Tell everybody how it is now: the page that asks for the latest event, the one that opens later, and every listener.
    /// The error is why the run has to end: a value that is not finite.
    fn tell(&mut self, hw: u8) -> Result<(), String> {
        let mut ev = self.event(hw);
        self.pace.worst = 0.0;
        if let Some((n, _)) = (ev.values.iter().chain(&ev.ports)).find(|(_, x)| !x.is_finite()) {
            return Err(format!("error: `{n}` is not finite at t={}", ev.t));
        }
        ev.ripple = self.p.wave.as_mut().and_then(|w| w.tell(&ev.ports));
        self.run.history.lock().unwrap().push(ev.t, &ev.values);
        *self.run.latest.lock().unwrap() = Some(ev.clone());
        let _ = self.tx.send(ev);
        Ok(())
    }

    /// Writes to a run that stands still go in at once, so the page shows them.
    fn write_still(&mut self) -> Result<(), String> {
        let queued = std::mem::take(&mut *self.run.writes.lock().unwrap());
        if queued.is_empty() {
            return Ok(());
        }
        self.step(&queued, true);
        self.tell(HW_OFF)
    }

    /// Do what a disarm asked for. The new state is told before anybody can read it.
    fn disarm(&mut self) -> Result<(), String> {
        let s = self.run.hw.load(Ordering::Acquire);
        let now = hw_next(&mut self.m, s);
        if now != s {
            self.tell(now)?;
            self.run.hw.store(now, Ordering::Release);
        }
        Ok(())
    }

    /// The newest kept moment that is not after `t`.
    fn look(&mut self, t: f64) -> Result<RunEvent, String> {
        let (p, pace) = (&self.p, &self.pace);
        let seen = self.m.at(t, |m| p.event(m, pace, HW_OFF))?;
        Ok(RunEvent {
            t: pace.steps(seen.0) as f64 * pace.dt,
            clock: p.clock(&self.m, pace, HW_OFF),
            ..seen.1
        })
    }

    /// Go on from the newest kept moment that is not after `t`, as if what came after it had not been.
    fn back(&mut self, t: f64) -> Result<(), String> {
        let (at, ()) = self.m.at(t, |_| ())?;
        self.m.back_to(at)?;
        self.p.wave = None;
        self.run.writes.lock().unwrap().clear();
        let speed = self.pace.clock().speed;
        (self.pace).go(self.pace.steps(at), speed, false, Instant::now());
        self.run.history.lock().unwrap().cut(self.pace.t());
        Ok(())
    }
}

/// Every output port of the source's diagram (none for a model) as (`block.port`, model symbol). An `input` block's
/// value lives under its tag.
fn out_ports(src: &Source) -> Vec<(String, String)> {
    let Source::Diagram(d) = src else {
        return vec![];
    };
    let symbol = |b: &str, key: String| {
        let tag = (d.blocks.iter()).find(|x| x.id == b && x.ty == "input");
        match tag.and_then(|x| x.params.get("tag")) {
            Some(Param::Text(t)) => t.clone(),
            _ => key,
        }
    };
    let outs = |(b, ps): (String, Vec<actions::PortInfo>)| {
        (ps.into_iter())
            .filter(|p| p.dir == Dir::Out)
            .map(|p| format!("{b}.{}", p.name))
            .map(|key| (key.clone(), symbol(&b, key)))
            .collect::<Vec<_>>()
    };
    actions::ports(d).into_iter().flat_map(outs).collect()
}

/// What the plc blocks of a diagram show live; a run-only model has none.
fn live_ladder(src: &Source) -> Vec<(String, String)> {
    match src {
        Source::Diagram(d) => ladder::live(d),
        Source::Model { .. } => vec![],
    }
}

/// A write as a model value, when the tag takes it.
fn judge(t: &TagInfo, v: &serde_json::Value) -> Result<Value, String> {
    let modes = t.modes.as_deref();
    let val = actions::write_value(&t.tag, v, modes)?;
    let spec = WriteSpec {
        kind: if t.kind == "binary" {
            Kind::Binary
        } else {
            Kind::Analog
        },
        min: t.min.unwrap_or(f64::NEG_INFINITY),
        max: t.max.unwrap_or(f64::INFINITY),
        modes: modes.is_some(),
    };
    actions::check_write(spec, &t.tag, val, modes).map(|()| val)
}

/// A run that drives hardware takes no new force (a plc force flag set to anything but 0). A release always passes. No
/// force is on in such a run, so a write to a forced value changes nothing and passes too.
fn arm_gate(run: &Run, tags: &[TagInfo], tag: &str, val: Value) -> Result<Value, String> {
    let armed = run.armed();
    let release = matches!(val, Value::Binary(false) | Value::Analog(0.0));
    // a flag has a value twin; a user's own tag with `.force.` in its name has none
    let twin = tag.replacen(".force.", ".forceval.", 1);
    let flag = twin != tag && tags.iter().any(|t| t.tag == twin);
    match armed && flag && !release {
        true => Err(format!(
            "`{tag}`: the run drives hardware, disarm it before you force a variable"
        )),
        false => Ok(val),
    }
}

impl Runs {
    pub fn new(tx: broadcast::Sender<RunEvent>) -> Runs {
        Runs {
            tx,
            table: Table::default(),
            n1_busy: Arc::default(),
            wrote: Mutex::default(),
        }
    }

    /// Remember the learner's writes to a lesson diagram; other diagrams have no Check and are not kept.
    fn note(&self, name: &str, writes: impl Iterator<Item = (String, Value)>) {
        if !name.starts_with(&actions::lesson_diagram("")) {
            return;
        }
        let mut all = self.wrote.lock().unwrap();
        let had = all.entry(name.to_string()).or_default();
        for (tag, v) in writes {
            let w = (
                tag,
                match v {
                    Value::Binary(b) => f64::from(b),
                    Value::Analog(x) => x,
                },
            );
            if !had.contains(&w) {
                had.push(w);
            }
        }
    }

    /// Remember the writes of a finished Simulate that came due within it. One the model refused counts too: that is a
    /// tag the diagram lacks, so the step's own checks are red.
    pub fn simulated(&self, name: &str, r: &SimRequest) {
        let due = r.writes.iter().filter(|w| w.t <= r.seconds);
        let val = |w: &TimedWrite| {
            Some((
                w.tag.clone(),
                actions::write_value(&w.tag, &w.value, None).ok()?,
            ))
        };
        self.note(name, due.filter_map(val));
    }

    /// The writes the learner made to a lesson diagram.
    pub fn wrote(&self, name: &str) -> Vec<(String, f64)> {
        (self.wrote.lock().unwrap().get(name).cloned()).unwrap_or_default()
    }

    /// A lesson that starts anew has no writes.
    pub fn forget_writes(&self, name: &str) {
        self.wrote.lock().unwrap().remove(name);
    }

    /// Take the N-1 slot, or None when an N-1 already runs.
    pub fn n1_slot(&self) -> Option<N1Slot> {
        let taken = self.n1_busy.swap(true, Ordering::SeqCst);
        (!taken).then(|| N1Slot(self.n1_busy.clone()))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RunEvent> {
        self.tx.subscribe()
    }

    /// Compile `d` and start stepping it, publishing about every `publish`. With `hardware` the model's hardware devices are
    /// opened and driven (only a studio page that walked through the arm steps asks for that). Returns the tags the run can be asked
    /// about and written to. `exists` is asked once the run is registered: a diagram deleted while it compiled would
    /// otherwise leave a run nothing stops.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        name: &str,
        src: impl Into<Source>,
        rev: u64,
        dir: &Path,
        publish: Duration,
        hardware: bool,
        exists: impl FnOnce() -> bool,
    ) -> Result<Vec<TagInfo>, RunError> {
        let src = src.into();
        let mut m = actions::load_source_for_run(&src, dir).map_err(RunError::Load)?;
        check_tag_count(m.tags().count() + m.input_tags().count())?;
        let tags = actions::tags_of(&m);
        let hw = if hardware && m.hardware_count() > 0 {
            HW_ARMED
        } else {
            HW_OFF
        };
        if hw == HW_OFF {
            m.keep_past_in(PAST_BYTES);
        }
        let p = Probe::new(name, rev, &m, &tags, &src);
        let pace = Pace::new(m.dt, publish);
        let first = p.event(&m, &pace, hw);
        let run = Arc::new(Run {
            stop: AtomicBool::new(false),
            hw: AtomicU8::new(hw),
            reason: Mutex::new("stopped".into()),
            writes: Mutex::default(),
            latest: Mutex::new(Some(first.clone())),
            history: Mutex::default(),
            tags: Mutex::new(tags.clone()),
            src: Mutex::new((src, rev)),
            handle: Mutex::default(),
            jobs: Mutex::default(),
        });
        // held until the thread is registered, so a run that ends at once still finds its entry
        let mut table = self.table.lock().unwrap();
        if table.contains_key(name) {
            return Err(RunError::AlreadyRunning);
        }
        if table.len() >= MAX_RUNS {
            return Err(RunError::TooMany);
        }
        let _ = self.tx.send(first);
        let handle = self.spawn(Live {
            m,
            p,
            pace,
            run: run.clone(),
            tx: self.tx.clone(),
        });
        *run.handle.lock().unwrap() = Some(handle);
        table.insert(name.to_string(), run);
        drop(table);
        if !exists() {
            let _ = self.stop(name, "deleted");
            return Err(RunError::Gone);
        }
        Ok(tags)
    }

    /// The thread that steps `live`; when it ends it leaves the table and sends the final event.
    fn spawn(&self, live: Live) -> std::thread::JoinHandle<()> {
        let (r, tx, t) = (live.run.clone(), self.tx.clone(), self.table.clone());
        std::thread::spawn(move || {
            let name = live.p.name.clone();
            let reason = guarded(|| drive(live)).unwrap_or_else(|e| format!("error: {e}"));
            // nothing answers a job from here on; `stop` is set under the lock so `send` cannot queue one after
            let mut jobs = r.jobs.lock().unwrap();
            r.stop.store(true, Ordering::Release);
            jobs.clear();
            drop(jobs);
            let mut table = t.lock().unwrap();
            if table.get(&name).is_some_and(|x| Arc::ptr_eq(x, &r)) {
                table.remove(&name);
            }
            drop(table);
            let last = r.latest.lock().unwrap().take();
            if let Some(last) = last {
                let _ = tx.send(RunEvent {
                    stopped: Some(reason),
                    ..last
                });
            }
        })
    }

    fn get(&self, name: &str) -> Result<Arc<Run>, RunError> {
        let run = self.table.lock().unwrap().get(name).cloned();
        run.ok_or(RunError::NotRunning)
    }

    /// Queue the writes the run's tags accept; the others come back with their reasons.
    pub fn write(
        &self,
        name: &str,
        writes: &[(String, serde_json::Value)],
    ) -> Result<Vec<Refusal>, RunError> {
        let run = self.get(name)?;
        let (mut refused, mut accepted) = (vec![], vec![]);
        let tags = run.tags.lock().unwrap();
        for (tag, v) in writes {
            let judged = match tags.iter().find(|t| t.tag == *tag) {
                Some(t) if t.writable => judge(t, v),
                Some(TagInfo {
                    refused: Some(r), ..
                }) => Err(r.clone()),
                _ => Err(format!("`{tag}` is unknown or read-only")),
            };
            match judged.and_then(|val| arm_gate(&run, &tags, tag, val)) {
                Ok(val) => accepted.push((tag.clone(), val)),
                Err(reason) => refused.push(Refusal {
                    tag: tag.clone(),
                    reason,
                }),
            }
        }
        self.note(name, accepted.iter().cloned());
        run.writes.lock().unwrap().extend(accepted);
        run.wake(); // one that stands still takes them now
        Ok(refused)
    }

    /// Have the run thread change the run, and return what it said. Refused for a run with hardware: that one is a real plant.
    fn turn<T: Send + 'static>(
        &self,
        name: &str,
        f: impl FnOnce(&mut Live) -> Result<T, String> + Send + 'static,
    ) -> Result<T, RunError> {
        let run = self.get(name)?;
        if run.hw.load(Ordering::Acquire) != HW_OFF {
            return Err(RunError::Refused(REAL_TIME.into()));
        }
        let (tx, rx) = channel();
        run.send(Box::new(move |l| drop(tx.send(f(l)))));
        // a long wait, as for `apply`: what then happens all the same would be reported as a failure
        let said = rx.recv_timeout(DISARM_WAIT);
        said.map_err(|_| RunError::NotRunning)?
            .map_err(RunError::Refused)
    }

    /// Set the speed (1 is real time), stand still or go on, or stand still and take one step. The steps are the same ones at any
    /// speed.
    pub fn set_clock(&self, name: &str, c: SetClock) -> Result<RunEvent, RunError> {
        self.turn(name, move |l| {
            l.pace.set(c.speed, c.paused.or(c.step.then_some(true)))?;
            if c.step {
                l.step(&[], false);
                l.pace.k += 1;
            }
            l.tell(HW_OFF)?;
            Ok(l.event(HW_OFF))
        })
    }

    /// The run as it was at the newest kept moment that is not after `t`. The run stands still from here on, so what is looked at
    /// stays.
    pub fn look(&self, name: &str, t: f64) -> Result<RunEvent, RunError> {
        self.turn(name, move |l| {
            if !l.pace.paused() {
                l.pace.set(None, Some(true))?;
                l.tell(HW_OFF)?;
            }
            l.look(t)
        })
    }

    /// Go on from that moment: the model is put back to it, and what came after is forgotten.
    pub fn back(&self, name: &str, t: f64) -> Result<RunEvent, RunError> {
        self.turn(name, move |l| {
            l.back(t)?;
            l.tell(HW_OFF)?;
            Ok(l.event(HW_OFF))
        })
    }

    /// Put the ladder programs of `src` (the diagram at `rev`) into the live run, between two steps; plant, timer,
    /// counter and force state stay (`Model::adopt`). Refused while hardware is armed, or when anything but programs
    /// and block positions changed. A program that does not load leaves the run as it was.
    pub fn apply(&self, name: &str, src: Source, rev: u64, dir: &Path) -> Result<(), RunError> {
        let run = self.get(name)?;
        let mut applied = run.src.lock().unwrap();
        if run.armed() {
            return Err(RunError::Refused(
                "the run drives hardware: disarm it before you apply".into(),
            ));
        }
        // the caller read `src` before the lock, so a later save may have gone in first
        if rev < applied.1 {
            return Err(RunError::Refused("the run has newer logic".into()));
        }
        only_programs(&applied.0, &src)?;
        let mut new = actions::load_source_for_run(&src, dir).map_err(RunError::Load)?;
        check_tag_count(new.tags().count() + new.input_tags().count())?;
        let tags = actions::tags_of(&new);
        let probe = Probe::new(name, rev, &new, &tags, &src);
        let (tx, rx) = channel();
        run.send(Box::new(move |l| {
            // the tags change with the model, also when the caller has stopped waiting
            let adopted = new.adopt(&mut l.m).map(|()| {
                // the past of the old logic does not fit the new model
                new.keep_past_in(PAST_BYTES);
                (l.m, l.p) = (new, probe);
                *l.run.tags.lock().unwrap() = tags;
            });
            drop(tx.send(adopted));
        }));
        // a long wait: giving up on a swap that then happens would report a failure that was none
        let adopted = rx.recv_timeout(DISARM_WAIT);
        adopted
            .map_err(|_| RunError::NotRunning)?
            .map_err(RunError::Refused)?;
        applied.1 = rev;
        Ok(())
    }

    /// Write every output of the run's hardware its `safe` value and stop writing; returns once they are written (or after
    /// `DISARM_WAIT`). The run goes on, reading. A run without hardware, or one already disarmed, is left as it is.
    pub fn disarm(&self, name: &str) -> Result<(), RunError> {
        let run = self.get(name)?;
        run.ask_disarm();
        let end = Instant::now() + DISARM_WAIT;
        while run.hw.load(Ordering::Acquire) == HW_DISARM && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// Ask every armed run to disarm, without waiting: for a caller that must not block (a closing connection).
    pub fn disarm_all(&self) {
        for run in self.table.lock().unwrap().values() {
            run.ask_disarm();
        }
    }

    /// End a run and wait for its final event, which carries `reason`.
    pub fn stop(&self, name: &str, reason: &str) -> Result<(), RunError> {
        let run = (self.table.lock().unwrap().remove(name)).ok_or(RunError::NotRunning)?;
        *run.reason.lock().unwrap() = reason.to_string();
        run.stop.store(true, Ordering::Release);
        let handle = run.handle.lock().unwrap().take();
        if let Some(h) = handle {
            h.thread().unpark();
            let _ = h.join();
        }
        Ok(())
    }

    /// The power model's effective case, taken by the run thread between two steps. The outer error: no run, or it ended
    /// before it answered; the inner one: the diagram has no (balanced) power model.
    pub fn power_snapshot(&self, name: &str) -> Result<SnapReply, RunError> {
        self.read_model(name, |m| m.power_snapshot())
    }

    /// `f` of the live model, called by the run thread between two steps. No run, or no answer in `SNAP_WAIT`, is `NotRunning`.
    pub fn read_model<T: Send + 'static>(
        &self,
        name: &str,
        f: impl FnOnce(&Model) -> T + Send + 'static,
    ) -> Result<T, RunError> {
        let run = self.get(name)?;
        let (tx, rx) = channel();
        run.send(Box::new(move |l| drop(tx.send(f(&l.m)))));
        // a run that ends first drops the job, and the wait with it
        rx.recv_timeout(SNAP_WAIT).map_err(|_| RunError::NotRunning)
    }

    /// The latest event of a running diagram.
    pub fn status(&self, name: &str) -> Option<RunEvent> {
        let run = self.get(name).ok()?;
        let latest = run.latest.lock().unwrap().clone();
        latest
    }

    /// The recent values of a running diagram, for a page that opens on it.
    pub fn history(&self, name: &str) -> Result<History, RunError> {
        let run = self.get(name)?;
        let h = run.history.lock().unwrap().clone();
        Ok(h)
    }

    /// The names of the running diagrams, sorted.
    pub fn list(&self) -> Vec<String> {
        let mut v: Vec<String> = self.table.lock().unwrap().keys().cloned().collect();
        v.sort_unstable();
        v
    }
}

/// What to change about the clock of a run; what is absent stays.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SetClock {
    /// Seconds of the run per second: 1 is real time.
    pub speed: Option<f64>,
    pub paused: Option<bool>,
    /// Stand still and take one step.
    pub step: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HwOutput {
    pub port: String,
    pub safe: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HwInput {
    pub port: String,
    pub value: f64,
}

/// What the arm walk-through shows of one hardware block.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HwDevice {
    pub block: String,
    pub endpoint: String,
    /// The device answered a poll; for a SEL AMS, its port opened.
    pub ok: bool,
    /// What `ok` stands for when it is not an answer from the device.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub outputs: Vec<HwOutput>,
    pub watchdog: bool,
    /// What each input read in that poll (empty when it failed).
    pub inputs: Vec<HwInput>,
}

/// Connect to each hardware device of `d` and poll it once. Nothing is written.
pub fn hardware_check(d: &Diagram, dir: &Path) -> Result<Vec<HwDevice>, RunError> {
    let m = actions::load(d, dir).map_err(RunError::Load)?;
    let named = |want: HwDir, p: &hw::Point| p.dir == want;
    Ok(m.hardware_specs()
        .into_iter()
        .map(|spec| {
            let polled = hw::probe(&spec);
            let values = polled.clone().unwrap_or_default();
            HwDevice {
                block: spec.name.clone(),
                endpoint: spec.endpoint.clone(),
                ok: polled.is_ok(),
                note: spec.ams.is_some().then_some(match polled {
                    Ok(_) => "port opened, AMS not asked",
                    Err(_) => "port not opened",
                }),
                error: polled.as_ref().err().cloned(),
                outputs: (spec.points.iter().filter(|p| named(HwDir::Out, p)))
                    .map(|p| HwOutput {
                        port: p.name.clone(),
                        safe: p.safe,
                    })
                    .collect(),
                watchdog: spec.watchdog,
                inputs: (spec.points.iter().filter(|p| named(HwDir::In, p)))
                    .zip(values)
                    .map(|(p, value)| HwInput {
                        port: p.name.clone(),
                        value,
                    })
                    .collect(),
            }
        })
        .collect())
}

/// `Ok` when `new` is `old` but for its programs and where its blocks sit.
fn only_programs(old: &Source, new: &Source) -> Result<(), RunError> {
    let rest = |s: &Source| match s {
        Source::Diagram(d) => {
            let mut d = d.clone();
            d.programs.clear();
            d.blocks.iter_mut().for_each(|b| b.at = None);
            Some(d)
        }
        Source::Model { .. } => None,
    };
    match rest(old).is_some_and(|o| Some(o) == rest(new)) {
        true => Ok(()),
        false => Err(RunError::Refused(
            "more than ladder programs changed: restart the run".into(),
        )),
    }
}

/// Step until stopped or until a published value is not finite; the reason the run ended. `Pace` says when a step is due.
fn drive(mut l: Live) -> String {
    let run = l.run.clone();
    if run.hw.load(Ordering::Acquire) != HW_OFF {
        l.m.enable_hardware();
    }
    while !run.stop.load(Ordering::Acquire) {
        if let Err(e) = turn(&mut l, &run) {
            return e;
        }
    }
    let reason = run.reason.lock().unwrap().clone();
    reason
}

/// One turn of the run thread: the waiting jobs, then a step when one is due, else a sleep.
fn turn(l: &mut Live, run: &Run) -> Result<(), String> {
    let waiting = std::mem::take(&mut *run.jobs.lock().unwrap());
    waiting.into_iter().for_each(|job| job(l));
    l.disarm()?;
    if l.pace.paused() {
        l.write_still()?;
    }
    let now = Instant::now();
    if let Some(d) = l.pace.wait(now) {
        std::thread::park_timeout(d);
        return Ok(());
    }
    let queued = std::mem::take(&mut *run.writes.lock().unwrap());
    l.step(&queued, false);
    match l.pace.stepped(now, Instant::now()) {
        true => l.tell(run.hw.load(Ordering::Acquire)),
        false => Ok(()),
    }
}

/// Stop the run of every diagram that is deleted, until `events` closes. `exists` answers, after the receiver has
/// fallen behind and so may have missed a deletion, whether a diagram is still there.
pub fn watch_deleted(
    mut events: broadcast::Receiver<Event>,
    runs: Arc<Runs>,
    exists: impl Fn(&str) -> bool,
) {
    loop {
        match events.blocking_recv() {
            Ok(e) if e.kind == EventKind::Deleted => {
                let _ = runs.stop(&e.name, "deleted");
            }
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => {
                for n in runs.list().iter().filter(|n| !exists(n)) {
                    let _ = runs.stop(n, "deleted");
                }
            }
            Err(RecvError::Closed) => return,
        }
    }
}
