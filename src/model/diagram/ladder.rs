//! Ladder logic: the `programs` data of a diagram, the `plc` block's ports and its checks. Behaviour follows IEC 61131-3
//! and PLCopen only (no OpenPLC code). `lower` turns each plc block into the v1 states and expression outputs that run
//! its scan.

use super::signal::{follow, ode, out_def, INSTANT};
use super::{is_id, num, text, Block, Diagram, Dir, Doc, Drivers, Param, Port, PortKind, Wire};
use crate::model::{Default_, EdgeMem, InputDef, Kind};
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

mod st;

/// One program: its variables and its rungs, top to bottom, or its Structured Text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Program {
    /// With `st`, what its `VAR` blocks declare (empty when they do not parse).
    pub vars: Vec<Var>,
    pub rungs: Vec<Rung>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub st: Option<String>,
}

impl Program {
    /// A Structured Text program.
    pub fn from_st(text: String) -> Program {
        Program {
            vars: st::declared(&text).unwrap_or_default(),
            rungs: vec![],
            st: Some(text),
        }
    }
}

/// `Program` as written: `vars` and `rungs` are required without `st`.
#[derive(Deserialize)]
#[serde(rename = "Program", deny_unknown_fields)]
struct RawProgram {
    #[serde(default, deserialize_with = "some_vars")]
    vars: Option<Vec<Var>>,
    #[serde(default, deserialize_with = "some_rungs")]
    rungs: Option<Vec<Rung>>,
    #[serde(default)]
    st: Option<String>,
}

fn some_vars<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Var>>, D::Error> {
    vars_of(d).map(Some)
}

fn some_rungs<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Rung>>, D::Error> {
    Vec::deserialize(d).map(Some)
}

impl<'de> Deserialize<'de> for Program {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Program, D::Error> {
        let raw = RawProgram::deserialize(d)?;
        let Some(text) = raw.st else {
            return Ok(Program {
                vars: raw.vars.ok_or_else(|| de::Error::missing_field("vars"))?,
                rungs: raw.rungs.ok_or_else(|| de::Error::missing_field("rungs"))?,
                st: None,
            });
        };
        match raw.rungs.is_some_and(|r| !r.is_empty()) {
            true => Err(de::Error::custom(
                "a program with `st` takes no rungs (`rungs` must be empty)",
            )),
            false => Ok(Program::from_st(text)),
        }
    }
}

/// A program file that is Structured Text and not JSON, YAML or XML.
pub(crate) fn is_st(text: &str) -> bool {
    st::is_program(text)
}

/// The errors of a Structured Text program (`line L, column C: ...`); a ladder program has none here.
pub(crate) fn check_st(p: &Program) -> Result<(), String> {
    p.st.as_deref().map_or(Ok(()), st::check)
}

/// The variables, with a parse error saying which one (by position) it is in.
fn vars_of<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Var>, D::Error> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Vec<Var>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a list of variables")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<Var>, A::Error> {
            let mut out = vec![];
            while let Some(v) = seq
                .next_element()
                .map_err(|e| de::Error::custom(format!("variable {}: {e}", out.len())))?
            {
                out.push(v);
            }
            Ok(out)
        }
    }
    d.deserialize_seq(V)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Var {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(rename = "type")]
    pub ty: VarType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init: Option<f64>,
    /// Free-text description; carried through TC6 as the variable's `documentation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
}

/// `REAL` is the engine's 64-bit float and `TIME` a number of milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub enum VarType {
    #[serde(rename = "BOOL")]
    Bool,
    #[serde(rename = "INT")]
    Int,
    #[serde(rename = "REAL")]
    Real,
    #[serde(rename = "TIME")]
    Time,
}

pub(super) const STRING_REFUSED: &str =
    "type STRING is not supported: the simulation holds numbers only";

impl TryFrom<String> for VarType {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.as_str() {
            "BOOL" => Ok(VarType::Bool),
            "INT" => Ok(VarType::Int),
            "REAL" => Ok(VarType::Real),
            "TIME" => Ok(VarType::Time),
            _ if ["STRING", "WSTRING"]
                .iter()
                .any(|t| s.eq_ignore_ascii_case(t)) =>
            {
                Err(STRING_REFUSED.into())
            }
            _ => Err(format!(
                "type {s} is not supported (BOOL, INT, REAL or TIME)"
            )),
        }
    }
}

/// A rung is a list of series elements.
pub type Rung = Vec<Node>;

/// A variable name (`start`, `t1.Q`) or a number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Operand {
    Num(f64),
    Var(String),
}

/// An edge contact: `P` passes power for the one scan its variable turns on, `N` for the one scan it turns off.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    P,
    N,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoilMode {
    Normal,
    Set,
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TimerKind {
    Ton,
    Tof,
    Tp,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum CounterKind {
    Ctu,
    Ctd,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum MathOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// One element of a rung; each variant is told apart by its first key (see the `Deserialize` impl below).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Node {
    Contact(Contact),
    Coil(Coil),
    Timer(Timer),
    Counter(Counter),
    Compare(Compare),
    Move(Move),
    Math(Math),
    Parallel(Parallel),
}

/// A map whose first key was already read: replays it, then the rest of `inner`.
struct Rest<'a, A> {
    first: Option<&'a str>,
    inner: A,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Rest<'_, A> {
    type Error = A::Error;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        match self.first.take() {
            Some(k) => seed.deserialize(k.into_deserializer()).map(Some),
            None => self.inner.next_key_seed(seed),
        }
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        self.inner.next_value_seed(seed)
    }
}

/// The element a rung map starting with `key` holds.
fn node_of<'de, D: Deserializer<'de>>(key: &str, rest: D) -> Result<Node, D::Error> {
    match key {
        "contact" => Contact::deserialize(rest).map(Node::Contact),
        "coil" => Coil::deserialize(rest).map(Node::Coil),
        "timer" => Timer::deserialize(rest).map(Node::Timer),
        "counter" => Counter::deserialize(rest).map(Node::Counter),
        _ => box_of(key, rest),
    }
}

/// The rest of `node_of`: the box elements and the branch.
fn box_of<'de, D: Deserializer<'de>>(key: &str, rest: D) -> Result<Node, D::Error> {
    match key {
        "compare" => Compare::deserialize(rest).map(Node::Compare),
        "move" => Move::deserialize(rest).map(Node::Move),
        "math" => Math::deserialize(rest).map(Node::Math),
        "parallel" => Parallel::deserialize(rest).map(Node::Parallel),
        _ => Err(de::Error::custom(format!(
            "unknown rung element `{key}` (expected contact, coil, timer, counter, compare, move, math or parallel)"
        ))),
    }
}

const KEYS: [&str; 8] = [
    "contact", "coil", "timer", "counter", "compare", "move", "math", "parallel",
];

/// A map whose first key is not the element's own (a `timer` sent as `instance` first): the map from HTTP and MCP
/// arrives key-sorted, so buffer it and pick the element by whichever of its keys is one of `KEYS`. Only this path
/// goes through a JSON value, which reads YAML scalars like `n` as booleans; the streaming path keeps their types.
fn buffered<'de, A: MapAccess<'de>>(first: &str, mut map: A) -> Result<Node, A::Error> {
    let mut m = serde_json::Map::new();
    m.insert(first.into(), map.next_value()?);
    while let Some((k, v)) = map.next_entry::<String, serde_json::Value>()? {
        m.insert(k, v);
    }
    let Some(key) = KEYS.into_iter().find(|k| m.contains_key(*k)) else {
        return Err(de::Error::custom(format!(
            "unknown rung element `{first}` (expected contact, coil, timer, counter, compare, move, math or parallel)"
        )));
    };
    node_of(key, serde_json::Value::Object(m))
        .map_err(|e| de::Error::custom(format!("`{key}` element: {e}")))
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a rung element (a map starting with contact, coil, timer, counter, compare, move, math or parallel)")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let key: String = map
            .next_key()?
            .ok_or_else(|| de::Error::custom("rung element is an empty map"))?;
        if !KEYS.contains(&key.as_str()) {
            return buffered(&key, map);
        }
        let at = |e: A::Error| de::Error::custom(format!("`{key}` element: {e}"));
        let rest = MapAccessDeserializer::new(Rest {
            first: Some(&key),
            inner: map,
        });
        node_of(&key, rest).map_err(at)
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Node, D::Error> {
        d.deserialize_map(NodeVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub contact: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nc: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<Edge>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coil {
    pub coil: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CoilMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub timer: TimerKind,
    pub instance: String,
    /// Milliseconds, or the name of a `TIME` variable.
    pub preset_ms: Operand,
    #[serde(default, skip_serializing_if = "blank")]
    pub desc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counter {
    pub counter: CounterKind,
    pub instance: String,
    /// A count, or the name of an `INT` variable.
    pub preset: Operand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
    #[serde(default, skip_serializing_if = "blank")]
    pub desc: Option<String>,
}

/// An instance description that is not written.
fn blank(desc: &Option<String>) -> bool {
    desc.as_deref().is_none_or(|d| d.trim().is_empty())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compare {
    pub compare: String,
    pub a: Operand,
    pub b: Operand,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    #[serde(rename = "move")]
    pub from: Operand,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Math {
    pub math: MathOp,
    pub a: Operand,
    pub b: Operand,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parallel {
    pub parallel: Vec<Rung>,
}

pub fn is_plc(ty: &str) -> bool {
    ty == "plc"
}

/// Where an address puts a variable.
#[derive(PartialEq)]
enum Place {
    In,
    Out,
    Mem,
}

fn digits(s: &str, max: u32) -> bool {
    s.bytes().all(|c| c.is_ascii_digit()) && s.parse::<u32>().is_ok_and(|n| n <= max)
}

/// Whether `tail` is in range for size letter `X` (bit `byte.bit`), `W` (word) or `D` (double word).
fn size(letter: u8, tail: &str) -> bool {
    match letter {
        b'X' => tail
            .split_once('.')
            .is_some_and(|(a, b)| digits(a, 127) && digits(b, 7)),
        b'W' | b'D' => digits(tail, 1023),
        _ => false,
    }
}

/// `%IX0.0`-`%IX127.7`, `%QX` likewise, `%IW0`-`%IW1023`, `%QW`, `%ID` and `%QD` likewise; `%MX`, `%MW` and `%MD` are
/// internal. Anything else (`%ML`, ...) is unsupported.
fn place(addr: &str) -> Option<Place> {
    let rest = addr.strip_prefix('%')?;
    let (kind, tail) = (rest.as_bytes().get(..2)?, rest.get(2..)?);
    let ok = size(kind[1], tail);
    let place = match kind[0] {
        b'I' => Place::In,
        b'Q' => Place::Out,
        b'M' => Place::Mem,
        _ => return None,
    };
    ok.then_some(place)
}

/// Whether `addr` is an address this module supports (the same rule the checks use); TC6 import refuses the rest.
pub(super) fn address_ok(addr: &str) -> bool {
    place(addr).is_some()
}

/// The ports a program shows: each `%I` variable an input, each `%Q` variable an output, in declaration order. The
/// `Port.name` is the placeholder `"var"`; the variable's name is the tuple key, so read that.
pub fn ext_ports(p: &Program) -> Vec<(String, Port)> {
    let port = |dir| Port {
        name: "var",
        dir,
        kind: PortKind::Signal,
        optional: false,
    };
    (p.vars.iter())
        .filter_map(|v| match place(v.address.as_deref()?)? {
            Place::In => Some((v.name.clone(), port(Dir::In))),
            Place::Out => Some((v.name.clone(), port(Dir::Out))),
            Place::Mem => None,
        })
        .collect()
}

/// A model of one program alone: a `plc` block `plc` (`scan: 1`, program `main`), an `input` block per `%I` variable
/// and an `output` block per `%Q` variable, each tagged with the variable's name (`BOOL` binary, the other types analog, inputs
/// default 0). Write the inputs with `Model::apply_writes`, read the outputs with `Model::get`; internal variables are
/// not published. Errors are the load checks' text.
pub fn solo_model(p: &Program, dt: f64) -> Result<crate::model::Model, String> {
    let mut d = Diagram {
        subsystems: vec![],
        version: 2,
        dt,
        substeps: None,
        time_scale: None,
        params: vec![],
        blocks: vec![blk(
            "plc",
            "plc",
            &[
                ("program", Param::Text("main".into())),
                ("scan", Param::Num(1.0)),
            ],
        )],
        wires: vec![],
        publish: None,
        programs: BTreeMap::from([("main".into(), p.clone())]),
        devices: vec![],
    };
    for (name, port) in ext_ports(p) {
        let kind = match p.vars.iter().find(|v| v.name == name).map(|v| v.ty) {
            Some(VarType::Bool) => "binary",
            _ => "analog",
        };
        let (id, ty, wire) = if port.dir == Dir::In {
            (
                format!("i_{name}"),
                "input",
                (format!("i_{name}.out"), format!("plc.{name}")),
            )
        } else {
            (
                format!("o_{name}"),
                "output",
                (format!("plc.{name}"), format!("o_{name}.in")),
            )
        };
        let mut ps = vec![
            ("tag", Param::Text(name.clone())),
            ("kind", Param::Text(kind.into())),
        ];
        if ty == "input" {
            ps.push(("default", Param::Num(0.0)));
        }
        d.blocks.push(blk(&id, ty, &ps));
        d.wires.push(Wire {
            from: wire.0,
            to: wire.1,
        });
    }
    crate::model::Model::load(&super::to_yaml(&d))
}

fn blk(id: &str, ty: &str, ps: &[(&str, Param)]) -> Block {
    Block {
        id: id.into(),
        ty: ty.into(),
        params: ps.iter().map(|(k, v)| ((*k).into(), v.clone())).collect(),
        at: None,
        disabled: false,
        within: None,
    }
}

/// The program a plc block names, if it exists.
pub(super) fn program_of<'a>(d: &'a Diagram, b: &Block) -> Option<&'a Program> {
    d.programs.get(text(b, "program")?)
}

/// Every node of `rung` and of its branches, outer first.
fn walk<'a>(
    rung: &'a [Node],
    f: &mut impl FnMut(&'a Node) -> Result<(), String>,
) -> Result<(), String> {
    for n in rung {
        f(n)?;
        if let Node::Parallel(p) = n {
            p.parallel.iter().try_for_each(|r| walk(r, f))?;
        }
    }
    Ok(())
}

/// A variable's address and `init` fit its type.
fn var_ok(v: &Var) -> Result<(), String> {
    if let Some(a) = v.address.as_deref().filter(|a| place(a).is_none()) {
        return Err(format!(
            "address `{a}` is not supported (use %IX, %QX, %IW, %QW, %ID, %QD, %MX, %MW or %MD in range)"
        ));
    }
    if let Some(a) = v.address.as_deref().filter(|a| !size_fits(a, v.ty)) {
        return Err(format!(
            "address `{a}` does not fit type {:?} (X is BOOL, W is INT, D is REAL or TIME)",
            v.ty
        ));
    }
    match v.init.filter(|&x| !init_fits(v.ty, x)) {
        Some(x) => Err(format!(
            "init {x} is not a valid {:?} (BOOL 0 or 1, INT a whole number in -32768..32767, REAL and TIME finite)",
            v.ty
        )),
        None => Ok(()),
    }
}

/// The size letter of `a`, an address `place` accepted, fits `ty`.
fn size_fits(a: &str, ty: VarType) -> bool {
    match a.as_bytes()[2] {
        b'X' => ty == VarType::Bool,
        b'W' => ty == VarType::Int,
        _ => matches!(ty, VarType::Real | VarType::Time),
    }
}

fn init_fits(ty: VarType, x: f64) -> bool {
    match ty {
        VarType::Bool => x == 0.0 || x == 1.0,
        VarType::Int => x.fract() == 0.0 && (-32768.0..=32767.0).contains(&x),
        VarType::Real | VarType::Time => x.is_finite(),
    }
}

/// What a rung may name: the variables and the timer (`true`) and counter instances of one program.
struct Scope<'a> {
    vars: Vec<&'a str>,
    /// Variables at an `%I` address: read only.
    inputs: Vec<&'a str>,
    /// Variables of type `TIME`: the ones a timer preset may name.
    times: Vec<&'a str>,
    /// Variables of type `INT`: the ones a counter preset may name.
    ints: Vec<&'a str>,
    inst: BTreeMap<&'a str, bool>,
}

impl<'a> Scope<'a> {
    /// The variables of `p`, each valid and declared once.
    fn vars(p: &'a Program) -> Result<Vec<&'a str>, String> {
        let mut seen: Vec<&str> = vec![];
        for v in &p.vars {
            let err = |m: String| Err(format!("variable `{}`: {m}", v.name));
            if !is_id(&v.name) {
                return err("name must match [a-z][a-z0-9_]*".into());
            }
            if seen.contains(&v.name.as_str()) {
                return err("declared twice".into());
            }
            if v.name == "pw" {
                return err("`pw` is reserved for the live power keys".into());
            }
            seen.push(&v.name);
            var_ok(v).map_err(|m| format!("variable `{}`: {m}", v.name))?;
        }
        Ok(seen)
    }

    /// The instances named by the nodes of `rung`, each a valid name used once.
    fn instances(&mut self, rung: &'a [Node]) -> Result<(), String> {
        walk(rung, &mut |n| {
            let (name, timer) = match n {
                Node::Timer(t) => (t.instance.as_str(), true),
                Node::Counter(c) => (c.instance.as_str(), false),
                _ => return Ok(()),
            };
            if name == "pw" {
                return Err("instance name `pw` is reserved for the live power keys".into());
            }
            if !is_id(name) || self.vars.contains(&name) || self.inst.insert(name, timer).is_some()
            {
                return Err(format!("instance name `{name}` is invalid or already used"));
            }
            Ok(())
        })
    }

    fn bad(n: &str) -> Result<(), String> {
        Err(format!("`{n}` is not a variable of this program"))
    }

    /// A variable, or `instance.member` of a timer (Q, ET) or counter (Q, CV).
    fn read(&self, n: &str) -> Result<(), String> {
        let member = |(i, m): (&str, &str)| match self.inst.get(i) {
            Some(true) => matches!(m, "Q" | "ET"),
            Some(false) => matches!(m, "Q" | "CV"),
            None => false,
        };
        match self.vars.contains(&n) || n.split_once('.').is_some_and(member) {
            true => Ok(()),
            false => Self::bad(n),
        }
    }

    fn write(&self, n: &str) -> Result<(), String> {
        match (self.vars.contains(&n), self.inputs.contains(&n)) {
            (true, false) => Ok(()),
            (true, true) => Err(format!("`{n}` is an input (%I) and cannot be written")),
            _ => Self::bad(n),
        }
    }

    fn operand(&self, o: &Operand) -> Result<(), String> {
        match o {
            Operand::Var(n) => self.read(n),
            Operand::Num(x) => finite(*x),
        }
    }

    /// A number, or a variable of `of`, which `want` names in the refusal.
    fn preset(&self, o: &Operand, of: &[&str], want: &str) -> Result<(), String> {
        match o {
            Operand::Num(x) => finite(*x),
            Operand::Var(n) if !self.vars.contains(&n.as_str()) => Self::bad(n),
            Operand::Var(n) if !of.contains(&n.as_str()) => {
                Err(format!("preset `{n}` must be {want} variable"))
            }
            Operand::Var(_) => Ok(()),
        }
    }

    fn counter(&self, c: &Counter) -> Result<(), String> {
        self.preset(&c.preset, &self.ints, "an INT")?;
        if let Operand::Num(x) = c.preset {
            nonneg(x)?;
        }
        c.reset.as_deref().map_or(Ok(()), |r| self.read(r))
    }

    fn compare(&self, c: &Compare) -> Result<(), String> {
        use super::signal::OPS;
        match OPS.contains(&c.compare.as_str()) {
            true => self.operand(&c.a).and(self.operand(&c.b)),
            false => Err(format!(
                "compare `{}` is not one of {}",
                c.compare,
                OPS.join(" ")
            )),
        }
    }

    fn contact(&self, c: &Contact) -> Result<(), String> {
        if c.edge.is_some() && c.nc == Some(true) {
            return Err("an edge contact (edge) cannot also be nc".into());
        }
        self.read(&c.contact)
    }

    fn node(&self, n: &Node) -> Result<(), String> {
        match n {
            Node::Contact(c) => self.contact(c),
            Node::Coil(c) => self.write(&c.coil),
            Node::Timer(t) => self.preset(&t.preset_ms, &self.times, "a TIME"),
            Node::Counter(c) => self.counter(c),
            Node::Compare(c) => self.compare(c),
            Node::Move(m) => self.operand(&m.from).and(self.write(&m.to)),
            Node::Math(m) => self
                .operand(&m.a)
                .and(self.operand(&m.b))
                .and(self.write(&m.to)),
            Node::Parallel(_) => Ok(()),
        }
    }
}

fn nonneg(x: f64) -> Result<(), String> {
    match (x >= 0.0, x.fract() == 0.0 && x <= 32767.0) {
        (false, _) => Err(format!("counter preset {x} is negative")),
        (_, false) => Err(format!(
            "counter preset {x} must be a whole number in 0..32767"
        )),
        _ => Ok(()),
    }
}

fn finite(x: f64) -> Result<(), String> {
    match x.is_finite() {
        true => Ok(()),
        false => Err(format!("{x} is not a finite number")),
    }
}

/// Checks the plc block `b`: its program exists, its scan is a whole number of steps, its variables and every rung
/// are valid. Errors read `block.program.rung N: ...`.
pub(super) fn check(d: &Diagram, b: &Block) -> Result<(), String> {
    let name = text(b, "program").unwrap_or_default();
    let Some(p) = d.programs.get(name) else {
        return Err(format!("block {}: program `{name}` is not defined", b.id));
    };
    if num(b, "scan").is_some_and(|s| s.fract() != 0.0 || s < 1.0) {
        return Err(format!(
            "block {}: param `scan` must be a whole number of at least 1",
            b.id
        ));
    }
    let at = format!("{}.{name}", b.id);
    match p.st {
        Some(_) => check_st(p),
        None => return check_rungs(p, &at),
    }
    .map_err(|e| format!("{at}: {e}"))
}

/// The variables and every rung of the ladder program `p` are valid.
fn check_rungs(p: &Program, at: &str) -> Result<(), String> {
    let of = |ty| {
        let vars = p.vars.iter().filter(move |v| v.ty == ty);
        vars.map(|v| v.name.as_str()).collect()
    };
    let mut scope = Scope {
        vars: Scope::vars(p).map_err(|e| format!("{at}: {e}"))?,
        inputs: (p.vars.iter())
            .filter(|v| v.address.as_deref().and_then(place) == Some(Place::In))
            .map(|v| v.name.as_str())
            .collect(),
        times: of(VarType::Time),
        ints: of(VarType::Int),
        inst: BTreeMap::new(),
    };
    for (i, rung) in p.rungs.iter().enumerate() {
        let on = |e: String| format!("{at}.rung {}: {e}", i + 1);
        scope.instances(rung).map_err(on)?;
    }
    for (i, rung) in p.rungs.iter().enumerate() {
        walk(rung, &mut |n| scope.node(n)).map_err(|e| format!("{at}.rung {}: {e}", i + 1))?;
    }
    Ok(())
}

// ---- scan lowering ------------------------------------------------------------------------------------------------

/// What the studio shows live for every plc block of `d`, as (key, model symbol): `P.<var>` for each variable,
/// `P.<inst>.Q|ET` for each timer, `P.<inst>.Q|CV` for each counter and `P.pw.<path>` for the power leaving each
/// element (paths as in `Scan::series`). The symbols are the ones `plc` lowers.
pub fn live(d: &Diagram) -> Vec<(String, String)> {
    let mut out = vec![];
    for b in d.blocks.iter().filter(|b| is_plc(&b.ty)) {
        if let Some(p) = program_of(d, b) {
            live_block(&b.id, p, &mut out);
        }
    }
    out
}

fn live_block(id: &str, p: &Program, out: &mut Vec<(String, String)>) {
    for v in &p.vars {
        let input = v.address.as_deref().and_then(place) == Some(Place::In);
        let held = if input { "i" } else { "v" };
        out.push((
            format!("{id}.{}", v.name),
            format!("{id}.{held}.{}", v.name),
        ));
    }
    for (i, rung) in p.rungs.iter().enumerate() {
        let _ = walk(rung, &mut |n| {
            let (name, members) = match n {
                Node::Timer(t) => (&t.instance, ["Q", "ET"]),
                Node::Counter(c) => (&c.instance, ["Q", "CV"]),
                _ => return Ok(()),
            };
            for m in members {
                let sym = format!("{id}.t.{name}.{}", m.to_lowercase());
                out.push((format!("{id}.{name}.{m}"), sym));
            }
            Ok(())
        });
        live_power(id, rung, &format!("r{i}"), out);
    }
    for (name, m) in p.st.as_deref().map(st::members).unwrap_or_default() {
        let sym = format!("{id}.t.{name}.{}", m.to_lowercase());
        out.push((format!("{id}.{name}.{m}"), sym));
    }
}

/// The power key of each element of `rung` (paths below `base`) and of the elements in its legs.
fn live_power(id: &str, rung: &[Node], base: &str, out: &mut Vec<(String, String)>) {
    for (i, n) in rung.iter().enumerate() {
        let path = format!("{base}.{i}");
        out.push((format!("{id}.pw.{path}"), format!("{id}.pw.{path}")));
        if let Node::Parallel(p) = n {
            for (l, leg) in p.parallel.iter().enumerate() {
                live_power(id, leg, &format!("{path}.{l}"), out);
            }
        }
    }
}

/// A name for each rung from what is in it (and which copy of that it is), so a rung keeps its edge contact memory
/// when rungs are added or moved around it.
fn rung_names(rungs: &[Rung]) -> Vec<String> {
    let mut seen: HashMap<u64, usize> = HashMap::new();
    let name = |r: &Rung| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(r).unwrap_or_default().hash(&mut h);
        let h = h.finish();
        let copy = seen.entry(h).or_default();
        *copy += 1;
        format!("k{h:x}_{copy}")
    };
    rungs.iter().map(name).collect()
}

/// A bit input latches as 0 or 1; a word input truncates toward zero and clamps to the INT range; `REAL` and `TIME`
/// latch the value unchanged.
fn latch(ty: VarType, sym: &str) -> String {
    match ty {
        VarType::Bool => format!("({sym} != 0)"),
        VarType::Int => format!("clamp(sign({sym}) * floor(abs({sym})), -32768, 32767)"),
        VarType::Real | VarType::Time => sym.to_string(),
    }
}

/// The solver state of one plc block: `cur` maps a variable to the symbol holding its value at this point of the scan.
struct Scan<'a> {
    id: &'a str,
    cur: HashMap<String, String>,
    /// The scan period in ms, from the block's `scan` and the file's `dt`.
    ms: f64,
    /// The type of each variable, for fitting a written value.
    tys: HashMap<String, VarType>,
    /// In a run, per non-input variable: its force flag tag and its fitted forced value.
    force: HashMap<String, (String, String)>,
    /// Every timer and counter member (`t1.acc`, `c1.cv`) kept from scan to scan as a held state.
    held: Vec<String>,
    writes: usize,
    /// The scan instant symbol, 1 on the steps that run a scan.
    scan: String,
    /// The type of each variable and the box kind of each member, by the name `cur` knows it by.
    kinds: HashMap<String, String>,
    /// `cur` as it was before the first rung.
    start: HashMap<String, String>,
    /// The name of the rung being solved in edge memory symbols (see `rung_names`).
    rung: String,
    /// Structured Text: every assignment to a non-`BOOL` variable has the finite guard.
    st: bool,
    doc: &'a mut Doc,
}

impl<'a> Scan<'a> {
    /// `name`'s value now. Variable and instance names are lowercase, so lowercasing finds a member (`t1.Q` is held as
    /// `t1.q`, `c1.CV` as `c1.cv`).
    fn read(&self, name: &str) -> Result<&str, String> {
        let key = name.to_lowercase();
        (self.cur.get(&key).map(String::as_str)).ok_or(format!("`{name}` not supported yet"))
    }

    /// `name` takes the value `e` from here on; one output symbol per write keeps every expression linear in size.
    // ponytail: one output per coil write per block; a program with thousands of rungs wants a smarter pass.
    fn write(&mut self, name: &str, e: String) {
        let e = self.forced(name, e);
        let sym = self.emit(name, e);
        self.cur.insert(name.into(), sym);
    }

    /// `e`, or `name`'s forced value while its force is on.
    fn forced(&self, name: &str, e: String) -> String {
        match self.force.get(name) {
            Some((on, val)) => either(on, val, &e),
            None => e,
        }
    }

    /// The symbol holding the non-input `v` when a scan starts: its held state, or in a run the forced value.
    fn start_value(&mut self, v: &Var, run: bool) -> String {
        let held = format!("{}.v.{}", self.id, v.name);
        if !run {
            return held;
        }
        let (on, val) = force_tags(self.doc, self.id, &v.name);
        self.force.insert(v.name.clone(), (on, latch(v.ty, &val)));
        let e = self.forced(&v.name, held);
        self.emit(&v.name, e)
    }

    /// A new output symbol `P.w.<tag>.<n>` holding `e`, so later elements name it instead of inlining `e`.
    fn emit(&mut self, tag: &str, e: String) -> String {
        self.writes += 1;
        let sym = format!("{}.w.{tag}.{}", self.id, self.writes);
        (self.doc.outputs.0).push((sym.clone(), out_def(Kind::Analog, e)));
        sym
    }

    /// The elements of `nodes` in series, power flowing in as `p`; returns the power out. Element `i` has the path
    /// `{base}.{i}` and its power out is published as `P.pw.<path>`.
    fn series(&mut self, nodes: &'a [Node], p: String, base: &str) -> Result<String, String> {
        let mut p = p;
        for (i, n) in nodes.iter().enumerate() {
            let path = format!("{base}.{i}");
            let out = self.node(n, p, &path)?;
            p = self.power(&path, out);
        }
        Ok(p)
    }

    /// The power leaving the element at `path`, as a symbol so later elements name it instead of inlining it.
    fn power(&mut self, path: &str, out: String) -> String {
        let live = self.emit("pw", out);
        let (held, scan) = (format!("{}.pw.{path}", self.id), &self.scan);
        let target = format!("({scan} != 0 ? {live} : {held})");
        follow(self.doc, &held, "0".into(), target, INSTANT.into());
        live
    }

    fn coil(&mut self, c: &'a Coil, p: String) -> Result<String, String> {
        // set and reset keep the old value when power is false; IEC 61131-3 coil clause: unverified
        let old = self.read(&c.coil)?;
        let e = match c.mode.unwrap_or(CoilMode::Normal) {
            CoilMode::Normal => format!("({p})"),
            CoilMode::Set => format!("(({p}) ? 1 : {old})"),
            CoilMode::Reset => format!("(({p}) ? 0 : {old})"),
        };
        self.write(&c.coil, e);
        Ok(p)
    }

    /// Each timer and counter of `rung`: its members start as the previous scan's held values, so rungs above it read
    /// those.
    fn register_boxes(&mut self, rung: &[Node]) {
        let _ = walk(rung, &mut |n| {
            let (i, members, kind): (&str, &[&str], String) = match n {
                Node::Timer(t) => {
                    let pulse = t.timer == TimerKind::Tp;
                    let members: &[&str] = if pulse {
                        &["acc", "q", "et", "in"]
                    } else {
                        &["acc", "q", "et"]
                    };
                    (&t.instance, members, format!("{:?}", t.timer))
                }
                Node::Counter(c) => (&c.instance, &["cv", "q", "in"], format!("{:?}", c.counter)),
                _ => return Ok(()),
            };
            self.register(i, members, &kind);
            Ok(())
        });
    }

    /// The members of the instance `i`, a box of `kind`, as they start a scan.
    fn register(&mut self, i: &str, members: &[&str], kind: &str) {
        for k in members {
            let key = format!("{i}.{k}");
            self.kinds.insert(key.clone(), kind.into());
            self.cur.insert(key.clone(), format!("{}.t.{key}", self.id));
            self.held.push(key);
        }
    }

    /// One scan of `rungs`, top to bottom; errors name `at.rung N`.
    fn solve(&mut self, rungs: &'a [Rung], at: &str) -> Result<(), String> {
        rungs.iter().for_each(|r| self.register_boxes(r));
        self.start = self.cur.clone();
        let names = rung_names(rungs);
        for (i, rung) in rungs.iter().enumerate() {
            self.rung.clone_from(&names[i]);
            let on = |e| format!("{at}.rung {}: {e}", i + 1);
            self.series(rung, "1".into(), &format!("r{i}"))
                .map_err(on)?;
        }
        Ok(())
    }

    /// One scan of the program `p`.
    fn body(&mut self, p: &'a Program, at: &str) -> Result<(), String> {
        match &p.st {
            Some(text) => st::lower(self, text, at),
            None => self.solve(&p.rungs, at),
        }
    }

    /// Every timer and counter member keeps its end-of-scan value until the next scan instant.
    fn keep_boxes(&mut self, scan: &str) {
        for key in std::mem::take(&mut self.held) {
            let held = format!("{}.t.{key}", self.id);
            let target = format!("({scan} != 0 ? {} : {held})", self.cur[&key]);
            self.doc
                .kinds
                .push((held.clone(), self.kinds[&key].clone()));
            follow(self.doc, &held, "0".into(), target, INSTANT.into());
        }
    }

    /// The count `acc` of a running timer with this scan in it. In ST `st::tick` has already added the scan.
    fn counted(&self, kind: TimerKind, acc: &str) -> String {
        match (self.st, kind) {
            (false, _) => format!("{acc} + 1"),
            (true, TimerKind::Tp) => acc.to_string(),
            (true, _) => format!("max({acc}, 1)"),
        }
    }

    /// Whether the timer was done at the last scan and its input `p` has not changed since.
    fn finished(&self, t: &Timer, p: &str) -> String {
        let m = |k: &str| &self.cur[&format!("{}.{k}", t.instance)];
        let q = m("q");
        match t.timer {
            TimerKind::Ton => format!("(({p}) && {q} != 0)"),
            TimerKind::Tof => format!("(!({p}) && {q} == 0)"),
            TimerKind::Tp => format!("(({p}) && {q} == 0 && {} != 0)", m("in")),
        }
    }

    /// A timer box (IEC 61131-3 timers, 3rd ed. 2013, clause 6.6.3.5: unverified), power in `p`, power out `Q`.
    /// Time counts in whole scans (`acc`), so `PT` rounds up to the next scan. The scan where `IN` changes counts 1
    /// but adds no time for TON and TOF (as OpenPLC does): `ET` is `acc - 1` scans in ms there, `acc` for TP.
    /// `ET` is capped at `PT`; with `PT <= 0` it stays 0. A timer that is done stays done and keeps its `ET` until `IN`
    /// changes, also when `PT` changes, as in matiec.
    fn timer(&mut self, t: &Timer, p: &str) -> String {
        let i = &t.instance;
        let m = |s: &Self, k: &str| s.cur[&format!("{i}.{k}")].clone();
        let (acc, q) = (m(self, "acc"), m(self, "q"));
        let ms = format!("{:?}", self.ms);
        let pt = self.preset_value(&t.preset_ms);
        let done = self.finished(t, p);
        let up = self.counted(t.timer, &acc);
        let (acc_next, q_next, lag) = match t.timer {
            // TON: counts while the input is true and clears when it drops; Q once the count after the edge scan reaches PT
            TimerKind::Ton => (
                format!("(({p}) ? {up} : 0)"),
                format!("({done} || (({p}) && ACC > 1 && (ACC - 1) * {ms} >= {pt}))"),
                1,
            ),
            // TOF: Q at once; after the input drops it counts (only while Q) and Q clears when the count after the edge scan reaches PT
            TimerKind::Tof => (
                format!("(({p}) ? 0 : ({q} != 0 ? {up} : {acc}))"),
                format!("(({p}) || ({q} != 0 && (ACC <= 1 || (ACC - 1) * {ms} < {pt})))"),
                1,
            ),
            // TP: a rising input starts a pulse of PT (none when PT <= 0); the input is ignored until it ends
            TimerKind::Tp => {
                let rise = format!("(({p}) && {} == 0)", m(self, "in"));
                (
                    format!("({q} != 0 ? {up} : ({rise} ? 0 : (({p}) ? {acc} : 0)))"),
                    format!("({q} != 0 ? ACC * {ms} < {pt} : ({rise} && {pt} > 0))"),
                    0,
                )
            }
        };
        let acc_sym = self.emit(&format!("{i}.acc"), acc_next);
        let q_sym = self.emit(&format!("{i}.q"), q_next.replace("ACC", &acc_sym));
        let held = m(self, "et");
        let et = format!("({done} ? {held} : min(max({acc_sym} - {lag}, 0) * {ms}, max({pt}, 0)))");
        let et_sym = self.emit(&format!("{i}.et"), et);
        let mut set = vec![("acc", acc_sym), ("q", q_sym.clone()), ("et", et_sym)];
        if t.timer == TimerKind::Tp {
            set.push(("in", self.emit(&format!("{i}.in"), format!("({p})"))));
        }
        for (k, sym) in set {
            self.cur.insert(format!("{i}.{k}"), sym);
        }
        q_sym
    }

    /// A box preset now, as an expression; `check` saw that a named one is a variable.
    fn preset_value(&self, o: &Operand) -> String {
        match o {
            Operand::Num(x) => format!("({x:?})"),
            Operand::Var(n) => format!("({})", self.cur[n]),
        }
    }

    /// A number or a variable's value now, as an expression.
    fn operand(&self, o: &Operand) -> Result<String, String> {
        match o {
            Operand::Num(x) => Ok(format!("({x:?})")),
            Operand::Var(n) => self.read(n).map(str::to_string),
        }
    }

    /// `to` becomes `src` fitted to its type while the power `p` (and `guard`, if any) is true, else it keeps its
    /// value; the power passes through. A bit takes `src != 0`; a word truncates toward zero and wraps modulo 2^16
    /// into -32768..32767 (as a C implementation does; IEC 61131-3 leaves overflow to the implementation: unverified);
    /// `REAL` and `TIME` take `src` as it is. In a program with such a variable, and in every ST program, a result that
    /// is not finite leaves a destination other than a bit unchanged.
    fn assign(
        &mut self,
        to: &str,
        p: &str,
        guard: Option<String>,
        src: impl FnOnce(&Self) -> Result<String, String>,
    ) -> Result<String, String> {
        let old = self.read(to)?.to_string();
        let v = self.emit("val", src(self)?);
        let ty = self.tys[to];
        let fit = match ty {
            VarType::Bool => format!("({v} != 0)"),
            VarType::Int => {
                let t = format!("(sign({v}) * floor(abs({v})))");
                format!("((({t} + 32768) % 65536 + 65536) % 65536 - 32768)")
            }
            VarType::Real | VarType::Time => v.clone(),
        };
        // a stored NaN would stay until restart; programs of only bits and words lower as they always have
        let floats =
            self.st || (self.tys.values()).any(|t| matches!(t, VarType::Real | VarType::Time));
        let finite = (floats && ty != VarType::Bool).then(|| format!("({v} - {v}) == 0"));
        let run = (guard.into_iter().chain(finite))
            .fold(format!("({p})"), |run, g| format!("({run} && {g})"));
        self.write(to, format!("({run} ? {fit} : {old})"));
        Ok(p.to_string())
    }

    /// MATH box (IEC 61131-3 arithmetic functions, 3rd ed. 2013, clause 6.6.2: unverified). DIV truncates toward zero
    /// and, with `b == 0`, leaves the destination unchanged (settled; the standard leaves it open: unverified).
    fn math(&mut self, m: &Math, p: String) -> Result<String, String> {
        let (a, b) = (self.operand(&m.a)?, self.operand(&m.b)?);
        let (op, guard) = match m.math {
            MathOp::Add => ("+", None),
            MathOp::Sub => ("-", None),
            MathOp::Mul => ("*", None),
            MathOp::Div => ("/", Some(format!("{b} != 0"))),
        };
        self.assign(&m.to, &p, guard, |_| Ok(format!("({a} {op} {b})")))
    }

    /// A counter box (IEC 61131-3 counters, 3rd ed. 2013, clause 6.6.3.6: unverified), power in `CU` (CTU) or `CD`
    /// (CTD), power out `Q`; `reset` is `R` for CTU and `LD` for CTD. A rising edge counts once per scan. CTU counts up
    /// to `PV` (`Q` at `PV`), reset wins and clears; CTD counts down to 0 (`Q` at 0), load wins and sets `PV`.
    /// A CTD with no `reset` is never loaded and stays at 0. A variable `PV` is read at every scan where the box is
    /// solved.
    fn counter(&mut self, c: &Counter, p: &str) -> Result<String, String> {
        let flag = match &c.reset {
            Some(r) => format!("({} != 0)", self.read(r)?),
            None => "0".into(),
        };
        Ok(self.count(c.counter, &c.instance, &c.preset, flag, p))
    }

    /// `counter` with the reset (or load) flag as any expression.
    fn count(&mut self, kind: CounterKind, i: &str, pv: &Operand, flag: String, p: &str) -> String {
        let m = |s: &Self, k: &str| s.cur[&format!("{i}.{k}")].clone();
        let (cv, prev) = (m(self, "cv"), m(self, "in"));
        let pv = self.preset_value(pv);
        let rise = format!("(({p}) && {prev} == 0)");
        let (cv_next, q_next) = match kind {
            CounterKind::Ctu => (
                format!("({flag} ? 0 : ({rise} && {cv} < {pv} ? {cv} + 1 : {cv}))"),
                format!("CV >= {pv}"),
            ),
            CounterKind::Ctd => (
                format!("({flag} ? {pv} : ({rise} ? max({cv} - 1, 0) : {cv}))"),
                "CV <= 0".to_string(),
            ),
        };
        let cv_sym = self.emit(&format!("{i}.cv"), cv_next);
        let q_sym = self.emit(&format!("{i}.q"), q_next.replace("CV", &cv_sym));
        let prev_sym = self.emit(&format!("{i}.in"), format!("({p})"));
        for (k, sym) in [("cv", cv_sym), ("q", q_sym.clone()), ("in", prev_sym)] {
            self.cur.insert(format!("{i}.{k}"), sym);
        }
        q_sym
    }

    /// An edge contact compares the variable with its value at the previous scan, held as `P.e.<path>` (0 at start, so
    /// an input already on fires `P` once on the first scan). IEC 61131-3 P/N contacts: unverified.
    fn contact(&mut self, c: &Contact, p: String, path: &str) -> Result<String, String> {
        let var = self.read(&c.contact)?;
        let Some(edge) = c.edge else {
            let op = if c.nc == Some(true) { "==" } else { "!=" };
            return Ok(format!("(({p}) && ({var} {op} 0))"));
        };
        let now = format!("({var} != 0)");
        let at = path.split_once('.').map_or(path, |p| p.1);
        let (held, scan) = (format!("{}.e.{path}", self.id), self.scan.clone());
        let name = c.contact.to_lowercase();
        self.doc.edges.push(EdgeMem {
            held: held.clone(),
            var: self.start[&name].clone(),
            key: format!("{}.{}.{}.{at}", self.id, self.kinds[&name], self.rung),
        });
        let live = self.emit("e", now);
        let target = format!("({scan} != 0 ? {live} : {held})");
        follow(self.doc, &held, "0".into(), target, INSTANT.into());
        let fired = match edge {
            Edge::P => format!("({live} != 0 && {held} == 0)"),
            Edge::N => format!("({live} == 0 && {held} != 0)"),
        };
        Ok(format!("(({p}) && {fired})"))
    }

    fn compare(&self, c: &Compare, p: String) -> Result<String, String> {
        let (a, b) = (self.operand(&c.a)?, self.operand(&c.b)?);
        Ok(format!("(({p}) && ({a} {} {b}))", c.compare))
    }

    /// A branch carries the power in; the power out is any branch's (IEC 61131-3 LD branch: unverified).
    /// Leg `l` of the parallel at `path` is a series with base `{path}.{l}`.
    fn parallel(&mut self, par: &'a Parallel, p: String, path: &str) -> Result<String, String> {
        let outs = (par.parallel.iter().enumerate()).map(|(l, r)| {
            let leg = format!("{path}.{l}");
            self.series(r, p.clone(), &leg)
        });
        let outs: Vec<String> = outs.collect::<Result<_, _>>()?;
        // `series` gives the join its own symbol: inlining it would double the power string per group in series
        Ok(format!("({})", outs.join(" || ")))
    }

    fn node(&mut self, n: &'a Node, p: String, path: &str) -> Result<String, String> {
        match n {
            Node::Contact(c) => self.contact(c, p, path),
            Node::Coil(c) => self.coil(c, p),
            Node::Parallel(par) => self.parallel(par, p, path),
            Node::Timer(t) => Ok(self.timer(t, &p)),
            Node::Counter(c) => self.counter(c, &p),
            Node::Compare(c) => self.compare(c, p),
            Node::Move(m) => self.assign(&m.to, &p, None, |s| s.operand(&m.from)),
            Node::Math(m) => self.math(m, p),
        }
    }
}

/// Lowers every plc block: an integer step counter, the scan instant, each input latched, each other variable a state
/// holding its value from the last scan, and each `%Q` variable an output symbol. Rungs read a variable's held
/// (previous-scan) value until a coil writes it, then that coil's symbol, so rung order decides what each sees.
/// The `expr` language needed nothing beyond `?:`, `floor`, `clamp`, `sign`, `abs`, `%`, comparisons and `&&`/`||`.
pub(super) fn lower(d: &Diagram, drv: &Drivers, doc: &mut Doc, run: bool) -> Result<(), String> {
    for b in d.blocks.iter().filter(|b| is_plc(&b.ty)) {
        let p = program_of(d, b).expect("checked");
        let at = format!("{}.{}", b.id, text(b, "program").unwrap_or_default());
        plc(b, p, drv, doc, &at, run)?;
    }
    Ok(())
}

/// `val` while the flag `on` is set, else `other`.
fn either(on: &str, val: &str, other: &str) -> String {
    format!("({on} != 0 ? {val} : {other})")
}

/// Declares `<id>.force.<var>` (0 or 1) and `<id>.forceval.<var>`, both defaulting to 0, and returns their names.
fn force_tags(doc: &mut Doc, id: &str, var: &str) -> (String, String) {
    let (on, val) = (format!("{id}.force.{var}"), format!("{id}.forceval.{var}"));
    for (tag, ty) in [(&on, Kind::Binary), (&val, Kind::Analog)] {
        let def = InputDef {
            ty,
            is_bool: ty == Kind::Binary,
            default: Some(Default_::N(0.0)),
            min: None,
            max: None,
            units: None,
            modes: None,
        };
        doc.inputs.0.push((tag.clone(), def));
    }
    (on, val)
}

/// Declares the latched input symbol of `v` and returns it; a run reads the wire through the force tags.
fn latch_input(doc: &mut Doc, drv: &Drivers, id: &str, v: &Var, run: bool) -> String {
    let wire = &drv[&format!("{id}.{}", v.name)].1;
    let wire = match run {
        true => {
            let (on, val) = force_tags(doc, id, &v.name);
            either(&on, &val, wire)
        }
        false => wire.clone(),
    };
    let sym = format!("{id}.i.{}", v.name);
    let def = out_def(Kind::Analog, latch(v.ty, &wire));
    doc.outputs.0.push((sym.clone(), def));
    sym
}

fn plc(
    b: &Block,
    p: &Program,
    drv: &Drivers,
    doc: &mut Doc,
    at: &str,
    run: bool,
) -> Result<(), String> {
    let id = b.id.as_str();
    // the counter gains 1 per step; its rate is baked from dt, and the half step makes the compare robust to rounding
    // ponytail: the tick rate is baked from the file's dt, so stepping at another dt moves the scan instants
    let (tick, scan) = (format!("{id}.s.tick"), format!("{id}.s.scan"));
    ode(doc, &tick, "0".into(), format!("{:?}", 1.0 / doc.dt));
    let every = num(b, "scan").unwrap_or(1.0);
    let s_dt = doc.dt;
    let on = format!("(floor({tick} + 0.5) % {every:?} == 0)");
    doc.outputs
        .0
        .push((scan.clone(), out_def(Kind::Analog, on)));

    let mut s = Scan {
        id,
        cur: HashMap::new(),
        ms: (every * s_dt * 1e12).round() / 1e9,
        tys: p.vars.iter().map(|v| (v.name.clone(), v.ty)).collect(),
        force: HashMap::new(),
        held: vec![],
        writes: 0,
        scan: scan.clone(),
        kinds: (p.vars.iter())
            .map(|v| (v.name.clone(), format!("{:?}", v.ty)))
            .collect(),
        start: HashMap::new(),
        rung: String::new(),
        st: p.st.is_some(),
        doc,
    };
    for v in &p.vars {
        for part in ["v", "force", "forceval"] {
            let sym = format!("{id}.{part}.{}", v.name);
            s.doc.kinds.push((sym, format!("{:?}", v.ty)));
        }
        let sym = match v.address.as_deref().and_then(place) {
            Some(Place::In) => latch_input(s.doc, drv, id, v, run),
            _ => s.start_value(v, run),
        };
        s.cur.insert(v.name.clone(), sym);
    }
    s.body(p, at)?;
    s.keep_boxes(&scan);
    for v in &p.vars {
        let place = v.address.as_deref().and_then(place);
        if place != Some(Place::In) {
            let held = format!("{id}.v.{}", v.name);
            let next = &s.cur[&v.name];
            let target = format!("({scan} != 0 ? {next} : {held})");
            follow(
                s.doc,
                &held,
                format!("{:?}", v.init.unwrap_or(0.0)),
                target,
                INSTANT.into(),
            );
        }
        if place == Some(Place::Out) {
            let e = out_def(Kind::Analog, format!("{id}.v.{}", v.name));
            s.doc.outputs.0.push((format!("{id}.{}", v.name), e));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // tested here: a model file with `.inf` is refused before it reaches the type check
    #[test]
    fn real_and_time_init_must_be_finite() {
        for ty in [VarType::Real, VarType::Time] {
            assert!(init_fits(ty, -2.5));
            assert!(!init_fits(ty, f64::INFINITY) && !init_fits(ty, f64::NAN));
        }
    }
}
