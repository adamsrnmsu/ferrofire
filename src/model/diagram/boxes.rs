//! Subsystems: a box is a label on its blocks and nothing more. The solver, the tags and every compile ignore it, as they
//! ignore `at`. What is here checks the labels, makes a box, takes it away, and gives the part of a diagram one canvas shows.

use super::{Block, Diagram, Dir, Param, Wire};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The type of the block that stands for a box in what `view` gives. No block of a file can have it: it is not in the registry.
pub(super) const BOX: &str = "subsystem";
pub(super) const ROWS: &str = "rows";
const MAX_TITLE: usize = 80;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subsystem {
    pub id: String,
    /// The name people read; the id without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The box this one is in.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
}

fn find<'a>(d: &'a mut Diagram, id: &str) -> Result<&'a mut Subsystem, String> {
    (d.subsystems.iter_mut().find(|s| s.id == id)).ok_or_else(|| format!("no subsystem `{id}`"))
}

/// `within` names a box of `d`, or nothing.
pub fn check_in(d: &Diagram, within: Option<&str>) -> Result<(), String> {
    match within {
        Some(w) if !d.subsystems.iter().any(|s| s.id == w) => Err(format!("no subsystem `{w}`")),
        _ => Ok(()),
    }
}

/// The boxes by id.
fn by_id(d: &Diagram) -> HashMap<&str, &Subsystem> {
    d.subsystems.iter().map(|s| (s.id.as_str(), s)).collect()
}

/// The boxes around something that is in `within`, the innermost first; `None` when one is not there or is in itself.
fn around<'a>(
    boxes: &HashMap<&str, &'a Subsystem>,
    mut within: Option<&'a str>,
) -> Option<Vec<&'a Subsystem>> {
    let mut out = vec![];
    while let Some(id) = within {
        out.push(*boxes.get(id)?);
        if out.len() > boxes.len() {
            return None;
        }
        within = out.last()?.within.as_deref();
    }
    Some(out)
}

/// `around` for a drawing: a broken label is no label.
fn home<'a>(
    boxes: &HashMap<&str, &'a Subsystem>,
    within: &'a Option<String>,
) -> Vec<&'a Subsystem> {
    around(boxes, within.as_deref()).unwrap_or_default()
}

/// Every box has a good name of its own, is in a box that is there and not in itself; every block is in a box that is there.
pub fn check(d: &Diagram) -> Result<(), String> {
    let mut seen: HashSet<&str> = d.blocks.iter().map(|b| b.id.as_str()).collect();
    for s in &d.subsystems {
        if !super::is_id(&s.id) {
            return Err(format!(
                "subsystem `{}`: id must match [a-z][a-z0-9_]*",
                s.id
            ));
        }
        if !seen.insert(&s.id) {
            return Err(format!("subsystem {}: duplicate id", s.id));
        }
    }
    let boxes = by_id(d);
    for s in &d.subsystems {
        check_in(d, s.within.as_deref()).map_err(|e| format!("subsystem {}: {e}", s.id))?;
        if around(&boxes, s.within.as_deref()).is_none() {
            return Err(format!("subsystem {}: it is in itself", s.id));
        }
    }
    let lost = |b: &&Block| b.within.as_deref().is_some_and(|w| !boxes.contains_key(w));
    match d.blocks.iter().find(lost) {
        Some(b) => check_in(d, b.within.as_deref()).map_err(|e| format!("block {}: {e}", b.id)),
        None => Ok(()),
    }
}

/// Where a block is, for people to read: `Pump house › pump`. `None` for one in no box.
pub fn path(d: &Diagram, block: &str) -> Option<String> {
    let b = d.blocks.iter().find(|b| b.id == block)?;
    let mut names: Vec<&str> = (around(&by_id(d), b.within.as_deref())?.into_iter())
        .map(|s| s.title.as_deref().unwrap_or(&s.id))
        .collect();
    if names.is_empty() {
        return None;
    }
    names.reverse();
    names.push(block);
    Some(names.join(" › "))
}

fn titled(title: Option<&str>) -> Result<Option<String>, String> {
    let t = title.map(str::trim).filter(|t| !t.is_empty());
    match t {
        Some(t) if t.chars().count() > MAX_TITLE => Err(format!(
            "the name of a subsystem has at most {MAX_TITLE} characters"
        )),
        _ => Ok(t.map(String::from)),
    }
}

/// The label and the place of each block and box.
fn labels(
    d: &mut Diagram,
) -> impl Iterator<Item = (&str, &mut Option<String>, &mut Option<[f64; 2]>)> {
    let blocks = (d.blocks.iter_mut()).map(|b| (b.id.as_str(), &mut b.within, &mut b.at));
    let boxes = (d.subsystems.iter_mut()).map(|s| (s.id.as_str(), &mut s.within, &mut s.at));
    blocks.chain(boxes)
}

/// The one canvas all of `ids` are on, and the top-left corner of those with a place.
fn common(d: &mut Diagram, ids: &[String]) -> Result<(Option<String>, [f64; 2]), String> {
    let all: HashMap<&str, _> = labels(d).map(|(id, w, at)| (id, (&*w, *at))).collect();
    let mut home: Option<&Option<String>> = None;
    let mut corner: Option<[f64; 2]> = None;
    for id in ids {
        let (within, at) = (all.get(id.as_str())).ok_or_else(|| format!("no block `{id}`"))?;
        if *home.get_or_insert(within) != *within {
            return Err(format!("{id} is not on the same canvas as {}", ids[0]));
        }
        if let Some(a) = at {
            corner = Some(corner.map_or(*a, |c| [c[0].min(a[0]), c[1].min(a[1])]));
        }
    }
    Ok((home.cloned().flatten(), corner.unwrap_or_default()))
}

/// Put `ids` (blocks and boxes of one canvas) in a new box, which goes to `at` or to their top-left corner. With no `ids` the box
/// is empty and goes into `s.within`. The caller has checked that the id is free.
pub fn make(d: &mut Diagram, s: Subsystem, ids: &[String]) -> Result<(), String> {
    let title = titled(s.title.as_deref())?;
    let (home, corner) = common(d, ids)?;
    if !ids.is_empty() && s.within.is_some() && s.within != home {
        return Err("`in` is not the canvas that the blocks are on".into());
    }
    let within = home.or(s.within);
    check_in(d, within.as_deref())?;
    for (id, label, at) in labels(d) {
        if ids.iter().any(|x| x == id) {
            *label = Some(s.id.clone());
            *at = at.map(|a| [a[0] - corner[0], a[1] - corner[1]]);
        }
    }
    d.subsystems.push(Subsystem {
        title,
        within,
        at: s.at.or(Some(corner)),
        id: s.id,
    });
    Ok(())
}

/// Take box `id` away: what is in it goes to the canvas the box is on, where it was when the box was made.
pub fn dissolve(d: &mut Diagram, id: &str) -> Result<(), String> {
    let s = find(d, id)?.clone();
    d.subsystems.retain(|x| x.id != id);
    let [x, y] = s.at.unwrap_or_default();
    for (_, label, at) in labels(d) {
        if label.as_deref() == Some(id) {
            label.clone_from(&s.within);
            *at = at.map(|a| [a[0] + x, a[1] + y]);
        }
    }
    Ok(())
}

pub fn rename(d: &mut Diagram, id: &str, title: &str) -> Result<(), String> {
    let title = titled(Some(title))?;
    find(d, id)?.title = title;
    Ok(())
}

/// Move box `id`; false when there is no such box.
pub fn shift(d: &mut Diagram, id: &str, at: [f64; 2]) -> bool {
    find(d, id).map(|s| s.at = Some(at)).is_ok()
}

/// Take box `id` out with all that is in it, at any depth, and return the ids of its blocks; `None` when there is no such box.
pub fn cut(d: &mut Diagram, id: &str) -> Option<Vec<String>> {
    find(d, id).ok()?;
    let boxes = by_id(d);
    let inside = |within: &Option<String>| home(&boxes, within).iter().any(|s| s.id == id);
    let blocks = (d.blocks.iter().filter(|b| inside(&b.within)))
        .map(|b| b.id.clone())
        .collect();
    let gone: HashSet<String> = (d.subsystems.iter())
        .filter(|s| s.id == id || inside(&s.within))
        .map(|s| s.id.clone())
        .collect();
    d.subsystems.retain(|s| !gone.contains(&s.id));
    Some(blocks)
}

/// One canvas of a diagram. The first blocks of `d` are the blocks `blocks` of the whole diagram, the others stand for its boxes `boxes`.
pub struct View {
    pub d: Diagram,
    pub blocks: Vec<usize>,
    pub boxes: Vec<usize>,
}

/// What stands for block `b` on the canvas of `scope`: itself, the box it is in, or nothing when it is not in `scope`.
fn stand_in<'a>(
    boxes: &HashMap<&str, &'a Subsystem>,
    b: &'a Block,
    scope: Option<&str>,
) -> Option<&'a str> {
    let chain = home(boxes, &b.within);
    let depth = match scope {
        None => chain.len(),
        Some(s) => chain.iter().position(|x| x.id == s)?,
    };
    Some(depth.checked_sub(1).map_or(&b.id, |n| &chain[n].id))
}

/// The block that stands for a box; its one param is its rows of ports, for its size.
fn pseudo(d: &Diagram, s: &Subsystem, wires: &[Wire]) -> Block {
    let rows = port_rows(d, wires, &s.id) as f64;
    Block {
        id: s.id.clone(),
        ty: BOX.into(),
        within: None,
        params: BTreeMap::from([(ROWS.into(), Param::Num(rows))]),
        at: s.at,
        disabled: false,
    }
}

/// The canvas of box `scope` (the outer one without it) as a diagram of its own, for a layout: each box on it is one block of
/// the type `BOX`, and a wire to something in a box goes to `box.block.port`. A block or box whose label is broken is on the
/// outer canvas.
pub fn view(d: &Diagram, scope: Option<&str>) -> Result<View, String> {
    check_in(d, scope)?;
    let boxes = by_id(d);
    let stands: HashMap<&str, &str> = (d.blocks.iter())
        .filter_map(|b| Some((b.id.as_str(), stand_in(&boxes, b, scope)?)))
        .collect();
    let mine: Vec<usize> = (0..d.blocks.len())
        .filter(|&i| stand_in(&boxes, &d.blocks[i], scope) == Some(d.blocks[i].id.as_str()))
        .collect();
    let here = |i: &usize| {
        home(&boxes, &d.subsystems[*i].within)
            .first()
            .map(|x| x.id.as_str())
            == scope
    };
    let inner: Vec<usize> = (0..d.subsystems.len()).filter(here).collect();
    let end = |e: &str| -> (String, Option<&str>) {
        let id = e.split_once('.').map_or(e, |x| x.0);
        match stands.get(id) {
            Some(&s) if s != id => (format!("{s}.{e}"), Some(s)),
            s => (e.into(), s.copied()),
        }
    };
    let wires: Vec<Wire> = (d.wires.iter())
        .filter_map(|w| {
            let ((from, a), (to, b)) = (end(&w.from), end(&w.to));
            // a wire between two blocks of one box is not on this canvas
            (a.is_none() || a != b || from == w.from).then_some(Wire { from, to })
        })
        .collect();
    let blocks = (mine.iter().map(|&i| d.blocks[i].clone()))
        .chain(inner.iter().map(|&i| pseudo(d, &d.subsystems[i], &wires)))
        .collect();
    let shown = Diagram {
        blocks,
        wires,
        subsystems: vec![],
        ..d.clone()
    };
    Ok(View {
        d: shown,
        blocks: mine,
        boxes: inner,
    })
}

/// How many rows of ports box `id` of a view with these `wires` has: an input on the left and an output on the right share a
/// row, and a terminal, which a wire leaves on either side, has one of its own.
fn port_rows(d: &Diagram, wires: &[Wire], id: &str) -> usize {
    let ends: BTreeSet<&str> = (wires.iter().flat_map(|w| [&w.from, &w.to]))
        .filter_map(|e| e.split_once('.').filter(|x| x.0 == id).map(|x| x.1))
        .collect();
    let dir = |end: &str| {
        let (block, port) = end.split_once('.')?;
        let b = d.blocks.iter().find(|b| b.id == block)?;
        let ports = super::block_ports(d, b).ok()?;
        ports.iter().find(|(n, _)| n == port).map(|(_, p)| p.dir)
    };
    let count = |want: Option<Dir>| ends.iter().filter(|e| dir(e) == want).count();
    let (ins, outs) = (count(Some(Dir::In)), count(Some(Dir::Out)));
    ins.max(outs) + (ends.len() - ins - outs)
}
