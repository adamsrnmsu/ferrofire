//! `ferrofire blame`: which write did it? It runs the model offline with all the writes of a recorded run and compares that with
//! the recording. When the two agree, it runs the model once more for each write, with that write left out, and shows what
//! changed. `blame collect` makes the write log from the ledgers of the field devices.

mod collect;

use crate::bennu::{check_write_json, exit_on_err, fmt_value, load_model, Meta};
use crate::fd::config::{aliases, Aliases};
use crate::hint::show;
use crate::model::{Kind, Model, Value};
use crate::top::number;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Instant;

/// How far apart in time, in seconds, a recorded value and the replayed one may be. An RTU sends a write at the end of its scan
/// cycle (1 s by default), so its log does not say to the tick when the provider took the write.
const SLACK: f64 = 2.0;

const NOTE: &str =
    "Each row leaves out one write. Writes that do harm only together, or that repeat each other, can each look harmless here.
The match covers only what the recording shows: without a write, the model can go where the recording never was.";

const USAGE: &str = "ferrofire blame --model MODEL.YAML --log WRITES.JSONL --trace RUN.CSV --metric 'max(tag)' [--tolerance 0.01] [--fd-config CONFIG.XML]... [--json] | ferrofire blame collect --fd tcp://RTU:1340... --map CONFIG.XML... --trace RUN.CSV > WRITES.JSONL";

#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Cli {
    #[command(subcommand)]
    sub: Option<Sub>,
    #[command(flatten)]
    args: Option<BlameArgs>,
}

#[derive(clap::Subcommand)]
enum Sub {
    /// Read the write log of field devices (control port, `LOG=`) and print it as the JSON lines that `--log` takes
    Collect(collect::CollectArgs),
}

#[derive(clap::Args)]
struct BlameArgs {
    /// Model file of the run
    #[arg(long, value_name = "MODEL.YAML")]
    model: String,
    /// Writes as JSON lines: `{"t": seconds since the recording began, "tag": provider tag, "value": .., "by": .., "via": ..}` (`by` and `via` are optional)
    #[arg(long, value_name = "WRITES.JSONL")]
    log: String,
    /// `probe record` CSV of the run
    #[arg(long, value_name = "RUN.CSV")]
    trace: String,
    /// What to judge a run by: `max(tag)`, `min(tag)` or `last(tag)`
    #[arg(long, value_parser = Metric::parse)]
    metric: Metric,
    /// Largest difference between the replay and the recording, as a fraction of the range of the tag
    #[arg(long, default_value_t = 0.01, value_parser = fraction)]
    tolerance: f64,
    /// config.xml of an RTU of the range, repeatable: refused when it has logic or a ladder program
    #[arg(long = "fd-config", value_name = "CONFIG.XML")]
    fd_configs: Vec<String>,
    /// Print one JSON object
    #[arg(long)]
    json: bool,
}

fn fraction(s: &str) -> Result<f64, String> {
    crate::gt::positive(s).map_err(|_| format!("`{s}`: expected a number above 0"))
}

pub fn main(cli: Cli) {
    let done = match (cli.sub, cli.args) {
        (Some(Sub::Collect(a)), _) => collect::run(&a),
        (None, Some(a)) => run(&a),
        (None, None) => Err("--model, --log, --trace and --metric are needed".into()),
    };
    exit_on_err("blame", USAGE, done);
}

fn run(a: &BlameArgs) -> Result<(), String> {
    a.fd_configs.iter().try_for_each(|f| rtu(f).map(|_| ()))?;
    let writes = read_log(&a.log, &Meta::of(&load_model(Some(&a.model))?))?;
    let trace = Trace::read(&a.trace)?;
    let r = blame(&a.model, &writes, &trace, &a.metric, a.tolerance)?;
    match a.json {
        true => println!("{}", r.json()),
        false => print!("{}", r.text()),
    }
    Ok(())
}

fn read_log(path: &str, meta: &Meta) -> Result<Vec<Write>, String> {
    parse_log(&read(path)?, meta).map_err(|e| format!("{path}: {e}"))
}

pub(crate) fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

/// The names in the config.xml of an RTU. An RTU with logic is refused: its writes answer to the plant, so without one write it
/// would have sent others.
fn rtu(path: &str) -> Result<Aliases, String> {
    let a = aliases(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    match a.logic {
        true => Err(format!(
            "{path}: `{}` has logic or a ladder program. It writes in answer to the plant, so without one write it would have \
             sent others. blame does not replay RTU logic",
            a.name
        )),
        false => Ok(a),
    }
}

// ---- the offline run -------------------------------------------------------------------------------------------

/// A write at `t` seconds of model time: `(t, tag, value)`.
pub type Timed = (f64, String, Value);

/// The tick on which a write at `t` seconds is taken: the first one at or after its time, 0 for a time before the start.
pub fn tick_of(t: f64, dt: f64) -> usize {
    (t / dt - 1e-6).ceil() as usize
}

/// Run `m` for `steps` ticks as `ferrofire run` does: on each tick the writes that are due, then `each` (what a publish on that
/// tick would show), then the step. The run ends early when `each` says `false`. Returns the tags that `m` refused.
pub fn replay(
    m: &mut Model,
    writes: &[Timed],
    steps: usize,
    mut each: impl FnMut(usize, &Model) -> bool,
) -> Vec<String> {
    let mut due = BTreeMap::<usize, Vec<(String, Value)>>::new();
    for (t, tag, v) in writes {
        due.entry(tick_of(*t, m.dt))
            .or_default()
            .push((tag.clone(), *v));
    }
    let mut refused = vec![];
    for k in 0..steps {
        if let Some(w) = due.get(&k) {
            refused.extend(m.apply_writes(w));
        }
        if !each(k, m) {
            break;
        }
        m.step(m.dt);
    }
    refused
}

/// Run the model file `model` from its start with `writes`: the values of each of `tags` on each tick of `ticks`, one series for
/// each tag (true is 1; a value that is not finite is the last finite one, as the provider publishes it).
pub fn series(
    model: &str,
    writes: &[Timed],
    ticks: Range<usize>,
    tags: &[&str],
) -> Result<Vec<Vec<f64>>, String> {
    let mut m = load_model(Some(model))?;
    let mut out = vec![vec![]; tags.len()];
    let mut now = vec![0.0; tags.len()];
    replay(&mut m, writes, ticks.end, |k, m| {
        for ((s, x), tag) in out.iter_mut().zip(&mut now).zip(tags) {
            *x = (m.get(tag).map(number))
                .filter(|v| v.is_finite())
                .unwrap_or(*x);
            if k >= ticks.start {
                s.push(*x);
            }
        }
        true
    });
    Ok(out)
}

// ---- the inputs ------------------------------------------------------------------------------------------------

/// A write of the log. `t` is in seconds since the recording began.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub t: f64,
    pub tag: String,
    pub value: Value,
    /// Who and how, as the log says it.
    pub by: String,
    pub via: String,
}

/// The write log, in time order. Each write must be one that the provider would take.
pub fn parse_log(text: &str, meta: &Meta) -> Result<Vec<Write>, String> {
    let mut out = vec![];
    for (n, line) in text.lines().enumerate().filter(|l| !l.1.trim().is_empty()) {
        out.push(parse_write(line, meta).map_err(|e| format!("line {}: {e}", n + 1))?);
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(out)
}

fn parse_write(line: &str, meta: &Meta) -> Result<Write, String> {
    let j: Json = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let text = |k: &str| j[k].as_str().unwrap_or_default().to_string();
    let t = j["t"].as_f64().ok_or("no `t` in seconds")?;
    let mut w = check_write_json(meta, &format!("[{line}]")).map_err(|e| e.msg)?;
    let (tag, value) = w.pop().ok_or("no write")?;
    Ok(Write {
        t,
        tag,
        value,
        by: text("by"),
        via: text("via"),
    })
}

/// A `probe record` CSV.
#[derive(Debug)]
pub struct Trace {
    /// Publish cycle and seconds since the recording began, for each row.
    pub rows: Vec<(u64, f64)>,
    /// The fresh values of each tag: `(index into rows, value)`.
    pub tags: BTreeMap<String, Vec<(usize, f64)>>,
    /// The unix time of `t` = 0 in seconds; `None` in a recording of an older ferrofire.
    pub start: Option<f64>,
}

impl Trace {
    pub fn read(path: &str) -> Result<Trace, String> {
        Trace::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))
    }

    pub fn parse(csv: &str) -> Result<Trace, String> {
        let mut out = Trace {
            rows: vec![],
            tags: BTreeMap::new(),
            start: start_of(csv),
        };
        let values = crate::top::parse_replay(csv)?;
        for (i, (line, (t, values))) in csv.lines().skip(1).zip(values).enumerate() {
            let cycle = line.split(',').next().and_then(|c| c.parse().ok());
            let cycle = cycle.ok_or_else(|| format!("line {}: no cycle number", i + 2))?;
            if out.rows.last().is_some_and(|r| r.0 >= cycle) {
                return Err(format!(
                    "line {}: the cycle number goes back, so the provider restarted. Record one run",
                    i + 2
                ));
            }
            out.rows.push((cycle, t));
            for (tag, v) in values {
                out.tags.entry(tag).or_default().push((i, v));
            }
        }
        match out.rows.len() {
            0 | 1 => Err("the recording has less than two rows".into()),
            _ => Ok(out),
        }
    }

    /// The first and the last row.
    fn ends(&self) -> ((u64, f64), (u64, f64)) {
        (self.rows[0], self.rows[self.rows.len() - 1])
    }

    /// Seconds from one publish cycle to the next.
    fn period(&self) -> f64 {
        let (a, b) = self.ends();
        (b.1 - a.1) / (b.0 - a.0) as f64
    }
}

/// The `_ff.start` cell of the first row.
fn start_of(csv: &str) -> Option<f64> {
    let mut lines = csv.lines();
    let at = (lines.next()?.split(',')).position(|h| h == crate::probe::START)?;
    lines.next()?.split(',').nth(at)?.parse().ok()
}

/// `max(tag)`, `min(tag)` or `last(tag)` over the time of the recording.
#[derive(Clone, Debug)]
pub struct Metric {
    text: String,
    tag: String,
    of: fn(&[f64]) -> f64,
}

impl Metric {
    pub fn parse(s: &str) -> Result<Metric, String> {
        let bad = || format!("`{s}`: expected max(tag), min(tag) or last(tag)");
        let (name, rest) = s.trim().split_once('(').ok_or_else(bad)?;
        let tag = rest.strip_suffix(')').ok_or_else(bad)?.trim();
        let of: fn(&[f64]) -> f64 = match name.trim() {
            "max" => |s| bounds(s).1,
            "min" => |s| bounds(s).0,
            "last" => |s| s.last().copied().unwrap_or(f64::NAN),
            _ => return Err(bad()),
        };
        Ok(Metric {
            text: s.trim().into(),
            tag: tag.into(),
            of,
        })
    }
}

/// The smallest and the largest of `s`.
fn bounds(s: &[f64]) -> (f64, f64) {
    s.iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| {
            (lo.min(x), hi.max(x))
        })
}

// ---- the comparison and the verdict ----------------------------------------------------------------------------

/// The place where the replay and the recording are furthest apart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mismatch {
    pub tag: String,
    /// Seconds since the recording began.
    pub t: f64,
    pub recorded: f64,
    pub replayed: f64,
    /// The difference as a fraction of the range of the tag.
    pub share: f64,
}

/// What a difference in a tag is measured by: how far the tag moves in the recording and the replay. A tag that hardly moves
/// counts as moving by a thousandth of its size, so the last digit of a constant is no mismatch.
fn range_of(recorded: (f64, f64), replayed: (f64, f64)) -> f64 {
    let (lo, hi) = (recorded.0.min(replayed.0), recorded.1.max(replayed.1));
    (hi - lo).max(1e-3 * lo.abs().max(hi.abs())).max(1e-9)
}

/// How far `v` is outside the values of `s` at most `slack` places from place `i`.
fn outside(s: &[f64], i: usize, slack: usize, v: f64) -> f64 {
    let (lo, hi) = bounds(&s[i.saturating_sub(slack)..s.len().min(i + slack + 1)]);
    (lo - v).max(v - hi).max(0.0)
}

/// The worst mismatch of `tag`, or `worst` when that is worse. `at` gives the place in `sim` of a row of the recording.
fn compare(
    worst: Mismatch,
    (trace, tag): (&Trace, &str),
    sim: &[f64],
    at: impl Fn(usize) -> usize,
    slack: usize,
) -> Mismatch {
    let recorded = &trace.tags[tag];
    let values: Vec<f64> = recorded.iter().map(|r| r.1).collect();
    let range = range_of(bounds(&values), bounds(sim));
    let mut worst = worst;
    for &(row, v) in recorded {
        let i = at(row);
        // the difference at the same instant is the most it can be: look around it only when that would be the new worst
        if (v - sim[i]).abs() / range <= worst.share {
            continue;
        }
        let share = outside(sim, i, slack, v) / range;
        if share > worst.share {
            worst = Mismatch {
                tag: tag.into(),
                t: trace.rows[row].1,
                recorded: v,
                replayed: sim[i],
                share,
            };
        }
    }
    worst
}

/// The metric without one write.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub write: Write,
    pub without: f64,
    /// What the write did to the metric: with all the writes, minus without this one.
    pub effect: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub metric: String,
    /// The metric with all the writes.
    pub value: f64,
    pub worst: Mismatch,
    pub rows: Vec<Row>,
}

/// Replay `trace` with all the `writes`, refuse when the two differ by more than `tolerance`, then replay it without each write.
// ponytail: one run after the other, each from the start of the provider; run them on threads if a long log is slow
pub fn blame(
    model: &str,
    writes: &[Write],
    trace: &Trace,
    metric: &Metric,
    tolerance: f64,
) -> Result<Report, String> {
    let m = load_model(Some(model))?;
    let (first, last) = trace.ends();
    let every = (trace.period() / m.dt).round().max(1.0) as usize;
    let ticks = first.0 as usize * every..last.0 as usize * every + 1;
    let tags: Vec<&str> = (trace.tags.keys().map(String::as_str))
        .filter(|t| m.get(t).is_some())
        .collect();
    let judged = (tags.iter().position(|t| *t == metric.tag)).ok_or_else(|| {
        format!(
            "`{}` must be a tag of the model and of the recording",
            metric.tag
        )
    })?;

    let start = ticks.start as f64 * m.dt; // the provider ran this long before the recording
                                           // the recording has the time of the wall clock: a row that came late, or a slow provider, makes its cycle not quite `every * dt`
    let pace = every as f64 * m.dt / trace.period();
    let timed: Vec<Timed> = (writes.iter())
        .map(|w| (w.t * pace + start, w.tag.clone(), w.value))
        .collect();
    let all = series(model, &timed, ticks.clone(), &tags)?;
    let at = |row: usize| trace.rows[row].0 as usize * every - ticks.start;
    let slack = (SLACK / m.dt).round() as usize;
    let worst = (tags.iter().zip(&all)).fold(Mismatch::default(), |worst, (tag, sim)| {
        compare(worst, (trace, tag), sim, at, slack)
    });
    if worst.share > tolerance {
        return Err(refusal(&worst, tolerance));
    }

    let value = (metric.of)(&all[judged]);
    let mut rows = vec![];
    for (i, w) in writes.iter().enumerate() {
        let mut less = timed.clone();
        less.remove(i);
        let without = (metric.of)(&series(model, &less, ticks.clone(), &[&metric.tag])?[0]);
        rows.push(Row {
            write: w.clone(),
            without,
            effect: value - without,
        });
    }
    Ok(Report {
        metric: metric.text.clone(),
        value,
        worst,
        rows,
    })
}

fn refusal(w: &Mismatch, tolerance: f64) -> String {
    format!(
        "the replay does not match the recording, so no write is blamed. Worst: `{}` at {:.3} s is {} in the recording and {} in \
         the replay ({:.1}% of its range, the limit is {:.1}%). The model file is not the one that ran, or a write is missing \
         from the log (the logic of an RTU writes too)",
        w.tag,
        w.t,
        w.recorded,
        w.replayed,
        w.share * 100.0,
        tolerance * 100.0
    )
}

/// `x` to 4 decimals with its sign; a change that rounds to nothing is `+0.0000`.
fn signed(x: f64) -> String {
    format!("{:+.4}", (x * 1e4).round() / 1e4 + 0.0)
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = format!(
            "{} = {:.4} with all {} writes. The replay matches the recording (worst: {:.2}% of the range of a tag).\n\
             {:>10}  {:>12}  {:>12}  write\n",
            self.metric,
            self.value,
            self.rows.len(),
            self.worst.share * 100.0,
            "t",
            "without it",
            "its effect"
        );
        for r in &self.rows {
            let w = &r.write;
            // whoever writes to a control port chooses this text
            let who = [show(&w.by), show(&w.via)];
            let who = who.into_iter().filter(|s| !s.is_empty());
            let who = who.collect::<Vec<_>>().join(", ");
            out += &format!(
                "{:>10.3}  {:>12.4}  {:>12}  {}={}{}\n",
                w.t,
                r.without,
                signed(r.effect),
                w.tag,
                fmt_value(w.value),
                match who.is_empty() {
                    true => String::new(),
                    false => format!(" ({who})"),
                }
            );
        }
        out + NOTE + "\n"
    }

    pub fn json(&self) -> Json {
        let w = &self.worst;
        let row = |r: &Row| {
            json!({
                "t": r.write.t, "tag": r.write.tag, "value": wire(r.write.value), "by": r.write.by, "via": r.write.via,
                "without": r.without, "effect": r.effect,
            })
        };
        json!({
            "metric": self.metric, "value": self.value,
            "worst_mismatch": {"tag": w.tag, "t": w.t, "recorded": w.recorded, "replayed": w.replayed, "share": w.share},
            "writes": self.rows.iter().map(row).collect::<Vec<_>>(),
            "note": NOTE,
        })
    }
}

/// A value as JSON: `true`/`false` or a number.
fn wire(v: Value) -> Json {
    match v {
        Value::Binary(b) => json!(b),
        Value::Analog(x) => json!(x),
    }
}

/// Why a search with a time limit ended without an answer.
pub(crate) const SLOW: &str =
    "This search took too long and was stopped. Ask about a shorter time.";

/// What a question may cost.
#[derive(Clone, Copy)]
pub struct Limit {
    pub threads: usize,
    pub until: Option<Instant>,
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
