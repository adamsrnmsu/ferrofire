//! Answering a READ: classify each object header, select the events it asks for, gather the static points, and pack both into
//! fragments of at most `MAX_APDU` bytes. Events come first, then static data, as opendnp3 writes them.

use super::app::{self, iin, Header, Range};
use super::db::{analog_object, binary_static, Events, Table, Typ};
use super::outstation::Device;
use std::collections::VecDeque;

/// One run of objects with a shared header.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Events (qualifier 0x28), oldest first: `(event id, index prefix + object bytes)`. Binary variation 3 needs a CTO first.
    Events {
        group: u8,
        var: u8,
        items: Vec<(u64, Vec<u8>)>,
    },
    /// Consecutive indices from `start` (qualifier 0x00, or 0x01 when `wide`), one entry per point. opendnp3 writes two-octet
    /// ranges for a type whenever that type has a point above index 255, whatever range the header covers.
    Static {
        group: u8,
        var: u8,
        start: u16,
        wide: bool,
        items: Vec<Vec<u8>>,
    },
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub blocks: VecDeque<Block>,
    /// Indications this answer adds: PARAMETER_ERROR when some asked-for index does not exist.
    pub iin: u16,
}

#[derive(Debug, PartialEq, Clone)]
enum Sel {
    All,
    Range(u32, u32),
    List(Vec<u32>),
}

#[derive(Debug, PartialEq)]
enum Action {
    Nothing,
    /// A variation that exists but cannot be read: IIN2.0 in the answer, which the other objects of the request still get.
    Unreadable,
    Class0,
    /// Select events: type and class (None = every one), variation (0 = default), most to select.
    Events(Option<Table>, Option<u8>, u8, usize),
    Static(Table, u8, Sel),
}

/// Variations of groups that have no points here and answer a READ with nothing (stock v2026.11.03, qa/conformance/dnp3/stock-grp.golden).
const EMPTY: &[(u8, &[u8])] = &[
    (3, &[0, 2]),
    (4, &[0, 1, 2, 3]),
    (20, &[0, 1, 2, 5, 6]),
    (21, &[0, 1, 2, 5, 6, 9, 10]),
    (22, &[0, 1, 2, 5, 6]),
    (23, &[0, 1, 2, 5, 6]),
    (50, &[4]),
];
/// Variations that exist but cannot be read (IIN2.0 NO_FUNC_CODE_SUPPORT); every other variation is an unknown object.
const UNREADABLE: &[(u8, &[u8])] = &[
    (3, &[1]),
    (10, &[1]),
    (12, &[0, 1]),
    (13, &[1, 2]),
    (41, &[0, 1, 2, 3, 4]),
    (50, &[1, 3]),
    (51, &[1, 2]),
    (52, &[1, 2]),
    (80, &[1]),
];

/// The static groups with points: `(group, type, output status, variations)`. g10v1 (packed) is not readable, see `UNREADABLE`.
const STATIC_GROUPS: [(u8, Typ, bool, &[u8]); 4] = [
    (1, Typ::Binary, false, &[0, 1, 2]),
    (10, Typ::Binary, true, &[0, 2]),
    (30, Typ::Analog, false, &[0, 1, 2, 3, 4, 5, 6]),
    (40, Typ::Analog, true, &[0, 1, 2, 3, 4]),
];
/// The event groups: `(group, type, output status, highest variation)`.
const EVENTS: [(u8, Typ, bool, u8); 4] = [
    (2, Typ::Binary, false, 3),
    (11, Typ::Binary, true, 2),
    (32, Typ::Analog, false, 8),
    (42, Typ::Analog, true, 8),
];

fn listed(t: &[(u8, &[u8])], group: u8, var: u8) -> bool {
    t.iter().any(|(g, v)| *g == group && v.contains(&var))
}

fn limit(range: &Range) -> Result<usize, u16> {
    match range {
        Range::All => Ok(usize::MAX),
        Range::Count(0) => Err(iin::PARAM_ERROR),
        Range::Count(n) => Ok(*n as usize),
        _ => Err(iin::NO_FUNC),
    }
}

fn static_sel(range: &Range) -> Result<Sel, u16> {
    match range {
        Range::All => Ok(Sel::All),
        Range::StartStop(a, b) => Ok(Sel::Range(*a, *b)),
        Range::Indices(v) => Ok(Sel::List(v.clone())),
        Range::Count(_) => Err(iin::NO_FUNC),
    }
}

fn class_action(var: u8, range: &Range) -> Result<Action, u16> {
    match var {
        1 => Ok(Action::Class0),
        2..=4 => Ok(Action::Events(None, Some(var - 1), 0, limit(range)?)),
        _ => Err(iin::UNKNOWN_OBJECT),
    }
}

/// Objects that exist in opendnp3 but have no points here, or cannot be read; anything else is unknown.
fn other_action(group: u8, var: u8) -> Result<Action, u16> {
    if listed(EMPTY, group, var) {
        Ok(Action::Nothing)
    } else if listed(UNREADABLE, group, var) {
        Ok(Action::Unreadable)
    } else {
        Err(iin::UNKNOWN_OBJECT)
    }
}

fn static_action(typ: Typ, out: bool, var: u8, range: &Range) -> Result<Action, u16> {
    Ok(Action::Static(Table { typ, out }, var, static_sel(range)?))
}

fn event_action(typ: Typ, out: bool, var: u8, range: &Range) -> Result<Action, u16> {
    Ok(Action::Events(
        Some(Table { typ, out }),
        None,
        var,
        limit(range)?,
    ))
}

fn classify(h: &Header) -> Result<Action, u16> {
    let (g, v) = (h.group, h.var);
    if g == 60 {
        return class_action(v, &h.range);
    }
    if let Some(&(_, typ, out, _)) = STATIC_GROUPS.iter().find(|s| s.0 == g && s.3.contains(&v)) {
        return static_action(typ, out, v, &h.range);
    }
    match EVENTS.iter().find(|e| e.0 == g && v <= e.3) {
        Some(&(_, typ, out, _)) => event_action(typ, out, v, &h.range),
        None => other_action(g, v),
    }
}

/// Parse a READ request's objects into actions. `Err` carries the indications of a request that is refused as a whole.
fn actions(objects: &[u8]) -> Result<Vec<Action>, u16> {
    let headers = app::read_headers(objects).map_err(|_| iin::PARAM_ERROR)?;
    let (mut ok, mut bad) = (vec![], 0);
    for h in &headers {
        match classify(h) {
            Ok(a) => ok.push(a),
            Err(e) => bad |= e,
        }
    }
    if bad == 0 {
        Ok(ok)
    } else {
        Err(bad)
    }
}

/// Class 0 reads every table: add the ones no loader has yet.
fn add_class0(out: &mut Vec<(Table, u8, Sel)>) {
    for (typ, o) in [
        (Typ::Binary, false),
        (Typ::Analog, false),
        (Typ::Binary, true),
        (Typ::Analog, true),
    ] {
        let t = Table { typ, out: o };
        if !out.iter().any(|l| l.0 == t) {
            out.push((t, 0, Sel::All));
        }
    }
}

/// An explicit header replaces a whole-type loader of its type (keeping its place), else adds a loader.
fn add_static(out: &mut Vec<(Table, u8, Sel)>, typ: Table, var: u8, sel: &Sel) {
    match out
        .iter_mut()
        .find(|l| l.0 == typ && l.2 == Sel::All && *sel == Sel::All)
    {
        Some(l) => l.1 = var,
        None => out.push((typ, var, sel.clone())),
    }
}

/// Static loaders in the order stock answers them whatever the request's: g1, g30, g10, g40 (probed, `stock-cfg`/`stock-nack`); the
/// loaders of one table keep their request order.
fn loaders(acts: &[Action]) -> Vec<(Table, u8, Sel)> {
    let mut out = vec![];
    for a in acts {
        match a {
            Action::Class0 => add_class0(&mut out),
            Action::Static(t, v, sel) => add_static(&mut out, *t, *v, sel),
            _ => {}
        }
    }
    out.sort_by_key(|l| usize::from(l.0.out) * 2 + l.0.typ as usize);
    out
}

/// Every point of a table as `(index, variation, object bytes)`; `var` 0 means each point's own default. Group 40 numbers its
/// variations 1 i32, 2 i16, 3 float, 4 double: group 30's 1, 2, 5, 6.
fn all_points(dev: &Device, t: Table, var: u8) -> Vec<(u16, u8, Vec<u8>)> {
    let pick = |default: u8| if var == 0 { default } else { var };
    match t.typ {
        Typ::Binary => dev
            .bin
            .iter()
            .filter(|(_, p)| p.input != t.out)
            .map(|(i, p)| (i.1, pick(p.svar), binary_static(pick(p.svar), p.flags)))
            .collect(),
        Typ::Analog => dev
            .ana
            .iter()
            .filter(|(_, p)| p.input != t.out)
            .map(|(i, p)| {
                let v = pick(p.svar);
                let wire = if t.out {
                    [0, 1, 2, 5, 6][usize::from(v)]
                } else {
                    v
                };
                (i.1, v, analog_object(wire, p.value, p.flags, None, false))
            })
            .collect(),
    }
}

/// How many distinct points a selection names, and whether an index is in it.
fn wanted(sel: &Sel, i: u16) -> bool {
    match sel {
        Sel::All => true,
        Sel::Range(a, b) => (*a..=*b).contains(&u32::from(i)),
        Sel::List(l) => l.contains(&u32::from(i)),
    }
}

fn asked(sel: &Sel, found: usize) -> usize {
    match sel {
        Sel::All => found,
        Sel::Range(a, b) => (*b - *a + 1) as usize,
        Sel::List(l) => {
            let mut s = l.clone();
            s.sort_unstable();
            s.dedup();
            s.len()
        }
    }
}

/// The points a loader addresses, and whether some asked-for index is missing.
fn gather(dev: &Device, t: Table, var: u8, sel: &Sel) -> (Vec<(u16, u8, Vec<u8>)>, bool) {
    if matches!(sel, Sel::Range(a, b) if b < a) {
        return (vec![], true);
    }
    let found: Vec<_> = all_points(dev, t, var)
        .into_iter()
        .filter(|(i, _, _)| wanted(sel, *i))
        .collect();
    let missing = found.len() != asked(sel, found.len());
    (found, missing)
}

/// Group consecutive indices that share a variation into blocks.
fn runs(t: Table, wide: bool, points: Vec<(u16, u8, Vec<u8>)>) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    let mut last: Option<(u16, u8)> = None;
    for (idx, var, bytes) in points {
        let extend = matches!(last, Some((i, v)) if i.checked_add(1) == Some(idx) && v == var);
        match (extend, out.last_mut()) {
            (true, Some(Block::Static { items, .. })) => items.push(bytes),
            _ => out.push(Block::Static {
                group: t.group(),
                var,
                start: idx,
                wide,
                items: vec![bytes],
            }),
        }
        last = Some((idx, var));
    }
    out
}

/// Events that are selected, in the order they happened, as blocks of one type and variation.
fn event_blocks(events: &Events) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    for (e, var) in events.selected() {
        let (g, item) = (e.table().event_group(), (e.id, e.encode(var)));
        match out.last_mut() {
            Some(Block::Events {
                group,
                var: v,
                items,
            }) if *group == g && *v == var => items.push(item),
            _ => out.push(Block::Events {
                group: g,
                var,
                items: vec![item],
            }),
        }
    }
    out
}

/// Plan the answer to a READ and select the events it asks for. A request that is refused as a whole selects nothing.
pub fn plan(dev: &mut Device, objects: &[u8]) -> Result<Plan, u16> {
    let acts = actions(objects)?;
    let mut flags = 0;
    for a in &acts {
        match a {
            Action::Events(typ, class, var, n) => {
                dev.events.select(*typ, *class, *var, *n);
            }
            Action::Unreadable => flags |= iin::NO_FUNC,
            _ => {}
        }
    }
    let mut blocks: VecDeque<Block> = event_blocks(&dev.events).into();
    for (t, var, sel) in loaders(&acts) {
        let (points, missing) = gather(dev, t, var, &sel);
        if missing {
            flags |= iin::PARAM_ERROR;
        }
        blocks.extend(runs(t, dev.max_index(t) > 255, points));
    }
    Ok(Plan { blocks, iin: flags })
}

const CTO: [u8; 10] = [0x33, 0x02, 0x07, 0x01, 0, 0, 0, 0, 0, 0];

fn header_len(block: &Block) -> usize {
    match block {
        Block::Events {
            group: 2, var: 3, ..
        } => CTO.len() + 5,
        Block::Events { .. } => 5,
        Block::Static { wide, .. } => 3 + if *wide { 4 } else { 2 },
    }
}

fn len(block: &Block) -> usize {
    match block {
        Block::Events { items, .. } => items.len(),
        Block::Static { items, .. } => items.len(),
    }
}

fn item_sizes(block: &Block) -> Box<dyn Iterator<Item = usize> + '_> {
    match block {
        Block::Events { items, .. } => Box::new(items.iter().map(|i| i.1.len())),
        Block::Static { items, .. } => Box::new(items.iter().map(Vec::len)),
    }
}

/// How many leading entries of `block` fit in `space` bytes with their header (binary variation 1 packs eight to the octet).
fn fit(block: &Block, space: usize) -> usize {
    let packed = matches!(
        block,
        Block::Static {
            group: 1 | 10,
            var: 1,
            ..
        }
    );
    let (mut used, mut k) = (0, 0);
    for (i, size) in item_sizes(block).enumerate() {
        used += size;
        let data = if packed { (i + 1).div_ceil(8) } else { used };
        if header_len(block) + data > space {
            break;
        }
        k = i + 1;
    }
    k
}

/// The first `k` entries of `block` as bytes (events: the ids too), and the rest of the block.
fn emit(block: Block, k: usize) -> (Vec<u8>, Vec<u64>, Option<Block>) {
    let whole = k == len(&block);
    match block {
        Block::Events {
            group,
            var,
            mut items,
        } => {
            let rest = items.split_off(k);
            let mut out = if (group, var) == (2, 3) {
                CTO.to_vec()
            } else {
                vec![]
            };
            out.extend_from_slice(&[group, var, 0x28]);
            out.extend_from_slice(&(k as u16).to_le_bytes());
            let ids = items.iter().map(|i| i.0).collect();
            items.iter().for_each(|i| out.extend_from_slice(&i.1));
            (
                out,
                ids,
                (!whole).then_some(Block::Events {
                    group,
                    var,
                    items: rest,
                }),
            )
        }
        Block::Static {
            group,
            var,
            start,
            wide,
            mut items,
        } => {
            let rest = items.split_off(k);
            let stop = usize::from(start) + k - 1;
            let mut out = vec![group, var, u8::from(wide)];
            let put = |out: &mut Vec<u8>, v: usize| {
                out.push(v as u8);
                if wide {
                    out.push((v >> 8) as u8);
                }
            };
            put(&mut out, usize::from(start));
            put(&mut out, stop);
            if matches!((group, var), (1 | 10, 1)) {
                let mut bytes = vec![0u8; k.div_ceil(8)];
                items
                    .iter()
                    .enumerate()
                    .for_each(|(i, e)| bytes[i / 8] |= (e[0] & 1) << (i % 8));
                out.extend(bytes);
            } else {
                items.iter().for_each(|e| out.extend_from_slice(e));
            }
            let next = start.wrapping_add(k as u16);
            (
                out,
                vec![],
                (!whole).then_some(Block::Static {
                    group,
                    var,
                    start: next,
                    wide,
                    items: rest,
                }),
            )
        }
    }
}

/// Fill one fragment's object area (at most `space` bytes) from the front of `blocks`. Returns the bytes and the ids of the
/// events written.
pub fn pack(blocks: &mut VecDeque<Block>, mut space: usize) -> (Vec<u8>, Vec<u64>) {
    let (mut out, mut ids) = (vec![], vec![]);
    while let Some(block) = blocks.pop_front() {
        let k = fit(&block, space);
        if k == 0 {
            blocks.push_front(block);
            break;
        }
        let (bytes, written, rest) = emit(block, k);
        space -= bytes.len();
        out.extend(bytes);
        ids.extend(written);
        if let Some(r) = rest {
            blocks.push_front(r);
            break;
        }
    }
    (out, ids)
}
