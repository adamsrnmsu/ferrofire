//! The `one_line` layout for power diagrams: bus bars in rows, generators above and loads below their bar, lines and
//! transformers between the rows with their breaker beside them. Rows go by `base_kv` (high first), then by distance
//! from the generator buses. Everything that is not part of the network sits to the right, laid out `layered`.

use super::{edges, layered, size, snap, sweep, Direction, BAR_H, BLOCK_H, BLOCK_W, COL_GAP, GRID};
use crate::model::diagram::{num, power, text, Diagram};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Generator band plus the gap above the bar: the bar's offset in its row.
const BAND: f64 = BLOCK_H + 30.0;
/// A load sits this far below the bar's top.
const LOAD_DY: f64 = BAR_H + 30.0;
/// The band of lines and transformers, from the top of the row: generators, bar, loads, a gap.
const LINE_DY: f64 = BAND + LOAD_DY + BLOCK_H + 60.0;
/// One bus row: the line band and a gap on top of that.
const PITCH: f64 = LINE_DY + BLOCK_H + 60.0;
const BREAKER_DX: f64 = BLOCK_W + 20.0;

type Placed = Vec<(usize, [f64; 2])>;

/// Which devices hang on which bus, and which buses a line or transformer joins.
#[derive(Default)]
struct Net {
    /// A unit (generator or forming inverter) or load block to its bus.
    dev: BTreeMap<usize, usize>,
    /// A line or transformer to the (first two) buses it is wired to, in wire order.
    ends: BTreeMap<usize, Vec<usize>>,
}

fn net(d: &Diagram, nodes: &[usize]) -> Net {
    let mut n = Net::default();
    for (a, b) in edges(d, nodes) {
        for (bus, other) in [(a, b), (b, a)] {
            if d.blocks[bus].ty != "bus" {
                continue;
            }
            match d.blocks[other].ty.as_str() {
                "generator" | "load" => {
                    n.dev.entry(other).or_insert(bus);
                }
                "inverter" if power::is_forming(&d.blocks[other]) => {
                    n.dev.entry(other).or_insert(bus);
                }
                "line" | "transformer" => {
                    let e = n.ends.entry(other).or_default();
                    if !e.contains(&bus) {
                        e.push(bus);
                    }
                }
                _ => {}
            }
        }
    }
    n.ends.retain(|_, e| e.len() >= 2);
    n
}

type Adj = BTreeMap<usize, Vec<usize>>;

fn adjacency(n: &Net) -> Adj {
    let mut adj = Adj::new();
    for e in n.ends.values() {
        adj.entry(e[0]).or_default().push(e[1]);
        adj.entry(e[1]).or_default().push(e[0]);
    }
    adj
}

fn bfs(adj: &Adj, roots: &[usize], dist: &mut HashMap<usize, usize>) {
    let mut queue = VecDeque::new();
    for &r in roots {
        if dist.insert(r, 0).is_none() {
            queue.push_back(r);
        }
    }
    while let Some(u) = queue.pop_front() {
        for &v in adj.get(&u).into_iter().flatten() {
            if !dist.contains_key(&v) {
                dist.insert(v, dist[&u] + 1);
                queue.push_back(v);
            }
        }
    }
}

/// Steps from the nearest root over lines and transformers. The roots are the buses with a unit; an island
/// without one gets its slack bus, or else its lowest `number`.
fn distances(d: &Diagram, buses: &[usize], n: &Net, adj: &Adj) -> HashMap<usize, usize> {
    let gen_bus: HashSet<usize> = (n.dev.iter())
        .filter(|(&dv, _)| power::is_unit(&d.blocks[dv]))
        .map(|(_, &b)| b)
        .collect();
    let mut roots: Vec<usize> = (buses.iter().copied())
        .filter(|b| gen_bus.contains(b))
        .collect();
    let mut dist = HashMap::new();
    let rank = |&b: &usize| {
        let blk = &d.blocks[b];
        (text(blk, "type") != Some("slack"), num(blk, "number"))
    };
    loop {
        bfs(adj, &roots, &mut dist);
        let next = (buses.iter())
            .filter(|b| !dist.contains_key(b))
            .min_by(|a, b| {
                let (ra, rb) = (rank(a), rank(b));
                let n = |x: Option<f64>| x.unwrap_or(f64::MAX);
                ra.0.cmp(&rb.0).then(n(ra.1).total_cmp(&n(rb.1)))
            });
        match next {
            Some(&r) => roots = vec![r],
            None => return dist,
        }
    }
}

/// Bus rows, top down: voltage level high to low, and inside one level by distance from the generators.
fn rows(d: &Diagram, buses: &[usize], dist: &HashMap<usize, usize>) -> Vec<Vec<usize>> {
    let kv = |b: usize| num(&d.blocks[b], "base_kv").unwrap_or(0.0);
    let mut sorted = buses.to_vec();
    sorted.sort_by(|&a, &b| kv(b).total_cmp(&kv(a)).then(dist[&a].cmp(&dist[&b])));
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut prev = None;
    for b in sorted {
        let key = (kv(b).to_bits(), dist[&b]);
        match rows.last_mut() {
            Some(r) if prev == Some(key) => r.push(b),
            _ => rows.push(vec![b]),
        }
        prev = Some(key);
    }
    rows
}

/// The lowest bus index of the island each bus belongs to.
fn islands(buses: &[usize], adj: &Adj) -> HashMap<usize, usize> {
    let mut isl = HashMap::new();
    for &b in buses {
        if !isl.contains_key(&b) {
            let mut seen = HashMap::new();
            bfs(adj, &[b], &mut seen);
            let root = seen.keys().copied().min().unwrap_or(b);
            isl.extend(seen.into_keys().map(|k| (k, root)));
        }
    }
    isl
}

/// 4 down/up barycentre sweeps over the buses each bus is joined to; ties keep the current order. Each island ends
/// up contiguous in its row.
fn order(rows: &mut [Vec<usize>], adj: &Adj, isl: &HashMap<usize, usize>) {
    let row_of: HashMap<usize, usize> = (rows.iter().enumerate())
        .flat_map(|(r, row)| row.iter().map(move |&b| (b, r)))
        .collect();
    let mut rank: HashMap<usize, f64> = HashMap::new();
    let ranked = |row: &[usize], rank: &mut HashMap<usize, f64>| {
        row.iter().enumerate().for_each(|(k, &b)| {
            rank.insert(b, k as f64);
        })
    };
    rows.iter().for_each(|row| ranked(row, &mut rank));
    for _ in 0..4 {
        for (l, up) in sweep(rows.len()) {
            let near = |b: usize| {
                let ns: Vec<f64> = (adj.get(&b).into_iter().flatten())
                    .filter(|n| if up { row_of[n] < l } else { row_of[n] > l })
                    .map(|n| rank[n])
                    .collect();
                if ns.is_empty() {
                    rank[&b]
                } else {
                    ns.iter().sum::<f64>() / ns.len() as f64
                }
            };
            let key: HashMap<usize, f64> = rows[l].iter().map(|&b| (b, near(b))).collect();
            rows[l].sort_by(|a, b| key[a].total_cmp(&key[b]).then(rank[a].total_cmp(&rank[b])));
            ranked(&rows[l], &mut rank);
        }
    }
    rows.iter_mut().for_each(|r| r.sort_by_key(|b| isl[b])); // stable: the order inside an island stays
}

/// `devs` spread along a slot of width `sw` starting at `x`, `y` for all of them, on the grid.
fn spread(devs: &[usize], x: f64, sw: f64, y: f64, out: &mut Placed) {
    let n = devs.len() as f64;
    let pitch = (sw / n / GRID).floor() * GRID;
    let off = snap((sw - n * pitch) / 2.0) + snap((pitch - BLOCK_W) / 2.0);
    for (k, &dv) in devs.iter().enumerate() {
        out.push((dv, [x + off + k as f64 * pitch, y]));
    }
}

/// The bars and the devices on them, row by row; returns each bus's bar centre and row.
fn bars(
    d: &Diagram,
    n: &Net,
    rows: &[Vec<usize>],
    out: &mut Placed,
) -> HashMap<usize, (f64, usize)> {
    let mut on: BTreeMap<usize, [Vec<usize>; 2]> = BTreeMap::new(); // bus -> [generators, loads]
    for (&dv, &bus) in &n.dev {
        on.entry(bus).or_default()[usize::from(d.blocks[dv].ty == "load")].push(dv);
    }
    let w: HashMap<usize, f64> = (rows.iter().flatten())
        .map(|&b| (b, size(d, &d.blocks[b])[0]))
        .collect();
    let bar = |b: usize| w[&b];
    let slot = |b: usize| {
        let most = on.get(&b).map_or(0, |v| v[0].len().max(v[1].len()));
        bar(b).max(BLOCK_W * most as f64)
    };
    let width = |row: &Vec<usize>| {
        row.iter().map(|&b| slot(b)).sum::<f64>() + COL_GAP * row.len().saturating_sub(1) as f64
    };
    let widest = rows.iter().map(width).fold(0.0, f64::max);
    let mut centre = HashMap::new();
    for (r, row) in rows.iter().enumerate() {
        let top = r as f64 * PITCH;
        let mut x = snap((widest - width(row)) / 2.0);
        for &b in row {
            let (sw, bx) = (slot(b), x + snap((slot(b) - bar(b)) / 2.0));
            out.push((b, [bx, top + BAND]));
            centre.insert(b, (bx + bar(b) / 2.0, r));
            for (k, dy) in [(0, 0.0), (1, BAND + LOAD_DY)] {
                let devs = on.get(&b).map_or(&[][..], |v| &v[k][..]);
                if !devs.is_empty() {
                    spread(devs, x, sw, top + dy, out);
                }
            }
            x += sw + COL_GAP;
        }
    }
    centre
}

/// Lines and transformers at the midpoint of their buses in the band under the upper one, each with the breaker that
/// names it in `on` beside it. Neighbours in a band are pushed right until they clear each other.
fn links(
    d: &Diagram,
    nodes: &[usize],
    n: &Net,
    centre: &HashMap<usize, (f64, usize)>,
    out: &mut Placed,
) {
    let mut breaker: BTreeMap<usize, usize> = BTreeMap::new();
    for &b in nodes.iter().filter(|&&b| d.blocks[b].ty == "breaker") {
        let on = text(&d.blocks[b], "on");
        let line = n
            .ends
            .keys()
            .find(|&&l| Some(d.blocks[l].id.as_str()) == on);
        if let Some(&l) = line {
            breaker.entry(l).or_insert(b);
        }
    }
    let mut want: Vec<(f64, f64, usize)> = n
        .ends
        .iter()
        .map(|(&l, e)| {
            let ((c0, r0), (c1, r1)) = (centre[&e[0]], centre[&e[1]]);
            (
                r0.min(r1) as f64 * PITCH + LINE_DY,
                (c0 + c1) / 2.0 - BLOCK_W / 2.0,
                l,
            )
        })
        .collect();
    want.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    let mut end = (f64::NAN, f64::MIN); // the band of the last line and where it ends
    for (y, x, l) in want {
        let x = if end.0 == y { x.max(end.1 + GRID) } else { x };
        out.push((l, [x, y]));
        end = (y, x + BLOCK_W);
        if let Some(&b) = breaker.get(&l) {
            out.push((b, [x + BREAKER_DX, y]));
            end.1 = x + BREAKER_DX + BLOCK_W;
        }
    }
}

/// Positions for the power blocks among `nodes` as a one-line diagram, and for the rest to their right. One position
/// per node, in block order.
pub fn one_line(d: &Diagram, nodes: &[usize]) -> Placed {
    let buses: Vec<usize> = (nodes.iter().copied())
        .filter(|&i| d.blocks[i].ty == "bus")
        .collect();
    let n = net(d, nodes);
    let adj = adjacency(&n);
    let dist = distances(d, &buses, &n, &adj);
    let mut rows = rows(d, &buses, &dist);
    order(&mut rows, &adj, &islands(&buses, &adj));
    let mut out = vec![];
    let centre = bars(d, &n, &rows, &mut out);
    links(d, nodes, &n, &centre, &mut out);
    // top-left at the origin, which is what `anchor` assumes
    let min = (out.iter()).fold([f64::MAX; 2], |m, (_, p)| [m[0].min(p[0]), m[1].min(p[1])]);
    if !out.is_empty() {
        out.iter_mut()
            .for_each(|(_, p)| *p = [p[0] - min[0], p[1] - min[1]]);
    }
    let done: HashSet<usize> = out.iter().map(|&(i, _)| i).collect();
    let rest: Vec<usize> = nodes
        .iter()
        .copied()
        .filter(|i| !done.contains(i))
        .collect();
    let right = (out.iter())
        .map(|&(i, p)| p[0] + size(d, &d.blocks[i])[0] + COL_GAP)
        .fold(0.0, f64::max);
    let at = layered(d, &rest, &edges(d, &rest), Direction::Lr);
    out.extend(
        rest.into_iter()
            .zip(at)
            .map(|(i, p)| (i, [p[0] + right, p[1]])),
    );
    out.sort_by_key(|&(i, _)| i);
    out
}
