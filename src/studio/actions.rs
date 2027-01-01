//! Actions over a diagram that the HTTP API and the MCP server share: validate, simulate, explain, import, bundle.

use super::lessons::{self as engine, CheckResult, ScoreResult};
use super::workspace::{Op, Shared, WsError};
use crate::bundle::{self, Arch};
use crate::lessons::{self, Lesson, LessonSource, Step, StepKind};
use crate::model::diagram::{
    block_ports, boxes, import as case_import, to_yaml, Diagram, Dir, Param, PortKind,
};
use crate::model::{Kind, Model, Value, WriteSpec};
use crate::power::case::{parse_m, parse_py};
use crate::power::feeder::Picture;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub block: Option<String>,
    pub port: Option<String>,
    pub message: String,
    /// Where `block` is when it is in a subsystem: `Pump house › pump`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `None` is an error; `Some("warning")` does not stop the model loading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<&'static str>,
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

type Attr = Option<(String, Option<String>)>;

/// `block <id>` or ``block `<id>` ``.
fn by_block(msg: &str, ids: &[&str]) -> Attr {
    let (_, rest) = msg.split_once("block ")?;
    let id: String = rest
        .trim_start_matches('`')
        .chars()
        .take_while(|c| is_id_char(*c))
        .collect();
    // "has no port `p`" names the missing port itself, which `attribute` keeps although no port of the block has it
    let port = rest
        .split_once(" has no port `")
        .and_then(|(_, p)| p.split_once('`'))
        .map(|(p, _)| p.to_string());
    ids.contains(&id.as_str()).then_some((id, port))
}

/// `wire <from> -> <to>`: the `to` end.
fn by_wire(msg: &str, ids: &[&str]) -> Attr {
    let (_, rest) = msg.split_once("wire ")?;
    let (_, to) = rest.split_once(" -> ")?;
    let to: String = to
        .chars()
        .take_while(|c| is_id_char(*c) || *c == '.')
        .collect();
    let (b, p) = to.split_once('.')?;
    ids.contains(&b).then(|| (b.into(), Some(p.into())))
}

/// The first `<id>.<port>` token.
fn by_token(msg: &str, ids: &[&str]) -> Attr {
    msg.split(|c: char| !is_id_char(c) && c != '.')
        .filter_map(|t| t.split_once('.'))
        .find(|(b, p)| ids.contains(b) && !p.is_empty())
        .map(|(b, p)| (b.into(), Some(p.trim_end_matches('.').into())))
}

/// The block and port an engine error text points at. ponytail: text heuristic over the first error; structured
/// errors from the engine are a follow-up if it misattributes.
fn attribute(d: &Diagram, msg: &str) -> (Option<String>, Option<String>) {
    let ids: Vec<&str> = d.blocks.iter().map(|b| b.id.as_str()).collect();
    match by_block(msg, &ids)
        .or_else(|| by_wire(msg, &ids))
        .or_else(|| by_token(msg, &ids))
    {
        Some((b, p)) => {
            // a token like `plc1.start_stop.rung` is a program name, not a port: keep the block only
            let real = |p: &str| {
                let blk = d.blocks.iter().find(|x| x.id == b);
                msg.contains(&format!("has no port `{p}`"))
                    || blk
                        .and_then(|x| block_ports(d, x).ok())
                        .is_some_and(|ps| ps.iter().any(|(n, _)| n == p))
            };
            let p = p.filter(|p| real(p));
            (Some(b), p)
        }
        None => (None, None),
    }
}

/// Empty when the diagram loads as a model; else the first problem lowering finds.
pub fn validate(d: &Diagram, dir: &Path) -> Vec<Issue> {
    let unused = (d.programs.keys())
        .filter(|n| {
            !d.blocks.iter().any(|b| {
                b.ty == "plc" && b.params.get("program") == Some(&Param::Text((*n).clone()))
            })
        })
        .map(|n| Issue {
            block: None,
            port: None,
            message: format!("program `{n}` is not used by any plc block"),
            path: None,
            severity: Some("warning"),
        });
    let (failed, devices) = match load(d, dir) {
        Ok(m) => (None, super::devices::problems(&m, &d.devices)),
        Err(e) => (Some(e), vec![]),
    };
    let devices = devices.into_iter().map(|message| Issue {
        block: None,
        port: None,
        message,
        path: None,
        severity: Some("warning"),
    });
    failed.into_iter().chain(unused).chain(devices).collect()
}

/// The tags of `d` an RTU can serve.
pub fn device_tags(d: &Diagram, dir: &Path) -> Result<Vec<TagInfo>, Issue> {
    let m = load(d, dir)?;
    Ok(super::devices::servable(&m, tags_of(&m)))
}

/// The `config.xml` of every RTU and FEP of `d`, by device name.
pub fn device_configs(d: &Diagram, dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let m = load(d, dir).map_err(|e| e.message)?;
    super::devices::configs(&m, &d.devices)
}

#[derive(Debug, Clone, Deserialize)]
pub struct TimedWrite {
    pub t: f64,
    pub tag: String,
    /// A number, a bool, or a mode name of a tag with modes.
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SimRequest {
    pub seconds: f64,
    #[serde(default)]
    pub writes: Vec<TimedWrite>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trace {
    pub t: Vec<f64>,
    pub series: BTreeMap<String, Vec<f64>>,
    pub refused: Vec<String>,
}

#[derive(Debug)]
pub enum SimError {
    Load(Vec<Issue>),
    Bad(String),
}

const MAX_STEPS: f64 = 200_000.0;
/// Cap on steps * substeps: the diagram's own `substeps` multiplies the work per step.
const MAX_WORK: u64 = 2_000_000;
const MAX_SAMPLES: usize = 5_000;

/// A write as a model value, for every studio write path. A mode name of `modes` is its index; the refusal lists them.
pub(crate) fn write_value(
    tag: &str,
    v: &serde_json::Value,
    modes: Option<&[String]>,
) -> Result<Value, String> {
    let val = match v {
        serde_json::Value::Bool(b) => Some(Value::Binary(*b)),
        serde_json::Value::Number(n) => n.as_f64().map(Value::Analog),
        serde_json::Value::String(s) => (modes.into_iter().flatten())
            .position(|m| m == s)
            .map(|i| Value::Analog(i as f64)),
        _ => None,
    };
    val.ok_or_else(|| match modes {
        Some(m) => format!(
            "write to `{tag}`: value must be a number or a mode name ({})",
            m.join(", ")
        ),
        None => format!("write to `{tag}`: value must be a number or a bool"),
    })
}

/// `spec.check`, the refusal of a tag with modes listing them.
pub(crate) fn check_write(
    spec: WriteSpec,
    tag: &str,
    v: Value,
    modes: Option<&[String]>,
) -> Result<(), String> {
    spec.check(tag, v).map_err(|e| match modes {
        Some(m) => format!("{e} (modes: {})", m.join(", ")),
        None => e,
    })
}

/// What a run, a simulation or a tag list is made from: a diagram, or the text of a run-only (version 1) model,
/// which is the file `<name>.yaml` as it is.
#[derive(Debug, Clone)]
pub enum Source {
    Diagram(Diagram),
    Model { name: String, text: String },
}

impl Source {
    /// Device name -> the block that makes it, so that a result can be shown on the canvas. Empty without blocks.
    pub fn blocks(&self) -> HashMap<String, String> {
        match self {
            Source::Diagram(d) => crate::model::diagram::device_blocks(d),
            Source::Model { .. } => HashMap::new(),
        }
    }
}

impl From<&Diagram> for Source {
    fn from(d: &Diagram) -> Source {
        Source::Diagram(d.clone())
    }
}

impl Source {
    /// The model's step and its substeps per step.
    fn timing(&self, m: &Model) -> (f64, usize) {
        match self {
            Source::Diagram(d) => (d.dt, d.substeps.unwrap_or(1)),
            Source::Model { .. } => (m.dt, 1),
        }
    }

    /// The model text: the diagram as YAML, or the model file as it is.
    fn yaml(&self) -> String {
        match self {
            Source::Diagram(d) => to_yaml(d),
            Source::Model { text, .. } => text.clone(),
        }
    }
}

/// `load` for either kind. A model that does not load gets the template's fetch command added when its data file is
/// missing.
pub(crate) fn load_source(s: &Source, dir: &Path) -> Result<Model, Issue> {
    load_source_as(s, dir, false)
}

/// `load_source` for a studio run: a diagram's plc variables also carry force tags.
pub(crate) fn load_source_for_run(s: &Source, dir: &Path) -> Result<Model, Issue> {
    load_source_as(s, dir, true)
}

fn load_source_as(s: &Source, dir: &Path, run: bool) -> Result<Model, Issue> {
    match s {
        Source::Diagram(d) => load_as(d, dir, run),
        Source::Model { name, text } => Model::load_in(text, Some(dir)).map_err(|m| Issue {
            block: None,
            port: None,
            path: None,
            severity: None,
            message: hinted(m, text, dir, name),
        }),
    }
}

/// `m` and, when the data file of a template is missing, the command that gets it.
fn hinted(m: String, text: &str, dir: &Path, name: &str) -> String {
    match crate::templates::hint_for(text, dir, name) {
        Some(h) => format!("{m}\n{h}"),
        None => m,
    }
}

/// What is inside the feeder of `s`, `None` when it has no feeder.
pub(crate) fn feeder_picture(s: &Source, dir: &Path) -> Result<Option<Picture>, String> {
    let got = crate::model::feeder_picture(&s.yaml(), Some(dir));
    match s {
        Source::Diagram(_) => got,
        Source::Model { name, text } => got.map_err(|m| hinted(m, text, dir, name)),
    }
}

pub(crate) fn load(d: &Diagram, dir: &Path) -> Result<Model, Issue> {
    load_as(d, dir, false)
}

fn load_as(d: &Diagram, dir: &Path, run: bool) -> Result<Model, Issue> {
    let load = if run {
        Model::load_for_run
    } else {
        Model::load_in
    };
    load(&to_yaml(d), Some(dir)).map_err(|message| {
        let (block, port) = attribute(d, &message);
        Issue {
            path: block.as_ref().and_then(|b| boxes::path(d, b)),
            block,
            port,
            message,
            severity: None,
        }
    })
}

/// Steps to run, refused when `seconds` is not sane or too long.
fn step_count(seconds: f64, dt: f64, substeps: usize) -> Result<usize, SimError> {
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(SimError::Bad("seconds must be finite and >= 0".into()));
    }
    let steps = (seconds / dt).round();
    if steps > MAX_STEPS {
        return Err(SimError::Bad(format!(
            "{steps} steps is over the limit of {MAX_STEPS}; shorten `seconds` or raise dt"
        )));
    }
    if (steps as u64).saturating_mul(substeps as u64) > MAX_WORK {
        return Err(SimError::Bad(format!(
            "{steps} steps x {substeps} substeps is over the limit of {MAX_WORK}; shorten `seconds`, raise dt or lower `substeps`"
        )));
    }
    Ok(steps as usize)
}

/// The tags to record: those asked for, else every published tag.
fn pick_tags(m: &Model, asked: &[String]) -> Result<Vec<String>, SimError> {
    let all: Vec<String> = m.tags().map(|(t, _)| t.to_string()).collect();
    match asked.iter().find(|t| !all.contains(t)) {
        Some(t) => Err(SimError::Bad(format!("`{t}` is not a published tag"))),
        None if asked.is_empty() => Ok(all),
        None => Ok(asked.to_vec()),
    }
}

/// Latch one write; the reason when the model refuses it.
fn apply(m: &mut Model, tag: &str, v: Value) -> Option<String> {
    let modes = m.input_modes(tag);
    if let Some(e) = (m.write_spec(tag)).and_then(|s| check_write(s, tag, v, modes).err()) {
        return Some(e);
    }
    let rejected = !m.apply_writes(&[(tag.to_string(), v)]).is_empty();
    rejected.then(|| {
        m.write_refusal(tag)
            .unwrap_or_else(|| format!("`{tag}` is not a writable tag"))
    })
}

fn plot(v: Option<Value>) -> f64 {
    match v {
        Some(Value::Analog(x)) => x,
        Some(Value::Binary(b)) => f64::from(u8::from(b)),
        None => f64::NAN,
    }
}

/// The writes in time order, with their values read by `write_value`.
fn sorted_writes<'a>(
    ws: &'a [TimedWrite],
    m: &Model,
) -> Result<Vec<(f64, &'a str, Value)>, SimError> {
    let mut v = ws
        .iter()
        .map(|w| {
            if !w.t.is_finite() || w.t < 0.0 {
                return Err(SimError::Bad(format!(
                    "write time {} is not a finite time >= 0",
                    w.t
                )));
            }
            let v = write_value(&w.tag, &w.value, m.input_modes(&w.tag)).map_err(SimError::Bad)?;
            Ok((w.t, w.tag.as_str(), v))
        })
        .collect::<Result<Vec<_>, SimError>>()?;
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(v)
}

fn sample(m: &Model, now: f64, out: &mut Trace) {
    out.t.push(now);
    for (tag, s) in out.series.iter_mut() {
        s.push(plot(m.get(tag)));
    }
}

type Writes<'a> = std::iter::Peekable<std::vec::IntoIter<(f64, &'a str, Value)>>;

/// Latch every write due at `now`, noting the ones the model refuses.
fn apply_due(m: &mut Model, writes: &mut Writes, now: f64, dt: f64, refused: &mut Vec<String>) {
    while let Some((_, tag, v)) = writes.next_if(|(t, _, _)| *t <= now + dt * 1e-6) {
        refused.extend(apply(m, tag, v));
    }
}

pub fn simulate(src: impl Into<Source>, dir: &Path, r: &SimRequest) -> Result<Trace, SimError> {
    let writes = |m: &Model| sorted_writes(&r.writes, m);
    trace(&src.into(), dir, r.seconds, writes, &r.tags)
}

fn trace<'a>(
    src: &Source,
    dir: &Path,
    seconds: f64,
    writes: impl FnOnce(&Model) -> Result<Vec<(f64, &'a str, Value)>, SimError>,
    tags: &[String],
) -> Result<Trace, SimError> {
    let mut m = load_source(src, dir).map_err(|i| SimError::Load(vec![i]))?;
    let (dt, substeps) = src.timing(&m);
    let steps = step_count(seconds, dt, substeps)?;
    let tags = pick_tags(&m, tags)?;
    let mut writes = writes(&m)?.into_iter().peekable();
    let k = steps.div_ceil(MAX_SAMPLES).max(1);
    let mut out = Trace {
        t: vec![],
        series: tags.iter().map(|t| (t.clone(), vec![])).collect(),
        refused: vec![],
    };
    for i in 0..=steps {
        let now = i as f64 * dt;
        apply_due(&mut m, &mut writes, now, dt, &mut out.refused);
        if i % k == 0 || i == steps {
            sample(&m, now, &mut out);
        }
        if i < steps {
            m.step(dt);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    pub base: Trace,
    pub scenario: Trace,
}

pub const NO_TRACE_TAG: &str = "Pick a published tag to trace. The written tags are not published.";

/// Run the model twice from its initial state: as it is, and with every write at t = 0. The traced tags are the
/// published written tags, then the published picked tags.
pub fn preview(
    src: impl Into<Source>,
    dir: &Path,
    writes: &[(String, Value)],
    picked: &[String],
    seconds: f64,
) -> Result<Preview, SimError> {
    let src = src.into();
    let m = load_source(&src, dir).map_err(|i| SimError::Load(vec![i]))?;
    let mut tags: Vec<String> = vec![];
    for t in writes.iter().map(|w| &w.0).chain(picked) {
        if m.tags().any(|(p, _)| p == t) && !tags.contains(t) {
            tags.push(t.clone());
        }
    }
    if tags.is_empty() {
        return Err(SimError::Bad(NO_TRACE_TAG.into()));
    }
    let at0 = writes.iter().map(|(t, v)| (0.0, t.as_str(), *v)).collect();
    Ok(Preview {
        base: trace(&src, dir, seconds, |_| Ok(vec![]), &tags)?,
        scenario: trace(&src, dir, seconds, |_| Ok(at0), &tags)?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortInfo {
    pub name: String,
    pub dir: Dir,
    pub kind: PortKind,
    pub optional: bool,
}

/// Each block's ports, variadic inputs expanded. A block of an unknown type is left out.
pub fn ports(d: &Diagram) -> BTreeMap<String, Vec<PortInfo>> {
    let one = |(name, p): (String, crate::model::diagram::Port)| PortInfo {
        name,
        dir: p.dir,
        kind: p.kind,
        optional: p.optional,
    };
    (d.blocks.iter())
        .filter_map(|b| {
            Some((
                b.id.clone(),
                block_ports(d, b).ok()?.into_iter().map(one).collect(),
            ))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TagInfo {
    pub tag: String,
    /// `analog` or `binary`
    pub kind: String,
    pub writable: bool,
    /// Infinite limits serialize as null.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Why a write is refused, when the tag is not writable.
    pub refused: Option<String>,
    /// Names for the values 0, 1, 2 ... of a mode-selector input; left out of the JSON when there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modes: Option<Vec<String>>,
}

/// A write limit as the API shows it: infinite means none.
fn limit(x: f64) -> Option<f64> {
    x.is_finite().then_some(x)
}

/// The published tags in publish order, then the model's input tags (sorted) not already listed, with what a write
/// to each would be judged by.
pub fn tags(src: impl Into<Source>, dir: &Path) -> Result<Vec<TagInfo>, Issue> {
    Ok(tags_of(&load_source(&src.into(), dir)?))
}

/// `tags` for a model that is already loaded.
pub(crate) fn tags_of(m: &Model) -> Vec<TagInfo> {
    let mut inputs: Vec<&str> = m
        .input_tags()
        .filter(|t| m.tags().all(|(p, _)| p != *t))
        .collect();
    inputs.sort_unstable();
    m.tags()
        .map(|(tag, kind)| (tag, Some(kind)))
        .chain(inputs.into_iter().map(|t| (t, None)))
        .map(|(tag, kind)| {
            let spec = m.write_spec(tag);
            let kind = kind.or(spec.map(|s| s.kind)).unwrap_or(Kind::Analog);
            TagInfo {
                tag: tag.to_string(),
                kind: if kind == Kind::Binary {
                    "binary"
                } else {
                    "analog"
                }
                .into(),
                writable: m.writable(tag),
                min: spec.and_then(|s| limit(s.min)),
                max: spec.and_then(|s| limit(s.max)),
                refused: m.write_refusal(tag),
                modes: m.input_modes(tag).map(<[String]>::to_vec),
            }
        })
        .collect()
}

pub fn explain(src: impl Into<Source>, dir: &Path, tag: &str) -> Result<String, String> {
    let src = src.into();
    let text = crate::model::explain(&src.yaml(), Some(dir), tag)?;
    Ok(match tag_path(&src, tag) {
        Some(at) => format!("in {at}\n{text}"),
        None => text,
    })
}

/// Where the block behind `tag` is, when it is in a subsystem.
fn tag_path(src: &Source, tag: &str) -> Option<String> {
    let Source::Diagram(d) = src else { return None };
    let own = Param::Text(tag.into());
    let b = (d.blocks.iter()).find(|b| {
        b.params.get("tag") == Some(&own) || tag.split_once('.').is_some_and(|t| t.0 == b.id)
    })?;
    boxes::path(d, &b.id)
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaseFormat {
    Py,
    M,
}

/// The diagram for a MATPOWER/PYPOWER case, and what the import left out.
pub fn import(text: &str, fmt: CaseFormat) -> Result<(Diagram, Vec<String>), String> {
    let case = match fmt {
        CaseFormat::Py => parse_py(text)?,
        CaseFormat::M => parse_m(text)?,
    };
    Ok((
        case_import::import_case(&case),
        case_import::warnings(&case),
    ))
}

// ---- lessons ----------------------------------------------------------------------------------------------------
// The lesson files live in `crate::lessons`, the check engine in `studio::lessons`; this is the one action layer the
// HTTP routes and the MCP tools both call. The reference solution leaves only through `lesson_show`.

#[derive(Debug, PartialEq)]
pub enum LessonError {
    /// No such lesson, step or hint level.
    NotFound(String),
    Ws(WsError),
    /// The lesson or the learner's diagram cannot be run.
    Failed(String),
}

impl std::fmt::Display for LessonError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::Failed(m) => f.write_str(m),
            Self::Ws(e) => e.fmt(f),
        }
    }
}

impl From<WsError> for LessonError {
    fn from(e: WsError) -> LessonError {
        LessonError::Ws(e)
    }
}

type LessonResult<T> = Result<T, LessonError>;

/// The learner's work: an ordinary workspace diagram.
pub fn lesson_diagram(name: &str) -> String {
    format!("lesson-{name}")
}

fn lesson(name: &str) -> LessonResult<Lesson> {
    lessons::find(name).ok_or_else(|| LessonError::NotFound(format!("no lesson `{name}`")))
}

fn step_of(l: &Lesson, n: usize) -> LessonResult<&Step> {
    l.steps.get(n).ok_or_else(|| {
        LessonError::NotFound(format!(
            "lesson `{}` has no step {n} (0 to {})",
            l.name,
            l.steps.len().saturating_sub(1)
        ))
    })
}

/// `run_only` when the lesson starts from a model template (no canvas), else `build`.
pub fn lesson_kind(l: &Lesson) -> &'static str {
    if lessons::run_only(l) {
        "run_only"
    } else {
        "build"
    }
}

#[derive(Debug, Serialize)]
pub struct LessonSummary {
    pub name: String,
    pub title: String,
    pub goal: String,
    pub steps: usize,
    pub kind: &'static str,
    /// Some number the lesson rests on is marked unverified.
    pub unverified: bool,
}

pub fn lessons_list() -> Vec<LessonSummary> {
    lessons::all()
        .into_iter()
        .map(|l| LessonSummary {
            kind: lesson_kind(&l),
            unverified: l.sources.values().any(|s| s.unverified),
            steps: l.steps.len(),
            name: l.name,
            title: l.title,
            goal: l.goal,
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct CheckView {
    pub text: String,
    pub blocks: Vec<String>,
    pub source: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StepView {
    pub title: String,
    pub say: String,
    pub kind: &'static str,
    pub checks: Vec<CheckView>,
    /// How many hints there are, never their text.
    pub hints: usize,
    pub learn: String,
}

#[derive(Debug, Serialize)]
pub struct PublishedView {
    pub value: f64,
    pub source: String,
}

#[derive(Debug, Serialize)]
pub struct ScoreView {
    pub better: lessons::Better,
    pub published: Option<PublishedView>,
}

/// A lesson as a learner may see it: no `show` ops, no `improved`, no reference, no hint text. A separate type, so a
/// field added to `Lesson` cannot leak by a derive.
#[derive(Debug, Serialize)]
pub struct LessonView {
    pub name: String,
    pub title: String,
    pub goal: String,
    pub kind: &'static str,
    pub sources: BTreeMap<String, LessonSource>,
    pub steps: Vec<StepView>,
    pub score: Option<ScoreView>,
}

pub fn lesson_get(name: &str) -> LessonResult<LessonView> {
    let l = lesson(name)?;
    Ok(LessonView {
        kind: lesson_kind(&l),
        steps: l
            .steps
            .iter()
            .map(|s| StepView {
                title: s.title.clone(),
                say: s.say.clone(),
                kind: if s.kind == StepKind::Observe {
                    "observe"
                } else {
                    "build"
                },
                checks: s
                    .checks
                    .iter()
                    .map(|c| CheckView {
                        text: c.text.clone(),
                        blocks: c.blocks.clone(),
                        source: c.source.clone(),
                    })
                    .collect(),
                hints: s.hints.len(),
                learn: s.learn.clone(),
            })
            .collect(),
        score: l.score.as_ref().map(|s| ScoreView {
            better: s.better,
            published: s.published.as_ref().map(|p| PublishedView {
                value: p.value,
                source: p.source.clone(),
            }),
        }),
        sources: l.sources,
        name: l.name,
        title: l.title,
        goal: l.goal,
    })
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Started {
    pub diagram: String,
    pub rev: u64,
}

/// Create the learner's diagram `lesson-<name>` from the lesson's start. `Exists` when the name is taken: nothing is
/// written, so the learner's work is never overwritten.
pub fn lesson_start(ws: &Shared, name: &str) -> LessonResult<Started> {
    let l = lesson(name)?;
    let src = lessons::start_source(&l).map_err(LessonError::Failed)?;
    let diagram = lesson_diagram(name);
    let mut ws = ws.lock().unwrap();
    let rev = match src {
        Source::Diagram(d) => ws.create(&diagram, Some(d))?,
        Source::Model { text, .. } => ws.create_model(&diagram, &text)?,
    };
    Ok(Started { diagram, rev })
}

/// A hint of `step`, `level` 1 (a nudge) to 3 (the exact thing).
pub fn lesson_hint(name: &str, step: usize, level: usize) -> LessonResult<String> {
    let l = lesson(name)?;
    let s = step_of(&l, step)?;
    level
        .checked_sub(1)
        .and_then(|i| s.hints.get(i))
        .cloned()
        .ok_or_else(|| {
            LessonError::NotFound(format!("hint level {level} is not 1 to {}", s.hints.len()))
        })
}

/// `step`'s checks on `d`, the learner's diagram or run-only model, after a row for each write the step asks the learner
/// for; `wrote` is what they wrote (`Runs::wrote`).
pub fn lesson_check(
    d: impl Into<Source>,
    dir: &Path,
    name: &str,
    step: usize,
    wrote: &[(String, f64)],
) -> LessonResult<Vec<CheckResult>> {
    let l = lesson(name)?;
    let s = step_of(&l, step)?;
    let mut rows = engine::write_rows(s, wrote);
    rows.extend(engine::run_checks(d, dir, s, &l));
    Ok(rows)
}

/// The step's `show` ops: the only way the reference leaves the server.
pub fn lesson_show(name: &str, step: usize) -> LessonResult<Vec<Op>> {
    let l = lesson(name)?;
    Ok(step_of(&l, step)?.show.clone())
}

/// The computed start of `step`: the lesson's start plus every earlier step's `show`.
/// Intended: it serves the reference of steps 0 to `step - 1`, for any `step`, because the learner's progress lives in
/// the browser and the server cannot tell how far they have got. Only `lesson_show` serves a single step's solution.
pub fn lesson_reset(name: &str, step: usize) -> LessonResult<Diagram> {
    let l = lesson(name)?;
    step_of(&l, step)?;
    if lessons::run_only(&l) {
        return Err(LessonError::Failed(format!(
            "lesson `{name}` has no canvas, so there is nothing to reset"
        )));
    }
    engine::step_start(&l, step).map_err(LessonError::Failed)
}

/// Ok when the lesson is scored; callers run it before they read the learner's file, so a run-only lesson gets this
/// refusal and not a model error.
pub fn lesson_can_score(name: &str) -> LessonResult<()> {
    let l = lesson(name)?;
    l.score
        .as_ref()
        .map(|_| ())
        .ok_or_else(|| LessonError::Failed(format!("lesson `{name}` has no score")))
}

/// The learner's score against the reference solution of the last step.
pub fn lesson_score(d: &Diagram, dir: &Path, name: &str) -> LessonResult<ScoreResult> {
    lesson_can_score(name)?;
    let l = lesson(name)?;
    let sc = l.score.as_ref().expect("checked by lesson_can_score");
    let reference =
        engine::reference_at(&l, l.steps.len().saturating_sub(1)).map_err(LessonError::Failed)?;
    let ref_value = engine::metric(&reference, dir, sc).map_err(LessonError::Failed)?;
    engine::score(d, dir, &l, ref_value).map_err(LessonError::Failed)
}

/// Base executables to bundle into, one per architecture.
#[derive(Debug, Clone, Default)]
pub struct Bases {
    pub x86_64: Option<PathBuf>,
    pub aarch64: Option<PathBuf>,
}

impl Bases {
    /// The running executable fills the slot of its own architecture when that slot is empty.
    pub fn with_host(mut self) -> Bases {
        let slot = if cfg!(target_arch = "x86_64") {
            &mut self.x86_64
        } else {
            &mut self.aarch64
        };
        if slot.is_none() {
            *slot = std::env::current_exe().ok();
        }
        self
    }
}

/// The configs of `src`'s devices; none for a run-only model or a diagram without devices, which then need not load here.
fn configs_of(src: &Source, dir: &Path) -> Result<BTreeMap<String, String>, String> {
    match src {
        Source::Diagram(d) if !d.devices.is_empty() => device_configs(d, dir),
        _ => Ok(BTreeMap::new()),
    }
}

/// Put `DIR/bundles/<name>.<device>.xml` next to the provider, and remove those of devices that are gone.
fn write_configs(name: &str, dir: &Path, configs: &BTreeMap<String, String>) -> Result<(), String> {
    let out = dir.join("bundles");
    let prefix = format!("{name}.");
    let old = std::fs::read_dir(&out).map_err(|e| format!("bundles: {e}"))?;
    for f in old.flatten() {
        let file = f.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && file.ends_with(".xml") {
            std::fs::remove_file(f.path()).map_err(|e| format!("bundles/{file}: {e}"))?;
        }
    }
    for (device, xml) in configs {
        let file = format!("{prefix}{device}.xml");
        std::fs::write(out.join(&file), xml).map_err(|e| format!("bundles/{file}: {e}"))?;
    }
    Ok(())
}

/// Bundle `src`, the in-memory copy of `DIR/<name>.yaml` (a diagram or a run-only model), into `DIR/bundles/<name>-<arch>`,
/// with the `config.xml` of its devices beside it. Errors name no path outside DIR: the server paths
/// are replaced and the full text goes to stderr.
pub fn bundle(
    name: &str,
    src: impl Into<Source>,
    dir: &Path,
    arch: Arch,
    bases: &Bases,
) -> Result<PathBuf, String> {
    if !super::workspace::name_ok(name) {
        return Err(format!("`{name}` is not a valid diagram name"));
    }
    let (base, flag) = match arch {
        Arch::X86_64 => (&bases.x86_64, "--base-x86-64"),
        Arch::Aarch64 => (&bases.aarch64, "--base-aarch64"),
    };
    let base = base
        .as_ref()
        .ok_or_else(|| format!("no base executable for {arch}: pass {flag}"))?;
    let src = src.into();
    // a device that does not generate stops the bundle before anything is written
    let configs = configs_of(&src, dir)?;
    bundle_to(name, &src.yaml(), dir, arch, base).map_err(|e| {
        eprintln!("bundle {name}-{arch}: {e}");
        let out_dir = dir.join("bundles");
        // longest paths first, so a path inside DIR is not half-replaced
        let known = [
            (
                out_dir.join(format!("{name}-{arch}")),
                format!("bundles/{name}-{arch}"),
            ),
            (dir.join(format!("{name}.yaml")), format!("{name}.yaml")),
            (out_dir, "bundles".to_string()),
            (base.clone(), "base executable".to_string()),
        ];
        known
            .iter()
            .fold(e, |e, (p, to)| e.replace(&*p.display().to_string(), to))
    })?;
    write_configs(name, dir, &configs)?;
    Ok(dir.join("bundles").join(format!("{name}-{arch}")))
}

fn bundle_to(name: &str, yaml: &str, dir: &Path, arch: Arch, base: &Path) -> Result<(), String> {
    let out_dir = dir.join("bundles");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let out = out_dir.join(format!("{name}-{arch}"));
    // Write beside the target and rename, so a concurrent bundle or download never sees a half-written file.
    let tmp = out_dir.join(format!(
        ".{name}-{arch}.{}.{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    ));
    let done = bundle::write_text(
        base,
        &dir.join(format!("{name}.yaml")),
        yaml,
        arch,
        &tmp,
        None,
    )
    .and_then(|()| std::fs::rename(&tmp, &out).map_err(|e| format!("{}: {e}", out.display())));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::limit;

    #[test]
    fn infinite_limits_are_none() {
        assert_eq!(limit(2.5), Some(2.5));
        assert_eq!(limit(f64::INFINITY), None);
        assert_eq!(limit(f64::NEG_INFINITY), None);
        assert_eq!(limit(f64::NAN), None);
    }
}
