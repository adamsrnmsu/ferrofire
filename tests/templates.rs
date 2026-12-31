//! Starter templates (plan task 1): the registry, the manifests, and that each shipped model loads and runs.
//! The ieee9 comparison needs target/golden/case9.json from `make golden`.
use ferrofire::model::{diagram, Model, Value};
use ferrofire::templates::{
    all, find, hint_for, instantiate, load_error, missing_data, write_to, Category, Form, Template,
};
use std::path::{Path, PathBuf};

fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // The process id keeps tests apart when each runs in its own process (cargo-nextest), where every counter starts at 0.
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("templates-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A template written to a scratch directory and loaded as a model, as a person would run it.
fn load(name: &str) -> (Model, PathBuf) {
    let dir = scratch(name);
    let t = find(name).unwrap();
    write_to(&t, name, &dir).unwrap();
    let text = std::fs::read_to_string(dir.join(format!("{name}.yaml"))).unwrap();
    let text = match t.manifest.form {
        Form::Model => text,
        Form::Diagram => diagram::to_yaml(&diagram::parse(&text).unwrap()),
    };
    (Model::load_in(&text, Some(&dir)).unwrap(), dir)
}
fn run(m: &mut Model, seconds: f64) {
    for _ in 0..(seconds / m.dt).round() as usize {
        m.step(m.dt);
    }
}
fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}
fn write(m: &mut Model, tag: &str, v: f64) {
    assert!(
        m.apply_writes(&[(tag.into(), Value::Analog(v))]).is_empty(),
        "{tag}"
    );
}

const FETCH: &str = "name: fx\ntitle: T\ncategory: industrial\nform: model\ndescription: d\n\
source: {citation: c, url: u, licence: l}\ntry_first: [a]\n\
files: [{from: m.yaml, as: '{name}.yaml'}, {from: n.txt, as: '{name}-n.txt'}]\n\
data: {mode: fetch, file: '{name}.dat', command: make fx-data}\n";
const FILES: &[(&str, &str)] = &[
    ("m.yaml", "version: 1 # {name}\n"),
    ("n.txt", "{name}{name}"),
];

#[test]
fn every_manifest_parses_and_matches_its_directory() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ts = all();
    assert!(ts.len() >= 4);
    for t in &ts {
        let m = &t.manifest;
        let dir = root.join("data/templates").join(&m.name);
        let on_disk = std::fs::read_to_string(dir.join("template.yaml")).unwrap();
        let again = Template::parse(&on_disk, &files_of(t)).unwrap();
        assert_eq!(again.manifest.name, m.name);
        for f in &m.files {
            let src = std::fs::read_to_string(dir.join(&f.from)).unwrap();
            assert!(
                instantiate(t, "x")
                    .unwrap()
                    .iter()
                    .any(|(_, text)| text.ends_with(&src.replace("{name}", "x"))),
                "{}",
                f.from
            );
        }
    }
}
/// The contents each manifest file points at, read from disk (so a stale `include_str!` shows up above).
fn files_of(t: &Template) -> Vec<(&'static str, &'static str)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/templates")
        .join(&t.manifest.name);
    t.manifest
        .files
        .iter()
        .map(|f| {
            let text = std::fs::read_to_string(root.join(&f.from)).unwrap();
            (&*f.from.clone().leak(), &*text.leak())
        })
        .collect()
}

#[test]
fn every_template_directory_is_registered() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/templates");
    let mut on_disk: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    on_disk.sort();
    let mut names: Vec<String> = all().into_iter().map(|t| t.manifest.name).collect();
    names.sort();
    assert_eq!(on_disk, names);
}

#[test]
fn names_are_valid_and_unique() {
    let ts = all();
    for t in &ts {
        assert!(
            instantiate(t, &t.manifest.name).is_ok(),
            "{}",
            t.manifest.name
        );
    }
    let mut n: Vec<_> = ts.iter().map(|t| t.manifest.name.clone()).collect();
    n.dedup();
    assert_eq!(n.len(), ts.len());
}

#[test]
fn source_and_licence_are_never_empty() {
    for t in all() {
        let s = &t.manifest.source;
        for x in [
            &s.citation,
            &s.url,
            &s.licence,
            &t.manifest.title,
            &t.manifest.description,
        ] {
            assert!(!x.trim().is_empty(), "{}", t.manifest.name);
        }
        assert!(s.url.starts_with("https://"), "{}", t.manifest.name);
    }
}

#[test]
fn try_first_has_one_or_two_items() {
    for t in all() {
        assert!(
            (1..=2).contains(&t.manifest.try_first.len()),
            "{}",
            t.manifest.name
        );
    }
}

#[test]
fn all_is_sorted_by_category_then_name_and_find_finds() {
    let ts = all();
    let key: Vec<_> = ts
        .iter()
        .map(|t| (t.manifest.category, t.manifest.name.clone()))
        .collect();
    let mut sorted = key.clone();
    sorted.sort();
    assert_eq!(key, sorted);
    assert_eq!(ts[0].manifest.category, Category::Power);
    assert_eq!(find("waterway").unwrap().manifest.name, "waterway");
    assert!(find("nope").is_none());
}

#[test]
fn ieee9_loads_and_runs_5_seconds() {
    let (mut m, _) = load("ieee9");
    run(&mut m, 5.0);
    assert!((analog(&m, "freq.hz") - 60.0).abs() < 0.01);
}

#[test]
fn waterway_loads_and_runs_5_seconds() {
    let (mut m, _) = load("waterway");
    run(&mut m, 5.0);
    assert!(m.snapshot().iter().any(|(t, _)| *t == "boat.location"));
    assert!((m.time - 5.0).abs() < 1e-6);
}

#[test]
fn lock_and_dam_loads_and_runs_5_seconds() {
    let (mut m, _) = load("lock-and-dam");
    run(&mut m, 5.0);
    assert!(analog(&m, "bus-3.voltage") > 0.9);
}

#[test]
fn pump_station_loads_and_runs_5_seconds() {
    let (mut m, _) = load("pump-station");
    write(&mut m, "pump.run", 1.0);
    run(&mut m, 5.0);
    assert!(analog(&m, "pump.flow") > 0.0);
}

#[test]
fn net1_loads_and_runs_5_seconds() {
    let (mut m, _) = load("net1");
    run(&mut m, 5.0);
    assert!(analog(&m, "pump.flow") > 0.0);
    assert!(analog(&m, "tank.level") > 36.576);
}

/// What Studio says about the time of these models is what their clock block counts.
#[test]
fn a_time_scale_is_the_pace_of_the_clock_block() {
    for (name, hour) in [
        ("net1", "demand.hour"),
        ("water-network", "demand.hour"),
        ("wind-collector", "env.hour"),
    ] {
        let (mut m, dir) = load(name);
        let d = std::fs::read_to_string(dir.join(format!("{name}.yaml"))).unwrap();
        let scale = diagram::parse(&d).unwrap().time_scale.unwrap();
        run(&mut m, 10.0);
        let hours = analog(&m, hour);
        assert!(
            (hours * 3600.0 - 10.0 * scale).abs() < 1e-6,
            "{name}: {hours} h"
        );
    }
}

#[test]
fn net1_blocks_do_not_overlap_on_the_canvas() {
    let t = find("net1").unwrap();
    let dir = scratch("net1-at");
    write_to(&t, "net1", &dir).unwrap();
    let d = diagram::parse(&std::fs::read_to_string(dir.join("net1.yaml")).unwrap()).unwrap();
    let boxes: Vec<_> = d
        .blocks
        .iter()
        .map(|b| (&b.id, b.at.unwrap(), diagram::layout::size(&d, b)))
        .collect();
    for (i, (a, p, s)) in boxes.iter().enumerate() {
        for (b, q, r) in &boxes[i + 1..] {
            let hit = (0..2).all(|k| p[k] < q[k] + r[k] && q[k] < p[k] + s[k]);
            assert!(!hit, "{a} overlaps {b}");
        }
    }
}

#[test]
fn ieee9_flows_match_pypower() {
    let golden = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden/case9.json"),
    )
    .unwrap();
    let golden: serde_json::Value = serde_json::from_str(&golden).unwrap();
    let (m, _) = load("ieee9");
    for i in 1..=9 {
        for (f, tol) in [("voltage", 1e-4), ("angle", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let key = if f == "voltage" { "VM" } else { "VA" };
            let want = golden[key][i - 1].as_f64().unwrap();
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
}

#[test]
fn ieee9_trip_of_generator_3_drops_then_settles_frequency() {
    let (mut m, _) = load("ieee9");
    run(&mut m, 5.0);
    write(&mut m, "generator-1_bus-3.active", 0.0);
    let mut low = 60.0_f64;
    for _ in 0..(120.0 / m.dt) as usize {
        m.step(m.dt);
        low = low.min(analog(&m, "freq.hz"));
    }
    assert!(low < 59.9, "nadir {low}");
    assert!(
        (analog(&m, "freq.hz") - 60.0).abs() < 0.05,
        "settled at {}",
        analog(&m, "freq.hz")
    );
}

#[test]
fn waterway_gate_closed_holds_the_boat() {
    let (mut m, _) = load("waterway");
    write(&mut m, "lowergate.open", 0.0);
    run(&mut m, 60.0);
    assert!(analog(&m, "boat.location") <= 100.0);
    write(&mut m, "lowergate.open", 1.0);
    run(&mut m, 10.0);
    assert!(analog(&m, "boat.location") > 100.0);
}

#[test]
fn pump_station_trips_on_dead_feeder() {
    let (mut m, _) = load("pump-station");
    write(&mut m, "pump.run", 1.0);
    run(&mut m, 30.0);
    assert!(analog(&m, "pump.flow") > 0.4);
    write(&mut m, "branch-1_2-3.active", 0.0);
    run(&mut m, 1.0);
    assert_eq!(analog(&m, "pump.flow"), 0.0);
}

#[test]
fn model_form_files_start_with_the_template_marker_and_diagrams_do_not() {
    let w = instantiate(&find("waterway").unwrap(), "w1").unwrap();
    assert_eq!(w[0].0, "w1.yaml");
    assert!(w[0]
        .1
        .starts_with("# template: waterway\n# Waterway lock model"));
    let i = instantiate(&find("ieee9").unwrap(), "g").unwrap();
    assert!(i[0].1.starts_with("# IEEE 9-bus"));
}

#[test]
fn instantiate_refuses_bad_names() {
    let t = find("ieee9").unwrap();
    let long = "a".repeat(65);
    for bad in [
        "",
        "../x",
        "A b",
        "a b",
        "-a",
        "_a",
        "a/b",
        "a.b",
        "Ab",
        "é",
        long.as_str(),
    ] {
        assert!(instantiate(&t, bad).is_err(), "{bad:?}");
    }
    for ok in ["a", "0", "a-b_c", "9x", &"a".repeat(64)] {
        assert!(instantiate(&t, ok).is_ok(), "{ok:?}");
    }
}

#[test]
fn name_is_replaced_in_file_names_and_text() {
    let t = Template::parse(FETCH, FILES).unwrap();
    let f = instantiate(&t, "mine").unwrap();
    assert_eq!(
        f[0],
        (
            "mine.yaml".into(),
            "# template: fx\nversion: 1 # mine\n".into()
        )
    );
    assert_eq!(f[1], ("mine-n.txt".into(), "minemine".into()));
}

#[test]
fn parse_refuses_unknown_fields_and_missing_contents() {
    assert!(Template::parse(&format!("{FETCH}extra: 1\n"), FILES).is_err());
    assert!(Template::parse(FETCH, &FILES[..1]).is_err());
    assert!(Template::parse(&FETCH.replace("industrial", "air"), FILES).is_err());
}

#[test]
fn missing_data_names_the_command_and_goes_away_when_the_file_exists() {
    let t = Template::parse(FETCH, FILES).unwrap();
    let dir = scratch("fetch");
    let msg = missing_data(&t, &dir, "mine").unwrap();
    assert!(
        msg.starts_with("mine.dat is missing: run `make fx-data`, then copy target/fx/fx.dat to "),
        "{msg}"
    );
    assert!(msg.ends_with("mine.dat"), "{msg}");
    let w = write_to(&t, "mine", &dir).unwrap();
    assert_eq!(w.notice.as_deref(), Some(msg.as_str()));
    std::fs::write(dir.join("mine.dat"), "x").unwrap();
    assert!(missing_data(&t, &dir, "mine").is_none());
    assert!(missing_data(&find("ieee9").unwrap(), &dir, "x").is_none());
    let bundled = Template::parse(&FETCH.replace("fetch", "bundled"), FILES).unwrap();
    assert!(missing_data(&bundled, &scratch("bundled"), "mine").is_none());
}

#[test]
fn hint_for_reads_the_marker() {
    let t = Template::parse(FETCH, FILES).unwrap();
    assert!(t.manifest.data.is_some());
    let dir = scratch("hint");
    assert!(hint_for("version: 1\n", &dir, "x").is_none());
    assert!(hint_for("# template: nope\n", &dir, "x").is_none());
    assert!(hint_for("", &dir, "x").is_none());
    // a template with nothing to fetch: a real marker finds it and says nothing
    assert!(hint_for("# template: waterway\nversion: 1\n", &dir, "w").is_none());
}

#[test]
fn write_to_refuses_existing_files_and_bad_dirs_and_writes_nothing() {
    let t = find("pump-station").unwrap();
    let dir = scratch("refuse");
    let w = write_to(&t, "p", &dir).unwrap();
    assert_eq!(w.files, ["p.yaml"]);
    assert!(w.notice.is_none());
    let before = std::fs::read(dir.join("p.yaml")).unwrap();
    let e = write_to(&t, "p", &dir).unwrap_err();
    assert!(e.ends_with("p.yaml already exists"), "{e}");
    assert_eq!(std::fs::read(dir.join("p.yaml")).unwrap(), before);
    let e = write_to(&t, "q", &dir.join("missing")).unwrap_err();
    assert!(e.ends_with("missing: not a directory"), "{e}");
    let e = write_to(&t, "q", &dir.join("p.yaml")).unwrap_err();
    assert!(e.ends_with("p.yaml: not a directory"), "{e}");
    assert!(write_to(&t, "../q", &dir).is_err());
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["p.yaml"], "no temp or partial files");
}

#[cfg(unix)]
#[test]
fn dangling_symlink_and_leftover_temp_file_are_in_the_way() {
    let t = find("pump-station").unwrap();
    let dir = scratch("dangling");
    std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("p.yaml")).unwrap();
    let e = write_to(&t, "p", &dir).unwrap_err();
    assert!(e.ends_with("p.yaml already exists"), "{e}");
    assert!(std::fs::read_link(dir.join("p.yaml")).is_ok());
    let dir = scratch("leftover");
    std::fs::write(dir.join(".p.yaml.tmp"), "mine").unwrap();
    let e = write_to(&t, "p", &dir).unwrap_err();
    assert!(e.starts_with("p.yaml: "), "{e}");
    assert_eq!(std::fs::read(dir.join(".p.yaml.tmp")).unwrap(), b"mine");
}

#[test]
fn a_second_file_in_the_way_leaves_the_first_unwritten() {
    let t = Template::parse(FETCH, FILES).unwrap();
    let dir = scratch("partial");
    std::fs::write(dir.join("mine-n.txt"), "x").unwrap();
    assert!(write_to(&t, "mine", &dir).is_err());
    assert!(!dir.join("mine.yaml").exists());
}

#[test]
fn a_failed_write_leaves_no_files_behind() {
    let t = Template::parse(FETCH, FILES).unwrap();
    let dir = scratch("failed");
    // a directory where the second temp file goes: the first temp file is written, the second write fails
    std::fs::create_dir(dir.join(".mine-n.txt.tmp")).unwrap();
    let e = write_to(&t, "mine", &dir).unwrap_err();
    assert!(e.starts_with("mine-n.txt: "), "{e}");
    assert!(!dir.join("mine.yaml").exists());
    assert!(!dir.join(".mine.yaml.tmp").exists(), "temp file removed");
}

#[test]
fn ieee14_has_14_buses_and_20_branches() {
    let t = find("ieee14").unwrap();
    let d = diagram::parse(files_of(&t)[0].1).unwrap();
    let count = |ty: &str| d.blocks.iter().filter(|b| b.ty == ty).count();
    assert_eq!(
        (count("bus"), count("generator"), count("load")),
        (14, 5, 11)
    );
    assert_eq!(count("line") + count("transformer"), 20);
    assert_eq!(count("breaker"), 20);
}

/// The template's diagram with an `output` block on every branch's `p_from`, tagged `flow.<block id>`; the imported
/// diagram has no output blocks, so a test reads the flows through these.
fn ieee14_with_flow_outputs() -> Model {
    use ferrofire::model::diagram::Param;
    let t = find("ieee14").unwrap();
    let mut d = diagram::parse(files_of(&t)[0].1).unwrap();
    let br: Vec<String> = d
        .blocks
        .iter()
        .filter(|b| b.ty == "line" || b.ty == "transformer")
        .map(|b| b.id.clone())
        .collect();
    for id in &br {
        let out = format!("out_{id}");
        d.blocks.push(diagram::Block {
            id: out.clone(),
            ty: "output".into(),
            params: [("tag".to_string(), Param::Text(format!("flow.{id}")))].into(),
            at: None,
            disabled: false,
            within: None,
        });
        d.wires.push(diagram::Wire {
            from: format!("{id}.p_from"),
            to: format!("{out}.in"),
        });
    }
    Model::load(&diagram::to_yaml(&d)).unwrap()
}

#[test]
fn ieee14_loads_and_runs_5_seconds() {
    let (mut m, _) = load("ieee14");
    run(&mut m, 5.0);
    assert!((m.time - 5.0).abs() < 1e-6);
    assert!((analog(&m, "bus-1.voltage") - 1.06).abs() < 1e-9);
}

/// Compared with PYPOWER on the full MATPOWER case14, the 19 MVAr shunt at bus 9 included. Bounds are the plan's, not
/// loosened.
#[test]
fn ieee14_flows_match_pypower() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden");
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("case14.json")).unwrap()).unwrap();
    let case = ferrofire::power::case::load_file(&root.join("case14.py")).unwrap();
    let m = ieee14_with_flow_outputs();
    for i in 1..=14 {
        for (f, key, tol) in [("voltage", "VM", 1e-4), ("angle", "VA", 1e-3)] {
            let tag = format!("bus-{i}.{f}");
            let want = golden[key][i - 1].as_f64().unwrap();
            assert!((analog(&m, &tag) - want).abs() < tol, "{tag}");
        }
    }
    assert_eq!(case.branch.len(), 20);
    for (r, br) in case.branch.iter().enumerate() {
        let (f, t) = (br[0] as i64, br[1] as i64);
        let id = if br[8] != 0.0 { "transformer" } else { "line" };
        let tag = format!("flow.{id}_{f}_{t}");
        let want = golden["PF"][r].as_f64().unwrap();
        assert!((analog(&m, &tag) - want).abs() < 1e-2, "{tag}");
    }
}

#[test]
fn ieee14_opening_the_bus_1_to_2_breaker_moves_the_flow_to_line_1_5() {
    let mut m = ieee14_with_flow_outputs();
    let before = analog(&m, "flow.line_1_5");
    write(&mut m, "branch-1_1-2.active", 0.0);
    run(&mut m, 1.0);
    assert!(analog(&m, "flow.line_1_2").abs() < 1e-9);
    assert!(analog(&m, "flow.line_1_5") > before + 50.0);
}

/// The template solves to the committed case's published values, at the tolerances of
/// `verify_power::kundur_two_area_load_flow_matches_the_book` (half a printed unit; G2..G4 angles one printed unit).
#[test]
fn kundur_two_area_template_matches_the_book() {
    let p =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed/kundur_two_area.json");
    let k: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let (mut m, _) = load("kundur-two-area");
    run(&mut m, 5.0);
    let unit = |key: &str| 10f64.powi(-(k[format!("{key}_digits")].as_i64().unwrap() as i32));
    for i in 0..4 {
        let n = i + 1;
        for (key, tag) in [
            ("VM", format!("bus-{n}.voltage")),
            ("VA", format!("bus-{n}.angle")),
            ("PG", format!("generator-1_bus-{n}.mw")),
            ("QG", format!("generator-1_bus-{n}.mvar")),
        ] {
            let gate = if key == "VA" && i > 0 { 1.0 } else { 0.5 };
            let (got, want) = (analog(&m, &tag), k[key][i].as_f64().unwrap());
            assert!(
                (got - want).abs() <= gate * unit(key),
                "{tag}: {got} vs printed {want}"
            );
        }
    }
    // the Dynawo run printed beside the book: all 11 voltages and angles, to its 3 decimals
    for (key, field) in [("VM", "voltage"), ("VA", "angle")] {
        for i in 0..11 {
            let tag = format!("bus-{}.{field}", i + 1);
            let want = k["dynawo_run"][key][i].as_f64().unwrap();
            assert!((analog(&m, &tag) - want).abs() <= 0.5e-3 + 1e-9, "{tag}");
        }
    }
    let transfer =
        |m: &Model| analog(m, "branch-1_7-8.source_mw") + analog(m, "branch-2_7-8.source_mw");
    let want = k["transfer_MW"].as_f64().unwrap();
    assert!((transfer(&m) - want).abs() <= 0.5 * unit("transfer"));
    // try_first: one circuit of the 7-8 pair opens and bus 8 sags
    let before = analog(&m, "bus-8.voltage");
    write(&mut m, "branch-1_7-8.active", 0.0);
    run(&mut m, 1.0);
    let after = analog(&m, "bus-8.voltage");
    println!("bus 8: {before:.4} -> {after:.4}");
    assert!(after < before - 0.01, "{before} -> {after}");
}

/// A feeder template written to a scratch directory with `fixture` (a committed feeder file) as its data.
fn feeder_template_with(name: &str, fixture: &str) -> (Model, PathBuf) {
    let dir = scratch(name);
    write_to(&find(name).unwrap(), name, &dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/feeder/{fixture}.feeder.json"));
    std::fs::copy(src, dir.join(format!("{name}.feeder.json"))).unwrap();
    let text = std::fs::read_to_string(dir.join(format!("{name}.yaml"))).unwrap();
    (Model::load_in(&text, Some(&dir)).unwrap(), dir)
}

/// Every bus voltage magnitude and angle tag of the model against the feeder file's `reference.tags`, which is OpenDSS at
/// its base state (the file's own number, not a published IEEE value): 1e-6 relative, with 1e-6 absolute added for angles
/// near zero.
fn assert_base_state_is_opendss(m: &Model, file: &Path) {
    let f = ferrofire::power::feeder::read(file).unwrap();
    let mut n = 0;
    for (tag, want) in f
        .reference
        .tags
        .iter()
        .filter(|(t, _)| t.starts_with("bus_") && t.contains(".voltage_"))
    {
        let got = analog(m, tag);
        assert!(
            (got - want).abs() <= 1e-6 * want.abs() + 1e-6,
            "{tag}: {got} vs OpenDSS {want}"
        );
        n += 1;
    }
    assert!(n >= 60, "only {n} bus voltage tags checked");
}

#[test]
fn feeder_templates_with_the_committed_fixtures_run() {
    for name in ["ieee13", "ieee123"] {
        let (mut m, dir) = feeder_template_with(name, name);
        run(&mut m, 5.0);
        assert_base_state_is_opendss(&m, &dir.join(format!("{name}.feeder.json")));
    }
}

#[test]
fn feeder_template_without_data_creates_and_names_the_command() {
    for (name, cmd) in [
        ("ieee13", "make ieee13-export"),
        ("ieee123", "make ieee123-export"),
        ("ieee8500", "make ieee8500-export"),
    ] {
        let dir = scratch(name);
        let w = write_to(&find(name).unwrap(), name, &dir).unwrap();
        let notice = w.notice.expect("data is missing");
        assert!(notice.contains(cmd), "{notice}");
        assert!(
            notice.starts_with(&format!("{name}.feeder.json is missing")),
            "{notice}"
        );
        let text = std::fs::read_to_string(dir.join(format!("{name}.yaml"))).unwrap();
        let err = Model::load_in(&text, Some(&dir))
            .err()
            .expect("no data, no model");
        let hint = hint_for(&text, &dir, name).expect("marker finds the template");
        assert_eq!(hint, notice);
        assert!(
            !err.contains(cmd),
            "the loader's own message is bare: {err}"
        );
    }
}

#[test]
fn ieee8500_template_missing_data_names_make_ieee8500_export() {
    let dir = scratch("e8500");
    let t = find("ieee8500").unwrap();
    assert!(missing_data(&t, &dir, "grid")
        .unwrap()
        .contains("`make ieee8500-export`"));
    write_to(&t, "grid", &dir).unwrap();
    let text = std::fs::read_to_string(dir.join("grid.yaml")).unwrap();
    assert!(text.starts_with("# template: ieee8500\n"));
    assert!(text.contains("feeder: \"grid.feeder.json\""), "{text}");
    assert!(!text.contains("../target"), "{text}");
}

#[test]
#[ignore = "manual: needs make ieee8500-export (about a minute, network on the first run)"]
fn ieee8500_template_runs_with_exported_data() {
    let dir = scratch("e8500run");
    write_to(&find("ieee8500").unwrap(), "ieee8500", &dir).unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ieee8500/ieee8500.feeder.json");
    std::fs::copy(from, dir.join("ieee8500.feeder.json"))
        .expect("run `make ieee8500-export` first");
    let text = std::fs::read_to_string(dir.join("ieee8500.yaml")).unwrap();
    let mut m = Model::load_in(&text, Some(&dir)).unwrap();
    run(&mut m, 1.0);
    assert_eq!(m.tags().count(), 367_942);
}

#[test]
fn ieee13_try_first_switch_opens_and_bus_692_loses_its_voltage() {
    let (mut m, _) = feeder_template_with("ieee13", "ieee13");
    run(&mut m, 1.0);
    let before = analog(&m, "bus_692.voltage_mag_p1");
    assert!(before > 0.9, "{before}");
    write(&mut m, "branch_671692.active", 0.0);
    run(&mut m, 1.0);
    let after = analog(&m, "bus_692.voltage_mag_p1");
    assert!(after < 0.01 * before, "{before} -> {after}");
}

#[test]
fn ieee123_try_first_switch_opens_and_bus_149_loses_its_voltage() {
    let (mut m, _) = feeder_template_with("ieee123", "ieee123");
    run(&mut m, 1.0);
    let before = analog(&m, "bus_149.voltage_mag_p1");
    assert!(before > 0.9, "{before}");
    write(&mut m, "branch_sw1.active", 0.0);
    run(&mut m, 1.0);
    let after = analog(&m, "bus_149.voltage_mag_p1");
    assert!(after < 0.01 * before, "{before} -> {after}");
}

/// The 8500 template is a copy of data/models/ieee8500.yaml: the same but for the comment header and the feeder path.
#[test]
fn ieee8500_template_matches_the_model_but_for_the_feeder_line() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let body = |p: &str, feeder: &str| -> Vec<String> {
        std::fs::read_to_string(root.join(p))
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                if l.trim_start().starts_with("feeder:") {
                    l.replace(feeder, "FEEDER")
                } else {
                    l.to_string()
                }
            })
            .collect()
    };
    let t = body(
        "data/templates/ieee8500/ieee8500.yaml",
        "\"{name}.feeder.json\"",
    );
    let m = body(
        "data/models/ieee8500.yaml",
        "../../target/ieee8500/ieee8500.feeder.json",
    );
    assert!(t.iter().any(|l| l.contains("FEEDER")));
    assert_eq!(t, m);
}

// ---- quadruple-tank (Johansson 2000, IEEE TCST 8(3), p. 457, eq. (1) and the P-/P+ table) ----

const QT_A: [f64; 4] = [28.0, 32.0, 28.0, 32.0];
const QT_A_OUT: [f64; 4] = [0.071, 0.057, 0.071, 0.057];
const QT_G: f64 = 981.0;
/// One operating point: h0 (cm), v0 (V), k (cm3/Vs), gamma, and the paper's residuals in percent.
struct Point {
    h: [f64; 4],
    v: [f64; 2],
    k: [f64; 2],
    gamma: [f64; 2],
    residual_pct: [f64; 4],
}
const P_MINUS: Point = Point {
    h: [12.4, 12.7, 1.8, 1.4],
    v: [3.00, 3.00],
    k: [3.33, 3.35],
    gamma: [0.70, 0.60],
    residual_pct: [-1.2, -0.2, 4.7, -0.3],
};
// k1 = 3.14 cm3/Vs is the paper's printed pump gain, not pi
#[allow(clippy::approx_constant)]
const P_PLUS: Point = Point {
    h: [12.6, 13.0, 4.8, 4.9],
    v: [3.15, 3.15],
    k: [3.14, 3.29],
    gamma: [0.43, 0.34],
    residual_pct: [0.2, -0.1, 0.7, -0.9],
};

fn qt_set(m: &mut Model, p: &Point) {
    for (tag, v) in [
        ("valve.gamma1", p.gamma[0]),
        ("valve.gamma2", p.gamma[1]),
        ("pump1.k", p.k[0]),
        ("pump2.k", p.k[1]),
        ("pump1.v_man", p.v[0]),
        ("pump2.v_man", p.v[1]),
        ("loop.auto", 0.0),
    ] {
        write(m, tag, v);
    }
}
fn out_flow(i: usize, h: f64) -> f64 {
    QT_A_OUT[i] * (2.0 * QT_G * h).sqrt()
}
/// Inflow (cm3/s) to tank i (0-based) per eq. (1), given the levels, pump gains, voltages and valve splits.
fn in_flow(i: usize, h: &[f64; 4], p: &Point) -> f64 {
    let (g, k, v) = (p.gamma, p.k, p.v);
    match i {
        0 => out_flow(2, h[2]) + g[0] * k[0] * v[0],
        1 => out_flow(3, h[3]) + g[1] * k[1] * v[1],
        2 => (1.0 - g[1]) * k[1] * v[1],
        _ => (1.0 - g[0]) * k[0] * v[0],
    }
}

#[test]
fn quadruple_tank_equation_1_residuals_at_both_operating_points() {
    for (name, p) in [("P-", &P_MINUS), ("P+", &P_PLUS)] {
        let (mut m, _) = load("quadruple-tank");
        qt_set(&mut m, p);
        // the integrator states start at P-'s h0; this is the first step's rate, so start from the point's own h0
        // by reading the level after one step from the P- start only at P-; at P+ compare eq. (1) at the model's levels
        let h: Vec<f64> = (1..=4).map(|i| analog(&m, &format!("tank{i}.h"))).collect();
        let h = [h[0], h[1], h[2], h[3]];
        m.step(m.dt);
        for i in 0..4 {
            let rate = QT_A[i] * (analog(&m, &format!("tank{}.h", i + 1)) - h[i]) / m.dt;
            let eq1 = in_flow(i, &h, p) - out_flow(i, h[i]);
            let scale = out_flow(i, h[i]).max(in_flow(i, &h, p));
            assert!(
                (rate - eq1).abs() < 1e-3 * scale,
                "{name} tank {}: model {rate} vs eq. (1) {eq1}",
                i + 1
            );
        }
        // the paper's printed point, to the printed precision
        for i in 0..4 {
            let out = out_flow(i, p.h[i]);
            let r = (out - in_flow(i, &p.h, p)) / out;
            assert!(
                (r * 100.0 - p.residual_pct[i]).abs() < 0.15,
                "{name} tank {}: residual {} % vs paper-table {} %",
                i + 1,
                r * 100.0,
                p.residual_pct[i]
            );
            if name == "P-" && i == 2 {
                // the paper's own data are 4.7 percent out here (steady h3 from the printed inflow is 1.63 cm,
                // printed 1.8 cm)
                assert!((r.abs() - 0.047).abs() < 0.003, "{r}");
            } else {
                assert!(r.abs() < 0.015, "{name} tank {}: {r}", i + 1);
            }
        }
    }
}

#[test]
fn quadruple_tank_open_loop_settles_to_the_closed_form() {
    for p in [&P_MINUS, &P_PLUS] {
        let (mut m, _) = load("quadruple-tank");
        qt_set(&mut m, p);
        // each tank's start level is the model's own (P- h0); settle from there
        run(&mut m, 3000.0);
        let (q1, q2) = (p.k[0] * p.v[0], p.k[1] * p.v[1]);
        let inflow = [
            (1.0 - p.gamma[1]) * q2 + p.gamma[0] * q1,
            (1.0 - p.gamma[0]) * q1 + p.gamma[1] * q2,
            (1.0 - p.gamma[1]) * q2,
            (1.0 - p.gamma[0]) * q1,
        ];
        for i in [2, 3, 0, 1] {
            let want = (inflow[i] / QT_A_OUT[i]).powi(2) / (2.0 * QT_G);
            let got = analog(&m, &format!("tank{}.h", i + 1));
            assert!(
                (got - want).abs() < 0.005 * want,
                "tank {}: {got} vs {want}",
                i + 1
            );
        }
    }
}

#[test]
fn quadruple_tank_pi_loop_reaches_setpoints_at_p_minus() {
    let (mut m, _) = load("quadruple-tank");
    write(&mut m, "h1.sp", 14.0);
    // 0..10 V is the pump input range chosen here; the paper gives none (unverified)
    for _ in 0..(600.0 / m.dt) as usize {
        m.step(m.dt);
        for t in ["pump1.v", "pump2.v"] {
            let v = analog(&m, t);
            assert!((0.0..=10.0).contains(&v), "{t} = {v}");
        }
    }
    assert!((analog(&m, "tank1.h") - 14.0).abs() < 0.1);
    assert!((analog(&m, "tank2.h") - 12.7).abs() < 0.1);
}

#[test]
fn quadruple_tank_loads_and_runs_5_seconds() {
    let (mut m, _) = load("quadruple-tank");
    run(&mut m, 5.0);
    assert!((analog(&m, "tank1.h") - 12.4).abs() < 0.1);
    assert!(analog(&m, "pump1.v") > 0.0);
}

#[test]
fn quadruple_tank_pi_does_not_wind_up_while_manual() {
    let (mut m, _) = load("quadruple-tank");
    write(&mut m, "loop.auto", 0.0);
    write(&mut m, "h1.sp", 12.9); // 0.5 cm error held for 600 s in manual
    run(&mut m, 600.0);
    write(&mut m, "loop.auto", 1.0);
    m.step(m.dt);
    // 3 V manual + kp 1.0 * 0.5 cm ~ 3.5 V; a wound-up integrator (ki 0.02 * 0.5 * 600 = 6 V) would give ~9.5 V
    let v = analog(&m, "pump1.v");
    assert!(v < 4.0, "pump1.v = {v}");
}

// ---- banshee-feeder1 (plan task 8) ----------------------------------------------------------------------------------

/// MATPOWER's own results as printed in `PowerFlow_Comparison_v2.xlsx` (EPHCC, MIT): bus, voltage (pu, 3 decimals),
/// angle (degrees, 3 decimals). Sheet "Data Collected - Fixed DG P", "Case 2: MATPOWER - All Snubbers, No measurement
/// resistors" (the sheet labels it `feeder1Banshee.m`), cells A45:C63; slack generation D45:E45 (2.55 MW, 2.90 Mvar) and
/// the diesel genset at bus 16 D60:E60 (1.50 MW, -1.10 Mvar), printed to 2 decimals.
const BANSHEE_CASE_2: [(i64, f64, f64); 19] = [
    (1, 1.0, 0.0),
    (2, 0.998, 0.019),
    (3, 0.996, -0.008),
    (4, 0.994, -30.189),
    (5, 0.985, -30.854),
    (6, 0.952, -31.254),
    (7, 0.985, -0.127),
    (8, 0.985, -0.128),
    (9, 0.983, -30.278),
    (10, 0.982, -0.164),
    (11, 0.964, -31.779),
    (12, 0.951, -62.833),
    (13, 0.954, -62.59),
    (14, 0.963, -31.79),
    (15, 0.999, 0.1),
    (16, 1.0, 0.317),
    (17, 0.999, 0.1),
    (18, 0.998, -29.934),
    (19, 0.933, -30.707),
];
/// The same network with the genset at 0.5 MW, solved by PYPOWER 5.1.19 (fast-decoupled `PF_ALG=2`, 100 iterations: its
/// Newton from a flat start does not converge on this case) on the case file's matrices; scratch script, values to the
/// digits PYPOWER's rows were rounded to. Slack 3.54081657 MW, 1.57870350 Mvar; genset 0.21849401 Mvar.
const BANSHEE_CASE_2_DG_0_5: [(i64, f64, f64); 19] = [
    (1, 1.0, 0.0),
    (2, 0.99836, -0.0222),
    (3, 0.996, -0.049),
    (4, 0.99353, -30.2301),
    (5, 0.98509, -30.8955),
    (6, 0.95165, -31.2955),
    (7, 0.98503, -0.1683),
    (8, 0.9849, -0.1698),
    (9, 0.98298, -30.3192),
    (10, 0.98175, -0.205),
    (11, 0.96417, -31.8202),
    (12, 0.95123, -62.8744),
    (13, 0.95431, -62.631),
    (14, 0.96327, -31.8313),
    (15, 0.99879, -0.0241),
    (16, 1.0, -0.0187),
    (17, 0.99865, -0.025),
    (18, 0.99818, -30.0581),
    (19, 0.93259, -30.8319),
];

/// The model within half a unit of the last printed digit: `tol` is (voltage, angle, power).
fn assert_banshee_matches(
    m: &Model,
    rows: &[(i64, f64, f64)],
    slack: (f64, f64),
    dg: (f64, f64),
    tol: (f64, f64, f64),
) {
    for (i, vm, va) in rows {
        let v = analog(m, &format!("bus-{i}.voltage"));
        let a = analog(m, &format!("bus-{i}.angle"));
        assert!((v - vm).abs() <= tol.0, "bus {i} voltage {v} vs {vm}");
        assert!((a - va).abs() <= tol.1, "bus {i} angle {a} vs {va}");
    }
    for (tag, want) in [
        ("generator-1_bus-1.mw", slack.0),
        ("generator-1_bus-1.mvar", slack.1),
        ("generator-1_bus-16.mw", dg.0),
        ("generator-1_bus-16.mvar", dg.1),
    ] {
        let g = analog(m, tag);
        assert!((g - want).abs() <= tol.2, "{tag} {g} vs {want}");
    }
}

#[test]
fn banshee_feeder1_matches_the_published_matpower_case_2() {
    let (mut m, _) = load("banshee-feeder1");
    run(&mut m, 1.0);
    assert_banshee_matches(
        &m,
        &BANSHEE_CASE_2,
        (2.55, 2.9),
        (1.5, -1.1),
        (5e-4, 5e-4, 5e-3),
    );
}

/// The same diagram as drawn from scratch: no bus start angles, so Newton's flat start fails through the 30 degree
/// shifts and the solver retries from them. Same answer as with the importer's angles.
#[test]
fn banshee_feeder1_without_start_angles_solves_to_the_same_answer() {
    let (mut with, dir) = load("banshee-feeder1");
    let text = std::fs::read_to_string(dir.join("banshee-feeder1.yaml")).unwrap();
    let bare: String = (text.lines())
        .filter(|l| !l.trim_start().starts_with("va:"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert_ne!(bare, text);
    let d = diagram::parse(&bare).unwrap();
    let mut m = Model::load_in(&diagram::to_yaml(&d), Some(&dir)).unwrap();
    run(&mut with, 1.0);
    run(&mut m, 1.0);
    assert_banshee_matches(
        &m,
        &BANSHEE_CASE_2,
        (2.55, 2.9),
        (1.5, -1.1),
        (5e-4, 5e-4, 5e-3),
    );
    for (i, ..) in BANSHEE_CASE_2 {
        for q in ["voltage", "angle"] {
            let tag = format!("bus-{i}.{q}");
            let (a, b) = (analog(&m, &tag), analog(&with, &tag));
            assert!((a - b).abs() < 1e-6, "{tag}: {a} vs {b}");
        }
    }
}

#[test]
fn banshee_feeder1_with_the_diesel_at_0_5_mw_matches_pypower() {
    let (mut m, _) = load("banshee-feeder1");
    write(&mut m, "generator-1_bus-16.mw", 0.5);
    run(&mut m, 1.0);
    assert_banshee_matches(
        &m,
        &BANSHEE_CASE_2_DG_0_5,
        (3.54081657, 1.5787035),
        (0.5, 0.21849401),
        (1e-5, 1e-4, 1e-4),
    );
}

/// Known difference: the comparison's "Various DG P" sheet prints 3.58 MW, 1.57 Mvar at the slack and bus 2 at -0.023
/// degrees for the genset at 0.5 MW. Its own header (cell B2) says those cases are "ALL snubbers and ALL measurement
/// resistors", which is `Feeder1BansheeFULL.m` (PYPOWER on that file: 3.5847 MW, 1.5693 Mvar, bus 2 -0.0231 degrees, so
/// it is explained), while this template is the case without the measurement shunt resistors. Pinned at its measured size.
#[test]
fn banshee_feeder1_differs_from_the_dg_sweep_sheet_by_the_measurement_resistors() {
    let (mut m, _) = load("banshee-feeder1");
    write(&mut m, "generator-1_bus-16.mw", 0.5);
    run(&mut m, 1.0);
    let d = analog(&m, "generator-1_bus-1.mw") - 3.58;
    assert!(d < -0.03 && d > -0.05, "{d}");
    let a = analog(&m, "bus-2.angle") - (-0.023);
    assert!(a > 5e-4 && a < 1.5e-3, "{a}");
}

#[test]
fn banshee_feeder1_loads_and_runs_5_seconds() {
    let (mut m, _) = load("banshee-feeder1");
    run(&mut m, 5.0);
    assert!((m.time - 5.0).abs() < 1e-6);
    assert!((analog(&m, "bus-1.voltage") - 1.0).abs() < 1e-9);
}

#[test]
fn banshee_feeder1_has_19_buses_and_18_branches() {
    let t = find("banshee-feeder1").unwrap();
    let d = diagram::parse(files_of(&t)[0].1).unwrap();
    let count = |ty: &str| d.blocks.iter().filter(|b| b.ty == ty).count();
    assert_eq!((count("bus"), count("generator")), (19, 2));
    assert_eq!(count("line") + count("transformer"), 18);
    assert_eq!(count("transformer"), 7);
    assert_eq!(count("breaker"), 18);
}

// ---- banshee-microgrid (bead ferrofire-6zx.9) ------------------------------------------------------------------------

const BANSHEE_TIES: [&str; 7] = [
    "cb_108", "cb_109", "cb_111", "cb_113", "cb_213", "cb_216", "cb_217",
];
/// Bus, voltage (pu), angle (degrees) from PYPOWER 5.1.19 (Newton, 1e-10) on branches, loads and source outputs taken
/// from GHOST's files, not from the diagram: a scratch script. Every one of the 71 buses matched to 5e-7 pu.
const MICROGRID_GRID: [(i64, f64, f64); 10] = [
    (102, 0.999288, -30.212376),
    (106, 0.986811, -61.165753),
    (114, 0.963146, -93.089037),
    (116, 0.968755, -92.596824),
    (209, 0.983371, -61.211799),
    (220, 0.968186, -92.381376),
    (307, 0.985349, -61.189381),
    (316, 0.989888, -60.804046),
    (402, 0.999913, -59.972202),
    (411, 0.949668, -92.286226),
];
/// The same with the seven ties closed and feeder 2's PCC breaker open.
const MICROGRID_TIED: [(i64, f64, f64); 10] = [
    (102, 0.999065, -30.314132),
    (106, 0.985944, -61.239556),
    (114, 0.962637, -93.001928),
    (116, 0.968249, -92.509197),
    (209, 0.980912, -61.222028),
    (220, 0.966136, -92.741724),
    (307, 0.98505, -61.16899),
    (316, 0.989012, -60.904719),
    (402, 0.999913, -59.966322),
    (411, 0.949668, -92.280346),
];

fn assert_microgrid_matches(m: &Model, rows: &[(i64, f64, f64)], grid: (f64, f64)) {
    for (i, vm, va) in rows {
        let v = analog(m, &format!("bus-{i}.voltage"));
        let a = analog(m, &format!("bus-{i}.angle"));
        assert!((v - vm).abs() < 5e-6, "bus {i} voltage {v} vs {vm}");
        assert!((a - va).abs() < 5e-5, "bus {i} angle {a} vs {va}");
    }
    let (p, q) = (analog(m, "bus-1.gen_mw"), analog(m, "bus-1.gen_mvar"));
    assert!(
        (p - grid.0).abs() < 1e-4 && (q - grid.1).abs() < 1e-4,
        "{p} {q}"
    );
}
fn switch(m: &mut Model, breakers: &[&str], closed: bool) {
    let w: Vec<_> = (breakers.iter())
        .map(|b| (format!("{b}.close"), Value::Binary(closed)))
        .collect();
    assert!(m.apply_writes(&w).is_empty(), "{breakers:?}");
}

#[test]
fn banshee_microgrid_matches_pypower() {
    let (mut m, _) = load("banshee-microgrid");
    run(&mut m, 30.0);
    assert_microgrid_matches(&m, &MICROGRID_GRID, (3.26071283, 0.73162943));
    let (mut m, _) = load("banshee-microgrid");
    switch(&mut m, &BANSHEE_TIES, true);
    switch(&mut m, &["cb_200"], false);
    run(&mut m, 30.0);
    assert_microgrid_matches(&m, &MICROGRID_TIED, (3.26732594, -0.14834683));
}

/// Off the grid each feeder runs alone at its own frequency. Without its diesel feeder 1 is dark, unless a tie joins it
/// to feeder 2 first and both shed load.
#[test]
fn banshee_microgrid_splits_into_islands_and_a_tie_keeps_feeder_1_alive() {
    for tied in [false, true] {
        let (mut m, _) = load("banshee-microgrid");
        run(&mut m, 5.0);
        switch(&mut m, &["cb_100", "cb_200", "cb_300"], false);
        run(&mut m, 60.0);
        let hz = ["gen1.hz", "ess1.hz", "chp.hz"].map(|t| analog(&m, t));
        for (h, want) in hz.iter().zip([59.01, 58.97, 59.75]) {
            assert!((h - want).abs() < 0.02, "{hz:?}");
        }
        if tied {
            // the battery cannot carry both feeders at 75 %
            write(&mut m, "feeder1.load_factor", 0.4);
            write(&mut m, "feeder2.load_factor", 0.4);
            switch(&mut m, &["cb_108"], true);
            run(&mut m, 30.0);
            let (a, b) = (analog(&m, "gen1.hz"), analog(&m, "ess1.hz"));
            assert!((a - b).abs() < 1e-3, "{a} {b}");
        }
        switch(&mut m, &["cb_151"], false);
        run(&mut m, 30.0);
        let v = ["bus-102.voltage", "bus-202.voltage", "bus-302.voltage"].map(|t| analog(&m, t));
        assert_eq!(v.map(|v| v > 0.9), [tied, true, true], "{v:?}");
        let p = analog(&m, "ess1.p");
        assert!(p < 3.0, "the battery is over its rating: {p}");
    }
}

/// Closing a breaker onto a dead bus 60 degrees behind the grid: the solve once took V = 0 there and then failed for good.
#[test]
fn banshee_microgrid_solar_plant_comes_back_after_its_breaker_opened() {
    let (mut m, _) = load("banshee-microgrid");
    run(&mut m, 1.0);
    switch(&mut m, &["cb_252"], false);
    run(&mut m, 1.0);
    assert_eq!(analog(&m, "bus-216.voltage"), 0.0);
    switch(&mut m, &["cb_252"], true);
    run(&mut m, 0.1);
    assert!(analog(&m, "bus-216.voltage") > 0.9);
    run(&mut m, 5.0);
    assert!(matches!(
        m.get("bus-alert.active"),
        Some(Value::Binary(false))
    ));
    assert!(analog(&m, "pv1.p") > 2.9);
}

/// Counts and the feeder 1 loads against the independent EPHCC case behind `banshee-feeder1`, and two impedances worked
/// out by hand from GHOST's data on 100 MVA: 2500 kVA, 5.56 %, X/R 5.52, and 1800 ft of 500 kcmil at 13.8 kV.
#[test]
fn banshee_microgrid_has_the_network_of_its_source() {
    let parse = |n: &str| diagram::parse(files_of(&find(n).unwrap())[0].1).unwrap();
    let (d, f1) = (parse("banshee-microgrid"), parse("banshee-feeder1"));
    let count = |ty: &str| d.blocks.iter().filter(|b| b.ty == ty).count();
    assert_eq!(
        (count("bus"), count("line") + count("transformer")),
        (71, 77)
    );
    assert_eq!((count("transformer"), count("breaker")), (27, 63));
    assert_eq!((count("load"), count("generator")), (26, 4));
    let num = |d: &diagram::Diagram, id: &str, p: &str| match d
        .blocks
        .iter()
        .find(|b| b.id == id)
        .and_then(|b| b.params.get(p))
    {
        Some(diagram::Param::Num(x)) => *x,
        x => panic!("{id}.{p}: {x:?}"),
    };
    for (load, bus) in [
        ("interruptible_1", 4),
        ("critical_1", 5),
        ("critical_2", 12),
        ("interruptible_2", 9),
    ] {
        let (p, gs) = (
            num(&d, &format!("{load}_p"), "gain"),
            num(&f1, &format!("bus_{bus}"), "gs"),
        );
        assert!((p - gs).abs() < 0.01 * p, "{load}: {p} vs {gs}");
    }
    let r = 0.0556 * 100.0 / 2.5 / (1.0f64 + 5.52 * 5.52).sqrt();
    let c = 1800.0 / 5280.0 / (13.8 * 13.8 / 100.0);
    for (id, p, want) in [
        ("xf_103_106", "r", r),
        ("xf_103_106", "x", 5.52 * r),
        ("line_102_103", "r", 0.1206 * c),
        ("line_102_103", "x", 0.1878 * c),
    ] {
        let x = num(&d, id, p);
        assert!((x - want).abs() < 1e-6 * want, "{id}.{p}: {x} vs {want}");
    }
}

/// The RTU file and the test script name only tags the provider has, and the script's writes pass its own checks.
#[test]
fn banshee_microgrid_rtu_and_test_script_fit_the_model() {
    let (m, dir) = load("banshee-microgrid");
    let xml = std::fs::read_to_string(dir.join("banshee-microgrid-rtu.xml")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let points: Vec<_> = (doc.descendants())
        .filter(|n| n.has_tag_name("analog") || n.has_tag_name("binary"))
        .map(|n| {
            let name = n.children().find(|c| c.has_tag_name("name"));
            name.and_then(|c| c.text()).unwrap().to_string()
        })
        .collect();
    assert_eq!(points.len(), 45);
    for p in &points {
        assert!(m.get(p).is_some(), "{p}");
    }
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["probe", "play", "--dry-run", "--model"])
        .args(["banshee-microgrid.yaml", "banshee-microgrid-test.yml"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(out.matches("would send").count(), 35, "{out}");
}

#[test]
fn fifteen_templates_ship() {
    let mut names: Vec<String> = all().into_iter().map(|t| t.manifest.name).collect();
    names.sort();
    let mut want = "ieee9 ieee14 ieee13 ieee123 ieee8500 waterway lock-and-dam pump-station quadruple-tank banshee-feeder1 banshee-microgrid kundur-two-area wind-collector water-network net1"
        .split(' ')
        .map(String::from)
        .collect::<Vec<_>>();
    want.sort();
    assert_eq!(names, want);
}

#[test]
fn templates_md_lists_every_template_with_its_licence() {
    let readme = std::fs::read_to_string("docs/templates.md").unwrap();
    for t in all() {
        let m = &t.manifest;
        assert!(
            readme.contains(&format!("`{}`", m.name)),
            "docs/templates.md misses {}",
            m.name
        );
        assert!(
            readme
                .lines()
                .any(|l| l.starts_with(&format!("| `{}` |", m.name))),
            "docs/templates.md has no table row for {}",
            m.name
        );
        let entry = readme
            .lines()
            .find(|l| l.starts_with(&format!("- `{}`: ", m.name)))
            .unwrap_or_else(|| panic!("docs/templates.md has no sources entry for {}", m.name));
        assert!(
            entry.contains(&format!("Licence: {}.", m.source.licence)),
            "docs/templates.md sources entry of {} lacks its licence",
            m.name
        );
    }
}

#[test]
fn studio_md_lists_every_template() {
    let doc = std::fs::read_to_string("docs/studio.md").unwrap();
    for t in all() {
        assert!(
            doc.contains(&format!("`{}`", t.manifest.name)),
            "studio.md misses {}",
            t.manifest.name
        );
    }
}

/// Every `name.tag` a try_first step tells the reader to write or watch is a tag the model publishes or declares as an input.
#[test]
fn try_first_names_only_published_tags() {
    for t in all().iter().filter(|t| t.manifest.data.is_none()) {
        let n = &t.manifest.name;
        let (m, dir) = load(n);
        let text = std::fs::read_to_string(dir.join(format!("{n}.yaml"))).unwrap();
        for step in &t.manifest.try_first {
            for w in step.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')') {
                let w = w.split('=').next().unwrap();
                let w = w.trim_end_matches(['.', ';', ':']);
                let ok = w.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                    && w.contains('.')
                    && !w.contains("..");
                if ok {
                    // readable or published, or written out in the file (an input's tag, a model-form key)
                    let known =
                        m.get(w).is_some() || m.tags().any(|(x, _)| x == w) || text.contains(w);
                    assert!(known, "{n}: `{w}` in `{step}`");
                }
            }
        }
    }
}

#[test]
fn load_error_adds_the_hint_only_for_a_template_with_missing_data() {
    let dir = scratch("load-error");
    write_to(&find("ieee13").unwrap(), "feed", &dir).unwrap();
    let path = dir.join("feed.yaml");
    let yaml = std::fs::read_to_string(&path).unwrap();
    let p = path.to_str().unwrap();
    let e = load_error("boom".into(), &yaml, p);
    assert!(e.starts_with(&format!("{p}: boom\n")), "{e}");
    assert!(e.contains("`make ieee13-export`"), "{e}");
    assert_eq!(
        load_error("boom".into(), "version: 1\n", p),
        format!("{p}: boom")
    );
}

// ---- wind-collector (chosen numbers; wake closed form of tests/ibr.rs) ----

/// MW of one turbine of the template at free wind `v` with `n` turbines in front (deficits 0.180502 and 0.201006).
fn collector_turbine(v: f64, n: usize) -> f64 {
    let v = v * (1.0 - [0.0, 0.180502, 0.201006][n]);
    2.0 * ((v.min(12.0).powi(3) - 27.0) / (1728.0 - 27.0)).max(0.0)
}

#[test]
fn wind_collector_clock_reads_the_wind_table_and_the_grid_takes_the_turbines() {
    let (mut m, _) = load("wind-collector");
    // 1 h per 10 s: at 45 s the hour is 4.5, halfway from 7 m/s at hour 3 to 6 m/s at hour 6
    run(&mut m, 45.0);
    assert!((analog(&m, "env.hour") - 4.5).abs() < 0.02);
    assert!((analog(&m, "env.v") - 6.5).abs() < 0.01);
    // past one day the clock runs on and the wind holds, so the inverter lags settle
    run(&mut m, 215.0);
    assert!(analog(&m, "env.hour") > 24.9);
    assert!((analog(&m, "env.v") - 8.0).abs() < 1e-9);
    let mut sum = 0.0;
    for s in ["a", "b"] {
        for n in 0..3 {
            let p = analog(&m, &format!("{s}{}.p", n + 1));
            let want = collector_turbine(8.0, n);
            assert!((p - want).abs() < 1e-5, "{s}{}: {p} vs {want}", n + 1);
            sum += p;
        }
    }
    let loss = sum + analog(&m, "grid.p");
    assert!(loss > 0.0 && loss < 0.01 * sum, "loss {loss} of {sum}");
}

#[test]
fn water_network_balances_at_every_junction_and_cycles_its_pump() {
    let (mut m, _) = load("water-network");
    let peek = |m: &Model, n: &str| m.peek(n).unwrap_or_else(|| panic!("no symbol {n}"));
    // junction, the links into it, the links out of it, its base demand (m3/s)
    let junctions: [(&[&str], &[&str], f64); 6] = [
        (&["pump"], &["p12", "p14"], 0.0),
        (&["p12"], &["p23", "valve"], 0.01),
        (&["p23"], &["p3t", "p36"], 0.008),
        (&["p14"], &["p45"], 0.012),
        (&["p45", "valve"], &["p56"], 0.015),
        (&["p36", "p56"], &[], 0.01),
    ];
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    let (mut on, mut switches) = (true, 0);
    for step in 0..(240.0 / m.dt).round() as usize {
        m.step(m.dt);
        let factor = analog(&m, "demand.factor");
        for (i, (into, out, base)) in junctions.iter().enumerate() {
            let sum =
                |ids: &[&str]| -> f64 { ids.iter().map(|l| peek(&m, &format!("{l}.flow"))).sum() };
            let off = sum(into) - sum(out) - base * factor;
            // the demand is read in the same solve, so it is the published factor's
            assert!(off.abs() < 1e-6, "step {step} j{}: {off}", i + 1);
        }
        let level = analog(&m, "tank.level");
        (low, high) = (low.min(level), high.max(level));
        let now = peek(&m, "pump.flow") > 0.0;
        switches += usize::from(now != on);
        on = now;
    }
    assert!(low > 1.5 && high < 4.0, "level {low}..{high}");
    assert!(high - low > 1.0, "level {low}..{high}");
    assert!(switches >= 2, "{switches}");
}

#[test]
fn water_network_closing_the_valve_lowers_the_pressure_at_j5() {
    let (mut m, _) = load("water-network");
    run(&mut m, 60.0);
    let open = analog(&m, "j5.pressure");
    let (mut shut, _) = load("water-network");
    write(&mut shut, "valve.open", 0.0);
    run(&mut shut, 60.0);
    assert!(analog(&shut, "j5.pressure") < open - 0.1, "{open}");
    assert_eq!(shut.peek("valve.flow"), Some(0.0));
}
