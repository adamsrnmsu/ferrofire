//! What a write did, for the canvas: the blocks that were switched, and the blocks downstream of them that moved.

use super::actions;
use crate::model::diagram::{self, Block, Diagram, Dir, Param};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// How long a ripple is told, in wall time: long enough to look up from the switch.
const SHOW: Duration = Duration::from_secs(8);
/// A smaller difference than this is never a change (solver noise, a line that carries next to nothing).
const FLOOR: f64 = 1e-3;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ripple {
    /// The tags whose value the write changed.
    pub tags: Vec<String>,
    /// The blocks that were switched.
    pub cause: BTreeSet<String>,
    /// The blocks downstream of them whose own values changed since.
    pub effect: BTreeSet<String>,
}

/// A value that tells whether `block` was reached: it changed by more than `share` of its size.
#[derive(Debug, Clone)]
struct Sign {
    block: String,
    port: String,
    share: f64,
}

impl Sign {
    fn new(block: &str, port: String) -> Sign {
        // a voltage or a frequency that moves 1 percent matters; a flow or a level that does is ordinary
        let share = match port.rsplit_once('.').map_or("", |p| p.1) {
            "voltage" | "v" | "hz" => 0.01,
            _ => 0.05,
        };
        Sign {
            block: block.to_string(),
            port,
            share,
        }
    }

    fn moved(&self, before: &BTreeMap<String, f64>, now: &BTreeMap<String, f64>) -> bool {
        let (Some(a), Some(b)) = (before.get(&self.port), now.get(&self.port)) else {
            return false;
        };
        let d = (a - b).abs();
        d > FLOOR && d > self.share * a.abs().max(b.abs())
    }
}

/// How the blocks of a diagram hang together.
pub struct Reach {
    /// block -> the blocks its values reach
    next: HashMap<String, Vec<String>>,
    signs: Vec<Sign>,
    /// the tag of an `input` block -> that block and the devices it drives
    inputs: HashMap<String, Vec<String>>,
    /// bennu device name -> its block
    devices: HashMap<String, String>,
    feeder: Option<String>,
}

fn id_of(end: &str) -> &str {
    end.split_once('.').map_or(end, |e| e.0)
}

/// An angle is measured against a reference that moves by itself, and an age counts up.
fn tells(port: &str) -> bool {
    !(port.contains("angle") || port.starts_with("sync_") || port == "age_ms")
}

impl Reach {
    pub fn new(d: &Diagram) -> Reach {
        let d = &*diagram::enabled(d);
        let ports = actions::ports(d);
        let by_id: HashMap<&str, &Block> = d.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
        let mut r = Reach {
            next: links(d, &ports, &by_id),
            signs: vec![],
            inputs: HashMap::new(),
            devices: diagram::device_blocks(d),
            feeder: (d.blocks.iter().find(|b| b.ty == "feeder")).map(|b| b.id.clone()),
        };
        for b in &d.blocks {
            let outs = ports.get(&b.id).into_iter().flatten();
            let outs = outs.filter(|p| p.dir == Dir::Out && tells(&p.name));
            (r.signs).extend(outs.map(|p| Sign::new(&b.id, format!("{}.{}", b.id, p.name))));
            r.signs.extend(borrowed(d, b, &by_id));
            if let (true, Some(tag)) = (b.ty == "input", diagram::text(b, "tag")) {
                let driven = (d.wires.iter()).filter(|w| id_of(&w.from) == b.id);
                let devices = driven
                    .map(|w| id_of(&w.to))
                    .filter(|id| by_id.get(id).is_some_and(|b| is_device(b)));
                let own = std::iter::once(b.id.as_str()).chain(devices);
                (r.inputs).insert(tag.to_string(), own.map(String::from).collect());
            }
        }
        r
    }

    /// The blocks a tag belongs to: its `input` block and the devices that block drives, else the block it names
    /// (`belt1.fault`), else the block behind its power device, else the feeder.
    fn owners(&self, tag: &str) -> Vec<String> {
        if let Some(own) = self.inputs.get(tag) {
            return own.clone();
        }
        let id = id_of(tag);
        if self.next.contains_key(id) {
            return vec![id.to_string()];
        }
        let device = tag.rsplit_once('.').map_or(tag, |t| t.0);
        let found = self.devices.get(device).or(self.feeder.as_ref());
        found.into_iter().cloned().collect()
    }

    /// The ripple of a write that changed `tags`; `before` holds the output ports as they were.
    pub fn wave(&self, tags: Vec<String>, before: BTreeMap<String, f64>) -> Wave {
        let cause: BTreeSet<String> = tags.iter().flat_map(|t| self.owners(t)).collect();
        let mut seen = cause.clone();
        let mut todo: Vec<String> = cause.iter().cloned().collect();
        while let Some(id) = todo.pop() {
            for n in self.next.get(&id).into_iter().flatten() {
                if seen.insert(n.clone()) {
                    todo.push(n.clone());
                }
            }
        }
        let below = |s: &&Sign| seen.contains(&s.block) && !cause.contains(&s.block);
        Wave {
            signs: self.signs.iter().filter(below).cloned().collect(),
            ripple: Ripple {
                tags,
                cause,
                effect: BTreeSet::new(),
            },
            before,
            at: Instant::now(),
        }
    }
}

/// A block that does something in the plant, not a number on its way there.
fn is_device(b: &Block) -> bool {
    let types = diagram::registry();
    let group = types
        .iter()
        .find(|t| t.name == b.ty)
        .map_or("", |t| t.group);
    !matches!(group, "signal" | "control" | "")
}

/// Every block with the blocks it reaches: along a signal wire, both ways along a pipe or an electrical wire, both ways
/// where a parameter names a block (a breaker and its line), and both ways between the frequency and each unit.
fn links(
    d: &Diagram,
    ports: &BTreeMap<String, Vec<actions::PortInfo>>,
    by_id: &HashMap<&str, &Block>,
) -> HashMap<String, Vec<String>> {
    let mut next: HashMap<String, Vec<String>> =
        by_id.keys().map(|id| (id.to_string(), vec![])).collect();
    let mut link = |a: &str, b: &str, both: bool| {
        next.entry(a.into()).or_default().push(b.into());
        if both {
            next.entry(b.into()).or_default().push(a.into());
        }
    };
    let terminal = |end: &str| {
        let (id, port) = end.split_once('.').unwrap_or((end, ""));
        (ports.get(id).into_iter().flatten()).any(|p| p.name == port && p.dir == Dir::Terminal)
    };
    for w in &d.wires {
        link(id_of(&w.from), id_of(&w.to), terminal(&w.from));
    }
    let frequency = d.blocks.iter().find(|b| b.ty == "system_frequency");
    for b in &d.blocks {
        for p in b.params.values() {
            if let Param::Text(s) = p {
                if by_id.contains_key(s.as_str()) {
                    link(s, &b.id, true);
                }
            }
        }
        if let (Some(f), "generator" | "inverter") = (frequency, b.ty.as_str()) {
            link(&f.id, &b.id, true);
        }
    }
    next
}

/// The signs a block takes from another one: an `output` block shows what is wired to it, and a load is reached when its
/// bus goes dark or comes back.
fn borrowed(d: &Diagram, b: &Block, by_id: &HashMap<&str, &Block>) -> Vec<Sign> {
    let ends = |w: &diagram::Wire| match (id_of(&w.from) == b.id, id_of(&w.to) == b.id) {
        (true, _) => Some(w.to.clone()),
        (_, true) => Some(w.from.clone()),
        _ => None,
    };
    let other = d.wires.iter().filter_map(ends);
    match b.ty.as_str() {
        "output" => other.map(|from| Sign::new(&b.id, from)).collect(),
        "load" => (other.map(|end| id_of(&end).to_string()))
            .filter(|id| by_id.get(id.as_str()).is_some_and(|x| x.ty == "bus"))
            .map(|bus| Sign {
                share: 0.9,
                ..Sign::new(&b.id, format!("{bus}.voltage"))
            })
            .collect(),
        _ => vec![],
    }
}

/// A ripple under way: what is still to be looked at.
pub struct Wave {
    ripple: Ripple,
    signs: Vec<Sign>,
    before: BTreeMap<String, f64>,
    at: Instant,
}

impl Wave {
    /// The ripple with the output ports at `now`; none when its time is over. A block that was reached stays so.
    pub fn tell(&mut self, now: &BTreeMap<String, f64>) -> Option<Ripple> {
        if self.at.elapsed() >= SHOW {
            return None;
        }
        let (hit, rest) =
            (std::mem::take(&mut self.signs).into_iter()).partition(|s| s.moved(&self.before, now));
        self.signs = rest;
        let hit: Vec<Sign> = hit;
        (self.ripple.effect).extend(hit.into_iter().map(|s| s.block));
        Some(self.ripple.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid bus feeds a town over a line with a breaker; a pump of its own hangs off nothing.
    const TOWN: &str = "version: 2
dt: 0.1
blocks:
  - {id: sf, type: system_frequency, params: {f0: 60, base_mva: 100, d: 1}}
  - {id: b1, type: bus, params: {number: 1, type: slack}}
  - {id: b2, type: bus, params: {number: 2, type: pq}}
  - {id: tie, type: line, params: {r: 0.005, x: 0.05}}
  - {id: brk, type: breaker, params: {on: tie}}
  - {id: grid, type: generator, params: {pg: 4, pmax: 100, h_s: 5}}
  - {id: town, type: load, params: {p_mw: 4}}
  - {id: i_tie, type: input, params: {tag: tie.close, kind: binary, default: 1}}
  - {id: o_v, type: output, params: {tag: town.voltage}}
  - {id: one, type: constant, params: {value: 1}}
  - {id: clock, type: integrator, params: {k: 1}}
  - {id: belt1, type: belt, params: {length: 6, max_speed: 2}}
wires:
  - {from: b1.t, to: grid.t}
  - {from: b1.t, to: tie.a}
  - {from: tie.b, to: b2.t}
  - {from: b2.t, to: town.t}
  - {from: i_tie.out, to: brk.closed}
  - {from: b2.voltage, to: o_v.in}
  - {from: one.out, to: clock.in}
  - {from: one.out, to: belt1.run}
";

    fn reach() -> Reach {
        Reach::new(&diagram::parse(TOWN).unwrap())
    }
    fn ports(xs: &[(&str, f64)]) -> BTreeMap<String, f64> {
        xs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }
    fn ids(s: &BTreeSet<String>) -> Vec<&str> {
        s.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_tag_leads_to_the_blocks_it_belongs_to() {
        let r = reach();
        for (tag, want) in [
            ("tie.close", vec!["i_tie", "brk"]),
            ("belt1.fault", vec!["belt1"]),
            ("branch-1_1-2.active", vec!["tie"]),
            ("bus-2.active", vec!["b2"]),
            ("load-1_bus-2.mw", vec!["town"]),
            ("generator-1_bus-1.voltage", vec!["grid"]),
            ("nothing.here", vec![]),
        ] {
            assert_eq!(r.owners(tag), want, "{tag}");
        }
    }

    #[test]
    fn an_open_breaker_reaches_what_went_dark_and_nothing_that_only_runs_on() {
        let before = ports(&[
            ("tie.active", 1.0),
            ("tie.p_from", 4.0),
            ("b1.voltage", 1.0),
            ("b1.angle", 0.0),
            ("b2.voltage", 0.99),
            ("town.p", 4.0),
            ("grid.p", 4.0),
            ("clock.out", 5.0),
            ("belt1.speed", 1.0),
        ]);
        let mut now = before.clone();
        now.extend(ports(&[
            ("tie.active", 0.0),
            ("tie.p_from", 0.0),
            ("b1.voltage", 1.004),
            ("b1.angle", 40.0),
            ("b2.voltage", 0.0),
            ("clock.out", 9.0),
            ("belt1.speed", 0.0),
        ]));
        let mut w = reach().wave(vec!["tie.close".into()], before.clone());
        let r = w.tell(&now).unwrap();
        assert_eq!(ids(&r.cause), ["brk", "i_tie"]);
        // not b1 (0.4 percent, and an angle), nor the clock and the belt, which move but hang off nothing here
        assert_eq!(ids(&r.effect), ["b2", "o_v", "tie", "town"]);
        // a block that was reached stays so when its value is back
        assert_eq!(w.tell(&before).unwrap().effect, r.effect);
        // and the ripple ends
        w.at -= SHOW;
        assert_eq!(w.tell(&now), None);
    }

    #[test]
    fn a_change_has_to_be_big_enough() {
        let s = |port: &str| Sign::new("x", port.into());
        let moved =
            |port: &str, a: f64, b: f64| s(port).moved(&ports(&[(port, a)]), &ports(&[(port, b)]));
        assert!(moved("x.p", 10.0, 9.4) && !moved("x.p", 10.0, 9.6));
        assert!(moved("x.hz", 60.0, 59.1) && !moved("x.hz", 60.0, 59.5));
        assert!(moved("x.voltage", 0.0, 1.0) && !moved("x.voltage", 1.0, 0.995));
        assert!(!moved("x.p", 0.0, 0.0005) && moved("x.p", 0.0, 0.002));
        assert!(!s("x.p").moved(&ports(&[]), &ports(&[("x.p", 1.0)])));
    }
}
