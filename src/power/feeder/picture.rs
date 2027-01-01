//! What a drawing of the feeder needs: its buses, what joins them and what hangs on them, by the names the tags use. It
//! comes from the file alone, so a page can show a feeder that does not run; the live values are the tags of the run.

use super::file::{Class, Element, FeederFile};
use super::report::ElemRole;
use super::tags::{role, tag_prefix};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize, Debug, PartialEq)]
pub struct Picture {
    pub name: String,
    /// The voltage limits of the model, per unit.
    pub vmin: f64,
    pub vmax: f64,
    /// The bus of the source, as an index into `buses`, like every bus below.
    pub source: Option<usize>,
    pub buses: Vec<Spot>,
    pub links: Vec<Link>,
    pub hung: Vec<Hung>,
}

/// A bus: its tags are `bus_<name>.voltage_mag_p1` and on, one per entry of `phases`. `kv` is line to neutral.
#[derive(Serialize, Debug, PartialEq)]
pub struct Spot {
    pub name: String,
    pub kv: f64,
    pub phases: Vec<u8>,
}

/// An element between two buses. `device` is the first part of its tags, `on` whether the file has it in service.
#[derive(Serialize, Debug, PartialEq)]
pub struct Link {
    pub kind: ElemRole,
    pub device: String,
    pub from: usize,
    pub to: usize,
    pub phases: Vec<u8>,
    pub on: bool,
    /// The winding of a regulator that has the tap: its tag is `<device>.tap_setting_wdg<winding>`.
    pub winding: Option<u8>,
}

/// A load or a capacitor on one bus, with the power the file gives it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Hung {
    pub kind: ElemRole,
    pub device: String,
    pub bus: usize,
    pub kw: f64,
    pub kvar: f64,
    pub on: bool,
}

/// The bus of each node. A node that only an open switch reaches is in no bus of the file: its name says which one it is.
fn buses_of_nodes(f: &FeederFile) -> Vec<Option<usize>> {
    let names: HashMap<&str, usize> = (f.buses.iter().enumerate())
        .map(|(i, b)| (b.name.as_str(), i))
        .collect();
    let mut at: Vec<Option<usize>> = (f.nodes.iter())
        .map(|n| {
            let bus = n.rsplit_once('.').map_or(n.as_str(), |x| x.0);
            names.get(bus.to_lowercase().as_str()).copied()
        })
        .collect();
    for (i, b) in f.buses.iter().enumerate() {
        b.nodes.iter().for_each(|&n| at[n] = Some(i));
    }
    at
}

/// The bus of node `n`, none for ground.
fn bus(at: &[Option<usize>], n: isize) -> Option<usize> {
    usize::try_from(n).ok().and_then(|n| at[n])
}

/// The buses of an element, each once, in the order of its terminals.
fn ends(at: &[Option<usize>], el: &Element) -> Vec<usize> {
    let mut out = vec![];
    for b in el.nodes.iter().filter_map(|&n| bus(at, n)) {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// The phases an element has at bus `b`.
fn phases(at: &[Option<usize>], el: &Element, b: usize) -> Vec<u8> {
    let here = |n: &isize| bus(at, *n) == Some(b);
    let mut out: Vec<u8> = (el.nodes.iter().zip(&el.phase))
        .filter(|(n, p)| here(n) && (1..=3).contains(*p))
        .map(|(_, p)| *p)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn device(el: &Element) -> String {
    format!("{}_{}", tag_prefix(el.class).unwrap_or("reactor"), el.name)
}

/// The links of an element: from its first bus to each of the others (a transformer has a bus per winding, or two).
fn links(f: &FeederFile, at: &[Option<usize>], el: &Element) -> Vec<Link> {
    let ends = ends(at, el);
    let (Some((&from, rest)), Some(kind)) = (ends.split_first(), role(f, el)) else {
        return vec![];
    };
    let reg = f.regulators.iter().find(|r| r.transformer == el.name);
    let winding = reg
        .filter(|_| kind == ElemRole::Regulator)
        .map(|r| r.winding);
    let link = |&to: &usize| Link {
        kind,
        device: device(el),
        from,
        to,
        phases: phases(at, el, from),
        on: el.enabled,
        winding,
    };
    rest.iter().map(link).collect()
}

/// A capacitor to ground. One between two buses is a link.
fn capacitor(at: &[Option<usize>], el: &Element) -> Option<Hung> {
    let &[bus] = ends(at, el).as_slice() else {
        return None;
    };
    Some(Hung {
        kind: ElemRole::Capacitor,
        device: device(el),
        bus,
        kw: 0.0,
        kvar: (el.static_fields.get("rated_reactive_power")).map_or(0.0, |q| *q),
        on: el.enabled,
    })
}

/// Each load with the power of all its pieces, in the order of the file.
fn loads(f: &FeederFile, at: &[Option<usize>]) -> Vec<Hung> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<Hung> = vec![];
    for l in &f.loads {
        let Some(bus) = bus(at, l.a).or_else(|| bus(at, l.b)) else {
            continue;
        };
        let i = *seen.entry(&l.load).or_insert_with(|| {
            out.push(Hung {
                kind: ElemRole::Load,
                device: format!("load_{}", l.load),
                bus,
                kw: 0.0,
                kvar: 0.0,
                on: true,
            });
            out.len() - 1
        });
        out[i].kw += l.kw;
        out[i].kvar += l.kvar;
    }
    out
}

/// The feeder of `f` with the voltage limits of its model.
pub fn picture(f: &FeederFile, (vmin, vmax): (f64, f64)) -> Picture {
    let at = buses_of_nodes(f);
    let caps = f.elements.iter().filter(|e| e.class == Class::Capacitor);
    let mut hung: Vec<Hung> = caps.filter_map(|e| capacitor(&at, e)).collect();
    hung.extend(loads(f, &at));
    Picture {
        name: f.name.clone(),
        vmin,
        vmax,
        source: f.source.nodes.first().and_then(|&n| at[n]),
        buses: (f.buses.iter())
            .map(|b| Spot {
                name: b.name.clone(),
                kv: b.nodes.first().map_or(0.0, |&n| f.node_kv[n]),
                phases: b.phases.clone(),
            })
            .collect(),
        links: (f.elements.iter()).flat_map(|e| links(f, &at, e)).collect(),
        hung,
    }
}
