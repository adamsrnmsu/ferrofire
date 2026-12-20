use ferrofire::model::diagram::parse;
use ferrofire::studio::suggest::*;
use std::path::Path;

fn sg(t: &Table, ty: &str, port: Option<&str>) -> Vec<(String, usize)> {
    next_steps(t, ty, port)
        .into_iter()
        .map(|s| (s.to, s.count))
        .collect()
}

fn total(v: &[(String, usize)]) -> usize {
    v.iter().map(|(_, n)| n).sum()
}

#[test]
fn table_counts_wires_from_shipped_diagrams_and_skips_run_only_models() {
    use ferrofire::templates::{self, Form};
    // expected: wires of every diagram-form template plus each lesson's last reference, counted independently
    let mut want = Table::default();
    let mut diagrams = 0;
    for tpl in templates::all() {
        if tpl.manifest.form == Form::Diagram {
            diagrams += 1;
            want.add_for_test(&parse(&templates::instantiate(&tpl, "x").unwrap()[0].1).unwrap());
        }
    }
    assert!(diagrams > 0);
    for l in ferrofire::lessons::all() {
        // a run-only lesson has no diagram, so it adds nothing, like a run-only template
        if !ferrofire::lessons::run_only(&l) {
            let last = l.steps.len() - 1;
            want.add_for_test(&ferrofire::studio::lessons::reference_at(&l, last).unwrap());
        }
    }
    let t = Table::build();
    let all = sg(&t, "constant", None);
    // run-only models contribute nothing: the built table equals the independent count exactly
    assert_eq!(all, sg(&want, "constant", None));
    assert_eq!(format!("{t:?}"), format!("{want:?}"));
    assert!(total(&all) > 1, "{all:?}");
    // a port filter keeps only wires that start on that port
    assert_eq!(total(&sg(&t, "constant", Some("out"))), total(&all));
    assert!(sg(&t, "constant", Some("nope")).is_empty());
    assert!(templates::all()
        .iter()
        .any(|x| x.manifest.form == Form::Model));
}

#[test]
fn next_steps_ranked_by_count_then_name() {
    let mut t = Table::default();
    for y in [
        "version: 2\ndt: 0.1\nblocks:\n  - {id: a, type: constant, params: {value: 1}}\n  - {id: g, type: gain, params: {gain: 1}}\n  - {id: o, type: output, params: {tag: o}}\n  - {id: p, type: output, params: {tag: p}}\nwires:\n  - {from: a.out, to: g.in}\n  - {from: a.out, to: o.in}\n  - {from: a.out, to: p.in}\n",
        "version: 2\ndt: 0.1\nblocks:\n  - {id: a, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: a.out, to: o.in}\n  - {from: a.out, to: ghost.in}\n",
    ] {
        t.add(&parse(y).unwrap());
    }
    assert_eq!(
        sg(&t, "constant", None),
        [("output.in".to_string(), 3), ("gain.in".to_string(), 1)]
    );
}

#[test]
fn unknown_type_is_empty_not_error() {
    assert!(sg(table(), "no_such_block", None).is_empty());
    assert!(sg(table(), "constant", Some("no_such_port")).is_empty());
}

#[test]
fn param_names_lists_params_inputs_and_tags_for_expression_params_only() {
    let d = parse("version: 2\ndt: 0.1\nparams:\n  kp: 2\n  ki: 1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: e, type: expression, params: {expr: in1, n: 1}}\n  - {id: o, type: output, params: {tag: out_tag}}\nwires:\n  - {from: c.out, to: e.in1}\n  - {from: e.out, to: o.in}\n").unwrap();
    let dir = Path::new(".");
    assert_eq!(
        param_names(&d, dir, "e", "expr").unwrap(),
        ["in1", "ki", "kp", "out_tag"]
    );
    assert!(param_names(&d, dir, "c", "value").unwrap().is_empty());
    assert!(param_names(&d, dir, "e", "nope").unwrap().is_empty());
    assert!(param_names(&d, dir, "zz", "expr").is_err());
}

#[test]
fn table_is_built_once() {
    assert!(std::ptr::eq(table(), table()));
}
