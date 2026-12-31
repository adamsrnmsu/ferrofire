//! Automatic layouts: pure functions from a diagram to new `at` positions. Wires that do not resolve are ignored,
//! so a half-built diagram arranges without an error. Ties break by block order; nothing here depends on hash order.

use super::{boxes, find_type, Block, Diagram};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

mod flow;
mod force;
mod geographic;
mod one_line;
mod subsystem;

/// Block indices with their new top-left corners.
type Placed = Vec<(usize, [f64; 2])>;

pub const BLOCK_W: f64 = 160.0;
pub const BLOCK_H: f64 = 64.0;
pub const BAR_H: f64 = 24.0;
/// A box is this wide, and has a head this high and a row this high for each port.
pub const BOX_W: f64 = 200.0;
pub const BOX_HEAD: f64 = 60.0;
pub const BOX_ROW: f64 = 20.0;
pub const GRID: f64 = 20.0;
pub const COL_GAP: f64 = 80.0;
pub const ROW_GAP: f64 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    OneLine,
    Layered,
    Flow,
    Geographic,
    Subsystem,
    Force,
}

/// The layout names, as they appear on the wire.
pub const LAYOUTS: [&str; 6] = [
    "one_line",
    "layered",
    "flow",
    "geographic",
    "subsystem",
    "force",
];

/// `Some(message)` when `name` is not a layout.
pub fn unknown_layout(name: &str) -> Option<String> {
    (!LAYOUTS.contains(&name))
        .then(|| format!("unknown layout `{name}` (use {})", LAYOUTS.join(", ")))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Inputs left, outputs right.
    #[default]
    Lr,
    /// Inputs top, outputs bottom.
    Tb,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArrangeRequest {
    pub layout: Layout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    /// The box whose canvas to arrange; the outer canvas without it. A box counts as one block.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coords: Option<BTreeMap<String, [f64; 2]>>,
}

/// The nominal size of a block as drawn: a `bus` is a bar as wide as its terminal wires need, the rest are boxes.
pub fn size(d: &Diagram, b: &Block) -> [f64; 2] {
    if b.ty == boxes::BOX {
        let rows = super::num(b, boxes::ROWS).unwrap_or(0.0);
        return [BOX_W, BOX_HEAD + BOX_ROW * rows];
    }
    if find_type(b).map_or(true, |t| t.shape != Some("bar")) {
        return [BLOCK_W, BLOCK_H];
    }
    let t = format!("{}.t", b.id);
    let n = d.wires.iter().filter(|w| w.from == t || w.to == t).count();
    [BLOCK_W.max(120.0 * n as f64), BAR_H]
}

/// New positions for the blocks an arrange changes, in block order. Blocks that stay where they are are left out.
/// By block index, which stays unambiguous when a hand-edited file repeats a block id.
pub fn arrange_at(d: &Diagram, req: &ArrangeRequest) -> Result<Vec<(usize, [f64; 2])>, String> {
    if req.coords.is_some() && req.layout != Layout::Geographic {
        return Err("coords only apply to the geographic layout".into());
    }
    let nodes = select(d, req.ids.as_deref())?;
    let dir = req.direction.unwrap_or_default();
    let mut placed = place(d, req, &nodes, dir)?;
    let fixed = match req.ids {
        None => vec![],
        Some(_) => anchor(d, &nodes, &mut placed),
    };
    clear(&mut placed, &fixed, d, req.layout, dir);
    Ok(placed
        .into_iter()
        .filter(|&(i, p)| d.blocks[i].at != Some(p))
        .collect())
}

/// The layout `req` asks for, over `nodes`.
fn place(
    d: &Diagram,
    req: &ArrangeRequest,
    nodes: &[usize],
    dir: Direction,
) -> Result<Placed, String> {
    Ok(match req.layout {
        Layout::Layered => {
            let at = layered(d, nodes, &edges(d, nodes), dir);
            nodes.iter().copied().zip(at).collect()
        }
        Layout::OneLine => one_line::one_line(d, nodes),
        Layout::Flow => flow::flow(d, nodes, dir),
        Layout::Geographic => geographic::geographic(d, nodes, req.coords.as_ref())?,
        Layout::Subsystem => subsystem::subsystem(d, nodes, dir),
        Layout::Force => force::force(d, nodes)?,
    })
}

/// Snap to the grid and push overlaps apart; `one_line` (and `subsystem`, which holds a `one_line` region) keeps its
/// exact distances and only gets the push.
fn clear(
    placed: &mut [(usize, [f64; 2])],
    fixed: &[(usize, [f64; 2])],
    d: &Diagram,
    layout: Layout,
    dir: Direction,
) {
    match layout {
        Layout::OneLine => separate(placed, fixed, d, Direction::Lr), // one_line has no direction
        Layout::Subsystem => separate(placed, fixed, d, dir),
        _ => settle(placed, fixed, d, dir),
    }
}

/// The block indices to arrange, in block order: all, or the ones `ids` names.
fn select(d: &Diagram, ids: Option<&[String]>) -> Result<Vec<usize>, String> {
    let Some(ids) = ids else {
        return Ok((0..d.blocks.len()).collect());
    };
    if let Some(z) = ids.iter().find(|i| !d.blocks.iter().any(|b| &b.id == *i)) {
        return Err(format!("unknown block `{z}` in ids"));
    }
    let chosen = |i: &usize| ids.contains(&d.blocks[*i].id);
    Ok((0..d.blocks.len()).filter(chosen).collect())
}

/// Move a laid-out selection to its old top-left corner (the origin when none of it had a position) and return the
/// blocks outside it that have a position, which stay where they are.
fn anchor(
    d: &Diagram,
    nodes: &[usize],
    placed: &mut [(usize, [f64; 2])],
) -> Vec<(usize, [f64; 2])> {
    let old = nodes.iter().filter_map(|&i| d.blocks[i].at);
    let [ox, oy] = old
        .fold(None, |m: Option<[f64; 2]>, a| {
            Some(m.map_or(a, |m| [m[0].min(a[0]), m[1].min(a[1])]))
        })
        .unwrap_or([0.0, 0.0]);
    for (_, p) in placed.iter_mut() {
        *p = [p[0] + ox, p[1] + oy];
    }
    (0..d.blocks.len())
        .filter(|i| !nodes.contains(i))
        .filter_map(|i| Some((i, d.blocks[i].at?)))
        .collect()
}

/// The wires among `nodes` as `(from, to)` block indices; wires with an end that does not resolve, and self loops,
/// are dropped.
fn edges(d: &Diagram, nodes: &[usize]) -> Vec<(usize, usize)> {
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for &i in nodes {
        by_id.entry(d.blocks[i].id.as_str()).or_insert(i);
    }
    let end = |s: &str| by_id.get(s.split_once('.').map_or(s, |(b, _)| b)).copied();
    (d.wires.iter())
        .filter_map(|w| Some((end(&w.from)?, end(&w.to)?)))
        .filter(|(a, b)| a != b)
        .collect()
}

/// Move `placed` so its top-left corner is the origin, which is what `anchor` assumes.
fn normalise(placed: &mut Placed) {
    let min = (placed.iter()).fold([f64::MAX; 2], |m, (_, p)| [m[0].min(p[0]), m[1].min(p[1])]);
    placed
        .iter_mut()
        .for_each(|(_, p)| *p = [p[0] - min[0], p[1] - min[1]]);
}

/// The right edge of the placed blocks.
fn right_edge(sizes: &[[f64; 2]], placed: &Placed) -> f64 {
    (placed.iter())
        .map(|&(i, p)| p[0] + sizes[i][0])
        .fold(0.0, f64::max)
}

/// The size of every block, in block order; computed once, because a bus scans every wire.
fn sizes(d: &Diagram) -> Vec<[f64; 2]> {
    d.blocks.iter().map(|b| size(d, b)).collect()
}

/// A top-left corner and a size.
type Rect = ([f64; 2], [f64; 2]);

/// Rectangles filed by the 256 x 256 cells they cover, so an overlap test only looks at its own cells.
#[derive(Default)]
struct Buckets(HashMap<(i64, i64), Vec<Rect>>);

impl Buckets {
    fn cells(r: Rect) -> impl Iterator<Item = (i64, i64)> {
        let c = |v: f64| (v / 256.0).floor() as i64;
        let (x, y) = (
            (c(r.0[0])..=c(r.0[0] + r.1[0])),
            (c(r.0[1])..=c(r.0[1] + r.1[1])),
        );
        x.flat_map(move |x| y.clone().map(move |y| (x, y)))
    }
    fn add(&mut self, r: Rect) {
        for c in Self::cells(r) {
            self.0.entry(c).or_default().push(r);
        }
    }
    fn hit(&self, r: Rect) -> bool {
        Self::cells(r).any(|c| {
            self.0
                .get(&c)
                .is_some_and(|v| v.iter().any(|&o| overlaps(r, o)))
        })
    }
}

/// Place every node in `nodes` that is wired, directly or through other unplaced nodes, to a placed one, next to its
/// neighbour: `spot(anchor position, anchor size, whether the node drives the anchor, step)` names the place, and
/// `step` counts up from 0 until the spot is free. Nodes with no such path stay unplaced.
fn attach(
    d: &Diagram,
    nodes: &[usize],
    placed: &mut Placed,
    spot: impl Fn([f64; 2], [f64; 2], bool, usize) -> [f64; 2],
) {
    let mut adj = vec![vec![]; d.blocks.len()];
    for (a, b) in edges(d, nodes) {
        adj[a].push((b, false));
        adj[b].push((a, true)); // `a` drives `b`
    }
    let sz = sizes(d);
    let mut pos: HashMap<usize, [f64; 2]> = placed.iter().copied().collect();
    let mut rects = Buckets::default();
    placed.iter().for_each(|&(i, p)| rects.add((p, sz[i])));
    let mut queue: VecDeque<usize> = placed.iter().map(|&(i, _)| i).collect();
    queue.make_contiguous().sort_unstable();
    while let Some(u) = queue.pop_front() {
        let (up, us) = (pos[&u], sz[u]);
        for &(v, drives) in &adj[u] {
            if pos.contains_key(&v) {
                continue;
            }
            let s = sz[v];
            let p = (0..)
                .map(|step| spot(up, us, drives, step))
                .find(|&p| !rects.hit((p, s)))
                .expect("a spot moves outward until it is free");
            pos.insert(v, p);
            rects.add((p, s));
            placed.push((v, p));
            queue.push_back(v);
        }
    }
}

fn snap(v: f64) -> f64 {
    (v / GRID).round() * GRID + 0.0 // + 0.0 turns -0.0 into 0.0
}

fn snap_up(v: f64) -> f64 {
    (v / GRID).ceil() * GRID + 0.0
}

fn overlaps(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> bool {
    a.0[0] < b.0[0] + b.1[0]
        && b.0[0] < a.0[0] + a.1[0]
        && a.0[1] < b.0[1] + b.1[1]
        && b.0[1] < a.0[1] + a.1[1]
}

/// Snap `placed` to the grid, then push blocks that overlap another right (`Lr`) or down (`Tb`) until no two
/// rectangles intersect. `fixed` blocks never move. Blocks are handled in position order, so the result does not
/// depend on the order of `placed`.
// ponytail: every block is checked against all earlier ones (O(n^2)); a sweep line if 10,000 blocks get slow.
pub fn settle(
    placed: &mut [(usize, [f64; 2])],
    fixed: &[(usize, [f64; 2])],
    d: &Diagram,
    dir: Direction,
) {
    for (_, p) in placed.iter_mut() {
        *p = [snap(p[0]), snap(p[1])];
    }
    separate(placed, fixed, d, dir);
}

/// `settle` without the snap: only push overlapping blocks apart.
fn separate(
    placed: &mut [(usize, [f64; 2])],
    fixed: &[(usize, [f64; 2])],
    d: &Diagram,
    dir: Direction,
) {
    let sizes = sizes(d);
    let rect = |i: usize, p: [f64; 2]| (p, sizes[i]);
    let mut taken: Vec<([f64; 2], [f64; 2])> = fixed.iter().map(|&(i, p)| rect(i, p)).collect();
    let mut order: Vec<usize> = (0..placed.len()).collect();
    order.sort_by(|&a, &b| {
        let key = |k: usize| {
            let (i, p) = placed[k];
            match dir {
                Direction::Lr => (p[0], p[1], i),
                Direction::Tb => (p[1], p[0], i),
            }
        };
        let (ka, kb) = (key(a), key(b));
        ka.0.total_cmp(&kb.0)
            .then(ka.1.total_cmp(&kb.1))
            .then(ka.2.cmp(&kb.2))
    });
    for k in order {
        let (i, mut p) = placed[k];
        while let Some(&(rp, rs)) = taken.iter().find(|&&t| overlaps(rect(i, p), t)) {
            match dir {
                Direction::Lr => p[0] = snap_up(rp[0] + rs[0]),
                Direction::Tb => p[1] = snap_up(rp[1] + rs[1]),
            }
        }
        taken.push(rect(i, p));
        placed[k].1 = p;
    }
}

/// Sugiyama layout of `nodes` (block indices) joined by `edges` (block index pairs, `from` to `to`). One position
/// per node, in `nodes` order. Cycles are broken by reversing DFS back-edges, layers come from the longest path,
/// long edges get dummy nodes, 4 down/up barycentre sweeps order each layer, then the order axis is aligned to the
/// median of the neighbours. Separate components sit side by side, left to right, in block order.
pub fn layered(
    d: &Diagram,
    nodes: &[usize],
    edges: &[(usize, usize)],
    dir: Direction,
) -> Vec<[f64; 2]> {
    let ext = nodes.iter().map(|&b| size(d, &d.blocks[b])).collect();
    layered_sized(nodes, edges, dir, ext)
}

/// `layered` with the room each node takes up (`ext`, in `nodes` order) given instead of read from the blocks.
pub fn layered_sized(
    nodes: &[usize],
    edges: &[(usize, usize)],
    dir: Direction,
    ext: Vec<[f64; 2]>,
) -> Vec<[f64; 2]> {
    let n = nodes.len();
    let local: HashMap<usize, usize> = nodes.iter().enumerate().map(|(l, &b)| (b, l)).collect();
    let es: BTreeSet<(usize, usize)> = (edges.iter())
        .filter_map(|&(a, b)| Some((*local.get(&a)?, *local.get(&b)?)))
        .filter(|(a, b)| a != b)
        .collect();
    let mut adj = vec![vec![]; n];
    let mut comp: Vec<usize> = (0..n).collect(); // union-find over the undirected graph
    for &(a, b) in &es {
        adj[a].push(b);
        let (ra, rb) = (root(&mut comp, a), root(&mut comp, b));
        comp[ra.max(rb)] = ra.min(rb);
    }
    let mut at = vec![[0.0; 2]; n];
    let mut cursor = 0.0;
    let roots: Vec<usize> = (0..n).map(|i| root(&mut comp, i)).collect();
    for r in (0..n).filter(|&i| roots[i] == i) {
        let members: Vec<usize> = (0..n).filter(|&i| roots[i] == r).collect();
        let pos = component(&members, &adj, &ext, dir);
        let right = (members.iter().zip(&pos)).fold(0.0f64, |m, (&i, p)| m.max(p[0] + ext[i][0]));
        for (&i, p) in members.iter().zip(pos) {
            at[i] = [p[0] + cursor, p[1]];
        }
        cursor += right + COL_GAP;
    }
    at
}

fn root(comp: &mut [usize], mut i: usize) -> usize {
    while comp[i] != i {
        comp[i] = comp[comp[i]];
        i = comp[i];
    }
    i
}

/// The layered graph of one component: real nodes `0..m` and the dummies after them.
struct Graph {
    /// Layer of each node.
    lay: Vec<usize>,
    up: Vec<Vec<usize>>,
    down: Vec<Vec<usize>>,
    /// The nodes of each layer, in order.
    rows: Vec<Vec<usize>>,
}

/// The layers of one sweep with whether to look up: layers `1..` looking up, then `..last` looking down.
fn sweep(depth: usize) -> Vec<(usize, bool)> {
    let down = (0..depth.saturating_sub(1)).rev().map(|l| (l, false));
    (1..depth).map(|l| (l, true)).chain(down).collect()
}

/// One connected component: positions of `members` (local indices), top-left at the origin.
fn component(
    members: &[usize],
    adj: &[Vec<usize>],
    ext: &[[f64; 2]],
    dir: Direction,
) -> Vec<[f64; 2]> {
    let dag = break_cycles(members, adj);
    let layer = longest_path(members.len(), &dag);
    let mut g = with_dummies(&layer, &dag);
    order(&mut g);
    let sizes: Vec<[f64; 2]> = members.iter().map(|&i| ext[i]).collect();
    coordinates(&g, &sizes, dir)
}

/// The edges among `members` (local indices into `adj`) as indices into `members`, with the back-edges of a DFS in
/// block order reversed.
fn break_cycles(members: &[usize], adj: &[Vec<usize>]) -> BTreeSet<(usize, usize)> {
    let at: HashMap<usize, usize> = members.iter().enumerate().map(|(k, &i)| (i, k)).collect();
    let mut state = vec![0u8; members.len()];
    let mut dag = BTreeSet::new();
    for s in 0..members.len() {
        if state[s] != 0 {
            continue;
        }
        state[s] = 1;
        let mut stack = vec![(s, 0usize)];
        while let Some(&mut (u, ref mut next)) = stack.last_mut() {
            let outs = &adj[members[u]];
            if *next == outs.len() {
                state[u] = 2;
                stack.pop();
                continue;
            }
            let v = at[&outs[*next]];
            *next += 1;
            dag.insert(if state[v] == 1 { (v, u) } else { (u, v) });
            if state[v] == 0 {
                state[v] = 1;
                stack.push((v, 0));
            }
        }
    }
    dag
}

/// Layer of each of `m` nodes: the longest path from a source.
fn longest_path(m: usize, dag: &BTreeSet<(usize, usize)>) -> Vec<usize> {
    let mut layer = vec![0usize; m];
    let mut indeg = vec![0usize; m];
    let mut out = vec![vec![]; m];
    for &(a, b) in dag {
        out[a].push(b);
        indeg[b] += 1;
    }
    let mut ready: Vec<usize> = (0..m).filter(|&i| indeg[i] == 0).collect();
    while let Some(u) = ready.pop() {
        for &v in &out[u] {
            layer[v] = layer[v].max(layer[u] + 1);
            indeg[v] -= 1;
            if indeg[v] == 0 {
                ready.push(v);
            }
        }
    }
    layer
}

/// The longest edge that gets a chain of dummy nodes; a longer one joins its ends directly and may cross rows, which
/// keeps the dummies linear in the edges (a signal feeding every block of a long chain would be quadratic).
const MAX_DUMMY_SPAN: usize = 8;

/// Chains of dummy nodes on the edges that span more than one layer (up to `MAX_DUMMY_SPAN`).
fn with_dummies(layer: &[usize], dag: &BTreeSet<(usize, usize)>) -> Graph {
    let mut g = Graph {
        lay: layer.to_vec(),
        up: vec![vec![]; layer.len()],
        down: vec![vec![]; layer.len()],
        rows: vec![],
    };
    for &(a, b) in dag {
        let mut prev = a;
        let span = layer[b] - layer[a];
        for l in layer[a] + 1..if span > MAX_DUMMY_SPAN { 0 } else { layer[b] } {
            let dummy = g.lay.len();
            g.lay.push(l);
            g.up.push(vec![prev]);
            g.down.push(vec![]);
            g.down[prev].push(dummy);
            prev = dummy;
        }
        g.down[prev].push(b);
        g.up[b].push(prev);
    }
    g.rows = vec![vec![]; g.lay.iter().max().map_or(0, |l| l + 1)];
    for v in 0..g.lay.len() {
        g.rows[g.lay[v]].push(v);
    }
    g
}

/// 4 down/up barycentre sweeps; ties keep the current order.
fn order(g: &mut Graph) {
    let mut rank = vec![0.0; g.lay.len()];
    for row in &g.rows {
        for (k, &v) in row.iter().enumerate() {
            rank[v] = k as f64;
        }
    }
    for _ in 0..4 {
        for (l, up) in sweep(g.rows.len()) {
            let nb = if up { &g.up } else { &g.down };
            let bary = |v: usize| match nb[v].len() {
                0 => rank[v],
                k => nb[v].iter().map(|&u| rank[u]).sum::<f64>() / k as f64,
            };
            let key: HashMap<usize, f64> = g.rows[l].iter().map(|&v| (v, bary(v))).collect();
            let row = &mut g.rows[l];
            row.sort_by(|&a, &b| {
                key[&a]
                    .total_cmp(&key[&b])
                    .then(rank[a].total_cmp(&rank[b]))
            });
            for (k, &v) in row.iter().enumerate() {
                rank[v] = k as f64;
            }
        }
    }
}

/// Positions of the real nodes (`sizes` of them): layers along one axis, the order across it aligned to the median of
/// the neighbours and packed.
fn coordinates(g: &Graph, sizes: &[[f64; 2]], dir: Direction) -> Vec<[f64; 2]> {
    let (axis, gap_q, gap_p) = match dir {
        Direction::Lr => (0, COL_GAP, ROW_GAP),
        Direction::Tb => (1, ROW_GAP, COL_GAP),
    };
    let p = align(g, |v| sizes.get(v).map_or(0.0, |s| s[1 - axis]) + gap_p);
    let low = p[..sizes.len()]
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let wide = |v: usize| sizes.get(v).map_or(0.0, |s| s[axis]);
    let mut q = vec![0.0; g.rows.len()];
    for l in 1..q.len() {
        q[l] = q[l - 1] + g.rows[l - 1].iter().map(|&v| wide(v)).fold(0.0, f64::max) + gap_q;
    }
    (0..sizes.len())
        .map(|v| match axis {
            0 => [q[g.lay[v]], p[v] - low],
            _ => [p[v] - low, q[g.lay[v]]],
        })
        .collect()
}

/// The position of every node across its layer: rows packed in order, then 4 sweeps moving each node toward the
/// median of its neighbours. `sep(v)` is the room `v` takes up, gap included.
fn align(g: &Graph, sep: impl Fn(usize) -> f64) -> Vec<f64> {
    let mut p = vec![0.0; g.lay.len()];
    for row in &g.rows {
        let mut at = 0.0;
        for &v in row {
            p[v] = at;
            at += sep(v);
        }
    }
    for _ in 0..4 {
        for (l, up) in sweep(g.rows.len()) {
            let nb = if up { &g.up } else { &g.down };
            let want: Vec<f64> = g.rows[l]
                .iter()
                .map(|&v| median(&nb[v], &p).unwrap_or(p[v]))
                .collect();
            for (&v, x) in g.rows[l].iter().zip(pack(&g.rows[l], &want, &sep)) {
                p[v] = x;
            }
        }
    }
    p
}

/// The median of `p` over `ns` (the mean of the two middle ones for an even count); `None` for no neighbours.
fn median(ns: &[usize], p: &[f64]) -> Option<f64> {
    let mut xs: Vec<f64> = ns.iter().map(|&u| p[u]).collect();
    xs.sort_by(f64::total_cmp);
    match xs.len() {
        0 => None,
        k if k % 2 == 1 => Some(xs[k / 2]),
        k => Some((xs[k / 2 - 1] + xs[k / 2]) / 2.0),
    }
}

/// Positions as close to `want` as the separation `sep(v)` after each node allows, order kept: the mean of packing
/// everything forward and everything backward, which keeps every separation.
fn pack(row: &[usize], want: &[f64], sep: impl Fn(usize) -> f64) -> Vec<f64> {
    let mut f = want.to_vec();
    for k in 1..f.len() {
        f[k] = f[k].max(f[k - 1] + sep(row[k - 1]));
    }
    let mut b = want.to_vec();
    for k in (0..b.len().saturating_sub(1)).rev() {
        b[k] = b[k].min(b[k + 1] - sep(row[k]));
    }
    f.iter().zip(&b).map(|(f, b)| (f + b) / 2.0).collect()
}
