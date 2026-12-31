use ferrofire::model::diagram::{parse, to_yaml, Param};
use ferrofire::model::Model;
use ferrofire::studio::workspace::{EventKind, Kind, Op, Workspace, WsError};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-studio-{}-{t}", std::process::id()));
    fs::remove_dir_all(&d).ok();
    fs::create_dir_all(&d).unwrap();
    d
}

fn add(id: &str, ty: &str, params: &[(&str, Param)]) -> Op {
    Op::AddBlock {
        within: None,
        id: id.into(),
        ty: ty.into(),
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
        at: None,
    }
}

fn wire(a: &str, b: &str) -> Op {
    Op::Connect {
        from: a.into(),
        to: b.into(),
    }
}

fn ws_with_a(t: &str) -> Workspace {
    let mut ws = Workspace::open(&dir(t)).unwrap();
    ws.create("a", None).unwrap();
    ws
}

fn const_out() -> Vec<Op> {
    vec![
        add("c", "constant", &[("value", Param::Num(1.0))]),
        add("o", "output", &[]),
        wire("c.out", "o.in"),
    ]
}

/// Rewrite `a.yaml` by hand with an mtime that differs from anything the workspace wrote.
fn hand_write(ws: &Workspace, text: &str) {
    let p = ws.dir().join("a.yaml");
    fs::write(&p, text).unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(100))
        .unwrap();
}

#[test]
fn create_edit_autosaves() {
    let mut ws = ws_with_a("autosave");
    assert_eq!(ws.edit("a", None, &const_out()).unwrap().rev, 2);
    let ops = [add("k", "constant", &[("value", Param::Num(2.0))])];
    assert_eq!(ws.edit("a", None, &ops).unwrap().rev, 3);
    let (d, rev) = ws.get("a").unwrap();
    assert_eq!((rev, d.blocks.len(), d.wires.len()), (3, 3, 1));
    let on_disk = parse(&fs::read_to_string(ws.dir().join("a.yaml")).unwrap()).unwrap();
    assert_eq!(on_disk, d);
    assert!(!ws.dir().join("a.yaml.tmp").exists());
    let s = ws.list();
    assert_eq!((s[0].name.as_str(), s[0].rev, s[0].blocks), ("a", 3, 3));
}

#[test]
fn create_twice_and_missing() {
    let mut ws = ws_with_a("create");
    assert_eq!(ws.create("a", None), Err(WsError::Exists("a".into())));
    assert_eq!(ws.get("zz"), Err(WsError::NotFound("zz".into())));
    assert!(ws.edit("zz", None, &[]).is_err());
    let mut d = ws.get("a").unwrap().0;
    d.version = 1;
    assert!(matches!(ws.create("b", Some(d)), Err(WsError::Invalid(_))));
    ws.delete("a").unwrap();
    assert!(!ws.dir().join("a.yaml").exists());
    assert_eq!(ws.get("a"), Err(WsError::NotFound("a".into())));
}

#[test]
fn edit_is_atomic() {
    let mut ws = ws_with_a("atomic");
    let before = fs::read_to_string(ws.dir().join("a.yaml")).unwrap();
    let mut rx = ws.subscribe();
    let ops = [add("ok", "output", &[]), wire("ok.in", "nobody.in")];
    assert!(matches!(ws.edit("a", None, &ops), Err(WsError::Invalid(_))));
    assert_eq!(ws.get("a").unwrap().1, 1);
    assert!(ws.get("a").unwrap().0.blocks.is_empty());
    assert_eq!(fs::read_to_string(ws.dir().join("a.yaml")).unwrap(), before);
    assert!(rx.try_recv().is_err());
}

#[test]
fn remove_block_drops_its_wires() {
    let mut ws = ws_with_a("remove");
    ws.edit("a", None, &const_out()).unwrap();
    ws.edit("a", None, &[Op::RemoveBlock { id: "c".into() }])
        .unwrap();
    let d = ws.get("a").unwrap().0;
    assert_eq!(d.blocks.len(), 1);
    assert!(d.wires.is_empty());
    assert!(ws
        .edit("a", None, &[Op::RemoveBlock { id: "c".into() }])
        .is_err());
}

#[test]
fn set_params_null_removes() {
    let mut ws = ws_with_a("params");
    ws.edit("a", None, &const_out()).unwrap();
    let set: Vec<Op> = serde_json::from_str(
        r#"[{"op":"set_params","id":"c","params":{"value":3.5,"extra":"x"}}]"#,
    )
    .unwrap();
    ws.edit("a", None, &set).unwrap();
    assert_eq!(ws.get("a").unwrap().0.blocks[0].params.len(), 2);
    let unset: Vec<Op> =
        serde_json::from_str(r#"[{"op":"set_params","id":"c","params":{"extra":null}}]"#).unwrap();
    ws.edit("a", None, &unset).unwrap();
    let p = &ws.get("a").unwrap().0.blocks[0].params;
    assert_eq!(p.get("value"), Some(&Param::Num(3.5)));
    assert_eq!(p.len(), 1);
}

#[test]
fn ops_deserialize_from_json() {
    let j = r#"[{"op":"add_block","id":"g","type":"gain","params":{"k":2},"at":[1,2]},
        {"op":"move","id":"g","at":[3,4]},
        {"op":"set_model","dt":0.1,"substeps":2,"params":[["x",1.5]],"publish":["g"]},
        {"op":"disconnect","from":"a.out","to":"b.in"}]"#;
    let ops: Vec<Op> = serde_json::from_str(j).unwrap();
    assert_eq!(ops.len(), 4);
    let mut ws = ws_with_a("json");
    ws.edit("a", None, &ops[..3]).unwrap();
    let d = ws.get("a").unwrap().0;
    assert_eq!(d.blocks[0].at, Some([3.0, 4.0]));
    assert_eq!(
        (d.dt, d.substeps, d.params, d.publish),
        (
            0.1,
            Some(2),
            vec![("x".to_string(), 1.5)],
            Some(vec!["g".to_string()])
        )
    );
}

#[test]
fn structure_is_checked() {
    let mut ws = ws_with_a("structure");
    ws.edit("a", None, &const_out()).unwrap();
    let rev = ws.get("a").unwrap().1;
    let no = |ws: &mut Workspace, ops: &[Op]| {
        assert!(
            matches!(ws.edit("a", None, ops), Err(WsError::Invalid(_))),
            "{ops:?}"
        )
    };
    no(&mut ws, &[add("c", "constant", &[])]); // duplicate id
    no(&mut ws, &[add("Bad", "constant", &[])]); // id pattern
    no(&mut ws, &[add("z", "nonesuch", &[])]); // unknown type
    no(
        &mut ws,
        &[Op::AddBlock {
            within: None,
            id: "z".into(),
            ty: "constant".into(),
            params: BTreeMap::new(),
            at: Some([f64::NAN, 0.0]),
        }],
    );
    no(
        &mut ws,
        &[
            add("p", "output", &[]),
            wire("c.out", "p.in"),
            wire("c.out", "o.in"),
        ],
    ); // o.in already driven
    no(&mut ws, &[wire("o.in", "c.out")]); // wrong direction
    no(&mut ws, &[wire("c.out", "o.nope")]); // no such port
    no(&mut ws, &[wire("c", "o.in")]); // not block.port
    no(
        &mut ws,
        &[Op::Disconnect {
            from: "c.out".into(),
            to: "nobody.in".into(),
        }],
    );
    no(
        &mut ws,
        &[Op::Move {
            id: "c".into(),
            at: [f64::INFINITY, 0.0],
        }],
    );
    no(
        &mut ws,
        &[Op::Move {
            id: "nobody".into(),
            at: [0.0, 0.0],
        }],
    );
    no(
        &mut ws,
        &[Op::SetParams {
            id: "nobody".into(),
            params: BTreeMap::new(),
        }],
    );
    for dt in [0.0, -1.0, f64::NAN] {
        no(
            &mut ws,
            &[Op::SetModel {
                dt: Some(dt),
                substeps: None,
                params: None,
                publish: None,
            }],
        );
    }
    assert_eq!(ws.get("a").unwrap().1, rev);
    // fan-out from one output is fine, and a disconnect then a reconnect works
    ws.edit("a", None, &[add("p", "output", &[]), wire("c.out", "p.in")])
        .unwrap();
    ws.edit(
        "a",
        None,
        &[
            Op::Disconnect {
                from: "c.out".into(),
                to: "o.in".into(),
            },
            wire("c.out", "o.in"),
        ],
    )
    .unwrap();
    assert_eq!(ws.get("a").unwrap().0.wires.len(), 2);
}

#[test]
fn terminals_wire_to_terminals_only() {
    let mut ws = ws_with_a("terminals");
    let ops = [
        add("b1", "bus", &[]),
        add("l1", "line", &[]),
        add("l2", "line", &[]),
        add("c", "constant", &[]),
    ];
    ws.edit("a", None, &ops).unwrap();
    // many wires on one terminal
    ws.edit("a", None, &[wire("l1.a", "b1.t"), wire("l2.a", "b1.t")])
        .unwrap();
    let no = |ws: &mut Workspace, ops: &[Op]| {
        assert!(
            matches!(ws.edit("a", None, ops), Err(WsError::Invalid(_))),
            "{ops:?}"
        )
    };
    no(&mut ws, &[wire("l1.a", "b1.t")]); // the same wire twice
    no(&mut ws, &[wire("c.out", "b1.t")]); // signal to terminal
    no(&mut ws, &[wire("l1.p_from", "b1.t")]);
    no(&mut ws, &[wire("l1.b", "c.nope")]);
    assert_eq!(ws.get("a").unwrap().0.wires.len(), 2);
}

#[test]
fn stale_base_rev_conflicts() {
    let mut ws = ws_with_a("stale");
    ws.edit("a", Some(1), &const_out()).unwrap();
    assert_eq!(
        ws.edit("a", Some(1), &[add("x", "output", &[])]),
        Err(WsError::Conflict { current: 2 })
    );
    let d = ws.get("a").unwrap().0;
    assert_eq!(
        ws.replace("a", Some(1), d.clone()),
        Err(WsError::Conflict { current: 2 })
    );
    assert_eq!(ws.replace("a", Some(2), d).unwrap(), 3);
    // without base_rev the later edit wins
    assert_eq!(
        ws.edit("a", None, &[add("x", "output", &[])]).unwrap().rev,
        4
    );
}

#[test]
fn events_in_order() {
    let mut ws = Workspace::open(&dir("events")).unwrap();
    let mut rx = ws.subscribe();
    ws.create("a", None).unwrap();
    ws.edit("a", None, &const_out()[..1]).unwrap();
    ws.edit("a", None, &const_out()[1..2]).unwrap();
    ws.delete("a").unwrap();
    let evs: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    let got: Vec<_> = evs
        .iter()
        .map(|e| {
            (
                e.name.as_str(),
                e.rev,
                e.kind,
                e.diagram.as_ref().map(|d| d.blocks.len()),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("a", 1, EventKind::Changed, Some(0)),
            ("a", 2, EventKind::Changed, Some(1)),
            ("a", 3, EventKind::Changed, Some(2)),
            ("a", 3, EventKind::Deleted, None)
        ]
    );
}

#[test]
fn rescan_picks_up_disk_edits() {
    let mut ws = ws_with_a("rescan");
    assert!(ws.rescan().is_empty(), "our own write is not a disk edit");
    let mut rx = ws.subscribe();
    hand_write(
        &ws,
        "version: 2\ndt: 0.1\nblocks:\n  - id: k\n    type: output\n",
    );
    assert_eq!(ws.rescan(), ["a"]);
    assert!(ws.rescan().is_empty());
    let (d, rev) = ws.get("a").unwrap();
    assert_eq!((rev, d.dt, d.blocks.len()), (2, 0.1, 1));
    let e = rx.try_recv().unwrap();
    assert_eq!(
        (e.rev, e.kind, e.diagram.unwrap().dt),
        (2, EventKind::Changed, 0.1)
    );
    // a new file appears, then goes away
    fs::write(ws.dir().join("b.yaml"), "version: 2\ndt: 0.2\n").unwrap();
    assert_eq!(ws.rescan(), ["b"]);
    assert_eq!(ws.get("b").unwrap().1, 1);
    fs::remove_file(ws.dir().join("b.yaml")).unwrap();
    assert_eq!(ws.rescan(), ["b"]);
    assert_eq!(ws.get("b"), Err(WsError::NotFound("b".into())));
    assert_eq!(rx.try_recv().unwrap().name, "b");
    assert_eq!(rx.try_recv().unwrap().kind, EventKind::Deleted);
}

#[test]
fn broken_file_on_disk_is_not_overwritten() {
    let mut ws = ws_with_a("broken");
    let mut rx = ws.subscribe();
    hand_write(&ws, "blocks: [");
    assert!(ws.rescan().is_empty());
    let e = rx.try_recv().unwrap();
    assert_eq!((e.kind, e.rev), (EventKind::Error, 1));
    assert!(e.error.unwrap().contains("a.yaml"));
    assert_eq!(ws.get("a").unwrap().1, 1);
    assert_eq!(
        fs::read_to_string(ws.dir().join("a.yaml")).unwrap(),
        "blocks: ["
    );
    // one error per bad write, not one per poll
    assert!(ws.rescan().is_empty());
    assert!(rx.try_recv().is_err());
    // a version 2 file with an unknown field also keeps the good diagram
    let p = ws.dir().join("a.yaml");
    fs::write(&p, "version: 2\ndt: 0.1\nbogus: 1\n").unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(200))
        .unwrap();
    ws.rescan();
    assert_eq!(rx.try_recv().unwrap().kind, EventKind::Error);
    assert_eq!(ws.get("a").unwrap().0.dt, 0.05);
}

#[test]
fn bad_names_refused() {
    let mut ws = Workspace::open(&dir("names")).unwrap();
    for n in [
        "../x",
        "a/b",
        "A",
        "",
        &"a".repeat(65),
        "-a",
        "x.yaml",
        "/etc/x",
    ] {
        assert_eq!(ws.create(n, None), Err(WsError::BadName(n.into())), "{n:?}");
        assert_eq!(ws.get(n), Err(WsError::BadName(n.into())));
        assert_eq!(ws.delete(n), Err(WsError::BadName(n.into())));
        assert_eq!(ws.edit(n, None, &[]), Err(WsError::BadName(n.into())));
    }
    for n in ["a", "0a", "a_b-c", &"a".repeat(64)] {
        ws.create(n, None).unwrap();
    }
    assert!(WsError::BadName("x".into()).to_string().contains("`x`"));
    assert!(WsError::Conflict { current: 7 }.to_string().contains('7'));
}

#[test]
fn v1_files_are_models_and_other_versions_are_errors() {
    let d = dir("v1");
    fs::copy("data/models/waterway.yaml", d.join("waterway.yaml")).unwrap();
    fs::write(d.join("v2.yaml"), "version: 2\ndt: 0.05\n").unwrap();
    fs::write(d.join("v3.yaml"), "version: 3\ndt: 0.05\n").unwrap();
    fs::write(d.join("note.txt"), "x").unwrap();
    fs::write(d.join("Bad Name.yaml"), "version: 2\ndt: 0.05\n").unwrap();
    let mut ws = Workspace::open(&d).unwrap();
    let names: Vec<_> = ws.list().into_iter().map(|s| (s.name, s.kind)).collect();
    assert_eq!(
        names,
        [
            ("v2".to_string(), Kind::Diagram),
            ("waterway".to_string(), Kind::Model)
        ]
    );
    assert!(ws.rescan().is_empty());
    assert_eq!(
        ws.create("waterway", None),
        Err(WsError::Exists("waterway".into()))
    );
    let mut rx = ws.subscribe();
    fs::write(d.join("v4.yaml"), "version: 4\ndt: 0.05\n").unwrap();
    assert!(ws.rescan().is_empty());
    let e = rx.try_recv().unwrap();
    assert_eq!((e.name.as_str(), e.kind), ("v4", EventKind::Error));
    assert!(e.error.unwrap().contains("unsupported version 4"));
}

#[test]
fn revisions_never_go_back_across_delete_and_recreate() {
    let mut ws = ws_with_a("highwater");
    ws.edit("a", None, &const_out()).unwrap();
    ws.delete("a").unwrap();
    assert_eq!(ws.create("a", None).unwrap(), 3);
    // a file that vanishes behind our back and returns
    fs::remove_file(ws.dir().join("a.yaml")).unwrap();
    assert_eq!(ws.rescan(), ["a"]);
    fs::write(ws.dir().join("a.yaml"), "version: 2\ndt: 0.2\n").unwrap();
    assert_eq!(ws.rescan(), ["a"]);
    assert_eq!(ws.get("a").unwrap().1, 4);
    assert_eq!(
        ws.edit("a", Some(1), &const_out()),
        Err(WsError::Conflict { current: 4 })
    );
}

#[test]
fn unreadable_directory_deletes_nothing() {
    let mut ws = ws_with_a("vanished");
    let mut rx = ws.subscribe();
    let d = ws.dir().to_path_buf();
    let moved = d.with_extension("away");
    fs::rename(&d, &moved).unwrap();
    assert!(ws.rescan().is_empty());
    assert_eq!(ws.get("a").unwrap().1, 1);
    assert!(rx.try_recv().is_err());
    fs::rename(&moved, &d).unwrap();
    assert!(ws.rescan().is_empty());
    assert_eq!(ws.get("a").unwrap().1, 1);
}

#[test]
fn autosave_temp_names_are_unique_and_cleaned_up() {
    let mut ws = ws_with_a("tmpname");
    // a stale temp of another process never blocks or leaks into a save
    fs::write(ws.dir().join(".a.yaml.1.0.tmp"), "junk").unwrap();
    ws.edit("a", None, &const_out()).unwrap();
    let mut left: Vec<_> = fs::read_dir(ws.dir())
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, [".a.yaml.1.0.tmp", "a.yaml"]);
    // a failed save leaves no temp file and keeps the last good diagram
    fs::remove_file(ws.dir().join(".a.yaml.1.0.tmp")).unwrap();
    fs::remove_file(ws.dir().join("a.yaml")).unwrap();
    fs::create_dir(ws.dir().join("a.yaml")).unwrap(); // rename onto a directory fails
    let more = [add("k", "constant", &[("value", Param::Num(2.0))])];
    assert!(matches!(ws.edit("a", None, &more), Err(WsError::Io(_))));
    assert_eq!(ws.get("a").unwrap().1, 2);
    let names: Vec<_> = fs::read_dir(ws.dir()).unwrap().collect();
    assert_eq!(names.len(), 1);
}

#[test]
fn fluid_terminal_names_its_kind() {
    let mut ws = ws_with_a("fluid_clash");
    let ops = [
        add(
            "t",
            "tank",
            &[("area", Param::Num(1.0)), ("depth", Param::Num(1.0))],
        ),
        add("v", "valve", &[("cv", Param::Num(1.0))]),
    ];
    ws.edit("a", None, &ops).unwrap();
    let e = format!(
        "{:?}",
        ws.edit("a", None, &[wire("t.w", "v.cmd")]).unwrap_err()
    );
    assert!(
        e.contains("a fluid terminal cannot be wired to a signal port"),
        "{e}"
    );
}

fn arrange_op(layout: &str, direction: &str) -> Op {
    serde_json::from_value(
        serde_json::json!({"op": "arrange", "layout": layout, "direction": direction}),
    )
    .unwrap()
}

#[test]
fn two_arranges_in_one_edit_report_first_from_and_last_to() {
    let mut ws = ws_with_a("arrange2");
    ws.edit("a", None, &const_out()).unwrap();
    let e = ws
        .edit(
            "a",
            None,
            &[arrange_op("layered", "lr"), arrange_op("layered", "tb")],
        )
        .unwrap();
    let moved = e.moved.unwrap();
    let o = moved.iter().find(|m| m.id == "o").unwrap();
    assert_eq!((o.from, o.to), (None, [0.0, 120.0]));
    assert_eq!(moved.iter().filter(|m| m.id == "o").count(), 1);
    // a block the second arrange puts back where it started is not reported
    let e = ws
        .edit(
            "a",
            None,
            &[arrange_op("layered", "lr"), arrange_op("layered", "tb")],
        )
        .unwrap();
    assert_eq!(e.moved.unwrap(), vec![]);
}

const V1: &str = "version: 1\ndt: 0.1\ninputs:\n  x: {tag: x}\noutputs:\n  y: {tag: y, expr: x}\n";

#[test]
fn create_model_writes_and_lists_as_model() {
    let mut ws = Workspace::open(&dir("cm")).unwrap();
    let mut rx = ws.subscribe();
    let rev = ws.create_model("m", V1).unwrap();
    assert_eq!(rev, 1);
    assert_eq!(fs::read_to_string(ws.dir().join("m.yaml")).unwrap(), V1);
    let l = ws.list();
    assert_eq!(
        (l[0].name.as_str(), l[0].kind, l[0].blocks),
        ("m", Kind::Model, 0)
    );
    assert_eq!(ws.model_text("m").unwrap(), V1);
    assert!(matches!(ws.get("m"), Err(WsError::RunOnly(_))));
    let e = rx.try_recv().unwrap();
    assert_eq!(
        (e.name.as_str(), e.kind, e.rev),
        ("m", EventKind::Changed, 1)
    );
    assert!(e.diagram.is_none());
    assert_eq!(e.form, Kind::Model);
    // a diagram and a model share the list, sorted by name
    ws.create("a", None).unwrap();
    let names: Vec<_> = ws.list().into_iter().map(|s| (s.name, s.kind)).collect();
    assert_eq!(
        names,
        [
            ("a".to_string(), Kind::Diagram),
            ("m".to_string(), Kind::Model)
        ]
    );
    ws.delete("m").unwrap();
    assert!(!ws.dir().join("m.yaml").exists());
    assert!(matches!(ws.model_text("m"), Err(WsError::NotFound(_))));
    // a recreated model never reuses a revision
    assert_eq!(ws.create_model("m", V1).unwrap(), 2);
}

#[test]
fn create_model_refuses_an_existing_diagram_name() {
    let mut ws = ws_with_a("cmx");
    assert_eq!(ws.create_model("a", V1), Err(WsError::Exists("a".into())));
    assert_eq!(ws.create("a", None), Err(WsError::Exists("a".into())));
    ws.create_model("m", V1).unwrap();
    assert_eq!(ws.create_model("m", V1), Err(WsError::Exists("m".into())));
    assert_eq!(ws.create("m", None), Err(WsError::Exists("m".into())));
    assert!(matches!(
        ws.create_model("A b", V1),
        Err(WsError::BadName(_))
    ));
    assert!(matches!(
        ws.create_model("n", "version: 2\ndt: 1\n"),
        Err(WsError::Invalid(_))
    ));
    assert!(!ws.dir().join("n.yaml").exists());
    // a model is not editable as a diagram
    assert!(matches!(ws.edit("m", None, &[]), Err(WsError::RunOnly(_))));
}

#[test]
fn rescan_picks_up_a_version_1_file_as_a_model() {
    let mut ws = Workspace::open(&dir("rs1")).unwrap();
    fs::write(ws.dir().join("m.yaml"), V1).unwrap();
    assert_eq!(ws.rescan(), ["m"]);
    assert_eq!(ws.list()[0].kind, Kind::Model);
    assert_eq!(ws.model_text("m").unwrap(), V1);
    // opened afresh, the same
    let ws2 = Workspace::open(ws.dir()).unwrap();
    assert_eq!(ws2.list()[0].kind, Kind::Model);
    // changed on disk: reloaded
    let mut ws = ws;
    let p = ws.dir().join("m.yaml");
    fs::write(&p, format!("{V1}# edited\n")).unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(100))
        .unwrap();
    assert_eq!(ws.rescan(), ["m"]);
    assert!(ws.model_text("m").unwrap().ends_with("# edited\n"));
    // rewritten as a diagram: it is a diagram now, and no longer a model
    fs::write(&p, "version: 2\ndt: 0.1\nblocks: []\nwires: []\n").unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(200))
        .unwrap();
    assert_eq!(ws.rescan(), ["m"]);
    assert_eq!(ws.list().len(), 1);
    assert_eq!(ws.list()[0].kind, Kind::Diagram);
    // removed on disk
    fs::remove_file(&p).unwrap();
    assert_eq!(ws.rescan(), ["m"]);
    assert!(ws.list().is_empty());
}

#[test]
fn a_model_from_a_template_is_created_with_its_notice() {
    use ferrofire::templates::find;
    let mut ws = Workspace::open(&dir("tpl")).unwrap();
    let c = ws
        .create_from_template(&find("waterway").unwrap(), "w")
        .unwrap();
    assert_eq!((c.kind, c.rev, c.notice), (Kind::Model, 1, None));
    assert!(ws
        .model_text("w")
        .unwrap()
        .starts_with("# template: waterway\n"));
    let c = ws
        .create_from_template(&find("ieee9").unwrap(), "g")
        .unwrap();
    assert_eq!((c.kind, c.rev), (Kind::Diagram, 1));
    assert_eq!(ws.get("g").unwrap().0.version, 2);
    // taken, bad, unknown: nothing written
    let before = fs::read_dir(ws.dir()).unwrap().count();
    assert_eq!(
        ws.create_from_template(&find("ieee9").unwrap(), "w"),
        Err(WsError::Exists("w".into()))
    );
    assert_eq!(
        ws.create_from_template(&find("ieee9").unwrap(), "g"),
        Err(WsError::Exists("g".into()))
    );
    assert!(matches!(
        ws.create_from_template(&find("ieee9").unwrap(), "../x"),
        Err(WsError::BadName(_))
    ));
    assert_eq!(fs::read_dir(ws.dir()).unwrap().count(), before);
}

#[test]
fn a_failed_template_create_removes_its_extra_files() {
    use ferrofire::templates::Template;
    let mut ws = Workspace::open(&dir("tplx")).unwrap();
    let m = "name: x\ntitle: X\ncategory: water\nform: model\ndescription: d\nsource: {citation: c, url: u, licence: l}\ntry_first: []\nfiles:\n  - {from: a, as: \"{name}.yaml\"}\n  - {from: b, as: \"{name}.csv\"}\n";
    let t = Template::parse(m, &[("a", "version: 3\n"), ("b", "1,2\n")]).unwrap();
    assert!(matches!(
        ws.create_from_template(&t, "x"),
        Err(WsError::Invalid(_))
    ));
    assert_eq!(fs::read_dir(ws.dir()).unwrap().count(), 0);
}

#[test]
fn a_model_edited_to_a_bad_version_reports_its_own_rev() {
    let d = dir("modbad");
    fs::copy("data/models/waterway.yaml", d.join("w.yaml")).unwrap();
    let mut ws = Workspace::open(&d).unwrap();
    let mut rx = ws.subscribe();
    let p = d.join("w.yaml");
    fs::write(&p, "version: 3\ndt: 0.05\n").unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(200))
        .unwrap();
    assert!(ws.rescan().is_empty());
    let e = rx.try_recv().unwrap();
    assert_eq!((e.kind, e.rev), (EventKind::Error, 1));
}

#[test]
fn shrinking_a_variadic_block_drops_wires_to_ports_that_are_gone() {
    let mut ws = ws_with_a("shrink");
    let text = |s: &str| Param::Text(s.into());
    let k = |id| add(id, "constant", &[("value", Param::Num(1.0))]);
    ws.edit(
        "a",
        None,
        &[
            add("s", "sum", &[("signs", text("++"))]),
            k("c1"),
            k("c2"),
            wire("c1.out", "s.in1"),
            wire("c2.out", "s.in2"),
        ],
    )
    .unwrap();
    let set: Vec<Op> =
        serde_json::from_str(r#"[{"op":"set_params","id":"s","params":{"signs":"+"}}]"#).unwrap();
    ws.edit("a", None, &set).unwrap();
    let (d, _) = ws.get("a").unwrap();
    let ends: Vec<_> = d.wires.iter().map(|w| w.to.as_str()).collect();
    assert_eq!(ends, ["s.in1"]);
    // get-then-replace works on what the edit left
    ws.replace("a", None, d).unwrap();
}

#[test]
fn deleting_a_file_that_is_already_gone_succeeds() {
    let mut ws = ws_with_a("gone");
    fs::remove_file(ws.dir().join("a.yaml")).unwrap();
    let mut rx = ws.subscribe();
    ws.delete("a").unwrap();
    assert_eq!(ws.get("a"), Err(WsError::NotFound("a".into())));
    assert_eq!(rx.try_recv().unwrap().kind, EventKind::Deleted);
    // a file that cannot be removed for another reason is still an error
    ws.create("b", None).unwrap();
    fs::remove_file(ws.dir().join("b.yaml")).unwrap();
    fs::create_dir(ws.dir().join("b.yaml")).unwrap();
    assert!(matches!(ws.delete("b"), Err(WsError::Io(_))));
    assert!(ws.get("b").is_ok());
}

#[test]
fn a_same_mtime_edit_of_another_size_is_seen() {
    let mut ws = ws_with_a("sig");
    let p = ws.dir().join("a.yaml");
    let m = fs::metadata(&p).unwrap().modified().unwrap();
    fs::write(
        &p,
        "version: 2\ndt: 0.5\nblocks: []\nwires: []\n# longer than before\n",
    )
    .unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(m)
        .unwrap();
    assert_eq!(ws.rescan(), ["a"]);
    assert_eq!(ws.get("a").unwrap().0.dt, 0.5);
}

#[test]
fn an_edit_never_saves_over_a_broken_hand_edit() {
    let mut ws = ws_with_a("handedit");
    hand_write(&ws, "blocks: [");
    // before the poll noticed: the edit itself looks at the disk
    let e = ws.edit("a", None, &const_out()).unwrap_err();
    assert!(
        matches!(&e, WsError::Invalid(m) if m.contains("a.yaml") && m.contains("parse")),
        "{e:?}"
    );
    assert!(matches!(
        ws.replace("a", None, ws.get("a").unwrap().0),
        Err(WsError::Invalid(_))
    ));
    assert_eq!(
        fs::read_to_string(ws.dir().join("a.yaml")).unwrap(),
        "blocks: ["
    );
    // after the poll too
    ws.rescan();
    assert!(ws.edit("a", None, &const_out()).is_err());
    assert_eq!(
        fs::read_to_string(ws.dir().join("a.yaml")).unwrap(),
        "blocks: ["
    );
    // once the user fixes the file, edits work again, on what they wrote
    hand_write(&ws, "version: 2\ndt: 0.2\n");
    let rev = ws.edit("a", None, &const_out()).unwrap().rev;
    assert_eq!(rev, 3);
    assert_eq!(ws.get("a").unwrap().0.dt, 0.2);
}

#[test]
fn set_model_substeps_is_bounded() {
    let mut ws = ws_with_a("substeps");
    let sub = |n: usize| {
        serde_json::from_value::<Vec<Op>>(serde_json::json!([{"op": "set_model", "substeps": n}]))
            .unwrap()
    };
    for n in [0, 10_001] {
        assert!(
            matches!(ws.edit("a", None, &sub(n)), Err(WsError::Invalid(m)) if m.contains("substeps")),
            "{n}"
        );
    }
    for n in [1, 10_000] {
        ws.edit("a", None, &sub(n)).unwrap();
        assert_eq!(ws.get("a").unwrap().0.substeps, Some(n));
    }
}

#[test]
fn an_edit_made_off_the_lock_is_refused_when_the_diagram_moved_on() {
    let mut ws = ws_with_a("snap");
    let (_, rev) = ws.snapshot("a", None).unwrap();
    let (mut d, _) = ws.get("a").unwrap();
    ws.edit("a", None, &const_out()).unwrap(); // someone else got in
    d.dt = 0.5;
    assert_eq!(
        ws.commit_edit("a", rev, d, None),
        Err(WsError::Conflict { current: 2 })
    );
    assert_eq!(ws.get("a").unwrap().0.blocks.len(), 2, "their edit stands");
}

#[test]
fn edit_shared_arranges_off_the_lock_and_commits() {
    use ferrofire::studio::workspace::edit_shared;
    let mut ws = ws_with_a("shared");
    ws.edit("a", None, &const_out()).unwrap();
    let ws = std::sync::Arc::new(std::sync::Mutex::new(ws));
    let e = edit_shared(&ws, "a", Some(2), &[arrange_op("layered", "lr")]).unwrap();
    assert_eq!(e.rev, 3);
    assert_eq!(e.moved.unwrap().len(), 2);
    assert_eq!(
        edit_shared(&ws, "a", Some(2), &[arrange_op("layered", "tb")]),
        Err(WsError::Conflict { current: 3 })
    );
    // the lock is free while the layout runs: a layout error leaves it usable
    assert!(edit_shared(&ws, "a", None, &[wire("x.out", "y.in")]).is_err());
    assert_eq!(ws.lock().unwrap().get("a").unwrap().1, 3);
}

#[test]
fn concurrent_edits_without_base_rev_all_land() {
    use ferrofire::studio::workspace::edit_shared;
    let ws = std::sync::Arc::new(std::sync::Mutex::new(ws_with_a("lww")));
    let hs: Vec<_> = (0..6)
        .map(|_| {
            let ws = ws.clone();
            std::thread::spawn(move || {
                (0..10).for_each(|_| {
                    edit_shared(&ws, "a", None, &[arrange_op("layered", "lr")]).unwrap();
                })
            })
        })
        .collect();
    hs.into_iter().for_each(|h| h.join().unwrap());
    assert_eq!(ws.lock().unwrap().get("a").unwrap().1, 61);
}

#[test]
fn ibr_plant_opens_in_studio() {
    let d = dir("ibr-plant");
    fs::copy("data/models/ibr-plant.yaml", d.join("ibr-plant.yaml")).unwrap();
    let ws = Workspace::open(&d).unwrap();
    let names: Vec<_> = ws.list().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["ibr-plant"]);
}

fn prog_op(name: &str, coil: &str) -> Op {
    serde_json::from_value(serde_json::json!({
        "op": "set_program", "name": name,
        "program": {
            "vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL"},
                     {"name": coil, "address": "%QX0.0", "type": "BOOL"}],
            "rungs": [[{"contact": "a"}, {"coil": coil}]]
        }
    }))
    .unwrap()
}

#[test]
fn set_program_creates_then_replaces() {
    let mut ws = ws_with_a("setprog");
    let r1 = ws.edit("a", None, &[prog_op("p", "q")]).unwrap().rev;
    let (d, rev) = ws.get("a").unwrap();
    assert_eq!((rev, d.programs.len()), (r1, 1));
    assert_eq!(d.programs["p"].vars[1].name, "q");
    // a second name adds; the same name replaces and nothing is deleted
    ws.edit("a", None, &[prog_op("p", "z"), prog_op("r", "q")])
        .unwrap();
    let (d, _) = ws.get("a").unwrap();
    assert_eq!(d.programs.len(), 2);
    assert_eq!(d.programs["p"].vars[1].name, "z");
    // saved to disk
    assert!(fs::read_to_string(ws.dir().join("a.yaml"))
        .unwrap()
        .contains("programs:"));
}

#[test]
fn desc_via_set_program() {
    let mut ws = ws_with_a("setprog-desc");
    let op: Op = serde_json::from_value(serde_json::json!({
        "op": "set_program", "name": "p",
        "program": {
            "vars": [{"name": "a", "address": "%IX0.0", "type": "BOOL", "desc": "Start"},
                     {"name": "q", "address": "%QX0.0", "type": "BOOL"}],
            "rungs": [[{"contact": "a"}, {"coil": "q"}]]
        }
    }))
    .unwrap();
    ws.edit("a", None, &[op]).unwrap();
    let (d, _) = ws.get("a").unwrap();
    assert_eq!(d.programs["p"].vars[0].desc.as_deref(), Some("Start"));
    assert_eq!(d.programs["p"].vars[1].desc, None);
    assert!(fs::read_to_string(ws.dir().join("a.yaml"))
        .unwrap()
        .contains("desc: Start"));
}

#[test]
fn set_program_is_atomic_with_a_bad_op() {
    let mut ws = ws_with_a("setprog-atomic");
    let rev = ws.get("a").unwrap().1;
    let bad = wire("nope.out", "o.in");
    let e = ws.edit("a", None, &[prog_op("p", "q"), bad]).unwrap_err();
    assert!(matches!(e, WsError::Invalid(_)), "{e}");
    let (d, r) = ws.get("a").unwrap();
    assert!(d.programs.is_empty());
    assert_eq!(r, rev);
    // a bad name is refused with the name
    let e = ws.edit("a", None, &[prog_op("Bad Name", "q")]).unwrap_err();
    assert!(e.to_string().contains("Bad Name"), "{e}");
}

#[test]
fn import_tc6_op_adds_programs() {
    let mut ws = ws_with_a("tc6op");
    let xml = fs::read_to_string("tests/fixtures/tc6/start_stop_ton.xml").unwrap();
    let op = Op::ImportTc6 { xml, into: None };
    ws.edit("a", None, &[op]).unwrap();
    let (d, _) = ws.get("a").unwrap();
    assert!(d.programs.contains_key("start_stop_ton"));
    // a bad file fails the whole edit
    let op = Op::ImportTc6 {
        xml: "<project".into(),
        into: None,
    };
    let e = ws.edit("a", None, &[prog_op("p", "q"), op]).unwrap_err();
    assert!(e.to_string().contains("TC6 XML"), "{e}");
    assert_eq!(ws.get("a").unwrap().0.programs.len(), 1);
}

#[test]
fn import_tc6_into_names_the_one_program() {
    let mut ws = ws_with_a("tc6into");
    let xml = fs::read_to_string("tests/fixtures/tc6/start_stop_ton.xml").unwrap();
    let into = |xml: &str, n: &str| Op::ImportTc6 {
        xml: xml.into(),
        into: Some(n.into()),
    };
    ws.edit("a", None, &[prog_op("p", "q")]).unwrap();
    // one LD pou: it replaces `p` under that name, and the pou's own name is not added
    ws.edit("a", None, &[into(&xml, "p")]).unwrap();
    let (d, _) = ws.get("a").unwrap();
    assert_eq!(d.programs.keys().collect::<Vec<_>>(), ["p"]);
    assert_eq!(d.programs["p"].vars.len(), 6);
    // several LD pous (or none): refused, nothing changes
    let two = xml.replace("</pous>", "<pou name=\"b\"><body><LD/></body></pou></pous>");
    let e = ws.edit("a", None, &[into(&two, "p")]).unwrap_err();
    assert!(e.to_string().contains("2 LD pous"), "{e}");
    // the pou's own name need not be valid: `into` renames it
    let odd = xml.replace("name=\"start_stop_ton\"", "name=\"My Pou 1\"");
    assert_ne!(odd, xml);
    ws.edit(
        "a",
        None,
        &[Op::ImportTc6 {
            xml: odd.clone(),
            into: None,
        }],
    )
    .unwrap_err();
    ws.edit("a", None, &[into(&odd, "p")]).unwrap();
    assert_eq!(ws.get("a").unwrap().0.programs["p"].vars.len(), 6);
    // a bad target name is refused with the name
    let e = ws.edit("a", None, &[into(&xml, "Bad Name")]).unwrap_err();
    assert!(e.to_string().contains("Bad Name"), "{e}");
    assert_eq!(ws.get("a").unwrap().0.programs.len(), 1);
}

#[test]
fn a_model_event_carries_its_text_and_dt_and_a_model_read_has_dt() {
    let mut ws = Workspace::open(&dir("mev")).unwrap();
    let mut rx = ws.subscribe();
    ws.create_model("m", V1).unwrap();
    let e = rx.try_recv().unwrap();
    assert_eq!((e.text.as_deref(), e.dt), (Some(V1), Some(0.1)));
    assert!(e.diagram.is_none());
    // changed on disk: the event has the new text and dt
    let p = ws.dir().join("m.yaml");
    let v2 = V1.replace("dt: 0.1", "dt: 0.25");
    fs::write(&p, &v2).unwrap();
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(100))
        .unwrap();
    assert_eq!(ws.rescan(), ["m"]);
    let e = rx.try_recv().unwrap();
    assert_eq!((e.text.as_deref(), e.dt), (Some(v2.as_str()), Some(0.25)));
    assert_eq!(ws.model_dt("m"), Some(0.25));
    assert_eq!(ws.model_dt("nope"), None);
}

fn disable(id: &str, disabled: bool) -> Op {
    Op::SetDisabled {
        id: id.into(),
        disabled,
    }
}

fn rename(id: &str, to: &str) -> Op {
    Op::RenameBlock {
        id: id.into(),
        to: to.into(),
    }
}

fn tag(t: &str) -> [(&'static str, Param); 1] {
    [("tag", Param::Text(t.into()))]
}

#[test]
fn set_disabled_is_written_only_when_true() {
    let mut ws = ws_with_a("disabled");
    ws.edit("a", None, &const_out()).unwrap();
    let file = ws.dir().join("a.yaml");
    let before = fs::read_to_string(&file).unwrap();
    assert!(!before.contains("disabled"), "{before}");
    ws.edit("a", None, &[disable("c", true)]).unwrap();
    let off = fs::read_to_string(&file).unwrap();
    assert!(off.contains("disabled: true"), "{off}");
    assert!(parse(&off).unwrap().blocks[0].disabled);
    // the file keeps the block and its wire
    assert_eq!(ws.get("a").unwrap().0.wires.len(), 1);
    ws.edit("a", None, &[disable("c", false)]).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert!(ws.edit("a", None, &[disable("zz", true)]).is_err());
}

#[test]
fn disabled_blocks_and_their_wires_are_not_compiled() {
    let mut ws = ws_with_a("compile");
    let mut ops = const_out();
    ops[1] = add("o", "output", &tag("kept"));
    ops.extend([
        add("g", "gain", &[("gain", Param::Num(2.0))]),
        add("p", "output", &tag("gone")),
        wire("c.out", "g.in"),
        wire("g.out", "p.in"),
        Op::SetModel {
            dt: None,
            substeps: None,
            params: None,
            publish: Some(vec!["gone".into(), "kept".into()]),
        },
    ]);
    ws.edit("a", None, &ops).unwrap();
    // a block that loses its driver gets the normal error
    ws.edit("a", None, &[disable("g", true)]).unwrap();
    let e = Model::load(&to_yaml(&ws.get("a").unwrap().0))
        .err()
        .unwrap();
    assert!(e.contains("block p: input `in` is not connected"), "{e}");
    ws.edit("a", None, &[disable("p", true)]).unwrap();
    let off = Model::load(&to_yaml(&ws.get("a").unwrap().0)).unwrap();
    ws.edit(
        "a",
        None,
        &[
            Op::RemoveBlock { id: "g".into() },
            Op::RemoveBlock { id: "p".into() },
            Op::SetModel {
                dt: None,
                substeps: None,
                params: None,
                publish: Some(vec!["kept".into()]),
            },
        ],
    )
    .unwrap();
    let without = Model::load(&to_yaml(&ws.get("a").unwrap().0)).unwrap();
    let tags = |m: &Model| {
        m.tags()
            .map(|(t, k)| (t.to_string(), k, m.get(t)))
            .collect::<Vec<_>>()
    };
    assert_eq!(tags(&off), tags(&without));
}

/// Only a file written by hand can hold this: the error names the id, not a wire that went with the disabled twin.
#[test]
fn a_disabled_block_with_a_taken_id_is_a_duplicate() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: c, type: constant, params: {value: 2}, disabled: true}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n";
    let e = Model::load(y).err().unwrap();
    assert!(e.contains("block c: duplicate id"), "{e}");
}

#[test]
fn rename_block_follows_wires_tags_publish_and_breaker() {
    let mut ws = ws_with_a("rename");
    ws.edit(
        "a",
        None,
        &[
            add("c", "constant", &[("value", Param::Num(1.0))]),
            add("g", "gain", &[("gain", Param::Num(2.0))]),
            add("o", "output", &tag("g.out")),
            add("o2", "output", &tag("g.mine")),
            add("br", "breaker", &[("on", Param::Text("g".into()))]),
            wire("c.out", "g.in"),
            wire("g.out", "o.in"),
            wire("c.out", "o2.in"),
            Op::SetModel {
                dt: None,
                substeps: None,
                params: None,
                publish: Some(vec!["g.out".into(), "g.mine".into()]),
            },
        ],
    )
    .unwrap();
    ws.edit("a", None, &[rename("g", "boost")]).unwrap();
    let d = ws.get("a").unwrap().0;
    assert_eq!(d.blocks[1].id, "boost");
    let ends: Vec<String> = d
        .wires
        .iter()
        .map(|w| format!("{} {}", w.from, w.to))
        .collect();
    assert_eq!(ends, ["c.out boost.in", "boost.out o.in", "c.out o2.in"]);
    assert_eq!(d.blocks[2].params["tag"], Param::Text("boost.out".into()));
    // not a port of the block: a name of the user's own
    assert_eq!(d.blocks[3].params["tag"], Param::Text("g.mine".into()));
    assert_eq!(d.blocks[4].params["on"], Param::Text("boost".into()));
    assert_eq!(d.publish, Some(vec!["boost.out".into(), "g.mine".into()]));
}

#[test]
fn rename_block_refuses_a_bad_or_taken_id_and_is_atomic() {
    let mut ws = ws_with_a("rename-bad");
    ws.edit("a", None, &const_out()).unwrap();
    let before = ws.get("a").unwrap();
    let say = |ws: &mut Workspace, ops: &[Op]| ws.edit("a", None, ops).unwrap_err().to_string();
    assert_eq!(say(&mut ws, &[rename("c", "o")]), "block o: duplicate id");
    assert_eq!(
        say(&mut ws, &[rename("c", "A b")]),
        "block `A b`: id must match [a-z][a-z0-9_]*"
    );
    assert_eq!(say(&mut ws, &[rename("zz", "k")]), "no block `zz`");
    say(&mut ws, &[rename("c", "k"), rename("o", "k")]);
    assert_eq!(ws.get("a").unwrap(), before);
    // to its own id: nothing to do
    ws.edit("a", None, &[rename("c", "c")]).unwrap();
    assert_eq!(ws.get("a").unwrap().0, before.0);
}
