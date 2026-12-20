//! The `<helics>` extension of the device config: a small map from HELICS keys and endpoints to points. Everything HELICS
//! defines (federate name, core, broker, timing, the interfaces themselves) lives in the HELICS JSON the map points at
//! (docs/superpowers/specs/2026-11-28-field-device-helics-design.md). Plain data, always compiled.

use super::config::{child, require, text, ConfigError, Section};
use super::scan;
use super::store::Store;
use crate::helics::{find_name, patched_config, Federate, Mapped, Wiring};
use crate::hint::{did_you_mean, show};
use crate::model::{Kind, Value};
use roxmltree::Node;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Realtime,
    Latest,
}

/// A point on the HELICS side: `key` is the subscription key (for `<subscribe>`) and unused for command points.
#[derive(Clone, Debug, PartialEq)]
pub struct MapPoint {
    pub id: Option<String>,
    pub name: String,
    pub kind: Kind,
    pub key: String,
}

/// How a `<command>` writes its message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// `point:value,point:value`, the body of a REP `WRITE=`.
    #[default]
    Text,
    /// `[{"tag":"point","value":1.5},...]`, the list OT-sim's I/O module sends to an updates endpoint.
    Json,
}

/// One `<command>`: the points whose queued writes leave as messages to `endpoint`, written as `format`.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub endpoint: String,
    pub format: Format,
    pub points: Vec<MapPoint>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HelicsCfg {
    /// The HELICS JSON, absolute against the XML's directory.
    pub config: PathBuf,
    pub library: Option<String>,
    pub pace: Pace,
    pub subs: Vec<MapPoint>,
    pub commands: Vec<Command>,
}

/// Elements HELICS's own config defines; the map refuses them.
const HELICS_OWN: &[&str] = &["name", "core", "broker", "period", "rt-tolerance"];
const KNOWN: &[&str] = &["config", "library", "pace", "subscribe", "command"];

/// `require`, and the text must not be empty.
fn filled(n: Node, name: &str) -> Result<String, ConfigError> {
    let t = require(n, name)?;
    match t.is_empty() {
        true => Err(ConfigError(format!(
            "<{}> has an empty <{name}>",
            n.tag_name().name()
        ))),
        false => Ok(t),
    }
}

fn points(n: Node, keyed: bool) -> Vec<Result<MapPoint, ConfigError>> {
    n.children()
        .filter(|c| c.has_tag_name("binary") || c.has_tag_name("analog"))
        .map(|c| {
            let kind = match c.tag_name().name() {
                "binary" => Kind::Binary,
                _ => Kind::Analog,
            };
            let name = filled(c, "name")?;
            let key = match (keyed, text(c, "key")) {
                (false, _) => String::new(),
                (true, None) => name.clone(),
                (true, Some(_)) => filled(c, "key")?,
            };
            Ok(MapPoint {
                id: text(c, "id"),
                name,
                kind,
                key,
            })
        })
        .collect()
}

fn clash(
    pts: &[MapPoint],
    sections: &[Section],
    what: &str,
    other: &str,
) -> Result<(), ConfigError> {
    for p in pts {
        if sections
            .iter()
            .any(|(_, v)| v.iter().any(|(_, n, _)| *n == p.name))
        {
            return Err(ConfigError(format!(
                "point `{}` is in a <{what}> and an <{other}>; a point has one direction",
                show(&p.name)
            )));
        }
    }
    Ok(())
}

/// The error for an element the map does not take: HELICS's own setting, else unknown.
fn refused(t: &str) -> ConfigError {
    match HELICS_OWN.contains(&t) {
        true => ConfigError(format!("<helics> <{t}>: set it in the HELICS config")),
        false => ConfigError(format!(
            "unknown element <{}> in <helics>{}",
            show(t),
            did_you_mean(t, KNOWN.iter().copied())
        )),
    }
}

/// Walk the children: the map elements are collected, HELICS's own settings and unknown elements are errors.
fn elements(n: Node) -> Result<(Vec<MapPoint>, Vec<Command>), ConfigError> {
    let (mut subs, mut commands) = (vec![], vec![]);
    for c in n.children().filter(Node::is_element) {
        match c.tag_name().name() {
            "subscribe" => subs.extend(points(c, true).into_iter().collect::<Result<Vec<_>, _>>()?),
            "command" => commands.push(command(c)?),
            t if KNOWN.contains(&t) => {}
            t => return Err(refused(t)),
        }
    }
    Ok((subs, commands))
}

/// One `<command>`: its endpoint, its `<format>` (`text` when there is none) and its points.
fn command(c: Node) -> Result<Command, ConfigError> {
    Ok(Command {
        endpoint: filled(c, "endpoint")?,
        format: word_of(c, "format", FORMATS)?,
        points: points(c, false).into_iter().collect::<Result<_, _>>()?,
    })
}

const FORMATS: [(&str, Format); 2] = [("text", Format::Text), ("json", Format::Json)];
const PACES: [(&str, Pace); 2] = [("realtime", Pace::Realtime), ("latest", Pace::Latest)];

/// What the word in `<tag>` of `n` stands for: one of two `words`, the first when there is no `<tag>`.
fn word_of<T: Copy>(n: Node, tag: &str, words: [(&str, T); 2]) -> Result<T, ConfigError> {
    let w = text(n, tag).unwrap_or_else(|| words[0].0.into());
    words
        .into_iter()
        .find_map(|(name, v)| (name == w).then_some(v))
        .ok_or_else(|| {
            ConfigError(format!(
                "<{tag}> `{}` is neither {} nor {}",
                show(&w),
                words[0].0,
                words[1].0
            ))
        })
}

/// The HELICS JSON, absolute against `xml_dir`; it must exist and be readable.
fn config_path(n: Node, xml_dir: &Path) -> Result<PathBuf, ConfigError> {
    let config = xml_dir.join(filled(n, "config")?); // an absolute path replaces the dir
    std::fs::File::open(&config)
        .and_then(|f| f.metadata())
        .and_then(|m| match m.is_file() {
            true => Ok(()),
            false => Err(std::io::Error::other("not a file")),
        })
        .map_err(|e| ConfigError(format!("HELICS config {}: {e}", config.display())))?;
    Ok(config)
}

/// A point listed twice in `<subscribe>` or across the `<command>`s, or of one kind there and another here; a repeated
/// subscription key.
fn repeats(subs: &[MapPoint], commands: &[Command]) -> Result<(), ConfigError> {
    let cmds: Vec<&MapPoint> = commands.iter().flat_map(|c| &c.points).collect();
    let twice = |what: &str, names: Vec<&MapPoint>| {
        let mut seen = std::collections::HashSet::new();
        match names.iter().find(|p| !seen.insert(&p.name)) {
            Some(p) => Err(ConfigError(format!(
                "point `{}` is listed twice in <{what}>",
                show(&p.name)
            ))),
            None => Ok(()),
        }
    };
    twice("subscribe", subs.iter().collect())?;
    twice("command", cmds.clone())?;
    let mut keys = std::collections::HashSet::new();
    if let Some(s) = subs.iter().find(|s| !keys.insert(&s.key)) {
        return Err(ConfigError(format!(
            "subscription key `{}` is mapped twice",
            show(&s.key)
        )));
    }
    match subs
        .iter()
        .find(|s| cmds.iter().any(|c| c.name == s.name && c.kind != s.kind))
    {
        Some(p) => Err(ConfigError(format!(
            "point `{}` is a different kind in <subscribe> and <command>",
            show(&p.name)
        ))),
        None => Ok(()),
    }
}

pub fn parse(
    n: Node,
    xml_dir: &Path,
    inputs: &[Section],
    outputs: &[Section],
) -> Result<HelicsCfg, ConfigError> {
    let (subs, commands) = elements(n)?;
    let pace = word_of(n, "pace", PACES)?;
    let config = config_path(n, xml_dir)?;
    clash(&subs, inputs, "subscribe", "input")?;
    for c in &commands {
        clash(&c.points, outputs, "command", "output")?;
    }
    repeats(&subs, &commands)?;
    Ok(HelicsCfg {
        config,
        library: text(n, "library").filter(|l| !l.is_empty()),
        pace,
        subs,
        commands,
    })
}

/// The `<helics>` child of the device, if any.
pub fn section<'a, 'i>(fd: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    child(fd, "helics")
}

/// A late-grant warning repeats after this long.
const LATE_WARN_EVERY: Duration = Duration::from_secs(10);
/// A grant at or past this is the federation ending (`HELICS_TIME_MAXTIME` is 9223372036.85).
const END_OF_TIME: f64 = 9.0e9;
/// `HELICS_TIME_MAXTIME` (`HELICS_BIG_NUMBER`, helics.h; digits as the Python wheel prints it, 9223372036.854774): what a `latest`
/// device requests, so it is only granted a time when data reaches it and never holds the federation back.
const MAX_TIME: f64 = 9_223_372_036.854_774;
/// The `input_delay` ferrofire sets under `latest` when the HELICS config has no delay (spec, "Spike result": the device sees
/// physics values this much older; 0 on both sides deadlocks against a physics that also waits on the device).
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
const LATEST_INPUT_DELAY: f64 = 0.1;

/// True (and `last` set) when a warning is due at `now`.
fn warn_due(last: &mut Option<Instant>, now: Instant) -> bool {
    match last {
        Some(t) if now.saturating_duration_since(*t) < LATE_WARN_EVERY => false,
        _ => {
            *last = Some(now);
            true
        }
    }
}

/// The first multiple of `period` after `granted` (a late grant skips the instants it missed). The nudge keeps a grant that
/// sits on a multiple (0.3 / 0.1 is 2.9999999999999996) from being requested again.
fn next_request(granted: f64, period: f64) -> f64 {
    ((granted / period + 1e-9).floor() + 1.0) * period
}

/// The time the next grant is asked for: the next multiple of `period` in real time, the end of time under `latest`.
fn next_target(pace: Pace, granted: f64, period: f64) -> f64 {
    match pace {
        Pace::Latest => MAX_TIME,
        Pace::Realtime => next_request(granted, period),
    }
}

/// The input delay `latest` needs set, given the config's text and the delays the federate reports: `None` when the config
/// has a positive delay already, `Some(default)` when it names none, an error when it sets them all to 0 (candidate 1 of the
/// spike deadlocks with no delay on either side; it hangs rather than errors).
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
fn latest_delay(config: &str, input: f64, output: f64) -> Result<Option<f64>, String> {
    if input > 0.0 || output > 0.0 {
        return Ok(None);
    }
    // a JSON config is read for its top-level keys; any other text (a TOML config) is scanned for the key names
    let named = match serde_json::from_str::<serde_json::Value>(config) {
        Ok(v) => v
            .as_object()
            .is_some_and(|o| o.contains_key("input_delay") || o.contains_key("output_delay")),
        Err(_) => config.contains("input_delay") || config.contains("output_delay"),
    };
    match named {
        true => Err("helics: pace latest needs a positive input_delay or output_delay in the HELICS config: with both 0 the device and the physics wait on each other and never start".into()),
        false => Ok(Some(LATEST_INPUT_DELAY)),
    }
}

/// The device's federate loop. Per grant: subscriptions that changed land in the store, then each command's queued writes
/// (the points `owner` owns that it lists) leave as one message in the command's `Format` and are acked. Ends `Ok` on `stop` or a
/// grant at the end of time, `Err` on a federate error or a `period` that is not positive and finite; the federate is
/// finalized either way. A grant more than `rt_lag` seconds after its request is warned about.
pub fn run_loop(
    cfg: &HelicsCfg,
    owner: usize,
    period: f64,
    rt_lag: f64,
    store: &Store,
    fed: &mut dyn Federate,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    // a `latest` device has no period of its own (the federate reports 0) and never uses one
    let res = if cfg.pace == Pace::Latest || (period.is_finite() && period > 0.0) {
        grants(cfg, owner, period, rt_lag, store, fed, stop)
    } else {
        Err(format!(
            "helics: period {period} is not positive and finite"
        ))
    };
    fed.finalize();
    res
}

/// A grant more than `rt_lag` after its request is late. An unset `rt_lag` reads as 0, so use 0.2.
fn is_late(granted: f64, target: f64, rt_lag: f64) -> bool {
    granted - target > if rt_lag > 0.0 { rt_lag } else { 0.2 }
}

/// A late grant is warned about, at most once per `LATE_WARN_EVERY`.
fn note_late(granted: f64, target: f64, rt_lag: f64, warned: &mut Option<Instant>) {
    if is_late(granted, target, rt_lag) && warn_due(warned, Instant::now()) {
        tracing::warn!(
            "helics: grant {granted} came {:.3} s after the request for {target}",
            granted - target
        );
    }
}

/// Land every subscription that changed since the last grant in the store.
fn read_subs(cfg: &HelicsCfg, store: &Store, fed: &mut dyn Federate) -> Result<(), String> {
    for (i, s) in cfg.subs.iter().enumerate() {
        if let Some(v) = fed.read(i)? {
            let x = match v {
                Value::Analog(x) => x,
                Value::Binary(b) => f64::from(u8::from(b)),
            };
            store.publish(&s.name, x, crate::clock::now().as_secs());
        }
    }
    Ok(())
}

/// One write of a JSON message. A value that is not finite has no JSON form and goes as `null`, which a receiver refuses.
fn json_item(point: &str, v: &Value) -> serde_json::Value {
    let value = match v {
        Value::Binary(b) => serde_json::Value::from(*b),
        Value::Analog(x) => serde_json::Value::from(*x),
    };
    serde_json::json!({"tag": point, "value": value})
}

/// The message for some queued `(point, value)` writes, in a command's format.
fn body(format: Format, writes: &[(&str, &Value)]) -> Vec<u8> {
    match format {
        Format::Text => {
            let items: Vec<String> = writes.iter().map(|(p, v)| scan::item(p, v)).collect();
            items.join(",").into_bytes()
        }
        Format::Json => {
            let items: Vec<_> = writes.iter().map(|(p, v)| json_item(p, v)).collect();
            serde_json::Value::from(items).to_string().into_bytes()
        }
    }
}

/// Send each command's queued writes as one message and ack them.
fn send_commands(
    cfg: &HelicsCfg,
    owner: usize,
    store: &Store,
    fed: &mut dyn Federate,
) -> Result<(), String> {
    let pending = store.pending_owned(owner);
    for (i, c) in cfg.commands.iter().enumerate() {
        let mine: Vec<_> = pending
            .iter()
            .filter(|(_, p, _)| c.points.iter().any(|m| m.name == *p))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let writes: Vec<_> = mine.iter().map(|(_, p, v)| (p.as_str(), v)).collect();
        fed.send(i, &body(c.format, &writes))?;
        for (tag, _, v) in mine {
            store.ack(tag, *v);
        }
    }
    Ok(())
}

fn grants(
    cfg: &HelicsCfg,
    owner: usize,
    period: f64,
    rt_lag: f64,
    store: &Store,
    fed: &mut dyn Federate,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    fed.enter_exec()?;
    let (mut granted, mut warned) = (0.0, None);
    while !stop() {
        read_subs(cfg, store, fed)?;
        send_commands(cfg, owner, store, fed)?;
        let target = next_target(cfg.pace, granted, period);
        match fed.request_time(target)? {
            Some(g) if g < END_OF_TIME => granted = g,
            _ => break,
        }
        note_late(granted, target, rt_lag, &mut warned);
    }
    Ok(())
}

/// What a created federate reports about itself: its subscriptions (target key and kind), its endpoints' full names and the
/// timing it ended up with.
pub struct Found {
    pub subs: Vec<(String, Kind)>,
    pub endpoints: Vec<String>,
    pub period: f64,
    pub rt_lag: f64,
    pub rt_lead: f64,
}

/// Find every `<subscribe>` key and `<command>` endpoint of the map among the federate's interfaces, the kinds agreeing.
/// An error names the key, before the federate enters executing mode.
fn wire(cfg: &HelicsCfg, found: &Found) -> Result<Wiring, String> {
    let subs = cfg.subs.iter().map(|s| {
        let names = || found.subs.iter().map(|h| h.0.as_str());
        let i = find_name(&s.key, names()).ok_or_else(|| {
            format!(
                "helics: subscribe key '{}' is not a subscription in the HELICS config{}",
                show(&s.key),
                did_you_mean(&s.key, names())
            )
        })?;
        match found.subs[i].1 == s.kind {
            true => Ok(i),
            false => Err(format!(
                "helics: subscribe key '{}' is {:?} in the HELICS config but point `{}` is {:?}",
                show(&s.key),
                found.subs[i].1,
                show(&s.name),
                s.kind
            )),
        }
    });
    let cmds = cfg.commands.iter().map(|c| {
        let names = || found.endpoints.iter().map(String::as_str);
        find_name(&c.endpoint, names()).ok_or_else(|| {
            format!(
                "helics: command endpoint '{}' is not an endpoint in the HELICS config{}",
                show(&c.endpoint),
                did_you_mean(&c.endpoint, names())
            )
        })
    });
    Ok(Wiring {
        subs: subs.collect::<Result<_, _>>()?,
        pubs: vec![],
        cmds: cmds.collect::<Result<_, _>>()?,
    })
}

/// The device's federate thread over `fed`: the map is checked against `found` first, then `run_loop` runs on its own thread
/// until `stop` or the federation ends. A federate error or panic cancels `stop` so the device ends; an error is the thread's result.
pub fn spawn_with<F: Federate + Send + 'static>(
    fed: F,
    found: Found,
    cfg: HelicsCfg,
    owner: usize,
    store: Store,
    stop: CancellationToken,
) -> Result<JoinHandle<Result<(), String>>, String> {
    let w = wire(&cfg, &found)?;
    tracing::info!(
        "helics: {} subscriptions, {} command endpoints, period {}s, rt_lag {}s, rt_lead {}s",
        cfg.subs.len(),
        cfg.commands.len(),
        found.period,
        found.rt_lag,
        found.rt_lead
    );
    let mut fed = Mapped { inner: fed, w };
    Ok(std::thread::spawn(move || {
        // dropped on an error or a panic, it cancels `stop` so the device ends; a clean end disarms it
        let guard = stop.clone().drop_guard();
        let res = run_loop(
            &cfg,
            owner,
            found.period,
            found.rt_lag,
            &store,
            &mut fed,
            &|| stop.is_cancelled(),
        );
        if res.is_ok() {
            guard.disarm();
        }
        res
    }))
}

/// A private copy of the HELICS JSON with the `--helics-name` and `--helics-broker` flags applied.
#[cfg_attr(not(feature = "helics"), allow(dead_code))]
fn private_config(cfg: &HelicsCfg, flags: &crate::helics::Cli) -> Result<PathBuf, String> {
    patched_config(&cfg.config, flags.name.as_deref(), flags.broker.as_deref())
}

/// Under `latest`, make the federate event triggered with the input delay the config needs.
#[cfg(feature = "helics")]
pub fn make_latest(cfg: &HelicsCfg, fed: &crate::helics::ffi::Fed) -> Result<(), String> {
    if cfg.pace != Pace::Latest {
        return Ok(());
    }
    let text = std::fs::read_to_string(&cfg.config)
        .map_err(|e| format!("helics: {}: {e}", cfg.config.display()))?;
    fed.event_driven(latest_delay(
        &text,
        fed.input_delay()?,
        fed.output_delay()?,
    )?)
}

/// Join the federation: open libhelics, create the federate from the (flag-patched) config, and run `spawn_with` on it.
/// `cycle_ms` gives the period when the JSON has none (`cycle-time / 1000`). The realtime flag is set under `pace: realtime`;
/// under `latest` the federate is event triggered with an input delay (spec, "Spike result") and has no period of its own.
#[cfg(feature = "helics")]
pub fn spawn(
    cfg: HelicsCfg,
    flags: &crate::helics::Cli,
    owner: usize,
    cycle_ms: u64,
    store: Store,
    stop: CancellationToken,
) -> Result<JoinHandle<Result<(), String>>, String> {
    use crate::helics::ffi::{Fed, Lib};
    let lib = Lib::open(flags.lib.as_deref().or(cfg.library.as_deref()))?;
    let copy = private_config(&cfg, flags)?;
    let token = stop.clone();
    let realtime = cfg.pace == Pace::Realtime;
    let made = Fed::from_config(
        &lib,
        &copy,
        realtime,
        realtime.then(|| cycle_ms as f64 / 1000.0),
        Box::new(move || token.is_cancelled()),
    );
    let _ = std::fs::remove_file(&copy); // read at creation
    let fed = made?;
    make_latest(&cfg, &fed)?;
    let found = Found {
        subs: fed.subs(),
        endpoints: fed.endpoints(),
        period: fed.period()?,
        rt_lag: fed.rt_lag()?,
        rt_lead: fed.rt_lead()?,
    };
    spawn_with(fed, found, cfg, owner, store, stop)
}

/// Unreachable in practice (a device with `<helics>` does not load without the feature).
#[cfg(not(feature = "helics"))]
pub fn spawn(
    _: HelicsCfg,
    _: &crate::helics::Cli,
    _: usize,
    _: u64,
    _: Store,
    _: CancellationToken,
) -> Result<JoinHandle<Result<(), String>>, String> {
    Err("built without the helics feature".into())
}

#[cfg(test)]
mod loop_tests {
    use super::*;
    use crate::fd::store::Layout;
    use crate::helics::fake::Fake;
    use std::cell::Cell;
    use std::collections::VecDeque;

    pub(super) fn mp(name: &str, kind: Kind) -> MapPoint {
        MapPoint {
            id: None,
            name: name.into(),
            kind,
            key: name.into(),
        }
    }

    /// Subscriptions `in.a` (analog), `in.b` (binary); command 0 lists `out.a`, `out.b`; command 1 lists `out2.a`. Points
    /// `out.a`, `out.b`, `out2.a` are owned by 0 and `free.a` (writable, in no command) by 1.
    fn cfg() -> HelicsCfg {
        HelicsCfg {
            config: PathBuf::new(),
            library: None,
            pace: Pace::Realtime,
            subs: vec![mp("in.a", Kind::Analog), mp("in.b", Kind::Binary)],
            commands: vec![
                Command {
                    endpoint: "e0".into(),
                    format: Format::Text,
                    points: vec![mp("out.a", Kind::Analog), mp("out.b", Kind::Binary)],
                },
                Command {
                    endpoint: "e1".into(),
                    format: Format::Text,
                    points: vec![mp("out2.a", Kind::Analog)],
                },
            ],
        }
    }

    fn store() -> Store {
        let pts = [
            ("in.a", Kind::Analog, None),
            ("in.b", Kind::Binary, None),
            ("out.a", Kind::Analog, Some(0)),
            ("out.b", Kind::Binary, Some(0)),
            ("out2.a", Kind::Analog, Some(0)),
            ("free.a", Kind::Analog, Some(1)),
        ];
        Store::new(Layout {
            points: pts
                .iter()
                .map(|(n, k, o)| (n.to_string(), *k, *o))
                .collect(),
            external: pts
                .iter()
                .map(|(n, _, _)| (format!("t.{n}"), n.to_string()))
                .collect(),
            internal: vec![],
        })
    }

    /// Stop once `n` loop checks have passed.
    fn stop_after(n: usize) -> impl Fn() -> bool {
        let c = Cell::new(0);
        move || {
            c.set(c.get() + 1);
            c.get() > n
        }
    }

    fn run(fed: &mut dyn Federate, s: &Store, n: usize) -> Result<(), String> {
        run_loop(&cfg(), 0, 0.1, 0.2, s, fed, &stop_after(n))
    }

    fn fake(rows: Vec<Vec<Option<Value>>>) -> Fake {
        Fake {
            incoming: rows,
            ..Default::default()
        }
    }

    #[test]
    fn subscription_value_lands_in_the_store_analog_and_binary() {
        let s = store();
        let mut f = fake(vec![vec![
            Some(Value::Analog(4.5)),
            Some(Value::Binary(true)),
        ]]);
        run(&mut f, &s, 1).unwrap();
        assert_eq!(s.get("t.in.a"), Some(Value::Analog(4.5)));
        assert_eq!(s.get("t.in.b"), Some(Value::Binary(true)));
        assert!(s.read("t.in.a").1.unwrap() > 1_000_000_000);
        assert!(f.finalized);
    }

    #[test]
    fn binary_subscription_drops_non_boolean_and_counts() {
        let s = store();
        let mut f = fake(vec![vec![None, Some(Value::Analog(0.5))]]);
        run(&mut f, &s, 1).unwrap();
        assert_eq!(s.get("t.in.b"), Some(Value::Binary(false)));
        assert_eq!(s.dropped(), 1);
    }

    #[test]
    fn no_write_when_not_updated() {
        let s = store();
        s.write("t.in.a", Value::Analog(9.0)).unwrap(); // a queued write must not be disturbed either
        let mut f = fake(vec![vec![None, None]]);
        run(&mut f, &s, 1).unwrap();
        assert_eq!(s.get("t.in.a"), Some(Value::Analog(0.0)));
        assert_eq!(s.dropped(), 0);
    }

    #[test]
    fn queued_write_is_sent_as_one_message_and_acked() {
        let s = store();
        s.write("t.out.a", Value::Analog(2.5)).unwrap();
        s.write("t.out.b", Value::Binary(true)).unwrap();
        let mut f = Fake::default();
        run(&mut f, &s, 2).unwrap();
        assert_eq!(f.sent, vec![(0, b"out.b:true,out.a:2.500000".to_vec())]);
        assert!(s.pending_owned(0).is_empty());
        assert_eq!(s.get("t.out.a"), Some(Value::Analog(2.5)));
        // the ACK holds the value against a stale stream value
        assert!(s.publish("out.a", 7.0, 1));
        assert_eq!(s.get("t.out.a"), Some(Value::Analog(2.5)));
    }

    #[test]
    fn a_json_command_sends_a_list_of_tag_and_value() {
        let s = store();
        s.write("t.out.a", Value::Analog(2.5)).unwrap();
        s.write("t.out.b", Value::Binary(true)).unwrap();
        s.write("t.out2.a", Value::Analog(1.0)).unwrap();
        let mut c = cfg();
        c.commands[0].format = Format::Json;
        let mut f = Fake::default();
        run_loop(&c, 0, 0.1, 0.2, &s, &mut f, &stop_after(2)).unwrap();
        let json = br#"[{"tag":"out.b","value":true},{"tag":"out.a","value":2.5}]"#;
        // the format belongs to the command: command 1 still writes text
        assert_eq!(
            f.sent,
            vec![(0, json.to_vec()), (1, b"out2.a:1.000000".to_vec())]
        );
        assert!(s.pending_owned(0).is_empty());
        assert_eq!(s.get("t.out.a"), Some(Value::Analog(2.5)));
    }

    #[test]
    fn json_escapes_the_point_and_writes_a_value_with_no_json_form_as_null() {
        let (nan, big) = (Value::Analog(f64::NAN), Value::Analog(f64::INFINITY));
        let writes = [("a\"b", &nan), ("c", &big), ("d", &Value::Binary(false))];
        assert_eq!(
            String::from_utf8(body(Format::Json, &writes)).unwrap(),
            r#"[{"tag":"a\"b","value":null},{"tag":"c","value":null},{"tag":"d","value":false}]"#
        );
        assert_eq!(body(Format::Text, &writes[2..]), b"d:false");
        assert_eq!(body(Format::Json, &[]), b"[]");
    }

    #[test]
    fn two_commands_send_only_their_own_points() {
        let s = store();
        s.write("t.out.a", Value::Analog(1.0)).unwrap();
        s.write("t.out2.a", Value::Analog(2.0)).unwrap();
        let mut f = Fake::default();
        run(&mut f, &s, 1).unwrap();
        assert_eq!(
            f.sent,
            vec![
                (0, b"out.a:1.000000".to_vec()),
                (1, b"out2.a:2.000000".to_vec())
            ]
        );
    }

    #[test]
    fn nothing_pending_sends_nothing() {
        let s = store();
        let mut f = Scripted::default();
        run(&mut f, &s, 3).unwrap();
        assert!(f.inner.sent.is_empty() && f.inner.requests.len() == 3);
    }

    #[test]
    fn unowned_write_is_not_sent() {
        let s = store();
        s.write("t.free.a", Value::Analog(1.0)).unwrap(); // owned by another output
        s.write("t.in.a", Value::Analog(1.0)).unwrap(); // owned by none
        let mut f = Fake::default();
        run(&mut f, &s, 2).unwrap();
        assert!(f.sent.is_empty());
        assert_eq!(s.queued("t.free.a"), Some(Value::Analog(1.0)));
    }

    /// A federate whose grants and failures are scripted.
    #[derive(Default)]
    struct Scripted {
        inner: Fake,
        grants: VecDeque<f64>,
        fail_request: bool,
        fail_exec: bool,
        cut_short: bool,
        fail_send: bool,
    }

    impl Federate for Scripted {
        fn enter_exec(&mut self) -> Result<(), String> {
            match self.fail_exec {
                true => Err("exec failed".into()),
                false => self.inner.enter_exec(),
            }
        }
        fn read(&mut self, i: usize) -> Result<Option<Value>, String> {
            self.inner.read(i)
        }
        fn publish(&mut self, i: usize, v: Value) -> Result<(), String> {
            self.inner.publish(i, v)
        }
        fn request_time(&mut self, t: f64) -> Result<Option<f64>, String> {
            match (self.fail_request, self.cut_short) {
                (true, _) => Err("grant failed".into()),
                (_, true) => Ok(None),
                _ => {
                    self.inner.request_time(t)?;
                    Ok(Some(self.grants.pop_front().unwrap_or(t)))
                }
            }
        }
        fn recv(&mut self, i: usize) -> Result<Option<Vec<u8>>, String> {
            self.inner.recv(i)
        }
        fn send(&mut self, i: usize, d: &[u8]) -> Result<(), String> {
            if self.fail_send {
                return Err("send failed".into());
            }
            self.inner.send(i, d)
        }
        fn finalize(&mut self) {
            self.inner.finalize()
        }
    }

    /// The requests of two passes when the first grant is `grant`.
    fn requests_after(grant: f64) -> Vec<f64> {
        let mut f = Scripted {
            grants: VecDeque::from([grant]),
            ..Default::default()
        };
        run(&mut f, &store(), 2).unwrap();
        f.inner.requests
    }

    #[test]
    fn late_grant_does_not_replay() {
        // one pass per grant: the 50 missed grants are not replayed; the next request is the next multiple after 5.05
        let r = requests_after(5.05);
        assert_eq!(r.len(), 2);
        assert!((r[0] - 0.1).abs() < 1e-12);
        assert!((r[1] - 5.1).abs() < 1e-9);
    }

    #[test]
    fn a_grant_on_a_multiple_requests_the_next_one() {
        // 0.3 / 0.1 is 2.9999999999999996: without the nudge the same instant would be requested again
        assert!((next_request(0.3, 0.1) - 0.4).abs() < 1e-12);
        assert!((next_request(0.0, 0.1) - 0.1).abs() < 1e-12);
        assert!((next_request(0.25, 0.1) - 0.3).abs() < 1e-12);
    }

    #[test]
    fn latest_requests_the_end_of_time_each_pass_and_never_the_next_period() {
        let mut c = cfg();
        c.pace = Pace::Latest;
        let mut f = Scripted {
            grants: VecDeque::from([0.1, 0.35]),
            ..Default::default()
        };
        run_loop(&c, 0, 0.1, 0.2, &store(), &mut f, &stop_after(2)).unwrap();
        assert_eq!(f.inner.requests, vec![MAX_TIME, MAX_TIME]);
    }

    #[test]
    fn latest_needs_no_period() {
        let mut c = cfg();
        c.pace = Pace::Latest;
        let mut f = Scripted::default();
        assert_eq!(
            run_loop(&c, 0, 0.0, 0.2, &store(), &mut f, &stop_after(1)),
            Ok(())
        );
        assert_eq!(f.inner.requests, vec![MAX_TIME]);
    }

    #[test]
    fn latest_ends_on_the_end_of_time_grant() {
        let mut c = cfg();
        c.pace = Pace::Latest;
        let mut f = Scripted::default(); // no scripted grant: the grant is the request, the end of time
        run_loop(&c, 0, 0.1, 0.2, &store(), &mut f, &stop_after(5)).unwrap();
        assert_eq!(f.inner.requests, vec![MAX_TIME]);
    }

    #[test]
    fn latest_delay_is_set_only_when_the_config_has_none() {
        assert_eq!(latest_delay("{}", 0.0, 0.0), Ok(Some(0.1)));
        assert_eq!(latest_delay("not json", 0.0, 0.0), Ok(Some(0.1)));
        assert_eq!(latest_delay("period = 0.1", 0.0, 0.0), Ok(Some(0.1)));
        assert_eq!(latest_delay("[]", 0.0, 0.0), Ok(Some(0.1)));
        assert_eq!(latest_delay(r#"{"input_delay":0.2}"#, 0.2, 0.0), Ok(None));
        assert_eq!(latest_delay("{}", 0.0, 0.05), Ok(None));
    }

    #[test]
    fn latest_with_both_delays_zero_is_an_error_naming_the_deadlock() {
        for t in [
            r#"{"input_delay":0,"output_delay":0}"#,
            r#"{"input_delay":0}"#,
            r#"{"output_delay":0}"#,
            "name = \"rtu\"\ninput_delay = 0\noutput_delay = 0",
        ] {
            let e = latest_delay(t, 0.0, 0.0).unwrap_err();
            assert!(
                e.contains("input_delay") && e.contains("never start"),
                "{e}"
            );
        }
    }

    #[test]
    fn late_is_judged_against_the_federates_rt_lag() {
        assert!(!is_late(1.3, 1.0, 0.5));
        assert!(is_late(1.6, 1.0, 0.5));
        assert!(is_late(1.3, 1.0, 0.1));
        assert!(!is_late(1.0, 1.0, 0.0));
        assert!(!is_late(1.1, 1.0, 0.0));
        assert!(is_late(1.3, 1.0, 0.0));
        assert!(!is_late(1.5, 1.0, 0.5));
    }

    #[test]
    fn only_a_late_grant_starts_the_warning_clock() {
        let mut warned = None;
        note_late(1.3, 1.0, 0.5, &mut warned);
        assert!(warned.is_none());
        note_late(1.6, 1.0, 0.5, &mut warned);
        assert!(warned.is_some());
    }

    #[test]
    fn late_warning_is_rate_limited() {
        let t = Instant::now();
        let mut last = None;
        assert!(warn_due(&mut last, t));
        assert!(!warn_due(&mut last, t + Duration::from_secs(9)));
        assert!(warn_due(&mut last, t + Duration::from_secs(10)));
        assert!(!warn_due(&mut last, t + Duration::from_secs(11)));
    }

    #[test]
    fn a_period_that_is_not_positive_and_finite_is_an_error_and_still_finalizes() {
        let s = store();
        for p in [0.0, -0.1, f64::NAN, f64::INFINITY] {
            let mut f = Fake::default();
            let e = run_loop(&cfg(), 0, p, 0.2, &s, &mut f, &|| false).unwrap_err();
            assert!(e.contains("period"), "{e}");
            assert!(f.finalized && f.requests.is_empty());
        }
    }

    #[test]
    fn stop_during_enter_exec_and_request_time_returns_ok_and_finalizes() {
        let s = store();
        // stop already set: enter_exec ran, nothing else
        let mut f = Fake::default();
        assert_eq!(run_loop(&cfg(), 0, 0.1, 0.2, &s, &mut f, &|| true), Ok(()));
        assert!(f.finalized && f.requests.is_empty());
        // stop cut the grant wait short
        let mut f = Scripted {
            cut_short: true,
            ..Default::default()
        };
        assert_eq!(run(&mut f, &s, 5), Ok(()));
        assert!(f.inner.finalized);
    }

    #[test]
    fn federate_error_ends_with_the_message_and_finalizes() {
        let s = store();
        let mut f = Scripted {
            fail_request: true,
            ..Default::default()
        };
        assert_eq!(run(&mut f, &s, 5), Err("grant failed".into()));
        assert!(f.inner.finalized);
        let mut f = Scripted {
            fail_exec: true,
            ..Default::default()
        };
        assert_eq!(run(&mut f, &s, 5), Err("exec failed".into()));
        assert!(f.inner.finalized);
    }

    #[test]
    fn end_of_time_grant_ends_ok() {
        let s = store();
        let mut f = Fake {
            end_after: Some(3),
            ..Default::default()
        };
        assert_eq!(run(&mut f, &s, usize::MAX), Ok(()));
        assert_eq!(f.requests.len(), 3);
        assert!(f.finalized);
    }

    #[test]
    fn grant_just_under_end_of_time_runs_on() {
        assert_eq!(requests_after(8.9e9).len(), 2);
    }

    #[test]
    fn no_end_time_runs_past_a_million_grants() {
        let s = store();
        let mut f = Fake::default();
        run(&mut f, &s, 1_000_001).unwrap();
        assert_eq!(f.requests.len(), 1_000_001);
    }

    #[test]
    fn a_send_failure_is_an_error() {
        let s = store();
        s.write("t.out.a", Value::Analog(1.0)).unwrap();
        let mut f = Scripted {
            fail_send: true,
            ..Default::default()
        };
        assert_eq!(run(&mut f, &s, 2), Err("send failed".into()));
        assert_eq!(s.queued("t.out.a"), Some(Value::Analog(1.0))); // not acked
        assert!(f.inner.finalized);
    }
}

#[cfg(test)]
mod spawn_tests {
    use super::*;
    use crate::fd::store::Layout;
    use crate::helics::fake::Fake;
    use crate::helics::Cli;
    use std::sync::{Arc, Mutex};
    use tokio_util::sync::CancellationToken;

    fn mp(name: &str, kind: Kind, key: &str) -> MapPoint {
        MapPoint {
            key: key.into(),
            ..super::loop_tests::mp(name, kind)
        }
    }

    /// One subscription `lvl` (key `tank/level`, analog), one command `e0` listing `out.a`.
    fn cfg() -> HelicsCfg {
        HelicsCfg {
            config: PathBuf::new(),
            library: None,
            pace: Pace::Realtime,
            subs: vec![mp("lvl", Kind::Analog, "tank/level")],
            commands: vec![Command {
                endpoint: "e0".into(),
                format: Format::Text,
                points: vec![mp("out.a", Kind::Analog, "")],
            }],
        }
    }

    fn found() -> Found {
        Found {
            subs: vec![
                ("other".into(), Kind::Analog),
                ("tank/level".into(), Kind::Analog),
            ],
            endpoints: vec!["rtu/skip".into(), "rtu/e0".into()],
            period: 0.1,
            rt_lag: 0.2,
            rt_lead: 0.2,
        }
    }

    fn store() -> Store {
        Store::new(Layout {
            points: vec![
                ("lvl".into(), Kind::Analog, None),
                ("out.a".into(), Kind::Analog, Some(0)),
            ],
            external: vec![
                ("t.lvl".into(), "lvl".into()),
                ("t.out.a".into(), "out.a".into()),
            ],
            internal: vec![],
        })
    }

    /// A federate the test can look into while the device thread owns it.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Fake>>);

    impl Federate for Shared {
        fn enter_exec(&mut self) -> Result<(), String> {
            self.0.lock().unwrap().enter_exec()
        }
        fn read(&mut self, i: usize) -> Result<Option<Value>, String> {
            self.0.lock().unwrap().read(i)
        }
        fn publish(&mut self, i: usize, v: Value) -> Result<(), String> {
            self.0.lock().unwrap().publish(i, v)
        }
        fn request_time(&mut self, t: f64) -> Result<Option<f64>, String> {
            std::thread::sleep(Duration::from_millis(1));
            self.0.lock().unwrap().request_time(t)
        }
        fn recv(&mut self, i: usize) -> Result<Option<Vec<u8>>, String> {
            self.0.lock().unwrap().recv(i)
        }
        fn send(&mut self, i: usize, d: &[u8]) -> Result<(), String> {
            self.0.lock().unwrap().send(i, d)
        }
        fn finalize(&mut self) {
            self.0.lock().unwrap().finalize()
        }
    }

    /// A federate whose grant wait ends only when the token is cancelled (a device waiting for a broker).
    struct Waiting(CancellationToken);

    impl Federate for Waiting {
        fn enter_exec(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn read(&mut self, _: usize) -> Result<Option<Value>, String> {
            Ok(None)
        }
        fn publish(&mut self, _: usize, _: Value) -> Result<(), String> {
            Ok(())
        }
        fn request_time(&mut self, _: f64) -> Result<Option<f64>, String> {
            while !self.0.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(None)
        }
        fn recv(&mut self, _: usize) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn send(&mut self, _: usize, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn finalize(&mut self) {}
    }

    /// A federate whose read fails, or panics when `.0`.
    struct Failing(bool);

    impl Federate for Failing {
        fn enter_exec(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn read(&mut self, _: usize) -> Result<Option<Value>, String> {
            assert!(!self.0, "libhelics fell over");
            Err("broker lost".into())
        }
        fn publish(&mut self, _: usize, _: Value) -> Result<(), String> {
            Ok(())
        }
        fn request_time(&mut self, t: f64) -> Result<Option<f64>, String> {
            Ok(Some(t))
        }
        fn recv(&mut self, _: usize) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn send(&mut self, _: usize, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn finalize(&mut self) {}
    }

    fn scratch(tag: &str, body: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ff-fdh-{tag}-{}.json", std::process::id()));
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn flags_override_name_and_broker_through_a_copy() {
        let src = scratch(
            "flags",
            r#"{"name":"rtu","core_init_string":"--loglevel=1"}"#,
        );
        let mut c = cfg();
        c.config = src.clone();
        let flags = Cli {
            name: Some("rtu7".into()),
            broker: Some("tcp://b:23404".into()),
            lib: None,
        };
        let copy = private_config(&c, &flags).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&copy).unwrap()).unwrap();
        assert_eq!(v["name"], "rtu7");
        assert_eq!(
            v["core_init_string"],
            "--loglevel=1 --broker_address=tcp://b:23404"
        );
        assert_ne!(copy, src);
        let none = private_config(&c, &Cli::default()).unwrap();
        assert_eq!(
            std::fs::read_to_string(&none).unwrap(),
            std::fs::read_to_string(&src).unwrap()
        );
        for f in [copy, none, src] {
            std::fs::remove_file(f).unwrap();
        }
    }

    #[test]
    fn a_missing_library_is_a_startup_error() {
        let flags = Cli {
            lib: Some("/nonexistent/libhelics.so".into()),
            ..Cli::default()
        };
        let e = spawn(cfg(), &flags, 0, 100, store(), CancellationToken::new()).unwrap_err();
        assert!(e.starts_with("helics: "), "{e}");
    }

    #[test]
    fn a_wired_device_sends_to_the_federates_own_endpoint_and_reads_its_subscription() {
        let fake = Shared::default();
        fake.0.lock().unwrap().incoming = vec![vec![None, Some(Value::Analog(3.5))]];
        let (s, stop) = (store(), CancellationToken::new());
        s.write("t.out.a", Value::Analog(2.0)).unwrap();
        let h = spawn_with(fake.clone(), found(), cfg(), 0, s.clone(), stop.clone()).unwrap();
        let t = Instant::now();
        while s.queued("t.out.a").is_some() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        stop.cancel();
        assert_eq!(h.join().unwrap(), Ok(()));
        let f = fake.0.lock().unwrap();
        assert_eq!(f.sent[0], (1, b"out.a:2.000000".to_vec())); // endpoint `rtu/e0` is the federate's second
        assert!(f.finalized);
        assert_eq!(s.get("t.lvl"), Some(Value::Analog(3.5))); // subscription `tank/level` is the federate's second
    }

    #[test]
    fn map_key_missing_in_the_json_is_a_startup_error() {
        let go = |c: HelicsCfg, f: Found| {
            let stop = CancellationToken::new();
            let r = spawn_with(Fake::default(), f, c, 0, store(), stop.clone());
            stop.cancel(); // a device that did start ends on its own
            r.err()
        };
        let mut f = found();
        f.subs.remove(1);
        let e = go(cfg(), f).unwrap();
        assert!(
            e.contains("subscribe key") && e.contains("tank/level"),
            "{e}"
        );
        let mut f = found();
        f.subs[1].1 = Kind::Binary;
        let e = go(cfg(), f).unwrap();
        assert!(e.contains("tank/level") && e.contains("Binary"), "{e}");
        let mut f = found();
        f.endpoints.clear();
        let e = go(cfg(), f).unwrap();
        assert!(e.contains("command endpoint") && e.contains("e0"), "{e}");
        // a full name written in the map matches too
        let mut c = cfg();
        c.commands[0].endpoint = "rtu/e0".into();
        c.subs[0].key = "other".into();
        assert!(go(c, found()).is_none());
    }

    #[test]
    fn a_failing_or_panicking_federate_ends_the_device() {
        for panics in [false, true] {
            let stop = CancellationToken::new();
            let h = spawn_with(Failing(panics), found(), cfg(), 0, store(), stop.clone()).unwrap();
            let res = h.join();
            assert!(stop.is_cancelled());
            match panics {
                false => assert_eq!(res.unwrap(), Err("broker lost".into())),
                true => assert!(res.is_err()),
            }
        }
    }

    #[test]
    fn stop_token_ends_a_device_waiting_for_a_grant() {
        let stop = CancellationToken::new();
        let h = spawn_with(
            Waiting(stop.clone()),
            found(),
            cfg(),
            0,
            store(),
            stop.clone(),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(!h.is_finished());
        stop.cancel();
        assert_eq!(h.join().unwrap(), Ok(()));
    }

    #[test]
    fn a_clean_end_does_not_cancel_the_stop_token() {
        let stop = CancellationToken::new();
        let fake = Fake {
            end_after: Some(1),
            ..Fake::default()
        };
        let h = spawn_with(fake, found(), cfg(), 0, store(), stop.clone()).unwrap();
        assert_eq!(h.join().unwrap(), Ok(()));
        assert!(!stop.is_cancelled());
    }
}
