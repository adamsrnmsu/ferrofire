//! PLCopen TC6 import and export of the LD subset (plan task 6). The fixture is hand-written from the schema, not saved
//! by OpenPLC Editor; namespace and element names are unverified (bead ferrofire-d5o).
use ferrofire::model::diagram::ladder::{solo_model, Program};
use ferrofire::model::diagram::tc6::{export, import};

const NS: &str = "http://www.plcopen.org/xml/tc6_0201";

fn prog(yaml: &str) -> Program {
    serde_saphyr::from_str(yaml).unwrap()
}

fn one(xml: &str) -> Program {
    let mut v = import(xml).unwrap();
    assert_eq!(v.len(), 1);
    v.remove(0).1
}

/// A project with one pou `p`, declaring `vars` (the inside of `<localVars>`) and holding `ld`.
fn pou(vars: &str, ld: &str) -> String {
    format!(
        "<project xmlns=\"{NS}\"><types><pous><pou name=\"p\" pouType=\"program\"><interface><localVars>{vars}</localVars>\
         </interface><body><LD>{ld}</LD></body></pou></pous></types></project>"
    )
}

fn var(name: &str, addr: &str, ty: &str) -> String {
    let a = if addr.is_empty() {
        String::new()
    } else {
        format!(" address=\"{addr}\"")
    };
    format!("<variable name=\"{name}\"{a}><type><{ty}/></type></variable>")
}

const BITS: &str = "<variable name=\"a\"><type><BOOL/></type></variable><variable name=\"b\"><type><BOOL/></type></variable>\
    <variable name=\"c\"><type><BOOL/></type></variable><variable name=\"x\"><type><BOOL/></type></variable>\
    <variable name=\"y\"><type><BOOL/></type></variable>";

fn conns(srcs: &str) -> String {
    let c: String = srcs
        .split(',')
        .map(|s| format!("<connection refLocalId=\"{s}\"/>"))
        .collect();
    format!("<connectionPointIn>{c}</connectionPointIn>")
}

fn left(id: u32, y: u32) -> String {
    format!("<leftPowerRail localId=\"{id}\"><position x=\"0\" y=\"{y}\"/></leftPowerRail>")
}

fn contact(id: u32, v: &str, srcs: &str) -> String {
    format!("<contact localId=\"{id}\" negated=\"false\" edge=\"none\">{}<variable>{v}</variable></contact>", conns(srcs))
}

fn coil(id: u32, v: &str, srcs: &str) -> String {
    format!("<coil localId=\"{id}\" negated=\"false\" storage=\"none\">{}<variable>{v}</variable></coil>", conns(srcs))
}

fn err(xml: &str) -> String {
    import(xml).unwrap_err()
}

// ---------------------------------------------------------------- fixture and round trips

const PROGRAM: &str = "
vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: stop, address: '%IX0.1', type: BOOL}
  - {name: high, address: '%IX0.2', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: alarm, address: '%QX0.1', type: BOOL}
  - {name: seal, type: BOOL}
rungs:
  - - parallel: [[{contact: start}], [{contact: seal}]]
    - {contact: stop, nc: true}
    - {coil: seal}
  - - {contact: seal}
    - {coil: motor}
  - - {contact: high}
    - {timer: TON, instance: t1, preset_ms: 3000}
    - {coil: alarm}
";

#[test]
fn import_fixture_matches_the_yaml_program() {
    let xml = std::fs::read_to_string("tests/fixtures/tc6/start_stop_ton.xml").unwrap();
    let got = import(&xml).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "start_stop_ton");
    assert_eq!(got[0].1, prog(PROGRAM));
}

/// Every element kind, a three-way parallel, parallel inside parallel, a fan-out to two coils, ordered branches.
const EVERYTHING: &str = "
vars:
  - {name: a, address: '%IX0.0', type: BOOL}
  - {name: b, address: '%IX0.1', type: BOOL}
  - {name: w, address: '%IW0', type: INT, init: 4}
  - {name: out1, address: '%QX0.0', type: BOOL}
  - {name: out2, address: '%QX0.1', type: BOOL}
  - {name: q, address: '%QW0', type: INT}
  - {name: m, type: BOOL, init: 1}
rungs:
  - - parallel: [[{contact: a}], [{contact: b, nc: true}], [{contact: m}]]
    - {coil: out1, mode: set}
  - - {contact: a}
    - parallel:
        - [{coil: out1, mode: reset}]
        - [{contact: b}, {coil: out2}]
  - - {contact: a}
    - parallel: [[{contact: b}, {contact: m}], [{contact: out1, nc: true}]]
    - {timer: TOF, instance: t2, preset_ms: 1500}
    - {coil: out2}
  - - {contact: a}
    - {timer: TP, instance: t3, preset_ms: 700.5}
    - {counter: CTU, instance: c1, preset: 5, reset: b}
    - {counter: CTD, instance: c2, preset: 3}
    - {compare: '>=', a: w, b: 3}
    - {compare: '!=', a: c1.CV, b: t3.ET}
    - {move: w, to: q}
    - {math: ADD, a: q, b: 1, to: q}
    - {coil: out1}
  - - {contact: t2.Q}
    - {counter: CTD, instance: c3, preset: 9, reset: a}
    - {math: DIV, a: q, b: w, to: q}
    - {coil: out2}
";

#[test]
fn export_then_import_round_trips() {
    let p = prog(EVERYTHING);
    let xml = export("everything", &p);
    let got = import(&xml).unwrap();
    assert_eq!(got, vec![("everything".to_string(), p)]);
}

#[test]
fn each_operator_and_kind_round_trips() {
    let mut rungs = vec![];
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        rungs.push(format!("- [{{compare: '{op}', a: w, b: 7}}, {{coil: y}}]"));
    }
    for op in ["ADD", "SUB", "MUL", "DIV"] {
        rungs.push(format!("- [{{math: {op}, a: w, b: -2.5, to: z}}]"));
    }
    for k in ["TON", "TOF", "TP"] {
        rungs.push(format!(
            "- [{{contact: x}}, {{timer: {k}, instance: i{}, preset_ms: 0}}]",
            k.to_lowercase()
        ));
    }
    for m in ["set", "reset", "normal"] {
        rungs.push(format!("- [{{contact: x}}, {{coil: y, mode: {m}}}]"));
    }
    let y = format!(
        "vars:\n  - {{name: x, type: BOOL}}\n  - {{name: y, type: BOOL}}\n  - {{name: w, type: INT}}\n  - {{name: z, type: INT}}\nrungs:\n{}\n",
        rungs.iter().map(|r| format!("  {r}")).collect::<Vec<_>>().join("\n")
    );
    let p = prog(&y);
    let got = one(&export("p", &p));
    // the canonical form of a coil `mode: normal` is no mode at all
    let want = prog(&y.replace(", mode: normal", ""));
    assert_eq!(got, want);
}

#[test]
fn export_pins_the_bytes_of_a_small_program() {
    let p = prog(
        "vars:\n  - {name: a, address: '%IX0.0', type: BOOL, init: 1}\n  - {name: q, address: '%QW0', type: INT}\nrungs:\n  - - {contact: a, nc: true}\n    - {move: 4, to: q}\n",
    );
    let want = std::fs::read_to_string("tests/fixtures/tc6/export_small.xml").unwrap();
    assert_eq!(export("small", &p), want);
}

#[test]
fn export_pins_the_bytes_of_every_element_kind() {
    let p = prog(EVERYTHING);
    let want = std::fs::read_to_string("tests/fixtures/tc6/export_everything.xml").unwrap();
    assert_eq!(export("everything", &p), want);
}

#[test]
fn export_escapes_markup_in_names() {
    let p = prog("vars:\n  - {name: 'a<b&\"c>', type: BOOL}\nrungs:\n  - - {contact: 'a<b&\"c>'}\n    - {coil: 'a<b&\"c>'}\n");
    let xml = export("p<1>", &p);
    assert!(xml.contains("name=\"p&lt;1&gt;\""), "{xml}");
    assert!(
        xml.contains("<variable>a&lt;b&amp;&quot;c&gt;</variable>"),
        "{xml}"
    );
    assert!(roxmltree_parses(&xml));
}

fn roxmltree_parses(xml: &str) -> bool {
    // the export of a program with odd names is still well-formed XML (import then refuses the name, see below)
    import(xml).is_err() && !err(xml).contains("XML")
}

// ---------------------------------------------------------------- reduction

#[test]
fn a_fan_out_is_a_parallel_of_coils_in_document_order() {
    let ld = format!(
        "{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(3, "x", "2"),
        coil(4, "y", "2")
    );
    let p = one(&pou(BITS, &ld));
    let want =
        prog("vars: []\nrungs:\n  - - {contact: a}\n    - parallel: [[{coil: x}], [{coil: y}]]\n");
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn rungs_follow_the_rail_position_not_the_document() {
    let ld = format!(
        "{}{}{}{}{}{}",
        left(1, 90),
        contact(2, "a", "1"),
        coil(3, "x", "2"),
        left(4, 10),
        contact(5, "b", "4"),
        coil(6, "y", "5")
    );
    let p = one(&pou(BITS, &ld));
    let want = prog("vars: []\nrungs:\n  - - {contact: b}\n    - {coil: y}\n  - - {contact: a}\n    - {coil: x}\n");
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn rails_without_positions_keep_document_order() {
    let ld = "<leftPowerRail localId=\"1\"/><leftPowerRail localId=\"4\"/>".to_string()
        + &contact(2, "a", "1")
        + &coil(3, "x", "2")
        + &contact(5, "b", "4")
        + &coil(6, "y", "5");
    let p = one(&pou(BITS, &ld));
    let want = prog("vars: []\nrungs:\n  - - {contact: a}\n    - {coil: x}\n  - - {contact: b}\n    - {coil: y}\n");
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn legs_from_the_rail_that_end_in_their_own_coils_are_separate_rungs() {
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(3, "x", "2"),
        contact(4, "b", "1"),
        coil(5, "y", "4")
    );
    let p = one(&pou(BITS, &ld));
    // linked only through the shared rail, so two rungs (it used to read as one parallel)
    let want = prog("vars: []\nrungs:\n  - - {contact: a}\n    - {coil: x}\n  - - {contact: b}\n    - {coil: y}\n");
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn a_rung_that_starts_with_a_parallel_of_coil_legs_round_trips_as_one_rung() {
    let p = prog(
        "vars:\n  - {name: a, type: BOOL}\n  - {name: b, type: BOOL}\n  - {name: x, type: BOOL}\n  - {name: y, type: BOOL}\n  - {name: w, type: INT}\nrungs:\n  - - parallel: [[{contact: a}, {coil: x}], [{coil: y}], [{contact: b}, {move: w, to: w}]]\n  - - {contact: b}\n    - {coil: x}\n",
    );
    assert_eq!(one(&export("p", &p)), p);
}

#[test]
fn one_right_rail_pin_joins_legs_and_separate_pins_do_not() {
    let ld = |pins: &str| {
        format!(
            "{}{}{}{}{}<rightPowerRail localId=\"6\">{pins}</rightPowerRail>",
            left(1, 0),
            contact(2, "a", "1"),
            coil(3, "x", "2"),
            contact(4, "b", "1"),
            coil(5, "y", "4")
        )
    };
    let rungs = |pins: &str| one(&pou(BITS, &ld(pins))).rungs.len();
    assert_eq!(rungs(&conns("3,5")), 1);
    assert_eq!(rungs(&(conns("3") + &conns("5"))), 2);
    // every pin is checked, not only the first
    for bad in ["99", "x"] {
        let e = import(&pou(BITS, &ld(&(conns("3") + &conns(bad))))).unwrap_err();
        assert!(e.contains("refLocalId"), "{e}");
    }
}

#[test]
fn branches_order_by_their_first_element() {
    // branch [a, x] sits at document positions 2 and 4, branch [y] at 3: the first element decides, not the last.
    // Behind a contact so that the legs share an element rather than only the rail.
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(2, "c", "1"),
        contact(3, "a", "2"),
        coil(4, "y", "2"),
        coil(5, "x", "3")
    );
    let want = prog("vars: []\nrungs:\n  - - {contact: c}\n    - parallel: [[{contact: a}, {coil: x}], [{coil: y}]]\n");
    assert_eq!(one(&pou(BITS, &ld)).rungs, want.rungs);
}

#[test]
fn tc6_refuses_what_it_cannot_reduce() {
    // a bridge: the cross contact 4 feeds both outputs
    let ld = format!(
        "{}{}{}{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        contact(3, "b", "1"),
        contact(4, "c", "2,3"),
        contact(5, "a", "2,4"),
        contact(6, "b", "3,4"),
        coil(7, "x", "5,6")
    );
    let e = err(&pou(BITS, &ld));
    assert_eq!(
        e,
        "pou \"p\": rung at leftPowerRail localId 1 is not series/parallel reducible (localIds 2, 3, 4, 5, 6, 7)"
    );

    let e = err(&pou(&var("m", "%ML4", "BOOL"), ""));
    assert_eq!(
        e,
        "pou \"p\": variable `m`: address `%ML4` is not supported"
    );

    let bad = format!("{}<contact localId=\"2\" negated=\"false\" edge=\"sideways\">{}<variable>a</variable></contact>{}", left(1, 0), conns("1"), coil(3, "x", "2"));
    assert_eq!(
        err(&pou(BITS, &bad)),
        "pou \"p\": localId 2: edge=\"sideways\" is not supported"
    );
    let both = bad
        .replace("sideways", "rising")
        .replace("negated=\"false\"", "negated=\"true\"");
    assert_eq!(
        err(&pou(BITS, &both)),
        "pou \"p\": localId 2: a negated edge contact is not supported"
    );
}

#[test]
fn edge_contacts_import_and_round_trip() {
    for (attr, edge) in [("rising", "p"), ("falling", "n")] {
        let ld = format!("{}<contact localId=\"2\" negated=\"false\" edge=\"{attr}\">{}<variable>a</variable></contact>{}", left(1, 0), conns("1"), coil(3, "x", "2"));
        let p = one(&pou(BITS, &ld));
        assert_eq!(
            p.rungs,
            prog(&format!(
                "vars: []\nrungs: [[{{contact: a, edge: {edge}}}, {{coil: x}}]]"
            ))
            .rungs
        );
        let xml = export("p", &p);
        assert!(xml.contains(&format!("edge=\"{attr}\"")), "{xml}");
        assert_eq!(import(&xml).unwrap(), vec![("p".to_string(), p)]);
    }
}

#[test]
fn a_cycle_is_refused() {
    let ld = format!(
        "{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1,3"),
        contact(3, "b", "2"),
        coil(4, "x", "3")
    );
    let e = err(&pou(BITS, &ld));
    assert!(
        e.contains("not series/parallel reducible (localIds 2, 3, 4)"),
        "{e}"
    );
}

#[test]
fn a_bypass_wire_is_not_a_branch() {
    // contact 3 is fed by the rail and by contact 2: the empty path next to contact 2 is a short circuit
    let ld = format!(
        "{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        contact(3, "b", "1,2"),
        coil(4, "x", "3")
    );
    let e = err(&pou(BITS, &ld));
    assert!(
        e.contains("not series/parallel reducible (localIds 2, 3, 4)"),
        "{e}"
    );
}

#[test]
fn unconnected_and_misconnected_elements_are_refused() {
    // contact 3 has no input
    let ld = format!(
        "{}{}<contact localId=\"3\"><variable>b</variable></contact>{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(4, "x", "2")
    );
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 3 is not connected to a left power rail"
    );
    // a rail with nothing on it is an empty rung, a body with no rail an empty program
    assert_eq!(one(&pou(BITS, &left(1, 0))).rungs, vec![vec![]]);
    assert!(one(&pou(BITS, "")).rungs.is_empty());
    // a reference to nothing
    let ld = format!("{}{}", left(1, 0), contact(2, "a", "9"));
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 2: refLocalId 9 is not an element of this body"
    );
    // power from a variable
    let ld = format!(
        "{}<inVariable localId=\"5\"><expression>a</expression></inVariable>{}{}",
        left(1, 0),
        contact(2, "a", "5"),
        coil(3, "x", "2")
    );
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 2: refLocalId 5 is not a power element"
    );
    // one component holding two rails
    let ld = format!(
        "{}{}{}{}",
        left(1, 0),
        left(2, 5),
        contact(3, "a", "1,2"),
        coil(4, "x", "3")
    );
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 3 takes power from two left power rails"
    );
    // duplicate ids
    let ld = format!(
        "{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(2, "x", "2")
    );
    assert_eq!(err(&pou(BITS, &ld)), "pou \"p\": localId 2 appears twice");
}

#[test]
fn a_coil_feeds_the_next_element_and_round_trips() {
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(3, "x", "2"),
        contact(4, "b", "3"),
        coil(5, "y", "4")
    );
    let p = one(&pou(BITS, &ld));
    let want = prog("vars: []\nrungs:\n  - [{contact: a}, {coil: x}, {contact: b}, {coil: y}]\n");
    assert_eq!(p.rungs, want.rungs);
    assert_eq!(one(&export("p", &p)), p);
}

#[test]
fn elements_the_subset_lacks_are_refused() {
    for tag in [
        "jump",
        "label",
        "return",
        "connector",
        "continuation",
        "inOutVariable",
        "vendorElement",
        "action",
    ] {
        let ld = format!("{}<{tag} localId=\"7\"/>", left(1, 0));
        assert_eq!(
            err(&pou(BITS, &ld)),
            format!("pou \"p\": localId 7: element `{tag}` is not supported")
        );
    }
    let no_id = format!("{}<jump/>", left(1, 0));
    assert_eq!(
        err(&pou(BITS, &no_id)),
        "pou \"p\": element `jump` is not supported (it has no localId)"
    );
    // comments are not logic
    let ld = format!(
        "{}<comment localId=\"9\"><content>hi</content></comment>{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(3, "x", "2")
    );
    assert_eq!(one(&pou(BITS, &ld)).rungs.len(), 1);
}

#[test]
fn coils_the_model_cannot_hold_are_refused() {
    let neg = format!(
        "{}{}<coil localId=\"3\" negated=\"true\" storage=\"none\">{}<variable>x</variable></coil>",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2")
    );
    assert_eq!(
        err(&pou(BITS, &neg)),
        "pou \"p\": localId 3: negated coils are not supported"
    );
    let edge = neg.replace("negated=\"true\"", "negated=\"false\" edge=\"rising\"");
    assert_eq!(
        err(&pou(BITS, &edge)),
        "pou \"p\": localId 3: edge coils are not supported"
    );
    let odd = neg.replace(
        "negated=\"true\" storage=\"none\"",
        "negated=\"false\" storage=\"retain\"",
    );
    assert_eq!(
        err(&pou(BITS, &odd)),
        "pou \"p\": localId 3: coil storage `retain` is not supported"
    );
    let set = neg.replace(
        "negated=\"true\" storage=\"none\"",
        "negated=\"false\" storage=\"set\"",
    );
    assert_eq!(
        one(&pou(BITS, &set)).rungs,
        prog("vars: []\nrungs:\n  - - {contact: a}\n    - {coil: x, mode: set}\n").rungs
    );
}

#[test]
fn a_missing_or_odd_variable_is_refused() {
    let ld = format!(
        "{}<contact localId=\"2\">{}</contact>",
        left(1, 0),
        conns("1")
    );
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 2: contact has no variable"
    );
    let ld = format!(
        "{}{}{}",
        left(1, 0),
        contact(2, "Bad Name", "1"),
        coil(3, "x", "2")
    );
    assert_eq!(
        err(&pou(BITS, &ld)),
        "pou \"p\": localId 2: `Bad Name` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
    let ld = format!(
        "{}{}{}",
        left(1, 0),
        contact(2, "t1.Q.x", "1"),
        coil(3, "x", "2")
    );
    assert!(err(&pou(BITS, &ld)).contains("`t1.Q.x`"));
    let ld = format!(
        "{}{}{}",
        left(1, 0),
        contact(2, "t1.Q", "1"),
        coil(3, "x", "2")
    );
    assert_eq!(one(&pou(BITS, &ld)).rungs.len(), 1);
    let neg = format!(
        "{}<contact localId=\"2\" negated=\"maybe\">{}<variable>a</variable></contact>",
        left(1, 0),
        conns("1")
    );
    assert_eq!(
        err(&pou(BITS, &neg)),
        "pou \"p\": localId 2: negated=\"maybe\" is not a boolean"
    );
    let bad_id = format!(
        "{}<contact localId=\"-2\">{}<variable>a</variable></contact>",
        left(1, 0),
        conns("1")
    );
    assert_eq!(
        err(&pou(BITS, &bad_id)),
        "pou \"p\": element `contact` has a bad localId `-2`"
    );
    let bad_ref = format!("{}{}", left(1, 0), contact(2, "a", "x"));
    assert!(err(&pou(BITS, &bad_ref)).contains("refLocalId `x`"));
    let int_neg = format!(
        "{}<contact localId=\"2\" negated=\"1\">{}<variable>a</variable></contact>{}",
        left(1, 0),
        conns("1"),
        coil(3, "x", "2")
    );
    assert_eq!(
        one(&pou(BITS, &int_neg)).rungs,
        prog("vars: []\nrungs:\n  - - {contact: a, nc: true}\n    - {coil: x}\n").rungs
    );
}

// ---------------------------------------------------------------- variables

#[test]
fn variable_types_the_subset_lacks_are_refused() {
    for ty in ["TOD", "DINT", "WORD"] {
        let e = err(&pou(&var("v", "", ty), ""));
        assert_eq!(
            e,
            format!("pou \"p\": variable `v`: type {ty} is not supported (BOOL, INT, REAL and TIME only)"),
            "{ty}"
        );
    }
    for ty in ["STRING", "wstring", "WString"] {
        let e = err(&pou(&var("v", "", ty), ""));
        assert_eq!(
            e,
            "pou \"p\": variable `v`: type STRING is not supported: the simulation holds numbers only",
            "{ty}"
        );
    }
    let e = err(&pou(
        "<variable name=\"v\"><type><derived name=\"MyFb\"/></type></variable>",
        "",
    ));
    assert_eq!(
        e,
        "pou \"p\": variable `v`: type MyFb is not supported (BOOL, INT, REAL and TIME only)"
    );
    let e = err(&pou("<variable name=\"v\"/>", ""));
    assert_eq!(e, "pou \"p\": variable `v` has no type");
    let e = err(&pou("<variable><type><BOOL/></type></variable>", ""));
    assert_eq!(e, "pou \"p\": a variable has no name");
    // mixed case is no longer a refusal (IEC identifiers ignore case): `Up` loads as `up`
    assert_eq!(one(&pou(&var("Up", "", "BOOL"), "")).vars[0].name, "up");
    let e = err(&pou(&var("Up Down", "", "BOOL"), ""));
    assert_eq!(
        e,
        "pou \"p\": variable `Up Down`: `Up Down` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
}

#[test]
fn variable_groups_and_initial_values() {
    let xml = format!(
        "<project xmlns=\"{NS}\"><types><pous><pou name=\"p\"><interface>\
         <inputVars><variable name=\"i\" address=\"%IX1.0\"><type><BOOL/></type><initialValue><simpleValue value=\"TRUE\"/></initialValue></variable></inputVars>\
         <outputVars><variable name=\"o\" address=\"%QW2\"><type><INT/></type><initialValue><simpleValue value=\"-7\"/></initialValue></variable></outputVars>\
         <localVars><variable name=\"f\"><type><BOOL/></type><initialValue><simpleValue value=\"FALSE\"/></initialValue></variable>\
         <variable name=\"e\" address=\"\"><type><BOOL/></type></variable></localVars>\
         </interface><body><LD>{}{}{}</LD></body></pou></pous></types></project>",
        left(1, 0),
        contact(2, "i", "1"),
        coil(3, "f", "2")
    );
    let p = one(&xml);
    let want = prog(
        "vars:\n  - {name: i, address: '%IX1.0', type: BOOL, init: 1}\n  - {name: o, address: '%QW2', type: INT, init: -7}\n  - {name: f, type: BOOL, init: 0}\n  - {name: e, type: BOOL}\nrungs:\n  - - {contact: i}\n    - {coil: f}\n",
    );
    assert_eq!(p, want);
    let bad = xml.replace("value=\"-7\"", "value=\"seven\"");
    assert_eq!(
        err(&bad),
        "pou \"p\": variable `o`: initial value `seven` is not a number"
    );
    let ext = xml.replace("inputVars", "externalVars");
    assert_eq!(
        err(&ext),
        "pou \"p\": variable group `externalVars` is not supported"
    );
}

#[test]
fn instances_are_implied_by_the_blocks_not_declared() {
    let derived = |n: &str| {
        format!(
            "<variable name=\"i{}\"><type><derived name=\"{n}\"/></type></variable>",
            n.to_lowercase()
        )
    };
    let vars = format!(
        "{BITS}{}{}{}{}{}",
        derived("TON"),
        derived("TOF"),
        derived("TP"),
        derived("CTU"),
        derived("CTD")
    );
    let p = one(&pou(
        &vars,
        &format!(
            "{}{}{}",
            left(1, 0),
            contact(2, "a", "1"),
            coil(3, "x", "2")
        ),
    ));
    assert_eq!(p.vars.len(), 5);
}

// ---------------------------------------------------------------- project and blocks

#[test]
fn the_project_must_be_tc6() {
    assert!(err("<project xmlns=\"x\"").starts_with("TC6 XML: "));
    assert_eq!(
        err("<other xmlns=\"http://www.plcopen.org/xml/tc6_0201\"/>"),
        "not a PLCopen project: the root element is `other`"
    );
    assert_eq!(
        err("<project xmlns=\"urn:x\"/>"),
        "not a PLCopen TC6 (tc6_0201) project: the namespace is `urn:x`"
    );
    assert_eq!(
        err("<project/>"),
        "not a PLCopen TC6 (tc6_0201) project: the namespace is ``"
    );
    assert_eq!(
        err(&format!("<project xmlns=\"{NS}\"/>")),
        "the project has no program pou with an LD body (function and functionBlock pous are skipped)"
    );
}

#[test]
fn pous_without_an_ld_body_are_skipped() {
    let xml = format!(
        "<project xmlns=\"{NS}\"><types><pous><pou name=\"st\"><body><ST/></body></pou><pou name=\"empty\"/>\
         <pou name=\"a\"><body><LD>{}{}{}</LD></body></pou><pou name=\"b\"><body><LD>{}{}{}</LD></body></pou></pous></types></project>",
        left(1, 0), contact(2, "a", "1"), coil(3, "x", "2"), left(1, 0), contact(2, "b", "1"), coil(3, "y", "2")
    );
    let got = import(&xml).unwrap();
    assert_eq!(
        got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let unnamed = xml.replace("name=\"a\"", "");
    assert_eq!(err(&unnamed), "a pou has no name");
}

fn timer_xml(ty: &str, extra_in: &str, pt: &str, out: &str) -> String {
    let ld = format!(
        "{}{}<block localId=\"3\" typeName=\"{ty}\" instanceName=\"t1\"><inputVariables>\
         <variable formalParameter=\"IN\">{}</variable><variable formalParameter=\"PT\">{}</variable>{extra_in}</inputVariables>\
         <outputVariables><variable formalParameter=\"Q\"/></outputVariables></block>\
         <inVariable localId=\"4\"><expression>{pt}</expression></inVariable>{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        conns("4"),
        coil(5, "x", &format!("3{out}")),
    );
    pou(BITS, &ld)
}

#[test]
fn timer_presets_read_t_literals() {
    let want = |ms: &str| {
        prog(&format!("vars: []\nrungs:\n  - - {{contact: a}}\n    - {{timer: TON, instance: t1, preset_ms: {ms}}}\n    - {{coil: x}}\n")).rungs
    };
    for (lit, ms) in [
        ("T#3s", "3000"),
        ("T#250ms", "250"),
        ("t#1.5s", "1500"),
        ("TIME#2s", "2000"),
        ("time#10ms", "10"),
    ] {
        assert_eq!(one(&timer_xml("TON", "", lit, "")).rungs, want(ms), "{lit}");
    }
    for bad in ["T#1m", "3000", "T#1s500ms", "T#xs", "T#nan s", "T#infs"] {
        let e = err(&timer_xml("TON", "", bad, ""));
        assert_eq!(
            e,
            format!("pou \"p\": localId 3: `{bad}` is not a time literal (T#<n>s or T#<n>ms)"),
            "{bad}"
        );
    }
}

#[test]
fn a_timer_needs_its_pieces() {
    assert_eq!(
        err(&timer_xml(
            "TON",
            "<variable formalParameter=\"Z\"/>",
            "T#1s",
            ""
        )),
        "pou \"p\": localId 3: block TON has no input `Z`"
    );
    let no_pt = timer_xml("TON", "", "T#1s", "").replace(
        &format!("<variable formalParameter=\"PT\">{}</variable>", conns("4")),
        "",
    );
    assert_eq!(
        err(&no_pt),
        "pou \"p\": localId 3: block TON needs input `PT`"
    );
    let no_in = timer_xml("TON", "", "T#1s", "").replace(
        &format!("<variable formalParameter=\"IN\">{}</variable>", conns("2")),
        "",
    );
    assert_eq!(
        err(&no_in),
        "pou \"p\": localId 3 is not connected to a left power rail"
    );
    let no_inst = timer_xml("TON", "", "T#1s", "").replace(" instanceName=\"t1\"", "");
    assert_eq!(
        err(&no_inst),
        "pou \"p\": localId 3: block TON has no instanceName"
    );
    let bad_inst = timer_xml("TON", "", "T#1s", "").replace("\"t1\"", "\"T 1\"");
    assert_eq!(
        err(&bad_inst),
        "pou \"p\": localId 3: `T 1` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
    let bad_type = timer_xml("TON", "", "T#1s", "").replace("TON", "SEMA");
    assert_eq!(
        err(&bad_type),
        "pou \"p\": localId 3: block type `SEMA` is not supported"
    );
    let no_type = timer_xml("TON", "", "T#1s", "").replace(" typeName=\"TON\"", "");
    assert_eq!(
        err(&no_type),
        "pou \"p\": localId 3: block type `` is not supported"
    );
    // PT wired to a contact instead of a literal
    let from_el = timer_xml("TON", "", "T#1s", "").replace(
        &format!("<variable formalParameter=\"PT\">{}</variable>", conns("4")),
        &format!("<variable formalParameter=\"PT\">{}</variable>", conns("2")),
    );
    assert_eq!(
        err(&from_el),
        "pou \"p\": localId 3: input `PT` must come from an inVariable"
    );
    // two wires into PT
    let two = timer_xml("TON", "", "T#1s", "").replace(
        &format!("<variable formalParameter=\"PT\">{}</variable>", conns("4")),
        &format!(
            "<variable formalParameter=\"PT\">{}</variable>",
            conns("4,4")
        ),
    );
    assert_eq!(
        err(&two),
        "pou \"p\": localId 3: input `PT` has more than one wire"
    );
    // an inVariable with no expression
    let no_expr = timer_xml("TON", "", "T#1s", "").replace("<expression>T#1s</expression>", "");
    assert_eq!(
        err(&no_expr),
        "pou \"p\": localId 4: inVariable has no expression"
    );
}

#[test]
fn only_the_power_output_of_a_block_feeds_power() {
    assert_eq!(one(&timer_xml("TON", "", "T#1s", "")).rungs.len(), 1);
    let ld = timer_xml("TON", "", "T#1s", "").replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"Q\"/>",
    );
    assert_eq!(one(&ld).rungs.len(), 1);
    let et = timer_xml("TON", "", "T#1s", "").replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"ET\"/>",
    );
    assert_eq!(
        err(&et),
        "pou \"p\": localId 5: output `ET` of localId 3 is not a power output (use `Q`)"
    );
    let empty = timer_xml("TON", "", "T#1s", "").replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"\"/>",
    );
    assert_eq!(one(&empty).rungs.len(), 1);
}

fn counter_xml(ty: &str, inputs: &str) -> String {
    let (power, reset) = if ty == "CTU" {
        ("CU", "R")
    } else {
        ("CD", "LD")
    };
    let ld = format!(
        "{}{}<block localId=\"3\" typeName=\"{ty}\" instanceName=\"c1\"><inputVariables>\
         <variable formalParameter=\"{power}\">{}</variable>{}</inputVariables></block>\
         <inVariable localId=\"4\"><expression>12</expression></inVariable><inVariable localId=\"6\"><expression>b</expression></inVariable>{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        inputs.replace("RESET", reset),
        coil(5, "x", "3"),
    );
    pou(BITS, &ld)
}

#[test]
fn counters_read_preset_and_reset() {
    let pv = format!("<variable formalParameter=\"PV\">{}</variable>", conns("4"));
    let r = format!(
        "<variable formalParameter=\"RESET\">{}</variable>",
        conns("6")
    );
    for (ty, reset_key) in [("CTU", "reset: b, "), ("CTD", "reset: b, ")] {
        let p = one(&counter_xml(ty, &format!("{pv}{r}")));
        let want = prog(&format!("vars: []\nrungs:\n  - - {{contact: a}}\n    - {{counter: {ty}, instance: c1, {reset_key}preset: 12}}\n    - {{coil: x}}\n"));
        assert_eq!(p.rungs, want.rungs);
        let p = one(&counter_xml(ty, &pv));
        let want = prog(&format!("vars: []\nrungs:\n  - - {{contact: a}}\n    - {{counter: {ty}, instance: c1, preset: 12}}\n    - {{coil: x}}\n"));
        assert_eq!(p.rungs, want.rungs);
        assert_eq!(
            err(&counter_xml(ty, "")),
            format!("pou \"p\": localId 3: block {ty} needs input `PV`")
        );
    }
    let bad = counter_xml("CTU", &pv).replace(
        "<expression>12</expression>",
        "<expression>many</expression>",
    );
    assert_eq!(
        err(&bad),
        "pou \"p\": localId 3: `many` is not a number (a counter preset from a variable is not supported)"
    );
    let named = counter_xml(
        "CTU",
        &format!(
            "{pv}<variable formalParameter=\"R\">{}</variable>",
            conns("4")
        ),
    );
    assert_eq!(
        err(&named),
        "pou \"p\": localId 3: `12` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
}

fn math_xml(ty: &str, a: &str, b: &str, dest: &str) -> String {
    let ld = format!(
        "{}{}<block localId=\"3\" typeName=\"{ty}\"><inputVariables><variable formalParameter=\"EN\">{}</variable>\
         <variable formalParameter=\"IN1\">{}</variable><variable formalParameter=\"IN2\">{}</variable></inputVariables></block>\
         <inVariable localId=\"4\"><expression>{a}</expression></inVariable><inVariable localId=\"5\"><expression>{b}</expression></inVariable>{dest}{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        conns("4"),
        conns("5"),
        coil(7, "x", "3"),
    );
    pou(BITS, &ld)
}

fn out_var(id: u32, name: &str, block: u32, param: &str) -> String {
    format!("<outVariable localId=\"{id}\"><connectionPointIn><connection refLocalId=\"{block}\" formalParameter=\"{param}\"/></connectionPointIn><expression>{name}</expression></outVariable>")
}

#[test]
fn math_and_compare_blocks() {
    let dest = out_var(6, "y", 3, "OUT");
    let want = prog("vars: []\nrungs:\n  - - {contact: a}\n    - {math: MUL, a: b, b: 3, to: y}\n    - {coil: x}\n");
    assert_eq!(one(&math_xml("MUL", "b", "3", &dest)).rungs, want.rungs);
    // power from a math block is its ENO
    let eno = math_xml("MUL", "b", "3", &dest).replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"ENO\"/>",
    );
    assert_eq!(one(&eno).rungs, want.rungs);
    let from_out = math_xml("MUL", "b", "3", &dest).replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"OUT\"/>",
    );
    assert_eq!(
        err(&from_out),
        "pou \"p\": localId 7: output `OUT` of localId 3 is not a power output (use `ENO`)"
    );
    assert_eq!(
        err(&math_xml("MUL", "b", "3", "")),
        "pou \"p\": localId 3: block MUL has no outVariable on `OUT`"
    );
    let two = format!("{dest}{}", out_var(8, "z", 3, "OUT"));
    assert_eq!(
        err(&math_xml("MUL", "b", "3", &two)),
        "pou \"p\": localId 3: block MUL has two outVariables"
    );
    // compare: no destination, the result is the power
    let cmp = math_xml("GT", "b", "3", "").replace(
        "<connection refLocalId=\"3\"/>",
        "<connection refLocalId=\"3\" formalParameter=\"OUT\"/>",
    );
    let want = prog(
        "vars: []\nrungs:\n  - - {contact: a}\n    - {compare: '>', a: b, b: 3}\n    - {coil: x}\n",
    );
    assert_eq!(one(&cmp).rungs, want.rungs);
    // an outVariable fed by something that is not a block, or with no expression, is not a destination
    let stray = format!(
        "<outVariable localId=\"9\">{}<expression>y</expression></outVariable>",
        conns("4")
    );
    assert_eq!(
        err(&math_xml("MUL", "b", "3", &format!("{dest}{stray}"))),
        "pou \"p\": localId 9: outVariable must be fed by a block"
    );
    let blank = "<outVariable localId=\"9\"><connectionPointIn><connection refLocalId=\"3\" formalParameter=\"OUT\"/></connectionPointIn></outVariable>";
    assert_eq!(
        err(&math_xml("MUL", "b", "3", blank)),
        "pou \"p\": localId 9: outVariable has no expression"
    );
    // operands may be names, `inst.member` or numbers; garbage is refused
    let want = one(&math_xml("ADD", "c1.CV", "-4.5", &dest));
    assert_eq!(
        want.rungs[0][1],
        prog("vars: []\nrungs:\n  - - {math: ADD, a: c1.CV, b: -4.5, to: y}\n").rungs[0][0]
    );
    assert_eq!(
        err(&math_xml("ADD", "A B", "1", &dest)),
        "pou \"p\": localId 3: `A B` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
    assert_eq!(
        err(&math_xml("ADD", "nan", "1", &dest.replace(">y<", ">1y<"))),
        "pou \"p\": localId 6: `1y` is not a valid variable name (letters, digits and _, starting with a letter; case is ignored and folded to lowercase; `pw` is reserved)"
    );
    let nan_operand = one(&math_xml("ADD", "nan", "1", &dest));
    assert_eq!(
        nan_operand.rungs[0][1],
        prog("vars: []\nrungs:\n  - - {math: ADD, a: nan, b: 1, to: y}\n").rungs[0][0]
    );
}

fn move_xml(dest: &str) -> String {
    let ld = format!(
        "{}{}<block localId=\"3\" typeName=\"MOVE\"><inputVariables><variable formalParameter=\"EN\">{}</variable>\
         <variable formalParameter=\"IN\">{}</variable></inputVariables></block><inVariable localId=\"4\"><expression>b</expression></inVariable>{dest}{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        conns("4"),
        coil(7, "x", "3"),
    );
    pou(BITS, &ld)
}

#[test]
fn move_blocks() {
    let p = one(&move_xml(&out_var(6, "y", 3, "OUT")));
    assert_eq!(
        p.rungs,
        prog("vars: []\nrungs:\n  - - {contact: a}\n    - {move: b, to: y}\n    - {coil: x}\n")
            .rungs
    );
    assert_eq!(
        err(&move_xml("")),
        "pou \"p\": localId 3: block MOVE has no outVariable on `OUT`"
    );
    // a block whose power input has no wire
    let dangling = move_xml(&out_var(6, "y", 3, "OUT")).replace(
        &format!("<variable formalParameter=\"EN\">{}</variable>", conns("2")),
        "",
    );
    assert_eq!(
        err(&dangling),
        "pou \"p\": localId 3 is not connected to a left power rail"
    );
}

#[test]
fn a_single_pou_error_names_the_pou() {
    let xml = pou(BITS, "<jump localId=\"1\"/>").replace("name=\"p\"", "name=\"line1\"");
    assert_eq!(
        err(&xml),
        "pou \"line1\": localId 1: element `jump` is not supported"
    );
}

#[test]
fn empty_programs_and_rungs_round_trip() {
    for rungs in ["[]", "\n  - []", "\n  - []\n  - - {coil: x}\n  - []"] {
        let p = prog(&format!(
            "vars:\n  - {{name: x, type: BOOL}}\nrungs: {rungs}\n"
        ));
        assert_eq!(one(&export("p", &p)), p, "{rungs}");
    }
}

#[test]
fn an_outvariable_must_take_the_out_output() {
    let bad = math_xml("MUL", "b", "3", &out_var(6, "y", 3, "Q"));
    assert_eq!(
        err(&bad),
        "pou \"p\": localId 6: output `Q` of localId 3 is not the destination output (use `OUT`)"
    );
    let bare = math_xml(
        "MUL",
        "b",
        "3",
        &out_var(6, "y", 3, "").replace(" formalParameter=\"\"", ""),
    );
    assert_eq!(one(&bare).rungs[0].len(), 3);
}

#[test]
fn a_right_rail_must_be_fed_by_power_elements() {
    let ok = format!(
        "{}{}{}<rightPowerRail localId=\"3\">{}</rightPowerRail>",
        left(1, 0),
        contact(2, "a", "1"),
        "",
        conns("2")
    );
    assert_eq!(one(&pou(BITS, &ok)).rungs[0].len(), 1);
    let dangling = ok.replace(
        "<connection refLocalId=\"2\"/></connectionPointIn></rightPowerRail>",
        "<connection refLocalId=\"9\"/></connectionPointIn></rightPowerRail>",
    );
    assert_eq!(
        err(&pou(BITS, &dangling)),
        "pou \"p\": localId 3: refLocalId 9 is not an element of this body"
    );
}

/// Snapshot taken before `desc` existed: the tank example's program exports to the same bytes (task 4).
#[test]
fn no_desc_keeps_bytes() {
    let text = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let d = ferrofire::model::diagram::parse(&text).unwrap();
    let want = std::fs::read_to_string("tests/fixtures/tc6/export_tank.xml").unwrap();
    assert_eq!(export("start_stop", &d.programs["start_stop"]), want);
    let want = std::fs::read_to_string("tests/fixtures/tc6/tank_roundtrip.yaml").unwrap();
    assert_eq!(ferrofire::model::diagram::to_yaml(&d), want);
}

#[test]
fn desc_roundtrips_tc6_both_forms() {
    let p = prog("vars:\n  - {name: a, address: '%IX0.0', type: BOOL, desc: 'Start <button> & co'}\n  - {name: q, type: BOOL}\nrungs:\n  - - {contact: a}\n    - {coil: q}\n");
    let xml = export("p", &p);
    assert!(xml.contains("<documentation><p xmlns=\"http://www.w3.org/1999/xhtml\">Start &lt;button&gt; &amp; co</p></documentation>"));
    assert_eq!(one(&xml), p);
    // the bare form and the xhtml form read the same; blank text is no description
    let ld = "";
    let v = |doc: &str| format!("<variable name=\"a\"><type><BOOL/></type>{doc}</variable>");
    for doc in ["<documentation>Start</documentation>", "<documentation><xhtml xmlns=\"http://www.w3.org/1999/xhtml\"> Start </xhtml></documentation>"] {
        assert_eq!(one(&pou(&v(doc), ld)).vars[0].desc.as_deref(), Some("Start"), "{doc}");
    }
    for doc in ["<documentation>  </documentation>", "<documentation/>", ""] {
        assert_eq!(one(&pou(&v(doc), ld)).vars[0].desc, None, "{doc}");
    }
}

#[test]
fn desc_nested_markup_and_blank_export() {
    let v = |doc: &str| format!("<variable name=\"a\"><type><BOOL/></type>{doc}</variable>");
    let nested = "<documentation><xhtml xmlns=\"http://www.w3.org/1999/xhtml\"><p>Start</p><p>button</p></xhtml></documentation>";
    assert_eq!(
        one(&pou(&v(nested), "")).vars[0].desc.as_deref(),
        Some("Start button")
    );
    // a blank desc exports no documentation element (it would read back as None)
    let p = prog("vars:\n  - {name: a, type: BOOL, desc: '  '}\n  - {name: q, type: BOOL}\nrungs:\n  - - {contact: a}\n    - {coil: q}\n");
    assert!(!export("p", &p).contains("documentation"));
}

// ---------------------------------------------------------------- OpenPLC-style mixed-case names

/// What `tests/fixtures/tc6/openplc_style.xml` must import as: every name in ferrofire's lowercase form.
const OPENPLC: &str = "
vars:
  - {name: start_pb, address: '%IX0.0', type: BOOL}
  - {name: stop_pb, address: '%IX0.1', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: alarm_lamp, address: '%QX0.1', type: BOOL}
rungs:
  - - parallel: [[{contact: start_pb}], [{contact: motor}]]
    - {contact: stop_pb, nc: true}
    - {coil: motor}
  - - {contact: motor}
    - {timer: TON, instance: ton0, preset_ms: 3000}
    - {coil: alarm_lamp}
";

#[test]
fn openplc_style_names_import_lowercased() {
    let xml = std::fs::read_to_string("tests/fixtures/tc6/openplc_style.xml").unwrap();
    let got = import(&xml).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "motor_control");
    assert_eq!(got[0].1, prog(OPENPLC));
}

/// Runs the seal-in program `p` (inputs start_pb and stop_pb, outputs motor and alarm_lamp, plus stop_lamp when asked) in
/// a model with a plc block and checks the seal-in and the 3 s timer.
fn run_seal_in(name: &str, p: Program, stop_lamp: bool) {
    use ferrofire::model::diagram::{parse, to_yaml};
    use ferrofire::model::{Model, Value};
    let lamp = if stop_lamp {
        "- {id: l, type: output, params: {tag: l}}\n"
    } else {
        ""
    };
    let lamp_wire = if stop_lamp {
        "- {from: plc1.stop_lamp, to: l.in}\n"
    } else {
        ""
    };
    let mut d = parse(&format!(
        "version: 2\ndt: 0.1\nblocks:\n\
         - {{id: s, type: input, params: {{tag: s, kind: analog, default: 0, min: 0, max: 1}}}}\n\
         - {{id: x, type: input, params: {{tag: x, kind: analog, default: 0, min: 0, max: 1}}}}\n\
         - {{id: plc1, type: plc, params: {{program: {name}}}}}\n\
         - {{id: m, type: output, params: {{tag: m}}}}\n\
         - {{id: a, type: output, params: {{tag: a}}}}\n{lamp}\
         programs:\n  {name}:\n    vars: []\n    rungs: []\n\
         wires:\n- {{from: s.out, to: plc1.start_pb}}\n- {{from: x.out, to: plc1.stop_pb}}\n\
         - {{from: plc1.motor, to: m.in}}\n- {{from: plc1.alarm_lamp, to: a.in}}\n{lamp_wire}"
    ))
    .unwrap();
    d.programs.insert(name.to_string(), p);
    let mut m = Model::load(&to_yaml(&d)).unwrap();
    let get = |m: &Model, t: &str| match m.get(t) {
        Some(Value::Analog(x)) => x,
        v => panic!("{t}: {v:?}"),
    };
    let put = |m: &mut Model, t: &str, x: f64| {
        assert!(m.apply_writes(&[(t.into(), Value::Analog(x))]).is_empty());
    };
    let run = |m: &mut Model, n: usize| (0..n).for_each(|_| m.step(m.dt));
    run(&mut m, 3);
    assert_eq!(get(&m, "m"), 0.0);
    put(&mut m, "s", 1.0);
    run(&mut m, 3);
    put(&mut m, "s", 0.0);
    run(&mut m, 3);
    assert_eq!(get(&m, "m"), 1.0, "the motor seals in");
    assert_eq!(get(&m, "a"), 0.0, "the TON0 preset is 3 s");
    run(&mut m, 40);
    assert_eq!(get(&m, "a"), 1.0, "TON0 times out");
    if stop_lamp {
        assert_eq!(get(&m, "l"), 0.0);
    }
    put(&mut m, "x", 1.0);
    run(&mut m, 3);
    assert_eq!(get(&m, "m"), 0.0, "Stop_PB drops the seal");
    if stop_lamp {
        assert_eq!(get(&m, "l"), 1.0, "the third rung follows Stop_PB");
    }
}

#[test]
fn openplc_style_file_runs_the_seal_in() {
    let xml = std::fs::read_to_string("tests/fixtures/tc6/openplc_style.xml").unwrap();
    let (name, p) = import(&xml).unwrap().remove(0);
    run_seal_in(&name, p, false);
}

/// The three rungs of `tests/fixtures/tc6/openplc_three_rungs.xml`, in top-to-bottom order.
const THREE: &str = "
vars:
  - {name: start_pb, address: '%IX0.0', type: BOOL}
  - {name: stop_pb, address: '%IX0.1', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: alarm_lamp, address: '%QX0.1', type: BOOL}
  - {name: stop_lamp, address: '%QX0.2', type: BOOL}
rungs:
  - - parallel: [[{contact: start_pb}], [{contact: motor}]]
    - {contact: stop_pb, nc: true}
    - {coil: motor}
  - - {contact: motor}
    - {timer: TON, instance: ton0, preset_ms: 3000}
    - {coil: alarm_lamp}
  - - {contact: stop_pb}
    - {coil: stop_lamp}
";

#[test]
fn several_rungs_on_one_shared_rail_import_in_position_order() {
    let xml = std::fs::read_to_string("tests/fixtures/tc6/openplc_three_rungs.xml").unwrap();
    let got = import(&xml).unwrap();
    assert_eq!(got.len(), 1);
    // the file lists the bottom rung first; y puts the seal-in rung (with its real parallel) on top
    assert_eq!(got[0].1, prog(THREE));
    run_seal_in(&got[0].0, got[0].1.clone(), true);
    // exporting gives one rail per rung and importing that gives the same rungs back
    let again = one(&export("p", &got[0].1));
    assert_eq!(again, got[0].1);
}

#[test]
fn elements_sharing_only_a_rail_are_separate_rungs() {
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        coil(3, "x", "2"),
        contact(4, "b", "1"),
        coil(5, "y", "4")
    );
    let p = one(&pou(BITS, &ld));
    assert_eq!(
        p.rungs,
        prog("vars: []\nrungs:\n  - [{contact: a}, {coil: x}]\n  - [{contact: b}, {coil: y}]\n")
            .rungs
    );
    // a network without positions orders by localId, and a rail's y still orders it among rails
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(5, "b", "1"),
        coil(6, "y", "5"),
        contact(2, "a", "1"),
        coil(3, "x", "2")
    );
    assert_eq!(
        one(&pou(BITS, &ld)).rungs[0][0],
        prog("vars: []\nrungs:\n  - [{contact: a}]\n").rungs[0][0]
    );
    // two legs that rejoin stay one parallel rung
    let ld = format!(
        "{}{}{}{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        contact(3, "b", "1"),
        contact(4, "c", "2,3"),
        coil(5, "x", "4")
    );
    assert_eq!(one(&pou(BITS, &ld)).rungs.len(), 1);
}

#[test]
fn names_that_differ_only_in_case_are_refused_naming_both() {
    let vars = format!(
        "{}{}",
        var("Motor", "%QX0.0", "BOOL"),
        var("MOTOR", "", "BOOL")
    );
    let e = err(&pou(
        &vars,
        &format!("{}{}", left(1, 0), coil(2, "Motor", "1")),
    ));
    assert!(
        e.contains("`Motor`") && e.contains("`MOTOR`") && e.contains("same name"),
        "{e}"
    );
    // a use that disagrees with the declaration is a collision too
    let e = err(&pou(
        &var("Motor", "%QX0.0", "BOOL"),
        &format!("{}{}", left(1, 0), coil(2, "MOTOR", "1")),
    ));
    assert!(e.contains("`Motor`") && e.contains("`MOTOR`"), "{e}");
    // two pous
    let two = format!("<project xmlns=\"{NS}\"><types><pous>\
        <pou name=\"Main\"><body><LD/></body></pou><pou name=\"MAIN\"><body><LD/></body></pou></pous></types></project>");
    let e = err(&two);
    assert!(e.contains("`Main`") && e.contains("`MAIN`"), "{e}");
}

#[test]
fn same_name_in_one_case_is_not_a_collision() {
    let p = one(&pou(
        &format!(
            "{}{}",
            var("Motor", "%QX0.0", "BOOL"),
            var("Start", "%IX0.0", "BOOL")
        ),
        &format!(
            "{}{}{}",
            left(1, 0),
            contact(2, "Start", "1"),
            coil(3, "Motor", "2")
        ),
    ));
    assert_eq!(p.vars[0].name, "motor");
}

#[test]
fn other_bad_names_are_still_refused_naming_the_original() {
    for bad in ["9Lives", "My-Tag", "Über"] {
        let e = err(&pou(&var(bad, "", "BOOL"), ""));
        assert!(
            e.contains(&format!("`{bad}`")) && e.contains("not a valid variable name"),
            "{e}"
        );
    }
    // reserved by ladder::check for the live power keys, whatever the case
    let e = err(&pou(&var("Pw", "", "BOOL"), ""));
    assert!(
        e.contains("variable `Pw`: `Pw` is not a valid variable name"),
        "{e}"
    );
}

#[test]
fn instance_members_read_in_any_case() {
    let ld = format!(
        "{}{}{}",
        left(1, 0),
        contact(2, "Ton1.q", "1"),
        coil(3, "Out", "2")
    );
    let vars = format!(
        "{}{}",
        var("Seal", "", "BOOL"),
        var("Out", "%QX0.0", "BOOL")
    );
    let p = one(&pou(&vars, &ld));
    assert_eq!(
        p.rungs[0][0],
        serde_saphyr::from_str("{contact: ton1.Q}").unwrap()
    );
}

#[test]
fn block_en_and_eno_are_accepted_only_as_always_on_power() {
    let tmr = |en: &str| {
        let en = if en.is_empty() {
            String::new()
        } else {
            format!("<variable formalParameter=\"EN\">{}</variable>", conns(en))
        };
        format!(
            "{}{}<block localId=\"3\" typeName=\"TON\" instanceName=\"T0\"><inputVariables>{en}\
             <variable formalParameter=\"IN\">{}</variable><variable formalParameter=\"PT\">{}</variable></inputVariables></block>\
             <inVariable localId=\"4\"><expression>T#1s</expression></inVariable>{}",
            left(1, 0),
            contact(2, "a", "1"),
            conns("2"),
            conns("4"),
            coil(5, "x", "3")
        )
        .replace("refLocalId=\"3\"/>", "refLocalId=\"3\" formalParameter=\"Q\"/>")
    };
    let vars = format!("{}{}", var("a", "", "BOOL"), var("x", "", "BOOL"));
    // wired from the left rail, EN is no logic and the block stays in series
    let p = one(&pou(&vars, &tmr("1")));
    assert_eq!(p.rungs[0].len(), 3);
    // not wired at all is the same
    assert_eq!(one(&pou(&vars, &tmr(""))), p);
    // an EN fed by a contact would gate the block: refused rather than dropped
    let e = err(&pou(&vars, &tmr("2")));
    assert!(
        e.contains("localId 3") && e.contains("EN") && e.contains("left power rail or an ENO"),
        "{e}"
    );
}

#[test]
fn functions_and_function_blocks_are_not_programs() {
    let fb = |kind: &str| {
        format!("<project xmlns=\"{NS}\"><types><pous><pou name=\"F\" pouType=\"{kind}\"><body><LD/></body></pou></pous></types></project>")
    };
    for kind in ["function", "functionBlock"] {
        let e = err(&fb(kind));
        assert!(
            e.contains("no program pou with an LD body") && e.contains("function"),
            "{e}"
        );
    }
    // beside a program they are skipped, not refused
    let both = format!("<project xmlns=\"{NS}\"><types><pous><pou name=\"F\" pouType=\"functionBlock\"><interface><externalVars/></interface><body><LD/></body></pou>\
        <pou name=\"Main\" pouType=\"program\"><body><LD/></body></pou></pous></types></project>");
    let got = import(&both).unwrap();
    assert_eq!(
        got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
        ["main"]
    );
}

#[test]
fn what_openplc_writes_that_the_subset_lacks_is_refused_clearly() {
    let e = err(&pou("", "")
        .replace("<localVars>", "<externalVars>")
        .replace("</localVars>", "</externalVars>"));
    assert_eq!(
        e,
        "pou \"p\": variable group `externalVars` is not supported"
    );
    let e = err(&pou(
        "<variable name=\"Msg\"><type><string/></type></variable>",
        "",
    ));
    assert_eq!(
        e,
        "pou \"p\": variable `Msg`: type STRING is not supported: the simulation holds numbers only"
    );
}

#[test]
fn export_writes_real_and_time() {
    let p = prog(
        "vars: [{name: r, type: REAL, init: 2}, {name: d, type: TIME, init: 3000}, {name: n, type: INT, init: 4}, {name: q, type: BOOL}]
rungs: [[{timer: TON, instance: t1, preset_ms: d}, {timer: TON, instance: t2, preset_ms: 250}, {coil: q}]]",
    );
    let xml = export("p", &p);
    for want in [
        "<type><REAL/></type><initialValue><simpleValue value=\"2.0\"/>",
        "<type><TIME/></type><initialValue><simpleValue value=\"T#3000ms\"/>",
        "<type><INT/></type><initialValue><simpleValue value=\"4\"/>",
        "<expression>d</expression>",
        "<expression>T#250ms</expression>",
    ] {
        assert!(xml.contains(want), "{want}\n{xml}");
    }
}

#[test]
fn real_and_time_round_trip_with_typed_literals() {
    let p = prog(
        "vars:
  - {name: level, address: '%ID0', type: REAL, init: 2}
  - {name: out, address: '%QD1', type: REAL}
  - {name: delay, type: TIME, init: 3000}
  - {name: sum, type: TIME}
  - {name: k, type: INT}
  - {name: q, type: BOOL}
rungs:
  - [{compare: '>', a: level, b: 2}, {timer: TON, instance: t1, preset_ms: delay}, {coil: q}]
  - [{compare: '<', a: 10, b: delay}, {compare: '>', a: t1.ET, b: 5}, {coil: q}]
  - [{move: 7, to: sum}, {move: 8, to: out}, {move: 9, to: k}]
  - [{math: ADD, a: level, b: 11, to: sum}, {math: SUB, a: k, b: 12, to: out}]
  - [{math: MUL, a: delay, b: 2, to: sum}, {math: DIV, a: level, b: 4, to: out}, {math: MUL, a: k, b: 3, to: sum}]
",
    );
    let xml = export("p", &p);
    let pins: Vec<_> = xml
        .split("<expression>")
        .skip(1)
        .filter_map(|s| s.split('<').next())
        .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()) || s.starts_with("T#"))
        .collect();
    assert_eq!(
        pins,
        ["2.0", "T#10ms", "5", "T#7ms", "8.0", "9", "T#11ms", "12.0", "2", "4.0", "3"],
        "{xml}"
    );
    assert_eq!(one(&xml), p);
}

#[test]
fn a_time_literal_init_is_read_for_time_only() {
    let init = |ty: &str| {
        pou(&format!("<variable name=\"v\"><type><{ty}/></type><initialValue><simpleValue value=\"T#2s\"/></initialValue></variable>"), "")
    };
    assert_eq!(one(&init("TIME")).vars[0].init, Some(2000.0));
    for ty in ["REAL", "INT"] {
        assert_eq!(
            err(&init(ty)),
            "pou \"p\": variable `v`: initial value `T#2s` is not a number"
        );
    }
}

// ---------------------------------------------------------------- real OpenPLC Editor files (ferrofire-a5q)

/// A `GT` with no `EN` pin, then a coil `x` on its `OUT`, in a body with `rails` left rails.
fn bare_compare(rails: u32) -> String {
    let second = if rails == 2 {
        left(7, 100)
    } else {
        String::new()
    };
    pou(
        BITS,
        &format!(
            "{}{second}<inVariable localId=\"2\"><expression>1</expression></inVariable>\
             <inVariable localId=\"3\"><expression>2</expression></inVariable>\
             <block localId=\"4\" typeName=\"GT\"><inputVariables>\
             <variable formalParameter=\"IN1\">{}</variable><variable formalParameter=\"IN2\">{}</variable>\
             </inputVariables></block>{}",
            left(1, 0),
            conns("2"),
            conns("3"),
            coil(5, "x", "4")
        ),
    )
}

#[test]
fn a_compare_without_en_is_on_the_one_left_rail() {
    let p = one(&bare_compare(1));
    let want: Program = prog("vars: []\nrungs:\n  - [{compare: '>', a: 1, b: 2}, {coil: x}]");
    assert_eq!(p.rungs, want.rungs);
    // two rails: there is no telling which one
    assert!(err(&bare_compare(2)).contains("is not connected to a left power rail"));
}

#[test]
fn modifiers_on_block_pins_and_operands_are_refused() {
    let tmr = |pin: &str, var: &str| {
        pou(
            BITS,
            &format!(
                "{}<inVariable localId=\"2\"{var}><expression>T#1s</expression></inVariable>\
                 <block localId=\"3\" typeName=\"TON\" instanceName=\"t\"><inputVariables>\
                 <variable formalParameter=\"IN\"{pin}>{}</variable><variable formalParameter=\"PT\">{}</variable>\
                 </inputVariables></block>{}",
                left(1, 0),
                conns("1"),
                conns("2"),
                coil(4, "x", "3")
            ),
        )
    };
    one(&tmr(" negated=\"false\" edge=\"none\"", ""));
    for (pin, var) in [
        (" negated=\"true\"", ""),
        (" edge=\"rising\"", ""),
        (" storage=\"set\"", ""),
        ("", " negated=\"true\""),
        ("", " storage=\"reset\""),
        ("", " edge=\"rising\""),
    ] {
        let e = err(&tmr(pin, var));
        assert!(e.contains("is not supported"), "{pin}{var}: {e}");
    }
    // a rising edge is no better on an output pin or on the variable a block writes
    let out_pin = tmr("", "").replace(
        "</inputVariables></block>",
        "</inputVariables><outputVariables><variable formalParameter=\"Q\" edge=\"rising\"/></outputVariables></block>",
    );
    let dest = move_xml(&out_var(6, "y", 3, "OUT")).replace(
        "<outVariable localId=\"6\"",
        "<outVariable localId=\"6\" edge=\"rising\"",
    );
    for xml in [out_pin, dest] {
        assert!(
            err(&xml).contains("block pin or variable is not supported"),
            "{xml}"
        );
    }
    // OpenPLC writes a rising edge on a counter's count input, which counts rising edges anyway
    let ctu = |edge: &str| {
        pou(
            BITS,
            &format!(
                "{}<inVariable localId=\"2\"><expression>3</expression></inVariable>\
                 <block localId=\"3\" typeName=\"CTU\" instanceName=\"n\"><inputVariables>\
                 <variable formalParameter=\"CU\" edge=\"{edge}\">{}</variable><variable formalParameter=\"PV\">{}</variable>\
                 </inputVariables></block>{}",
                left(1, 0),
                conns("1"),
                conns("2"),
                coil(4, "x", "3")
            ),
        )
    };
    one(&ctu("rising"));
    assert!(err(&ctu("falling")).contains("is not supported"));
}

/// `openplc_blanchette_mit.xml` was saved by OpenPLC Editor (Dan Blanchette, 2023, MIT, see NOTICE). Its counters take
/// `PV` from a variable, which the model cannot hold; with a literal there the rest of the file (`RS`, `ET` and `CV`
/// copies, contacts into an `outVariable`, coils feeding coils) imports and loads.
#[test]
fn a_real_openplc_file_needs_only_literal_counter_presets() {
    let xml = std::fs::read_to_string("tests/fixtures/tc6/openplc_blanchette_mit.xml").unwrap();
    let e = err(&xml);
    assert!(
        e.ends_with("(a counter preset from a variable is not supported)"),
        "{e}"
    );
    let literal = xml.replace(
        "<expression>PresetValue_99</expression>",
        "<expression>99</expression>",
    );
    let p = one(&literal);
    solo_model(&p, 0.1).unwrap();
    assert_eq!(one(&export("p", &p)).rungs, p.rungs);
}

/// An `RS` or `SR` block `t1`: contact `a` on its set input, variable `b` through an `inVariable` on its reset input,
/// coil `x` on `Q1`. The block sits above the reset input, as the editor draws it.
fn bistable_xml(ty: &str, set: &str, reset: &str) -> String {
    let vars = format!(
        "{BITS}<variable name=\"T1\"><type><derived name=\"{ty}\"/></type>\
         <documentation><p>latch</p></documentation></variable>"
    );
    let ld = format!(
        "{}{}<inVariable localId=\"3\"><expression>b</expression></inVariable>\
         <block localId=\"4\" typeName=\"{ty}\" instanceName=\"T1\"><inputVariables>\
         <variable formalParameter=\"{set}\">{}</variable><variable formalParameter=\"{reset}\">{}</variable>\
         </inputVariables></block>{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        conns("3"),
        coil(5, "x", "4")
    );
    pou(&vars, &ld)
}

#[test]
fn rs_and_sr_blocks_are_set_and_reset_coils_in_dominance_order() {
    let set = "  - [{contact: a}, {coil: t1, mode: set}]\n";
    let reset = "  - [{contact: b}, {coil: t1, mode: reset}]\n";
    let read = "  - [{contact: t1}, {coil: x}]\n";
    for (ty, s, r, first, second) in [("RS", "S", "R1", set, reset), ("SR", "S1", "R", reset, set)]
    {
        let p = one(&bistable_xml(ty, s, r));
        let want = prog(&format!("vars: []\nrungs:\n{first}{second}{read}"));
        assert_eq!(p.rungs, want.rungs, "{ty}");
        let var = p.vars.iter().find(|v| v.name == "t1").unwrap();
        assert_eq!(var.desc.as_deref(), Some("latch"));
        solo_model(&p, 0.1).unwrap();
        assert_eq!(one(&export("p", &p)), p, "{ty}");
    }
}

/// `EN` from the `ENO` of a block that a contact gates would lose the contact; from one on the rail it is always on.
#[test]
fn an_enable_that_carries_logic_is_refused_and_not_dropped() {
    let xml = |src: &str| {
        let en = |c: &str| format!("<variable formalParameter=\"EN\">{c}</variable>");
        let add = format!(
            "{}<inVariable localId=\"31\"><expression>b</expression></inVariable>\
             <block localId=\"32\" typeName=\"MOVE\"><inputVariables>{}<variable formalParameter=\"IN\">{}</variable>\
             </inputVariables></block><outVariable localId=\"33\"><expression>y</expression>\
             <connectionPointIn><connection refLocalId=\"32\" formalParameter=\"OUT\"/></connectionPointIn></outVariable></LD>",
            contact(30, "c", "1"),
            en(&conns(src)),
            conns("31"),
        );
        let eno = "<connectionPointIn><connection refLocalId=\"32\" formalParameter=\"ENO\"/></connectionPointIn>";
        bistable_xml("RS", "S", "R1")
            .replacen(
                "<variable formalParameter=\"S\">",
                &format!("{}<variable formalParameter=\"S\">", en(eno)),
                1,
            )
            .replace("</LD>", &add)
    };
    assert!(one(&xml("1")).rungs.len() >= 3);
    // only `ENO` is the enable chain: another output of the block is a value
    assert!(
        err(&xml("1").replace("\"ENO\"", "\"OUT\"")).contains("block RS input `EN` must come from")
    );
    let e = err(&xml("30"));
    assert!(
        e.contains("localId 4: block RS input `EN` must come from"),
        "{e}"
    );
}

/// Only a block has a member to copy: another element that says it is a timer is refused, also with no rung at all.
#[test]
fn a_member_copy_from_what_is_not_a_block_is_refused() {
    let ld = format!(
        "<inVariable localId=\"3\" typeName=\"TON\" instanceName=\"t1\"><expression>a</expression></inVariable>{}",
        out_var(6, "n", 3, "ET")
    );
    let xml = pou(&var("n", "", "INT"), &ld);
    assert_eq!(
        err(&xml),
        "pou \"p\": localId 6: outVariable must be fed by a block"
    );
}

#[test]
fn a_bistable_refuses_what_it_cannot_order_or_read() {
    let e = err(&bistable_xml("RS", "S", "R"));
    assert_eq!(e, "pou \"p\": localId 4: block RS has no input `R`");
    // its own output on its reset input is a loop
    let looped = bistable_xml("RS", "S", "R1").replace(
        &format!("<variable formalParameter=\"R1\">{}", conns("3")),
        &format!("<variable formalParameter=\"R1\">{}", conns("4")),
    );
    assert!(import(&looped).is_err());
    // fed by variables alone, the output takes the body's only rail; with two there is no telling which
    let loose = bistable_xml("RS", "S", "R1").replace(
        &format!("<variable formalParameter=\"S\">{}</variable>", conns("2")),
        "",
    );
    assert_eq!(
        one(&loose.replace(&contact(2, "a", "1"), "")).rungs.len(),
        2
    );
    let two = loose
        .replace(&contact(2, "a", "1"), "")
        .replace("<LD>", &format!("<LD>{}", left(9, 100)));
    assert!(err(&two).contains("has no input wired from a left power rail"));
}

#[test]
fn contacts_wired_into_an_outvariable_are_a_coil() {
    let ld = format!(
        "{}{}{}<outVariable localId=\"4\">{}<expression>y</expression></outVariable>",
        left(1, 0),
        contact(2, "a", "1"),
        contact(3, "b", "1"),
        conns("2,3")
    );
    let p = one(&pou(BITS, &ld));
    let want = prog(
        "vars: []\nrungs:\n  - - parallel: [[{contact: a}], [{contact: b}]]\n    - {coil: y}\n",
    );
    assert_eq!(p.rungs, want.rungs);
    assert_eq!(one(&export("p", &p)), p);
}

/// A timer or counter `t1` fed by contact `a`, with `member` copied to `dest` and coil `x` on its `Q`.
fn copy_xml(ty: &str, member: &str, dest: &str) -> String {
    let (power, preset, value) = match ty {
        "TON" => ("IN", "PT", "T#1s"),
        _ => ("CU", "PV", "5"),
    };
    let ld = format!(
        "{}{}<inVariable localId=\"3\"><expression>{value}</expression></inVariable>\
         <block localId=\"4\" typeName=\"{ty}\" instanceName=\"t1\"><inputVariables>\
         <variable formalParameter=\"{power}\">{}</variable><variable formalParameter=\"{preset}\">{}</variable>\
         </inputVariables></block>{}{}",
        left(1, 0),
        contact(2, "a", "1"),
        conns("2"),
        conns("3"),
        out_var(5, dest, 4, member),
        coil(6, "x", "4")
    );
    let n = var("n", "", "INT");
    pou(&format!("{BITS}{n}"), &ld)
}

#[test]
fn et_and_cv_into_an_outvariable_are_a_move_in_the_next_rung() {
    for (ty, member) in [("TON", "ET"), ("CTU", "CV")] {
        let p = one(&copy_xml(ty, member, "n"));
        assert_eq!(p.rungs.len(), 2, "{ty}");
        let want = prog(&format!(
            "vars: []\nrungs:\n  - [{{move: t1.{member}, to: n}}]\n"
        ));
        assert_eq!(p.rungs[1], want.rungs[0], "{ty}");
        solo_model(&p, 0.1).unwrap();
        assert_eq!(one(&export("p", &p)), p, "{ty}");
    }
    // the rung of the block reads the target: it would see the value of the scan before
    assert_eq!(
        err(&copy_xml("TON", "ET", "x")),
        "pou \"p\": `x` takes a value of `t1` and is used in the rung of `t1`: not supported"
    );
    // a counter has no `ET`
    assert!(err(&copy_xml("CTU", "ET", "n")).contains("is not the destination output"));
}

#[test]
fn a_description_is_written_as_openplc_writes_it() {
    let p = prog("vars: [{name: a, type: BOOL, desc: 'x<y'}]\nrungs: []\n");
    let xml = export("p", &p);
    assert!(
        xml.contains(
            "<documentation><p xmlns=\"http://www.w3.org/1999/xhtml\">x&lt;y</p></documentation>"
        ),
        "{xml}"
    );
    assert_eq!(one(&xml), p);
}

/// Manual: a file with no stated licence, so it is never in the tree (see bead ferrofire-a5q). It is refused because one
/// network is not series/parallel: a timer's `Q` joins another contact on the input of a second timer and also feeds a
/// coil.
#[test]
#[ignore]
fn a_real_openplc_file_without_a_licence_is_refused() {
    let xml = std::fs::read_to_string("target/refdata/a5q-nolicence/plc.xml").unwrap();
    assert!(err(&xml).contains("is not series/parallel reducible"));
}

#[test]
fn only_a_wired_power_output_makes_an_outvariable_a_coil() {
    // a link to nothing is not power
    let ld = format!(
        "{}<outVariable localId=\"2\">{}<expression>y</expression></outVariable>",
        left(1, 0),
        conns("9")
    );
    assert!(err(&pou(BITS, &ld)).contains("outVariable must be fed by a block"));
    // the unnamed output of a MOVE is its `OUT`, the value
    let bare = out_var(6, "y", 3, "").replace(" formalParameter=\"\"", "");
    let p = one(&move_xml(&bare));
    let want = prog("vars: []\nrungs:\n  - [{contact: a}, {move: b, to: y}, {coil: x}]\n");
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn a_bistable_input_variable_takes_no_modifier() {
    let xml = bistable_xml("RS", "S", "R1").replace(
        "<inVariable localId=\"3\">",
        "<inVariable localId=\"3\" edge=\"rising\">",
    );
    assert!(err(&xml).contains("block pin or variable is not supported"));
}

#[test]
fn rungs_that_read_a_bistable_keep_their_order() {
    let more = format!(
        "{}{}{}{}</LD>",
        contact(20, "T1", "1"),
        coil(21, "y", "20"),
        contact(22, "c", "1"),
        coil(23, "y", "22")
    );
    let p = one(&bistable_xml("RS", "S", "R1").replace("</LD>", &more));
    let want = prog(
        "vars: []\nrungs:\n  - [{contact: a}, {coil: t1, mode: set}]\n  - [{contact: b}, {coil: t1, mode: reset}]\n  \
         - [{contact: t1}, {coil: x}]\n  - [{contact: t1}, {coil: y}]\n  - [{contact: c}, {coil: y}]\n",
    );
    assert_eq!(p.rungs, want.rungs);
}

#[test]
fn a_copy_follows_the_rung_of_its_own_instance() {
    let first = format!(
        "{}<inVariable localId=\"11\"><expression>T#1s</expression></inVariable>\
         <block localId=\"12\" typeName=\"TON\" instanceName=\"t0\"><inputVariables>\
         <variable formalParameter=\"IN\">{}</variable><variable formalParameter=\"PT\">{}</variable>\
         </inputVariables></block>",
        left(10, 0),
        conns("10"),
        conns("11")
    );
    let xml = copy_xml("TON", "ET", "n").replace(&left(1, 0), &format!("{first}{}", left(1, 100)));
    let p = one(&xml);
    let want = prog(
        "vars: []\nrungs:\n  - [{timer: TON, instance: t0, preset_ms: 1000}]\n  \
         - [{contact: a}, {timer: TON, instance: t1, preset_ms: 1000}, {coil: x}]\n  - [{move: t1.ET, to: n}]\n",
    );
    assert_eq!(p.rungs, want.rungs);
}
