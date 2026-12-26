//! The check engine for lessons: evaluates a step's checks on a learner's diagram by asking the same `validate` and
//! `simulate` actions the HTTP API uses. A missing tag, a diagram that does not load or a run over the step cap is a
//! red result with a detail, never an error. Studio holds no block semantics and neither does this.

use super::actions::{self, SimError, SimRequest, Source, TimedWrite, Trace};
use super::workspace::apply_ops;
use crate::lessons::{
    self, Assert, Better, Check, CheckKind, Cmp, Lesson, Metric, Score, Sim, Stat, Step, Tol,
    WriteValue,
};
use crate::model::diagram::Diagram;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckResult {
    pub id: String,
    pub text: String,
    pub ok: bool,
    pub blocks: Vec<String>,
    pub detail: String,
    /// The number this check rests on is marked unverified in the lesson's sources.
    pub unverified: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct StepReport {
    pub step: usize,
    pub title: String,
    pub results: Vec<CheckResult>,
}

/// Under this a final value counts as zero, so `settle_s`'s band is absolute.
const NEAR_ZERO: f64 = 1e-6;

/// One statistic of a sampled series; NaN for an empty series or one with a NaN or infinite sample.
pub fn stat_value(s: &Stat, t: &[f64], x: &[f64]) -> f64 {
    let (Some(&fin), Some(&end)) = (x.last(), t.last()) else {
        return f64::NAN;
    };
    if x.iter().any(|v| !v.is_finite()) {
        return f64::NAN;
    }
    match *s {
        Stat::Final => fin,
        Stat::Min => x.iter().copied().fold(f64::INFINITY, f64::min),
        Stat::Max => x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Stat::MeanLast(w) => {
            let tail: Vec<f64> = t
                .iter()
                .zip(x)
                .filter(|(t, _)| **t >= end - w)
                .map(|(_, v)| *v)
                .collect();
            tail.iter().sum::<f64>() / tail.len() as f64
        }
        Stat::SettleS(band) => {
            let band = if fin.abs() < NEAR_ZERO {
                band
            } else {
                band * fin.abs()
            };
            let last = t
                .iter()
                .zip(x)
                .rev()
                .find(|(_, v)| (**v - fin).abs() > band);
            last.map_or(0.0, |(t, _)| *t)
        }
    }
}

/// Does `x op value` hold? `eq` is `approx` with a default tolerance of 0. NaN never holds.
pub fn holds(op: Cmp, x: f64, value: f64, tol: Option<Tol>) -> bool {
    let tol = tol.map_or(0.0, |t| t.abs_for(value));
    match op {
        Cmp::Lt => x < value,
        Cmp::Le => x <= value,
        Cmp::Gt => x > value,
        Cmp::Ge => x >= value,
        Cmp::Eq | Cmp::Approx => (x - value).abs() <= tol,
    }
}

fn request(s: &Sim) -> SimRequest {
    SimRequest {
        seconds: s.seconds,
        writes: s
            .writes
            .iter()
            .map(|w| TimedWrite {
                t: w.t,
                tag: w.tag.clone(),
                value: match w.value {
                    WriteValue::Bool(b) => b.into(),
                    WriteValue::Num(x) => x.into(),
                },
            })
            .collect(),
        tags: vec![],
    }
}

fn run_sim(src: &Source, dir: &Path, s: &Sim) -> Result<Trace, String> {
    actions::simulate(src.clone(), dir, &request(s)).map_err(|e| match e {
        SimError::Load(i) => format!(
            "the diagram does not load: {}",
            i.first().map_or("", |i| &i.message)
        ),
        SimError::Bad(m) => m,
    })
}

/// Simulations of one diagram, one per distinct `simulate` block, so many asserts share a run.
struct Runs<'a> {
    src: &'a Source,
    dir: &'a Path,
    done: Vec<(Sim, Result<Trace, String>)>,
}

impl Runs<'_> {
    fn get(&mut self, s: &Sim) -> &Result<Trace, String> {
        let i = match self.done.iter().position(|(k, _)| k == s) {
            Some(i) => i,
            None => {
                self.done.push((s.clone(), run_sim(self.src, self.dir, s)));
                self.done.len() - 1
            }
        };
        &self.done[i].1
    }
}

fn stat_of(tr: &Trace, tag: &str, s: &Stat) -> Result<f64, String> {
    let x = tr
        .series
        .get(tag)
        .ok_or_else(|| format!("tag {tag} not published"))?;
    let v = stat_value(s, &tr.t, x);
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!(
            "tag {tag} has no finite {s:?} (a sample is not finite)"
        ))
    }
}

fn assert_check(a: &Assert, runs: &mut Runs) -> (bool, String) {
    let x = match runs.get(&a.simulate) {
        Ok(tr) => stat_of(tr, &a.tag, &a.stat),
        Err(e) => Err(e.clone()),
    };
    match x {
        Err(e) => (false, e),
        Ok(x) => (
            holds(a.op, x, a.value, a.tol),
            format!(
                "{} {:?} is {x:.4}; wanted {:?} {} {:?}",
                a.tag, a.stat, a.op, a.value, a.tol
            ),
        ),
    }
}

/// `block.port` -> (the block's type, the port). None for a disabled block, which the model does not have.
pub(super) fn block_type<'a>(d: &'a Diagram, end: &'a str) -> Option<(&'a str, &'a str)> {
    let (id, port) = end.split_once('.')?;
    let b = d.blocks.iter().find(|b| b.id == id && !b.disabled)?;
    Some((b.ty.as_str(), port))
}

fn wired(d: &Diagram, from: &str, to: &str) -> bool {
    let want = |end: &str, w: &str| {
        let (ty, port) = w.split_once('.').unwrap_or((w, ""));
        block_type(d, end) == Some((ty, port))
    };
    d.wires
        .iter()
        .any(|w| want(&w.from, from) && want(&w.to, to))
}

fn eval(src: &Source, dir: &Path, c: &Check, runs: &mut Runs) -> (bool, String) {
    match (&c.kind, src) {
        (CheckKind::Assert(a), _) => assert_check(a, runs),
        // the structural checks read blocks, which a run-only model does not have
        (_, Source::Model { .. }) => (false, "a run-only model has no blocks".into()),
        (CheckKind::Validates, Source::Diagram(d)) => match actions::validate(d, dir).first() {
            None => (true, String::new()),
            Some(i) => (false, i.message.clone()),
        },
        (CheckKind::HasBlock { ty, min }, Source::Diagram(d)) => {
            let n = (d.blocks.iter().filter(|b| &b.ty == ty && !b.disabled)).count();
            (n >= *min, format!("{n} {ty} block(s), need {min}"))
        }
        (CheckKind::Wired { from, to }, Source::Diagram(d)) => {
            (wired(d, from, to), format!("no wire from {from} to {to}"))
        }
    }
}

/// Every check of `step` on `d` (a diagram, or a run-only model). A passing check has an empty detail.
pub fn run_checks(d: impl Into<Source>, dir: &Path, step: &Step, l: &Lesson) -> Vec<CheckResult> {
    let src = d.into();
    let mut runs = Runs {
        src: &src,
        dir,
        done: vec![],
    };
    step.checks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (ok, detail) = eval(&src, dir, c, &mut runs);
            CheckResult {
                id: format!("c{}", i + 1),
                text: c.text.clone(),
                ok,
                blocks: c.blocks.clone(),
                detail: if ok { String::new() } else { detail },
                unverified: unverified(l, c.source.as_deref()),
            }
        })
        .collect()
}

/// One row for each write a `learner_writes` step asks for, green once it is in `wrote`: the learner's own `(tag, value)`
/// writes. The checks run with their own writes, so without these rows a step passes for a learner who did nothing.
pub fn write_rows(step: &Step, wrote: &[(String, f64)]) -> Vec<CheckResult> {
    let row = |(i, w): (usize, &lessons::Write)| {
        let value = match w.value {
            WriteValue::Bool(b) => b.to_string(),
            WriteValue::Num(x) => x.to_string(),
        };
        let ok = (wrote.iter()).any(|(t, x)| *t == w.tag && *x == w.value.as_f64());
        CheckResult {
            id: format!("w{}", i + 1),
            text: format!("You wrote {} = {value}", w.tag),
            ok,
            blocks: vec![],
            detail: if ok {
                String::new()
            } else {
                "not written yet: write it in a live run or in Simulate, then press Check".into()
            },
            unverified: false,
        }
    };
    let need = step.needed_writes();
    need.into_iter().enumerate().map(row).collect()
}

fn unverified(l: &Lesson, key: Option<&str>) -> bool {
    key.and_then(|k| l.sources.get(k))
        .is_some_and(|s| s.unverified)
}

/// The diagram a step starts from: the lesson's start plus every earlier step's `show`.
pub fn step_start(l: &Lesson, step: usize) -> Result<Diagram, String> {
    let mut d = lessons::start_diagram(l)?;
    for s in l.steps.iter().take(step) {
        apply_ops(&mut d, &s.show).map_err(|e| e.to_string())?;
    }
    Ok(d)
}

/// The reference solution as of the end of step `step`: the start plus the `show` of steps `0..=step`.
pub fn reference_at(l: &Lesson, step: usize) -> Result<Diagram, String> {
    let s = l
        .steps
        .get(step)
        .ok_or(format!("{}: no step {}", l.name, step + 1))?;
    let mut d = step_start(l, step)?;
    apply_ops(&mut d, &s.show).map_err(|e| e.to_string())?;
    Ok(d)
}

/// What the reference is at the end of step `step`: the start itself for a run-only lesson (it has no `show`), else
/// `reference_at`.
pub fn reference_source(l: &Lesson, step: usize) -> Result<Source, String> {
    if lessons::run_only(l) {
        return lessons::start_source(l);
    }
    reference_at(l, step).map(Source::Diagram)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PublishedResult {
    pub value: f64,
    pub within: bool,
    pub source: String,
    pub unverified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoreResult {
    pub yours: f64,
    pub reference: f64,
    pub published: Option<PublishedResult>,
    /// Better than the reference by more than the lesson's margin.
    pub beat_reference: bool,
    /// The published number is marked unverified.
    pub unverified: bool,
}

/// The score metric of a diagram.
pub fn metric(d: &Diagram, dir: &Path, m: &Score) -> Result<f64, String> {
    let Metric {
        tag,
        stat,
        simulate,
    } = &m.metric;
    stat_of(&run_sim(&d.into(), dir, simulate)?, tag, stat)
}

/// Score `d` against the lesson's reference value and published benchmark.
pub fn score(d: &Diagram, dir: &Path, l: &Lesson, ref_value: f64) -> Result<ScoreResult, String> {
    let sc = l.score.as_ref().ok_or(format!("{}: no score", l.name))?;
    let yours = metric(d, dir, sc)?;
    let room = sc.margin * ref_value.abs();
    let beat_reference = match sc.better {
        Better::Lower => yours < ref_value - room,
        Better::Higher => yours > ref_value + room,
    };
    let published = sc.published.as_ref().map(|p| PublishedResult {
        value: p.value,
        within: holds(Cmp::Approx, yours, p.value, Some(p.tol)),
        source: p.source.clone(),
        unverified: unverified(l, Some(&p.source)),
    });
    Ok(ScoreResult {
        yours,
        reference: ref_value,
        unverified: published.as_ref().is_some_and(|p| p.unverified),
        published,
        beat_reference,
    })
}

/// Every step's checks on its reference solution: what the test and `ferrofire lesson check` print.
pub fn check_lesson(l: &Lesson, dir: &Path) -> Vec<StepReport> {
    l.steps
        .iter()
        .enumerate()
        .map(|(i, s)| StepReport {
            step: i,
            title: s.title.clone(),
            results: match reference_source(l, i) {
                Ok(src) => run_checks(src, dir, s, l),
                Err(e) => vec![CheckResult {
                    id: "ref".into(),
                    text: "the reference builds".into(),
                    ok: false,
                    blocks: vec![],
                    detail: e,
                    unverified: false,
                }],
            },
        })
        .collect()
}
