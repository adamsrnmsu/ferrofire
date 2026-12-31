//! The value rules of the range check: values that a Modbus register of a field device cannot carry between the model and a
//! master. The scale is the one of the field device and the write check the one of the provider, not a copy of them.

use super::range::{addr_of, item, serves, Issue, Item, NodeConfig, Polled, RNode, Range as World};
use super::range_poll::{Addr, Server, MODBUS};
use crate::bennu::parse_value;
use crate::fd::offline::{Device, Provider};
use crate::fd::proto::modbus::device::{Range, DEFAULT_RANGE};
use crate::fd::scan;
use crate::model::{Kind, Model, Value, WriteSpec};
use crate::opc::config::Point;
use crate::top::number;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// How many steps of a register a value must have over what it does in the model run.
const STEPS: f64 = 100.0;

// ---- the model run -----------------------------------------------------------------------------------------------

/// Seconds of model time in a run, and the longest that Studio works on it.
const LENGTH: f64 = 600.0;
const WORK: Duration = Duration::from_secs(5);

/// What a write to a tag may be, and who says so: the `model` of the provider, the points of the `device`, or nobody (empty).
pub type Takes = (WriteSpec, &'static str);

/// The provider tags that Studio can send a value to from the node `n`: the outputs of a device, and for a provider those of all
/// its devices. A tag that the model takes no write to is left out. A gateway has none: its tags are not on the provider.
pub fn sendable(r: &World, n: &RNode) -> BTreeMap<String, Takes> {
    let any = WriteSpec {
        kind: Kind::Analog,
        min: f64::NEG_INFINITY,
        max: f64::INFINITY,
        modes: false,
    };
    let devices = (r.nodes.iter())
        .filter(|d| d.role != "opc-gateway" && d.endpoints.rep == n.endpoints.rep)
        .filter_map(|d| Some((&d.host, d.config.as_ref()?)));
    let (mut out, mut mine) = (BTreeMap::new(), BTreeSet::new());
    for (host, c) in devices {
        let mut one: BTreeMap<_, _> = c.outputs.iter().map(|t| (t.clone(), (any, ""))).collect();
        points_take(c, &mut one);
        if n.role == "provider" || *host == n.host {
            mine.extend(one.keys().cloned());
        }
        for (t, takes) in one {
            let had = out.entry(t).or_insert(takes);
            *had = both(*had, takes);
        }
    }
    // the tag is one tag on the provider, so what a device knows of it holds for a value from any other device
    out.retain(|t, _| mine.contains(t));
    let of_provider = |s: &&Shown| {
        let mut nodes = r.nodes.iter();
        nodes.any(|p| p.host == s.provider && p.endpoints.rep == n.endpoints.rep)
    };
    if let Some(s) = r
        .shown
        .as_ref()
        .and_then(|s| s.as_ref().ok())
        .filter(of_provider)
    {
        out.retain(|t, takes| {
            let spec = s.specs.get(t);
            *takes = spec.map_or(*takes, |s| (*s, "model"));
            spec.is_some()
        });
    }
    out
}

/// What two devices that write one tag both let through: 0 or 1 when one of them has an on/off point, else what is in both ranges.
fn both(a: Takes, b: Takes) -> Takes {
    let (a, b) = match b.0.kind == Kind::Binary || a.1.is_empty() {
        true => (b, a),
        false => (a, b),
    };
    if a.0.kind == Kind::Binary {
        return a;
    }
    let (min, max) = (a.0.min.max(b.0.min), a.0.max.min(b.0.max));
    (WriteSpec { min, max, ..a.0 }, a.1)
}

/// What the write points of a device let through: 0 or 1 for an on/off point, else the widest range of its registers.
fn points_take(c: &NodeConfig, out: &mut BTreeMap<String, Takes>) {
    for s in &c.servers {
        for (at, tag) in s.points.iter().filter(|p| p.0 .1) {
            let Some((spec, from)) = c.names.get(tag).and_then(|p| out.get_mut(p)) else {
                continue;
            };
            // the range of a register with none in the file says nothing about the tag
            let given = |r: &&(f64, f64)| **r != (DEFAULT_RANGE.min, DEFAULT_RANGE.max);
            match s.ranges.get(at).filter(given) {
                _ if at.0 == Kind::Binary => (spec.kind, spec.min, spec.max) = (at.0, 0.0, 1.0),
                Some(&(a, b)) if from.is_empty() => (spec.min, spec.max) = (a.min(b), a.max(b)),
                Some(&(a, b)) => {
                    (spec.min, spec.max) = (spec.min.min(a).min(b), spec.max.max(a).max(b))
                }
                None => continue,
            }
            *from = "device";
        }
    }
}

/// What a run of the provider model showed.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The host of the provider.
    provider: String,
    /// What each tag that takes a write takes.
    specs: HashMap<String, WriteSpec>,
    /// The lowest and the highest value of a tag, each with its first time in seconds.
    seen: HashMap<String, [(f64, f64); 2]>,
    /// What is not in the run.
    notes: Vec<Issue>,
}

/// Run `m`, the model of `provider`, from its start with the logic of its field devices and no write of a person.
pub fn run(provider: &str, m: Model, nodes: &[RNode], configs: &BTreeMap<String, String>) -> Shown {
    let mine: Vec<&RNode> = (nodes.iter())
        .filter(|n| n.provider.as_deref() == Some(provider))
        .collect();
    let registers = mine.iter().flat_map(|n| registers(n));
    let tags: BTreeSet<&str> = registers.filter_map(|g| g.point).collect();
    let asked = Provider::of(&m);
    let mut out = Shown {
        provider: provider.into(),
        specs: asked.meta.specs.clone(),
        ..Shown::default()
    };
    if tags.is_empty() {
        return out;
    }
    let mut devices = vec![];
    let logic = |n: &&&RNode| n.config.as_ref().is_some_and(|c| c.control_logic);
    for n in mine.iter().filter(logic) {
        match Device::load(&configs[&n.host], None, m.dt, &asked) {
            Ok(d) => devices.push(d),
            Err(e) => out.notes.push(note(
                Some(&n.host),
                format!("the model run is without the logic of this device: {e}"),
            )),
        }
    }
    if let Some(t) = out.drive(m, &tags, &mut devices, &asked, WORK) {
        let text = format!("the model run stopped at {t:.0} of {LENGTH} s: the model is slow");
        out.notes.push(note(Some(provider), text));
    }
    out
}

impl Shown {
    /// Run the model for `LENGTH`. The time at which it stopped, when that took longer than `work`.
    fn drive(
        &mut self,
        mut m: Model,
        tags: &BTreeSet<&str>,
        devices: &mut [Device],
        asked: &Provider,
        work: Duration,
    ) -> Option<f64> {
        let start = Instant::now();
        for k in 0..(LENGTH / m.dt).round() as usize {
            let t = k as f64 * m.dt;
            if start.elapsed() > work {
                return Some(t);
            }
            m.apply_writes(&asked.take());
            self.see(tags, &m, t);
            let at = start + Duration::from_secs_f64(t);
            for d in devices.iter_mut().filter(|d| k % d.every == 0) {
                d.hear(m.snapshot(), at);
                d.scan(at);
            }
            m.step(m.dt);
        }
        None
    }

    fn see(&mut self, tags: &BTreeSet<&str>, m: &Model, t: f64) {
        for tag in tags {
            let Some(x) = m.get(tag).map(number).filter(|x| x.is_finite()) else {
                continue;
            };
            match self.seen.get_mut(*tag) {
                None => _ = self.seen.insert(tag.to_string(), [(x, t); 2]),
                Some([low, _]) if x < low.0 => *low = (x, t),
                Some([_, high]) if x > high.0 => *high = (x, t),
                Some(_) => {}
            }
        }
    }
}

fn note(host: Option<&str>, msg: String) -> Issue {
    Issue {
        severity: "info",
        host: host.map(String::from),
        msg,
    }
}

/// What the rules could not look at. A range with no register has nothing to look at.
pub fn notes(r: &World) -> Vec<Issue> {
    // phenix writes the config at start, so the directory often has none: only the scenario says that the host has Modbus
    let modbus = |n: &&RNode| n.points.iter().any(|p| p.protocol.starts_with("modbus"));
    let blind = r.nodes.iter().filter(|n| n.config.is_none()).filter(modbus);
    let text = "no config.xml that Studio can read: the Modbus registers are not checked";
    let mut out: Vec<Issue> = blind.map(|n| note(Some(&n.host), text.into())).collect();
    if r.nodes.iter().all(|n| registers(n).is_empty()) {
        return out;
    }
    let why = match &r.shown {
        Some(Ok(s)) => {
            out.extend(s.notes.clone());
            return out;
        }
        Some(Err(e)) => format!("the provider model does not load ({e})"),
        None => "no model file for the provider in the range".into(),
    };
    let text = "yes/no inputs, values outside a register and coarse steps are not checked";
    out.push(note(None, format!("{why}: {text}")));
    out
}

// ---- the registers -----------------------------------------------------------------------------------------------

/// A register of a Modbus server.
struct Reg<'a> {
    host: &'a str,
    config: &'a NodeConfig,
    server: &'a Server,
    at: Addr,
    range: Range,
    /// The tag of the device.
    tag: &'a str,
    /// The tag of the provider: `None` for a tag that stays in the device.
    point: Option<&'a str>,
}

fn registers(n: &RNode) -> Vec<Reg<'_>> {
    let servers = n
        .config
        .iter()
        .flat_map(|c| c.servers.iter().map(move |s| (c, s)));
    servers
        .flat_map(|(config, server)| {
            server.points.iter().filter_map(move |(at, tag)| {
                let &(min, max) = server.ranges.get(at)?;
                Some(Reg {
                    host: &n.host,
                    config,
                    server,
                    at: *at,
                    range: Range { min, max },
                    tag,
                    point: config.names.get(tag).map(String::as_str),
                })
            })
        })
        .collect()
}

/// The counts whose values are around `x`.
pub(crate) fn counts(range: &Range, x: f64) -> [u16; 3] {
    let n = range.scale(x);
    [n, n.saturating_add(1), n.saturating_sub(1)]
}

/// The value of count `raw` as the field device sends it to the provider: with six decimals.
pub(crate) fn sent(range: &Range, raw: u16) -> f64 {
    let text = scan::item("", &Value::Analog(range.unscale(raw)));
    parse_value(text.trim_start_matches(':')).map_or(f64::NAN, number)
}

/// What a master reads when the tag is `x`.
fn read(range: &Range, x: f64) -> f64 {
    sent(range, range.scale(x))
}

/// Whether a master can write exactly `x` to a tag that takes `spec`.
fn takes(range: &Range, spec: &WriteSpec, x: f64) -> bool {
    let mut near = counts(range, x).into_iter().map(|n| sent(range, n));
    near.any(|v| v == x && spec.check("", Value::Analog(v)).is_ok())
}

/// The values around `x` that a master can write instead.
fn nearest(range: &Range, x: f64) -> String {
    let mut near = counts(range, x).map(|n| sent(range, n)).to_vec();
    near.sort_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()));
    near.dedup();
    near.truncate(2);
    let near: Vec<String> = near.iter().map(f64::to_string).collect();
    format!("{} for {x}", near.join(" or "))
}

fn step(range: &Range) -> f64 {
    (range.unscale(1) - range.unscale(0)).abs()
}

impl Reg<'_> {
    /// The provider tag, or the tag of the device when it has none.
    fn name(&self) -> &str {
        self.point.unwrap_or(self.tag)
    }

    /// The register, its range and its file.
    fn shown(&self) -> String {
        let (name, path) = (self.server.name(self.at), &self.config.path);
        format!(
            "{name} ({} to {}) in {path}",
            self.range.min, self.range.max
        )
    }

    fn item(&self, kind: &'static str, severity: &'static str, want: String, got: String) -> Item {
        let want = format!("{want} on {}", self.shown());
        item(kind, severity, self.host, self.name(), &want, &got)
    }

    /// The points of the gateways that read or write this register.
    fn users<'r>(&self, r: &'r World) -> Vec<(&'r Polled, &'r Point)> {
        let on = |p: &&Polled| p.host == self.host && serves(self.server, &p.rtu);
        let here = |p: &&Point| {
            Some(p.read)
                .into_iter()
                .chain(p.write)
                .any(|a| addr_of(a) == self.at)
        };
        (r.polled.iter().filter(on))
            .flat_map(|p| p.rtu.points.iter().filter(here).map(move |x| (p, x)))
            .collect()
    }

    /// The other points of the device that carry the same tag in the same direction: one of another protocol, a coil, or a
    /// register with a range that `can`.
    fn others(&self, can: impl Fn(&Range) -> bool) -> Vec<String> {
        let mut out = vec![];
        for s in &self.config.servers {
            let same = |(at, tag): &&(Addr, String)| {
                at.1 == self.at.1 && self.config.names.get(tag).map(String::as_str) == self.point
            };
            let carries = |at: &Addr| match s.ranges.get(at) {
                Some(&(min, max)) => can(&Range { min, max }),
                None => s.element != MODBUS || at.0 == Kind::Binary,
            };
            let good = s.points.iter().filter(same).filter(|p| carries(&p.0));
            out.extend(good.map(|p| format!("{} {}", s.element, s.name(p.0))));
        }
        out
    }

    /// The problem that this register cannot carry a value. It is an error when a gateway uses the register, or when the device
    /// has no point that can. Else a master can use that point, and it is a warning.
    fn cannot(
        &self,
        (kind, r): (&'static str, &World),
        want: String,
        got: String,
        can: impl Fn(&Range) -> bool,
    ) -> Item {
        let others = self.others(can);
        let severity = match others.is_empty() || !self.users(r).is_empty() {
            true => "error",
            false => "warn",
        };
        let hint = match others.is_empty() {
            true => String::new(),
            false => format!("; {} can do it", others.join(" and ")),
        };
        self.item(kind, severity, want, got + &hint)
    }

    /// A yes/no input whose register has no count for exactly 0 or exactly 1: the provider refuses every other value.
    fn yes_no(&self, r: &World, s: &Shown) -> Option<Item> {
        let spec = s.specs.get(self.point?)?;
        if spec.kind != Kind::Binary || !self.at.1 {
            return None;
        }
        let cannot = [0.0, 1.0]
            .into_iter()
            .filter(|x| !takes(&self.range, spec, *x));
        let got: Vec<String> = cannot.map(|x| nearest(&self.range, x)).collect();
        if got.is_empty() {
            return None;
        }
        let can = |o: &Range| [0.0, 1.0].iter().all(|x| takes(o, spec, *x));
        let kind = ("yes_no_value", r);
        Some(self.cannot(kind, "exactly 0 and 1".into(), got.join(", "), can))
    }

    /// A value of the model run that the register does not reach.
    fn outside(&self, r: &World, s: &Shown) -> Option<Item> {
        let ends = s.seen.get(self.point?)?;
        let off = |range: &Range, x: f64| (read(range, x) - x).abs();
        let far = |range: &Range, x: f64| off(range, x) > step(range) + 1e-6;
        let worst = (ends.iter().filter(|e| far(&self.range, e.0)))
            .max_by(|a, b| off(&self.range, a.0).total_cmp(&off(&self.range, b.0)))?;
        let (x, t) = *worst;
        let got = format!(
            "{x} at {t:.0} s of the model run, which reads as {}",
            read(&self.range, x)
        );
        let can = |o: &Range| ends.iter().all(|e| !far(o, e.0));
        Some(self.cannot(
            ("outside_register", r),
            "a value in the range".into(),
            got,
            can,
        ))
    }

    /// A step that is large beside what the tag does in the model run.
    fn coarse(&self, s: &Shown) -> Option<Item> {
        let [(low, _), (high, _)] = s.seen.get(self.point?)?;
        let (span, step) = (high - low, step(&self.range));
        let steps = span / step;
        (span > 0.0 && steps < STEPS).then(|| {
            let want =
                format!("{STEPS} steps or more for the values {low} to {high} of the model run");
            let got = format!("{steps:.0} steps of {step:.6}");
            self.item("coarse_step", "warn", want, got)
        })
    }

    /// A zero that a master reads as another value.
    fn zero(&self) -> Option<Item> {
        let x = read(&self.range, 0.0);
        let inside = self.range.min * self.range.max <= 0.0;
        (inside && x != 0.0).then(|| {
            self.item(
                "zero_value",
                "warn",
                "0 to read back as 0".into(),
                x.to_string(),
            )
        })
    }

    /// The gateway points whose scale is not the range of the register.
    fn scales(&self, r: &World) -> Vec<Item> {
        let own = (self.range.min, self.range.max);
        (self.users(r).into_iter().filter(|u| u.0.rtu.scale != own))
            .map(|(p, x)| {
                let gateway = r.nodes.iter().find(|n| n.host == p.gateway);
                let file = gateway
                    .and_then(|n| n.config.as_ref())
                    .map_or("", |c| &c.path);
                let (min, max) = p.rtu.scale;
                let got = format!("{min} to {max} for {} in {file}", x.node);
                self.item("gateway_scale", "error", "the same scale".into(), got)
            })
            .collect()
    }
}

/// What the value rules find in `r`: at most one problem of a register with its values, one for its zero, and one for each
/// gateway point with another scale.
pub fn values(r: &World) -> Vec<Item> {
    let shown = r.shown.as_ref().and_then(|s| s.as_ref().ok());
    let mut out = vec![];
    for n in &r.nodes {
        let s = shown.filter(|s| n.provider.as_deref() == Some(&s.provider));
        for g in registers(n) {
            out.extend(s.and_then(|s| {
                (g.yes_no(r, s))
                    .or_else(|| g.outside(r, s))
                    .or_else(|| g.coarse(s))
            }));
            out.extend(g.scales(r));
            out.extend(g.zero());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_model_ends_the_run_early() {
        let yaml = "version: 1\ndt: 0.1\nstates:\n  x: {ode: '1', init: 0}\noutputs:\n  x: {type: analog}\n";
        let run = |work| {
            let mut s = Shown::default();
            let m = Model::load(yaml).unwrap();
            let asked = Provider::of(&m);
            let end = s.drive(m, &["x"].into(), &mut [], &asked, work);
            // nothing is seen when the time is up before the first tick
            (end, s.seen.get("x").map_or(0.0, |x| x[1].0))
        };
        let (end, high) = run(WORK);
        assert_eq!(end, None);
        assert!((high - 599.9).abs() < 1e-6, "{high}");
        let (end, high) = run(Duration::from_nanos(1));
        assert!(
            end.is_some_and(|t| t < LENGTH) && high < 599.0,
            "{end:?} {high}"
        );
    }
}
