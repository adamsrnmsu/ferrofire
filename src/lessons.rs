//! Guided lessons: `data/lessons/<name>/lesson.yaml` files compiled into the binary, like `templates`. A lesson is a start
//! (empty, or a template with blocks removed), ordered steps (each a list of studio `ops` to show, data checks, three
//! hints) and an optional score. The server evaluates the checks (`studio::lessons`); nothing here knows a block.
//! Check semantics: `stat` is `final | min | max | mean_last(s) | settle_s(band)`; `settle_s(band)` is the last time
//! `|x - final| > band * |final|` (an absolute band when `|final|` is under 1e-6), 0 if never outside; `mean_last(s)`
//! is the mean of the samples in the final `s` seconds; `op` is `lt le gt ge eq approx`; `tol` is absolute unless
//! written with `%`.

use crate::model::diagram::{self, Diagram};
use crate::studio::actions::Source;
use crate::studio::lessons::{check_lesson, StepReport};
use crate::studio::workspace::{apply_ops, Op};
use crate::templates::{self, Form};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Start {
    Empty,
    Template {
        template: String,
        #[serde(default)]
        remove: Vec<String>,
    },
}

/// A cited source for a number. (`templates::Source` is a manifest citation and `actions::Source` is what a
/// simulation reads; this is the third.)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonSource {
    pub cite: String,
    pub locator: String,
    #[serde(default)]
    pub licence: Option<String>,
    #[serde(default)]
    pub unverified: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    #[default]
    Build,
    Observe,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub title: String,
    pub say: String,
    #[serde(default)]
    pub kind: StepKind,
    /// The step tells the learner to make the writes its checks script: Check stays red until they made each one.
    #[serde(default)]
    pub learner_writes: bool,
    #[serde(default)]
    pub show: Vec<Op>,
    pub checks: Vec<Check>,
    /// A nudge, where to look, the exact thing.
    pub hints: [String; 3],
    pub learn: String,
}

impl Step {
    fn checks_ok(&self) -> Result<(), &'static str> {
        if self.checks.is_empty() {
            return Err("has no checks");
        }
        if self.learner_writes && self.needed_writes().is_empty() {
            return Err("has learner_writes and no check that writes");
        }
        Ok(())
    }

    /// What the learner has to write before the step can pass: each value the checks write, once.
    pub fn needed_writes(&self) -> Vec<&Write> {
        let mut need: Vec<&Write> = vec![];
        let scripts = self.checks.iter().filter_map(|c| match &c.kind {
            CheckKind::Assert(a) => Some(&a.simulate.writes),
            _ => None,
        });
        for w in scripts.flatten().filter(|_| self.learner_writes) {
            if !need.iter().any(|n| n.tag == w.tag && n.value == w.value) {
                need.push(w);
            }
        }
        need
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub text: String,
    pub blocks: Vec<String>,
    pub source: Option<String>,
    pub kind: CheckKind,
}

#[derive(Clone, Debug)]
pub enum CheckKind {
    Validates,
    /// At least `min` blocks of type `ty`.
    HasBlock {
        ty: String,
        min: usize,
    },
    /// A wire from a `type.port` to a `type.port`, whatever the ids.
    Wired {
        from: String,
        to: String,
    },
    Assert(Assert),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HasBlock {
    #[serde(rename = "type")]
    ty: String,
    min: Option<usize>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wired {
    from: String,
    to: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheck {
    text: String,
    #[serde(default)]
    blocks: Vec<String>,
    source: Option<String>,
    validates: Option<bool>,
    has_block: Option<HasBlock>,
    wired: Option<Wired>,
    assert: Option<Assert>,
}

impl<'de> Deserialize<'de> for Check {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Check, D::Error> {
        let r = RawCheck::deserialize(d)?;
        let kinds = [
            r.validates.filter(|v| *v).map(|_| CheckKind::Validates),
            r.has_block.map(|h| CheckKind::HasBlock {
                ty: h.ty,
                min: h.min.unwrap_or(1),
            }),
            r.wired.map(|w| CheckKind::Wired {
                from: w.from,
                to: w.to,
            }),
            r.assert.map(CheckKind::Assert),
        ];
        let mut kinds = kinds.into_iter().flatten();
        match (kinds.next(), kinds.next()) {
            (Some(kind), None) => Ok(Check {
                text: r.text,
                blocks: r.blocks,
                source: r.source,
                kind,
            }),
            _ => Err(serde::de::Error::custom(format!(
                "check `{}`: give exactly one of validates, has_block, wired, assert",
                r.text
            ))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum WriteValue {
    Bool(bool),
    Num(f64),
}

impl WriteValue {
    /// The value as a number, a bool as 1 or 0: what a write of either kind does to a tag.
    pub fn as_f64(&self) -> f64 {
        match *self {
            WriteValue::Bool(b) => f64::from(b),
            WriteValue::Num(x) => x,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    pub t: f64,
    pub tag: String,
    pub value: WriteValue,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sim {
    pub seconds: f64,
    #[serde(default)]
    pub writes: Vec<Write>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assert {
    pub simulate: Sim,
    pub tag: String,
    pub stat: Stat,
    pub op: Cmp,
    pub value: f64,
    pub tol: Option<Tol>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub enum Stat {
    Final,
    Min,
    Max,
    MeanLast(f64),
    SettleS(f64),
}

/// The number in `name(<number>)`.
fn call_arg(s: &str, name: &str) -> Option<f64> {
    s.strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && *x > 0.0)
}

impl TryFrom<String> for Stat {
    type Error = String;
    fn try_from(s: String) -> Result<Stat, String> {
        let s = s.trim();
        match s {
            "final" => Ok(Stat::Final),
            "min" => Ok(Stat::Min),
            "max" => Ok(Stat::Max),
            _ => call_arg(s, "mean_last")
                .map(Stat::MeanLast)
                .or_else(|| call_arg(s, "settle_s").map(Stat::SettleS))
                .ok_or_else(|| {
                    format!("stat `{s}`: use final, min, max, mean_last(s) or settle_s(band) with a positive number")
                }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Approx,
}

/// A tolerance: absolute, or a percent of the expected value (`5%`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(try_from = "RawTol")]
pub enum Tol {
    Abs(f64),
    Pct(f64),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawTol {
    Num(f64),
    Text(String),
}

impl TryFrom<RawTol> for Tol {
    type Error = String;
    fn try_from(r: RawTol) -> Result<Tol, String> {
        let (x, pct) = match r {
            RawTol::Num(x) => (x, false),
            RawTol::Text(s) => {
                let (n, pct) = s
                    .trim()
                    .strip_suffix('%')
                    .map_or((s.trim(), false), |n| (n, true));
                (
                    n.trim().parse::<f64>().map_err(|_| format!("tol `{s}`"))?,
                    pct,
                )
            }
        };
        if !(x.is_finite() && x >= 0.0) {
            return Err("tol must be a number >= 0".into());
        }
        Ok(if pct { Tol::Pct(x) } else { Tol::Abs(x) })
    }
}

impl Tol {
    /// The absolute tolerance around `value`.
    pub fn abs_for(&self, value: f64) -> f64 {
        match *self {
            Tol::Abs(x) => x,
            Tol::Pct(p) => p / 100.0 * value.abs(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metric {
    pub tag: String,
    pub stat: Stat,
    pub simulate: Sim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Better {
    Lower,
    Higher,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Published {
    pub value: f64,
    pub tol: Tol,
    pub source: String,
}

fn default_margin() -> f64 {
    0.01
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub metric: Metric,
    pub better: Better,
    pub published: Option<Published>,
    /// Relative: an improvement smaller than this fraction of the reference is not claimed.
    #[serde(default = "default_margin")]
    pub margin: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lesson {
    pub name: String,
    pub title: String,
    pub goal: String,
    pub start: Start,
    #[serde(default)]
    pub sources: BTreeMap<String, LessonSource>,
    pub steps: Vec<Step>,
    pub score: Option<Score>,
    /// Applied after the last step's reference: a solution that beats it.
    #[serde(default)]
    pub improved: Vec<Op>,
}

impl Lesson {
    pub fn parse(text: &str) -> Result<Lesson, String> {
        let l: Lesson = serde_saphyr::from_str(text).map_err(|e| e.to_string())?;
        l.validate()?;
        Ok(l)
    }

    fn known(&self, key: &str, what: &str) -> Result<(), String> {
        let found = self.sources.contains_key(key);
        found
            .then_some(())
            .ok_or_else(|| format!("{what}: no source `{key}` in `sources`"))
    }

    fn validate(&self) -> Result<(), String> {
        // The learner's diagram is `lesson-<name>`, which must itself be a legal name (64 characters).
        if !templates::name_ok(&self.name) || self.name.len() > 57 {
            return Err(format!("bad lesson name `{}`", self.name));
        }
        if self.steps.is_empty() {
            return Err(format!("{}: no steps", self.name));
        }
        if let Start::Template { template, .. } = &self.start {
            templates::find(template).ok_or(format!("{}: no template `{template}`", self.name))?;
        }
        self.run_only_ok()?;
        self.steps.iter().try_for_each(|s| {
            let bad = |why: &str| format!("{}: step `{}` {why}", self.name, s.title);
            s.checks_ok().map_err(bad)
        })?;
        self.steps
            .iter()
            .flat_map(|s| &s.checks)
            .try_for_each(|c| self.check_ok(c))?;
        let p = self.score.as_ref().and_then(|s| s.published.as_ref());
        p.map_or(Ok(()), |p| self.known(&p.source, "score.published"))
    }

    /// A run-only lesson has no canvas, so no step may edit one.
    fn run_only_ok(&self) -> Result<(), String> {
        let edits = self.steps.iter().find(|s| !s.show.is_empty());
        match edits {
            Some(s) if run_only(self) => Err(format!(
                "{}: step `{}` edits a run-only model, which has no canvas",
                self.name, s.title
            )),
            _ => Ok(()),
        }
    }

    fn check_ok(&self, c: &Check) -> Result<(), String> {
        if let Some(k) = &c.source {
            self.known(k, &format!("check `{}`", c.text))?;
        }
        match &c.kind {
            CheckKind::Wired { from, to } if !(from.contains('.') && to.contains('.')) => {
                Err(format!("check `{}`: wired ends are `type.port`", c.text))
            }
            CheckKind::HasBlock { min: 0, .. } => {
                Err(format!("check `{}`: has_block min is at least 1", c.text))
            }
            CheckKind::Assert(a) if a.op == Cmp::Approx && a.tol.is_none() => {
                Err(format!("check `{}`: approx needs a tol", c.text))
            }
            _ => Ok(()),
        }
    }
}

/// (name, lesson.yaml). A test checks it against the `data/lessons/` directory.
const TABLE: &[(&str, &str)] = &[
    (
        "tank-to-quadruple",
        include_str!("../data/lessons/tank-to-quadruple/lesson.yaml"),
    ),
    (
        "lock-fill-and-empty",
        include_str!("../data/lessons/lock-fill-and-empty/lesson.yaml"),
    ),
    (
        "ieee9-gen3-trip",
        include_str!("../data/lessons/ieee9-gen3-trip/lesson.yaml"),
    ),
    (
        "banshee-feeder-1",
        include_str!("../data/lessons/banshee-feeder-1/lesson.yaml"),
    ),
    (
        "kundur-tie-line",
        include_str!("../data/lessons/kundur-tie-line/lesson.yaml"),
    ),
    (
        "pump-station-trip",
        include_str!("../data/lessons/pump-station-trip/lesson.yaml"),
    ),
];

/// Every lesson, by name.
pub fn all() -> Vec<Lesson> {
    let mut v: Vec<Lesson> = TABLE
        .iter()
        .map(|(name, text)| {
            let l = Lesson::parse(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(l.name, *name, "lesson {name} names itself {}", l.name);
            l
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn find(name: &str) -> Option<Lesson> {
    all().into_iter().find(|l| l.name == name)
}

/// What a new diagram starts as (the same as the workspace's).
fn empty() -> Diagram {
    Diagram {
        subsystems: vec![],
        version: 2,
        dt: 0.05,
        substeps: None,
        time_scale: None,
        params: vec![],
        blocks: vec![],
        wires: vec![],
        publish: None,
        programs: Default::default(),
        devices: vec![],
    }
}

/// The diagram a lesson starts from: empty, or its template's diagram with `remove` blocks (and their wires) gone.
pub fn start_diagram(l: &Lesson) -> Result<Diagram, String> {
    let Start::Template { template, remove } = &l.start else {
        return Ok(empty());
    };
    let t = templates::find(template).ok_or(format!("no template `{template}`"))?;
    if t.manifest.form == Form::Model {
        return Err(format!(
            "template `{template}` is a run-only model, not a diagram"
        ));
    }
    let files = templates::instantiate(&t, "lesson")?;
    let mut d = diagram::parse(&files[0].1)?;
    let ops: Vec<Op> = remove
        .iter()
        .map(|id| Op::RemoveBlock { id: id.clone() })
        .collect();
    apply_ops(&mut d, &ops).map_err(|e| e.to_string())?;
    Ok(d)
}

/// A lesson that starts from a run-only model (`form: model`): no canvas, nothing to build, only checks on a run.
pub fn run_only(l: &Lesson) -> bool {
    matches!(&l.start, Start::Template { template, .. }
        if templates::find(template).is_some_and(|t| t.manifest.form == Form::Model))
}

/// What a lesson starts as: its diagram, or for a run-only lesson the template's model text.
pub fn start_source(l: &Lesson) -> Result<Source, String> {
    match &l.start {
        Start::Template { template, .. } if run_only(l) => {
            let t = templates::find(template).ok_or(format!("no template `{template}`"))?;
            let files = templates::instantiate(&t, "lesson")?;
            Ok(Source::Model {
                name: l.name.clone(),
                text: files[0].1.clone(),
            })
        }
        _ => start_diagram(l).map(Source::Diagram),
    }
}

#[derive(Args)]
pub struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run every check of a lesson on its reference solution (no name: every lesson)
    Check {
        /// A lesson name, or the path of a lesson.yaml being written
        name: Option<String>,
        /// The results as JSON
        #[arg(long)]
        json: bool,
    },
}

fn pick(name: Option<&str>) -> Result<Vec<Lesson>, String> {
    let Some(name) = name else { return Ok(all()) };
    if Path::new(name).is_file() {
        let text = std::fs::read_to_string(name).map_err(|e| format!("{name}: {e}"))?;
        return Lesson::parse(&text).map(|l| vec![l]);
    }
    find(name)
        .map(|l| vec![l])
        .ok_or(format!("no lesson `{name}`"))
}

fn table(l: &Lesson, steps: &[StepReport]) -> String {
    let mut out = vec![format!("{}: {}", l.name, l.title)];
    for s in steps {
        out.push(format!("step {}  {}", s.step + 1, s.title));
        for r in &s.results {
            let mark = if r.ok { "ok  " } else { "FAIL" };
            let note = if r.ok {
                String::new()
            } else {
                format!("  ({})", r.detail)
            };
            out.push(format!("  {mark} {}{note}", r.text));
        }
    }
    out.join("\n")
}

/// The report text and whether every check passed.
pub fn run(cli: Cli) -> Result<(String, bool), String> {
    let Cmd::Check { name, json } = cli.cmd;
    let done: Vec<(Lesson, Vec<StepReport>)> = pick(name.as_deref())?
        .into_iter()
        .map(|l| {
            let r = check_lesson(&l, Path::new("."));
            (l, r)
        })
        .collect();
    let ok = done
        .iter()
        .all(|(_, r)| r.iter().all(|s| s.results.iter().all(|c| c.ok)));
    let out = if json {
        let v: Vec<_> = done
            .iter()
            .map(|(l, r)| serde_json::json!({"name": l.name, "steps": r}))
            .collect();
        serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?
    } else {
        done.iter()
            .map(|(l, r)| table(l, r))
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok((out, ok))
}

pub fn main(cli: Cli) {
    match run(cli) {
        Ok((out, ok)) => {
            println!("{out}");
            if !ok {
                std::process::exit(1)
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}
