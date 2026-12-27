//! PLCopen TC6 import and export of the LD subset a ladder `Program` can hold (docs/ladder.md, "PLCopen TC6").
//!
//! Provenance: the namespace and element names below follow the published PLCopen TC6 schema (`tc6_0201`).
//! OpenPLC Editor loads the test exports and builds them; the pin and wire positions written are what its code
//! generator reads. Behaviour comes from PLCopen and IEC 61131-3; no OpenPLC code is copied.
//!
//! Import rebuilds the rung tree from the links: a power element with several `connection`s is an OR join, an element
//! feeding several others is a fan-out, and the graph is reduced by series and parallel steps. A graph that does not
//! reduce is split after a timer or counter whose `Q` fans out; else it is refused naming the `localId`s left over,
//! never guessed.

use super::is_id;
use super::ladder::{
    address_ok, Coil, CoilMode, Compare, Contact, Counter, CounterKind, Edge, Math, MathOp, Move,
    Node, Operand, Parallel, Program, Rung, Timer, TimerKind, Var, VarType, STRING_REFUSED,
};
use crate::gt::escape as esc;
use roxmltree::Document;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

type N<'a> = roxmltree::Node<'a, 'a>;
type R<T> = Result<T, String>;
/// A link: the `refLocalId` and the `formalParameter` it names, if any.
type Ref = (i64, Option<String>);

const NS: &str = "http://www.plcopen.org/xml/tc6_0201";

const TIMERS: [(&str, TimerKind); 3] = [
    ("TON", TimerKind::Ton),
    ("TOF", TimerKind::Tof),
    ("TP", TimerKind::Tp),
];
const COUNTERS: [(&str, CounterKind); 2] = [("CTU", CounterKind::Ctu), ("CTD", CounterKind::Ctd)];
const CMP: [(&str, &str); 6] = [
    ("GT", ">"),
    ("GE", ">="),
    ("LT", "<"),
    ("LE", "<="),
    ("EQ", "=="),
    ("NE", "!="),
];
const MATH: [(&str, MathOp); 4] = [
    ("ADD", MathOp::Add),
    ("SUB", MathOp::Sub),
    ("MUL", MathOp::Mul),
    ("DIV", MathOp::Div),
];
/// Block type, its power input, its operand inputs, its power output.
type Spec = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);
const BLOCKS: [Spec; 16] = [
    ("TON", "IN", &["PT"], "Q"),
    ("TOF", "IN", &["PT"], "Q"),
    ("TP", "IN", &["PT"], "Q"),
    ("CTU", "CU", &["R", "PV"], "Q"),
    ("CTD", "CD", &["LD", "PV"], "Q"),
    ("GT", "EN", &["IN1", "IN2"], "OUT"),
    ("GE", "EN", &["IN1", "IN2"], "OUT"),
    ("LT", "EN", &["IN1", "IN2"], "OUT"),
    ("LE", "EN", &["IN1", "IN2"], "OUT"),
    ("EQ", "EN", &["IN1", "IN2"], "OUT"),
    ("NE", "EN", &["IN1", "IN2"], "OUT"),
    ("ADD", "EN", &["IN1", "IN2"], "ENO"),
    ("SUB", "EN", &["IN1", "IN2"], "ENO"),
    ("MUL", "EN", &["IN1", "IN2"], "ENO"),
    ("DIV", "EN", &["IN1", "IN2"], "ENO"),
    ("MOVE", "EN", &["IN"], "ENO"),
];
/// The two inputs of a bistable block and the coil each one drives, in the order they are written, so the last one wins:
/// `RS` is reset dominant, `SR` set dominant.
type Bistable = [(&'static str, CoilMode); 2];
const BISTABLES: [(&str, Bistable); 2] = [
    ("RS", [("S", CoilMode::Set), ("R1", CoilMode::Reset)]),
    ("SR", [("R", CoilMode::Reset), ("S1", CoilMode::Set)]),
];
/// The `localId` part of an element's key: a bistable's two coils use keys above it.
const ID: i64 = u32::MAX as i64;
/// Interface groups that hold program variables.
const GROUPS: [&str; 3] = ["localVars", "inputVars", "outputVars"];
/// LD body elements the importer knows (`comment` is skipped).
const KINDS: [&str; 7] = [
    "leftPowerRail",
    "rightPowerRail",
    "contact",
    "coil",
    "block",
    "inVariable",
    "outVariable",
];

fn spec(ty: &str) -> Option<&'static Spec> {
    BLOCKS.iter().find(|b| b.0 == ty)
}

fn out_param(ty: &str) -> &'static str {
    match pick(&BISTABLES, ty) {
        Some(_) => "Q1",
        None => spec(ty).map_or("", |b| b.3),
    }
}

fn pick<T: Copy>(table: &[(&str, T)], ty: &str) -> Option<T> {
    table.iter().find(|e| e.0 == ty).map(|e| e.1)
}

fn name_of<T: PartialEq + Copy>(table: &[(&'static str, T)], v: T) -> &'static str {
    table.iter().find(|e| e.1 == v).map_or("", |e| e.0)
}

/// What a name may be, appended to every refusal of one.
const RULE: &str = " (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)";

/// Names ferrofire keeps for itself (the live power keys, see `ladder::check`).
const RESERVED: [&str; 1] = ["pw"];

fn at(id: i64, m: impl Display) -> String {
    format!("localId {id}: {m}")
}

/// ferrofire's lowercase form of an IEC 61131-3 identifier, `None` when it is not one (or is reserved).
/// IEC 61131-3 identifiers ignore case: "Case shall not be significant in identifiers" (6.1.2 in the third edition,
/// 2.1.2 in the second). The clause numbers are those of the published contents pages; the wording is unverified.
fn fold(n: &str) -> Option<String> {
    let l = n.to_ascii_lowercase();
    (is_id(&l) && !RESERVED.contains(&l.as_str())).then_some(l)
}

/// A variable name, or `instance.Q|ET|CV` reading a timer or counter, in ferrofire's form (names lowercase, member
/// uppercase). The refusal names the identifier as the file wrote it.
fn check_name(n: &str) -> R<String> {
    let bad = || format!("`{n}` is not a valid variable name{RULE}");
    match n.split_once('.') {
        None => fold(n).ok_or_else(bad),
        Some((h, m)) => {
            let m = ["Q", "ET", "CV"]
                .into_iter()
                .find(|k| k.eq_ignore_ascii_case(m));
            Ok(format!(
                "{}.{}",
                fold(h).ok_or_else(bad)?,
                m.ok_or_else(bad)?
            ))
        }
    }
}

/// The two spellings of one name in `words` (`Motor`, `MOTOR`), as an error: they would silently become one variable.
fn collision<'a>(words: impl Iterator<Item = &'a str>, what: &str) -> R<()> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for w in words {
        let first = *seen.entry(w.to_ascii_lowercase()).or_insert(w);
        if first != w {
            return Err(format!(
                "{what} `{first}` and `{w}` are the same name (IEC 61131-3 identifiers ignore case); rename one in the file"
            ));
        }
    }
    Ok(())
}

/// Every name a pou spells: declared variables, instance names, and the variable and expression texts of its body.
fn check_collisions(pou: N) -> R<()> {
    let mut words = vec![];
    for n in pou.descendants().filter(|n| n.is_element()) {
        words.extend(n.attribute("instanceName"));
        let text = n.text().map(str::trim).unwrap_or("");
        match n.tag_name().name() {
            "variable" => words.push(n.attribute("name").unwrap_or(text)),
            "expression" => words.push(text),
            _ => {}
        }
    }
    let heads = words.into_iter().map(|w| w.split('.').next().unwrap_or(""));
    let ident = |w: &&str| {
        w.starts_with(|c: char| c.is_ascii_alphabetic())
            && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    collision(heads.filter(ident), "variables")
}

fn number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn operand(s: &str) -> R<Operand> {
    match number(s).or_else(|| parse_time(s)) {
        Some(n) => Ok(Operand::Num(n)),
        None => check_name(s).map(Operand::Var),
    }
}

/// `T#3s`, `T#250ms`, `TIME#1.5s` in milliseconds. Other units are not supported.
fn parse_time(s: &str) -> Option<f64> {
    let l = s.to_ascii_lowercase();
    let b = l.strip_prefix("t#").or_else(|| l.strip_prefix("time#"))?;
    let (n, k) = (b.strip_suffix("ms").map(|n| (n, 1.0)))
        .or_else(|| b.strip_suffix('s').map(|n| (n, 1000.0)))?;
    number(n).map(|v| v * k)
}

fn child<'a>(n: N<'a>, name: &str) -> Option<N<'a>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn text_of<'a>(n: N<'a>, name: &str) -> Option<&'a str> {
    let t = child(n, name)?.text()?.trim();
    (!t.is_empty()).then_some(t)
}

// ---------------------------------------------------------------- import

/// One program per `pou` that has an LD body, in document order. Pous with another body (ST, FBD, ...) are skipped.
pub fn import(xml: &str) -> R<Vec<(String, Program)>> {
    import_as(xml, None)
}

/// `import`, but with `into` the file must hold exactly one such pou and its program takes that name, whatever the
/// pou is called (the caller checks that name).
pub fn import_as(xml: &str, into: Option<&str>) -> R<Vec<(String, Program)>> {
    let doc = Document::parse(xml).map_err(|e| format!("TC6 XML: {e}"))?;
    let root = doc.root_element();
    check_root(root)?;
    let pous: Vec<_> = (root.descendants())
        .filter(|n| n.has_tag_name("pou"))
        .filter(|p| !matches!(p.attribute("pouType"), Some("function" | "functionBlock")))
        .filter_map(|p| Some((p, child(child(p, "body")?, "LD")?)))
        .collect();
    if pous.is_empty() {
        return Err("the project has no program pou with an LD body (function and functionBlock pous are skipped)".to_string());
    }
    if let Some(n) = into.filter(|_| pous.len() != 1) {
        return Err(format!(
            "the file has {} LD pous; importing into `{n}` needs exactly one",
            pous.len()
        ));
    }
    collision(pous.iter().filter_map(|(p, _)| p.attribute("name")), "pous")?;
    pous.into_iter()
        .map(|(p, ld)| pou_program(p, ld, into))
        .collect()
}

fn check_root(root: N) -> R<()> {
    let tag = root.tag_name();
    if tag.name() != "project" {
        return Err(format!(
            "not a PLCopen project: the root element is `{}`",
            tag.name()
        ));
    }
    match tag.namespace().unwrap_or("") {
        NS => Ok(()),
        ns => Err(format!(
            "not a PLCopen TC6 (tc6_0201) project: the namespace is `{ns}`"
        )),
    }
}

fn pou_program(pou: N, ld: N, into: Option<&str>) -> R<(String, Program)> {
    let name = pou.attribute("name").filter(|n| !n.is_empty());
    let name = name.ok_or("a pou has no name")?;
    let wrap = |e: String| format!("pou \"{name}\": {e}");
    let program = match into {
        Some(n) => n.to_string(),
        None => {
            fold(name).ok_or_else(|| wrap(format!("`{name}` is not a valid program name{RULE}")))?
        }
    };
    check_collisions(pou).map_err(wrap)?;
    let vars = read_vars(pou).map_err(wrap)?;
    let mut rungs = read_rungs(ld).map_err(wrap)?;
    let mut docs = instance_docs(pou);
    rungs.iter_mut().for_each(|r| describe(r, &mut docs));
    Ok((
        program,
        Program {
            vars,
            rungs,
            st: None,
        },
    ))
}

/// The description of each variable by folded name: where a timer or counter instance keeps its own.
fn instance_docs(pou: N) -> BTreeMap<String, String> {
    let groups = child(pou, "interface").into_iter();
    let vars = groups.flat_map(|i| i.children()).flat_map(|g| g.children());
    vars.filter_map(|v| Some((fold(v.attribute("name")?)?, read_desc(v)?)))
        .collect()
}

/// Moves each description to the first block of its instance, so a file cannot have one copied many times.
fn describe(rung: &mut [Node], docs: &mut BTreeMap<String, String>) {
    for n in rung {
        match n {
            Node::Timer(t) => t.desc = docs.remove(&t.instance),
            Node::Counter(c) => c.desc = docs.remove(&c.instance),
            Node::Parallel(p) => p.parallel.iter_mut().for_each(|l| describe(l, docs)),
            _ => {}
        }
    }
}

fn read_vars(pou: N) -> R<Vec<Var>> {
    let mut vars = vec![];
    let groups = child(pou, "interface")
        .into_iter()
        .flat_map(|i| i.children());
    for g in groups.filter(|g| g.is_element()) {
        let gn = g.tag_name().name();
        if !GROUPS.contains(&gn) {
            return Err(format!("variable group `{gn}` is not supported"));
        }
        for v in g.children().filter(|c| c.has_tag_name("variable")) {
            vars.extend(read_var(v)?);
        }
    }
    Ok(vars)
}

/// The IEC type name of a variable: `BOOL`, `INT`, `REAL`, `TIME`, `string`, or the `derived` name (`TON`, ...).
fn type_name<'a>(v: N<'a>) -> Option<&'a str> {
    let t = child(v, "type")?.children().find(|c| c.is_element())?;
    match t.tag_name().name() {
        "derived" => t.attribute("name"),
        other => Some(other),
    }
}

/// A declared variable; timer and counter instances (`derived TON`, ...) are implied by their blocks, so give `None`.
fn read_var(v: N) -> R<Option<Var>> {
    let name = v.attribute("name").ok_or("a variable has no name")?;
    let at = |e: String| format!("variable `{name}`: {e}");
    let lower =
        fold(name).ok_or_else(|| at(format!("`{name}` is not a valid variable name{RULE}")))?;
    let ty = type_name(v).ok_or_else(|| format!("variable `{name}` has no type"))?;
    if pick(&TIMERS, ty).is_some() || pick(&COUNTERS, ty).is_some() {
        return Ok(None);
    }
    let ty = var_type(ty).map_err(at)?;
    let address = v.attribute("address").filter(|a| !a.is_empty());
    check_address(address).map_err(at)?;
    let init = read_init(v, ty).map_err(at)?;
    let address = address.map(String::from);
    let desc = read_desc(v);
    Ok(Some(Var {
        name: lower,
        address,
        ty,
        init,
        desc,
    }))
}

/// The variable's description (each text run trimmed, runs joined by a space): `<documentation><p>text</p></documentation>` or `<documentation>text</documentation>`.
/// OpenPLC Editor writes `<documentation><p xmlns=XHTML>` with CDATA, the element export writes too.
fn read_desc(v: N) -> Option<String> {
    let d = child(v, "documentation")?;
    // all descendant text, so `<p>a</p><p>b</p>` reads "a b"; descriptions are trimmed
    let t = d
        .descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!t.is_empty()).then_some(t)
}

fn var_type(ty: &str) -> R<VarType> {
    match ty {
        "BOOL" => Ok(VarType::Bool),
        // a bistable instance is the BOOL its two coils write
        t if pick(&BISTABLES, t).is_some() => Ok(VarType::Bool),
        "INT" => Ok(VarType::Int),
        "REAL" => Ok(VarType::Real),
        "TIME" => Ok(VarType::Time),
        // the TC6 element is lowercase `<string/>`
        s if s.eq_ignore_ascii_case("STRING") || s.eq_ignore_ascii_case("WSTRING") => {
            Err(STRING_REFUSED.to_string())
        }
        other => Err(format!(
            "type {other} is not supported (BOOL, INT, REAL and TIME only)"
        )),
    }
}

fn check_address(a: Option<&str>) -> R<()> {
    match a.filter(|a| !address_ok(a)) {
        Some(a) => Err(format!("address `{a}` is not supported")),
        None => Ok(()),
    }
}

fn read_init(v: N, ty: VarType) -> R<Option<f64>> {
    let value = child(v, "initialValue").and_then(|i| child(i, "simpleValue"));
    let Some(t) = value.and_then(|s| s.attribute("value")) else {
        return Ok(None);
    };
    match t {
        t if t.eq_ignore_ascii_case("true") => Ok(Some(1.0)),
        t if t.eq_ignore_ascii_case("false") => Ok(Some(0.0)),
        t => number(t)
            .or_else(|| parse_time(t).filter(|_| ty == VarType::Time))
            .map(Some)
            .ok_or_else(|| format!("initial value `{t}` is not a number")),
    }
}

/// One LD element: its `localId`, its position in the document and its XML.
struct El<'a> {
    id: i64,
    ord: usize,
    x: N<'a>,
}

type Els<'a> = BTreeMap<i64, El<'a>>;

impl El<'_> {
    fn tag(&self) -> &str {
        self.x.tag_name().name()
    }
    fn ty(&self) -> &str {
        self.x.attribute("typeName").unwrap_or("")
    }
    fn err(&self, m: impl Display) -> String {
        at(self.id, m)
    }
}

fn elements(ld: N) -> R<Els> {
    let mut els = BTreeMap::new();
    for (ord, x) in ld.children().filter(|c| c.is_element()).enumerate() {
        let tag = x.tag_name().name();
        let raw = x.attribute("localId");
        if tag == "comment" {
            continue;
        }
        if !KINDS.contains(&tag) {
            return Err(match raw {
                Some(i) => format!("localId {i}: element `{tag}` is not supported"),
                None => format!("element `{tag}` is not supported (it has no localId)"),
            });
        }
        let bad = || format!("element `{tag}` has a bad localId `{}`", raw.unwrap_or(""));
        let id = i64::from(raw.and_then(|v| v.parse::<u32>().ok()).ok_or_else(bad)?);
        if els.insert(id, El { id, ord, x }).is_some() {
            return Err(format!("localId {id} appears twice"));
        }
    }
    Ok(els)
}

/// The links into `cp` (a `connectionPointIn`).
fn refs(cp: Option<N>, id: i64) -> R<Vec<Ref>> {
    let all = cp.into_iter().flat_map(|c| c.children());
    all.filter(|k| k.has_tag_name("connection"))
        .map(|k| {
            let r = k.attribute("refLocalId").unwrap_or("");
            let r = r
                .parse::<u32>()
                .map_err(|_| at(id, format!("refLocalId `{r}` is not a number")))?;
            let fp = k.attribute("formalParameter").filter(|f| !f.is_empty());
            Ok((i64::from(r), fp.map(String::from)))
        })
        .collect()
}

fn expression<'a>(e: &El<'a>) -> R<&'a str> {
    text_of(e.x, "expression").ok_or_else(|| e.err(format!("{} has no expression", e.tag())))
}

/// What the `outVariable`s of a body stand for.
#[derive(Default)]
struct Outs {
    /// Block id to the variable its `OUT` is written to.
    dest: BTreeMap<i64, String>,
    /// The `outVariable`s fed by power: each is a coil.
    coils: BTreeSet<i64>,
    /// The `outVariable`s fed by a timer's `ET` or a counter's `CV`: (instance, the move that copies it).
    copies: Vec<(String, Node)>,
}

fn outputs(els: &Els) -> R<Outs> {
    let mut outs = Outs::default();
    for e in els.values().filter(|e| e.tag() == "outVariable") {
        let from = refs(child(e.x, "connectionPointIn"), e.id)?;
        if !from.is_empty() && from.iter().all(|r| is_power(els, r)) {
            outs.coils.insert(e.id);
        } else if let Some(copy) = member_copy(e, els, &from)? {
            outs.copies.push(copy);
        } else {
            add_dest(e, els, &from, &mut outs.dest)?;
        }
    }
    Ok(outs)
}

/// Whether the link `r` carries power. A math or move block's unnamed output is its `OUT`, the value.
fn is_power(els: &Els, r: &Ref) -> bool {
    let Some(src) = els.get(&r.0) else {
        return false;
    };
    let valued = pick(&MATH, src.ty()).is_some() || src.ty() == "MOVE";
    match (src.tag(), r.1.as_deref()) {
        ("block", None) => !valued,
        ("block", Some(f)) => f == out_param(src.ty()),
        (tag, _) => matches!(tag, "contact" | "coil"),
    }
}

/// An `outVariable` fed by `ET` of a timer or `CV` of a counter, as the move that copies it.
fn member_copy(e: &El, els: &Els, from: &[Ref]) -> R<Option<(String, Node)>> {
    let [(id, Some(member))] = from else {
        return Ok(None);
    };
    let blocks = els.get(id).filter(|b| b.tag() == "block");
    let has = |b: &&El| match member.as_str() {
        "ET" => pick(&TIMERS, b.ty()).is_some(),
        "CV" => pick(&COUNTERS, b.ty()).is_some(),
        _ => false,
    };
    let Some(b) = blocks.filter(has) else {
        return Ok(None);
    };
    let inst = instance(b)?;
    let node = Node::Move(Move {
        from: Operand::Var(format!("{inst}.{member}")),
        to: target(e)?,
    });
    Ok(Some((inst, node)))
}

fn add_dest(e: &El, els: &Els, from: &[Ref], dest: &mut BTreeMap<i64, String>) -> R<()> {
    let blocks = |r: &Ref| els.get(&r.0).filter(|b| b.tag() == "block");
    if from.is_empty() || !from.iter().all(|r| blocks(r).is_some()) {
        return Err(e.err("outVariable must be fed by a block"));
    }
    let name = destination(e, from)?;
    for b in from.iter().filter_map(blocks) {
        if dest.insert(b.id, name.clone()).is_some() {
            return Err(b.err(format!("block {} has two outVariables", b.ty())));
        }
    }
    Ok(())
}

/// The variable an `outVariable` names.
fn target(e: &El) -> R<String> {
    unmodified(e, e.x, false)?;
    let name = expression(e)?;
    check_name(name).map_err(|m| e.err(m))
}

/// The variable an `outVariable` writes; it must take its block's `OUT`, whatever else the block has.
fn destination(e: &El, from: &[Ref]) -> R<String> {
    for (id, fp) in from {
        if let Some(f) = fp.as_deref().filter(|f| *f != "OUT") {
            return Err(e.err(format!(
                "output `{f}` of localId {id} is not the destination output (use `OUT`)"
            )));
        }
    }
    target(e)
}

/// A power element: what it is in the rung model and where it takes power from.
#[derive(Clone)]
struct Pw {
    node: Node,
    srcs: Vec<Ref>,
    ord: usize,
}

/// The power elements by key, and the bistables as (variable, pins).
type Powered = (BTreeMap<i64, Pw>, Vec<(String, Bistable)>);

fn power_els(els: &Els, outs: &Outs) -> R<Powered> {
    let (mut pw, mut bistables) = (BTreeMap::new(), vec![]);
    for e in els.values() {
        if let Some(pins) = pick(&BISTABLES, e.ty()) {
            bistables.push((bistable(e, els, pins, &mut pw)?, pins));
            continue;
        }
        if let Some(p) = power_el(e, els, outs)? {
            pw.insert(e.id, p);
        }
    }
    Ok((pw, bistables))
}

/// The element `e` as a power element, `None` when it is not one.
fn power_el(e: &El, els: &Els, outs: &Outs) -> R<Option<Pw>> {
    let (node, srcs) = match e.tag() {
        "contact" => contact(e),
        "coil" => coil(e),
        "block" => block(e, els, &outs.dest),
        "outVariable" if outs.coils.contains(&e.id) => out_coil(e),
        _ => return Ok(None),
    }?;
    srcs.iter().try_for_each(|r| check_src(e, r, els))?;
    let ord = e.ord;
    Ok(Some(Pw { node, srcs, ord }))
}

fn out_coil(e: &El) -> R<(Node, Vec<Ref>)> {
    let node = Node::Coil(Coil {
        coil: target(e)?,
        mode: None,
    });
    Ok((node, refs(child(e.x, "connectionPointIn"), e.id)?))
}

/// An `RS` or `SR` block: a coil per wired input, and at the block itself the contact that its `Q1` feeds from the rail.
/// Gives the variable, named as the instance.
fn bistable(e: &El, els: &Els, pins: Bistable, pw: &mut BTreeMap<i64, Pw>) -> R<String> {
    let var = pins_unmodified(e).and_then(|()| instance(e))?;
    let rail = rail_above(e, els)?;
    let ord = e.ord;
    let node = contact_on(var.clone());
    let srcs = vec![(rail, None)];
    pw.insert(e.id, Pw { node, srcs, ord });
    let list = child(e.x, "inputVariables")
        .into_iter()
        .flat_map(|i| i.children());
    for v in list.filter(|v| v.has_tag_name("variable")) {
        let p = v.attribute("formalParameter").unwrap_or("");
        let srcs = refs(child(v, "connectionPointIn"), e.id)?;
        if p == "EN" {
            check_en(e, els, &srcs)?;
            continue;
        }
        let (n, mode) = bistable_pin(e, p, pins)?;
        srcs.iter().try_for_each(|r| feed(e, r, els, rail, pw))?;
        pw.extend(bistable_coil(e, &var, (n, mode), srcs));
    }
    Ok(var)
}

/// The place of the input `p` in write order, and the coil it drives.
fn bistable_pin(e: &El, p: &str, pins: Bistable) -> R<(usize, CoilMode)> {
    let n = pins.iter().position(|x| x.0 == p);
    let n = n.ok_or_else(|| e.err(format!("block {} has no input `{p}`", e.ty())))?;
    Ok((n, pins[n].1))
}

/// The coil of input `n` of a bistable, with its key; none when the input is not wired.
fn bistable_coil(
    e: &El,
    var: &str,
    (n, mode): (usize, CoilMode),
    srcs: Vec<Ref>,
) -> Option<(i64, Pw)> {
    let node = Node::Coil(Coil {
        coil: var.into(),
        mode: Some(mode),
    });
    // keys in write order, so two legs of one parallel keep the dominance
    let key = ((n as i64 + 1) << 32) + e.id;
    let ord = e.ord;
    (!srcs.is_empty()).then_some((key, Pw { node, srcs, ord }))
}

/// The left rail the block's inputs hang from, or the body's only one: what its `Q1` contact takes power from.
fn rail_above(e: &El, els: &Els) -> R<i64> {
    let (mut todo, mut seen) = (vec![e.id], BTreeSet::new());
    while let Some(el) = todo.pop().and_then(|id| els.get(&id)) {
        if el.tag() == "leftPowerRail" {
            return Ok(el.id);
        }
        let links = el.x.descendants().filter(|c| c.has_tag_name("connection"));
        let ids = links.filter_map(|c| c.attribute("refLocalId")?.parse::<i64>().ok());
        todo.extend(ids.filter(|&i| seen.insert(i)));
    }
    match left_rails(els)?[..] {
        [rail] => Ok(rail),
        _ => Err(e.err(format!(
            "block {} has no input wired from a left power rail",
            e.ty()
        ))),
    }
}

fn contact_on(contact: String) -> Node {
    Node::Contact(Contact {
        contact,
        nc: None,
        edge: None,
    })
}

/// A source of a bistable input: a power element, or an `inVariable`, which reads as a contact on the rail.
fn feed(e: &El, r: &Ref, els: &Els, rail: i64, pw: &mut BTreeMap<i64, Pw>) -> R<()> {
    let Some(v) = els.get(&r.0).filter(|v| v.tag() == "inVariable") else {
        return check_src(e, r, els);
    };
    unmodified(v, v.x, false)?;
    let node = contact_on(check_name(expression(v)?).map_err(|m| v.err(m))?);
    let srcs = vec![(rail, None)];
    let ord = v.ord;
    pw.insert(v.id, Pw { node, srcs, ord });
    Ok(())
}

/// What a right rail takes power from must be a power element, though the rail itself adds nothing to a rung.
fn check_right_rails(els: &Els) -> R<()> {
    for e in els.values().filter(|e| e.tag() == "rightPowerRail") {
        // `ENO` is the enable chain, not power, and the rail takes nothing from it
        for cp in
            e.x.children()
                .filter(|c| c.has_tag_name("connectionPointIn"))
        {
            let all = refs(Some(cp), e.id)?;
            for r in all.iter().filter(|r| r.1.as_deref() != Some("ENO")) {
                check_src(e, r, els)?;
            }
        }
    }
    Ok(())
}

fn check_src(e: &El, r: &Ref, els: &Els) -> R<()> {
    let src = (els.get(&r.0))
        .ok_or_else(|| e.err(format!("refLocalId {} is not an element of this body", r.0)))?;
    match (src.tag(), &r.1) {
        ("leftPowerRail" | "contact" | "coil", _) => Ok(()),
        ("block", f) if f.as_deref().is_none_or(|f| f == out_param(src.ty())) => Ok(()),
        ("block", Some(f)) => Err(e.err(format!(
            "output `{f}` of localId {} is not a power output (use `{}`)",
            src.id,
            out_param(src.ty())
        ))),
        _ => Err(e.err(format!("refLocalId {} is not a power element", r.0))),
    }
}

fn flag(e: &El, attr: &str) -> R<bool> {
    match e.x.attribute(attr) {
        None | Some("false" | "0") => Ok(false),
        Some("true" | "1") => Ok(true),
        Some(v) => Err(e.err(format!("{attr}=\"{v}\" is not a boolean"))),
    }
}

fn no_edge(e: &El, what: &str) -> R<()> {
    match e.x.attribute("edge") {
        None | Some("none") => Ok(()),
        Some(_) => Err(e.err(format!("edge {what} are not supported"))),
    }
}

/// The variable a contact or coil names.
fn var_of(e: &El) -> R<String> {
    let v =
        text_of(e.x, "variable").ok_or_else(|| e.err(format!("{} has no variable", e.tag())))?;
    check_name(v).map_err(|m| e.err(m))
}

fn edge_attr(e: Option<Edge>) -> &'static str {
    match e {
        None => "none",
        Some(Edge::P) => "rising",
        Some(Edge::N) => "falling",
    }
}

fn contact(e: &El) -> R<(Node, Vec<Ref>)> {
    let nc = flag(e, "negated")?.then_some(true);
    let edge = match e.x.attribute("edge") {
        None | Some("none") => None,
        Some(_) if nc.is_some() => return Err(e.err("a negated edge contact is not supported")),
        Some("rising") => Some(Edge::P),
        Some("falling") => Some(Edge::N),
        Some(v) => return Err(e.err(format!("edge=\"{v}\" is not supported"))),
    };
    let node = Node::Contact(Contact {
        contact: var_of(e)?,
        nc,
        edge,
    });
    Ok((node, refs(child(e.x, "connectionPointIn"), e.id)?))
}

fn coil(e: &El) -> R<(Node, Vec<Ref>)> {
    no_edge(e, "coils")?;
    if flag(e, "negated")? {
        return Err(e.err("negated coils are not supported"));
    }
    let node = Node::Coil(Coil {
        coil: var_of(e)?,
        mode: coil_mode(e)?,
    });
    Ok((node, refs(child(e.x, "connectionPointIn"), e.id)?))
}

fn coil_mode(e: &El) -> R<Option<CoilMode>> {
    match e.x.attribute("storage") {
        None | Some("none") => Ok(None),
        Some("set") => Ok(Some(CoilMode::Set)),
        Some("reset") => Ok(Some(CoilMode::Reset)),
        Some(s) => Err(e.err(format!("coil storage `{s}` is not supported"))),
    }
}

/// A block as read: its id, type and operand expressions by `formalParameter`.
struct Blk<'a> {
    e: &'a El<'a>,
    ops: BTreeMap<String, String>,
}

impl Blk<'_> {
    fn need(&self, p: &str) -> R<&str> {
        let ops = self.ops.get(p).map(String::as_str);
        ops.ok_or_else(|| {
            self.e
                .err(format!("block {} needs input `{p}`", self.e.ty()))
        })
    }
    fn operand(&self, p: &str) -> R<Operand> {
        operand(self.need(p)?).map_err(|m| self.e.err(m))
    }
    fn dest(&self, dest: &BTreeMap<i64, String>) -> R<String> {
        let d = dest.get(&self.e.id);
        d.cloned().ok_or_else(|| {
            self.e
                .err(format!("block {} has no outVariable on `OUT`", self.e.ty()))
        })
    }
}

/// The folded `instanceName` of a block.
fn instance(e: &El) -> R<String> {
    let name = e.x.attribute("instanceName");
    let name = name.ok_or_else(|| e.err(format!("block {} has no instanceName", e.ty())))?;
    fold(name).ok_or_else(|| e.err(format!("`{name}` is not a valid variable name{RULE}")))
}

fn block(e: &El, els: &Els, dest: &BTreeMap<i64, String>) -> R<(Node, Vec<Ref>)> {
    let ty = e.ty();
    let s = spec(ty).ok_or_else(|| e.err(format!("block type `{ty}` is not supported")))?;
    pins_unmodified(e)?;
    let (links, ops) = inputs(e, els, s)?;
    let power = implied_en(e, els)?.unwrap_or(links);
    Ok((block_node(&Blk { e, ops }, dest)?, power))
}

fn block_node(b: &Blk, dest: &BTreeMap<i64, String>) -> R<Node> {
    let ty = b.e.ty();
    if let Some(k) = pick(&TIMERS, ty) {
        timer(b, k)
    } else if let Some(k) = pick(&COUNTERS, ty) {
        counter(b, k)
    } else {
        boxed(b, dest)
    }
}

/// OpenPLC wires every block's `EN` from the left rail or the previous block's `ENO`: always-on power, no logic, so it
/// is dropped. Anything else on `EN` (a contact, also one in front of the block that gives the `ENO`) would gate the
/// block and is refused rather than lost.
fn check_en(e: &El, els: &Els, links: &[Ref]) -> R<()> {
    let (mut todo, mut seen) = (links.to_vec(), BTreeSet::new());
    while let Some((id, fp)) = todo.pop() {
        match els.get(&id) {
            Some(s) if s.tag() == "leftPowerRail" => {}
            Some(s) if s.tag() == "block" && fp.as_deref() == Some("ENO") => {
                if seen.insert(id) {
                    todo.extend(en_links(s)?);
                }
            }
            _ => {
                return Err(e.err(format!(
                    "block {} input `EN` must come from the left power rail or an ENO output that is always on",
                    e.ty()
                )))
            }
        }
    }
    Ok(())
}

/// What the `EN` input of the block `e` is wired from.
fn en_links(e: &El) -> R<Vec<Ref>> {
    let pins = child(e.x, "inputVariables").into_iter();
    let en = pins
        .flat_map(|i| i.children())
        .find(|v| v.attribute("formalParameter") == Some("EN"));
    refs(en.and_then(|v| child(v, "connectionPointIn")), e.id)
}

/// A `negated`, `edge` or `storage` modifier on a block pin, `inVariable` or `outVariable` changes the logic, so it is refused and
/// never dropped. `rising_ok`: a counter's count input counts rising edges anyway.
fn unmodified(e: &El, n: N, rising_ok: bool) -> R<()> {
    let negated = !matches!(n.attribute("negated"), None | Some("false" | "0"));
    let edge = match n.attribute("edge") {
        None | Some("none") => false,
        Some("rising") => !rising_ok,
        Some(_) => true,
    };
    let stored = !matches!(n.attribute("storage"), None | Some("none"));
    (!negated && !edge && !stored)
        .then_some(())
        .ok_or_else(|| e.err("a negated, edge or storage block pin or variable is not supported"))
}

fn pins_unmodified(e: &El) -> R<()> {
    for list in ["inputVariables", "outputVariables"] {
        let pins = child(e.x, list).into_iter().flat_map(|l| l.children());
        for v in pins.filter(|v| v.has_tag_name("variable")) {
            let p = v.attribute("formalParameter").unwrap_or("");
            unmodified(e, v, matches!((e.ty(), p), ("CTU", "CU") | ("CTD", "CD")))?;
        }
    }
    Ok(())
}

/// A comparison drawn without `EN` is always evaluated, the same as `EN` on the left rail: that rail.
// ponytail: one left rail only. With several there is no telling which, so it stays refused.
fn implied_en(e: &El, els: &Els) -> R<Option<Vec<Ref>>> {
    let has_en = |v: N| v.attribute("formalParameter") == Some("EN");
    if pick(&CMP, e.ty()).is_none() || e.x.descendants().any(has_en) {
        return Ok(None);
    }
    Ok(match left_rails(els)?[..] {
        [rail] => Some(vec![(rail, None)]),
        _ => None,
    })
}

/// The power input's links and the operand expressions of a block.
fn inputs(e: &El, els: &Els, s: &Spec) -> R<(Vec<Ref>, BTreeMap<String, String>)> {
    let (mut power, mut ops) = (vec![], BTreeMap::new());
    let list = child(e.x, "inputVariables")
        .into_iter()
        .flat_map(|i| i.children());
    for v in list.filter(|v| v.has_tag_name("variable")) {
        let p = v.attribute("formalParameter").unwrap_or("");
        let links = refs(child(v, "connectionPointIn"), e.id)?;
        if p == "EN" && s.1 != "EN" {
            check_en(e, els, &links)?;
        } else if p == s.1 {
            power = links;
        } else if s.2.contains(&p) {
            ops.extend(operand_expr(e, els, p, &links)?.map(|x| (p.to_string(), x)));
        } else {
            return Err(e.err(format!("block {} has no input `{p}`", s.0)));
        }
    }
    Ok((power, ops))
}

/// The expression of the `inVariable` wired to input `p`; `None` when the input is not wired.
fn operand_expr(e: &El, els: &Els, p: &str, links: &[Ref]) -> R<Option<String>> {
    match links {
        [] => Ok(None),
        [(id, _)] => {
            let v = els.get(id).filter(|v| v.tag() == "inVariable");
            let v = v.ok_or_else(|| e.err(format!("input `{p}` must come from an inVariable")))?;
            unmodified(v, v.x, false)?;
            Ok(Some(expression(v)?.to_string()))
        }
        _ => Err(e.err(format!("input `{p}` has more than one wire"))),
    }
}

fn timer(b: &Blk, kind: TimerKind) -> R<Node> {
    let pt = b.need("PT")?;
    let preset_ms = match parse_time(pt) {
        Some(ms) => Operand::Num(ms),
        None => Operand::Var(check_name(pt).map_err(|_| {
            b.e.err(format!("`{pt}` is not a time literal (T#<n>s or T#<n>ms)"))
        })?),
    };
    Ok(Node::Timer(Timer {
        timer: kind,
        instance: instance(b.e)?,
        preset_ms,
        desc: None,
    }))
}

fn counter(b: &Blk, kind: CounterKind) -> R<Node> {
    let pv = b.need("PV")?;
    let preset = match number(pv) {
        Some(n) => Operand::Num(n),
        None => Operand::Var(check_name(pv).map_err(|m| b.e.err(m))?),
    };
    let reset = b.ops.get("R").or_else(|| b.ops.get("LD"));
    let reset = reset.map(|r| check_name(r).map_err(|m| b.e.err(m)));
    let reset = reset.transpose()?;
    Ok(Node::Counter(Counter {
        counter: kind,
        instance: instance(b.e)?,
        preset,
        reset,
        desc: None,
    }))
}

fn compare(b: &Blk, op: &str) -> R<Node> {
    let (a, c) = (b.operand("IN1")?, b.operand("IN2")?);
    Ok(Node::Compare(Compare {
        compare: op.to_string(),
        a,
        b: c,
    }))
}

/// Compare, math and move blocks.
fn boxed(b: &Blk, dest: &BTreeMap<i64, String>) -> R<Node> {
    let ty = b.e.ty();
    if let Some(op) = pick(&CMP, ty) {
        return compare(b, op);
    }
    let to = b.dest(dest)?;
    match pick(&MATH, ty) {
        Some(math) => Ok(Node::Math(Math {
            math,
            a: b.operand("IN1")?,
            b: b.operand("IN2")?,
            to,
        })),
        None => Ok(Node::Move(Move {
            from: b.operand("IN")?,
            to,
        })),
    }
}

/// Left rails top to bottom (`position y`, then document order). A body with none is an empty program.
fn left_rails(els: &Els) -> R<Vec<i64>> {
    let rails = els.values().filter(|e| e.tag() == "leftPowerRail");
    Ok(rails.map(|e| e.id).collect())
}

fn read_rungs(ld: N) -> R<Vec<Rung>> {
    let els = elements(ld)?;
    let outs = outputs(&els)?;
    let (pw, bistables) = power_els(&els, &outs)?;
    check_right_rails(&els)?;
    let mut later = vec![];
    let (rungs, seen) = rungs_of(&left_rails(&els)?, &els, &pw, &mut later)?;
    all_reached(&pw, &seen)?;
    with_copies(ordered(rungs, &bistables, &later)?, outs.copies)
}

fn all_reached(pw: &BTreeMap<i64, Pw>, seen: &BTreeSet<i64>) -> R<()> {
    match pw.keys().find(|k| !seen.contains(k)) {
        Some(id) => Err(format!(
            "localId {id} is not connected to a left power rail"
        )),
        None => Ok(()),
    }
}

/// Where `var`'s two coils (0 and 1, in write order) and its contacts (2) come in `rung`.
fn ranks(rung: &[Node], var: &str, pins: Bistable, out: &mut Vec<usize>) {
    for n in rung {
        match n {
            Node::Coil(c) if c.coil == var => {
                out.extend(pins.iter().position(|p| Some(p.1) == c.mode))
            }
            Node::Contact(c) if c.contact == var => out.push(2),
            Node::Parallel(p) => (p.parallel.iter()).for_each(|b| ranks(b, var, pins, out)),
            _ => {}
        }
    }
}

/// Whether `a` must run before `b`: it writes a bistable that `b` then writes or reads.
fn before(a: &Rung, b: &Rung, bistables: &[(String, Bistable)]) -> bool {
    bistables.iter().any(|(var, pins)| {
        let of = |r: &Rung| {
            let mut out = vec![];
            ranks(r, var, *pins, &mut out);
            out
        };
        let (a, b) = (of(a), of(b));
        a.iter().min() < b.iter().max() && !a.is_empty()
    })
}

/// The rungs in diagram order, except that each bistable's coils come in write order and before its contact.
fn ordered(mut rest: Vec<Rung>, bistables: &[(String, Bistable)], later: &Later) -> R<Vec<Rung>> {
    let mut out: Vec<Rung> = vec![];
    while !rest.is_empty() {
        let free = |r: &Rung| !rest.iter().any(|s| s != r && before(s, r, bistables));
        let next = rest.iter().position(free).unwrap_or_default();
        out.push(rest.remove(next));
    }
    for (var, pins) in bistables {
        let mut all = vec![];
        out.iter().for_each(|r| ranks(r, var, *pins, &mut all));
        if !all.is_sorted() {
            return Err(format!(
                "block `{var}`: its inputs cannot be written before its output is read in rung order"
            ));
        }
    }
    taps_follow(&out, later)?;
    Ok(out)
}

/// A rung that reads a split box's output still comes after the box's rung, so it sees the value of this scan.
fn taps_follow(rungs: &[Rung], later: &Later) -> R<()> {
    for (inst, readers) in later {
        let mut before = rungs.iter().take_while(|r| !holds(r, inst));
        if before.any(|r| readers.contains(r)) {
            return Err(format!(
                "`{inst}.Q` feeds a rung that would run before the rung of `{inst}`: not supported"
            ));
        }
    }
    Ok(())
}

/// Whether `r` holds the block of the timer or counter `inst`.
fn holds(r: &Rung, inst: &str) -> bool {
    let mut found = vec![];
    instances(r, &mut found);
    found.iter().any(|f| f.0 == inst)
}

/// Each `ET` or `CV` copy as a rung of its own, so it runs with or without power, right after its block's rung.
fn with_copies(mut rungs: Vec<Rung>, copies: Vec<(String, Node)>) -> R<Vec<Rung>> {
    for (inst, node) in copies.into_iter().rev() {
        let i = rungs.iter().position(|r| holds(r, &inst));
        let i = i.ok_or_else(|| format!("no rung holds the block of `{inst}`"))?;
        if let Node::Move(m) = &node {
            // any use of the target in that rung would see the value of the scan before
            if format!("{:?}", rungs.get(i)).contains(&format!("\"{}\"", m.to)) {
                return Err(format!(
                    "`{}` takes a value of `{inst}` and is used in the rung of `{inst}`: not supported",
                    m.to
                ));
            }
        }
        rungs.insert(i + 1, vec![node]);
    }
    Ok(rungs)
}

/// The ids wired into each pin (`connectionPointIn`) of the right rails.
fn right_pins(els: &Els) -> Vec<Vec<i64>> {
    let rails = els.values().filter(|e| e.tag() == "rightPowerRail");
    let pins = rails.flat_map(|e| e.x.children().map(move |c| (e.id, c)));
    pins.filter(|(_, c)| c.has_tag_name("connectionPointIn"))
        .filter_map(|(id, c)| refs(Some(c), id).ok())
        .map(|p| p.into_iter().map(|r| r.0).collect())
        .collect()
}

/// Networks wired into one right rail pin are joined there, so they are one network.
fn join_pins(mut nets: Vec<Vec<i64>>, pins: &[Vec<i64>]) -> Vec<Vec<i64>> {
    for pin in pins {
        let (hit, mut rest): (Vec<_>, Vec<_>) =
            (nets.into_iter()).partition(|n| n.iter().any(|m| pin.contains(m)));
        if !hit.is_empty() {
            rest.push(hit.concat());
        }
        nets = rest;
    }
    nets
}

/// The rungs of the body, in order, and every element id they used. A rung is a network of linked elements once the
/// rails are removed (elements that merely touch the same rail are not linked, unless they meet at one right rail pin),
/// so several rungs may share one left rail and a rail with nothing on it is an empty rung.
/// Order: by `position` y, which is the left rail's when it feeds one network or its elements have none, else the
/// network's top-most element; ties by the rails' document order, then the network's smallest localId.
fn rungs_of(
    rails: &[i64],
    els: &Els,
    pw: &BTreeMap<i64, Pw>,
    later: &mut Later,
) -> R<(Vec<Rung>, BTreeSet<i64>)> {
    let adj = adjacency(pw);
    let (mut seen, mut nets) = (BTreeSet::new(), BTreeMap::<i64, Vec<Vec<i64>>>::new());
    for &start in pw.keys() {
        if seen.contains(&start) {
            continue;
        }
        let members = network(start, &adj, &mut seen);
        match rail_of(&members, rails, pw)? {
            Some(l) => nets.entry(l).or_default().push(members),
            // not powered: left out of `seen` so the caller names it
            None => members.iter().for_each(|m| {
                seen.remove(m);
            }),
        }
    }
    let pins = right_pins(els);
    let mut keyed = vec![];
    for &l in rails {
        keyed.extend(rail_rungs(
            &els[&l],
            els,
            join_pins(nets.remove(&l).unwrap_or_default(), &pins),
            pw,
            rails,
            later,
        )?);
        seen.insert(l);
    }
    keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok((keyed.into_iter().map(|k| k.1).collect(), seen))
}

/// A rung's sort key: y, the rail's document order, the network's smallest localId (0 when the rail has one).
type Key = (f64, usize, i64);

/// The rungs of one left rail with their keys: none gives one empty rung.
fn rail_rungs(
    rail: &El,
    els: &Els,
    nets: Vec<Vec<i64>>,
    pw: &BTreeMap<i64, Pw>,
    rails: &[i64],
    later: &mut Later,
) -> R<Vec<(Key, Rung)>> {
    let ry = pos_y(rail).unwrap_or(0.0);
    let several = nets.len() > 1;
    let mut out = vec![];
    for mut members in nets.clone() {
        members.sort_unstable();
        let top = (members.iter().filter_map(|m| pos_y(&els[&(m & ID)]))).min_by(f64::total_cmp);
        let key = if several {
            (top.unwrap_or(ry), rail.ord, members[0])
        } else {
            (ry, rail.ord, 0)
        };
        let rungs = rungs_in(rail.id, &members, pw, rails, later)?;
        out.extend(rungs.into_iter().map(|r| (key, r)));
    }
    if nets.is_empty() {
        out.push(((ry, rail.ord, 0), vec![]));
    }
    Ok(out)
}

/// The `position` y of an element.
fn pos_y(e: &El) -> Option<f64> {
    child(e.x, "position").and_then(|p| p.attribute("y")?.parse::<f64>().ok())
}

/// The left rail a network takes power from; `None` when it takes none, an error when it takes it from two.
fn rail_of(members: &[i64], rails: &[i64], pw: &BTreeMap<i64, Pw>) -> R<Option<i64>> {
    let mut found = None;
    for m in members {
        for r in pw[m].srcs.iter().filter(|r| rails.contains(&r.0)) {
            if *found.get_or_insert(r.0) != r.0 {
                return Err(format!("localId {m} takes power from two left power rails"));
            }
        }
    }
    Ok(found)
}

/// Who is linked to whom among the power elements, both directions (rails excluded).
fn adjacency(pw: &BTreeMap<i64, Pw>) -> BTreeMap<i64, Vec<i64>> {
    let mut adj: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (&id, p) in pw {
        for r in p.srcs.iter().filter(|r| pw.contains_key(&r.0)) {
            adj.entry(id).or_default().push(r.0);
            adj.entry(r.0).or_default().push(id);
        }
    }
    adj
}

/// The power elements linked (either direction) to `start`, itself included.
fn network(start: i64, adj: &BTreeMap<i64, Vec<i64>>, seen: &mut BTreeSet<i64>) -> Vec<i64> {
    let (mut todo, mut members) = (vec![start], vec![start]);
    seen.insert(start);
    while let Some(n) = todo.pop() {
        for &m in adj.get(&n).into_iter().flatten() {
            if seen.insert(m) {
                members.push(m);
                todo.push(m);
            }
        }
    }
    members
}

/// Added to a reader's key for the contact that stands for the box output it was wired to.
const TAP: i64 = 3 << 32;

/// A split box's instance and the rungs that read its output: they must stay after the box's rung.
type Later = Vec<(String, Vec<Rung>)>;

/// The rungs of one network: one when it reduces, else what `split` makes of it, else the refusal.
fn rungs_in(
    l: i64,
    members: &[i64],
    pw: &BTreeMap<i64, Pw>,
    rails: &[i64],
    later: &mut Later,
) -> R<Vec<Rung>> {
    reduce(l, members, pw, rails)
        .map(|r| vec![r])
        .or_else(|e| split(l, members, pw, rails, later).ok_or(e))
}

/// Most timers and counters a network may have to be split: each split goes one level deeper, and a file may hold any
/// number of them.
const MAX_BOXES: usize = 100;

/// The box ends its own rung and every element it fed reads `inst.Q` from the rail, in rungs after it. `None` when no
/// timer or counter can be cut off, when a part still does not reduce, or when a rung after the box writes what the
/// box's rung reads.
fn split(
    l: i64,
    members: &[i64],
    pw: &BTreeMap<i64, Pw>,
    rails: &[i64],
    later: &mut Later,
) -> Option<Vec<Rung>> {
    let (inst, net, taps, parts) = cut(l, members, pw)?;
    let (first, rest) = parts.split_first()?;
    let mut out = rungs_in(l, first, &net, rails, later).ok()?;
    if writes_back(&net, taps, rest, &out) {
        return None;
    }
    let mut readers = vec![];
    for part in rest {
        readers.extend(rungs_in(l, part, &net, rails, later).ok()?);
    }
    later.push((inst.to_string(), readers.clone()));
    out.extend(readers);
    Some(out)
}

/// The instance of a timer or counter.
fn box_name(n: &Node) -> Option<&str> {
    match n {
        Node::Timer(t) => Some(&t.instance),
        Node::Counter(c) => Some(&c.instance),
        _ => None,
    }
}

/// A network cut after one of its boxes: the box's instance, the rewired elements, the new contacts on its `Q`, and the
/// parts, the box's own first.
type Cut<'a> = (&'a str, BTreeMap<i64, Pw>, Vec<i64>, Vec<Vec<i64>>);

/// The first cut that works.
fn cut<'a>(l: i64, members: &[i64], pw: &'a BTreeMap<i64, Pw>) -> Option<Cut<'a>> {
    let boxes: Vec<_> = (members.iter())
        .filter_map(|&m| Some((m, box_name(&pw[&m].node)?)))
        .collect();
    if boxes.len() > MAX_BOXES {
        return None;
    }
    boxes.iter().find_map(|&b| cut_off(l, members, pw, b))
}

/// `None` when the box does not feed several elements, or when one of them stays linked to the box's own part.
fn cut_off<'a>(
    l: i64,
    members: &[i64],
    pw: &BTreeMap<i64, Pw>,
    (from, inst): (i64, &'a str),
) -> Option<Cut<'a>> {
    let reads = |r: &&i64| pw[*r].srcs.iter().any(|s| s.0 == from);
    let readers: Vec<i64> = members.iter().filter(reads).copied().collect();
    if readers.len() < 2 {
        return None;
    }
    let mut net = members.iter().map(|&m| (m, pw[&m].clone())).collect();
    let taps = tap(&mut net, l, (from, inst), &readers);
    let parts = parts(&net, from);
    let apart = !taps.iter().any(|t| parts[0].contains(t));
    apart.then_some((inst, net, taps, parts))
}

/// Whether a coil of `parts` that the box does not feed (through its `taps`) writes a variable that `rungs` read. The rungs would then see it
/// one scan late.
fn writes_back(
    net: &BTreeMap<i64, Pw>,
    mut todo: Vec<i64>,
    parts: &[Vec<i64>],
    rungs: &[Rung],
) -> bool {
    let mut fed = BTreeSet::new();
    let mut readers = BTreeMap::<i64, Vec<i64>>::new();
    for (&k, p) in net {
        p.srcs
            .iter()
            .for_each(|s| readers.entry(s.0).or_default().push(k));
    }
    while let Some(k) = todo.pop() {
        if fed.insert(k) {
            todo.extend(readers.get(&k).into_iter().flatten());
        }
    }
    let text = format!("{rungs:?}");
    let own = parts.iter().flatten().filter(|m| !fed.contains(m));
    own.filter_map(|m| match &net[m].node {
        Node::Coil(c) => Some(format!("\"{}\"", c.coil)),
        _ => None,
    })
    .any(|name| text.contains(&name))
}

/// Rewires each reader of the box `from` to its own `inst.Q` contact on the rail; gives the new keys.
fn tap(
    net: &mut BTreeMap<i64, Pw>,
    rail: i64,
    (from, inst): (i64, &str),
    readers: &[i64],
) -> Vec<i64> {
    let ord = net[&from].ord;
    let mut taps = vec![];
    for &r in readers {
        // a reader of two split boxes gets two
        let mut key = r + TAP;
        while net.contains_key(&key) {
            key += TAP;
        }
        let srcs = net.get_mut(&r).into_iter().flat_map(|p| &mut p.srcs);
        srcs.filter(|s| s.0 == from).for_each(|s| *s = (key, None));
        let node = contact_on(format!("{inst}.Q"));
        let srcs = vec![(rail, None)];
        net.insert(key, Pw { node, srcs, ord });
        taps.push(key);
    }
    taps
}

/// The networks of `net`: the one holding `from` first, the others in the document order of their elements.
fn parts(net: &BTreeMap<i64, Pw>, from: i64) -> Vec<Vec<i64>> {
    let (adj, mut seen) = (adjacency(net), BTreeSet::new());
    let mut out = vec![];
    for &k in net.keys() {
        if !seen.contains(&k) {
            let mut members = network(k, &adj, &mut seen);
            members.sort_unstable();
            out.push(members);
        }
    }
    let first = |p: &Vec<i64>| p.iter().filter(|&&m| m < TAP).map(|m| net[m].ord).min();
    out.sort_by_key(|p| (!p.contains(&from), first(p)));
    out
}

/// The rung graph: vertices are series chains of elements, edges are power links. `SRC` is the rail, `END` the sink.
#[derive(Default)]
struct V {
    rung: Rung,
    ord: usize,
    ids: Vec<i64>,
    preds: BTreeSet<i64>,
    succs: BTreeSet<i64>,
}

type G = BTreeMap<i64, V>;

const SRC: i64 = -1;
const END: i64 = -2;

fn reduce(l: i64, members: &[i64], pw: &BTreeMap<i64, Pw>, rails: &[i64]) -> R<Rung> {
    if members.is_empty() {
        return Ok(vec![]);
    }
    let mut g = graph(members, pw, rails)?;
    while series(&mut g) || parallel(&mut g) {}
    let mut ids: Vec<i64> = (g.iter())
        .filter(|(k, _)| **k >= 0)
        .flat_map(|(_, v)| v.ids.clone())
        .collect();
    ids.sort_unstable();
    let whole = |v: &V| v.preds == BTreeSet::from([SRC]) && v.succs == BTreeSet::from([END]);
    match g.values_mut().find(|v| !v.ids.is_empty()) {
        Some(v) if ids.len() == v.ids.len() && whole(v) => Ok(std::mem::take(&mut v.rung)),
        _ => {
            let real: BTreeSet<i64> = ids.iter().map(|i| i & ID).collect();
            let list: Vec<String> = real.iter().map(i64::to_string).collect();
            Err(format!(
                "rung at leftPowerRail localId {l} is not series/parallel reducible (localIds {})",
                list.join(", ")
            ))
        }
    }
}

fn graph(members: &[i64], pw: &BTreeMap<i64, Pw>, rails: &[i64]) -> R<G> {
    let mut g = G::new();
    for &m in members {
        let p = &pw[&m];
        let preds = p
            .srcs
            .iter()
            .map(|r| if rails.contains(&r.0) { SRC } else { r.0 });
        g.insert(
            m,
            V {
                rung: vec![p.node.clone()],
                ord: p.ord,
                ids: vec![m],
                preds: preds.collect(),
                succs: BTreeSet::new(),
            },
        );
    }
    for &m in members {
        for p in g[&m].preds.clone() {
            g.entry(p).or_default().succs.insert(m);
        }
    }
    for &m in members {
        if g[&m].succs.is_empty() {
            g.entry(END).or_default().preds.insert(m);
            g.entry(m).or_default().succs.insert(END);
        }
    }
    Ok(g)
}

fn single(s: &BTreeSet<i64>) -> Option<i64> {
    s.iter().next().copied().filter(|_| s.len() == 1)
}

/// `u -> v` where `v` is the only successor of `u` and `u` the only predecessor of `v`: one chain.
fn series(g: &mut G) -> bool {
    let pair = g.iter().filter(|(k, _)| **k >= 0).find_map(|(&u, vu)| {
        let v = single(&vu.succs).filter(|&v| v >= 0 && v != u)?;
        (single(&g[&v].preds) == Some(u)).then_some((u, v))
    });
    let Some((u, v)) = pair else { return false };
    let b = g.remove(&v).unwrap_or_default();
    for &s in &b.succs {
        relink(g, s, &[v], u);
    }
    let a = g.entry(u).or_default();
    a.rung.extend(b.rung);
    a.ids.extend(b.ids);
    a.ord = a.ord.min(b.ord);
    a.succs = b.succs;
    true
}

/// In `node`'s predecessors, replace `from` by `to`.
fn relink(g: &mut G, node: i64, from: &[i64], to: i64) {
    let n = g.entry(node).or_default();
    n.preds.retain(|p| !from.contains(p));
    n.preds.insert(to);
}

/// The bistable and write place of the first coil the leg `v` holds.
fn write_of(v: &V) -> Option<(i64, i64)> {
    let coils = v.ids.iter().filter(|i| (1..=2).contains(&(**i >> 32)));
    coils.map(|i| (i & ID, i >> 32)).min()
}

/// Where the leg `k` goes among `legs`: document order, but a bistable's second coil never before its first.
fn leg_key(g: &G, legs: &[i64], k: i64) -> (usize, Option<i64>) {
    let own = write_of(&g[&k]);
    // the legs of the same bistable written up to this one, itself included
    let upto = |o: &&i64| {
        let pair = own.zip(write_of(&g[*o]));
        pair.is_some_and(|(a, b)| a.0 == b.0 && b.1 <= a.1)
    };
    let ord = legs.iter().filter(upto).map(|o| g[o].ord).max();
    (ord.unwrap_or(g[&k].ord), own.map(|w| w.1))
}

/// Vertices with the same single predecessor and the same single successor: branches of one parallel.
fn parallel(g: &mut G) -> bool {
    let mut groups: BTreeMap<(i64, i64), Vec<i64>> = BTreeMap::new();
    for (&k, v) in g.iter().filter(|(k, _)| **k >= 0) {
        if let (Some(p), Some(s)) = (single(&v.preds), single(&v.succs)) {
            groups.entry((p, s)).or_default().push(k);
        }
    }
    let Some(((p, s), mut ks)) = groups.into_iter().find(|(_, ks)| ks.len() > 1) else {
        return false;
    };
    let legs = ks.clone();
    ks.sort_by_key(|&k| leg_key(g, &legs, k));
    let first = ks[0];
    let mut merged = V {
        preds: BTreeSet::from([p]),
        succs: BTreeSet::from([s]),
        ord: usize::MAX,
        ..V::default()
    };
    let mut branches = vec![];
    for k in &ks {
        let v = g.remove(k).unwrap_or_default();
        merged.ord = merged.ord.min(v.ord);
        merged.ids.extend(v.ids);
        match v.rung.as_slice() {
            [Node::Parallel(inner)] => branches.extend(inner.parallel.clone()),
            _ => branches.push(v.rung),
        }
    }
    merged.rung = vec![Node::Parallel(Parallel { parallel: branches })];
    g.insert(first, merged);
    g.entry(p).or_default().succs.retain(|x| !ks.contains(x));
    g.entry(p).or_default().succs.insert(first);
    relink(g, s, &ks, first);
    true
}

// ---------------------------------------------------------------- export

const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!-- written by ferrofire; checked with OpenPLC Editor's loader and code generator, not in its window -->\n";

type Types<'a> = BTreeMap<&'a str, VarType>;

/// The type of an operand: a declared variable's, or `TIME` for a timer's `ET`.
fn type_of(types: &Types, v: &str) -> Option<VarType> {
    match v.split_once('.') {
        Some((_, "ET")) => Some(VarType::Time),
        _ => types.get(v).copied(),
    }
}

/// The operand expressions of a compare, math or move box. A literal takes its form from the variables beside it (the
/// other operand and the destination `to`): `T#<n>ms` beside a TIME unless the box scales (`MUL`, `DIV`), else with a
/// decimal point beside a REAL.
fn texts(
    types: &Types,
    ops: &[(&'static str, &Operand)],
    to: Option<&str>,
    scale: bool,
) -> Vec<(&'static str, String)> {
    let vars = ops.iter().filter_map(|(_, o)| match o {
        Operand::Var(v) => Some(v.as_str()),
        Operand::Num(_) => None,
    });
    let beside: Vec<_> = vars.chain(to).filter_map(|v| type_of(types, v)).collect();
    let time = !scale && beside.contains(&VarType::Time);
    let real = beside.contains(&VarType::Real);
    let text = |o: &Operand| match o {
        Operand::Num(n) if time => format!("T#{n}ms"),
        Operand::Num(n) if real => format!("{n:?}"),
        Operand::Num(n) => n.to_string(),
        Operand::Var(v) => v.clone(),
    };
    ops.iter().map(|(p, o)| (*p, text(o))).collect()
}

/// A point or a size, in the editor's pixels.
type Pt = (usize, usize);

/// A power output: element id, the `formalParameter` it is read from (empty: the element has just one), pin position.
type Out = (usize, &'static str, Pt);

/// The distance between two columns and between two rows, and the height of a pin below the top of its row. A column
/// holds a box with its `inVariable`s on the left and its `outVariable` on the right.
const COL: usize = 240;
const ROW: usize = 100;
const PIN: usize = 20;
/// Contacts and coils, and the box of a block.
const SIZE: Pt = (60, 40);
const RAIL: Pt = (10, 40);
const VAR: Pt = (60, 20);

fn rel((x, y): Pt) -> String {
    format!("<relPosition x=\"{x}\" y=\"{y}\"/>")
}

fn cout(pin: Pt) -> String {
    format!("<connectionPointOut>{}</connectionPointOut>", rel(pin))
}

/// The corners of a wire from the input pin `to` back to the output pin `from`. A fan-out bends just after its source,
/// an OR join (`join`) just before its target.
fn wire(to: Pt, from: Pt, join: bool) -> String {
    let x = if join { to.0 - 10 } else { from.0 + 10 };
    let bent = [to, (x, to.1), (x, from.1), from];
    let straight = [to, from];
    let points = if to.1 == from.1 {
        &straight[..]
    } else {
        &bent[..]
    };
    (points.iter())
        .map(|(x, y)| format!("<position x=\"{x}\" y=\"{y}\"/>"))
        .collect()
}

/// `<connectionPointIn>` of the pin on the left edge, `y` below the top, of an element at `at`, with one `connection` per source (several sources are
/// an OR join).
fn cin(at: Pt, y: usize, ins: &[Out]) -> String {
    let to = (at.0, at.1 + y);
    let c: String = (ins.iter())
        .map(|&(id, p, from)| {
            let fp = if p.is_empty() {
                String::new()
            } else {
                format!(" formalParameter=\"{p}\"")
            };
            let points = wire(to, from, ins.len() > 1);
            format!("<connection refLocalId=\"{id}\"{fp}>{points}</connection>")
        })
        .collect();
    format!("<connectionPointIn>{}{c}</connectionPointIn>", rel((0, y)))
}

/// A block to write: its type, instance, operand inputs (parameter, expression) and the variable its `OUT` feeds.
struct WBlock {
    ty: &'static str,
    inst: Option<String>,
    args: Vec<(&'static str, String)>,
    dest: Option<String>,
}

#[derive(Default)]
struct W<'a> {
    /// the declared variables' types
    types: Types<'a>,
    next: usize,
    /// y of the rung being written
    y: usize,
    lines: Vec<String>,
}

fn gx(col: usize) -> usize {
    140 + COL * col
}

impl W<'_> {
    fn id(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    fn el(&mut self, tag: &str, id: usize, attrs: &str, (x, y): Pt, (w, h): Pt, inner: &str) {
        self.lines.push(format!(
            "<{tag} localId=\"{id}\" height=\"{h}\" width=\"{w}\"{attrs}><position x=\"{x}\" y=\"{y}\"/>{inner}</{tag}>"
        ));
    }

    fn rung(&mut self, r: &Rung) {
        let (l, y) = (self.id(), self.y);
        let pin = (RAIL.0, PIN);
        let inner = format!(
            "<connectionPointOut formalParameter=\"\">{}</connectionPointOut>",
            rel(pin)
        );
        self.el("leftPowerRail", l, "", (0, y), RAIL, &inner);
        let from = vec![(l, "", (pin.0, y + pin.1))];
        let (outs, cols, rows) = self.series(r, from, 0, 0);
        let rr = self.id();
        let at = (gx(cols), y);
        let inner = cin(at, PIN, &outs);
        self.el("rightPowerRail", rr, "", at, RAIL, &inner);
        self.y += ROW * rows;
    }

    /// Writes `r` after `ins`; gives its outputs, columns and rows.
    fn series(
        &mut self,
        r: &Rung,
        mut ins: Vec<Out>,
        col: usize,
        row: usize,
    ) -> (Vec<Out>, usize, usize) {
        let (mut c, mut rows) = (col, 1);
        for n in r {
            let (o, w, h) = self.node(n, &ins, c, row);
            ins = o;
            c += w;
            rows = rows.max(h);
        }
        (ins, c - col, rows)
    }

    fn node(&mut self, n: &Node, ins: &[Out], col: usize, row: usize) -> (Vec<Out>, usize, usize) {
        let at = (gx(col), self.y + ROW * row);
        let one = |o| (vec![o], 1, 1);
        match n {
            Node::Parallel(p) => self.branches(&p.parallel, ins, col, row),
            Node::Contact(c) => {
                let attrs = format!(
                    " negated=\"{}\" edge=\"{}\"",
                    c.nc == Some(true),
                    edge_attr(c.edge)
                );
                one(self.simple("contact", &attrs, at, ins, &c.contact))
            }
            Node::Coil(c) => {
                let storage = match c.mode {
                    Some(CoilMode::Set) => "set",
                    Some(CoilMode::Reset) => "reset",
                    _ => "none",
                };
                let attrs = format!(" negated=\"false\" storage=\"{storage}\"");
                one(self.simple("coil", &attrs, at, ins, &c.coil))
            }
            other => one(self.block(&blk(other, &self.types), at, ins)),
        }
    }

    fn branches(
        &mut self,
        bs: &[Rung],
        ins: &[Out],
        col: usize,
        row: usize,
    ) -> (Vec<Out>, usize, usize) {
        let (mut outs, mut w, mut rows) = (vec![], 0, 0);
        for b in bs {
            let (o, bw, bh) = self.series(b, ins.to_vec(), col, row + rows);
            outs.extend(o);
            w = w.max(bw);
            rows += bh;
        }
        (outs, w, rows)
    }

    fn simple(&mut self, tag: &str, attrs: &str, at: Pt, ins: &[Out], var: &str) -> Out {
        let id = self.id();
        let out = (SIZE.0, PIN);
        let inner = format!(
            "{}{}<variable>{}</variable>",
            cin(at, PIN, ins),
            cout(out),
            esc(var)
        );
        self.el(tag, id, attrs, at, SIZE, &inner);
        (id, "", (at.0 + out.0, at.1 + out.1))
    }

    /// The pins of a block's operands, each fed by an `inVariable` of its own on its left.
    fn operands(&mut self, args: &[(&str, String)], at: Pt) -> String {
        let mut pins = String::new();
        for (k, (p, e)) in args.iter().enumerate() {
            let v = self.id();
            let y = PIN * (k + 2);
            let pos = (at.0 - 80, at.1 + y - VAR.1 / 2);
            let pin = (VAR.0, VAR.1 / 2);
            let inner = format!("{}<expression>{}</expression>", cout(pin), esc(e));
            self.el("inVariable", v, "", pos, VAR, &inner);
            let from = (v, "", (pos.0 + pin.0, pos.1 + pin.1));
            pins += &format!(
                "<variable formalParameter=\"{p}\">{}</variable>",
                cin(at, y, &[from])
            );
        }
        pins
    }

    /// The `outVariable` that takes the `OUT` of block `id`.
    fn destination(&mut self, d: &str, id: usize, from: Pt) {
        let v = self.id();
        let at = (from.0 + 20, from.1 - VAR.1 / 2);
        let wire = cin(at, VAR.1 / 2, &[(id, "OUT", from)]);
        let inner = format!("{wire}<expression>{}</expression>", esc(d));
        self.el("outVariable", v, "", at, VAR, &inner);
    }

    fn block(&mut self, b: &WBlock, at: Pt, ins: &[Out]) -> Out {
        let id = self.id();
        let power = spec(b.ty).map_or("", |s| s.1);
        let inputs = format!(
            "<variable formalParameter=\"{power}\">{}</variable>{}",
            cin(at, PIN, ins),
            self.operands(&b.args, at)
        );
        let out = out_param(b.ty);
        // OpenPLC Editor reads a block drawn with `EN` as one whose first output is `ENO`
        let names = match (power, out) {
            ("EN", "ENO") => vec!["ENO", "OUT"],
            ("EN", _) => vec!["ENO", out],
            _ => vec![out],
        };
        let pin = |n: &str| {
            let k = names.iter().position(|x| *x == n).unwrap_or_default();
            (SIZE.0, PIN * (k + 1))
        };
        let outputs: String = (names.iter())
            .map(|n| {
                format!(
                    "<variable formalParameter=\"{n}\">{}</variable>",
                    cout(pin(n))
                )
            })
            .collect();
        let inst =
            (b.inst.as_ref()).map_or(String::new(), |i| format!(" instanceName=\"{}\"", esc(i)));
        let attrs = format!(" typeName=\"{}\"{inst}", b.ty);
        let inner = format!("<inputVariables>{inputs}</inputVariables><inOutVariables/><outputVariables>{outputs}</outputVariables>");
        let size = (SIZE.0, PIN * (1 + names.len().max(1 + b.args.len())));
        self.el("block", id, &attrs, at, size, &inner);
        let abs = |n| (at.0 + pin(n).0, at.1 + pin(n).1);
        if let Some(d) = &b.dest {
            self.destination(d, id, abs("OUT"));
        }
        (id, out, abs(out))
    }
}

/// The block a box element is written as.
fn blk(n: &Node, types: &Types) -> WBlock {
    let plain = |ty, args, dest| WBlock {
        ty,
        inst: None,
        args,
        dest,
    };
    match n {
        Node::Timer(t) => WBlock {
            ty: name_of(&TIMERS, t.timer),
            inst: Some(t.instance.clone()),
            args: vec![("PT", preset(&t.preset_ms))],
            dest: None,
        },
        Node::Counter(c) => counter_blk(c),
        Node::Compare(c) => {
            let ty = CMP.iter().find(|e| e.1 == c.compare).map_or("", |e| e.0);
            let args = texts(types, &[("IN1", &c.a), ("IN2", &c.b)], None, false);
            plain(ty, args, None)
        }
        Node::Math(m) => {
            let scale = matches!(m.math, MathOp::Mul | MathOp::Div);
            let ops = [("IN1", &m.a), ("IN2", &m.b)];
            let args = texts(types, &ops, Some(&m.to), scale);
            plain(name_of(&MATH, m.math), args, Some(m.to.clone()))
        }
        Node::Move(m) => {
            let args = texts(types, &[("IN", &m.from)], Some(&m.to), false);
            plain("MOVE", args, Some(m.to.clone()))
        }
        Node::Contact(_) | Node::Coil(_) | Node::Parallel(_) => unreachable!("written by W::node"),
    }
}

/// The block a counter is written as; its reset pin is `R` for CTU and `LD` for CTD.
fn counter_blk(c: &Counter) -> WBlock {
    let reset = if c.counter == CounterKind::Ctu {
        "R"
    } else {
        "LD"
    };
    let pv = match &c.preset {
        Operand::Num(x) => x.to_string(),
        Operand::Var(n) => n.clone(),
    };
    let mut args = vec![("PV", pv)];
    args.extend(c.reset.iter().map(|r| (reset, r.clone())));
    WBlock {
        ty: name_of(&COUNTERS, c.counter),
        inst: Some(c.instance.clone()),
        args,
        dest: None,
    }
}

/// A timer's `PT`: a time literal, or the variable's name.
fn preset(o: &Operand) -> String {
    match o {
        Operand::Num(ms) => format!("T#{ms}ms"),
        Operand::Var(n) => n.clone(),
    }
}

/// The `documentation` of a variable; nothing for a blank description.
fn doc_xml(desc: Option<&str>) -> String {
    (desc.filter(|d| !d.trim().is_empty())).map_or(String::new(), |d| {
        format!(
            "<documentation><p xmlns=\"http://www.w3.org/1999/xhtml\">{}</p></documentation>",
            esc(d)
        )
    })
}

fn var_xml(v: &Var) -> String {
    let address =
        (v.address.as_ref()).map_or(String::new(), |a| format!(" address=\"{}\"", esc(a)));
    let (ty, init): (_, fn(f64) -> String) = match v.ty {
        VarType::Bool => ("BOOL", |i| i.to_string()),
        VarType::Int => ("INT", |i| i.to_string()),
        VarType::Real => ("REAL", |i| format!("{i:?}")),
        VarType::Time => ("TIME", |i| format!("T#{i}ms")),
    };
    let init = (v.init).map_or(String::new(), |i| {
        format!(
            "<initialValue><simpleValue value=\"{}\"/></initialValue>",
            init(i)
        )
    });
    let doc = doc_xml(v.desc.as_deref());
    format!(
        "<variable name=\"{}\"{address}><type><{ty}/></type>{init}{doc}</variable>",
        esc(&v.name)
    )
}

/// A timer or counter instance as (name, type, description).
type Instance = (String, &'static str, Option<String>);

/// The timer and counter instances of `r`, first use first.
fn instances(r: &Rung, out: &mut Vec<Instance>) {
    for n in r {
        let found = match n {
            Node::Timer(t) => {
                let ty = name_of(&TIMERS, t.timer);
                Some((t.instance.clone(), ty, t.desc.clone()))
            }
            Node::Counter(c) => {
                let ty = name_of(&COUNTERS, c.counter);
                Some((c.instance.clone(), ty, c.desc.clone()))
            }
            Node::Parallel(p) => {
                p.parallel.iter().for_each(|b| instances(b, out));
                None
            }
            _ => None,
        };
        if let Some(f) = found.filter(|f| !out.iter().any(|o| o.0 == f.0)) {
            out.push(f);
        }
    }
}

/// Writes `p` as a PLCopen TC6 project with one program pou named `name`, positions on a grid.
pub fn export(name: &str, p: &Program) -> String {
    let mut w = W {
        types: p.vars.iter().map(|v| (v.name.as_str(), v.ty)).collect(),
        ..W::default()
    };
    p.rungs.iter().for_each(|r| w.rung(r));
    let mut inst = vec![];
    p.rungs.iter().for_each(|r| instances(r, &mut inst));
    let vars: String = (p.vars.iter().map(var_xml))
        .chain(inst.iter().map(|(n, t, desc)| {
            format!(
                "<variable name=\"{}\"><type><derived name=\"{t}\"/></type>{}</variable>",
                esc(n),
                doc_xml(desc.as_deref())
            )
        }))
        .map(|l| l + "\n")
        .collect();
    let name = esc(name);
    format!(
        "{HEADER}<project xmlns=\"{NS}\">\n\
<fileHeader companyName=\"ferrofire\" productName=\"ferrofire\" productVersion=\"1\" creationDateTime=\"2000-01-01T00:00:00\"/>\n\
<contentHeader name=\"{name}\"><coordinateInfo><fbd><scaling x=\"0\" y=\"0\"/></fbd><ld><scaling x=\"0\" y=\"0\"/></ld><sfc><scaling x=\"0\" y=\"0\"/></sfc></coordinateInfo></contentHeader>\n\
<types><dataTypes/><pous><pou name=\"{name}\" pouType=\"program\"><interface><localVars>\n{vars}</localVars></interface><body><LD>\n{}\n</LD></body></pou></pous></types>\n\
<instances><configurations/></instances>\n</project>\n",
        w.lines.join("\n")
    )
}
