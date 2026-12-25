//! Lowering of the pipe network that `model::water` solves: a junction is a node; a pipe, or a pump or valve with an
//! end on a junction, is a link. Their heads and flows are not expressions; the outputs republish the solver's symbols.

use super::fluid::{driver, is_node, pump_k};
use super::freq::{opt, out};
use super::{num, signal, Block, Diagram, Doc, Drivers};
use crate::model::water::{reach, resistance, Def, Law, NodeDef};
use crate::model::Kind;
use std::collections::HashMap;

/// Whether an end of link `b` is a junction.
fn on_junction<'a>(b: &Block, end: &impl Fn(&Block, &str) -> &'a Block) -> bool {
    ["a", "b"].iter().any(|p| end(b, p).ty == "junction")
}

/// Whether the network solves the flow of block `b`; any other link is an expression.
pub(super) fn solved<'a>(b: &Block, end: &impl Fn(&Block, &str) -> &'a Block) -> bool {
    match b.ty.as_str() {
        "pipe" => true,
        "pump" | "valve" => on_junction(b, end),
        _ => false,
    }
}

/// The law of a solved link.
fn law(b: &Block, drv: &Drivers) -> Law<String> {
    let n = |k| num(b, k).expect("validated");
    match b.ty.as_str() {
        "pump" => Law::Pump {
            k: pump_k(b),
            shutoff: n("shutoff_head"),
            speed: driver(b, drv, "speed").expect("a required input is wired"),
        },
        "valve" => Law::Valve {
            cv: n("cv"),
            position: format!("{}.position", b.id),
        },
        _ => Law::Pipe(resistance(n("length"), n("diameter"), n("c"))),
    }
}

/// The network of `d` (none without a pipe or junction); `end` is the node wired to a link's terminal.
fn network<'a>(d: &'a Diagram, drv: &Drivers, end: &impl Fn(&Block, &str) -> &'a Block) -> Def {
    let nodes: Vec<NodeDef> = (d.blocks.iter())
        .filter(|b| is_node(&b.ty))
        .map(|b| NodeDef {
            id: b.id.clone(),
            junction: (b.ty == "junction").then(|| {
                let literal = || format!("{:?}", num(b, "demand").unwrap_or(0.0));
                let demand = driver(b, drv, "demand").unwrap_or_else(literal);
                (demand, num(b, "elev").unwrap_or(0.0))
            }),
            tank: (b.ty == "tank").then(|| num(b, "area").expect("validated")),
        })
        .collect();
    let at: HashMap<&str, usize> = (nodes.iter().enumerate())
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let links = (d.blocks.iter())
        .filter(|b| solved(b, end))
        .map(|l| {
            let n = |p| at[end(l, p).id.as_str()];
            (l.id.clone(), (n("a"), n("b")), law(l, drv))
        })
        .collect();
    Def { nodes, links }
}

/// Every junction is on a solved link and has a path through them to a tank or reservoir.
fn connected(def: &Def) -> Result<(), String> {
    let fixed = def.nodes.iter().map(|n| n.junction.is_none()).collect();
    let wet = reach(fixed, def.links.iter().map(|l| l.1));
    let junctions = def
        .nodes
        .iter()
        .enumerate()
        .filter(|n| n.1.junction.is_some());
    for (i, n) in junctions {
        if !def.links.iter().any(|l| l.1 .0 == i || l.1 .1 == i) {
            return Err(format!(
                "block {}: no pipe, pump or valve reaches this junction",
                n.id
            ));
        }
        if !wet[i] {
            return Err(format!(
                "block {}: no path through pipes, pumps or valves to a tank or reservoir",
                n.id
            ));
        }
    }
    Ok(())
}

/// The checks that need the wiring, then the network itself; `links` are the other water links.
pub(super) fn check<'a>(
    d: &'a Diagram,
    drv: &Drivers,
    links: impl Iterator<Item = &'a Block>,
    end: impl Fn(&Block, &str) -> &'a Block,
) -> Result<Option<Def>, String> {
    for l in links.filter(|l| !solved(l, &end)) {
        if on_junction(l, &end) {
            return Err(format!(
                "block {}: a {} cannot be wired to a junction; use a pipe",
                l.id, l.ty
            ));
        }
    }
    if !d
        .blocks
        .iter()
        .any(|b| b.ty == "pipe" || b.ty == "junction")
    {
        return Ok(None);
    }
    if let Some(b) = d.blocks.iter().find(|b| b.ty == "dosing") {
        return Err(format!(
            "block {}: dosing is not supported in a diagram with a pipe or junction",
            b.id
        ));
    }
    let def = network(d, drv, &end);
    connected(&def)?;
    Ok(Some(def))
}

/// The outputs of a junction: its head (the solver's) and its pressure.
pub(super) fn junction(b: &Block, doc: &mut Doc) {
    republish(b, "head", doc);
    let e = format!("({}.head - {})", b.id, opt(b, "elev", 0.0));
    out(doc, b, "pressure", e);
}

/// The output `block.port` of a symbol the solver writes.
pub(super) fn republish(b: &Block, port: &str, doc: &mut Doc) {
    let mut def = signal::out_def(Kind::Analog, String::new());
    def.expr = None;
    doc.outputs.0.push((format!("{}.{port}", b.id), def));
}
