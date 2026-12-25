//! Lowering of the water blocks: every tank is a state whose ODE sums the flows touching it, every link (a valve
//! for now) is an expression over the heads at its two ends, and a wiring pass first checks that links join nodes.
//! With a `dosing` block in the diagram every tank also holds a chlorine mass (g), well mixed, that moves with the flows.

use super::freq::{opt, out, out_as};
use super::{
    end, num, num_text, pipes, signal, Block, Diagram, Dir, Doc, Drivers, Param, Port, PortKind,
    Wire,
};
use crate::model::{Barrier, BodyDef, BodyInit, Kind, Src};
use std::collections::HashMap;

/// Head difference (m) below which a flow is linear in it, so explicit integration does not chatter at zero.
const H_LIN: f64 = 0.01;
/// Gravity (m/s²) and water density (kg/m³).
const G: f64 = 9.81;
const RHO: f64 = 1000.0;
/// Broad-crested weir discharge coefficient, Bos (1985) `0.93 + 0.10 H1/L` at `H1/L = 0.2`; see docs/water-coefficients.md.
const CD_BROAD: f64 = 0.95;
/// Spillway gate discharge coefficient, full contraction, USBR Water Measurement Manual ch. 9.
const CD_GATE: f64 = 0.61;

/// Default weir `cw`, USBR WMM eq. 2-39: `Cd * (2/3) * sqrt(2g/3)`.
fn cw_default() -> f64 {
    CD_BROAD * (2.0 / 3.0) * (2.0 * G / 3.0).sqrt()
}

pub(super) fn is_fluid(ty: &str) -> bool {
    matches!(
        ty,
        "tank"
            | "reservoir"
            | "valve"
            | "pump"
            | "spillway_gate"
            | "weir"
            | "turbine"
            | "miter_gate"
            | "vessel"
            | "dosing"
            | "junction"
            | "pipe"
    )
}

/// Tanks and reservoirs hold the water and junctions join pipes; every other fluid block is a link between two of them.
pub(super) fn is_node(ty: &str) -> bool {
    matches!(ty, "tank" | "reservoir" | "junction")
}

/// Links join two nodes; a vessel has no fluid terminals and a dosing block only one, so neither is a link.
fn is_link(ty: &str) -> bool {
    is_fluid(ty) && !is_node(ty) && !matches!(ty, "vessel" | "dosing")
}

/// The params of each block type that must be positive.
const POSITIVE: [(&str, &[&str]); 10] = [
    ("pipe", &["length", "diameter", "c"]),
    ("dosing", &["max_rate"]),
    ("tank", &["area", "depth"]),
    ("valve", &["cv", "stroke_s"]),
    ("pump", &["shutoff_head", "rated_head", "rated_flow"]),
    ("spillway_gate", &["width", "max_open", "stroke_s", "cd"]),
    ("weir", &["length", "cw"]),
    ("vessel", &["length", "speed"]),
    ("turbine", &["q_max", "h_rated"]),
    ("miter_gate", &["cv_open", "stroke_s"]),
];

/// The first param of `b` that must be positive and is not.
fn non_positive(b: &Block) -> Option<&'static str> {
    let (_, positive) = POSITIVE.iter().find(|p| p.0 == b.ty)?;
    (positive.iter().copied()).find(|p| num(b, p).is_some_and(|v| v <= 0.0))
}

/// Barriers of a vessel (0 when `n` is not a whole number from 1 to 64, which `check` reports).
pub(super) fn arity(b: &Block) -> usize {
    (num(b, "n").filter(|n| n.fract() == 0.0 && (1.0..=64.0).contains(n))).map_or(0, |n| n as usize)
}

/// A vessel's `n` and `at`: `n` barriers, each within the waterway.
fn check_vessel(b: &Block) -> Result<(), String> {
    let bad = |p: &str, m: &str| Err(format!("block {}: param `{p}` {m}", b.id));
    if let Some(p) = non_positive(b) {
        return bad(p, "must be greater than 0");
    }
    let len = num(b, "length").unwrap_or(0.0);
    if num(b, "x0").is_some_and(|x| !(0.0..=len).contains(&x)) {
        return bad("x0", "must be within [0, length]");
    }
    if num(b, "dir0").is_some_and(|d| d.abs() != 1.0) {
        return bad("dir0", "must be 1 or -1");
    }
    let n = arity(b);
    if n == 0 {
        return bad("n", "must be a whole number from 1 to 64");
    }
    let len = num(b, "length").unwrap_or(0.0);
    match b.params.get("at") {
        Some(Param::List(a)) if a.len() == n && a.iter().all(|x| (0.0..=len).contains(x)) => Ok(()),
        _ => bad("at", &format!("needs {n} entries, each within [0, length]")),
    }
}

/// Block-specific parameter checks that need no other block.
pub(super) fn check(b: &Block) -> Result<(), String> {
    match b.ty.as_str() {
        "vessel" => check_vessel(b),
        _ => check_params(b),
    }
}

/// The first of `eta` and the params that must not be negative that is out of range, with its message.
fn out_of_range(b: &Block) -> Option<(&'static str, &'static str)> {
    let negative = |p: &&str| num(b, p).is_some_and(|v| v < 0.0);
    if let Some(p) = ["max_head", "chlorine", "decay"].into_iter().find(negative) {
        return Some((p, "must be at least 0"));
    }
    (num(b, "eta").is_some_and(|e| e <= 0.0 || e > 1.0)).then_some(("eta", "must be within (0, 1]"))
}

/// A pump's head must fall as its flow rises.
fn rising_curve(b: &Block) -> Option<(&'static str, &'static str)> {
    let rated = num(b, "rated_head")?;
    (rated >= num(b, "shutoff_head")?).then_some(("rated_head", "must be below shutoff_head"))
}

fn check_params(b: &Block) -> Result<(), String> {
    let bad = |p: &str, m: &str| Err(format!("block {}: param `{p}` {m}", b.id));
    if let Some(p) = non_positive(b) {
        return bad(p, "must be greater than 0");
    }
    if let Some((p, m)) = out_of_range(b).or_else(|| rising_curve(b)) {
        return bad(p, m);
    }
    let (top, label) = match b.ty.as_str() {
        "tank" => (num(b, "depth"), "depth"),
        "spillway_gate" => (num(b, "max_open"), "max_open"),
        _ => (Some(1.0), "1"),
    };
    match (num(b, "init"), top) {
        (Some(x), Some(hi)) if !(0.0..=hi).contains(&x) => {
            bad("init", &format!("must be within [0, {label}]"))
        }
        _ => Ok(()),
    }
}

/// Which node each link terminal `block.port` is wired to.
struct Hyd<'a> {
    node: HashMap<String, &'a Block>,
}

/// A wire between two fluid terminals, as (block, port) at each end.
fn fluid_ends<'a>(d: &'a Diagram, w: &Wire) -> Result<Option<[(&'a Block, String); 2]>, String> {
    let (a, an, ap) = end(d, w, &w.from, true)?;
    let (b, bn, bp) = end(d, w, &w.to, false)?;
    let fluid = |p: &Port| p.dir == Dir::Terminal && p.kind == PortKind::Fluid;
    Ok((fluid(&ap) && fluid(&bp)).then_some([(a, an), (b, bn)]))
}

/// Why nodes `a` and `b` cannot be wired to each other.
fn two_nodes(a: &Block, b: &Block) -> &'static str {
    match a.ty == "junction" || b.ty == "junction" {
        true => "joins two nodes; wire a pipe between them",
        false => "joins two tanks or reservoirs; wire a valve, gate, weir or turbine between them",
    }
}

/// Each link terminal `block.port` -> the node it is wired to, from the diagram's fluid wires.
fn wire_nodes(d: &Diagram) -> Result<HashMap<String, &Block>, String> {
    let mut node: HashMap<String, &Block> = HashMap::new();
    for w in &d.wires {
        let Some([(a, an), (b, bn)]) = fluid_ends(d, w)? else {
            continue;
        };
        let err = |m: &str| Err(format!("wire {} -> {}: {m}", w.from, w.to));
        let (n, link, port) = match (is_node(&a.ty), is_node(&b.ty)) {
            (true, true) => return err(two_nodes(a, b)),
            (false, false) => return err("joins two links; wire each end to a tank or reservoir"),
            (true, false) => (a, b, bn),
            (false, true) => (b, a, an),
        };
        if let Some(old) = node.insert(format!("{}.{port}", link.id), n) {
            return Err(format!(
                "block {}: fluid terminal `{port}` is wired to both {} and {}",
                link.id, old.id, n.id
            ));
        }
    }
    Ok(node)
}

impl<'a> Hyd<'a> {
    fn new(d: &'a Diagram) -> Result<Self, String> {
        let hyd = Hyd {
            node: wire_nodes(d)?,
        };
        for l in (d.blocks.iter()).filter(|b| is_link(&b.ty)) {
            let ends = ["a", "b"].map(|p| hyd.node.get(&format!("{}.{p}", l.id)));
            let [Some(a), Some(b)] = ends else {
                let p = if ends[0].is_none() { "a" } else { "b" };
                return Err(format!(
                    "block {}: fluid terminal `{p}` is not connected",
                    l.id
                ));
            };
            if a.id == b.id {
                return Err(format!("block {}: `a` and `b` both reach {}", l.id, a.id));
            }
        }
        for b in d.blocks.iter().filter(|b| b.ty == "dosing") {
            let at = hyd.node.get(&format!("{}.w", b.id));
            if !at.is_some_and(|n| n.ty == "tank") {
                return Err(format!(
                    "block {}: fluid terminal `w` must be wired to a tank",
                    b.id
                ));
            }
        }
        Ok(hyd)
    }

    /// Whether the pipe network solves the flow of link `b`.
    fn solved(&self, b: &Block) -> bool {
        pipes::solved(b, &|b, p| self.at(b, p))
    }

    /// The node wired to terminal `port` of link `b`.
    fn at(&self, b: &Block, port: &str) -> &'a Block {
        self.node[&format!("{}.{port}", b.id)]
    }

    /// The links of `d` whose terminal `port` is wired to node `n`.
    fn links<'b>(
        &'b self,
        d: &'b Diagram,
        n: &'b Block,
        port: &'b str,
    ) -> impl Iterator<Item = &'b Block> {
        (d.blocks.iter()).filter(move |l| {
            (self.node.get(&format!("{}.{port}", l.id))).is_some_and(|x| x.id == n.id)
        })
    }

    /// `out_ok` for a one-way link: it flows only downhill (`ha > hb`), and then only from a node that holds water.
    fn down_ok(&self, b: &Block) -> String {
        format!("({} > 0 ? {} : 0)", self.dh(b), has(self.at(b, "a")))
    }

    /// The head difference `ha - hb` across link `b`, as an expression.
    fn dh(&self, b: &Block) -> String {
        format!("({} - {})", head(self.at(b, "a")), head(self.at(b, "b")))
    }

    /// 1 when the node the flow leaves holds water (a reservoir always does), else 0; a dry tank passes nothing.
    fn out_ok(&self, b: &Block) -> String {
        let (a, z) = (has(self.at(b, "a")), has(self.at(b, "b")));
        match a == z {
            true => a,
            false => format!("({} > 0 ? {a} : {z})", self.dh(b)),
        }
    }
}

/// 1 when node `n` holds water (a reservoir always does), else 0.
fn has(n: &Block) -> String {
    match n.ty.as_str() {
        "tank" => format!("({}.level > 0)", n.id),
        _ => "1".into(),
    }
}

/// The head of a node, `block.head` on both a tank and a reservoir.
fn head(n: &Block) -> String {
    format!("{}.head", n.id)
}

/// `sign(x) * sqrt(|x|)`, linear (`x / sqrt(H_LIN)`) below `H_LIN`: the smaller of the two is the right one at
/// every `x`, since the line lies under the root exactly where `|x| < H_LIN`.
fn sq(x: &str) -> String {
    format!(
        "(sign({x}) * min(sqrt(abs({x})), abs({x}) / {:?}))",
        H_LIN.sqrt()
    )
}

/// `sq` for a flow that only runs downhill: 0 for `x <= 0`, else the smaller of root and line, as in `sq`.
fn sqp(x: &str) -> String {
    format!("max(0, min(sqrt(max({x}, 0)), {x} / {:?}))", H_LIN.sqrt())
}

/// A weir's slope at the deepest its upstream tank can run, `1.5 * cw * length * sqrt(elev + depth - crest)`; a
/// reservoir upstream never changes head, so it has none.
fn weir_slope(b: &Block, up: &Block) -> f64 {
    let n = |b: &Block, k| num(b, k).expect("validated");
    if up.ty != "tank" {
        return 0.0;
    }
    let over = num(up, "elev").unwrap_or(0.0) + n(up, "depth") - n(b, "crest");
    // the root's slope, or the linear segment's 2 * sqrt(H_LIN) at `H_LIN` where it is steeper
    let s = (1.5 * over.max(H_LIN).sqrt()).max(2.0 * H_LIN.sqrt());
    num(b, "cw").unwrap_or_else(cw_default) * n(b, "length") * s
}

/// A spillway gate's slope bound: the steeper of its orifice law, linear below `H_LIN`, and its free-flow weir at the
/// highest head where the weir can be the smaller of the two, `max_open * max(1, cd * sqrt(2g) / cw)`.
fn gate_slope(cd: f64, width: f64, max_open: f64) -> f64 {
    let orifice = cd * width * max_open * (2.0 * G).sqrt() / H_LIN.sqrt();
    let reach = max_open * (cd * (2.0 * G).sqrt() / cw_default()).max(1.0);
    // 2 * sqrt(H_LIN) is the slope of the weir's linear segment
    let weir = cw_default() * width * (1.5 * reach.sqrt()).max(2.0 * H_LIN.sqrt());
    orifice.max(weir)
}

/// `k` of a pump's curve `H = shutoff_head * n^2 - k * Q^2`, through its rated point at `n = 1`.
pub(super) fn pump_k(b: &Block) -> f64 {
    let n = |k| num(b, k).expect("validated");
    (n("shutoff_head") - n("rated_head")) / (n("rated_flow") * n("rated_flow"))
}

/// The bound on `d flow / d head` of link `b`, from the linear segment each flow has below `H_LIN`.
fn slope(b: &Block, hyd: &Hyd) -> f64 {
    let n = |k| num(b, k).expect("validated");
    let lin = H_LIN.sqrt();
    match b.ty.as_str() {
        "valve" => n("cv") / lin,
        "pump" => 1.0 / (pump_k(b).sqrt() * lin),
        "miter_gate" => n("cv_open") / lin,
        "turbine" => n("q_max") / (n("h_rated") * H_LIN).sqrt(),
        "spillway_gate" => {
            let cd = num(b, "cd").unwrap_or(CD_GATE);
            gate_slope(cd, n("width"), n("max_open"))
        }
        _ => weir_slope(b, hyd.at(b, "a")),
    }
}

/// Forward Euler on `level' = sum(flow) / area` is stable while `h * sum(k) / area < 1`; a tank's chlorine `decay`
/// (per hour) is held to `h * decay / 3600 < 1` in the same way.
fn check_stability(d: &Diagram, hyd: &Hyd) -> Result<(), String> {
    let substeps = d.substeps.unwrap_or(1);
    let h = d.dt / substeps as f64;
    for t in d.blocks.iter().filter(|b| b.ty == "tank") {
        let k: f64 = ["a", "b"]
            .iter()
            .flat_map(|p| hyd.links(d, t, p).map(move |l| (l, *p)))
            // a weir or spillway ignores the head below it, so only its upstream tank feels it
            .filter(|(l, p)| *p == "a" || !matches!(l.ty.as_str(), "weir" | "spillway_gate"))
            // a solved link cannot blow up: its head loss steepens as the flow grows
            .filter(|(l, _)| !hyd.solved(l))
            .map(|(l, _)| slope(l, hyd))
            .sum();
        let area = num(t, "area").expect("validated");
        let k = k.max(area * num(t, "decay").unwrap_or(0.0) / 3600.0);
        if h * k / area >= 1.0 {
            let n = (d.dt * k / area).floor() as usize + 1;
            return Err(format!(
                "tank {} needs substeps >= {n} at dt {} (has {substeps})",
                t.id, d.dt
            ));
        }
    }
    Ok(())
}

pub(super) fn driver(b: &Block, drv: &Drivers, port: &str) -> Option<String> {
    drv.get(&format!("{}.{port}", b.id)).map(|d| d.1.clone())
}

/// A binary output `block.port`.
fn bin(doc: &mut Doc, b: &Block, port: &str, e: String) {
    out_as(doc, b, port, Kind::Binary, e);
}

/// `rate`, or 0 while the block's optional `powered` input is false.
fn powered(drv: &Drivers, b: &Block, rate: String) -> String {
    match driver(b, drv, "powered") {
        Some(p) => format!("(({p}) != 0 ? {rate} : 0)"),
        None => rate,
    }
}

/// The net flow (m³/s) into tank `t`, the numerator of its level ODE.
fn net(d: &Diagram, hyd: &Hyd, drv: &Drivers, t: &Block) -> String {
    let flow = |port, sign| {
        hyd.links(d, t, port)
            .map(|l| format!(" {sign} {}.flow", l.id))
            .collect::<String>()
    };
    let inflow = driver(t, drv, "inflow").unwrap_or_else(|| "0".into());
    format!("(({inflow}){}{})", flow("b", '+'), flow("a", '-'))
}

fn tank(d: &Diagram, hyd: &Hyd, drv: &Drivers, t: &Block, dosed: Option<f64>, doc: &mut Doc) {
    let x = format!("{}.level", t.id);
    let f = format!("{} / {}", net(d, hyd, drv, t), num_text(t, "area"));
    let init = format!("{:?}", num(t, "init").expect("validated"));
    signal::ode(doc, &x, init, f);
    let depth = num(t, "depth").expect("validated");
    let s = doc.states.0.last_mut().expect("just pushed");
    (s.1.min, s.1.max) = (Some(0.0), Some(depth));
    out(doc, t, "head", format!("({} + {x})", opt(t, "elev", 0.0)));
    bin(doc, t, "full", format!("{x} >= {depth:?} - 0.01"));
    if let Some(h) = dosed {
        chlorine(d, hyd, drv, t, h, doc);
    }
}

/// The water (m³) a tank's chlorine is mixed in: what it holds, but no less than 1 cm of depth. `min` keeps the
/// unclamped level of an integrator stage from counting water a full tank spills.
fn mixed(t: &Block) -> String {
    let (area, depth) = (num_text(t, "area"), num_text(t, "depth"));
    format!("{area} * max(min({}.level, {depth}), {H_LIN:?})", t.id)
}

/// The water (m³/s) a full tank spills: its net inflow, and nothing below `depth`.
fn spill(d: &Diagram, hyd: &Hyd, drv: &Drivers, t: &Block) -> String {
    format!(
        "({}.level >= {} ? max({}, 0) : 0)",
        t.id,
        num_text(t, "depth"),
        net(d, hyd, drv, t)
    )
}

/// The concentration (mg/L) of the water leaving node `n`. A tank never loses more chlorine in one step `h` than it
/// holds: its mixing volume is at least what flows out in that step.
fn carried(d: &Diagram, hyd: &Hyd, drv: &Drivers, n: &Block, h: f64) -> String {
    if n.ty == "reservoir" {
        return format!("({})", opt(n, "chlorine", 0.0));
    }
    let out = |port, sign| {
        hyd.links(d, n, port)
            .map(|l| format!(" + max({sign}{}.flow, 0)", l.id))
            .collect::<String>()
    };
    let drawn = driver(n, drv, "inflow").map_or("0".into(), |w| format!("max(-({w}), 0)"));
    let spilled = spill(d, hyd, drv, n);
    let leaving = format!("({drawn} + {spilled}{}{})", out("a", ""), out("b", "-"));
    format!(
        "({}.chlorine_mass / max({}, {h:?} * {leaving}))",
        n.id,
        mixed(n)
    )
}

/// The chlorine (g/s) the links bring into tank `t`: each carries its flow at the concentration of its upstream node.
fn transported(d: &Diagram, hyd: &Hyd, drv: &Drivers, t: &Block, h: f64) -> String {
    let c = |l, port| carried(d, hyd, drv, hyd.at(l, port), h);
    let term = |port, sign| {
        hyd.links(d, t, port)
            .map(|l| {
                let (a, b) = (c(l, "a"), c(l, "b"));
                format!(" {sign} {0}.flow * ({0}.flow > 0 ? {a} : {b})", l.id)
            })
            .collect::<String>()
    };
    format!("{}{}", term("b", '+'), term("a", '-'))
}

/// The chlorine state of tank `t`: dose in, links in and out, first-order decay, and what leaves with water drawn by a
/// negative `inflow` or spilled by a full tank. A positive `inflow` brings none.
fn chlorine(d: &Diagram, hyd: &Hyd, drv: &Drivers, t: &Block, h: f64, doc: &mut Doc) {
    let mass = format!("{}.chlorine_mass", t.id);
    let dose: String = (d.blocks.iter())
        .filter(|b| b.ty == "dosing" && hyd.at(b, "w").id == t.id)
        .map(|b| format!(" + {}.rate", b.id))
        .collect();
    let c = carried(d, hyd, drv, t, h);
    let drawn = driver(t, drv, "inflow").map_or(String::new(), |w| format!(" + min({w}, 0) * {c}"));
    let f = format!(
        "0{dose}{}{drawn} - {} * {c} - {:?} * {mass}",
        transported(d, hyd, drv, t, h),
        spill(d, hyd, drv, t),
        num(t, "decay").unwrap_or(0.0) / 3600.0
    );
    signal::ode(doc, &mass, "0".into(), f);
    out(doc, t, "chlorine", format!("{mass} / ({})", mixed(t)));
}

/// A dosing pump feeding a tank: `dose` (g/s) within `[0, max_rate]` while `enable`, and the grams it has fed.
fn dosing(drv: &Drivers, b: &Block, doc: &mut Doc) {
    let dose = driver(b, drv, "dose").expect("a required input is wired");
    let rate = format!("clamp({dose}, 0, {})", num_text(b, "max_rate"));
    let rate = match driver(b, drv, "enable") {
        Some(e) => format!("(({e}) != 0 ? {rate} : 0)"),
        None => rate,
    };
    out(doc, b, "rate", rate);
    signal::ode(
        doc,
        &format!("{}.total", b.id),
        "0".into(),
        format!("{}.rate", b.id),
    );
}

fn reservoir(drv: &Drivers, r: &Block, doc: &mut Doc) -> Result<(), String> {
    let h = match (num(r, "head"), driver(r, drv, "head")) {
        (Some(h), _) => format!("({h:?})"),
        (None, Some(w)) => w,
        (None, None) => {
            return Err(format!(
                "block {}: needs param `head` or a wire into input `head`",
                r.id
            ))
        }
    };
    out(doc, r, "head", h);
    Ok(())
}

/// A pump's or valve's `flow`: the solver's on a junction, else `e`.
fn flow_out(hyd: &Hyd, b: &Block, doc: &mut Doc, e: String) {
    match hyd.solved(b) {
        true => pipes::republish(b, "flow", doc),
        false => out(doc, b, "flow", e),
    }
}

fn valve(hyd: &Hyd, drv: &Drivers, v: &Block, doc: &mut Doc) {
    let rate = format!("1 / {}", opt(v, "stroke_s", 60.0));
    let rate = powered(drv, v, rate);
    let cmd = driver(v, drv, "cmd").expect("a required input is wired");
    let x = format!("{}.position", v.id);
    let init = format!("{:?}", num(v, "init").unwrap_or(0.0));
    signal::follow(doc, &x, init, format!("clamp({cmd}, 0, 1)"), rate);
    let flow = format!(
        "{} * {x} * {} * {}",
        num_text(v, "cv"),
        sq(&hyd.dh(v)),
        hyd.out_ok(v)
    );
    flow_out(hyd, v, doc, flow);
}

/// The efficiency of the `motor` block wired straight into pump `p`'s `speed`, else 1.
fn motor_eta(d: &Diagram, drv: &Drivers, p: &Block) -> f64 {
    let from = drv.get(&format!("{}.speed", p.id));
    let id = from.and_then(|(w, _)| w.split_once('.')).map(|w| w.0);
    (d.blocks.iter())
        .find(|b| Some(b.id.as_str()) == id && b.ty == "motor")
        .and_then(|m| num(m, "eta"))
        .unwrap_or(1.0)
}

/// A pump lifts `a` to `b` on the curve `H = shutoff_head * n^2 - k * Q^2`, `H = hb - ha`, `n` its speed; the check
/// valve passes nothing from `b` to `a`.
fn pump(d: &Diagram, hyd: &Hyd, drv: &Drivers, p: &Block, doc: &mut Doc) {
    let speed = driver(p, drv, "speed").expect("a required input is wired");
    let (n, dh) = (format!("max({speed}, 0)"), hyd.dh(p));
    let head = format!("({} * {n} * {n} + {dh})", num_text(p, "shutoff_head"));
    let flow = format!(
        "{} / sqrt({:?}) * {}",
        sqp(&head),
        pump_k(p),
        has(hyd.at(p, "a"))
    );
    flow_out(hyd, p, doc, flow);
    let power = format!(
        "{RHO:?} * {G:?} * {}.flow * max(-{dh}, 0) / ({} * {:?}) / 1e6",
        p.id,
        opt(p, "eta", 0.8),
        motor_eta(d, drv, p)
    );
    out(doc, p, "p_mw", power);
    bin(doc, p, "running", format!("{n} > 0"));
    let status = format!("({n} > 0 ? ({}.flow > 0 ? 1 : 2) : 0)", p.id);
    out(doc, p, "status", status);
}

/// `ha - crest`, the head over a one-way link's sill.
fn over(hyd: &Hyd, b: &Block) -> String {
    format!("({} - {})", head(hyd.at(b, "a")), num_text(b, "crest"))
}

fn spillway(hyd: &Hyd, drv: &Drivers, s: &Block, doc: &mut Doc) {
    let max = num_text(s, "max_open");
    let rate = powered(drv, s, format!("{max} / {}", opt(s, "stroke_s", 300.0)));
    let cmd = driver(s, drv, "cmd").expect("a required input is wired");
    let x = format!("{}.opening", s.id);
    let init = format!("{:?}", num(s, "init").unwrap_or(0.0));
    signal::follow(doc, &x, init, format!("clamp({cmd}, 0, 1) * {max}"), rate);
    let over = over(hyd, s);
    let width = num_text(s, "width");
    // the orifice law to the centre of the opening, its head held at `x / 2` below the lip, where the weir is smaller for the default `cd`
    let gate = format!(
        "{} * {width} * {x} * sqrt(2 * {G:?}) * {}",
        opt(s, "cd", CD_GATE),
        sqp(&format!("max({over} - {x} / 2, {x} / 2)"))
    );
    // water clear of the gate runs free over the sill, as over a weir
    let free = broad_crest(cw_default(), &width, &over);
    let flow = format!("min({free}, {gate}) * {}", hyd.down_ok(s));
    out(doc, s, "flow", flow);
}

/// `cw * length * over * sqp(over)`, the broad-crested weir law.
fn broad_crest(cw: impl std::fmt::Display, length: &str, over: &str) -> String {
    format!("{cw} * {length} * max({over}, 0) * {}", sqp(over))
}

fn weir(hyd: &Hyd, w: &Block, doc: &mut Doc) {
    let free = broad_crest(
        opt(w, "cw", cw_default()),
        &num_text(w, "length"),
        &over(hyd, w),
    );
    let flow = format!("{free} * {}", hyd.down_ok(w));
    out(doc, w, "flow", flow);
    bin(doc, w, "overtopping", format!("{}.flow > 0", w.id));
}

fn turbine(hyd: &Hyd, drv: &Drivers, u: &Block, doc: &mut Doc) {
    let dh = hyd.dh(u);
    let gate = driver(u, drv, "gate").expect("a required input is wired");
    let flow = format!(
        "{} * clamp({gate}, 0, 1) * {} / sqrt({}) * {}",
        num_text(u, "q_max"),
        sqp(&dh),
        num_text(u, "h_rated"),
        hyd.down_ok(u)
    );
    out(doc, u, "flow", flow);
    out(doc, u, "head", format!("max({dh}, 0)"));
    let p = format!(
        "{RHO:?} * {G:?} * {id}.flow * {id}.head * {} / 1e6",
        opt(u, "eta", 0.9),
        id = u.id
    );
    out(doc, u, "p_mw", p);
}

fn miter_gate(hyd: &Hyd, drv: &Drivers, m: &Block, doc: &mut Doc) {
    let cmd = format!("({}) != 0", driver(m, drv, "cmd").expect("wired"));
    let (x, dh) = (format!("{}.position", m.id), hyd.dh(m));
    let max_head = opt(m, "max_head", 0.3);
    let closed = format!("{x} <= 0.01");
    let blocked = format!("({cmd}) && ({closed}) && abs({dh}) > {max_head}");
    let held = format!("({cmd}) && {x} < 0.01 && abs({dh}) > {max_head}");
    let rate = format!("(!({held}) ? 1 / {} : 0)", opt(m, "stroke_s", 90.0));
    let init = format!("{:?}", num(m, "init").unwrap_or(0.0));
    signal::follow(
        doc,
        &x,
        init,
        format!("(({cmd}) ? 1 : 0)"),
        powered(drv, m, rate),
    );
    out(
        doc,
        m,
        "flow",
        format!(
            "{} * {x} * {x} * {} * {}",
            num_text(m, "cv_open"),
            sq(&dh),
            hyd.out_ok(m)
        ),
    );
    bin(doc, m, "open", format!("{x} >= 0.99"));
    bin(doc, m, "closed", closed);
    bin(doc, m, "blocked", blocked);
}

/// A vessel: a body that runs at `speed` while `go`, held by a barrier at each `at` until its `open` input is set.
fn vessel(drv: &Drivers, v: &Block, doc: &mut Doc) {
    let Some(Param::List(at)) = v.params.get("at") else {
        unreachable!("validated: `at` is a list")
    };
    let speed = match driver(v, drv, "go") {
        Some(g) => format!("(({g}) != 0 ? {} : 0)", num_text(v, "speed")),
        None => num_text(v, "speed"),
    };
    let barriers = (at.iter().enumerate())
        .map(|(i, &at)| Barrier {
            at,
            open: driver(v, drv, &format!("open{}", i + 1)).expect("a required input is wired"),
        })
        .collect();
    let body = BodyDef {
        speed: Src::S(speed),
        init: BodyInit {
            x: num(v, "x0").unwrap_or(0.0),
            dir: num(v, "dir0").unwrap_or(1.0),
        },
        barriers,
        bounce: Some([0.0, num(v, "length").expect("validated")]),
    };
    doc.bodies.0.push((v.id.clone(), body));
}

/// Lower one link or vessel.
fn link(d: &Diagram, hyd: &Hyd, drv: &Drivers, b: &Block, doc: &mut Doc) {
    match b.ty.as_str() {
        "valve" => valve(hyd, drv, b, doc),
        "pump" => pump(d, hyd, drv, b, doc),
        "spillway_gate" => spillway(hyd, drv, b, doc),
        "weir" => weir(hyd, b, doc),
        "turbine" => turbine(hyd, drv, b, doc),
        "miter_gate" => miter_gate(hyd, drv, b, doc),
        _ => vessel(drv, b, doc),
    }
}

pub(super) fn lower(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    let hyd = Hyd::new(d)?;
    let links = d.blocks.iter().filter(|b| is_link(&b.ty));
    doc.water = pipes::check(d, drv, links, |l, port| hyd.at(l, port))?;
    check_stability(d, &hyd)?;
    // chlorine is tracked only with a dosing block, so every other diagram lowers as before
    let dosed =
        (d.blocks.iter().any(|b| b.ty == "dosing")).then(|| d.dt / d.substeps.unwrap_or(1) as f64);
    for b in d.blocks.iter().filter(|b| is_fluid(&b.ty)) {
        match b.ty.as_str() {
            "tank" => tank(d, &hyd, drv, b, dosed, doc),
            "reservoir" => reservoir(drv, b, doc)?,
            _ => other(d, &hyd, drv, b, doc),
        }
    }
    Ok(())
}

/// Lower a block that is neither a tank nor a reservoir.
fn other(d: &Diagram, hyd: &Hyd, drv: &Drivers, b: &Block, doc: &mut Doc) {
    match b.ty.as_str() {
        "dosing" => dosing(drv, b, doc),
        "junction" => pipes::junction(b, doc),
        "pipe" => pipes::republish(b, "flow", doc),
        _ => link(d, hyd, drv, b, doc),
    }
}
