//! Engine core: YAML model -> stepper. No clock (spec section 2); the only IO is reading a `power.case` file at load.
//! Inputs, params, states (`ode` via RK4, `toward`), 1-D bodies, outputs, and an optional `power:` block (AC power
//! flow re-solved when an input or a `drive` coupling changes).
//!
//! Every named quantity lives in one `Vec<f64>` of slots; expressions are compiled against it.
//! Outputs with an `expr` own a slot; an output without one republishes the input/state/body field of that name.

use crate::expr::{compile, Cached, Node};
use crate::helics::HelicsDef;
use crate::hint::did_you_mean;
use crate::hw::{self, Device, DeviceSpec};
use crate::power::{case, feeder, sc, Cost, Grid, Islands, Power};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

mod deps;
pub mod diagram;
mod explain;
mod line;
mod rewind;
mod water;
pub use deps::Deps;
pub use explain::explain;
pub use rewind::{Checkpoint, Ring, BACK};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Analog(f64),
    Binary(bool),
}

/// What a writable tag accepts: its wire type and, for analog inputs, the `min`/`max` the model declares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WriteSpec {
    pub kind: Kind,
    pub min: f64,
    pub max: f64,
    /// A mode tag: its value is an index, so NaN is refused.
    pub modes: bool,
}

impl WriteSpec {
    /// An analog value within `min..=max`; NaN is refused for a mode tag.
    fn in_range(&self, tag: &str, x: f64) -> Result<(), String> {
        if x.is_nan() && self.modes {
            return Err(format!("Tag '{tag}' value is not a number"));
        }
        if x < self.min {
            return Err(format!(
                "Tag '{tag}' value {x} is below its min {}",
                self.min
            ));
        }
        if x > self.max {
            return Err(format!(
                "Tag '{tag}' value {x} is above its max {}",
                self.max
            ));
        }
        Ok(())
    }

    /// Binary tags take true/false/0/1, analog tags a number within the limits; the error names the limit.
    pub fn check(&self, tag: &str, val: Value) -> Result<(), String> {
        match (self.kind, val) {
            (Kind::Binary, Value::Binary(_)) => Ok(()),
            (Kind::Binary, Value::Analog(x)) if x == 0.0 || x == 1.0 => Ok(()),
            (Kind::Binary, Value::Analog(x)) => Err(format!(
                "Tag '{tag}' is binary: value {x} is not true/false/0/1"
            )),
            (Kind::Analog, Value::Binary(_)) => Err(format!(
                "Tag '{tag}' is analog: expected a number, not true/false"
            )),
            (Kind::Analog, Value::Analog(x)) => self.in_range(tag, x),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Analog,
    Binary,
}

// ---- YAML schema ---------------------------------------------------------------------------------------------

/// Mapping that keeps file order (publish order = declaration order).
#[derive(Debug)]
struct Ordered<T>(Vec<(String, T)>);
impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered(vec![])
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a mapping")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
                let mut v = vec![];
                while let Some(kv) = m.next_entry::<String, T>()? {
                    v.push(kv);
                }
                Ok(Ordered(v))
            }
        }
        d.deserialize_map(V(Default::default()))
    }
}

/// A number or an expression string.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Src {
    N(f64),
    S(String),
}
impl Src {
    fn text(&self) -> String {
        match self {
            Src::N(n) => format!("{n:?}"),
            Src::S(s) => s.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Default_ {
    B(bool),
    N(f64),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputDef {
    #[serde(rename = "type")]
    ty: Kind,
    #[serde(rename = "bool", default)]
    is_bool: bool,
    #[serde(default)]
    default: Option<Default_>,
    min: Option<f64>,
    max: Option<f64>,
    units: Option<String>,
    /// Names for the values 0, 1, 2 ...: the tag is a mode selector whose wire value is the index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modes: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Toward {
    target: Src,
    rate: Src,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDef {
    ode: Option<Src>,
    toward: Option<Toward>,
    init: Src,
    min: Option<f64>,
    max: Option<f64>,
    units: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Barrier {
    at: f64,
    open: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BodyInit {
    x: f64,
    dir: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BodyDef {
    speed: Src,
    init: BodyInit,
    #[serde(default)]
    barriers: Vec<Barrier>,
    bounce: Option<[f64; 2]>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LineDef {
    coord: String,
    length: f64,
    put: Src,
    capacity: Option<i64>,
    pitch: Option<f64>,
    window: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutDef {
    #[serde(rename = "type")]
    ty: Kind,
    expr: Option<Src>,
    units: Option<String>,
}

/// A hardware device as the model YAML writes it: exactly one of `points` (Modbus, keyed by name) and `ams` (a SEL AMS).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HwDef {
    name: String,
    endpoint: String,
    #[serde(default = "unit_default")]
    unit_id: u8,
    #[serde(default = "period_default")]
    period_ms: u64,
    #[serde(default = "timeout_default")]
    timeout_ms: u64,
    #[serde(default)]
    watchdog: bool,
    #[serde(default = "yes")]
    reconnect_on_stop: bool,
    points: Option<Ordered<PointDef>>,
    ams: Option<AmsDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AmsDef {
    #[serde(default = "baud_default")]
    baud: u32,
    /// Keyed by channel number, 1 to 12.
    channels: Ordered<ChannelDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelDef {
    /// Raw counts per unit of `mag`. No default: a wrong one puts the wrong voltage on a relay.
    scale: f64,
    /// `mag` is held to `0..max`.
    max: f64,
    mag: Src,
    /// Degrees, default 0.
    ang: Option<Src>,
    /// Hz, default 60.
    freq: Option<Src>,
}
fn baud_default() -> u32 {
    9600
}
fn yes() -> bool {
    true
}
fn unit_default() -> u8 {
    1
}
fn period_default() -> u64 {
    20
}
fn timeout_default() -> u64 {
    200
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PointDef {
    /// Default `holding`.
    table: Option<hw::Table>,
    address: u16,
    /// Default `bit` on a coil or discrete input, else `u16`.
    #[serde(rename = "type")]
    ty: Option<hw::Ty>,
    /// Default `big`.
    order: Option<hw::WordOrder>,
    /// Default `in`: device to model.
    dir: Option<hw::Dir>,
    #[serde(default)]
    initial: f64,
    #[serde(default)]
    safe: f64,
    /// An `out` point is held to `min..max` before it is written (one side may be left out).
    min: Option<f64>,
    max: Option<f64>,
    /// An `out` point's value, evaluated every step.
    expr: Option<Src>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PowerDef {
    case: Option<String>,
    /// A `ferrofire-feeder` file (see `tools/dss-export`): an unbalanced distribution feeder instead of a balanced case.
    feeder: Option<String>,
    tags: Option<String>,
    resolve: Option<String>,
    max_interval: Option<f64>,
    #[serde(default)]
    dc_fallback: bool,
    /// Hold generators to their Qmin/Qmax (PYPOWER ENFORCE_Q_LIMS); off by default, as sceptre runs PyPower.
    #[serde(default)]
    enforce_q_lims: bool,
    islands: Option<String>,
    /// Generator ramp: `rate` MW/s for every generator, `gens` (device name -> MW/s) overriding it.
    ramp: Option<RampDef>,
    #[allow(dead_code)]
    noise: Option<f64>, // pypower-compat mode only (phase 3)
    #[serde(default)]
    drive: Ordered<Src>,
    inline: Option<case::Inline>,
    /// A feeder's voltage limits in per unit, Range A when absent.
    vmin: Option<f64>,
    vmax: Option<f64>,
    /// Short circuit data the case lacks, by device name (a balanced case only).
    short_circuit: Option<ScDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScDef {
    grid: Option<sc::GridSc>,
    #[serde(default)]
    gens: Ordered<sc::GenSc>,
    #[serde(default)]
    branches: Ordered<sc::BranchSc>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RampDef {
    rate: Option<f64>,
    #[serde(default)]
    gens: Ordered<f64>,
}

/// One publish endpoint and the tags it carries: listed inline, read from a bennu `config.xml`, or both.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceSpec {
    pub endpoint: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub tags_from: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Doc {
    version: u32,
    dt: f64,
    #[serde(default = "one")]
    substeps: usize,
    #[allow(dead_code)]
    publish_rate: Option<f64>,
    /// Period of the full tag set when it is slower than the publish period (spread over the publishes in between).
    publish_full_rate: Option<f64>,
    /// Per-RTU publish endpoints, each carrying a slice of the tags.
    #[serde(default)]
    publish_slices: Vec<SliceSpec>,
    #[serde(default)]
    params: Ordered<f64>,
    #[serde(default)]
    inputs: Ordered<InputDef>,
    #[serde(default)]
    states: Ordered<StateDef>,
    #[serde(default)]
    bodies: Ordered<BodyDef>,
    #[serde(default)]
    lines: Ordered<LineDef>,
    #[serde(default)]
    outputs: Ordered<OutDef>,
    power: Option<PowerDef>,
    /// Version 2 only: the pipe network of the diagram's `junction` and `pipe` blocks.
    #[serde(skip)]
    water: Option<water::Def>,
    /// Hardware devices the run exchanges values with (docs: README, `hardware:`); opened only by `Model::enable_hardware`.
    #[serde(default)]
    hardware: Vec<HwDef>,
    publish_order: Option<Vec<String>>,
    /// Join a HELICS federation (src/helics); checked against the model once it is compiled.
    helics: Option<HelicsDef>,
    /// Integrator resets (version 2 only): (state, condition, value), applied at the end of a step.
    #[serde(skip)]
    resets: Vec<(String, String, String)>,
    /// Version 2 only: (state, expression) pairs that set a state from the first evaluation of the outputs.
    #[serde(skip)]
    seeds: Vec<(String, String)>,
    /// Version 2 only: (generator device, angle state in degrees); the state is fed back to the power case each step.
    #[serde(skip)]
    island_angles: Vec<(String, String)>,
    /// Version 2 only: (power tag, refusal reason) for each tag a wire drives and the slack `mw`; writes to these are refused.
    #[serde(skip)]
    driven: Vec<(String, String)>,
    /// Version 2 only: (symbol, kind) of what a ladder program holds; `Model::adopt` carries one only into the same kind.
    #[serde(skip)]
    kinds: Vec<(String, String)>,
    /// Version 2 only: each edge contact's memory.
    #[serde(skip)]
    edges: Vec<EdgeMem>,
    /// Version 2 only: the diagram's `feeder` block. Its tags are known only from its file, so they are published
    /// after `publish_order`.
    #[serde(skip)]
    feeder_block: Option<String>,
}
fn one() -> usize {
    1
}

/// The memory of one edge contact of a ladder program.
#[derive(Debug, Clone, Default)]
struct EdgeMem {
    /// The symbol that holds it, named by the contact's place in the program.
    held: String,
    /// The symbol of its variable when a scan starts.
    var: String,
    /// What `Model::adopt` knows it by: the variable's type and what its rung holds, so it stays when rungs move.
    key: String,
}

// ---- compiled model ------------------------------------------------------------------------------------------

struct Input {
    slot: usize,
    is_bool: bool,
    min: f64,
    max: f64,
    modes: Option<Vec<String>>,
}
struct Ode {
    slot: usize,
    f: Node,
}
struct TowardState {
    slot: usize,
    target: Node,
    rate: Node,
}
struct Bound {
    slot: usize,
    min: f64,
    max: f64,
}
/// Power block at run time: `slots[i]` is the value slot of power tag `i`.
struct PowerRt {
    pw: Box<dyn Grid>,
    slots: Vec<usize>,
    /// Slots of `Power::island_symbols`: internal, not published.
    island_slots: Vec<usize>,
    drive: Vec<(usize, Node)>,
    max_interval: f64,
    last_solve: f64,
    dirty: bool,
    /// Drive targets already logged as refused, so a refusal is one log line and not one per step.
    refused: std::collections::HashSet<usize>,
}
impl PowerRt {
    fn sync(&self, v: &mut [f64]) {
        for (i, &s) in self.slots.iter().enumerate() {
            v[s] = self.pw.get(i);
        }
        for (i, &s) in self.island_slots.iter().enumerate() {
            v[s] = self.pw.island_value(i);
        }
    }
}

/// A hardware device at run time: the slots its points live in, and its I/O thread once hardware is enabled.
struct Hw {
    spec: DeviceSpec,
    /// Slots of the `In` points, then `ok` and `age_ms`; slots of the `Out` points.
    ins: Vec<usize>,
    ok: usize,
    age: usize,
    outs: Vec<usize>,
    dev: Option<Device>,
}

struct Body {
    x: usize,
    dir: usize,
    speed: Node,
    barriers: Vec<(f64, Node)>,
    bounce: Option<[f64; 2]>,
}

/// A transport line with the slot of its coordinate state, its `put` expression and its published slots.
struct LineRt {
    line: line::Line,
    coord: usize,
    put: Node,
    slots: [usize; 7],
}

pub struct Model {
    pub dt: f64,
    pub publish_rate: Option<f64>,
    pub publish_full_rate: Option<f64>,
    pub publish_slices: Vec<SliceSpec>,
    pub helics: Option<HelicsDef>,
    pub time: f64,
    substeps: usize,
    v: Vec<f64>,
    /// Every compiled symbol (param, input, state, body field, output, power tag) to its slot in `v`.
    names: HashMap<String, usize>,
    inputs: HashMap<String, Input>,
    odes: Vec<Ode>,
    towards: Vec<TowardState>,
    bounds: Vec<Bound>,
    /// (slot, condition, value): while the condition holds at the start of a step the state ends it at the value.
    resets: Vec<(usize, Node, Node)>,
    bodies: Vec<Body>,
    lines: Vec<LineRt>,
    eval_order: Vec<(usize, Cached)>, // output slots with their expression, dependency order
    /// Island sums of the pass in `eval`; kept to reuse its allocation.
    island_memo: crate::expr::IslandMemo,
    published: Vec<(String, Kind, usize)>,
    /// Index into `published` by tag name.
    by_name: HashMap<String, usize>,
    power: Option<PowerRt>,
    water: Option<water::Rt>,
    /// (generator index in the power case, slot of its angle state in degrees), applied after each step's states.
    island_angles: Vec<(usize, usize)>,
    /// A power tag was written since the model values were last synced from the power state (see `apply_writes`).
    power_written: bool,
    /// (power tag, refusal reason) of each wire-driven tag and each slack unit's `mw` (version 2 only); see `write_refusal`.
    driven: Vec<(String, String)>,
    hardware: Vec<Hw>,
    /// `Doc::kinds` and `Doc::edges`, for `adopt`.
    kinds: HashMap<String, String>,
    edges: Vec<EdgeMem>,
    /// What the publish side last sent for each published tag. The model never reads it.
    pub held: Held,
    /// A checkpoint per plant second, once `keep_past` asked for them.
    past: Option<Ring<Checkpoint>>,
}

/// What publishers send in place of an analog that is not finite: the tag's last finite value, 0 before one. One entry
/// per published tag, in `snapshot` order: (last finite value, not finite now).
#[derive(Clone, Default)]
pub struct Held(Vec<(f64, bool)>);

impl Held {
    /// Replace every analog of `snap` that is not finite; `say` gets one line when a tag stops being finite and one
    /// when it is finite again. `snap` is the model's tags in `snapshot` order.
    pub fn apply<S: AsRef<str>>(&mut self, snap: &mut [(S, Value)], mut say: impl FnMut(String)) {
        self.0.resize(snap.len(), (0.0, false));
        for ((last, bad), (tag, v)) in self.0.iter_mut().zip(snap) {
            let Value::Analog(x) = v else { continue };
            let tag = tag.as_ref();
            if x.is_finite() {
                *last = *x;
                if std::mem::take(bad) {
                    say(format!("Info: tag {tag} is finite again"));
                }
            } else {
                if !std::mem::replace(bad, true) {
                    say(format!("Warn: tag {tag} is not finite (NaN or inf); its last good value is held (0 before the first)"));
                }
                *x = *last;
            }
        }
    }
}

/// Standoff when a body moving down is held at a closed barrier (keeps it in the zone it came from).
const EPS: f64 = 1e-3;

fn move_toward(cur: f64, target: f64, max: f64) -> f64 {
    let d = target - cur;
    if d.abs() <= max {
        target
    } else {
        cur + max * d.signum()
    }
}

/// Where a body going from `x` to `nx` ends up against a closed barrier at `at`.
fn barrier_limit(at: f64, (x, nx): (f64, f64), dir: f64) -> f64 {
    if dir > 0.0 && x <= at && nx > at {
        at
    } else if dir < 0.0 && x > at && nx <= at {
        at + EPS
    } else {
        nx
    }
}

/// Reflect at the ends of `[lo, hi]`: (position, direction).
fn bounce_at(lo: f64, hi: f64, nx: f64, dir: f64) -> (f64, f64) {
    if nx >= hi {
        (hi, -1.0)
    } else if nx <= lo {
        (lo, 1.0)
    } else {
        (nx, dir)
    }
}

#[derive(Default)]
struct Syms {
    map: HashMap<String, usize>,
    n: usize,
}
impl Syms {
    fn add(&mut self, name: &str, what: &str) -> Result<usize, String> {
        if self.map.insert(name.to_string(), self.n).is_some() {
            return Err(format!("{what} `{name}` is already defined"));
        }
        self.n += 1;
        Ok(self.n - 1)
    }
}

fn parse_doc(yaml: &str) -> Result<Doc, String> {
    parse_doc_for(yaml, false)
}

/// `run`: compiled for a studio run, so a plc block also declares its force tags.
fn parse_doc_for(yaml: &str, run: bool) -> Result<Doc, String> {
    // v1 and v2 alike: only the frequency lowering may write the name, and it does so after this point
    if yaml.contains(crate::expr::ISLAND_SUM) {
        return Err(format!("model: `{}` is internal", crate::expr::ISLAND_SUM));
    }
    let doc = if diagram::sniff_version(yaml) == Ok(2) {
        diagram::lower(&diagram::parse(yaml)?, run)?
    } else {
        parse_v1(yaml)?
    };
    if (doc.dt.is_nan() || doc.dt <= 0.0) || doc.substeps == 0 {
        return Err("model: dt must be > 0 and substeps >= 1".into());
    }
    Ok(doc)
}

fn parse_v1(yaml: &str) -> Result<Doc, String> {
    let doc: Doc = serde_saphyr::from_str(yaml).map_err(|e| {
        let e = e.to_string();
        format!("model: {e}{}", unknown_field_hint(&e))
    })?;
    match doc.version {
        1 => Ok(doc),
        v => Err(format!("model: unsupported version {v}")),
    }
}

/// serde's `unknown field `x`, expected one of a, b, c` -> the "did you mean" for `x`.
fn unknown_field_hint(e: &str) -> String {
    let Some((name, rest)) = e
        .split_once("unknown field `")
        .and_then(|(_, r)| r.split_once('`'))
    else {
        return String::new();
    };
    let list = rest
        .split_once("expected one of ")
        .map_or("", |(_, l)| l.lines().next().unwrap_or(""));
    did_you_mean(name, list.split(", "))
}

/// Compile `src` against the symbol table; `ctx` says where the expression came from.
fn comp(syms: &Syms, src: &str, ctx: &str) -> Result<Node, String> {
    compile(src, &syms.map).map_err(|e| format!("{ctx}: `{src}` {e}"))
}

fn initial_values(n: usize, init: &[(usize, f64)]) -> Vec<f64> {
    let mut v = vec![0.0; n];
    for &(s, x) in init {
        v[s] = x;
    }
    v
}

fn bit(b: bool) -> f64 {
    b as u8 as f64
}

/// Slots handed out for the declarations, in the order params, inputs, states, body fields, expression outputs.
struct Decl {
    init: Vec<(usize, f64)>,
    inputs: HashMap<String, Input>,
    states: Vec<usize>,
    bodies: Vec<(usize, usize)>,
    lines: Vec<[usize; 7]>,
    outs: Vec<Option<usize>>,
    hw: Vec<Hw>,
    /// The expression of each device's `Out` points, in order.
    hw_exprs: Vec<Vec<String>>,
}

fn declare(doc: &Doc, syms: &mut Syms) -> Result<Decl, String> {
    let mut init = vec![];
    for (n, val) in &doc.params.0 {
        init.push((syms.add(n, "param")?, *val));
    }
    let inputs = declare_inputs(doc, syms, &mut init)?;
    let states = (doc.states.0.iter())
        .map(|(n, _)| syms.add(n, "state"))
        .collect::<Result<_, _>>()?;
    let bodies = declare_bodies(doc, syms)?;
    let lines = declare_lines(doc, syms)?;
    let outs = declare_outputs(doc, syms)?;
    let (hw, hw_exprs) = declare_hardware(doc, syms, &mut init)?;
    Ok(Decl {
        init,
        inputs,
        states,
        bodies,
        lines,
        outs,
        hw,
        hw_exprs,
    })
}

/// The point `name` of device `dev` as written, with the expression of an `out` point.
fn hw_point(dev: &str, name: &str, p: &PointDef) -> Result<(hw::Point, Option<String>), String> {
    let at = format!("hardware {dev}.{name}");
    let table = p.table.unwrap_or(hw::Table::Holding);
    let bits = matches!(table, hw::Table::Coil | hw::Table::Discrete);
    let ty = p.ty.unwrap_or(if bits { hw::Ty::Bit } else { hw::Ty::U16 });
    let dir = p.dir.unwrap_or(hw::Dir::In);
    match (dir, &p.expr, table) {
        _ if bits && ty != hw::Ty::Bit => {
            return Err(format!("{at}: a coil or discrete input is a bit"))
        }
        (hw::Dir::In, Some(_), _) => return Err(format!("{at}: an `in` point has no expr")),
        (hw::Dir::Out, None, _) => return Err(format!("{at}: an `out` point needs an expr")),
        (hw::Dir::Out, _, hw::Table::Discrete | hw::Table::Input) => {
            return Err(format!(
                "{at}: a discrete input or input register cannot be written"
            ))
        }
        _ => {}
    }
    let point = hw::Point {
        name: name.to_string(),
        table,
        address: p.address,
        ty,
        order: p.order.unwrap_or(hw::WordOrder::Big),
        dir,
        initial: p.initial,
        safe: p.safe,
        limit: hw::limit_of(p.min, p.max).map_err(|e| format!("{at}: {e}"))?,
    };
    Ok((point, p.expr.as_ref().map(Src::text)))
}

/// The device a `hardware:` entry describes, or what is wrong with it; the second part is each `Out` point's expression.
fn hw_spec(d: &HwDef) -> Result<(DeviceSpec, Vec<String>), String> {
    if d.endpoint.is_empty() || d.period_ms == 0 || d.timeout_ms == 0 {
        return Err(format!(
            "hardware {}: endpoint, period_ms and timeout_ms must be set (not empty, not 0)",
            d.name
        ));
    }
    let (points, exprs, ams) = match (&d.points, &d.ams) {
        (Some(p), None) => {
            let (points, exprs) = modbus_points(&d.name, p)?;
            (points, exprs, None)
        }
        (None, Some(a)) => {
            let (points, exprs, ams) = ams_points(d, a)?;
            (points, exprs, Some(ams))
        }
        _ => {
            return Err(format!(
                "hardware {}: give exactly one of `points` and `ams`",
                d.name
            ))
        }
    };
    let spec = DeviceSpec {
        name: d.name.clone(),
        endpoint: d.endpoint.clone(),
        unit_id: d.unit_id,
        period_ms: d.period_ms,
        timeout_ms: d.timeout_ms,
        watchdog: d.watchdog,
        reconnect_on_stop: d.reconnect_on_stop,
        points,
        ams,
    };
    Ok((spec, exprs))
}

fn modbus_points(
    dev: &str,
    defs: &Ordered<PointDef>,
) -> Result<(Vec<hw::Point>, Vec<String>), String> {
    let (mut points, mut exprs) = (vec![], vec![]);
    for (name, p) in &defs.0 {
        let (point, expr) = hw_point(dev, name, p)?;
        points.push(point);
        exprs.extend(expr);
    }
    Ok((points, exprs))
}

/// The channel number `key` of an AMS entry, refused outside 1 to 12 or when `seen` already.
fn ams_channel(at: &str, key: &str, seen: &[hw::AmsChannel]) -> Result<u8, String> {
    let ch = key.parse().ok().filter(|n| (1..=12).contains(n));
    let ch = ch.ok_or_else(|| format!("{at}: channel {key} is not 1 to 12"))?;
    if seen.iter().any(|c| c.ch == ch) {
        return Err(format!("{at}: channel {ch} is listed twice"));
    }
    Ok(ch)
}

/// What an AMS entry as a whole must have.
fn ams_entry(d: &HwDef, a: &AmsDef) -> Result<(), &'static str> {
    if !cfg!(feature = "proto-serial") {
        return Err("`ams` needs a serial port: built without proto-serial");
    }
    if d.watchdog || d.unit_id != 1 {
        return Err("`ams` has no watchdog and no unit_id");
    }
    if a.baud == 0 || a.channels.0.is_empty() {
        return Err("`ams` needs a baud above 0 and at least one channel");
    }
    Ok(())
}

/// The `out` points `chN_mag`, `chN_ang`, `chN_freq` of a channel and their expressions.
fn channel_points(ch: u8, c: &ChannelDef) -> [(hw::Point, String); 3] {
    let or = |s: &Option<Src>, d: &str| s.as_ref().map_or_else(|| d.to_string(), Src::text);
    [
        ("mag", 0.0, Some((0.0, c.max)), c.mag.text()),
        ("ang", 0.0, None, or(&c.ang, "0")),
        ("freq", 60.0, None, or(&c.freq, "60")),
    ]
    .map(|(part, safe, limit, expr)| {
        let point = hw::Point {
            name: format!("ch{ch}_{part}"),
            // the table, address, type and order are Modbus's: an AMS has none
            table: hw::Table::Holding,
            address: 0,
            ty: hw::Ty::F32,
            order: hw::WordOrder::Big,
            dir: hw::Dir::Out,
            initial: 0.0,
            safe,
            limit,
        };
        (point, expr)
    })
}

/// The points of each channel of an AMS entry, their expressions, and the link.
fn ams_points(d: &HwDef, a: &AmsDef) -> Result<(Vec<hw::Point>, Vec<String>, hw::Ams), String> {
    let at = format!("hardware {}", d.name);
    ams_entry(d, a).map_err(|e| format!("{at}: {e}"))?;
    let (mut points, mut exprs, mut channels) = (vec![], vec![], vec![]);
    for (key, c) in &a.channels.0 {
        let ch = ams_channel(&at, key, &channels)?;
        let fits = c.scale > 0.0 && c.max > 0.0 && c.max * c.scale <= f64::from(u32::MAX);
        if !fits {
            return Err(format!(
                "{at}: channel {ch}: scale and max must be above 0, and max * scale at most {}",
                u32::MAX
            ));
        }
        channels.push(hw::AmsChannel { ch, scale: c.scale });
        for (point, expr) in channel_points(ch, c) {
            points.push(point);
            exprs.push(expr);
        }
    }
    let ams = hw::Ams {
        baud: a.baud,
        channels,
    };
    Ok((points, exprs, ams))
}

/// Whether an earlier AMS entry names the same port (the exact string: paths are case sensitive).
fn port_taken(devs: &[Hw], spec: &DeviceSpec) -> bool {
    let ams = |s: &DeviceSpec| s.ams.is_some();
    ams(spec)
        && devs
            .iter()
            .any(|h| ams(&h.spec) && h.spec.endpoint == spec.endpoint)
}

/// Slots for every device's points (`dev.point`), `dev.ok` and `dev.age_ms`; an `In` point starts at its `initial`.
fn declare_hardware(
    doc: &Doc,
    syms: &mut Syms,
    init: &mut Vec<(usize, f64)>,
) -> Result<(Vec<Hw>, Vec<Vec<String>>), String> {
    let (mut devs, mut all) = (vec![], vec![]);
    for d in &doc.hardware {
        let (spec, exprs) = hw_spec(d)?;
        let name = &spec.name;
        if port_taken(&devs, &spec) {
            return Err(format!(
                "hardware {name}: another `ams` entry has the endpoint {}",
                spec.endpoint
            ));
        }
        let ok = syms.add(&format!("{name}.ok"), "hardware symbol")?;
        let age = syms.add(&format!("{name}.age_ms"), "hardware symbol")?;
        let (mut ins, mut outs) = (vec![], vec![]);
        for p in &spec.points {
            let slot = syms.add(&format!("{name}.{}", p.name), "hardware point")?;
            if p.dir == hw::Dir::In {
                init.push((slot, p.initial));
                ins.push(slot);
            } else {
                outs.push(slot);
            }
        }
        devs.push(Hw {
            spec,
            ins,
            ok,
            age,
            outs,
            dev: None,
        });
        all.push(exprs);
    }
    Ok((devs, all))
}

fn declare_inputs(
    doc: &Doc,
    syms: &mut Syms,
    init: &mut Vec<(usize, f64)>,
) -> Result<HashMap<String, Input>, String> {
    let mut inputs = HashMap::new();
    for (n, d) in &doc.inputs.0 {
        let slot = syms.add(n, "input")?;
        let is_bool = d.is_bool || d.ty == Kind::Binary;
        let dv = match d.default {
            Some(Default_::B(b)) => bit(b),
            Some(Default_::N(x)) => x,
            None => 0.0,
        };
        init.push((slot, if is_bool { bit(dv != 0.0) } else { dv }));
        let top = mode_top(n, d, is_bool)?;
        inputs.insert(
            n.clone(),
            Input {
                slot,
                is_bool,
                min: d.min.or(top.map(|_| 0.0)).unwrap_or(f64::NEG_INFINITY),
                max: d.max.or(top).unwrap_or(f64::INFINITY),
                modes: d.modes.clone(),
            },
        );
    }
    Ok(inputs)
}

/// The load rules for an input's `modes:` list (2 to 16 distinct names, an analog tag, `min`/`max` when given equal to 0
/// and the last index); returns the last index, None when the input has no modes.
fn mode_top(tag: &str, d: &InputDef, is_bool: bool) -> Result<Option<f64>, String> {
    let Some(modes) = &d.modes else {
        return Ok(None);
    };
    let at = format!("input `{tag}`: modes");
    if is_bool {
        return Err(format!(
            "{at} need an analog input; a bool input has only 0 and 1"
        ));
    }
    if !(2..=16).contains(&modes.len()) {
        return Err(format!(
            "{at} take 2 to 16 names, found {}; list each state the tag can name",
            modes.len()
        ));
    }
    mode_names(&at, modes)?;
    let top = (modes.len() - 1) as f64;
    if d.min.is_some_and(|x| x != 0.0) || d.max.is_some_and(|x| x != top) {
        return Err(format!(
            "{at} fix the range to 0..{top}; drop `min`/`max` or set min 0 and max {top}"
        ));
    }
    match d.default {
        Some(Default_::N(x)) if x.fract() != 0.0 || !(0.0..=top).contains(&x) => Err(format!(
            "{at} default {x} must be a whole mode index 0..{top}; use one of the {} positions",
            modes.len()
        )),
        _ => Ok(Some(top)),
    }
}

/// Each mode name is an id and none repeats.
fn mode_names(at: &str, modes: &[String]) -> Result<(), String> {
    for (i, m) in modes.iter().enumerate() {
        if !diagram::is_id(m) {
            return Err(format!(
                "{at} name `{m}` must start with a lowercase letter and use only a-z, 0-9 and _"
            ));
        }
        if modes[..i].contains(m) {
            return Err(format!(
                "{at} name `{m}` appears twice; give each a unique name"
            ));
        }
    }
    Ok(())
}

fn declare_bodies(doc: &Doc, syms: &mut Syms) -> Result<Vec<(usize, usize)>, String> {
    let mut slots = vec![];
    for (n, _) in &doc.bodies.0 {
        slots.push((
            syms.add(&format!("{n}.x"), "body field")?,
            syms.add(&format!("{n}.dir"), "body field")?,
        ));
    }
    Ok(slots)
}

fn declare_lines(doc: &Doc, syms: &mut Syms) -> Result<Vec<[usize; 7]>, String> {
    let mut slots = vec![];
    for (n, _) in &doc.lines.0 {
        let mut s = [0; 7];
        for (i, f) in line::FIELDS.iter().enumerate() {
            s[i] = syms.add(&format!("{n}.{f}"), "line field")?;
        }
        slots.push(s);
    }
    Ok(slots)
}

/// The junction heads and pipe flows of the pipe network.
fn declare_water(doc: &Doc, syms: &mut Syms) -> Result<(), String> {
    for name in doc.water.iter().flat_map(water::Def::symbols) {
        syms.add(&name, "water symbol")?;
    }
    Ok(())
}

/// Only outputs with an `expr` own a slot; the rest republish the input/state/param of that name, or a symbol of the
/// pipe network, declared here first.
fn declare_outputs(doc: &Doc, syms: &mut Syms) -> Result<Vec<Option<usize>>, String> {
    declare_water(doc, syms)?;
    doc.outputs
        .0
        .iter()
        .map(|(n, o)| o.expr.as_ref().map(|_| syms.add(n, "output")).transpose())
        .collect()
}

fn check_power_options(pd: &PowerDef) -> Result<(), String> {
    if pd.tags.as_deref().is_some_and(|t| t != "pypower") {
        return Err("power.tags: only `pypower` is supported".into());
    }
    if pd.resolve.as_deref().is_some_and(|t| t != "on_change") {
        return Err("power.resolve: only `on_change` is supported".into());
    }
    if pd.vmin.is_some() || pd.vmax.is_some() {
        return Err("power.vmin and power.vmax apply only to a feeder. A balanced case uses the VMIN and VMAX of each bus.".into());
    }
    Ok(())
}

fn power_islands(pd: &PowerDef) -> Result<Islands, String> {
    match pd.islands.as_deref() {
        None | Some("deenergize") => Ok(Islands::Deenergize),
        Some("fail") => Ok(Islands::Fail),
        Some("blackout") => Ok(Islands::Blackout),
        Some(o) => Err(format!(
            "power.islands: `{o}` (expected fail | deenergize | blackout)"
        )),
    }
}

fn power_case(pd: &PowerDef, dir: Option<&Path>) -> Result<case::Case, String> {
    match (&pd.case, &pd.inline) {
        (Some(f), None) => case::load_file(&beside(f, dir)),
        (None, Some(i)) => i.to_case().map_err(|e| format!("power.inline: {e}")),
        _ => Err("power: exactly one of case, inline or feeder is required".into()),
    }
}

/// The balanced-only keys a feeder refuses, each named in its error.
fn feeder_refuses(pd: &PowerDef) -> Result<(), String> {
    let set = [
        ("islands", pd.islands.is_some()),
        ("dc_fallback", pd.dc_fallback),
        ("enforce_q_lims", pd.enforce_q_lims),
        ("ramp", pd.ramp.is_some()),
        ("tags", pd.tags.is_some()),
        ("short_circuit", pd.short_circuit.is_some()),
    ];
    match set.iter().find(|s| s.1) {
        Some((key, _)) => Err(format!("power.{key} does not apply to a feeder")),
        None => Ok(()),
    }
}

/// The feeder's voltage limits: `power.vmin` and `power.vmax`, Range A where absent.
fn feeder_limits(pd: &PowerDef) -> Result<(f64, f64), String> {
    let (vmin, vmax) = (
        pd.vmin.unwrap_or(feeder::RANGE_A.0),
        pd.vmax.unwrap_or(feeder::RANGE_A.1),
    );
    if vmin.is_finite() && vmax.is_finite() && 0.0 < vmin && vmin < vmax {
        Ok((vmin, vmax))
    } else {
        Err(format!(
            "power.vmin {vmin} and power.vmax {vmax}: need 0 < vmin < vmax"
        ))
    }
}

/// The file `f` of a model whose folder is `dir`.
fn beside(f: &str, dir: Option<&Path>) -> PathBuf {
    dir.map(|d| d.join(f)).unwrap_or_else(|| f.into())
}

/// What is inside the feeder that a model names, `None` when it has no feeder. Only the feeder file is read.
pub fn feeder_picture(yaml: &str, dir: Option<&Path>) -> Result<Option<feeder::Picture>, String> {
    let Some(pd) = parse_doc(yaml)?.power else {
        return Ok(None);
    };
    let Some(f) = &pd.feeder else {
        return Ok(None);
    };
    let limits = feeder_limits(&pd)?;
    let file = feeder::read(&beside(f, dir))?;
    Ok(Some(feeder::picture(&file, limits)))
}

/// The feeder named by `power.feeder`, read and assembled.
fn power_feeder(pd: &PowerDef, f: &str, dir: Option<&Path>) -> Result<Box<dyn Grid>, String> {
    if pd.case.is_some() || pd.inline.is_some() {
        return Err("power: exactly one of case, inline or feeder is required".into());
    }
    feeder_refuses(pd)?;
    let path = beside(f, dir);
    let file = feeder::read(&path)?;
    let mut fd = feeder::Feeder::new(file).map_err(|e| format!("{}: {e}", path.display()))?;
    fd.vlim = feeder_limits(pd)?;
    Ok(Box::new(fd))
}

/// Bus numbers of the `load-1_bus-N` / `shunt-1_bus-N` devices named by `power.drive` targets.
fn drive_devices(pd: &PowerDef) -> (Vec<i64>, Vec<i64>) {
    let (mut loads, mut shunts) = (vec![], vec![]);
    for (k, _) in &pd.drive.0 {
        let dev = k.rsplit_once('.').map_or(k.as_str(), |x| x.0);
        let num = |p: &str| dev.strip_prefix(p).and_then(|n| n.parse::<i64>().ok());
        if let Some(n) = num("load-1_bus-") {
            loads.push(n);
        } else if let Some(n) = num("shunt-1_bus-") {
            shunts.push(n);
        }
    }
    (loads, shunts)
}

/// The power model and the value slot of each of its tags.
type PowerBuilt = (Box<dyn Grid>, Vec<usize>, Vec<usize>);

/// The balanced case, its islands and ramp options.
fn power_balanced(pd: &PowerDef, dir: Option<&Path>) -> Result<Box<dyn Grid>, String> {
    check_power_options(pd)?;
    let islands = power_islands(pd)?;
    let cs = power_case(pd, dir)?;
    let (loads, shunts) = drive_devices(pd);
    let mut p = Power::new_with(
        cs,
        islands,
        (pd.dc_fallback, pd.enforce_q_lims),
        &loads,
        &shunts,
    )
    .map_err(|e| format!("power: {e}"))?;
    if let Some(r) = &pd.ramp {
        p.enable_ramp(r.rate, &r.gens.0)
            .map_err(|e| format!("power: {e}"))?;
    }
    if let Some(d) = &pd.short_circuit {
        p.set_short_circuit(d.grid.clone().unwrap_or_default(), &d.gens.0, &d.branches.0)?;
    }
    Ok(Box::new(p))
}

/// The case and tag vocabulary; every power tag gets a slot so expressions can read it.
fn build_power(
    doc: &Doc,
    dir: Option<&Path>,
    syms: &mut Syms,
) -> Result<Option<PowerBuilt>, String> {
    let Some(pd) = &doc.power else {
        return Ok(None);
    };
    // a feeder diagram's errors name its block, so the canvas can mark it
    let at = |e: String| match &doc.feeder_block {
        Some(id) => format!("block {id}: {e}"),
        None => e,
    };
    let p = match &pd.feeder {
        Some(f) => power_feeder(pd, f, dir).map_err(at)?,
        None => power_balanced(pd, dir)?,
    };
    let slots = (0..p.n_tags())
        .map(|i| syms.add(p.tag_name(i), "power tag"))
        .collect::<Result<_, _>>()
        .map_err(at)?;
    let island_slots = (p.island_symbols().iter())
        .map(|n| syms.add(n, "island symbol"))
        .collect::<Result<_, _>>()?;
    Ok(Some((p, slots, island_slots)))
}

/// A state advances either by an ODE or by moving toward a target.
enum Dynamics {
    Ode(Ode),
    Toward(TowardState),
}

fn compile_state(
    (n, d): &(String, StateDef),
    slot: usize,
    syms: &Syms,
    v: &mut [f64],
) -> Result<Dynamics, String> {
    v[slot] = comp(syms, &d.init.text(), &format!("state {n} init"))?.eval(v); // may use params
    match (&d.ode, &d.toward) {
        (Some(f), None) => Ok(Dynamics::Ode(Ode {
            slot,
            f: comp(syms, &f.text(), &format!("state {n} ode"))?,
        })),
        (None, Some(t)) => Ok(Dynamics::Toward(TowardState {
            slot,
            target: comp(syms, &t.target.text(), &format!("state {n} toward.target"))?,
            rate: comp(syms, &t.rate.text(), &format!("state {n} toward.rate"))?,
        })),
        _ => Err(format!(
            "state {n}: exactly one of `ode` or `toward` is required"
        )),
    }
}

fn state_bound(d: &StateDef, slot: usize) -> Option<Bound> {
    (d.min.is_some() || d.max.is_some()).then(|| Bound {
        slot,
        min: d.min.unwrap_or(f64::NEG_INFINITY),
        max: d.max.unwrap_or(f64::INFINITY),
    })
}

type StateParts = (Vec<Ode>, Vec<TowardState>, Vec<Bound>);

fn compile_states(
    doc: &Doc,
    slots: &[usize],
    syms: &Syms,
    v: &mut [f64],
) -> Result<StateParts, String> {
    let (mut odes, mut towards, mut bounds) = (vec![], vec![], vec![]);
    for (st, &slot) in doc.states.0.iter().zip(slots) {
        match compile_state(st, slot, syms, v)? {
            // a zero derivative (the close_angle latch) holds its value: left out, it costs RK4 no evaluations
            Dynamics::Ode(o) if matches!(o.f, Node::Num(x) if x == 0.0) => {}
            Dynamics::Ode(o) => odes.push(o),
            Dynamics::Toward(t) => towards.push(t),
        }
        bounds.extend(state_bound(&st.1, slot));
    }
    Ok((odes, towards, bounds))
}

/// `Doc::resets` against the slot table; lowering only names states it declared.
fn compile_resets(doc: &Doc, syms: &Syms) -> Result<Vec<(usize, Node, Node)>, String> {
    (doc.resets.iter())
        .map(|(s, when, val)| {
            let ctx = format!("state {s} reset");
            Ok((syms.map[s], comp(syms, when, &ctx)?, comp(syms, val, &ctx)?))
        })
        .collect()
}

fn compile_bodies(
    doc: &Doc,
    slots: &[(usize, usize)],
    syms: &Syms,
    v: &mut [f64],
) -> Result<Vec<Body>, String> {
    let mut bodies = vec![];
    for ((n, d), &(x, dir)) in doc.bodies.0.iter().zip(slots) {
        v[x] = d.init.x;
        v[dir] = d.init.dir;
        let barriers = (d.barriers.iter())
            .map(|b| Ok((b.at, comp(syms, &b.open, &format!("body {n} barrier"))?)))
            .collect::<Result<_, String>>()?;
        bodies.push(Body {
            x,
            dir,
            speed: comp(syms, &d.speed.text(), &format!("body {n} speed"))?,
            barriers,
            bounce: d.bounce,
        });
    }
    Ok(bodies)
}

/// The slot of a line's coordinate, which must be a state.
fn line_coord(doc: &Doc, syms: &Syms, d: &LineDef) -> Result<usize, String> {
    let states = || doc.states.0.iter().map(|(k, _)| k.as_str());
    if !states().any(|k| k == d.coord) {
        let hint = did_you_mean(&d.coord, states());
        return Err(format!("coord `{}` is not a state{hint}", d.coord));
    }
    Ok(syms.map[&d.coord])
}

/// A line's capacity, pitch and window, with their defaults, each checked.
fn line_size(d: &LineDef) -> Result<(usize, f64, f64), String> {
    if !(d.length.is_finite() && d.length > 0.0) {
        return Err("length must be a number > 0".into());
    }
    let cap = d.capacity.unwrap_or(64);
    if !(1..=4096).contains(&cap) {
        return Err(format!("capacity must be 1 to 4096, found {cap}"));
    }
    let pitch = d.pitch.unwrap_or(d.length / cap as f64);
    let window = d.window.unwrap_or(pitch);
    for (what, x) in [("pitch", pitch), ("window", window)] {
        if !(x.is_finite() && x > 0.0) {
            return Err(format!("{what} must be a number > 0"));
        }
    }
    Ok((cap as usize, pitch, window))
}

fn compile_lines(
    doc: &Doc,
    slots: &[[usize; 7]],
    syms: &Syms,
    v: &[f64],
) -> Result<Vec<LineRt>, String> {
    let mut lines = vec![];
    for ((n, d), &s) in doc.lines.0.iter().zip(slots) {
        let at = format!("line `{n}`");
        let coord = line_coord(doc, syms, d).map_err(|e| format!("{at}: {e}"))?;
        let (cap, pitch, window) = line_size(d).map_err(|e| format!("{at}: {e}"))?;
        lines.push(LineRt {
            line: line::Line::new(cap, d.length, pitch, window, v[coord]),
            coord,
            put: comp(syms, &d.put.text(), &format!("{at} put"))?,
            slots: s,
        });
    }
    Ok(lines)
}

/// The bodies and the transport lines: the parts of a model that move things along.
fn compile_motion(
    doc: &Doc,
    decl: &Decl,
    syms: &Syms,
    v: &mut [f64],
) -> Result<(Vec<Body>, Vec<LineRt>), String> {
    let bodies = compile_bodies(doc, &decl.bodies, syms, v)?;
    Ok((bodies, compile_lines(doc, &decl.lines, syms, v)?))
}

/// Expression outputs, compiled and put in dependency order.
fn compile_outputs(doc: &Doc, decl: &Decl, syms: &Syms) -> Result<Vec<(usize, Cached)>, String> {
    let slots = &decl.outs;
    let mut exprs: Vec<(usize, Node)> = vec![];
    for (h, es) in decl.hw.iter().zip(&decl.hw_exprs) {
        let names = h.spec.points.iter().filter(|p| p.dir == hw::Dir::Out);
        for ((slot, e), p) in h.outs.iter().zip(es).zip(names) {
            exprs.push((
                *slot,
                comp(syms, e, &format!("hardware {}.{}", h.spec.name, p.name))?,
            ));
        }
    }
    for ((n, o), slot) in doc.outputs.0.iter().zip(slots) {
        if let (Some(e), Some(s)) = (&o.expr, slot) {
            exprs.push((*s, comp(syms, &e.text(), &format!("output {n}"))?));
        }
    }
    let mut order = order_outputs(exprs, syms)?;
    let mut pool = vec![];
    order
        .iter_mut()
        .for_each(|(_, n)| n.share_islands(&mut pool));
    Ok(order
        .into_iter()
        .map(|(s, n)| (s, Cached::new(n)))
        .collect())
}

type Solved = (Vec<(usize, Cached)>, Option<water::Rt>);

/// What `settle` runs: the expression outputs and the pipe network.
fn compile_solved(doc: &Doc, decl: &Decl, syms: &Syms) -> Result<Solved, String> {
    let new = |d| water::Rt::new(d, &syms.map, |e, ctx| comp(syms, e, ctx));
    let water = doc.water.as_ref().map(new).transpose()?;
    Ok((compile_outputs(doc, decl, syms)?, water))
}

/// Refused write tags: the wire-driven ones plus each slack unit's `mw` (the solver sets it).
fn refusals(doc: &Doc, power: Option<&PowerRt>) -> Vec<(String, String)> {
    let slack = power.iter().flat_map(|p| p.pw.slack_mw_tags()).map(|tag| {
        let why =
            format!("`{tag}` is read-only: slack generator, its output is the power-flow balance");
        (tag, why)
    });
    doc.driven.iter().cloned().chain(slack).collect()
}

/// Power at run time: `target = expr` drive entries, evaluated in declaration order.
fn build_runtime(
    power: Option<PowerBuilt>,
    doc: &Doc,
    syms: &Syms,
    v: &mut [f64],
) -> Result<Option<PowerRt>, String> {
    let (Some((pw, slots, island_slots)), Some(pd)) = (power, &doc.power) else {
        return Ok(None);
    };
    let mut drive = vec![];
    for (k, e) in &pd.drive.0 {
        let ti = (pw.tag_index(k)).ok_or(format!("power.drive: `{k}` is not a power tag"))?;
        if !pw.writable(ti) {
            return Err(format!("power.drive: `{k}` is read-only"));
        }
        drive.push((ti, comp(syms, &e.text(), &format!("power.drive {k}"))?));
    }
    let rt = PowerRt {
        pw,
        slots,
        island_slots,
        drive,
        max_interval: pd.max_interval.unwrap_or(1.0),
        last_solve: 0.0,
        dirty: true,
        refused: Default::default(),
    };
    rt.sync(v);
    Ok(Some(rt))
}

/// Everything a client can read: outputs (declaration order), then power tags, optionally reordered.
fn build_published(
    doc: &Doc,
    out_slots: &[Option<usize>],
    syms: &Syms,
    power: Option<&PowerRt>,
) -> Result<Vec<(String, Kind, usize)>, String> {
    let mut published = vec![];
    for ((n, o), slot) in doc.outputs.0.iter().zip(out_slots) {
        let s = match slot {
            Some(s) => *s,
            None => *syms.map.get(n).ok_or(format!(
                "output {n}: no expr and no input/state/param of that name"
            ))?,
        };
        published.push((n.clone(), o.ty, s));
    }
    let tags = power.into_iter().flat_map(|p| {
        (p.slots.iter().enumerate())
            .map(|(i, &s)| (p.pw.tag_name(i).to_string(), p.pw.tag_kind(i), s))
    });
    match &doc.publish_order {
        Some(order) if doc.feeder_block.is_some() => {
            Ok(reorder(published, order)?.into_iter().chain(tags).collect())
        }
        Some(order) => {
            published.extend(tags);
            reorder(published, order)
        }
        None => {
            published.extend(tags);
            Ok(published)
        }
    }
}

fn reorder(
    published: Vec<(String, Kind, usize)>,
    order: &[String],
) -> Result<Vec<(String, Kind, usize)>, String> {
    order
        .iter()
        .map(|t| {
            (published.iter().find(|p| &p.0 == t).cloned()).ok_or_else(|| {
                let hint = did_you_mean(t, published.iter().map(|p| p.0.as_str()));
                format!("publish_order: unknown output `{t}`{hint}")
            })
        })
        .collect()
}

/// The `helics:` section must name real tags, and needs the `helics` feature.
fn check_helics(m: &Model) -> Result<(), String> {
    let Some(h) = &m.helics else { return Ok(()) };
    if !cfg!(feature = "helics") {
        return Err("model: has a helics: section but this build has no `helics` feature".into());
    }
    h.plan(m, "ferrofire").map(drop)
}

impl Model {
    pub fn load(yaml: &str) -> Result<Model, String> {
        Model::load_in(yaml, None)
    }

    /// `dir`: where a relative `power.case` path is resolved (the model file's directory).
    pub fn load_in(yaml: &str, dir: Option<&Path>) -> Result<Model, String> {
        Model::load_for(yaml, dir, false)
    }

    /// `load_in` for a studio run: each plc variable also gets the force tags `<block>.force.<var>` and
    /// `<block>.forceval.<var>`.
    pub fn load_for_run(yaml: &str, dir: Option<&Path>) -> Result<Model, String> {
        Model::load_for(yaml, dir, true)
    }

    fn load_for(yaml: &str, dir: Option<&Path>, run: bool) -> Result<Model, String> {
        let doc = parse_doc_for(yaml, run)?;
        let mut syms = Syms::default();
        let decl = declare(&doc, &mut syms)?;
        let power = build_power(&doc, dir, &mut syms)?;
        let mut m = Model::compile(&doc, decl, power, &syms)?;
        m.settle(m.dt)?;
        m.seed(&doc, &syms)?;
        m.power_update();
        m.settle(m.dt)?;
        check_helics(&m)?;
        Ok(m)
    }

    /// Set each seeded state from the outputs as first evaluated, then evaluate again.
    fn seed(&mut self, doc: &Doc, syms: &Syms) -> Result<(), String> {
        for (s, e) in &doc.seeds {
            self.v[syms.map[s]] = comp(syms, e, &format!("state {s} init"))?.eval(&self.v);
        }
        if !doc.seeds.is_empty() {
            self.settle(self.dt)?;
        }
        Ok(())
    }

    /// Compile every expression against the slot table; the model starts at t = 0 with initial values in place.
    fn compile(
        doc: &Doc,
        decl: Decl,
        power: Option<PowerBuilt>,
        syms: &Syms,
    ) -> Result<Model, String> {
        let mut v = initial_values(syms.n, &decl.init);
        let (odes, towards, bounds) = compile_states(doc, &decl.states, syms, &mut v)?;
        let resets = compile_resets(doc, syms)?;
        let (bodies, lines) = compile_motion(doc, &decl, syms, &mut v)?;
        let (eval_order, water) = compile_solved(doc, &decl, syms)?;
        let power = build_runtime(power, doc, syms, &mut v)?;
        let published = build_published(doc, &decl.outs, syms, power.as_ref())?;
        let driven = refusals(doc, power.as_ref());
        let island_angles = (doc.island_angles.iter())
            .map(|(dev, st)| {
                let g = (power.as_ref()).and_then(|p| p.pw.gen_index(dev));
                Ok((
                    g.ok_or(format!("island angle: no generator `{dev}`"))?,
                    syms.map[st],
                ))
            })
            .collect::<Result<_, String>>()?;
        Ok(Model {
            dt: doc.dt,
            publish_rate: doc.publish_rate,
            publish_full_rate: doc.publish_full_rate,
            publish_slices: doc.publish_slices.clone(),
            helics: doc.helics.clone(),
            time: 0.0,
            substeps: doc.substeps,
            v,
            names: syms.map.clone(),
            inputs: decl.inputs,
            odes,
            towards,
            bounds,
            resets,
            bodies,
            lines,
            eval_order,
            island_memo: Default::default(),
            by_name: published
                .iter()
                .enumerate()
                .map(|(i, p)| (p.0.clone(), i))
                .collect(),
            published,
            power,
            water,
            island_angles,
            power_written: false,
            driven,
            held: Held::default(),
            past: None,
            hardware: decl.hw,
            kinds: doc.kinds.iter().cloned().collect(),
            edges: doc.edges.clone(),
        })
    }

    /// Take over `old`'s run, so a model compiled from edited ladder programs goes on where `old` was. All else in the
    /// two diagrams must be the same (the caller checks). Values (by symbol name), time, the power solver, transport
    /// lines and hardware devices move over. What is new starts as at load; a new edge contact memory takes its
    /// variable's value now, so a value that is already there is no edge. An error leaves both models as they were.
    // ponytail: `held` (the publishers' last finite values) stays behind; move it when a publisher adopts.
    pub fn adopt(&mut self, old: &mut Model) -> Result<(), String> {
        self.adopt_power(old)?;
        let fresh = self.adopt_values(old);
        self.time = old.time;
        for (new, was) in self.lines.iter_mut().zip(&mut old.lines) {
            std::mem::swap(&mut new.line, &mut was.line);
        }
        for h in &mut self.hardware {
            let was = old.hardware.iter_mut().find(|o| o.spec.name == h.spec.name);
            h.dev = was.and_then(|o| o.dev.take());
        }
        self.eval();
        for (held, var) in fresh {
            self.v[held] = bit(self.v[var] != 0.0);
        }
        // the pipe network is solved again: `old`'s heads and flows are only the starting point
        self.settle_or_keep(self.dt);
        Ok(())
    }

    /// The values `old` has under the same name and kind, and its edge memories. Returns (memory, variable) of each new
    /// edge contact, to set once the values are evaluated.
    fn adopt_values(&mut self, old: &Model) -> Vec<(usize, usize)> {
        for (name, &s) in &self.names {
            match old.names.get(name) {
                Some(&o) if old.kinds.get(name) == self.kinds.get(name) => self.v[s] = old.v[o],
                _ => {}
            }
        }
        // edge memory goes by key, not by name: a rung added above moves a contact to another name
        let was: HashMap<&str, f64> = (old.edges.iter())
            .map(|e| (e.key.as_str(), old.v[old.names[&e.held]]))
            .collect();
        let mut fresh = vec![];
        for e in &self.edges {
            let held = self.names[&e.held];
            match was.get(e.key.as_str()) {
                Some(&x) => self.v[held] = x,
                None => fresh.push((held, self.names[&e.var])),
            }
        }
        fresh
    }

    /// The solver (its warm start, ramps and breakers) moves over; it must have the tags this model compiled against.
    fn adopt_power(&mut self, old: &mut Model) -> Result<(), String> {
        let tags = |m: &Model| -> Vec<String> {
            // one slot per power tag
            (m.power.iter())
                .flat_map(|p| p.slots.iter().enumerate().map(|(i, _)| p.pw.tag_name(i)))
                .map(String::from)
                .collect()
        };
        if tags(self) != tags(old) {
            return Err("the power case changed since the run started: restart the run".into());
        }
        if let (Some(new), Some(was)) = (self.power.as_mut(), old.power.as_mut()) {
            std::mem::swap(&mut new.pw, &mut was.pw);
            std::mem::swap(&mut new.refused, &mut was.refused);
            (new.last_solve, new.dirty) = (was.last_solve, was.dirty);
        }
        Ok(())
    }

    /// Open every hardware device and start exchanging values with it (one I/O thread each; the tick never waits on one). Until
    /// this is called a device's `In` points read their `initial`, `ok` reads 0 and nothing is opened: only `ferrofire run` and
    /// an armed studio run call it.
    pub fn enable_hardware(&mut self) {
        for h in self.hardware.iter_mut().filter(|h| h.dev.is_none()) {
            h.dev = Some(Device::spawn(h.spec.clone()));
        }
    }

    /// The hardware devices the model declares, as the run would open them.
    pub fn hardware_specs(&self) -> Vec<DeviceSpec> {
        self.hardware.iter().map(|h| h.spec.clone()).collect()
    }

    /// Whether hardware devices are open (`enable_hardware`).
    pub fn drives_hardware(&self) -> bool {
        self.hardware.iter().any(|h| h.dev.is_some())
    }

    /// How many hardware devices the model declares.
    pub fn hardware_count(&self) -> usize {
        self.hardware.len()
    }

    /// Write every output's `safe` value and close the devices.
    pub fn stop_hardware(&mut self) {
        for h in &mut self.hardware {
            h.dev = None;
        }
    }

    /// Write every output's `safe` value and stop writing; the devices stay open and keep being read.
    /// Whether every device has them written; a device that is down gets them when it is back (see `hardware_disarmed`).
    pub fn disarm_hardware(&mut self) -> bool {
        // every device is asked, even after one that is down
        (self.hardware.iter())
            .filter_map(|h| h.dev.as_ref())
            .map(Device::disarm)
            .collect::<Vec<_>>()
            .into_iter()
            .all(|ok| ok)
    }

    /// Whether every device has its safe values written, without asking or waiting.
    pub fn hardware_disarmed(&self) -> bool {
        (self.hardware.iter())
            .filter_map(|h| h.dev.as_ref())
            .all(Device::is_disarmed)
    }

    /// Take the devices' latest inputs, `ok` and `age_ms` into their slots and re-evaluate the outputs that read them.
    fn hardware_in(&mut self) {
        for (h, dev) in self
            .hardware
            .iter()
            .filter_map(|h| Some((h, h.dev.as_ref()?)))
        {
            let r = dev.latest();
            for (s, x) in h.ins.iter().zip(&r.values) {
                self.v[*s] = *x;
            }
            self.v[h.ok] = bit(r.ok);
            self.v[h.age] = r.age_ms;
        }
        if self.drives_hardware() {
            self.eval();
        }
    }

    /// Hand each device the current value of its `Out` points.
    fn hardware_out(&self) {
        for h in &self.hardware {
            if let Some(d) = &h.dev {
                d.put(&h.outs.iter().map(|s| self.v[*s]).collect::<Vec<_>>());
            }
        }
    }

    /// Published tags in publish order with their wire type.
    pub fn tags(&self) -> impl Iterator<Item = (&str, Kind)> {
        self.published.iter().map(|(n, k, _)| (n.as_str(), *k))
    }

    fn eval(&mut self) {
        // every input of an island sum is final before it is read, so one island's sum is found once for the pass
        self.island_memo.clear();
        for (slot, f) in &mut self.eval_order {
            self.v[*slot] = f.eval_in(&self.v, &mut self.island_memo);
        }
    }

    /// `eval`, then the water solve and a second `eval` when the model has a pipe network.
    fn settle(&mut self, dt: f64) -> Result<(), String> {
        self.eval();
        if let Some(w) = &self.water {
            w.solve(&mut self.v, dt)?;
            self.eval();
        }
        Ok(())
    }

    /// `settle` on a running model, where a network with no solution keeps its last values.
    fn settle_or_keep(&mut self, dt: f64) {
        self.eval();
        if let Some(w) = self.water.as_mut() {
            w.solve_or_keep(&mut self.v, dt);
            self.eval();
        }
    }

    fn wire(&self, k: Kind, x: f64) -> Value {
        if k == Kind::Binary {
            Value::Binary(x != 0.0)
        } else {
            Value::Analog(x)
        }
    }

    /// Latch one write: a model input, else a writable power tag. False when the tag is neither.
    fn apply_write(&mut self, tag: &str, val: Value) -> bool {
        let x = match val {
            Value::Analog(x) => x,
            Value::Binary(b) => bit(b),
        };
        if let Some(i) = self.inputs.get(tag) {
            self.v[i.slot] = if i.is_bool { bit(x != 0.0) } else { x };
            return true;
        }
        if self.write_refusal(tag).is_some() {
            return false;
        }
        let Some(p) = self.power.as_mut() else {
            return false;
        };
        let Some(i) = p.pw.tag_index(tag).filter(|&i| p.pw.writable(i)) else {
            return false;
        };
        if p.pw.check(i, x).is_err() {
            return false;
        }
        p.pw.set(i, x);
        p.dirty = true;
        self.power_written = true; // `apply_writes` syncs the values once, after the whole batch
        true
    }

    /// Latch writes into inputs. Returns the tags that are not inputs (they are ignored). Boolean inputs latch 0/1.
    pub fn apply_writes(&mut self, writes: &[(String, Value)]) -> Vec<String> {
        let mut rejected = vec![];
        for (tag, val) in writes {
            if !self.apply_write(tag, *val) {
                rejected.push(tag.clone());
            }
        }
        if rejected.len() < writes.len() {
            if std::mem::take(&mut self.power_written) {
                if let Some(p) = self.power.as_ref() {
                    p.sync(&mut self.v);
                }
            }
            self.settle_or_keep(self.dt);
        }
        rejected
    }

    /// Why a write to `tag` is refused: a wire drives it, or it is the slack's `mw` (version 2 models only; a version 1 `drive` tag stays as is).
    pub fn write_refusal(&self, tag: &str) -> Option<String> {
        self.driven.iter().find(|d| d.0 == tag).map(|d| d.1.clone())
    }

    /// The wire type and limits a write to `tag` is judged by (None when the tag is not published or is driven).
    pub fn write_spec(&self, tag: &str) -> Option<WriteSpec> {
        if let Some(i) = self.inputs.get(tag) {
            let kind = if i.is_bool {
                Kind::Binary
            } else {
                Kind::Analog
            };
            return Some(WriteSpec {
                kind,
                min: i.min,
                max: i.max,
                modes: i.modes.is_some(),
            });
        }
        let (_, kind, _) = &self.published[*self.by_name.get(tag)?];
        if self.write_refusal(tag).is_some() {
            return None;
        }
        let (min, max) = (self.power.as_ref())
            .and_then(|p| Some(p.pw.limits(p.pw.tag_index(tag)?)))
            .unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
        Some(WriteSpec {
            kind: *kind,
            min,
            max,
            modes: false,
        })
    }

    /// The power model's effective case now, for `power::analyze`.
    pub fn power_snapshot(&self) -> Result<crate::power::Snap, &'static str> {
        let p = self.power.as_ref().ok_or(crate::power::analyze::NO_POWER)?;
        Ok(p.pw.snapshot())
    }

    /// The power writes as `(tag index, value)`. `Ok(None)`: no power model, or a tag outside it. A wire that drives a power tag does not hold it here.
    fn power_writes(
        &self,
        writes: &[(String, Value)],
    ) -> Result<Option<Vec<(usize, f64)>>, String> {
        let Some(p) = &self.power else {
            return Ok(None);
        };
        let Some(ix) = (writes.iter())
            .map(|(t, _)| p.pw.tag_index(t))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let mut w = Vec::with_capacity(writes.len());
        for ((tag, v), i) in writes.iter().zip(ix) {
            if !p.pw.writable(i) {
                return Err(format!("`{tag}` is a read-only power tag"));
            }
            w.push((
                i,
                match *v {
                    Value::Analog(x) => x,
                    Value::Binary(b) => bit(b),
                },
            ));
        }
        Ok(Some(w))
    }

    /// The live snapshot and the snapshot with `writes` applied on a copy (see `Grid::scenario`).
    /// `Ok(None)`: no power model, a feeder, or a write to a tag outside the power model, so the scenario runs offline.
    pub fn power_scenario(
        &self,
        writes: &[(String, Value)],
    ) -> Result<Option<(crate::power::Snapshot, crate::power::Snapshot)>, String> {
        let Some(w) = self.power_writes(writes)? else {
            return Ok(None);
        };
        Ok(self.power.as_ref().and_then(|p| p.pw.scenario(&w)))
    }

    /// A copy of the balanced power model and `writes` mapped to its tag indexes, for a fix search.
    /// `Ok(None)`: no power model, a feeder, or a tag outside the power model.
    #[allow(clippy::type_complexity)]
    pub fn power_copy(
        &self,
        writes: &[(String, Value)],
    ) -> Result<Option<(crate::power::Power, Vec<(usize, f64)>)>, String> {
        let Some(w) = self.power_writes(writes)? else {
            return Ok(None);
        };
        Ok(self
            .power
            .as_ref()
            .and_then(|p| p.pw.balanced())
            .map(|c| (c, w)))
    }

    /// Iterations the last power solve took (a feeder only).
    pub fn iterations(&self) -> Option<usize> {
        self.power.as_ref()?.pw.iterations()
    }

    /// Times of one refactor, solve and derive of a feeder (see `Grid::cost`).
    pub fn grid_cost(&mut self) -> Result<Option<Cost>, String> {
        self.power.as_mut().map_or(Ok(None), |p| p.pw.cost())
    }

    /// The names of an input tag's values (index = wire value), when it has them.
    pub fn input_modes(&self, tag: &str) -> Option<&[String]> {
        self.inputs.get(tag)?.modes.as_deref()
    }

    /// The model's input tags (what a write can set besides writable power tags).
    pub fn input_tags(&self) -> impl Iterator<Item = &str> {
        self.inputs.keys().map(String::as_str)
    }

    /// Publish the inputs too, by name after the other tags. A provider takes a write only to a published tag, so a range
    /// whose RTU writes an input has it published.
    pub fn publish_inputs(&mut self) {
        let hidden = |t: &&String| !self.by_name.contains_key(*t);
        let mut tags: Vec<String> = self.inputs.keys().filter(hidden).cloned().collect();
        tags.sort();
        for tag in tags {
            let i = &self.inputs[&tag];
            let kind = [Kind::Analog, Kind::Binary][usize::from(i.is_bool)];
            self.by_name.insert(tag.clone(), self.published.len());
            self.published.push((tag, kind, i.slot));
        }
    }

    /// True when a write to `tag` would be accepted (a model input, or a writable power tag).
    pub fn writable(&self, tag: &str) -> bool {
        self.inputs.contains_key(tag)
            || self.write_refusal(tag).is_none()
                && self
                    .power
                    .as_ref()
                    .is_some_and(|p| p.pw.tag_index(tag).is_some_and(|i| p.pw.writable(i)))
    }

    pub fn get(&self, tag: &str) -> Option<Value> {
        let (_, k, s) = &self.published[*self.by_name.get(tag)?];
        Some(self.wire(*k, self.v[*s]))
    }

    /// True for a feeder with regulator or capacitor controls.
    pub fn controlled(&self) -> bool {
        self.power.as_ref().is_some_and(|p| p.pw.controlled())
    }

    /// False while the power solve is failing (`bus-alert` raised); true for a model without a power section.
    pub fn converged(&self) -> bool {
        self.power.as_ref().is_none_or(|p| p.pw.converged())
    }

    /// Any compiled symbol's current value (a published tag, a lowered `block.port`, a state), binary as 0 or 1.
    pub fn peek(&self, name: &str) -> Option<f64> {
        self.names.get(name).map(|&s| self.v[s])
    }

    /// A condition over the same names, in the expression language of the model file.
    pub fn condition(&self, text: &str) -> Result<Node, String> {
        compile(text, &self.names).map_err(|e| format!("`{text}` {e}"))
    }

    /// Whether `condition` is true of the values as they are.
    pub fn holds(&self, condition: &Node) -> bool {
        condition.eval(&self.v) != 0.0
    }

    /// `v`, a value of `tag`, as the publish side sends it: not finite becomes what `held` last saw.
    pub fn held_value(&self, tag: &str, v: Value) -> Value {
        match v {
            Value::Analog(x) if !x.is_finite() => {
                let last = self.by_name.get(tag).and_then(|&i| self.held.0.get(i));
                Value::Analog(last.map_or(0.0, |h| h.0))
            }
            v => v,
        }
    }

    /// All published tags at the current instant.
    pub fn snapshot(&self) -> Vec<(&str, Value)> {
        self.published
            .iter()
            .map(|(n, k, s)| (n.as_str(), self.wire(*k, self.v[*s])))
            .collect()
    }

    /// Write the current value of every published tag into the start of `dst`, in `snapshot` order, and leave the names
    /// alone. Returns how many it wrote. `dst` must hold at least that many entries.
    pub fn fill_values(&self, dst: &mut [(String, Value)]) -> usize {
        debug_assert!(dst.len() >= self.published.len());
        for ((_, k, s), d) in self.published.iter().zip(&mut *dst) {
            d.1 = self.wire(*k, self.v[*s]);
        }
        self.published.len()
    }

    /// ponytail: drive targets are compared and re-set every step (exact compare, 1e-9 abs), so an expression that
    /// changes continuously re-solves every step; add a drive tolerance if a big case is driven by a ramp.
    /// True when it changed any slot of the model (the expression outputs are then stale until the next `eval`).
    fn power_update(&mut self) -> bool {
        let Some(p) = self.power.as_mut() else {
            return false;
        };
        let mut changed = false;
        for (ti, f) in &p.drive {
            let x = f.eval(&self.v);
            if (p.pw.get(*ti) - x).abs() <= 1e-9 {
                continue;
            }
            if let Err(e) = p.pw.check(*ti, x) {
                if p.refused.insert(*ti) {
                    tracing::warn!(
                        "power.drive {}: write of {x} refused: {e}",
                        p.pw.tag_name(*ti)
                    );
                }
            } else {
                p.pw.set(*ti, x);
                p.dirty = true;
                self.v[p.slots[*ti]] = p.pw.get(*ti); // later drive entries may read this one (`load-1_bus-3`.mw)
                changed = true;
            }
        }
        if p.dirty || self.time - p.last_solve >= p.max_interval - 1e-9 {
            p.pw.solve();
            p.dirty = false;
            p.last_solve = self.time;
            p.sync(&mut self.v);
            changed = true;
        }
        changed
    }

    /// One step of `dt`. The expression outputs are current on entry (every public method that moves a value ends
    /// with an `eval`), so the step only evaluates again where something moved.
    pub fn step(&mut self, dt: f64) {
        self.keep_moment();
        self.hardware_in();
        if let Some(p) = self.power.as_mut() {
            p.dirty |= p.pw.advance(dt);
        }
        let mut fresh = !self.power_update();
        // toward states and bodies read the instant-t values; compute first, commit after the ODE advance
        let tw: Vec<f64> = self
            .towards
            .iter()
            .map(|t| {
                let cur = self.v[t.slot];
                move_toward(cur, t.target.eval(&self.v), t.rate.eval(&self.v) * dt)
            })
            .collect();
        let bd: Vec<(f64, f64)> = self.bodies.iter().map(|b| self.body_step(b, dt)).collect();
        let rs: Vec<(usize, f64)> = (self.resets.iter())
            .filter(|r| r.1.eval(&self.v) != 0.0)
            .map(|r| (r.0, r.2.eval(&self.v)))
            .collect();

        self.lines_enter();

        let h = dt / self.substeps as f64;
        for _ in 0..self.substeps {
            self.rk4(h, fresh);
            fresh = false; // later substeps start from the advanced states
        }

        for (t, x) in self.towards.iter().zip(tw) {
            self.v[t.slot] = x;
        }
        for (b, (x, d)) in self.bodies.iter().zip(bd) {
            self.v[b.x] = x;
            self.v[b.dir] = d;
        }
        for b in &self.bounds {
            self.v[b.slot] = self.v[b.slot].clamp(b.min, b.max);
        }
        for (slot, x) in rs {
            self.v[slot] = x;
        }
        self.lines_exit();
        self.feed_island_angles();
        self.time += dt;
        self.settle_or_keep(dt);
        self.hardware_out();
    }

    /// Lines read their put level and coordinate at the instant t, before the states advance.
    fn lines_enter(&mut self) {
        for l in &mut self.lines {
            l.line.step_entry(l.put.eval(&self.v), self.v[l.coord]);
        }
    }

    /// Items leave on the advanced coordinate; the line's slots are refreshed.
    fn lines_exit(&mut self) {
        for l in &mut self.lines {
            l.line.step_exit(self.v[l.coord]);
            for (&s, x) in l.slots.iter().zip(l.line.values()) {
                self.v[s] = x;
            }
        }
    }

    /// Each unit's angle state goes to the power case; the bus angles are published again only if one moved.
    fn feed_island_angles(&mut self) {
        let Some(p) = self.power.as_mut() else {
            return;
        };
        let mut moved = false;
        for &(g, slot) in &self.island_angles {
            moved |= p.pw.set_gen_angle(g, self.v[slot]);
        }
        if moved {
            p.sync(&mut self.v);
        }
    }

    fn body_step(&self, b: &Body, dt: f64) -> (f64, f64) {
        let (x, dir) = (self.v[b.x], self.v[b.dir]);
        let mut nx = x + dir * b.speed.eval(&self.v) * dt;
        for (at, open) in &b.barriers {
            if open.eval(&self.v) == 0.0 {
                nx = barrier_limit(*at, (x, nx), dir);
            }
        }
        match b.bounce {
            Some([lo, hi]) => bounce_at(lo, hi, nx, dir),
            None => (nx, dir),
        }
    }

    // ponytail: toward states/bodies are frozen at instant t inside RK stages; fine for dt <= 0.1 s models.
    /// `fresh`: the expression outputs already match the current values, so stage 1 need not evaluate them.
    fn rk4(&mut self, h: f64, fresh: bool) {
        if self.odes.is_empty() {
            return;
        }
        let y0: Vec<f64> = self.odes.iter().map(|o| self.v[o.slot]).collect();
        let k = |m: &mut Model, y: &[f64], eval: bool| -> Vec<f64> {
            for (o, yi) in m.odes.iter().zip(y) {
                m.v[o.slot] = *yi;
            }
            if eval {
                m.eval();
            }
            m.odes.iter().map(|o| o.f.eval(&m.v)).collect()
        };
        let at = |y: &[f64], d: &[f64], s: f64| -> Vec<f64> {
            y.iter().zip(d).map(|(a, b)| a + s * b).collect()
        };
        let k1 = k(self, &y0, !fresh);
        let k2 = k(self, &at(&y0, &k1, h / 2.0), true);
        let k3 = k(self, &at(&y0, &k2, h / 2.0), true);
        let k4 = k(self, &at(&y0, &k3, h), true);
        for (i, o) in self.odes.iter().enumerate() {
            self.v[o.slot] = y0[i] + h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
        }
    }
}

/// Topological order of expression outputs; a cycle is a load error.
fn order_outputs(exprs: Vec<(usize, Node)>, syms: &Syms) -> Result<Vec<(usize, Node)>, String> {
    let idx: HashMap<usize, usize> = exprs
        .iter()
        .enumerate()
        .map(|(i, (s, _))| (*s, i))
        .collect();
    let name = |slot: usize| {
        syms.map
            .iter()
            .find(|(_, s)| **s == slot)
            .map(|(n, _)| n.clone())
            .unwrap_or_default()
    };
    let (mut state, mut order) = (vec![0u8; exprs.len()], vec![]); // 0 new, 1 visiting, 2 done
    /// `order` is the finished outputs, `path` the ones being visited (the cycle is the end of it from `i` on).
    fn visit(
        i: usize,
        exprs: &[(usize, Node)],
        idx: &HashMap<usize, usize>,
        state: &mut [u8],
        (order, path): (&mut Vec<usize>, &mut Vec<usize>),
        name: &dyn Fn(usize) -> String,
    ) -> Result<(), String> {
        match state[i] {
            2 => return Ok(()),
            1 => {
                let from = path.iter().position(|&p| p == i).unwrap_or(0);
                let names: Vec<String> = path[from..].iter().map(|&p| name(exprs[p].0)).collect();
                return Err(format!("output cycle through `{}`", names.join("`, `")));
            }
            _ => {}
        }
        state[i] = 1;
        path.push(i);
        let mut deps = vec![];
        exprs[i].1.vars(&mut deps);
        for d in deps {
            if let Some(&j) = idx.get(&d) {
                visit(j, exprs, idx, state, (order, path), name)?;
            }
        }
        state[i] = 2;
        path.pop();
        order.push(i);
        Ok(())
    }
    for i in 0..exprs.len() {
        visit(
            i,
            &exprs,
            &idx,
            &mut state,
            (&mut order, &mut vec![]),
            &name,
        )?;
    }
    let mut slots: Vec<Option<(usize, Node)>> = exprs.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .map(|i| slots[i].take().unwrap())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_sum_is_not_user_syntax() {
        let y =
            "version: 1\ndt: 0.1\noutputs:\n  a: {type: analog, expr: \"__island_sum(0, a, a)\"}\n";
        assert!(Model::load(y).err().unwrap().contains("internal"));
    }

    #[test]
    fn island_sum_is_not_v2_syntax() {
        let y = "version: 2\ndt: 0.1\nblocks:\n- {id: e, type: expression, params: {expr: \"__island_sum(0, 1, 1)\"}}\n";
        assert!(Model::load(y).err().unwrap().contains("internal"));
    }

    #[test]
    fn rejects_bad_models() {
        let e = |y: &str| Model::load(y).err().expect("should fail");
        assert!(
            e("version: 1\ndt: 0.1\noutputs:\n  a: {type: analog, expr: nope}\n")
                .contains("`nope`")
        );
        assert!(e("version: 1\ndt: 0.1\noutputs:\n  a: {type: analog, expr: b}\n  b: {type: analog, expr: a}\n").contains("cycle"));
        assert!(e("version: 1\ndt: 0.1\nstates:\n  s: {init: 0}\n").contains("exactly one"));
        assert!(e("version: 3\ndt: 0.1\n").contains("version"));
        assert!(Model::load("version: 2\ndt: 0.1\n").is_ok());
        assert!(e("version: 1\ndt: 0.1\noutputs:\n  a: {type: analog}\n").contains("no expr"));
        assert!(e("version: 1\ndt: 0.1\nbogus: 1\n").contains("model:"));
        assert!(e(
            "version: 1\ndt: 0.1\noutputs:\n  a: {type: analog, expr: 1}\npublish_order: [a, zz]\n"
        )
        .contains("publish_order: unknown output `zz`"));
    }

    #[test]
    fn writes_and_dependency_order() {
        // `b` is declared before `a` but depends on it; boolean input latches 0/1; binary output is typed
        let mut m = Model::load("version: 1\ndt: 0.1\ninputs:\n  i: {type: analog, bool: true}\n  r: {type: analog}\noutputs:\n  b: {type: analog, expr: 'a + 1'}\n  a: {type: analog, expr: 'i * 10 + r'}\n  f: {type: binary, expr: 'i'}\n").unwrap();
        let rej = m.apply_writes(&[
            ("i".into(), Value::Analog(7.0)),
            ("r".into(), Value::Analog(0.5)),
            ("zz".into(), Value::Analog(1.0)),
        ]);
        assert_eq!(rej, vec!["zz"]);
        assert_eq!(m.get("a"), Some(Value::Analog(10.5)));
        assert_eq!(m.get("b"), Some(Value::Analog(11.5)));
        assert_eq!(m.get("f"), Some(Value::Binary(true)));
    }

    #[test]
    fn a_state_with_a_zero_derivative_is_held_and_not_integrated() {
        let y = "version: 1\ndt: 0.1\nstates:\n  held: {ode: \"0\", init: 3}\n  ramp: {ode: \"1\", init: 0}\n";
        let mut m = Model::load(y).unwrap();
        assert_eq!(m.odes.len(), 1);
        m.step(0.1);
        assert_eq!(m.peek("held"), Some(3.0));
        assert!((m.peek("ramp").unwrap() - 0.1).abs() < 1e-12);
    }

    /// Every input of an output is a slot, so an output that reads time, a clock or a random draw is found again
    /// whenever its slot moved, and one that reads a held value keeps it.
    #[test]
    fn outputs_of_time_and_noise_change_each_step_and_constants_stay() {
        let y = "version: 1\ndt: 0.1\ninputs:\n  u: {type: analog}\nstates:\n  clk: {ode: \"1\", init: 0}\noutputs:\n  t2: {type: analog, expr: \"clk * 2\"}\n  n: {type: analog, expr: \"gauss(3, floor(clk / 0.1 + 1e-3))\"}\n  k: {type: analog, expr: \"4 + 1\"}\n  hold: {type: analog, expr: \"u + 1\"}\n";
        let mut m = Model::load(y).unwrap();
        m.apply_writes(&[("u".into(), Value::Analog(2.0))]);
        let get = |m: &Model, t: &str| m.peek(t).unwrap();
        let mut last = f64::NAN;
        for step in 1..=20 {
            m.step(0.1);
            let c = get(&m, "clk");
            assert_eq!(get(&m, "t2"), c * 2.0);
            let n = get(&m, "n");
            assert!(n != last && n.is_finite(), "step {step}");
            last = n;
            assert_eq!((get(&m, "k"), get(&m, "hold")), (5.0, 3.0), "step {step}");
        }
        m.apply_writes(&[("u".into(), Value::Analog(9.0))]);
        assert_eq!(get(&m, "hold"), 10.0);
    }
}
