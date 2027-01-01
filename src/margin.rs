//! `ferrofire margin`: how long is there to act? It runs the model offline with an event, finds when a limit breaks and the last
//! moment at which an action still keeps the limit, and takes off how late each layer of the range sees the plant and reaches it.

use crate::bennu::{
    check_write_text, exit_on_err, full_every, full_period, load_model, publish_period, slice_at,
    Meta,
};
use crate::blame::{read, replay, series, tick_of, Timed};
use crate::fd::config::{aliases, ladder_file, Aliases};
use crate::gt::positive;
use crate::model::{Model, Value};
use crate::prove::{self, numbers_in, POINTS};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::slice::from_ref;

/// How many moments between the event and the break are tried before the search halves the gap at the first failure.
const LOOKS: usize = 20;

const NOTE: &str =
    "The delays are the worst case: each part starts just after it was needed, and they add up. Time on the network is not in them.
The runs have the event and the action only: what the logic of an RTU does by itself is not in them.";

const USAGE: &str = "ferrofire margin MODEL.YAML --event tag=value[@t] --limit 'EXPRESSION' --action tag=value [--rtu CONFIG.XML]... [--opc OPC_GATEWAY.JSON] [--hmi-poll S] [--horizon S] [--json]";

#[derive(clap::Args)]
pub struct Cli {
    /// Model file
    #[arg(value_name = "MODEL.YAML")]
    model: String,
    /// The write that starts it, at model time t in seconds (default 0)
    #[arg(long, value_name = "TAG=VALUE[@T]")]
    event: String,
    /// What must stay true, in the expression language of the model file, for example 'tank.level < 9.5'
    #[arg(long, value_name = "EXPRESSION")]
    limit: String,
    /// The write that must save the limit
    #[arg(long, value_name = "TAG=VALUE")]
    action: String,
    /// config.xml of an RTU, repeatable: the ones that can write the action tag count, and the slowest of them is taken
    #[arg(long = "rtu", value_name = "CONFIG.XML")]
    rtus: Vec<String>,
    /// opc_gateway.json of the OPC UA gateway (without it, the HMI is taken to poll the RTU itself)
    #[arg(long, value_name = "OPC_GATEWAY.JSON")]
    opc: Option<String>,
    /// Seconds between two polls of the HMI
    #[arg(long, value_name = "SECONDS", value_parser = positive)]
    hmi_poll: Option<f64>,
    /// Seconds after the event in which the limit must break, and seconds after that in which the action must keep it
    #[arg(long, value_name = "SECONDS", default_value_t = 3600.0, value_parser = positive)]
    horizon: f64,
    /// Print one JSON object
    #[arg(long)]
    json: bool,
}

pub fn main(cli: Cli) {
    exit_on_err("margin", USAGE, run(&cli));
}

fn run(a: &Cli) -> Result<(), String> {
    let file = |f: &String| Ok::<_, String>((f.clone(), read(f)?));
    let rtus: Vec<_> = (a.rtus.iter().map(file)).collect::<Result<_, _>>()?;
    let r = report(&Ask {
        model: &a.model,
        inputs: false,
        event: &a.event,
        limit: &a.limit,
        action: &a.action,
        rtus: &rtus,
        opc: a.opc.as_deref(),
        hmi_poll: a.hmi_poll,
        horizon: a.horizon,
        cost: prove::Limit {
            threads: 1,
            until: None,
        },
    })?;
    match a.json {
        true => println!("{}", r.json()),
        false => print!("{}", r.text()),
    }
    Ok(())
}

/// A write `tag=value` that the provider would take.
fn write_of(meta: &Meta, text: &str) -> Result<(String, Value), String> {
    let bad = || format!("`{text}`: expected tag=value");
    let (tag, v) = text.split_once('=').ok_or_else(bad)?;
    if v.contains([',', ':']) {
        return Err(bad());
    }
    let mut w = check_write_text(meta, &format!("{tag}:{v}")).map_err(|e| e.msg)?;
    w.pop().ok_or_else(bad)
}

/// The event `tag=value[@t]`.
fn event_of(meta: &Meta, text: &str) -> Result<Timed, String> {
    let (write, t) = text.rsplit_once('@').unwrap_or((text, "0"));
    let t = (t.parse::<f64>().ok()).filter(|t| t.is_finite() && *t >= 0.0);
    let t = t.ok_or_else(|| format!("`{text}`: expected tag=value@t with t in seconds from 0"))?;
    let (tag, v) = write_of(meta, write)?;
    Ok((t, tag, v))
}

/// After `event`, how long is there to do `action` before `limit` breaks? The texts are those of the command line.
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    /// The path of the model file.
    pub model: &'a str,
    /// The model publishes its inputs too (`Model::publish_inputs`).
    pub inputs: bool,
    pub event: &'a str,
    pub limit: &'a str,
    pub action: &'a str,
    /// The path and the text of the config.xml of each RTU.
    pub rtus: &'a [(String, String)],
    /// The path of the gateway file.
    pub opc: Option<&'a str>,
    pub hmi_poll: Option<f64>,
    pub horizon: f64,
    pub cost: prove::Limit,
}

impl<'a> Ask<'a> {
    fn load(&self) -> Result<Model, String> {
        let mut m = load_model(Some(self.model))?;
        if self.inputs {
            m.publish_inputs();
        }
        Ok(m)
    }

    fn plant(&self, m: &Model) -> Result<Plant<'a>, String> {
        let meta = Meta::of(m);
        Ok(Plant {
            model: self.model,
            limit: self.limit,
            dt: m.dt,
            event: event_of(&meta, self.event)?,
            action: write_of(&meta, self.action)?,
            cost: self.cost,
        })
    }
}

/// The answer as `margin --json` prints it, and in `curve` the number that the limit is about: with nobody acting, and with the
/// action at the last moment that works, or at once when none does.
pub fn answer(a: &Ask) -> Result<Json, String> {
    let r = report(a)?;
    let mut j = r.json();
    j["curve"] = curve(a, &r.found)?;
    Ok(j)
}

/// `{tag, t, lines: [{act, v}]}` with the times in seconds after the event; null when the limit names no number tag.
fn curve(a: &Ask, found: &Found) -> Result<Json, String> {
    // `series` runs the file as it is, so its tags are those that the file publishes
    let m = load_model(Some(a.model))?;
    let Some(tag) = numbers_in(&m, a.limit).into_iter().next() else {
        return Ok(Json::Null);
    };
    let plant = a.plant(&a.load()?)?;
    let (act, end) = found.window(a.horizon);
    let start = tick_of(plant.event.0, m.dt);
    let ticks = start..start + (end / m.dt).ceil() as usize + 1;
    let each = ticks.len().div_ceil(POINTS);
    let line = |act: Option<f64>| {
        let write = act.map(|t| plant.act(start + tick_of(t, m.dt)));
        let writes = [vec![plant.event.clone()], write.into_iter().collect()].concat();
        let v = series(a.model, &writes, ticks.clone(), &[&tag])?.remove(0);
        let v: Vec<f64> = v.into_iter().step_by(each).collect();
        Ok::<_, String>(json!({"act": act.map(round), "v": v}))
    };
    let mut lines = vec![line(None)?];
    if act.is_some() {
        lines.push(line(act)?);
    }
    let t = (0..ticks.len()).step_by(each);
    let t: Vec<f64> = t.map(|k| round(k as f64 * m.dt)).collect();
    Ok(json!({"tag": tag, "t": t, "lines": lines}))
}

impl Found {
    /// What a picture shows: when to act, and up to where. Both in seconds after the event.
    fn window(&self, horizon: f64) -> (Option<f64>, f64) {
        match *self {
            Found::Holds => (None, horizon),
            Found::Never { breaks } => (Some(0.0), breaks * 1.4),
            Found::Later { breaks, works } => (Some(works), breaks.max(works) * 1.4),
            Found::Last { breaks, last, .. } => (Some(last), breaks * 1.4),
        }
    }
}

fn report(a: &Ask) -> Result<Report, String> {
    let m = a.load()?;
    let plant = a.plant(&m)?;
    let chain = Chain {
        publish: publish_of(&m, &[])?,
        step: m.dt,
        rtu: rtu_of(a.rtus, &plant.action.0, &m)?,
        gateway: a.opc.map(gateway_of).transpose()?,
        hmi: a.hmi_poll,
    };
    Ok(Report {
        event: a.event.into(),
        limit: a.limit.into(),
        action: a.action.into(),
        horizon: a.horizon,
        found: plant.find((a.horizon / m.dt).ceil() as usize)?,
        layers: chain.layers(),
    })
}

// ---- the plant ---------------------------------------------------------------------------------------------------

/// The runs of one question.
struct Plant<'a> {
    model: &'a str,
    limit: &'a str,
    dt: f64,
    event: Timed,
    action: (String, Value),
    cost: prove::Limit,
}

/// What the runs say. All times are seconds after the event.
enum Found {
    /// The limit does not break.
    Holds,
    /// It breaks at `breaks`, and at none of the moments tried does the action help.
    Never { breaks: f64 },
    /// It breaks at `breaks`. The action does not help at the moment of the event, but it does at `works`.
    Later { breaks: f64, works: f64 },
    /// It breaks at `breaks`. The action helps up to `last`; one step later (`late`) the limit breaks at `then`. `again`: a
    /// moment after that at which the action helps once more.
    Last {
        breaks: f64,
        last: f64,
        late: f64,
        then: f64,
        again: Option<f64>,
    },
}

impl Plant<'_> {
    /// The action on tick `k`.
    fn act(&self, k: usize) -> Timed {
        (k as f64 * self.dt, self.action.0.clone(), self.action.1)
    }

    /// Run `steps` ticks with the event, and with the action when it has a tick: the first tick on which the limit is false.
    fn breaks(&self, action: Option<usize>, steps: usize) -> Result<Option<usize>, String> {
        let mut m = load_model(Some(self.model))?;
        let limit = m.condition(self.limit)?;
        let mut writes = vec![self.event.clone()];
        writes.extend(action.map(|k| self.act(k)));
        let (mut at, mut late) = (None, Ok(()));
        replay(&mut m, &writes, steps, |k, m| {
            at = (!m.holds(&limit)).then_some(k);
            late = self.cost.check();
            at.is_none() && late.is_ok()
        });
        late.map(|()| at)
    }

    /// The event alone for `horizon` ticks, then the action at different moments. Each of those runs goes on for `horizon` ticks
    /// after the moment at which the limit broke without the action, so an action that only wins time is no help.
    fn find(&self, horizon: usize) -> Result<Found, String> {
        let start = tick_of(self.event.0, self.dt);
        let Some(broke) = self.breaks(None, start + horizon + 1)? else {
            return Ok(Found::Holds);
        };
        let secs = |ticks: usize| ticks as f64 * self.dt;
        let Some(span) = broke.checked_sub(start) else {
            return Err(format!(
                "`{}` is false {:.3} s into the run already, before the event",
                self.limit,
                secs(broke)
            ));
        };
        let mut ends = BTreeMap::new(); // moment of the action -> when that run breaks
        let (last, again) = last_good(span + 1, |k| {
            let end = self.breaks(Some(start + k), broke + horizon + 1)?;
            ends.insert(k, end);
            Ok(end.is_none())
        })?;
        let breaks = secs(span);
        Ok(match (last, again) {
            (None, None) => Found::Never { breaks },
            (None, Some(k)) => Found::Later {
                breaks,
                works: secs(k),
            },
            (Some(k), _) => Found::Last {
                breaks,
                last: secs(k),
                late: secs(k + 1),
                then: ends[&(k + 1)].map_or(breaks, |t| secs(t - start)),
                again: again.map(secs),
            },
        })
    }
}

/// The last moment of `0..=span` before the first one that fails, and a later one that works again if one was seen. Moment `span`
/// must fail. It tries `LOOKS` moments at equal distances first, so it does not see failures that all lie between two of them.
fn last_good(
    span: usize,
    mut works: impl FnMut(usize) -> Result<bool, String>,
) -> Result<(Option<usize>, Option<usize>), String> {
    let mut looks: Vec<usize> = (0..=LOOKS).map(|i| i * span / LOOKS).collect();
    looks.dedup();
    let mut seen = vec![];
    for &k in &looks {
        seen.push(works(k)?);
    }
    let bad = seen.iter().position(|ok| !ok).unwrap_or(looks.len() - 1);
    let again = (bad..looks.len()).find(|&i| seen[i]).map(|i| looks[i]);
    match bad {
        0 => Ok((None, again)),
        i => Ok((Some(edge(looks[i - 1], looks[i], works)?), again)),
    }
}

/// Halve the gap between `lo`, which works, and `hi`, which does not, until they are neighbours: the one that works.
fn edge(
    mut lo: usize,
    mut hi: usize,
    mut works: impl FnMut(usize) -> Result<bool, String>,
) -> Result<usize, String> {
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        match works(mid)? {
            true => lo = mid,
            false => hi = mid,
        }
    }
    Ok(lo)
}

// ---- the layers --------------------------------------------------------------------------------------------------

/// The RTU that can write the action, in seconds.
struct Rtu {
    /// From one time that it hears a tag to the next.
    publish: f64,
    scan: f64,
    /// Until a command is with the provider: the next scan sends a write to the output. With a ladder program it is two scans. The
    /// program overwrites a write to an output that it sets, so one scan takes the command in and the next one acts on it.
    command: f64,
    /// Until a change shows in its DNP3 points: `REFRESH`, or 0 without DNP3.
    refresh: f64,
}

/// A DNP3 outstation takes the values of its RTU over once in this many seconds.
const REFRESH: f64 = 1.0;

impl Rtu {
    /// The RTU of the config file `path` with the text `xml`; `None` when it cannot write `tag`.
    fn read(path: &str, xml: &str, tag: &str, m: &Model) -> Result<Option<Rtu>, String> {
        let a = aliases(xml).map_err(|e| format!("{path}: {e}"))?;
        let publish = publish_of(m, &a.inputs)?;
        let writes = a.outputs.iter().any(|t| t == tag);
        Ok(writes.then(|| Rtu::of(xml, &a, publish)))
    }

    fn of(xml: &str, a: &Aliases, publish: f64) -> Rtu {
        let scan = a.cycle_ms as f64 / 1000.0;
        let dnp3 = a.comms.iter().any(|c| c == "dnp3-server");
        Rtu {
            publish,
            scan,
            command: ladder_file(xml).map_or(scan, |_| 2.0 * scan),
            refresh: if dnp3 { REFRESH } else { 0.0 },
        }
    }

    /// The larger of each time.
    fn slower(self, o: Rtu) -> Rtu {
        Rtu {
            publish: self.publish.max(o.publish),
            scan: self.scan.max(o.scan),
            command: self.command.max(o.command),
            refresh: self.refresh.max(o.refresh),
        }
    }
}

/// The way through the OPC UA gateway, in seconds.
struct Gateway {
    poll: f64,
    /// As `Rtu::refresh`, for the RTUs that it polls.
    refresh: f64,
    /// Its own scans. A value takes three on the way up: the poll starts on one, the answer is in its tags at the end of the
    /// next, and its server looks at the tags on one more. A write takes two: it is in the tags on one and goes down on the next.
    scans: f64,
}

/// Seconds from one publish of a tag to the next for an RTU with these input endpoints: the full period, unless the model file has
/// a slice for each of them. A slice goes out on every publish.
fn publish_of(m: &Model, inputs: &[String]) -> Result<f64, String> {
    let period = publish_period(None, m)?;
    let rounds = full_every(period, full_period(None, m))?;
    match !inputs.is_empty() && inputs.iter().all(|e| slice_at(m, e).is_some()) {
        true => Ok(period),
        false => Ok(period * rounds as f64),
    }
}

/// The slowest of the RTUs that can write `tag`; `None` without files.
fn rtu_of(files: &[(String, String)], tag: &str, m: &Model) -> Result<Option<Rtu>, String> {
    let all = files.iter().map(|(f, xml)| Rtu::read(f, xml, tag, m));
    let all = all.collect::<Result<Vec<_>, _>>()?;
    let out = all.into_iter().flatten().reduce(Rtu::slower);
    match out.is_none() && !files.is_empty() {
        true => Err(format!(
            "none of the --rtu files has an <output> point `{tag}`, so no RTU can do the action"
        )),
        false => Ok(out),
    }
}

#[cfg(feature = "proto-opcua")]
fn gateway_of(path: &str) -> Result<Gateway, String> {
    use crate::opc::config::{Config, Protocol};
    let c = Config::parse(&read(path)?).map_err(|e| format!("{path}: {}", e.0))?;
    let dnp3 = c.rtus.iter().any(|r| r.protocol == Protocol::Dnp3);
    let (poll, refresh) = match dnp3 {
        true => (c.poll_interval.ceil(), REFRESH), // the DNP3 master polls in whole seconds
        false => (c.poll_interval, 0.0),
    };
    Ok(Gateway {
        poll,
        refresh,
        scans: 5.0 * f64::from(crate::opc::translate::CYCLE_MS) / 1000.0,
    })
}

#[cfg(not(feature = "proto-opcua"))]
fn gateway_of(_: &str) -> Result<Gateway, String> {
    Err("--opc: this build has no `proto-opcua` feature".into())
}

/// The times of the range, in seconds; `None` for what was not given.
struct Chain {
    /// Without an RTU.
    publish: f64,
    step: f64,
    rtu: Option<Rtu>,
    gateway: Option<Gateway>,
    hmi: Option<f64>,
}

/// A part of the delay of a layer. `secs` is `None` when the option `flag`, which gives it, is missing.
#[derive(Clone)]
struct Part {
    what: &'static str,
    flag: &'static str,
    secs: Option<f64>,
}

struct Layer {
    name: &'static str,
    parts: Vec<Part>,
}

impl Chain {
    /// The way from the plant to each layer and back. The gateway is on the way of a person only when there is one.
    fn layers(&self) -> Vec<Layer> {
        let part = |what, flag, secs| Part { what, flag, secs };
        let gateway = |f: fn(&Gateway) -> f64| self.gateway.as_ref().map(f);
        let rtu = |f: fn(&Rtu) -> f64| self.rtu.as_ref().map(f);
        let heard = rtu(|r| r.publish).unwrap_or(self.publish);
        let publish = part("publish", "", Some(heard));
        let step = part("model step", "", Some(self.step));
        let scan = part("RTU scan", "--rtu", rtu(|r| r.scan));
        let command = part("RTU command", "--rtu", rtu(|r| r.command));
        let poll = vec![
            part("DNP3 refresh", "--opc", gateway(|g| g.refresh)),
            part("gateway poll", "--opc", gateway(|g| g.poll)),
            part("gateway scans", "--opc", gateway(|g| g.scans)),
        ];
        let hmi = part("HMI poll", "--hmi-poll", self.hmi);
        let way = |name, between: &[Part]| Layer {
            name,
            parts: [from_ref(&publish), between, from_ref(&step)].concat(),
        };
        let script = [poll, vec![command.clone()]].concat();
        let after = match self.gateway {
            Some(_) => script.clone(),
            None => vec![part("DNP3 refresh", "--rtu", rtu(|r| r.refresh)), command],
        };
        vec![
            way("HMI person", &[vec![hmi], after].concat()),
            way("OPC script", &script),
            way("RTU logic", &[scan]),
        ]
    }
}

impl Layer {
    /// The seconds until the action is in the plant; `Err` with the options that are missing.
    fn delay(&self) -> Result<f64, String> {
        let mut flags: Vec<_> = (self.parts.iter().filter(|p| p.secs.is_none()))
            .map(|p| p.flag)
            .collect();
        flags.dedup();
        match self.parts.iter().map(|p| p.secs).sum() {
            Some(s) => Ok(round(s)),
            None => Err(flags.join(" and ")),
        }
    }

    /// `publish 0.1 + RTU scan 1 + ..`, without the parts that are 0.
    fn sum(&self) -> String {
        let given = self.parts.iter().filter_map(|p| Some((p.secs?, p.what)));
        let shown = given.filter(|p| p.0 > 0.0);
        let shown = shown.map(|(s, what)| format!("{what} {}", round(s)));
        shown.collect::<Vec<_>>().join(" + ")
    }
}

/// To the millisecond, so that a sum of decimals reads as one.
fn round(s: f64) -> f64 {
    (s * 1000.0).round() / 1000.0 + 0.0
}

// ---- the answer --------------------------------------------------------------------------------------------------

struct Report {
    event: String,
    limit: String,
    action: String,
    horizon: f64,
    found: Found,
    layers: Vec<Layer>,
}

/// What a layer can do about it.
enum Verdict {
    /// The seconds that are left; below 0 it is too late.
    Left { delay: f64, left: f64 },
    /// The options that are missing.
    NotJudged(String),
}

impl Report {
    /// The verdict of each layer; none when there is no last moment to judge it by.
    fn verdicts(&self) -> Vec<(&Layer, Verdict)> {
        let Found::Last { last, .. } = self.found else {
            return vec![];
        };
        let judge = |l: &Layer| match l.delay() {
            Ok(delay) => Verdict::Left {
                delay,
                left: round(last - delay),
            },
            Err(flags) => Verdict::NotJudged(flags),
        };
        self.layers.iter().map(|l| (l, judge(l))).collect()
    }

    /// The answer in one sentence. A person counts most; without the options for one it is the last moment itself.
    fn said(&self) -> String {
        let action = &self.action;
        let Found::Last { last, .. } = &self.found else {
            return match self.found {
                Found::Holds => "Nobody has to act.\n".into(),
                Found::Never { .. } => format!("Nobody can save it with {action}.\n"),
                _ => format!("There is no last moment for {action}: early is too early.\n"),
            };
        };
        let last = round(*last);
        match self.verdicts().first().map(|v| &v.1) {
            Some(Verdict::Left { left, .. }) if *left < 0.0 => {
                format!(
                    "A person is {} s too late to save it with {action}.\n",
                    -left
                )
            }
            Some(Verdict::Left { left, .. }) => {
                format!("A person has {left} s to notice, decide and do {action}.\n")
            }
            _ => format!("There are {last} s to do {action}, before the delays of the range.\n"),
        }
    }

    /// The answer, then what it stands on.
    fn text(&self) -> String {
        let (event, limit, action) = (&self.event, &self.limit, &self.action);
        let broke = |s: &f64| format!("{event}: `{limit}` breaks {} s after it.\n", round(*s));
        let details = match &self.found {
            Found::Holds => format!(
                "{event}: `{limit}` holds for the whole {} s after it.\n",
                self.horizon
            ),
            Found::Never { breaks } => {
                broke(breaks)
                    + &format!("{action} does not help: the limit breaks all the same, also when it is done at the moment of the event.\n")
            }
            Found::Later { breaks, works } => {
                broke(breaks)
                    + &format!(
                        "{action} fails when it is done at the moment of the event, but {} s after it, it helps. Success is not \
                         monotonic in time, so there is no last moment and no verdict.\n",
                        round(*works)
                    )
            }
            Found::Last {
                breaks,
                last,
                late,
                then,
                again,
            } => {
                let mut out = broke(breaks)
                    + &format!(
                        "{action} keeps it up to {} s after the event. Done at {} s, the limit breaks at {} s.\n",
                        round(*last),
                        round(*late),
                        round(*then)
                    );
                if let Some(t) = again {
                    out += &format!(
                        "Success is not monotonic in time: at {} s it helps again. {} s is the first failure.\n",
                        round(*t),
                        round(*late)
                    );
                }
                out + &self.table(*last)
            }
        };
        self.said() + "\n" + &details
    }

    /// One verdict for each layer, with its sum.
    fn table(&self, last: f64) -> String {
        let mut out = "\nleft = last moment - worst delay of the layer\n".to_string();
        for (l, v) in self.verdicts() {
            out += &match v {
                Verdict::NotJudged(flags) => format!("{}: not judged, it needs {flags}\n", l.name),
                Verdict::Left { delay, left } => format!(
                    "{}: {} - {delay} = {left}{}\n    {delay} = {}\n",
                    l.name,
                    round(last),
                    said(l.name, left),
                    l.sum()
                ),
            };
        }
        out + "\n" + NOTE + "\n"
    }

    fn json(&self) -> Json {
        let (result, breaks, last, then, again) = match self.found {
            Found::Holds => ("limit holds", None, None, None, None),
            Found::Never { breaks } => ("action never helps", Some(breaks), None, None, None),
            Found::Later { breaks, works } => (
                "action helps only later",
                Some(breaks),
                None,
                None,
                Some(works),
            ),
            Found::Last {
                breaks,
                last,
                then,
                again,
                ..
            } => ("last moment", Some(breaks), Some(last), Some(then), again),
        };
        let layer = |(l, v): (&Layer, Verdict)| {
            let (delay, left, needs) = match v {
                Verdict::Left { delay, left } => (Some(delay), Some(left), None),
                Verdict::NotJudged(flags) => (None, None, Some(flags)),
            };
            let word = left.map_or(
                "not judged",
                |s| if s < 0.0 { "too late" } else { "in time" },
            );
            let parts: serde_json::Map<_, _> = (l.parts.iter())
                .map(|p| (p.what.to_string(), json!(p.secs)))
                .collect();
            json!({"layer": l.name, "verdict": word, "left": left, "delay": delay, "parts": parts, "needs": needs})
        };
        json!({
            "event": self.event, "limit": self.limit, "action": self.action, "horizon": self.horizon, "result": result,
            "breaks": breaks.map(round), "last": last.map(round), "one_step_later_breaks": then.map(round),
            "helps_again": again.map(round), "layers": self.verdicts().into_iter().map(layer).collect::<Vec<_>>(), "note": NOTE,
        })
    }
}

/// The verdict in words. A program acts at once; a person needs what is left to notice and decide.
fn said(layer: &str, left: f64) -> &'static str {
    match (left < 0.0, layer) {
        (true, _) => " s: too late",
        (false, "HMI person") => " s left to notice, decide and act",
        (false, _) => " s to spare: in time",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The search over moments that fail where `bad` says so.
    fn search(span: usize, bad: impl Fn(usize) -> bool) -> (Option<usize>, Option<usize>) {
        last_good(span, |k| Ok(!bad(k))).unwrap()
    }

    #[test]
    fn the_last_good_moment_is_right_before_the_first_failure() {
        for span in [1, 2, 19, 20, 21, 1000] {
            for first in 1..=span {
                assert_eq!(search(span, |k| k >= first), (Some(first - 1), None));
            }
            assert_eq!(search(span, |_| true), (None, None), "never");
        }
    }

    #[test]
    fn success_that_comes_back_is_seen() {
        let holes = |k| (101..300).contains(&k) || k > 900;
        assert_eq!(search(1000, holes), (Some(100), Some(300)));
        assert_eq!(
            search(1000, |k| !(300..=900).contains(&k)),
            (None, Some(300))
        );
    }

    #[test]
    fn an_error_of_a_run_ends_the_search() {
        assert_eq!(last_good(5, |_| Err("no".into())), Err("no".into()));
    }
}
