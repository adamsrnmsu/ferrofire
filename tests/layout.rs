use ferrofire::model::diagram::layout::{
    arrange_at, settle, size, ArrangeRequest, Direction, Layout, BAR_H, BLOCK_H, BLOCK_W, COL_GAP,
    GRID,
};
use ferrofire::model::diagram::{parse, registry, Block, Diagram, Param, Wire};
use ferrofire::studio::actions::{import, CaseFormat};
use std::collections::{BTreeMap, HashMap};

fn diag(blocks: &[(&str, &str)], wires: &[(&str, &str)]) -> Diagram {
    Diagram {
        subsystems: vec![],
        version: 2,
        dt: 0.1,
        substeps: None,
        time_scale: None,
        params: vec![],
        blocks: (blocks.iter())
            .map(|(id, ty)| Block {
                id: id.to_string(),
                ty: ty.to_string(),
                params: BTreeMap::new(),
                at: None,
                disabled: false,
                within: None,
            })
            .collect(),
        wires: (wires.iter())
            .map(|(f, t)| Wire {
                from: f.to_string(),
                to: t.to_string(),
            })
            .collect(),
        publish: None,
        programs: Default::default(),
        devices: vec![],
    }
}

/// `arrange_at` by block id.
fn arrange(d: &Diagram, req: &ArrangeRequest) -> Result<Vec<(String, [f64; 2])>, String> {
    let to = arrange_at(d, req)?;
    Ok((to.into_iter())
        .map(|(i, p)| (d.blocks[i].id.clone(), p))
        .collect())
}

fn req(layout: Layout) -> ArrangeRequest {
    ArrangeRequest {
        layout,
        within: None,
        ids: None,
        direction: None,
        coords: None,
    }
}

fn layered(d: &Diagram, dir: Direction) -> HashMap<String, [f64; 2]> {
    let r = ArrangeRequest {
        direction: Some(dir),
        ..req(Layout::Layered)
    };
    arrange(d, &r).unwrap().into_iter().collect()
}

fn no_overlap(d: &Diagram, at: &HashMap<String, [f64; 2]>) {
    let rects: Vec<_> = (d.blocks.iter())
        .filter_map(|b| Some((&b.id, at.get(&b.id)?, size(d, b))))
        .collect();
    for (i, (a, p, s)) in rects.iter().enumerate() {
        for (b, q, t) in &rects[i + 1..] {
            let apart = p[0] + s[0] <= q[0]
                || q[0] + t[0] <= p[0]
                || p[1] + s[1] <= q[1]
                || q[1] + t[1] <= p[1];
            assert!(apart, "{a} {p:?} overlaps {b} {q:?}");
        }
    }
}

#[test]
fn templates_open_with_no_block_on_another() {
    for t in ferrofire::templates::all() {
        if t.manifest.form != ferrofire::templates::Form::Diagram {
            continue;
        }
        for (file, text) in ferrofire::templates::instantiate(&t, "x").unwrap() {
            if file != "x.yaml" {
                continue; // an RTU config or a test script beside the diagram
            }
            let d = parse(&text).unwrap();
            let at: HashMap<_, _> = (d.blocks.iter())
                .map(|b| (b.id.clone(), b.at.expect("a template block has a place")))
                .collect();
            no_overlap(&d, &at);
        }
    }
}

const CHAIN: [(&str, &str); 4] = [
    ("input", "input"),
    ("gain", "gain"),
    ("sum", "sum"),
    ("output", "output"),
];
const CHAIN_W: [(&str, &str); 3] = [
    ("input.out", "gain.in"),
    ("gain.out", "sum.in1"),
    ("sum.out", "output.in"),
];

#[test]
fn layered_orders_input_to_output() {
    let d = diag(&CHAIN, &CHAIN_W);
    let at = layered(&d, Direction::Lr);
    let xs: Vec<f64> = CHAIN.iter().map(|(id, _)| at[*id][0]).collect();
    assert_eq!(xs, [0.0, 240.0, 480.0, 720.0]);
    assert!(CHAIN.iter().all(|(id, _)| at[*id][1] == at["input"][1]));
}

#[test]
fn layered_tb_stacks_downward() {
    let d = diag(&CHAIN, &CHAIN_W);
    let at = layered(&d, Direction::Tb);
    let ys: Vec<f64> = CHAIN.iter().map(|(id, _)| at[*id][1]).collect();
    assert_eq!(ys, [0.0, 120.0, 240.0, 380.0]); // pitch 124, each snapped to the 20 grid
    assert!(CHAIN.iter().all(|(id, _)| at[*id][0] == at["input"][0]));
}

#[test]
fn layered_breaks_cycles() {
    let d = diag(
        &[("c", "constant"), ("s", "sum"), ("l", "lag")],
        &[("c.out", "s.in1"), ("s.out", "l.in"), ("l.out", "s.in2")],
    );
    let at = layered(&d, Direction::Lr);
    assert_eq!(at.len(), 3);
    assert!(at["c"][0] < at["s"][0] && at["s"][0] < at["l"][0]);
    no_overlap(&d, &at);
}

#[test]
fn layered_reduces_crossings() {
    // a1 -> b2 and a2 -> b1 cross in block order; the `e` detour keeps them one component
    let d = diag(
        &[
            ("a1", "constant"),
            ("a2", "constant"),
            ("b1", "sum"),
            ("b2", "sum"),
            ("e", "gain"),
        ],
        &[
            ("a1.out", "b2.in1"),
            ("a2.out", "b1.in1"),
            ("a1.out", "e.in"),
            ("e.out", "b1.in2"),
        ],
    );
    let pos = |id: &str| d.blocks.iter().position(|b| b.id == id).unwrap();
    assert!(
        pos("a1") < pos("a2") && pos("b1") < pos("b2"),
        "block order crosses"
    );
    let at = layered(&d, Direction::Lr);
    let edges = [("a1", "b2"), ("a2", "b1")];
    let (a, b) = (&edges[0], &edges[1]);
    let crossing = (at[a.0][1] - at[b.0][1]) * (at[a.1][1] - at[b.1][1]) < 0.0;
    assert!(!crossing, "{at:?}");
    no_overlap(&d, &at);
}

#[test]
fn arrange_tolerates_an_invalid_diagram() {
    let d = diag(
        &[("a", "constant"), ("b", "frobnicator"), ("c", "output")],
        &[
            ("a.out", "ghost.in"),
            ("nowhere.out", "c.in"),
            ("a", "b"),
            ("b.x", "b.y"),
        ],
    );
    let at = layered(&d, Direction::Lr);
    assert_eq!(at.len(), 3);
    no_overlap(&d, &at);
    assert!(at["a"][0] < at["b"][0]); // the bare `a` -> `b` wire still resolves
}

#[test]
fn components_sit_side_by_side() {
    let d = diag(
        &[
            ("a", "constant"),
            ("b", "gain"),
            ("c", "constant"),
            ("e", "gain"),
            ("z", "constant"),
        ],
        &[("a.out", "b.in"), ("c.out", "e.in")],
    );
    for dir in [Direction::Lr, Direction::Tb] {
        let at = layered(&d, dir);
        let right = |ids: &[&str]| ids.iter().map(|i| at[*i][0] + BLOCK_W).fold(0.0, f64::max);
        let left = |ids: &[&str]| ids.iter().map(|i| at[*i][0]).fold(f64::MAX, f64::min);
        assert!(
            left(&["c", "e"]) >= right(&["a", "b"]) + COL_GAP,
            "{dir:?} {at:?}"
        );
        assert!(
            left(&["z"]) >= right(&["c", "e"]) + COL_GAP,
            "{dir:?} {at:?}"
        );
        no_overlap(&d, &at);
    }
}

#[test]
fn ids_move_only_those_blocks() {
    let mut d = diag(
        &[
            ("a", "constant"),
            ("b", "gain"),
            ("c", "gain"),
            ("d", "output"),
        ],
        &[("a.out", "b.in"), ("b.out", "c.in"), ("c.out", "d.in")],
    );
    for (b, at) in
        d.blocks
            .iter_mut()
            .zip([[0.0, 0.0], [600.0, 300.0], [900.0, 100.0], [3000.0, 3000.0]])
    {
        b.at = Some(at);
    }
    let r = ArrangeRequest {
        ids: Some(vec!["b".into(), "c".into()]),
        ..req(Layout::Layered)
    };
    let moved: HashMap<_, _> = arrange(&d, &r).unwrap().into_iter().collect();
    assert_eq!(moved.len(), 2, "{moved:?}");
    assert_eq!(moved["b"], [600.0, 100.0]); // top-left of the old bounding box: x 600, y 100
    assert_eq!(moved["c"], [840.0, 100.0]);
    let r = ArrangeRequest {
        ids: Some(vec!["zz".into()]),
        ..req(Layout::Layered)
    };
    assert_eq!(arrange(&d, &r).unwrap_err(), "unknown block `zz` in ids");
}

#[test]
fn ids_settle_against_the_fixed_blocks() {
    let mut d = diag(
        &[("a", "constant"), ("b", "gain"), ("c", "gain")],
        &[("a.out", "b.in")],
    );
    d.blocks[2].at = Some([0.0, 0.0]);
    let r = ArrangeRequest {
        ids: Some(vec!["a".into(), "b".into()]),
        ..req(Layout::Layered)
    };
    let moved: HashMap<_, _> = arrange(&d, &r).unwrap().into_iter().collect();
    // no old position: the origin, where `c` sits, so `a` is pushed right of it
    assert_eq!(moved["a"], [160.0, 0.0]);
    assert_eq!(moved["b"], [320.0, 0.0]); // 240 would sit on the pushed `a`
}

#[test]
fn unchanged_blocks_are_not_reported() {
    let d = diag(&CHAIN, &CHAIN_W);
    let r = req(Layout::Layered);
    let moved = arrange(&d, &r).unwrap();
    let mut e = d.clone();
    for (id, p) in &moved {
        e.blocks.iter_mut().find(|b| &b.id == id).unwrap().at = Some(*p);
    }
    assert!(arrange(&e, &r).unwrap().is_empty());
}

#[test]
fn settle_leaves_no_overlap_and_snaps() {
    let blocks: Vec<(String, &str)> = (0..20)
        .map(|i| (format!("b{i}"), if i % 5 == 0 { "bus" } else { "gain" }))
        .collect();
    let d = diag(
        &blocks
            .iter()
            .map(|(a, b)| (a.as_str(), *b))
            .collect::<Vec<_>>(),
        &[],
    );
    for dir in [Direction::Lr, Direction::Tb] {
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let mut placed: Vec<_> = (0..20)
            .map(|i| (i, [rnd() * 500.0 - 50.0, rnd() * 300.0]))
            .collect();
        settle(&mut placed, &[], &d, dir);
        let at: HashMap<_, _> = placed
            .iter()
            .map(|(i, p)| (d.blocks[*i].id.clone(), *p))
            .collect();
        no_overlap(&d, &at);
        assert!(
            placed
                .iter()
                .all(|(_, p)| p.iter().all(|v| v % GRID == 0.0)),
            "{placed:?}"
        );
    }
}

#[test]
fn settle_never_moves_fixed_blocks() {
    let d = diag(&[("a", "gain"), ("b", "gain")], &[]);
    let mut placed = vec![(1, [30.0, 10.0])];
    settle(&mut placed, &[(0, [20.0, 0.0])], &d, Direction::Lr);
    assert_eq!(placed, [(1, [180.0, 20.0])]);
    let mut placed = vec![(1, [30.0, 10.0])];
    settle(&mut placed, &[(0, [20.0, 0.0])], &d, Direction::Tb);
    assert_eq!(placed, [(1, [40.0, 80.0])]);
}

#[test]
fn same_input_same_output() {
    let d = diag(
        &[
            ("a", "constant"),
            ("b", "gain"),
            ("c", "gain"),
            ("d", "sum"),
            ("e", "output"),
        ],
        &[
            ("a.out", "b.in"),
            ("a.out", "c.in"),
            ("b.out", "d.in1"),
            ("c.out", "d.in2"),
            ("d.out", "e.in"),
        ],
    );
    let r = req(Layout::Layered);
    assert_eq!(arrange(&d, &r), arrange(&d, &r));
}

#[test]
fn bus_bar_size() {
    let mut d = diag(
        &[
            ("bus", "bus"),
            ("g1", "generator"),
            ("g2", "generator"),
            ("g3", "generator"),
            ("x", "gain"),
        ],
        &[("g1.t", "bus.t"), ("g2.t", "bus.t"), ("bus.t", "g3.t")],
    );
    assert_eq!(size(&d, &d.blocks[0]), [360.0, BAR_H]);
    assert_eq!(size(&d, &d.blocks[4]), [BLOCK_W, BLOCK_H]);
    d.wires.clear();
    assert_eq!(size(&d, &d.blocks[0]), [160.0, 24.0]);
}

#[test]
fn bars_widen_the_next_layer_gap() {
    let d = diag(
        &[
            ("bus", "bus"),
            ("g1", "generator"),
            ("g2", "generator"),
            ("g3", "generator"),
            ("x", "gain"),
        ],
        &[
            ("g1.t", "bus.t"),
            ("g2.t", "bus.t"),
            ("g3.t", "bus.t"),
            ("bus.t", "x.in"),
        ],
    );
    let at = layered(&d, Direction::Lr);
    no_overlap(&d, &at);
    assert!(at["x"][0] >= at["bus"][0] + 360.0 + COL_GAP, "{at:?}");
}

#[test]
fn coords_need_geographic() {
    let d = diag(&CHAIN, &CHAIN_W);
    let r = ArrangeRequest {
        coords: Some(BTreeMap::from([("input".into(), [0.0, 0.0])])),
        ..req(Layout::Layered)
    };
    assert_eq!(
        arrange(&d, &r).unwrap_err(),
        "coords only apply to the geographic layout"
    );
}

#[test]
fn request_json_shape() {
    let r: ArrangeRequest =
        serde_json::from_str(r#"{"layout":"one_line","direction":"tb"}"#).unwrap();
    assert_eq!(
        (r.layout, r.direction),
        (Layout::OneLine, Some(Direction::Tb))
    );
    assert!(serde_json::from_str::<ArrangeRequest>(r#"{"layout":"layerd"}"#).is_err());
    assert!(serde_json::from_str::<ArrangeRequest>(r#"{"layout":"flow","idz":[]}"#).is_err());
}

#[test]
fn ids_tb_with_one_unplaced_block_is_exact() {
    // p has a position, c and o do not; the selection is c and o, so p stays and the pair lands at their old corner
    let mut d = diag(
        &[("p", "constant"), ("c", "constant"), ("o", "output")],
        &[("c.out", "o.in")],
    );
    d.blocks[0].at = Some([0.0, 0.0]);
    d.blocks[2].at = Some([400.0, 300.0]);
    let r = ArrangeRequest {
        ids: Some(vec!["c".into(), "o".into()]),
        direction: Some(Direction::Tb),
        ..req(Layout::Layered)
    };
    let moved: HashMap<_, _> = arrange(&d, &r).unwrap().into_iter().collect();
    assert_eq!(moved["c"], [400.0, 300.0]);
    assert_eq!(moved["o"], [400.0, 420.0]);
    assert_eq!(moved.len(), 2);
}

#[test]
fn duplicate_ids_are_moved_by_index() {
    let d = diag(&[("x", "constant"), ("x", "constant")], &[]);
    let at = arrange_at(&d, &req(Layout::Layered)).unwrap();
    assert_eq!(at, vec![(0, [0.0, 0.0]), (1, [240.0, 0.0])]);
}

// ---- one_line ----

fn set(d: &mut Diagram, id: &str, k: &str, v: Param) {
    let b = d.blocks.iter_mut().find(|b| b.id == id).unwrap();
    b.params.insert(k.into(), v);
}

/// Buses `(id, number, kV, type)`; every wire is `bus.t` to a device terminal.
fn grid(
    buses: &[(&str, f64, f64, &str)],
    devices: &[(&str, &str)],
    wires: &[(&str, &str)],
) -> Diagram {
    let mut blocks: Vec<(&str, &str)> = buses.iter().map(|b| (b.0, "bus")).collect();
    blocks.extend_from_slice(devices);
    let mut d = diag(&blocks, wires);
    for (id, n, kv, ty) in buses {
        set(&mut d, id, "number", Param::Num(*n));
        set(&mut d, id, "base_kv", Param::Num(*kv));
        set(&mut d, id, "type", Param::Text(ty.to_string()));
    }
    d
}

fn one_line(d: &Diagram) -> HashMap<String, [f64; 2]> {
    arrange(d, &req(Layout::OneLine))
        .unwrap()
        .into_iter()
        .collect()
}

#[test]
fn one_line_roots_at_a_forming_inverter() {
    let mut d = grid(
        &[("a", 1.0, 13.8, "pq"), ("b", 2.0, 13.8, "pv")],
        &[("ln", "line"), ("x", "inverter")],
        &[("a.t", "ln.a"), ("ln.b", "b.t"), ("b.t", "x.t")],
    );
    set(&mut d, "x", "mode", Param::Text("forming".into()));
    let at = one_line(&d);
    // its bus is the top row, though `a` has the lower number, and the inverter is above that bar
    assert!(at["b"][1] < at["a"][1], "{at:?}");
    assert!(at["x"][1] < at["b"][1], "{at:?}");
}

#[test]
fn one_line_ieee9() {
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (mut d, _) = import(&text, CaseFormat::Py).unwrap();
    d.blocks.iter_mut().for_each(|b| b.at = None);
    let at = one_line(&d);
    assert_eq!(at.len(), d.blocks.len());
    let y = |id: &str| at[id][1];
    let rows = [[1, 2, 3], [4, 6, 8], [5, 7, 9]];
    for (r, row) in rows.iter().enumerate() {
        for n in row {
            assert_eq!(
                y(&format!("bus_{n}")),
                y(&format!("bus_{}", rows[0][0])) + r as f64 * 396.0
            );
        }
    }
    assert!(y("bus_1") < y("bus_4") && y("bus_4") < y("bus_5"));
    assert_eq!(y("bus_2"), y("bus_1"));
    for b in &d.blocks {
        let bus = |pre: &str| format!("bus_{}", b.id.trim_start_matches(pre));
        match b.ty.as_str() {
            "generator" => assert_eq!(y(&b.id) + BLOCK_H + 30.0, y(&bus("gen_"))),
            "load" => assert_eq!(y(&b.id), y(&bus("load_")) + BAR_H + 30.0),
            _ => {}
        }
    }
    no_overlap(&d, &at);
}

#[test]
fn one_line_rows_by_kv_then_distance() {
    // high side: a - b - c at 230 kV, b hangs off the transformer to g at 13.8 kV, which has the generator
    let d = grid(
        &[
            ("a", 1.0, 230.0, "pq"),
            ("b", 2.0, 230.0, "pq"),
            ("c", 3.0, 230.0, "pq"),
            ("g", 4.0, 13.8, "pv"),
            ("h", 5.0, 13.8, "pq"),
        ],
        &[
            ("gen", "generator"),
            ("t", "transformer"),
            ("l1", "line"),
            ("l2", "line"),
            ("l3", "line"),
        ],
        &[
            ("g.t", "gen.t"),
            ("g.t", "t.a"),
            ("t.b", "b.t"),
            ("a.t", "l1.a"),
            ("l1.b", "b.t"),
            ("b.t", "l2.a"),
            ("l2.b", "c.t"),
            ("g.t", "l3.a"),
            ("l3.b", "h.t"),
        ],
    );
    let at = one_line(&d);
    let y = |id: &str| at[id][1];
    // 230 kV above 13.8 kV; in the 230 kV group b is nearest the generator, then a and c
    assert!(y("b") < y("a") && y("a") == y("c"));
    assert!(y("c") < y("g"));
    // 13.8 kV: the generator bus first, then h one step away
    assert!(y("g") < y("h"));
    assert_eq!(y("g") - y("c"), 396.0);
    assert_eq!(y("h") - y("g"), 396.0);
}

#[test]
fn one_line_line_at_midpoint() {
    let d = grid(
        &[("a", 1.0, 100.0, "slack"), ("b", 2.0, 100.0, "pv")],
        &[("l", "line"), ("ga", "generator"), ("gb", "generator")],
        &[
            ("a.t", "l.a"),
            ("l.b", "b.t"),
            ("a.t", "ga.t"),
            ("b.t", "gb.t"),
        ],
    );
    let at = one_line(&d);
    let centre =
        |id: &str| at[id][0] + size(&d, d.blocks.iter().find(|b| b.id == id).unwrap())[0] / 2.0;
    assert_eq!(
        at["l"][0] + BLOCK_W / 2.0,
        (centre("a") + centre("b")) / 2.0
    );
    assert!(at["l"][1] > at["a"][1] + BAR_H, "{at:?}");
    assert_eq!(at["a"][1], at["b"][1]);
}

#[test]
fn one_line_breaker_beside_its_line() {
    let mut d = grid(
        &[("a", 1.0, 100.0, "slack"), ("b", 2.0, 100.0, "pq")],
        &[("l", "line"), ("k", "breaker")],
        &[("a.t", "l.a"), ("l.b", "b.t")],
    );
    set(&mut d, "k", "on", Param::Text("l".into()));
    let at = one_line(&d);
    assert_eq!(at["k"], [at["l"][0] + BLOCK_W + 20.0, at["l"][1]]);
    no_overlap(&d, &at);
}

#[test]
fn one_line_no_generator_uses_slack_then_first_bus() {
    // no generator: the slack is the root, so it is the top row even though it comes last
    let d = grid(
        &[
            ("a", 1.0, 100.0, "pq"),
            ("b", 2.0, 100.0, "pq"),
            ("s", 3.0, 100.0, "slack"),
        ],
        &[("l1", "line"), ("l2", "line")],
        &[
            ("a.t", "l1.a"),
            ("l1.b", "b.t"),
            ("b.t", "l2.a"),
            ("l2.b", "s.t"),
        ],
    );
    let at = one_line(&d);
    assert!(at["s"][1] < at["b"][1] && at["b"][1] < at["a"][1], "{at:?}");
    // no slack either: the lowest `number` is the root, whatever the block order
    let d = grid(
        &[
            ("x", 9.0, 100.0, "pq"),
            ("y", 5.0, 100.0, "pq"),
            ("z", 7.0, 100.0, "pq"),
        ],
        &[("l1", "line"), ("l2", "line")],
        &[
            ("x.t", "l1.a"),
            ("l1.b", "y.t"),
            ("y.t", "l2.a"),
            ("l2.b", "z.t"),
        ],
    );
    let at = one_line(&d);
    assert!(at["y"][1] < at["x"][1] && at["y"][1] < at["z"][1], "{at:?}");
}

#[test]
fn one_line_puts_controls_right() {
    let d = grid(
        &[("a", 1.0, 100.0, "slack"), ("b", 2.0, 100.0, "pq")],
        &[
            ("g", "generator"),
            ("l", "line"),
            ("gov", "governor"),
            ("agc", "agc"),
        ],
        &[
            ("a.t", "g.t"),
            ("a.t", "l.a"),
            ("l.b", "b.t"),
            ("gov.pm", "g.p_set"),
            ("agc.z", "gov.agc"),
        ],
    );
    let at = one_line(&d);
    let power = d
        .blocks
        .iter()
        .filter(|b| !["governor", "agc"].contains(&b.ty.as_str()));
    let power_x = power.map(|b| at[&b.id][0]).fold(f64::MIN, f64::max);
    for id in ["gov", "agc"] {
        assert!(at[id][0] > power_x + COL_GAP, "{id} {at:?}");
    }
}

#[test]
fn one_line_spreads_devices_and_survives_junk() {
    // three generators on one bus sit side by side above it; a dangling wire and a lone load do not break it
    let mut d = grid(
        &[("a", 1.0, 100.0, "slack")],
        &[
            ("g1", "generator"),
            ("g2", "generator"),
            ("g3", "generator"),
            ("ld", "load"),
            ("nope", "mystery"),
        ],
        &[
            ("a.t", "g1.t"),
            ("a.t", "g2.t"),
            ("a.t", "g3.t"),
            ("a.t", "ld.t"),
            ("a.t", "ghost.t"),
        ],
    );
    set(&mut d, "a", "base_kv", Param::Text("x".into()));
    let at = one_line(&d);
    no_overlap(&d, &at);
    assert!(at["g1"][0] < at["g2"][0] && at["g2"][0] < at["g3"][0]);
    assert_eq!(at["g1"][1], at["g3"][1]);
    assert!(at["nope"][0] > at["a"][0]);
}

fn apply(d: &mut Diagram, moved: Vec<(String, [f64; 2])>) {
    for (id, p) in moved {
        d.blocks.iter_mut().find(|b| b.id == id).unwrap().at = Some(p);
    }
}

#[test]
fn one_line_selection_without_generators_is_idempotent() {
    // a selection whose top row is a bar (no generator above it) must not drift down on every arrange
    let mut d = grid(
        &[("a", 1.0, 100.0, "slack"), ("b", 2.0, 100.0, "pq")],
        &[("l", "line"), ("ld", "load")],
        &[("a.t", "l.a"), ("l.b", "b.t"), ("b.t", "ld.t")],
    );
    d.blocks
        .iter_mut()
        .for_each(|b| b.at = Some([100.0, 200.0]));
    let r = ArrangeRequest {
        ids: Some(vec!["a".into(), "b".into(), "l".into()]),
        ..req(Layout::OneLine)
    };
    let first = arrange(&d, &r).unwrap();
    let top = first.iter().map(|(_, p)| p[1]).fold(f64::MAX, f64::min);
    assert_eq!(top, 200.0, "{first:?}");
    apply(&mut d, first);
    assert!(arrange(&d, &r).unwrap().is_empty());
}

#[test]
fn one_line_lines_between_rows_collide_and_stray() {
    // a (generator) above b and c; both lines hang in the band under a's row and want the same spot
    let mut d = grid(
        &[
            ("a", 1.0, 100.0, "slack"),
            ("b", 2.0, 100.0, "pq"),
            ("c", 3.0, 100.0, "pq"),
        ],
        &[
            ("g", "generator"),
            ("l1", "line"),
            ("l2", "line"),
            ("l3", "line"),
            ("k", "breaker"),
            ("j", "breaker"),
        ],
        &[
            ("a.t", "g.t"),
            ("a.t", "l1.a"),
            ("l1.b", "b.t"),
            ("a.t", "l2.a"),
            ("l2.b", "c.t"),
            ("c.t", "l3.a"),
            ("l3.b", "c.t"),
        ],
    );
    set(&mut d, "k", "on", Param::Text("l1".into()));
    set(&mut d, "j", "on", Param::Text("nowhere".into()));
    let at = one_line(&d);
    assert_eq!(at["g"][1], 0.0);
    assert_eq!(at["a"][1], 94.0);
    assert_eq!(at["b"][1], 396.0 + 94.0);
    for l in ["l1", "l2"] {
        assert_eq!(at[l][1], 272.0, "{l}");
    }
    let (first, second) = if at["l1"][0] < at["l2"][0] {
        ("l1", "l2")
    } else {
        ("l2", "l1")
    };
    assert!(at[second][0] >= at[first][0] + BLOCK_W + GRID, "{at:?}");
    assert_eq!(at["k"], [at["l1"][0] + BLOCK_W + 20.0, 272.0]);
    // l3 joins one bus only and j's line does not exist: both go right with the rest
    let power = ["a", "b", "c", "g", "l1", "l2", "k"];
    let right = power.iter().map(|i| at[*i][0]).fold(f64::MIN, f64::max);
    for id in ["l3", "j"] {
        assert!(at[id][0] > right, "{id} {at:?}");
    }
}

#[test]
fn one_line_orders_a_row_to_uncross_lines() {
    // a-d and b-c would cross with c, d in block order
    let d = grid(
        &[
            ("a", 1.0, 100.0, "slack"),
            ("b", 2.0, 100.0, "pv"),
            ("c", 3.0, 100.0, "pq"),
            ("d", 4.0, 100.0, "pq"),
        ],
        &[
            ("ga", "generator"),
            ("gb", "generator"),
            ("l1", "line"),
            ("l2", "line"),
        ],
        &[
            ("a.t", "ga.t"),
            ("b.t", "gb.t"),
            ("a.t", "l1.a"),
            ("l1.b", "d.t"),
            ("b.t", "l2.a"),
            ("l2.b", "c.t"),
        ],
    );
    let at = one_line(&d);
    assert!(at["a"][0] < at["b"][0] && at["d"][0] < at["c"][0], "{at:?}");
}

#[test]
fn one_line_ieee9_row_order() {
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (mut d, _) = import(&text, CaseFormat::Py).unwrap();
    d.blocks.iter_mut().for_each(|b| b.at = None);
    let at = one_line(&d);
    for row in [[1, 2, 3], [4, 8, 6], [9, 5, 7]] {
        let x: Vec<f64> = row.iter().map(|n| at[&format!("bus_{n}")][0]).collect();
        assert!(x[0] < x[1] && x[1] < x[2], "{row:?} {x:?}");
    }
}

#[test]
fn one_line_islands_stay_together_and_direction_is_ignored() {
    // two islands with the same voltage and distances: each one's buses sit side by side in the row
    let d = grid(
        &[
            ("a1", 1.0, 100.0, "slack"),
            ("b1", 2.0, 100.0, "slack"),
            ("a2", 3.0, 100.0, "pq"),
            ("b2", 4.0, 100.0, "pq"),
            ("a3", 5.0, 100.0, "pq"),
            ("b3", 6.0, 100.0, "pq"),
        ],
        &[
            ("ga", "generator"),
            ("gb", "generator"),
            ("la2", "line"),
            ("lb2", "line"),
            ("la3", "line"),
            ("lb3", "line"),
        ],
        &[
            ("a1.t", "ga.t"),
            ("b1.t", "gb.t"),
            ("a1.t", "la2.a"),
            ("la2.b", "a2.t"),
            ("b1.t", "lb2.a"),
            ("lb2.b", "b2.t"),
            ("a1.t", "la3.a"),
            ("la3.b", "a3.t"),
            ("b1.t", "lb3.a"),
            ("lb3.b", "b3.t"),
        ],
    );
    let at = one_line(&d);
    let mut row: Vec<&str> = ["a2", "a3", "b2", "b3"].to_vec();
    row.sort_by(|p, q| at[*p][0].total_cmp(&at[*q][0]));
    assert!(
        row[0..2].iter().all(|i| i.starts_with('a'))
            || row[0..2].iter().all(|i| i.starts_with('b')),
        "{row:?}"
    );
    // tb must not turn the push downward
    let tb = ArrangeRequest {
        direction: Some(Direction::Tb),
        ..req(Layout::OneLine)
    };
    let tb: HashMap<_, _> = arrange(&d, &tb).unwrap().into_iter().collect();
    assert_eq!(tb, at);
}

// ---- flow, geographic, subsystem, force -----------------------------------------------------------------------

fn run(d: &Diagram, layout: Layout) -> HashMap<String, [f64; 2]> {
    arrange(d, &req(layout)).unwrap().into_iter().collect()
}

fn unplaced(mut d: Diagram) -> Diagram {
    d.blocks.iter_mut().for_each(|b| b.at = None);
    d
}

#[test]
fn flow_runs_upstream_to_downstream() {
    let y = std::fs::read_to_string("data/models/lock-and-dam.yaml").unwrap();
    let d = unplaced(parse(&y).unwrap());
    let at = run(&d, Layout::Flow);
    assert_eq!(at.len(), d.blocks.len());
    assert!(at["upper_pool"][0] < at["chamber"][0] && at["chamber"][0] < at["lower_pool"][0]);
    let ty = |id: &str| d.blocks.iter().find(|b| b.id == id).unwrap().ty.clone();
    let water = |id: &str| {
        registry()
            .iter()
            .any(|t| t.name == ty(id) && t.group == "water")
    };
    let mut checked = 0;
    for w in &d.wires {
        let (f, t) = (
            w.from.split('.').next().unwrap(),
            w.to.split('.').next().unwrap(),
        );
        if ty(f) == "input" && water(t) {
            assert!(at[f][1] < at[t][1], "{f} above {t}");
            checked += 1;
        }
        if ty(t) == "output" && water(f) {
            assert!(at[t][1] > at[f][1], "{t} below {f}");
            checked += 1;
        }
    }
    assert_eq!(checked, 20);
    no_overlap(&d, &at);
}

#[test]
fn flow_gives_each_water_block_room_for_its_signals_and_keeps_the_grid_apart() {
    let y = std::fs::read_to_string("data/models/lock-and-dam.yaml").unwrap();
    let d = unplaced(parse(&y).unwrap());
    let at = run(&d, Layout::Flow);
    let ty = |id: &str| d.blocks.iter().find(|b| b.id == id).unwrap().ty.clone();
    let group = |id: &str| {
        let t = ty(id);
        registry().iter().find(|r| r.name == t).unwrap().group
    };
    // the grid sits right of the last water block, not in the middle of the plant
    let plant = d.blocks.iter().filter(|b| group(&b.id) == "water");
    let plant_right = plant.map(|b| at[&b.id][0]).fold(0.0, f64::max);
    for b in &d.blocks {
        if matches!(group(&b.id), "power" | "frequency") {
            assert!(at[&b.id][0] > plant_right, "{} is in the plant", b.id);
        }
    }
    // a command or a tag sits near the block it is wired to, not a column's length away
    let mut near = 0;
    for w in &d.wires {
        let (f, t) = (
            w.from.split('.').next().unwrap(),
            w.to.split('.').next().unwrap(),
        );
        let tag = |i: &str| matches!(ty(i).as_str(), "input" | "output");
        let water = |i: &str| group(i) == "water";
        if (tag(f) && water(t)) || (tag(t) && water(f)) {
            let dy = (at[f][1] - at[t][1]).abs();
            assert!(dy <= 500.0, "{f} -> {t} are {dy} apart");
            near += 1;
        }
    }
    assert_eq!(near, 20);
    // five water blocks share a column with their signals, not their grid and not each other's
    let (lo, hi) = at
        .values()
        .fold((f64::MAX, 0.0f64), |(l, h), p| (l.min(p[1]), h.max(p[1])));
    assert!(hi - lo < 2700.0, "{} tall", hi - lo + 64.0);
    no_overlap(&d, &at);
}

#[test]
fn flow_lock_and_dam_is_a_wide_river_not_a_tall_column() {
    let y = std::fs::read_to_string("data/models/lock-and-dam.yaml").unwrap();
    let d = unplaced(parse(&y).unwrap());
    let at = run(&d, Layout::Flow);
    assert!(at["upper_pool"][0] < at["chamber"][0] && at["chamber"][0] < at["lower_pool"][0]);
    let ty = |id: &str| d.blocks.iter().find(|b| b.id == id).unwrap().ty.clone();
    let water = |id: &str| {
        registry()
            .iter()
            .any(|t| t.name == ty(id) && t.group == "water")
    };
    let tag = |id: &str| matches!(ty(id).as_str(), "input" | "output");
    // the plant: the water blocks and the tags wired to them, each tag close to the block it is wired to
    let mut plant: Vec<&str> = d
        .blocks
        .iter()
        .map(|b| b.id.as_str())
        .filter(|i| water(i))
        .collect();
    for w in &d.wires {
        let (f, t) = (
            w.from.split('.').next().unwrap(),
            w.to.split('.').next().unwrap(),
        );
        if (tag(f) && water(t)) || (tag(t) && water(f)) {
            let (a, b) = (at[f], at[t]);
            let dist = (a[0] - b[0]).hypot(a[1] - b[1]);
            assert!(dist <= 400.0, "{f} -> {t} are {dist} apart");
            plant.push(if tag(f) { f } else { t });
        }
    }
    assert_eq!(plant.len(), 11 + 20);
    let (mut w, mut h) = (0.0f64, 0.0f64);
    for id in plant {
        let b = d.blocks.iter().find(|b| b.id == id).unwrap();
        let (p, s) = (at[id], size(&d, b));
        w = w.max(p[0] + s[0]);
        h = h.max(p[1] + s[1]);
    }
    assert!(w > h, "plant is {w} wide, {h} tall");
}

#[test]
fn flow_tb_runs_downward_and_ignores_unresolved_wires() {
    let mut d = diag(
        &[
            ("a", "tank"),
            ("v", "valve"),
            ("b", "tank"),
            ("cmd", "input"),
            ("lone", "gain"),
        ],
        &[
            ("v.a", "a.w"),
            ("v.b", "b.w"),
            ("cmd.out", "v.cmd"),
            ("v.flow", "ghost.in"),
        ],
    );
    let r = ArrangeRequest {
        direction: Some(Direction::Tb),
        ..req(Layout::Flow)
    };
    let at: HashMap<_, _> = arrange(&d, &r).unwrap().into_iter().collect();
    assert!(at["a"][1] < at["v"][1] && at["v"][1] < at["b"][1]);
    assert!(
        at["cmd"][0] < at["v"][0],
        "TB puts a command beside, on the input side"
    );
    assert!(
        at["lone"][0] > at["v"][0],
        "an unattached block goes to the right"
    );
    d.blocks.clear();
    assert!(arrange(&d, &req(Layout::Flow)).unwrap().is_empty());
}

fn geo(d: &Diagram, c: &[(&str, [f64; 2])]) -> Result<HashMap<String, [f64; 2]>, String> {
    let r = ArrangeRequest {
        coords: Some(c.iter().map(|(k, v)| (k.to_string(), *v)).collect()),
        ..req(Layout::Geographic)
    };
    Ok(arrange(d, &r)?.into_iter().collect())
}

#[test]
fn geographic_keeps_relative_order() {
    let mut d = diag(
        &[
            ("b1", "bus"),
            ("b2", "bus"),
            ("b3", "bus"),
            ("b4", "bus"),
            ("ld", "load"),
            ("far", "gain"),
        ],
        &[("b2.t", "ld.t")],
    );
    set(&mut d, "b2", "number", Param::Num(2.0));
    let at = geo(
        &d,
        &[
            ("b1", [0.0, 0.0]),
            ("2", [10.0, 40.0]),
            ("b3", [20.0, 10.0]),
            ("b4", [30.0, 30.0]),
        ],
    )
    .unwrap();
    assert!(at["b1"][0] < at["b2"][0] && at["b2"][0] < at["b3"][0] && at["b3"][0] < at["b4"][0]);
    // y is up on the map, down on the canvas
    assert!(at["b2"][1] < at["b4"][1] && at["b4"][1] < at["b3"][1] && at["b3"][1] < at["b1"][1]);
    for id in ["b1", "b2", "b3", "b4"] {
        assert!(
            at[id][0] + 160.0 <= 4000.0 && at[id][1] + 24.0 <= 3000.0,
            "{id} {:?}",
            at[id]
        );
    }
    assert!(at["ld"][0] > at["b2"][0] && (at["ld"][1] - at["b2"][1]).abs() < BLOCK_H + 60.0);
    assert!(
        at["far"][0] > at["ld"][0].max(at["b4"][0]),
        "unattached goes in a column to the right"
    );
    no_overlap(&d, &at);
}

#[test]
fn geographic_degenerate_coords() {
    let d = diag(&[("b1", "bus"), ("b2", "bus"), ("b3", "bus")], &[]);
    let at = geo(
        &d,
        &[("b1", [5.0, 5.0]), ("b2", [5.0, 5.0]), ("b3", [5.0, 5.0])],
    )
    .unwrap();
    assert!(at["b1"][1] == at["b2"][1] && at["b2"][1] == at["b3"][1]);
    assert!(at["b1"][0] < at["b2"][0] && at["b2"][0] < at["b3"][0]);
    let one = geo(&d, &[("b2", [1.0, 1.0])]).unwrap();
    assert_eq!(one["b2"], [0.0, 0.0]);
    assert!(
        one["b1"][0] > one["b2"][0],
        "blocks without coordinates go in a column to the right"
    );
    let flat = geo(&d, &[("b1", [0.0, 7.0]), ("b2", [3.0, 7.0])]).unwrap();
    assert!(flat["b1"][1] == flat["b2"][1] && flat["b1"][0] < flat["b2"][0]);
    let e = geo(&d, &[("b1", [f64::NAN, 0.0])]).unwrap_err();
    assert!(e.contains("coords for b1 must be finite numbers"), "{e}");
    let e = geo(&d, &[("b2", [1.0, f64::INFINITY]), ("b1", [0.0, 0.0])]).unwrap_err();
    assert!(e.contains("coords for b2 must be finite numbers"), "{e}");
    let e = geo(&d, &[("zz", [1.0, 1.0])]).unwrap_err();
    assert!(e.contains("no block matches the given coordinates"), "{e}");
    let e = arrange(&d, &req(Layout::Geographic)).unwrap_err();
    assert!(e.contains("geographic layout needs coords"), "{e}");
}

#[test]
fn subsystem_regions_do_not_overlap() {
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (mut d, _) = import(&text, CaseFormat::Py).unwrap();
    d.blocks.iter_mut().for_each(|b| b.at = None);
    let mut more = diag(
        &[
            ("gov", "governor"),
            ("tank", "tank"),
            ("valve", "valve"),
            ("k", "gain"),
            ("sp", "input"),
        ],
        &[("valve.a", "tank.w"), ("sp.out", "k.in")],
    );
    d.blocks.append(&mut more.blocks);
    d.wires.append(&mut more.wires);
    let at = run(&d, Layout::Subsystem);
    assert_eq!(at.len(), d.blocks.len());
    let region = |ty: &str| match registry().iter().find(|t| t.name == ty).unwrap().group {
        "power" | "frequency" => 0,
        "water" => 1,
        _ => 2,
    };
    let mut bb = [[f64::MAX, f64::MIN]; 3];
    for b in &d.blocks {
        let (p, s) = (at[&b.id], size(&d, b));
        let r = region(&b.ty);
        bb[r] = [bb[r][0].min(p[0]), bb[r][1].max(p[0] + s[0])];
    }
    assert_eq!(bb[0][1] + 200.0, bb[1][0], "{bb:?}");
    assert_eq!(bb[1][1] + 200.0, bb[2][0], "{bb:?}");
    no_overlap(&d, &at);
}

#[test]
fn ibr_blocks_lay_out_in_the_grid_region() {
    let d = unplaced(diag(
        &[
            ("b", "bus"),
            ("inv", "inverter"),
            ("pv", "pv"),
            ("g", "input"),
            ("k", "gain"),
            ("tank", "tank"),
            ("valve", "valve"),
        ],
        &[
            ("b.t", "inv.t"),
            ("g.out", "pv.g"),
            ("pv.p_dc", "inv.p_dc"),
            ("inv.p", "k.in"),
            ("valve.a", "tank.w"),
        ],
    ));
    for layout in [
        Layout::Layered,
        Layout::Flow,
        Layout::OneLine,
        Layout::Subsystem,
    ] {
        let at = run(&d, layout);
        assert_eq!(at.len(), d.blocks.len());
        no_overlap(&d, &at);
    }
    let at = run(&d, Layout::Subsystem);
    let right = |id: &str| at[id][0] + size(&d, d.blocks.iter().find(|b| b.id == id).unwrap())[0];
    // the grid region (bus, inverter, pv) ends 200 before the plant region (tank, valve), which ends 200 before the controls
    let grid = ["b", "inv", "pv"]
        .map(right)
        .into_iter()
        .fold(f64::MIN, f64::max);
    let plant = ["tank", "valve"]
        .map(|i| at[i][0])
        .into_iter()
        .fold(f64::MAX, f64::min);
    assert_eq!(grid + 200.0, plant, "{at:?}");
}

#[test]
fn flow_does_not_hang_an_ibr_block_on_a_fluid_block() {
    let d = unplaced(diag(
        &[
            ("tank", "tank"),
            ("valve", "valve"),
            ("inv", "inverter"),
            ("k", "gain"),
        ],
        &[
            ("valve.a", "tank.w"),
            ("inv.p", "valve.cmd"),
            ("k.out", "valve.cmd"),
        ],
    ));
    let at = run(&d, Layout::Flow);
    let plant = at["tank"][0].max(at["valve"][0]);
    // a signal block hangs beside its fluid block; the inverter goes with the grid, right of the plant
    assert!(at["k"][0] <= plant, "{at:?}");
    assert!(at["inv"][0] > plant, "{at:?}");
}

fn wire_length(d: &Diagram, at: &HashMap<String, [f64; 2]>) -> f64 {
    let p = |e: &str| at[e.split('.').next().unwrap()];
    (d.wires.iter())
        .map(|w| (p(&w.from)[0] - p(&w.to)[0]).hypot(p(&w.from)[1] - p(&w.to)[1]))
        .sum()
}

#[test]
fn force_shortens_edges() {
    let names: Vec<String> = (0..50).map(|i| format!("g{i}")).collect();
    let blocks: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "gain")).collect();
    let wires: Vec<(String, String)> = (0..50)
        .flat_map(|i| [(i, (i + 1) % 50), (i, (i * 7 + 3) % 50)])
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (format!("g{a}.out"), format!("g{b}.in")))
        .collect();
    let wires: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let mut d = diag(&blocks, &wires);
    for (i, b) in d.blocks.iter_mut().enumerate() {
        b.at = Some([((i * 7919) % 4000) as f64, ((i * 104729) % 3000) as f64]);
    }
    let before: HashMap<_, _> = d
        .blocks
        .iter()
        .map(|b| (b.id.clone(), b.at.unwrap()))
        .collect();
    let mut after = before.clone();
    after.extend(arrange(&d, &req(Layout::Force)).unwrap());
    let (b, a) = (wire_length(&d, &before), wire_length(&d, &after));
    assert!(a < 0.7 * b, "{a} vs {b}");
    no_overlap(&d, &after);
    let again: HashMap<_, _> = arrange(&d, &req(Layout::Force))
        .unwrap()
        .into_iter()
        .collect();
    assert!(again.iter().all(|(k, v)| after[k] == *v), "deterministic");
}

#[test]
fn force_refuses_big_diagrams() {
    let names: Vec<String> = (0..2001).map(|i| format!("g{i}")).collect();
    let blocks: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "gain")).collect();
    let d = diag(&blocks, &[]);
    let e = arrange(&d, &req(Layout::Force)).unwrap_err();
    assert!(
        e.contains("force layout supports up to 2000 blocks; use one_line, layered or flow"),
        "{e}"
    );
}

#[test]
fn every_layout_handles_tiny_diagrams() {
    let all = [
        Layout::OneLine,
        Layout::Layered,
        Layout::Flow,
        Layout::Geographic,
        Layout::Subsystem,
        Layout::Force,
    ];
    for n in [0, 1] {
        let blocks: Vec<(&str, &str)> = [("a", "gain")].into_iter().take(n).collect();
        let d = diag(&blocks, &[]);
        for l in all {
            let r = ArrangeRequest {
                coords: (l == Layout::Geographic)
                    .then(|| BTreeMap::from([("a".to_string(), [1.0, 2.0])])),
                ..req(l)
            };
            let moved = arrange(&d, &r).unwrap_or_else(|e| panic!("{l:?} with {n} blocks: {e}"));
            assert!(moved.len() <= n, "{l:?}");
        }
    }
}

#[test]
#[ignore = "wall-clock timing: too slow under coverage instrumentation in CI; run with cargo test --release -- --ignored"]
fn ten_thousand_blocks_under_two_seconds() {
    let mut blocks = vec![];
    let mut wires = vec![];
    for i in 0..2500 {
        for (p, t) in [
            ("b", "bus"),
            ("d", "load"),
            ("g", "generator"),
            ("l", "line"),
        ] {
            blocks.push((format!("{p}{i}"), t));
        }
        // as `import` wires a case: bus to device, and each line from the previous bus to this one
        wires.push((format!("b{i}.t"), format!("g{i}.t")));
        wires.push((format!("b{i}.t"), format!("d{i}.t")));
        wires.push((format!("l{i}.b"), format!("b{i}.t")));
        if i > 0 {
            wires.push((format!("b{}.t", i - 1), format!("l{i}.a")));
        }
    }
    let bs: Vec<(&str, &str)> = blocks.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    let ws: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let d = diag(&bs, &ws);
    assert_eq!(d.blocks.len(), 10_000);
    let coords: BTreeMap<String, [f64; 2]> = (0..2500)
        .map(|i| (format!("b{i}"), [(i % 100) as f64, (i / 100) as f64]))
        .collect();
    for l in [
        Layout::OneLine,
        Layout::Layered,
        Layout::Flow,
        Layout::Subsystem,
        Layout::Geographic,
    ] {
        let r = ArrangeRequest {
            coords: (l == Layout::Geographic).then(|| coords.clone()),
            ..req(l)
        };
        let t = std::time::Instant::now();
        arrange(&d, &r).unwrap();
        let s = t.elapsed().as_secs_f64();
        println!("{l:?}: {s:.3} s");
        assert!(s < 2.0, "{l:?} took {s} s");
    }
}

#[test]
#[ignore = "wall-clock timing: too slow under coverage instrumentation in CI; run with cargo test --release -- --ignored"]
fn ten_thousand_fluid_blocks_flow_under_two_seconds() {
    // a cascade of pools, each pair joined by three parallel weirs: every stage exercises the staircase chaining
    let mut blocks: Vec<(String, &str)> = vec![];
    let mut wires = vec![];
    for i in 0..2500 {
        blocks.push((format!("t{i}"), "tank"));
        if i > 0 {
            for k in 0..3 {
                blocks.push((format!("w{i}_{k}"), "weir"));
                wires.push((format!("w{i}_{k}.a"), format!("t{}.w", i - 1)));
                wires.push((format!("w{i}_{k}.b"), format!("t{i}.w")));
            }
        }
    }
    let bs: Vec<(&str, &str)> = blocks.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    let ws: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let d = diag(&bs, &ws);
    assert!(d.blocks.len() > 9_000);
    let t = std::time::Instant::now();
    let at = arrange(&d, &req(Layout::Flow)).unwrap();
    let s = t.elapsed().as_secs_f64();
    println!("Flow: {s:.3} s");
    assert_eq!(at.len(), d.blocks.len());
    assert!(s < 2.0, "Flow took {s} s");
}

#[test]
#[ignore = "wall-clock timing: too slow under coverage instrumentation in CI; run with cargo test --release -- --ignored"]
fn ten_thousand_blocks_with_long_edges_under_two_seconds() {
    // a chain of sums with the first one also feeding every other: 10,000 edges that span up to 10,000 layers
    let n = 10_000;
    let blocks: Vec<(String, &str)> = (0..n).map(|i| (format!("s{i}"), "sum")).collect();
    let mut wires = vec![];
    for i in 1..n {
        wires.push((format!("s{}.out", i - 1), format!("s{i}.in1")));
        wires.push(("s0.out".to_string(), format!("s{i}.in2")));
    }
    let bs: Vec<(&str, &str)> = blocks.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    let ws: Vec<(&str, &str)> = wires
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let d = diag(&bs, &ws);
    for l in [
        Layout::OneLine,
        Layout::Layered,
        Layout::Flow,
        Layout::Subsystem,
    ] {
        let t = std::time::Instant::now();
        arrange(&d, &req(l)).unwrap();
        let s = t.elapsed().as_secs_f64();
        println!("{l:?}: {s:.3} s");
        assert!(s < 2.0, "{l:?} took {s} s");
    }
}

#[test]
fn force_pulls_apart_blocks_that_start_on_one_spot() {
    let mut d = diag(
        &[("a", "gain"), ("b", "gain"), ("c", "gain")],
        &[("a.out", "b.in")],
    );
    d.blocks
        .iter_mut()
        .for_each(|b| b.at = Some([100.0, 100.0]));
    let at = run(&d, Layout::Force);
    assert_eq!(at.len(), 3);
    no_overlap(&d, &at);
    let r = run(&d, Layout::Force);
    assert!(r.iter().all(|(k, v)| at[k] == *v), "deterministic");
}
