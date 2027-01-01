//! The feeder's tags in pybennu's OpenDSS scheme: `<class>_<opendss name>.<field>` with the classes `bus_ branch_ load_
//! shunt_ transformer_`, every `_p1 _p2 _p3 _pn` slot present (0 where absent) and pybennu's own quirks kept (the
//! README beside the exporter lists them), so the values match what pybennu publishes. The nine string fields are not tags.
//! Bus voltages are per unit of the bus base, element voltages in V, currents in A, powers in kW and kvar, angles in degrees.

use super::control::{Cap, Reg, TapAt};
use super::file::{
    find, monitored, terminals, CapControl, Class, Element, FeederFile, LoadPiece, RegControl,
};
use super::report::{ElemInfo, ElemRole, FeederInfo, FeederSnapshot, NodeInfo, RANGE_A};
use super::solve::{load_current, Network, CONTROL_ITER_CAP, CONTROL_TOL};
use crate::model::Kind;
use crate::power::{Cost, Grid, Snap};
use num_complex::Complex64 as C;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

const QUANT: [&str; 6] = [
    "voltage_mag",
    "voltage_ang",
    "current_mag",
    "current_ang",
    "real_power",
    "reactive_power",
];
const PHASES: [&str; 4] = ["p1", "p2", "p3", "pn"];

struct Tag {
    name: String,
    kind: Kind,
}

/// Where a load's tags and conductors are: one conductor per distinct node of its pieces (ground is `pn`).
struct LoadItem {
    base: usize,
    pieces: Vec<Piece>,
    nodes: Vec<isize>,
    phase: Vec<u8>,
}

struct Piece {
    idx: usize,
    spec: LoadPiece,
    ca: usize,
    cb: usize,
}

/// A line, capacitor or transformer: conductors terminal-major, as in the file.
struct ElemItem {
    e: usize,
    class: Class,
    base: usize,
    nterm: usize,
    q0: usize,
    len: usize,
    nodes: Vec<isize>,
    phase: Vec<u8>,
    yprim: Vec<C>,
    /// Trailing tags that are not quantities: a switch line's `active_p1` to `active_p3`.
    extra: usize,
}

struct BusItem {
    base: usize,
    nodes: Vec<usize>,
    base_v: f64,
}

enum Item {
    Bus(BusItem),
    Load(LoadItem),
    Line(ElemItem),
    Shunt(ElemItem),
    Xfmr(ElemItem),
}

/// Field offsets: where the first quantity sits in each class's tag block (the static fields come before it).
const LOAD_Q: usize = 1;
const SHUNT_Q: usize = 2;
const LINE_Q: usize = 4;
const XFMR_Q: usize = 17;
const XFMR_POWER: usize = XFMR_Q + 4 * 12;

/// What a write to a tag does.
enum Write {
    /// `active` of an element (an index into the file's elements).
    Elem(usize),
    /// `active` of a load: its pieces (indices into the file's loads).
    Load(Vec<usize>),
    /// `active_p<k>` of a switch line: element and OpenDSS node number.
    Phase(usize, usize),
    /// `tap_setting_wdg<w>` of a regulator's controlled winding.
    Tap(Tap),
    /// `auto` of a control (an index into the feeder's controls).
    Auto(usize),
}

/// A regulator's tap range as the file has it: writes snap to `base + k * step` and must lie in `[min, max]`.
#[derive(Clone, Copy)]
struct Tap {
    reg: usize,
    base: f64,
    min: f64,
    max: f64,
    step: f64,
}

/// One control: the tag it drives (a tap setting or a capacitor's `active`) and its `auto` tag.
struct Control {
    device: usize,
    auto: usize,
    law: Law,
}

enum Law {
    /// `item` is the transformer, `reg` the network's regulator.
    Tap { law: Reg, item: usize, reg: usize },
    /// `item` is the monitored line or transformer, `e` the capacitor.
    Cap { law: Cap, item: usize, e: usize },
}

impl Law {
    fn due(&self, now: f64) -> bool {
        match self {
            Law::Tap { law, .. } => law.due(now),
            Law::Cap { law, .. } => law.due(now),
        }
    }

    fn reset(&mut self) {
        match self {
            Law::Tap { law, .. } => law.reset(),
            Law::Cap { law, .. } => law.reset(),
        }
    }
}

pub struct Feeder {
    pub net: Network,
    writes: HashMap<usize, Write>,
    tags: Vec<Tag>,
    by_name: HashMap<String, usize>,
    values: Vec<f64>,
    items: Vec<Item>,
    controls: Vec<Control>,
    /// The time of the present solve, in seconds: the controls' timers run on it.
    clock: f64,
    /// The last `advance` found a timer due: the next `solve` acts on it.
    due: bool,
    iters: usize,
    /// The last refactor failed (logged once per failure run, not once per tick).
    failing: bool,
    /// What a snapshot's numbers are called, built once.
    info: Arc<FeederInfo>,
    /// The voltage range a report judges by, per unit.
    pub vlim: (f64, f64),
}

fn names(parts: &[&str], per: impl Iterator<Item = String>) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).chain(per).collect()
}

fn one_terminal_names(extra: &[&str]) -> Vec<String> {
    let mut head = vec!["active"];
    head.extend(extra);
    names(
        &head,
        PHASES
            .iter()
            .flat_map(|k| QUANT.iter().map(move |q| format!("{q}_{k}"))),
    )
}

/// A switch line also has `active_p1` to `active_p3` (not in pybennu's scheme), after the quantities.
fn line_names(switch: bool) -> Vec<String> {
    let mut out = names(
        &["active", "resistance", "reactance", "charging"],
        PHASES.iter().flat_map(|k| {
            ["src", "dst"]
                .iter()
                .flat_map(move |s| QUANT.iter().map(move |q| format!("{q}_{s}_{k}")))
        }),
    );
    if switch {
        out.extend((1..=3).map(|k| format!("active_p{k}")));
    }
    out
}

fn xfmr_names() -> Vec<String> {
    let mut head: Vec<String> = [
        "active",
        "num_windings",
        "tap_setting_wdg1",
        "tap_setting_wdg2",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    for w in [1, 2] {
        for n in ["kva_rating", "num_taps", "min_tap", "max_tap"] {
            head.push(format!("{n}_wdg{w}"));
        }
    }
    head.extend((1..=3).map(|w| format!("wdg{w}_resistance")));
    head.extend(["reactance_wdg1_wdg3", "reactance_wdg2_wdg3"].map(String::from));
    for k in PHASES {
        for w in 1..=3 {
            head.extend(QUANT[..4].iter().map(|q| format!("{q}_wdg{w}_{k}")));
        }
    }
    for k in PHASES {
        head.extend(QUANT[4..].iter().map(|q| format!("{q}_{k}")));
    }
    head
}

/// The phase nodes (node number 1 to 3) of every bus, in bus order. The tag is the bus's by position, as `derive_bus`.
fn node_infos(f: &FeederFile) -> Vec<NodeInfo> {
    let mut out = vec![];
    for b in &f.buses {
        for (k, (&index, &p)) in b.nodes.iter().zip(&b.phases).enumerate() {
            if (1..=3).contains(&p) {
                out.push(NodeInfo {
                    node: format!("bus_{}.{p}", b.name),
                    // Decision 2: the node's own node_kv base; the bus tag takes the first node's base
                    tag: (k < 3).then(|| format!("bus_{}.voltage_mag_p{}", b.name, k + 1)),
                    index,
                    kv: f.node_kv[index],
                });
            }
        }
    }
    out
}

fn bus_names() -> Vec<String> {
    (1..=3)
        .flat_map(|k| ["mag", "ang"].map(|q| format!("voltage_{q}_p{k}")))
        .collect()
}

fn tap_at(write: &Write, tap: f64, reg: usize) -> TapAt {
    let Write::Tap(t) = write else {
        unreachable!("regulator {reg} is driven through its tap tag");
    };
    TapAt {
        tap,
        min: t.min,
        max: t.max,
        step: t.step,
    }
}

/// Ground, or a node no source reaches.
fn dead(net: &Network, node: isize) -> bool {
    usize::try_from(node).is_ok_and(|n| net.dead()[n])
}

/// Show a regulator its winding's voltage on the `ptratio` base: its `ptphase` conductor to its last (the neutral). On
/// a dead section it holds its tap and drops its timer.
fn sample_tap(net: &Network, x: &ElemItem, law: &mut Reg, at_tap: TapAt, now: f64) {
    let nc = x.nodes.len() / x.nterm;
    let first = (usize::from(law.cfg.winding) - 1) * nc;
    let (a, n) = (
        x.nodes[first + law.cfg.ptphase - 1],
        x.nodes[first + nc - 1],
    );
    if dead(net, a) {
        return law.reset();
    }
    let v = net.voltages();
    law.sample((at(v, a) - at(v, n)).norm() / law.cfg.ptratio, at_tap, now);
}

/// Show a capacitor's control the monitored terminal: its `ptphase` voltage to ground and the kvar into the terminal.
/// On a dead section it holds.
fn sample_cap(net: &Network, x: &ElemItem, law: &mut Cap, e: usize, now: f64) {
    let nc = x.nodes.len() / x.nterm;
    let first = (law.cfg.terminal - 1) * nc;
    let sense = first + law.cfg.ptphase - 1;
    if dead(net, x.nodes[sense]) {
        return law.reset();
    }
    let (mut vc, mut ic) = (vec![], vec![]);
    element_currents(net, net.voltages(), x, &mut vc, &mut ic);
    let kvar: f64 = (first..first + nc).map(|k| quant(vc[k], ic[k])[5]).sum();
    let volts = vc[sense].norm() / law.cfg.ptratio;
    law.sample(volts, kvar, net.element_on(e), now);
}

/// The `p1 p2 p3 pn` slot of an OpenDSS node number; other numbers have no tag.
fn slot(node: u8) -> Option<usize> {
    match node {
        1..=3 => Some(usize::from(node) - 1),
        0 => Some(3),
        _ => None,
    }
}

/// Voltage and current magnitude and angle, then the conductor's power in kW and kvar.
fn quant(v: C, i: C) -> [f64; 6] {
    let s = v * i.conj() / 1e3;
    [
        v.norm(),
        v.arg().to_degrees(),
        i.norm(),
        i.arg().to_degrees(),
        s.re,
        s.im,
    ]
}

fn at(v: &[C], i: isize) -> C {
    usize::try_from(i).map_or(C::new(0.0, 0.0), |i| v[i])
}

/// The node number of a node name (`BUS.2` is 2); ground is 0.
fn node_number(f: &FeederFile, load: &str, i: isize) -> Result<u8, String> {
    let Ok(i) = usize::try_from(i) else {
        return Ok(0);
    };
    f.nodes[i]
        .rsplit('.')
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| {
            format!(
                "feeder {}: load {load} sits on node {:?}, which has no node number",
                f.name, f.nodes[i]
            )
        })
}

fn elem_item(
    f: &FeederFile,
    el: &Element,
    e: usize,
    base: usize,
    len: usize,
) -> Result<ElemItem, String> {
    let q0 = match el.class {
        Class::Line => LINE_Q,
        Class::Capacitor => SHUNT_Q,
        _ => XFMR_Q,
    };
    Ok(ElemItem {
        e,
        class: el.class,
        base,
        nterm: terminals(f, el)?,
        q0,
        len,
        extra: if el.switch { 3 } else { 0 },
        nodes: el.nodes.clone(),
        phase: el.phase.clone(),
        yprim: el.yprim.iter().map(|p| C::new(p[0], p[1])).collect(),
    })
}

/// A regulator's taps snap to its step and are written on winding 1 or 2, the two that have a tap tag.
fn check_regulators(f: &FeederFile) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for r in &f.regulators {
        let bad = |why: String| format!("feeder {}: regulator on {}: {why}", f.name, r.transformer);
        if !(r.step > 0.0 && r.step.is_finite()) {
            return Err(bad(format!("step {} must be positive", r.step)));
        }
        if !(1..=2).contains(&r.winding) {
            return Err(bad(format!("winding {} has no tap tag", r.winding)));
        }
        check_range(r).map_err(bad)?;
        if !seen.insert((&r.transformer, r.winding)) {
            return Err(bad(format!("winding {} is regulated twice", r.winding)));
        }
    }
    Ok(())
}

fn check_range(r: &super::file::Regulator) -> Result<(), String> {
    let ok = |x: f64| x > 0.0 && x.is_finite();
    match ok(r.tap) && ok(r.min) && ok(r.max) && r.min <= r.max {
        true => Ok(()),
        false => Err(format!(
            "tap {} and range [{}, {}] must be positive, finite and ordered",
            r.tap, r.min, r.max
        )),
    }
}

pub(super) fn tag_prefix(class: Class) -> Option<&'static str> {
    match class {
        Class::Line => Some("branch"),
        Class::Capacitor => Some("shunt"),
        Class::Transformer => Some("transformer"),
        Class::Reactor | Class::Vsource => None,
    }
}

/// What an element is; none for the source.
pub(super) fn role(f: &FeederFile, el: &Element) -> Option<ElemRole> {
    let regulator = f.regulators.iter().any(|r| r.transformer == el.name);
    Some(match el.class {
        Class::Line if el.switch => ElemRole::Switch,
        Class::Line => ElemRole::Line,
        Class::Transformer if regulator => ElemRole::Regulator,
        Class::Transformer => ElemRole::Transformer,
        Class::Capacitor => ElemRole::Capacitor,
        Class::Reactor => ElemRole::Reactor,
        Class::Vsource => return None,
    })
}

impl Feeder {
    pub fn new(f: FeederFile) -> Result<Feeder, String> {
        check_regulators(&f)?;
        let net = Network::new(&f)?;
        let mut me = Feeder {
            net,
            writes: HashMap::new(),
            tags: vec![],
            by_name: HashMap::new(),
            values: vec![],
            items: vec![],
            controls: vec![],
            clock: 0.0,
            due: false,
            iters: 0,
            failing: false,
            info: Arc::default(),
            vlim: RANGE_A,
        };
        me.add_buses(&f);
        me.add_loads(&f)?;
        let elements = me.add_elements(&f)?;
        me.add_controls(&f)?;
        me.info = Arc::new(FeederInfo {
            ratings: f.version >= 2,
            nodes: node_infos(&f),
            elements,
        });
        me.by_name = me
            .tags
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.clone(), i))
            .collect();
        Ok(me)
    }

    /// Append one block of tags `prefix.<field>`; returns where it starts. Binary only for `active`.
    fn block(&mut self, prefix: &str, fields: Vec<String>) -> usize {
        let base = self.tags.len();
        self.values.resize(base + fields.len(), 0.0);
        self.tags.extend(fields.into_iter().map(|n| Tag {
            kind: if n.starts_with("active") || n == "auto" {
                Kind::Binary
            } else {
                Kind::Analog
            },
            name: format!("{prefix}.{n}"),
        }));
        base
    }

    fn add_buses(&mut self, f: &FeederFile) {
        for b in &f.buses {
            let base = self.block(&format!("bus_{}", b.name), bus_names());
            let base_v = b.nodes.first().map_or(1.0, |&n| f.node_kv[n] * 1e3);
            self.items.push(Item::Bus(BusItem {
                base,
                nodes: b.nodes.clone(),
                base_v,
            }));
        }
    }

    fn add_loads(&mut self, f: &FeederFile) -> Result<(), String> {
        let mut groups: Vec<(&str, Vec<usize>)> = vec![];
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (i, l) in f.loads.iter().enumerate() {
            let g = *seen.entry(&l.load).or_insert_with(|| {
                groups.push((&l.load, vec![]));
                groups.len() - 1
            });
            groups[g].1.push(i);
        }
        for (name, idx) in groups {
            let mut nodes: Vec<isize> = vec![];
            let mut pos = |n: isize| {
                nodes.iter().position(|&m| m == n).unwrap_or_else(|| {
                    nodes.push(n);
                    nodes.len() - 1
                })
            };
            let pieces: Vec<Piece> = idx
                .iter()
                .map(|&i| {
                    let l = &f.loads[i];
                    Piece {
                        idx: i,
                        spec: l.clone(),
                        ca: pos(l.a),
                        cb: pos(l.b),
                    }
                })
                .collect();
            let base = self.block(&format!("load_{name}"), one_terminal_names(&[]));
            self.writes.insert(base, Write::Load(idx));
            self.items.push(Item::Load(LoadItem {
                base,
                pieces,
                phase: nodes
                    .iter()
                    .map(|&n| node_number(f, name, n))
                    .collect::<Result<_, _>>()?,
                nodes,
            }));
        }
        Ok(())
    }

    fn add_elements(&mut self, f: &FeederFile) -> Result<Vec<ElemInfo>, String> {
        let mut infos = vec![];
        for (e, el) in f.elements.iter().enumerate() {
            let Some(prefix) = tag_prefix(el.class) else {
                continue;
            };
            let fields = match el.class {
                Class::Line => line_names(el.switch),
                Class::Capacitor => one_terminal_names(&["rated_reactive_power"]),
                _ => xfmr_names(),
            };
            let base = self.block(&format!("{prefix}_{}", el.name), fields);
            self.fill_static(base, el);
            self.add_writes(f, el, e, base);
            let item = elem_item(f, el, e, base, self.tags.len() - base)?;
            infos.extend(self.elem_info(f, el, &item));
            let item = match el.class {
                Class::Line => Item::Line(item),
                Class::Capacitor => Item::Shunt(item),
                _ => {
                    self.set_taps(f, el, base);
                    Item::Xfmr(item)
                }
            };
            self.items.push(item);
        }
        Ok(infos)
    }

    /// A line or a transformer as the report sees it. A switch and a regulator are not rated. A disabled element keeps its rating, and
    /// the report gives it no loading while it is off.
    fn elem_info(&self, f: &FeederFile, el: &Element, x: &ElemItem) -> Option<ElemInfo> {
        let q0 = match el.class {
            Class::Line => LINE_Q,
            Class::Transformer => XFMR_Q,
            _ => return None,
        };
        let role = role(f, el)?;
        let rated = matches!(role, ElemRole::Line | ElemRole::Transformer);
        let nc = x.nodes.len() / x.nterm;
        let amps = [1, 2, 3].map(|n| {
            x.phase[..nc].contains(&n).then(|| {
                let i = x.base + q0 + (usize::from(n) - 1) * 12 + 2;
                (i, self.tags[i].name.clone())
            })
        });
        Some(ElemInfo {
            device: format!("{}_{}", tag_prefix(el.class)?, el.name),
            role,
            e: x.e,
            amps,
            norm_amps: el.norm_amps.filter(|_| rated),
            emerg_amps: el.emerg_amps.filter(|_| rated),
        })
    }

    /// The `auto` tags and controls of the file's optional sections, after every other tag. They start in auto.
    fn add_controls(&mut self, f: &FeederFile) -> Result<(), String> {
        if !(f.reg_controls.is_empty() && f.cap_controls.is_empty()) {
            (self.net.tol, self.net.cap) = (CONTROL_TOL, CONTROL_ITER_CAP);
        }
        f.reg_controls
            .iter()
            .try_for_each(|c| self.add_reg_control(f, c))?;
        f.cap_controls
            .iter()
            .try_for_each(|c| self.add_cap_control(f, c))
    }

    fn add_reg_control(&mut self, f: &FeederFile, c: &RegControl) -> Result<(), String> {
        let e = find(f, Class::Transformer, &c.transformer);
        let reg = (f.regulators.iter())
            .position(|r| r.transformer == c.transformer && r.winding == c.winding)
            .ok_or_else(|| format!("feeder {}: no regulator {}", f.name, c.transformer))?;
        let law = Law::Tap {
            law: Reg::new(c.clone()),
            item: self.item_of(f, &c.transformer, e)?,
            reg,
        };
        let tag = format!("transformer_{}.tap_setting_wdg{}", c.transformer, c.winding);
        self.add_control(&format!("transformer_{}", c.transformer), &tag, law)
    }

    fn add_cap_control(&mut self, f: &FeederFile, c: &CapControl) -> Result<(), String> {
        let law = Law::Cap {
            law: Cap::new(c.clone()),
            item: self.item_of(f, &c.element, monitored(f, &c.element))?,
            e: find(f, Class::Capacitor, &c.capacitor)
                .ok_or_else(|| format!("feeder {}: no capacitor {}", f.name, c.capacitor))?,
        };
        let tag = format!("shunt_{}.active", c.capacitor);
        self.add_control(&format!("shunt_{}", c.capacitor), &tag, law)
    }

    fn add_control(&mut self, prefix: &str, device: &str, law: Law) -> Result<(), String> {
        let name = format!("{prefix}.auto");
        if self.tags.iter().any(|t| t.name == name) {
            return Err(format!("{prefix} has two controls"));
        }
        let device = (self.tags.iter().position(|t| t.name == device))
            .ok_or_else(|| format!("no tag {device}"))?;
        let auto = self.block(prefix, vec!["auto".into()]);
        self.values[auto] = 1.0;
        self.writes.insert(auto, Write::Auto(self.controls.len()));
        self.controls.push(Control { device, auto, law });
        Ok(())
    }

    /// The tags of line or transformer `e`, which the file calls `name`.
    fn item_of(&self, f: &FeederFile, name: &str, e: Option<usize>) -> Result<usize, String> {
        (self.items.iter())
            .position(|i| matches!(i, Item::Line(x) | Item::Xfmr(x) if Some(x.e) == e))
            .ok_or_else(|| format!("feeder {}: no line or transformer {name}", f.name))
    }

    /// A write to a tap or a capacitor in auto takes it to manual, so the operator's value holds.
    fn hand_over(&mut self, i: usize, was_closed: bool) {
        let now = self.clock;
        for c in self.controls.iter_mut().filter(|c| c.device == i) {
            self.values[c.auto] = 0.0;
            c.law.reset();
        }
        if let (true, Some(Write::Elem(written))) = (was_closed, self.writes.get(&i)) {
            for c in &mut self.controls {
                if let Law::Cap { law, e, .. } = &mut c.law {
                    if e == written && !self.net.element_on(*e) {
                        law.opened(now);
                    }
                }
            }
        }
    }

    /// Show every control in auto what the present solution reads.
    fn sample_controls(&mut self) {
        if !self.net.converged() {
            return;
        }
        let (net, items, now) = (&self.net, &self.items, self.clock);
        for c in &mut self.controls {
            if self.values[c.auto] == 0.0 {
                continue;
            }
            match &mut c.law {
                Law::Tap { law, item, reg } => {
                    let at = tap_at(&self.writes[&c.device], self.values[c.device], *reg);
                    if let Item::Xfmr(x) = &items[*item] {
                        sample_tap(net, x, law, at, now);
                    }
                }
                Law::Cap { law, item, e } => {
                    if let Item::Line(x) | Item::Xfmr(x) = &items[*item] {
                        sample_cap(net, x, law, *e, now);
                    }
                }
            }
        }
    }

    /// Move every tap and capacitor whose control's timer is due.
    fn act_controls(&mut self) {
        for c in &mut self.controls {
            if self.values[c.auto] == 0.0 {
                continue;
            }
            match &mut c.law {
                Law::Tap { law, reg, .. } => {
                    let at = tap_at(&self.writes[&c.device], self.values[c.device], *reg);
                    if let Some(tap) = law.act(at, self.clock) {
                        self.net.set_tap(*reg, tap);
                        self.values[c.device] = tap;
                    }
                }
                Law::Cap { law, e, .. } => {
                    if let Some(close) = law.act(self.clock) {
                        self.net.set_element(*e, close);
                        self.values[c.device] = f64::from(u8::from(close));
                    }
                }
            }
        }
    }

    /// The writable tags of element `e`, whose block starts at `base`: `active`, a switch's phases, a regulator's tap.
    fn add_writes(&mut self, f: &FeederFile, el: &Element, e: usize, base: usize) {
        self.writes.insert(base, Write::Elem(e));
        if el.switch {
            let first = self.tags.len() - 3;
            for k in 1..=3 {
                self.writes.insert(first + k - 1, Write::Phase(e, k));
            }
        }
        for (reg, r) in f
            .regulators
            .iter()
            .enumerate()
            .filter(|(_, r)| r.transformer == el.name)
        {
            let tap = Tap {
                reg,
                base: r.tap,
                min: r.min,
                max: r.max,
                step: r.step,
            };
            self.writes
                .insert(base + 1 + usize::from(r.winding), Write::Tap(tap));
        }
    }

    fn fill_static(&mut self, base: usize, el: &Element) {
        for k in base..self.tags.len() {
            let field = self.tags[k].name.rsplit('.').next().unwrap_or_default();
            if let Some(x) = el.static_fields.get(field) {
                self.values[k] = *x;
            }
        }
    }

    /// An unregulated winding stays at tap 1, as on all three feeders.
    fn set_taps(&mut self, f: &FeederFile, el: &Element, base: usize) {
        for w in [1, 2] {
            let tap = f
                .regulators
                .iter()
                .find(|r| r.transformer == el.name && usize::from(r.winding) == w)
                .map_or(1.0, |r| r.tap);
            self.values[base + 1 + w] = tap;
        }
    }

    /// Copy the solved state as numbers: no solve, no string. The report reads it off the run thread.
    pub fn snapshot(&self) -> FeederSnapshot {
        let (v, dead) = (self.net.voltages(), self.net.dead());
        let nodes = &self.info.nodes;
        FeederSnapshot {
            info: Arc::clone(&self.info),
            vmin: self.vlim.0,
            vmax: self.vlim.1,
            converged: self.net.converged(),
            vm: nodes
                .iter()
                .map(|n| v[n.index].norm() / (n.kv * 1e3))
                .collect(),
            va: nodes
                .iter()
                .map(|n| v[n.index].arg().to_degrees())
                .collect(),
            live: nodes.iter().map(|n| !dead[n.index]).collect(),
            on: self
                .info
                .elements
                .iter()
                .map(|x| self.net.element_on(x.e))
                .collect(),
            amps: self
                .info
                .elements
                .iter()
                .map(|x| {
                    x.amps
                        .each_ref()
                        .map(|a| a.as_ref().map_or(0.0, |(i, _)| self.values[*i]))
                })
                .collect(),
        }
    }

    /// Tag `i` takes writes: the `active` tags, a switch's `active_p1` to `_p3` and a regulator's tap setting.
    pub fn writable(&self, i: usize) -> bool {
        self.writes.contains_key(&i)
    }

    /// Whether `x` may be written to tag `i`: a tap must lie in its regulator's `[min, max]`; everything else is accepted.
    pub fn check(&self, i: usize, x: f64) -> Result<(), String> {
        match self.writes.get(&i) {
            Some(Write::Tap(t)) if !(t.min..=t.max).contains(&x) => Err(format!(
                "tap {x} outside [{}, {}] for {}",
                t.min, t.max, self.tags[i].name
            )),
            _ => Ok(()),
        }
    }

    /// Write `x` to tag `i`, taking effect at the next `solve` (one refactor for all the writes before it). A write to a
    /// tag that is not writable does nothing. A tap snaps to `base + k * step`; it must have passed `check`.
    pub fn set(&mut self, i: usize, x: f64) {
        let was_closed =
            matches!(self.writes.get(&i), Some(Write::Elem(e)) if self.net.element_on(*e));
        self.apply(i, x);
        self.hand_over(i, was_closed);
    }

    fn apply(&mut self, i: usize, x: f64) {
        match self.writes.get(&i) {
            Some(Write::Elem(e)) => self.net.set_element(*e, x != 0.0),
            Some(Write::Load(pieces)) => {
                pieces.iter().for_each(|&p| self.net.set_load(p, x != 0.0))
            }
            Some(Write::Phase(e, k)) => self.net.set_phase(*e, *k, x != 0.0),
            Some(Write::Tap(t)) => {
                let snapped =
                    (t.base + ((x - t.base) / t.step).round() * t.step).clamp(t.min, t.max);
                self.net.set_tap(t.reg, snapped);
                self.values[i] = snapped;
            }
            Some(Write::Auto(c)) => {
                let on = f64::from(u8::from(x != 0.0));
                // a master that writes 1 on every poll must not hold the delay at its start
                if self.values[i] != on {
                    self.values[i] = on;
                    self.controls[*c].law.reset();
                }
            }
            None => {}
        }
    }

    /// Refactor once for the writes since the last solve, take a step of the fixed-point iteration (the iterations it
    /// used), and derive every tag. An error is the refactor failing; nothing else changes.
    ///
    /// On a step with a due timer the controls act here, after the step's writes are solved and sampled (as OpenDSS
    /// does: a load step or an open switch in that step can still drop the timer), and then it solves once more.
    pub fn solve(&mut self) -> Result<usize, String> {
        let due = std::mem::take(&mut self.due);
        self.iters = 0;
        // converged: no write since the last solve, so there is nothing new to read before acting
        if !(due && self.net.converged()) {
            self.solve_once()?;
        }
        if due {
            self.act_controls();
            if !self.net.converged() {
                self.solve_once()?;
            }
        }
        Ok(self.iters)
    }

    fn solve_once(&mut self) -> Result<(), String> {
        self.net.commit()?;
        self.iters += self.net.solve_step();
        self.derive();
        self.sample_controls();
        Ok(())
    }

    /// Log a failed refactor once per run of failures, not once per tick; true when it logged.
    fn note_solve(&mut self, r: Result<usize, String>) -> bool {
        let Err(e) = r else {
            self.failing = false;
            return false;
        };
        let first = !self.failing;
        self.failing = true;
        if first {
            tracing::warn!("feeder refactor failed, solving again next tick: {e}");
        }
        first
    }

    /// Run the controls' clock on by `dt`. True when a timer is due or the last solve has not converged: the model then
    /// solves this tick, after its own writes.
    pub fn advance(&mut self, dt: f64) -> bool {
        self.clock += dt;
        // OpenDSS samples every step: `solve` does it for a step that solves, this for one that does not
        self.sample_controls();
        self.due = (self.controls.iter()).any(|c| c.law.due(self.clock));
        self.due || !self.net.converged()
    }

    pub fn n_tags(&self) -> usize {
        self.tags.len()
    }

    pub fn tag_name(&self, i: usize) -> &str {
        &self.tags[i].name
    }

    pub fn tag_kind(&self, i: usize) -> Kind {
        self.tags[i].kind
    }

    pub fn tag_index(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    pub fn get(&self, i: usize) -> f64 {
        self.values[i]
    }

    /// A tap's `[min, max]`; everything else has no range.
    pub fn limits(&self, i: usize) -> (f64, f64) {
        match self.writes.get(&i) {
            Some(Write::Tap(t)) => (t.min, t.max),
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        }
    }

    /// One forced refactor, one `solve_step` from the present voltages and one derive, each timed on its own.
    pub fn cost(&mut self) -> Result<Cost, String> {
        let time = |f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64()
        };
        let mut err = None;
        let refactor = time(&mut || err = self.net.refactor_now().err());
        if let Some(e) = err {
            return Err(e);
        }
        let v = self.net.voltages().to_vec();
        self.net.set_voltages(&v); // not converged: the step runs at least one iteration
        let mut iterations = 0;
        let solve = time(&mut || iterations = self.net.solve_step());
        let derive = time(&mut || self.derive());
        Ok(Cost {
            refactor,
            solve,
            iterations,
            derive,
        })
    }

    /// Every tag value from the voltages `V` the network holds, in one pass: element currents are `Yprim * V` over the
    /// element's conductors (as stamped now), a load's is its model's current, and the power is `V conj(I)` per conductor.
    pub fn derive(&mut self) {
        let net = &self.net;
        let v = net.voltages();
        let (mut vc, mut ic, mut il): (Vec<C>, Vec<C>, Vec<C>) = (vec![], vec![], vec![]);
        for item in &self.items {
            match item {
                Item::Bus(b) => derive_bus(v, b, &mut self.values[b.base..b.base + 6]),
                Item::Load(l) => {
                    let out = &mut self.values[l.base..l.base + LOAD_Q + 24];
                    derive_load(net, v, l, &mut il, out);
                }
                Item::Line(x) | Item::Shunt(x) | Item::Xfmr(x) => {
                    let out = &mut self.values[x.base..x.base + x.len];
                    derive_element(net, v, x, &mut vc, &mut ic, out);
                }
            }
        }
    }
}

/// An element's tags: `active`, its quantities if it is closed, and a switch line's phase flags.
fn derive_element(
    net: &Network,
    v: &[C],
    x: &ElemItem,
    vc: &mut Vec<C>,
    ic: &mut Vec<C>,
    out: &mut [f64],
) {
    element_currents(net, v, x, vc, ic);
    out[0] = f64::from(u8::from(net.element_on(x.e)));
    let phases = x.len - x.extra;
    out[x.q0..phases].fill(0.0);
    for k in 0..x.extra {
        out[phases + k] = f64::from(u8::from(net.phase_on(x.e, k + 1)));
    }
    if net.element_on(x.e) {
        match x.class {
            Class::Line => derive_line(x, vc, ic, out),
            Class::Capacitor => derive_shunt(x, vc, ic, out),
            _ => derive_xfmr(x, vc, ic, out),
        }
    }
}

fn derive_bus(v: &[C], b: &BusItem, out: &mut [f64]) {
    out.fill(0.0);
    for (k, &n) in b.nodes.iter().take(3).enumerate() {
        let pu = v[n] / b.base_v;
        out[2 * k] = pu.norm();
        out[2 * k + 1] = pu.arg().to_degrees();
    }
}

/// `vc` the voltage at each conductor's node and `ic` the current into it: `Yprim` scaled as the network stamps it.
fn element_currents(net: &Network, v: &[C], x: &ElemItem, vc: &mut Vec<C>, ic: &mut Vec<C>) {
    let n = x.nodes.len();
    vc.clear();
    vc.extend(x.nodes.iter().map(|&i| at(v, i)));
    ic.clear();
    ic.extend((0..n).map(|r| {
        let sr = net.conductor_scale(x.e, r);
        (0..n)
            .map(|c| x.yprim[r * n + c] * (sr * net.conductor_scale(x.e, c)) * vc[c])
            .sum::<C>()
    }));
}

fn put(out: &mut [f64], at: usize, vals: &[f64]) {
    out[at..at + vals.len()].copy_from_slice(vals);
}

/// The first `nc` conductors are the source side, the last `nc` the destination, matched by node number. pybennu keeps
/// the neutral's source-side power in attributes that are not fields, so those two tags stay 0.
fn derive_line(x: &ElemItem, vc: &[C], ic: &[C], out: &mut [f64]) {
    let nc = vc.len() / 2;
    for j in 0..nc {
        let Some(s) = slot(x.phase[j]) else { continue };
        let at = LINE_Q + s * 12;
        let keep = if x.phase[j] == 0 { 4 } else { 6 };
        put(out, at, &quant(vc[j], ic[j])[..keep]);
        if let Some(d) = (nc..2 * nc).find(|&d| x.phase[d] == x.phase[j]) {
            put(out, at + 6, &quant(vc[d], ic[d]));
        }
    }
}

/// A capacitor reports its first terminal.
fn derive_shunt(x: &ElemItem, vc: &[C], ic: &[C], out: &mut [f64]) {
    for j in 0..vc.len() / x.nterm {
        if let Some(s) = slot(x.phase[j]) {
            put(out, SHUNT_Q + s * 6, &quant(vc[j], ic[j]));
        }
    }
}

/// Winding 1 is the first terminal; pybennu's "winding 2" is the LAST terminal, keyed by winding 1's node numbers
/// (a missing key reads 0); winding 3 is never filled; the power is winding 1's.
fn derive_xfmr(x: &ElemItem, vc: &[C], ic: &[C], out: &mut [f64]) {
    let nc = vc.len() / x.nterm;
    let last = (x.nterm - 1) * nc..x.nterm * nc;
    for j in 0..nc {
        let Some(s) = slot(x.phase[j]) else { continue };
        let q = quant(vc[j], ic[j]);
        put(out, XFMR_Q + s * 12, &q[..4]);
        put(out, XFMR_POWER + s * 2, &q[4..]);
        if let Some(d) = last.clone().find(|&d| x.phase[d] == x.phase[j]) {
            put(out, XFMR_Q + s * 12 + 4, &quant(vc[d], ic[d])[..4]);
        }
    }
}

/// A load's current into each piece is its model's `load_current` at the piece's voltage. A load switched out (its first
/// piece stands for all) publishes zeros, as a disabled element does.
fn derive_load(net: &Network, v: &[C], l: &LoadItem, ic: &mut Vec<C>, out: &mut [f64]) {
    out.fill(0.0);
    out[0] = f64::from(u8::from(net.load_on(l.pieces[0].idx)));
    if out[0] == 0.0 {
        return;
    }
    ic.clear();
    ic.resize(l.nodes.len(), C::new(0.0, 0.0));
    for p in &l.pieces {
        if net.load_on(p.idx) {
            let i = load_current(&p.spec, at(v, p.spec.a) - at(v, p.spec.b));
            ic[p.ca] += i;
            ic[p.cb] -= i;
        }
    }
    for (c, &n) in l.nodes.iter().enumerate() {
        if let Some(s) = slot(l.phase[c]) {
            put(out, LOAD_Q + s * 6, &quant(at(v, n), ic[c]));
        }
    }
}

impl Grid for Feeder {
    fn n_tags(&self) -> usize {
        Feeder::n_tags(self)
    }
    fn tag_name(&self, i: usize) -> &str {
        Feeder::tag_name(self, i)
    }
    fn tag_kind(&self, i: usize) -> Kind {
        Feeder::tag_kind(self, i)
    }
    fn tag_index(&self, name: &str) -> Option<usize> {
        Feeder::tag_index(self, name)
    }
    fn writable(&self, i: usize) -> bool {
        Feeder::writable(self, i)
    }
    fn check(&self, i: usize, x: f64) -> Result<(), String> {
        Feeder::check(self, i, x)
    }
    fn get(&self, i: usize) -> f64 {
        Feeder::get(self, i)
    }
    fn set(&mut self, i: usize, x: f64) {
        Feeder::set(self, i, x)
    }
    /// A failed refactor leaves the restamps pending, so the feeder stays not converged and the next tick tries again.
    fn solve(&mut self) {
        let r = Feeder::solve(self);
        self.note_solve(r);
    }
    fn advance(&mut self, dt: f64) -> bool {
        Feeder::advance(self, dt)
    }
    fn converged(&self) -> bool {
        self.net.converged()
    }
    fn limits(&self, i: usize) -> (f64, f64) {
        Feeder::limits(self, i)
    }
    fn iterations(&self) -> Option<usize> {
        Some(self.iters)
    }
    fn controlled(&self) -> bool {
        !self.controls.is_empty()
    }
    fn cost(&mut self) -> Result<Option<Cost>, String> {
        Feeder::cost(self).map(Some)
    }
    fn snapshot(&self) -> Snap {
        Snap::Feeder(Feeder::snapshot(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_refactor_logs_once_per_run_of_failures() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feeder/ieee13.feeder.json");
        let mut fd = Feeder::new(crate::power::feeder::read(&p).unwrap()).unwrap();
        let bad = || Err::<usize, String>("singular matrix".into());
        assert!(!fd.note_solve(Ok(1)));
        assert!(fd.note_solve(bad()));
        assert!(!fd.note_solve(bad()));
        assert!(!fd.note_solve(Ok(1)));
        assert!(
            fd.note_solve(bad()),
            "a new failure after a recovery logs again"
        );
    }

    /// A two-terminal, two-conductor element with no admittance, on the given nodes.
    fn two_by_two(nodes: [isize; 4]) -> ElemItem {
        ElemItem {
            e: 0,
            class: Class::Line,
            base: 0,
            nterm: 2,
            q0: 0,
            len: 0,
            nodes: nodes.to_vec(),
            phase: vec![1, 2, 1, 2],
            yprim: vec![C::new(0.0, 0.0); 16],
            extra: 0,
        }
    }

    fn ieee13_net() -> (Network, usize, f64) {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feeder/ieee13.feeder.json");
        let f = crate::power::feeder::read(&p).unwrap();
        let mut net = Network::new(&f).unwrap();
        net.solve_step();
        let node = f.source.nodes[0];
        let volts = net.voltages()[node].norm();
        (net, node, volts)
    }

    #[test]
    fn solve_returns_the_iterations_it_used() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feeder/ieee13.feeder.json");
        let f = crate::power::feeder::read(&p).unwrap();
        let mut net = Network::new(&f).unwrap();
        net.commit().unwrap();
        assert_eq!(Feeder::new(f).unwrap().solve(), Ok(net.solve_step()));
    }

    #[test]
    fn a_regulator_reads_its_winding_against_the_neutral() {
        let (net, node, volts) = ieee13_net();
        let mut law = Reg::new(RegControl {
            transformer: "r".into(),
            winding: 2,
            vreg: 120.0,
            band: 2.0,
            ptratio: volts / 120.0,
            ptphase: 1,
            base_volts: volts,
            delay: 0.0,
            tapdelay: 0.0,
            maxtapchange: 1,
        });
        let at = TapAt {
            tap: 1.0,
            min: 0.9,
            max: 1.1,
            step: 0.00625,
        };
        let n = node as isize;
        sample_tap(&net, &two_by_two([-1, -1, n, -1]), &mut law, at, 0.0);
        assert_eq!(law.act(at, 0.0), None, "against ground it is in band");
        sample_tap(&net, &two_by_two([-1, -1, n, n]), &mut law, at, 0.0);
        assert!(
            law.act(at, 0.0).is_some_and(|t| t > 1.0),
            "no volts across it"
        );
    }

    #[test]
    fn a_capacitor_control_reads_its_terminal_and_phase_on_the_pt_base() {
        let (net, node, volts) = ieee13_net();
        let x = two_by_two([-1, -1, -1, node as isize]);
        for (vmax, want) in [(1.01, None), (0.99, Some(false))] {
            let mut law = Cap::new(CapControl {
                capacitor: "c".into(),
                element: "line.l".into(),
                terminal: 2,
                on_kvar: 1e9,
                off_kvar: -1e9,
                volt_override: true,
                vmin: 0.0,
                vmax: vmax * volts / 20.0,
                ptratio: 20.0,
                ptphase: 2,
                delay: 0.0,
                delayoff: 0.0,
                deadtime: 0.0,
            });
            sample_cap(&net, &x, &mut law, 0, 0.0);
            assert_eq!(law.act(0.0), want);
        }
    }

    /// A voltage it cannot move from its limit, then one the other way: OpenDSS samples every step, so the regulator is
    /// still armed and steps at its next `tapdelay`, with no solve in between.
    #[test]
    fn a_regulator_at_its_limit_is_sampled_on_steps_that_do_not_solve() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feeder/ieee13.feeder.json");
        let mut f = crate::power::feeder::read(&p).unwrap();
        f.reg_controls.push(RegControl {
            transformer: "reg1".into(),
            winding: 2,
            vreg: 140.0,
            band: 2.0,
            ptratio: 20.0,
            ptphase: 1,
            base_volts: 2400.0,
            delay: 15.0,
            tapdelay: 2.0,
            maxtapchange: 16,
        });
        let mut fd = Feeder::new(f).unwrap();
        assert_eq!((fd.net.tol, fd.net.cap), (CONTROL_TOL, CONTROL_ITER_CAP));
        let tap = fd.tag_index("transformer_reg1.tap_setting_wdg2").unwrap();
        let run = |fd: &mut Feeder, seconds| {
            for _ in 0..seconds {
                if fd.advance(1.0) {
                    fd.solve().unwrap();
                }
            }
        };
        fd.solve().unwrap();
        while !fd.net.converged() {
            fd.solve().unwrap();
        }
        run(&mut fd, 100);
        let top = fd.get(tap);
        assert_eq!(top, fd.limits(tap).1);
        let Law::Tap { law, .. } = &mut fd.controls[0].law else {
            unreachable!("a regulator");
        };
        law.cfg.vreg = 100.0; // as if the voltage rose
        run(&mut fd, 3);
        assert!(fd.get(tap) < top);
    }
}
