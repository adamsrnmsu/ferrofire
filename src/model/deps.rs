//! Which published tags a write can reach, from the compiled expression graph. It over-approximates: a tag it leaves
//! out cannot depend on the written one.

use super::*;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug)]
pub struct Deps {
    /// Slot of each published tag, and of each tag a write can set.
    published: HashMap<String, usize>,
    written: HashMap<String, usize>,
    /// For each slot, the slots that read it. After the value slots, one slot stands for each
    /// solve (power, pipe network).
    next: Vec<Vec<usize>>,
}

impl Deps {
    /// Keep the tags of `seen` that depend on a write to `written`. False, with `seen` as it was, when the model cannot
    /// say: it does not take that write, or it lacks a tag of `seen` (it is not the model the provider runs).
    pub fn narrow(&self, written: &str, seen: &mut BTreeMap<String, f64>) -> bool {
        let Some(&from) = self.written.get(written) else {
            return false;
        };
        if !seen.keys().all(|t| self.published.contains_key(t)) {
            return false;
        }
        let (mut hit, mut todo) = (HashSet::from([from]), vec![from]);
        while let Some(s) = todo.pop() {
            todo.extend(self.next[s].iter().filter(|&&n| hit.insert(n)));
        }
        seen.retain(|t, _| hit.contains(&self.published[t]));
        true
    }
}

/// The slots `nodes` read.
fn reads<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Vec<usize> {
    let mut v = vec![];
    nodes.into_iter().for_each(|n| n.vars(&mut v));
    v
}

impl Model {
    pub fn deps(&self) -> Deps {
        let mut next = vec![vec![]; self.v.len()];
        for (to, from) in self.reads_of() {
            for f in from {
                next[f].push(to);
            }
        }
        // a solve couples all it reads with all it writes: one extra slot between them
        for (from, to) in [
            self.power_solve(),
            self.water.as_ref().map(water::Rt::slots),
        ]
        .into_iter()
        .flatten()
        {
            let hub = next.len();
            for f in from {
                next[f].push(hub);
            }
            next.push(to);
        }
        let written = (self.inputs.keys().map(String::as_str))
            .chain(self.tags().map(|t| t.0))
            // HELICS peers can turn a published tag into a subscribed input: no graph of this model shows that
            .filter(|t| self.helics.is_none() && self.writable(t))
            .filter_map(|t| Some((t.to_string(), self.write_slot(t)?)))
            .collect();
        Deps {
            published: (self.published.iter())
                .map(|(n, _, s)| (n.clone(), *s))
                .collect(),
            written,
            next,
        }
    }

    fn write_slot(&self, tag: &str) -> Option<usize> {
        if let Some(i) = self.inputs.get(tag) {
            return Some(i.slot);
        }
        let p = self.power.as_ref()?;
        Some(p.slots[p.pw.tag_index(tag)?])
    }

    /// (slot, the slots its next value is computed from) of everything `step` computes.
    fn reads_of(&self) -> Vec<(usize, Vec<usize>)> {
        let mut r: Vec<(usize, Vec<usize>)> = vec![];
        r.extend(self.eval_order.iter().map(|(s, f)| (*s, reads([f.node()]))));
        r.extend(self.odes.iter().map(|o| (o.slot, reads([&o.f]))));
        r.extend((self.towards.iter()).map(|t| (t.slot, reads([&t.target, &t.rate]))));
        r.extend((self.resets.iter()).map(|(s, when, to)| (*s, reads([when, to]))));
        r.extend(self.motion_reads());
        r
    }

    /// Bodies, transport lines and hardware: a device may answer what was written to it.
    fn motion_reads(&self) -> Vec<(usize, Vec<usize>)> {
        let mut r = vec![];
        for b in &self.bodies {
            let mut from = reads(
                [&b.speed]
                    .into_iter()
                    .chain(b.barriers.iter().map(|x| &x.1)),
            );
            from.push(b.dir);
            r.push((b.x, from));
            r.push((b.dir, vec![b.x]));
        }
        for l in &self.lines {
            let mut from = reads([&l.put]);
            from.push(l.coord);
            r.extend(l.slots.iter().map(|&s| (s, from.clone())));
        }
        // one plant can sit behind several devices: every answer may depend on every device's outputs
        let outs: Vec<usize> = self.hardware.iter().flat_map(|h| h.outs.clone()).collect();
        for h in &self.hardware {
            let ins = h.ins.iter().chain([&h.ok, &h.age]);
            r.extend(ins.map(|&s| (s, outs.clone())));
        }
        r
    }

    /// The slots the power solve reads (every power value, the drives and the unit angles) and the slots it writes.
    fn power_solve(&self) -> Option<(Vec<usize>, Vec<usize>)> {
        let p = self.power.as_ref()?;
        let mut from = reads(p.drive.iter().map(|d| &d.1));
        from.extend(&p.slots);
        from.extend(self.island_angles.iter().map(|a| a.1));
        Some((
            from,
            p.slots.iter().chain(&p.island_slots).copied().collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The published tags a write to `tag` reaches, or None when the model cannot say.
    fn reach(yaml: &str, tag: &str) -> Option<Vec<String>> {
        let d = Model::load(yaml).unwrap().deps();
        let mut all = d.published.keys().map(|t| (t.clone(), 0.0)).collect();
        d.narrow(tag, &mut all).then(|| all.into_keys().collect())
    }

    #[test]
    fn states_bodies_and_lines_carry_a_write_on() {
        let y = "version: 1\ndt: 0.1\ninputs:\n  u: {type: analog}\n  r: {type: analog}\n  o: {type: analog}\nstates:\n  s: {ode: u, init: 0}\n  t: {toward: {target: s, rate: 1}, init: 0}\n  q: {toward: {target: 0, rate: r}, init: 1}\n  belt: {ode: s, init: 0}\nbodies:\n  cart: {speed: t, init: {x: 0, dir: 1}}\n  gate: {speed: 1, init: {x: 0, dir: 1}, barriers: [{at: 5, open: u}]}\nlines:\n  l: {coord: belt, length: 1, put: o}\noutputs:\n  u: {type: analog}\n  s: {type: analog}\n  t: {type: analog}\n  q: {type: analog}\n  o: {type: analog}\n  cx: {type: analog, expr: cart.x}\n  cd: {type: analog, expr: cart.dir}\n  gx: {type: analog, expr: gate.x}\n  n: {type: analog, expr: l.out}\n";
        assert_eq!(
            reach(y, "u").unwrap(),
            ["cd", "cx", "gx", "n", "s", "t", "u"]
        );
        assert_eq!(reach(y, "r").unwrap(), ["q"]);
        assert_eq!(reach(y, "o").unwrap(), ["n", "o"]);
        assert_eq!(reach(y, "s"), None, "not a tag a write can set");
    }

    #[test]
    fn a_tag_the_model_lacks_means_it_cannot_say() {
        let y =
            "version: 1\ndt: 0.1\ninputs:\n  u: {type: analog}\noutputs:\n  u: {type: analog}\n";
        let d = Model::load(y).unwrap().deps();
        let mut seen = BTreeMap::from([("u".to_string(), 0.0), ("zz".to_string(), 0.0)]);
        assert!(!d.narrow("u", &mut seen));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn resets_and_hardware_answers_depend_on_what_they_read() {
        let y = "version: 2\ndt: 0.1\nprograms:\n  p:\n    vars:\n      - {name: go, address: '%IX0.0', type: BOOL}\n      - {name: m, address: '%QX0.0', type: BOOL}\n    rungs:\n      - - {contact: go}\n        - {timer: TON, instance: t1, preset_ms: 100}\n        - {coil: m}\nblocks:\n  - {id: plc1, type: plc, params: {program: p, scan: 1}}\n  - {id: i, type: input, params: {tag: go, kind: binary, default: 0}}\n  - {id: other, type: input, params: {tag: other}}\n  - {id: om, type: output, params: {tag: motor, kind: binary}}\n  - {id: oo, type: output, params: {tag: kept}}\nwires:\n  - {from: i.out, to: plc1.go}\n  - {from: plc1.m, to: om.in}\n  - {from: other.out, to: oo.in}\n";
        assert_eq!(reach(y, "go").unwrap(), ["motor"]);
        assert_eq!(reach(y, "other").unwrap(), ["kept"]);
        let y = "version: 1\ndt: 0.1\ninputs:\n  u: {type: analog}\n  o: {type: analog}\noutputs:\n  back: {type: analog, expr: dev.pv}\n  up: {type: analog, expr: dev.ok}\n  o: {type: analog}\nhardware:\n  - name: dev\n    endpoint: tcp://127.0.0.1:502\n    points:\n      sp: {address: 0, dir: out, expr: u}\n      pv: {address: 1}\n";
        assert_eq!(reach(y, "u").unwrap(), ["back", "up"]);
        // a sensor declared as its own device may sit on the plant the actuator drives
        let two = y.replace("  o: {type: analog}\nhardware:", "  o: {type: analog}\n  far: {type: analog, expr: sense.pv}\nhardware:\n  - {name: sense, endpoint: \"tcp://127.0.0.1:503\", points: {pv: {address: 1}}}");
        assert_eq!(reach(&two, "u").unwrap(), ["back", "far", "up"]);
        assert_eq!(reach(y, "o").unwrap(), ["o"]);
    }

    #[cfg(feature = "helics")]
    #[test]
    fn a_helics_model_cannot_say() {
        let y = "version: 1\ndt: 0.1\ninputs:\n  u: {type: analog}\noutputs:\n  u: {type: analog}\nhelics:\n  publish:\n    - {key: k, tag: u}\n";
        assert_eq!(reach(y, "u"), None);
    }

    #[test]
    fn one_power_solve_couples_drives_and_power_tags() {
        let y = include_str!("../../tests/fixtures/range/ffarm64/injects/model.yaml");
        let pump = reach(y, "pump.control").unwrap();
        for t in ["pump.flow", "storagetank.tank_level", "bus-3.voltage"] {
            assert!(pump.iter().any(|x| x == t), "{t} in {pump:?}");
        }
        assert!(!pump.iter().any(|x| x == "valve.open"), "{pump:?}");
        // the valve drains the tank; nothing carries that back to the pump or the grid
        let valve = reach(y, "valve.open").unwrap();
        assert!(valve.iter().any(|x| x == "storagetank.tank_level"));
        for t in ["pump.flow", "bus-3.voltage"] {
            assert!(!valve.iter().any(|x| x == t), "{t} in {valve:?}");
        }
        // a breaker is a power tag: the solve carries it to the bus, and the bus voltage trips the pump
        let breaker = reach(y, "branch-1_2-3.active").unwrap();
        assert!(breaker.iter().any(|x| x == "pump.flow"), "{breaker:?}");
    }

    #[test]
    fn one_pipe_solve_couples_heads_and_flows() {
        // up -> pump -> j -> p -> t, and v from t to low; u (the demand) and the tank level feed the solve too
        let link = "shutoff_head: 40, rated_head: 30, rated_flow: 0.1";
        let y = format!("version: 2\ndt: 0.1\nblocks:\n  - {{id: up, type: reservoir, params: {{head: 5}}}}\n  - {{id: low, type: reservoir, params: {{head: 0}}}}\n  - {{id: j, type: junction, params: {{}}}}\n  - {{id: t, type: tank, params: {{area: 10, depth: 50, init: 5}}}}\n  - {{id: p, type: pipe, params: {{length: 100, diameter: 0.3, c: 120}}}}\n  - {{id: pu, type: pump, params: {{{link}}}}}\n  - {{id: v, type: valve, params: {{cv: 0.1, init: 1}}}}\n  - {{id: speed, type: input, params: {{tag: speed, default: 1}}}}\n  - {{id: cmd, type: input, params: {{tag: cmd, default: 1}}}}\n  - {{id: use, type: input, params: {{tag: use, default: 0}}}}\n  - {{id: other, type: input, params: {{tag: other}}}}\n  - {{id: o1, type: output, params: {{tag: head}}}}\n  - {{id: o2, type: output, params: {{tag: level}}}}\n  - {{id: o3, type: output, params: {{tag: out}}}}\n  - {{id: o4, type: output, params: {{tag: kept}}}}\nwires:\n  - {{from: pu.a, to: up.w}}\n  - {{from: pu.b, to: j.w}}\n  - {{from: p.a, to: j.w}}\n  - {{from: p.b, to: t.w}}\n  - {{from: v.a, to: t.w}}\n  - {{from: v.b, to: low.w}}\n  - {{from: speed.out, to: pu.speed}}\n  - {{from: cmd.out, to: v.cmd}}\n  - {{from: use.out, to: j.demand}}\n  - {{from: j.head, to: o1.in}}\n  - {{from: t.level, to: o2.in}}\n  - {{from: v.flow, to: o3.in}}\n  - {{from: other.out, to: o4.in}}\n");
        for tag in ["speed", "cmd", "use"] {
            assert_eq!(reach(&y, tag).unwrap(), ["head", "level", "out"], "{tag}");
        }
        assert_eq!(reach(&y, "other").unwrap(), ["kept"]);
    }

    #[test]
    fn a_unit_angle_goes_into_the_power_solve() {
        let y = "version: 1\ndt: 0.1\nparams: {k: 1}\ninputs:\n  u: {type: analog}\nstates:\n  angle: {ode: u, init: 0}\npower:\n  tags: pypower\n  inline:\n    baseMVA: 100\n    buses: [{id: 1, type: slack, vm: 1.0, base_kv: 13.8}]\n    branches: []\n    gens: [{bus: 1, pg: 0, qg: 0, vg: 1.0, qmax: 50, qmin: -50, pmax: 50, pmin: 0}]\n";
        let mut m = Model::load(y).unwrap();
        let tied = |m: &Model| {
            let d = m.deps();
            let mut bus = BTreeMap::from([("bus-1.voltage".to_string(), 0.0)]);
            assert!(d.narrow("u", &mut bus));
            !bus.is_empty()
        };
        assert!(!tied(&m));
        m.island_angles.push((0, m.names["angle"]));
        assert!(tied(&m));
    }
}
