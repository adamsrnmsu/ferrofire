//! Subsystems: a box is a label. It changes no tag and no number, and taking it away puts the diagram back.

use ferrofire::model::diagram::{boxes, parse, to_yaml, Diagram};
use ferrofire::model::Model;
use ferrofire::studio::actions;
use ferrofire::studio::workspace::{apply_ops, Moved, Op, Workspace};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const PLANT: &str = "version: 2
dt: 0.1
blocks:
  - {id: speed, type: constant, params: {value: 2}, at: [0, 0]}
  - {id: k, type: gain, params: {gain: 3}, at: [200, 40]}
  - {id: sum, type: sum, params: {signs: '++'}, at: [400, 20]}
  - {id: bias, type: constant, params: {value: 1}}
  - {id: out, type: output, params: {tag: flow}, at: [600, 20]}
wires:
  - {from: speed.out, to: k.in}
  - {from: k.out, to: sum.in1}
  - {from: bias.out, to: sum.in2}
  - {from: sum.out, to: out.in}
";

fn plant() -> Diagram {
    parse(PLANT).unwrap()
}

fn ops(v: Value) -> Vec<Op> {
    serde_json::from_value(v).unwrap()
}

fn edit(d: &mut Diagram, v: Value) -> Option<Vec<Moved>> {
    apply_ops(d, &ops(v)).unwrap()
}

fn refused(d: &Diagram, v: Value) -> String {
    apply_ops(&mut d.clone(), &ops(v)).unwrap_err().to_string()
}

fn at(d: &Diagram, id: &str) -> Option<[f64; 2]> {
    (d.blocks.iter().map(|b| (&b.id, b.at)))
        .chain(d.subsystems.iter().map(|s| (&s.id, s.at)))
        .find(|x| x.0 == id)
        .unwrap()
        .1
}

fn within<'a>(d: &'a Diagram, id: &str) -> Option<&'a str> {
    (d.blocks.iter().map(|b| (&b.id, &b.within)))
        .chain(d.subsystems.iter().map(|s| (&s.id, &s.within)))
        .find(|x| x.0 == id)
        .unwrap()
        .1
        .as_deref()
}

/// `k` and `sum` in the box `inner`, which is in the box `outer` with `speed`.
fn nested() -> Diagram {
    let mut d = plant();
    edit(
        &mut d,
        json!([
            {"op": "make_subsystem", "id": "inner", "title": " Pump house ", "ids": ["k", "sum"]},
            {"op": "make_subsystem", "id": "outer", "ids": ["inner", "speed", "bias"], "at": [50, 60]},
        ]),
    );
    d
}

#[test]
fn make_moves_the_blocks_into_the_box_and_dissolve_puts_them_back() {
    let mut d = nested();
    assert_eq!(d.subsystems[0].title.as_deref(), Some("Pump house"));
    assert_eq!(d.subsystems[1].title, None);
    assert_eq!(within(&d, "k"), Some("inner"));
    assert_eq!(within(&d, "inner"), Some("outer"));
    assert_eq!((within(&d, "outer"), within(&d, "out")), (None, None));
    // places are those inside the box; the box is at the corner of what it holds unless `at` says where
    assert_eq!(at(&d, "k"), Some([0.0, 20.0]));
    assert_eq!(at(&d, "sum"), Some([200.0, 0.0]));
    assert_eq!(at(&d, "inner"), Some([200.0, 20.0]));
    assert_eq!(at(&d, "bias"), None);
    assert_eq!(at(&d, "outer"), Some([50.0, 60.0]));
    assert_eq!(d.wires, plant().wires);
    edit(
        &mut d,
        json!([{"op": "move", "id": "outer", "at": [0, 0]}, {"op": "dissolve_subsystem", "id": "outer"}]),
    );
    assert_eq!((within(&d, "inner"), within(&d, "speed")), (None, None));
    assert_eq!(within(&d, "k"), Some("inner"));
    edit(&mut d, json!([{"op": "dissolve_subsystem", "id": "inner"}]));
    assert_eq!(d, plant());
}

#[test]
fn a_box_changes_no_tag_and_no_number() {
    let run = |d: &Diagram| {
        let mut m = Model::load(&to_yaml(d)).unwrap();
        let mut rows = vec![];
        for _ in 0..50 {
            m.step(d.dt);
            rows.push((m.tags().map(|(t, v)| format!("{t}={v:?}"))).collect::<Vec<_>>());
        }
        rows
    };
    // a plant with states, water and grid blocks, every other block in a box
    for name in ["ieee9", "lock-and-dam", "ibr-plant", "tank-start-stop"] {
        let plain =
            parse(&std::fs::read_to_string(format!("data/models/{name}.yaml")).unwrap()).unwrap();
        let mut boxed = plain.clone();
        let ids: Vec<&str> = plain
            .blocks
            .iter()
            .step_by(2)
            .map(|b| b.id.as_str())
            .collect();
        edit(
            &mut boxed,
            json!([{"op": "make_subsystem", "id": "a_box", "ids": ids}]),
        );
        assert_eq!(run(&plain), run(&boxed), "{name}");
    }
    assert_eq!(run(&plant()), run(&nested()));
}

#[test]
fn the_file_goes_in_and_out_and_one_with_no_box_is_as_before() {
    let d = nested();
    assert_eq!(parse(&to_yaml(&d)).unwrap(), d);
    let plain = to_yaml(&plant());
    assert!(!plain.contains("subsystems") && !plain.contains(" in: "));
    let odd = "version: 2\ndt: 1\nsubsystems: [{id: a, colour: red}]\n";
    assert!(parse(odd).unwrap_err().contains("colour"));
}

#[test]
fn a_box_is_removed_with_all_that_is_in_it() {
    let mut d = nested();
    edit(&mut d, json!([{"op": "remove_block", "id": "outer"}]));
    assert_eq!(
        d.blocks.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        ["out"]
    );
    assert!(d.subsystems.is_empty() && d.wires.is_empty());
    let mut d = nested();
    edit(&mut d, json!([{"op": "remove_block", "id": "inner"}]));
    assert_eq!(d.subsystems.len(), 1);
    assert_eq!(
        d.blocks.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        ["speed", "bias", "out"]
    );
}

#[test]
fn a_block_can_be_added_to_a_box_and_a_box_made_empty() {
    let mut d = nested();
    edit(
        &mut d,
        json!([
            {"op": "make_subsystem", "id": "spare", "title": "", "in": "inner", "at": [5, 6]},
            {"op": "add_block", "id": "c9", "type": "constant", "params": {"value": 1}, "in": "spare"},
            {"op": "rename_subsystem", "id": "spare", "title": "Spare pump"},
        ]),
    );
    assert_eq!(within(&d, "spare"), Some("inner"));
    assert_eq!(at(&d, "spare"), Some([5.0, 6.0]));
    assert_eq!(
        boxes::path(&d, "c9").unwrap(),
        "outer › Pump house › Spare pump › c9"
    );
    assert_eq!(boxes::path(&d, "out"), None);
    assert_eq!(boxes::path(&d, "nope"), None);
    edit(
        &mut d,
        json!([{"op": "rename_subsystem", "id": "spare", "title": " "}]),
    );
    assert_eq!(d.subsystems[2].title, None);
}

#[test]
fn a_bad_box_edit_is_refused() {
    let d = nested();
    let make = |v: Value| {
        let mut op = json!({"op": "make_subsystem", "id": "b"});
        op.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        refused(&d, json!([op]))
    };
    assert_eq!(make(json!({"ids": ["zz"]})), "no block `zz`");
    assert_eq!(
        make(json!({"ids": ["out", "k"]})),
        "k is not on the same canvas as out"
    );
    assert_eq!(
        make(json!({"ids": ["out"], "in": "inner"})),
        "`in` is not the canvas that the blocks are on"
    );
    assert_eq!(make(json!({"in": "zz"})), "no subsystem `zz`");
    assert_eq!(make(json!({"id": "k"})), "block k: duplicate id");
    assert_eq!(make(json!({"id": "inner"})), "block inner: duplicate id");
    let long = "é".repeat(81);
    let most = "the name of a subsystem has at most 80 characters";
    assert_eq!(make(json!({"title": long})), most);
    let rename = |t: &str| json!([{"op": "rename_subsystem", "id": "inner", "title": t}]);
    assert_eq!(refused(&d, rename(&long)), most);
    edit(&mut d.clone(), rename(&"é".repeat(80)));
    assert_eq!(
        refused(&d, json!([{"op": "dissolve_subsystem", "id": "k"}])),
        "no subsystem `k`"
    );
    assert_eq!(
        refused(
            &d,
            json!([{"op": "add_block", "id": "outer", "type": "constant"}])
        ),
        "block outer: duplicate id"
    );
    assert_eq!(
        refused(
            &d,
            json!([{"op": "add_block", "id": "n", "type": "constant", "in": "zz"}])
        ),
        "block n: no subsystem `zz`"
    );
    // the canvas of the box is fine to name
    edit(
        &mut d.clone(),
        json!([{"op": "make_subsystem", "id": "b", "ids": ["k"], "in": "inner"}]),
    );
}

/// A file made by hand can say anything: the check names it, and no edit of it hangs.
#[test]
fn a_broken_label_is_named() {
    let load = |boxes: &str, block: &str| {
        let y = PLANT
            .replace("blocks:", &format!("subsystems: [{boxes}]\nblocks:"))
            .replace("{id: k,", &format!("{{id: k, {block}"));
        let d = parse(&y).unwrap();
        (Model::load(&y).err().unwrap_or_default(), d)
    };
    let says = |boxes: &str, block: &str| load(boxes, block).0;
    assert_eq!(says("{id: a}, {id: b, in: a}", "in: b,"), "");
    assert!(says("{id: a}", "in: zz,").contains("block k: no subsystem `zz`"));
    assert!(says("{id: a, in: zz}", "").contains("subsystem a: no subsystem `zz`"));
    assert!(says("{id: A}", "").contains("subsystem `A`: id must match"));
    assert!(says("{id: a}, {id: a}", "").contains("subsystem a: duplicate id"));
    assert!(says("{id: sum}", "").contains("subsystem sum: duplicate id"));
    assert!(says("{id: a, in: a}", "").contains("subsystem a: it is in itself"));
    let (why, d) = load("{id: a, in: b}, {id: b, in: a}", "in: a,");
    assert!(why.contains("subsystem a: it is in itself"), "{why}");
    assert_eq!(boxes::path(&d, "k"), None);
    // on the outer canvas, so it can be seen and mended
    let v = boxes::view(&d, None).unwrap();
    assert_eq!((v.blocks.len(), v.boxes.len()), (5, 2));
    edit(
        &mut d.clone(),
        json!([{"op": "remove_block", "id": "a"}, {"op": "dissolve_subsystem", "id": "b"}]),
    );
}

#[test]
fn a_whole_diagram_with_a_broken_box_is_refused() {
    let dir: PathBuf = std::env::temp_dir().join(format!("ff-boxes-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut ws = Workspace::open(&dir).unwrap();
    ws.create("a", Some(nested())).unwrap();
    assert_eq!(ws.get("a").unwrap().0, nested());
    let mut d = nested();
    d.subsystems[1].within = Some("inner".into());
    let why = ws.replace("a", None, d).unwrap_err().to_string();
    assert_eq!(why, "subsystem inner: it is in itself");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_canvas_shows_a_box_as_one_block_with_the_wires_that_go_over_its_edge() {
    let d = nested();
    let seen = |scope: Option<&str>| {
        let v = boxes::view(&d, scope).unwrap().d;
        let ids: Vec<String> = v.blocks.iter().map(|b| b.id.clone()).collect();
        let wires: Vec<String> = (v.wires.iter())
            .map(|w| format!("{} {}", w.from, w.to))
            .collect();
        (ids.join(" "), wires.join(", "))
    };
    assert_eq!(
        seen(None),
        ("out outer".into(), "outer.sum.out out.in".into())
    );
    assert_eq!(
        seen(Some("outer")),
        (
            "speed bias inner".into(),
            "speed.out inner.k.in, bias.out inner.sum.in2, inner.sum.out out.in".into()
        )
    );
    assert_eq!(
        seen(Some("inner")),
        (
            "k sum".into(),
            "speed.out k.in, k.out sum.in1, bias.out sum.in2, sum.out out.in".into()
        )
    );
    assert!(boxes::view(&d, Some("zz")).is_err());
}

#[test]
fn arrange_works_on_one_canvas_and_a_box_is_one_block() {
    let mut d = nested();
    let ids = |m: Option<Vec<Moved>>| m.unwrap().into_iter().map(|x| x.id).collect::<Vec<_>>();
    let before = d.clone();
    let layered = |v: Value| {
        let mut op = json!({"op": "arrange", "layout": "layered"});
        op.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        json!([op])
    };
    // the outer canvas has a box, 200 wide, and the block it feeds, one gap of 80 to the right
    let moved = ids(edit(&mut d, layered(json!({}))));
    assert_eq!(moved, ["out", "outer"]);
    assert_eq!(at(&d, "outer"), Some([0.0, 0.0]));
    assert_eq!(at(&d, "out").unwrap()[0], 280.0);
    for id in ["k", "sum", "speed", "inner"] {
        assert_eq!(at(&d, id), at(&before, id), "{id} is on another canvas");
    }
    edit(&mut d, layered(json!({"in": "outer"})));
    let b = [
        at(&d, "speed").unwrap(),
        at(&d, "bias").unwrap(),
        at(&d, "inner").unwrap(),
    ];
    assert!(
        b[0][0] == 0.0 && b[1][0] == 0.0 && b[2][0] == 240.0,
        "{b:?}"
    );
    let no = |v: Value| refused(&before, layered(v));
    assert_eq!(no(json!({"ids": ["k"]})), "unknown block `k` in ids");
    assert_eq!(no(json!({"in": "zz"})), "no subsystem `zz`");
}

/// The size of a box: an input and an output share a row, a terminal has its own, and a port with two wires is one.
#[test]
fn a_box_is_as_high_as_its_ports() {
    use ferrofire::model::diagram::layout::size;
    let high = |d: &Diagram, scope: Option<&str>, id: &str| {
        let v = boxes::view(d, scope).unwrap().d;
        size(&v, v.blocks.iter().find(|b| b.id == id).unwrap())
    };
    let d = nested();
    assert_eq!(high(&d, None, "outer"), [200.0, 80.0]);
    // two inputs beside one output
    assert_eq!(high(&d, Some("outer"), "inner"), [200.0, 100.0]);
    // a tank with one valve that fills it and one that drains it: its port has a wire in and a wire out, and is one port
    let y = "version: 2
dt: 1
subsystems: [{id: b}]
blocks:
  - {id: t, type: tank, in: b}
  - {id: v1, type: valve}
  - {id: v2, type: valve}
wires: [{from: v1.b, to: t.w}, {from: t.w, to: v2.a}]
";
    assert_eq!(high(&parse(y).unwrap(), None, "b"), [200.0, 80.0]);
    // the terminal under an output that is read
    let read = y
        .replace("  - {id: v1,", "  - {id: o, type: output}\n  - {id: v1,")
        .replace("wires: [", "wires: [{from: t.level, to: o.in}, ");
    assert_eq!(high(&parse(&read).unwrap(), None, "b"), [200.0, 100.0]);
}

#[test]
fn an_issue_and_an_explanation_say_where_the_block_is() {
    let mut d = nested();
    assert!(actions::explain(&d, Path::new("."), "flow")
        .unwrap()
        .starts_with("flow"));
    edit(
        &mut d,
        json!([{"op": "make_subsystem", "id": "ends", "title": "Ends", "ids": ["out"]}]),
    );
    let text = actions::explain(&d, Path::new("."), "flow").unwrap();
    assert!(text.starts_with("in Ends › out\n"), "{text}");
    edit(
        &mut d,
        json!([{"op": "disconnect", "from": "speed.out", "to": "k.in"}]),
    );
    let issues = actions::validate(&d, Path::new("."));
    assert_eq!(issues[0].block.as_deref(), Some("k"));
    assert_eq!(issues[0].path.as_deref(), Some("outer › Pump house › k"));
}
