use ferrofire::bundle::{embedded, Arch};
use ferrofire::model::diagram::{parse, registry, to_yaml, Diagram};
use ferrofire::model::Value;
use ferrofire::studio::actions::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn dir(t: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-actions-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn dg(y: &str) -> Diagram {
    parse(y).unwrap()
}

const LAG: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: l.in}\n  - {from: l.out, to: o.in}\n";
const BAD: &str = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
const PASS: &str = "version: 2\ndt: 0.05\nblocks:\n  - {id: i, type: input, params: {tag: i, min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";

fn req(seconds: f64) -> SimRequest {
    SimRequest {
        seconds,
        writes: vec![],
        tags: vec![],
    }
}

fn sim(y: &str, r: &SimRequest) -> Result<Trace, SimError> {
    simulate(&dg(y), Path::new("."), r)
}

fn host() -> Arch {
    if cfg!(target_arch = "x86_64") {
        Arch::X86_64
    } else {
        Arch::Aarch64
    }
}

#[test]
fn validate_ok_is_empty() {
    assert!(validate(&dg(LAG), Path::new(".")).is_empty());
}

#[test]
fn validate_names_block_and_port() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].block.as_deref(), Some("g"));
    assert!(v[0].message.contains("not connected"), "{}", v[0].message);
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2, bogus: 1}}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!((v.len(), v[0].block.as_deref()), (1, Some("g")));
    // wire: the `to` end gives block and port
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: g, type: gain, params: {gain: 2}}\nwires:\n  - {from: c.out, to: g.out}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(
        (v[0].block.as_deref(), v[0].port.as_deref()),
        (Some("g"), Some("out"))
    );
    // a wire to a port the block lacks names that port, at either end
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: g, type: gain, params: {gain: 2}}\nwires:\n  - {from: c.out, to: g.nope}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(
        (v[0].block.as_deref(), v[0].port.as_deref()),
        (Some("g"), Some("nope"))
    );
    let y = y.replace("c.out, to: g.nope", "c.nope, to: g.in");
    let v = validate(&dg(&y), Path::new("."));
    assert_eq!(
        (v[0].block.as_deref(), v[0].port.as_deref()),
        (Some("c"), Some("nope"))
    );
    // a bare `<id>.<port>` token
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: o.in}\n  - {from: c.out, to: o.in}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(v.len(), 1);
    // a bare `<id>.<port>` in the text
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 1}}\npublish: [c.out]\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(
        (v[0].block.as_deref(), v[0].port.as_deref()),
        (Some("c"), Some("out"))
    );
    // unknown block types name the block with backticks or not
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: q, type: nonesuch}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(v[0].block.as_deref(), Some("q"));
    assert_eq!(v[0].port, None);
}

#[test]
fn simulate_lag_trace() {
    let t = sim(LAG, &req(2.0)).unwrap();
    assert_eq!(t.t.len(), 41);
    assert_eq!(t.t[0], 0.0);
    assert!((t.t[40] - 2.0).abs() < 1e-9);
    let o = &t.series["o"];
    assert_eq!(o.len(), 41);
    assert!((o[40] - (1.0 - (-2.0f64).exp())).abs() < 1e-3, "{}", o[40]);
    assert_eq!(t.series.keys().collect::<Vec<_>>(), ["o"]);
    assert!(t.refused.is_empty());
}

#[test]
fn simulate_applies_timed_writes() {
    let mut r = req(2.0);
    r.writes = vec![TimedWrite {
        t: 1.0,
        tag: "i".into(),
        value: json!(5),
    }];
    r.tags = vec!["o".into()];
    let t = sim(PASS, &r).unwrap();
    assert_eq!(t.series.len(), 1);
    for (tt, v) in t.t.iter().zip(&t.series["o"]) {
        assert_eq!(*v, if *tt >= 1.0 - 1e-9 { 5.0 } else { 0.0 }, "t={tt}");
    }
    assert!(t.t.iter().any(|x| *x > 1.5));
}

#[test]
fn simulate_refuses_bad_writes_and_tags() {
    let w = |tag: &str, v: serde_json::Value| TimedWrite {
        t: 0.0,
        tag: tag.into(),
        value: v,
    };
    let mut r = req(0.1);
    r.writes = vec![w("o", json!(1)), w("i", json!(99)), w("i", json!(2))];
    let t = sim(PASS, &r).unwrap();
    assert_eq!(t.refused.len(), 2, "{:?}", t.refused);
    assert_eq!(*t.series["o"].last().unwrap(), 2.0);
    r.writes = vec![w("i", json!("x"))];
    assert!(matches!(sim(PASS, &r), Err(SimError::Bad(_))));
    r.writes = vec![w("i", json!(true))];
    assert!(sim(PASS, &r).is_ok());
    let mut r = req(0.1);
    r.tags = vec!["nope".into()];
    assert!(matches!(sim(PASS, &r), Err(SimError::Bad(_))));
    for s in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(sim(PASS, &req(s)), Err(SimError::Bad(_))), "{s}");
    }
    for t in [f64::NAN, f64::INFINITY, -0.5] {
        let mut r = req(0.1);
        r.writes = vec![TimedWrite {
            t,
            ..w("i", json!(1))
        }];
        assert!(matches!(sim(PASS, &r), Err(SimError::Bad(_))), "{t}");
    }
}

#[test]
fn simulate_binary_plots_as_01() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i, kind: binary}}\n  - {id: o, type: output, params: {tag: o, kind: binary}}\nwires:\n  - {from: i.out, to: o.in}\n";
    let d = dg(y);
    {
        let mut r = req(0.3);
        r.writes = vec![TimedWrite {
            t: 0.1,
            tag: "i".into(),
            value: json!(true),
        }];
        let t = simulate(&d, Path::new("."), &r).unwrap();
        assert!(t.series["o"].iter().all(|v| *v == 0.0 || *v == 1.0));
    }
}

#[test]
fn simulate_is_capped_and_reports_load_errors() {
    let t0 = Instant::now();
    assert!(matches!(sim(LAG, &req(1e9)), Err(SimError::Bad(_))));
    assert!(t0.elapsed().as_millis() < 100);
    // exactly 200_000 steps is allowed, one more is not
    assert!(matches!(sim(LAG, &req(10_000.05)), Err(SimError::Bad(_))));
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    match sim(y, &req(1.0)) {
        Err(SimError::Load(v)) => assert_eq!(v.len(), 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn simulate_caps_steps_times_substeps() {
    let with = |n: usize| LAG.replace("dt: 0.05\n", &format!("dt: 0.05\nsubsteps: {n}\n"));
    let t0 = Instant::now();
    assert!(matches!(
        sim(&with(4_000_000_000), &req(1.0)),
        Err(SimError::Bad(_))
    ));
    assert!(t0.elapsed().as_millis() < 100);
    // 100 steps: 20_000 substeps is exactly the limit, one more is not
    assert!(sim(&with(20_000), &req(5.0)).is_ok());
    assert!(matches!(
        sim(&with(20_001), &req(5.0)),
        Err(SimError::Bad(_))
    ));
}

#[test]
fn simulate_decimates_to_5000() {
    let t = sim(LAG, &req(1000.0)).unwrap();
    assert!(t.t.len() <= 5001, "{}", t.t.len());
    assert!((t.t.last().unwrap() - 1000.0).abs() < 1e-6);
    assert_eq!(t.t.len(), t.series["o"].len());
    // 5000 steps need no decimation; 5001 steps do not fit in 5001 samples with k=1
    assert_eq!(sim(LAG, &req(250.0)).unwrap().t.len(), 5001);
    // not a multiple of k: the last step is still kept
    let t = sim(LAG, &req(250.05)).unwrap();
    assert!((t.t.last().unwrap() - 250.05).abs() < 1e-6);
    assert!(t.t.len() <= 5001);
    assert_eq!(t.t[1], 0.1);
}

#[test]
fn explain_names_block() {
    let s = explain(&dg(LAG), Path::new("."), "o").unwrap();
    assert!(s.contains("o"), "{s}");
    assert!(explain(&dg(LAG), Path::new("."), "zzz").is_err());
}

#[test]
fn import_case9_round_trips() {
    let text = std::fs::read_to_string("target/golden/case9.py").unwrap();
    let (d, warnings) = import(&text, CaseFormat::Py).unwrap();
    assert_eq!(d.blocks.iter().filter(|b| b.ty == "bus").count(), 9);
    assert!(validate(&d, Path::new(".")).is_empty());
    assert!(warnings.is_empty() || warnings.iter().all(|w| w.starts_with("warning")));
    assert!(import("nonsense", CaseFormat::Py).is_err());
    assert!(import("nonsense", CaseFormat::M).is_err());
    let m = "function mpc = c\nmpc.version = '2';\nmpc.baseMVA = 100;\nmpc.bus = [\n 1 3 0 0 0 0 1 1 0 345 1 1.1 0.9;\n];\nmpc.gen = [\n 1 0 0 300 -300 1 100 1 250 10 0 0 0 0 0 0 0 0 0 0 0;\n];\nmpc.branch = [\n];\n";
    let (d, _) = import(m, CaseFormat::M).unwrap();
    assert_eq!(d.blocks.iter().filter(|b| b.ty == "bus").count(), 1);
}

#[test]
fn case_format_is_lowercase() {
    assert!(matches!(
        serde_json::from_str::<CaseFormat>("\"py\"").unwrap(),
        CaseFormat::Py
    ));
    assert!(matches!(
        serde_json::from_str::<CaseFormat>("\"m\"").unwrap(),
        CaseFormat::M
    ));
}

fn base() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ferrofire"))
}

fn bases_for_host() -> Bases {
    let mut b = Bases::default();
    if host() == Arch::X86_64 {
        b.x86_64 = Some(base());
    } else {
        b.aarch64 = Some(base());
    }
    b
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_writes_into_dir() {
    let d = dir("bundle");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    let out = bundle("a", &dg(LAG), &d, host(), &bases_for_host()).unwrap();
    assert_eq!(out, d.join("bundles").join(format!("a-{}", host())));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let b = embedded(&out).unwrap().unwrap();
    assert_eq!(b.files[0].0, "a.yaml");
    assert_eq!(b.files[0].1, std::fs::read(d.join("a.yaml")).unwrap());
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_packs_the_diagram_given_not_the_file_on_disk() {
    let d = dir("bundle-memory");
    std::fs::write(d.join("a.yaml"), "stale: on disk").unwrap();
    let out = bundle("a", &dg(LAG), &d, host(), &bases_for_host()).unwrap();
    let b = embedded(&out).unwrap().unwrap();
    assert_eq!(b.files[0].1, to_yaml(&dg(LAG)).into_bytes());
}

#[test]
fn bundle_rejects_bad_names_and_missing_models() {
    let d = dir("bundle-bad");
    for n in ["../x", "a/b", "", "X", "a.yaml"] {
        assert!(
            bundle(n, &dg(LAG), &d, host(), &bases_for_host()).is_err(),
            "{n}"
        );
    }
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_leaves_no_temp_files_and_cleans_up_failures() {
    let d = dir("bundle-tmp");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    let out = bundle("a", &dg(LAG), &d, host(), &bases_for_host()).unwrap();
    let names = |d: &std::path::Path| -> Vec<String> {
        std::fs::read_dir(d.join("bundles"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into())
            .collect()
    };
    assert_eq!(
        names(&d),
        vec![out.file_name().unwrap().to_string_lossy().to_string()]
    );
    let d = dir("bundle-tmp-fail");
    assert!(bundle("a", &dg(BAD), &d, host(), &bases_for_host()).is_err());
    assert!(names(&d).is_empty(), "{:?}", names(&d));
}

/// What a Mac's own executable is as a base: refused with the reason, not as a bad ELF file, and without server paths.
#[test]
fn bundle_refuses_a_macos_base_clearly() {
    let d = dir("bundle-macho");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    let base = d.join("base");
    std::fs::write(&base, [0xCF, 0xFA, 0xED, 0xFE, 0x0C, 0, 0, 1]).unwrap();
    let bases = Bases {
        x86_64: Some(base.clone()),
        aarch64: Some(base),
    };
    let e = bundle("a", &dg(LAG), &d, host(), &bases).unwrap_err();
    assert!(e.contains("Mach-O") && e.contains("Linux (ELF)"), "{e}");
    assert!(!e.contains(d.to_str().unwrap()), "{e}");
}

#[test]
fn bundle_missing_base_names_flag() {
    let d = dir("bundle-nobase");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    let e = bundle("a", &dg(LAG), &d, Arch::X86_64, &Bases::default()).unwrap_err();
    assert!(e.contains("--base-x86-64"), "{e}");
    let e = bundle("a", &dg(LAG), &d, Arch::Aarch64, &Bases::default()).unwrap_err();
    assert!(e.contains("--base-aarch64"), "{e}");
}

#[test]
fn bundle_picks_the_base_of_the_arch() {
    let d = dir("bundle-slot");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    // a base set only for the other arch must not satisfy this one
    let mut b = Bases::default();
    if host() == Arch::X86_64 {
        b.aarch64 = Some(base());
    } else {
        b.x86_64 = Some(base());
    }
    assert!(bundle("a", &dg(LAG), &d, host(), &b).is_err());
}

#[test]
fn host_base_is_the_running_executable() {
    let b = Bases::default().with_host();
    let (mine, other) = if cfg!(target_arch = "x86_64") {
        (b.x86_64, b.aarch64)
    } else {
        (b.aarch64, b.x86_64)
    };
    assert_eq!(mine, Some(std::env::current_exe().unwrap()));
    assert_eq!(other, None);
    // an explicit flag wins
    let b = Bases {
        x86_64: Some("/x".into()),
        aarch64: Some("/x".into()),
    }
    .with_host();
    assert_eq!(b.x86_64, Some("/x".into()));
    assert_eq!(b.aarch64, Some("/x".into()));
}

#[test]
fn registry_serializes() {
    let v = serde_json::to_value(registry()).unwrap();
    let pid = v
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == "pid")
        .unwrap();
    assert!(pid["params"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "kp"));
    assert!(pid["ports"][0]["dir"].is_string());
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_errors_name_no_server_paths() {
    let d = dir("bundle-leak");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    let base = d.join("no-such-base");
    let bases = Bases {
        x86_64: Some(base.clone()),
        aarch64: Some(base),
    };
    let e = bundle("a", &dg(LAG), &d, host(), &bases).unwrap_err();
    assert!(e.contains("base executable"), "{e}");
    assert!(!e.contains(d.to_str().unwrap()), "{e}");
    // a broken model: the model path is shortened to the diagram file name
    let e = bundle("b", &dg(BAD), &d, host(), &bases_for_host()).unwrap_err();
    assert!(
        e.contains("b.yaml") && !e.contains(d.to_str().unwrap()),
        "{e}"
    );
    // DIR/bundles cannot be created
    let d = dir("bundle-leak-dir");
    std::fs::write(d.join("a.yaml"), to_yaml(&dg(LAG))).unwrap();
    std::fs::write(d.join("bundles"), "x").unwrap();
    let e = bundle("a", &dg(LAG), &d, host(), &bases_for_host()).unwrap_err();
    assert!(
        e.starts_with("bundles:") && !e.contains(d.to_str().unwrap()),
        "{e}"
    );
}

fn ieee9() -> (Diagram, PathBuf) {
    let m = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models");
    (
        dg(&std::fs::read_to_string(m.join("ieee9.yaml")).unwrap()),
        m,
    )
}

#[test]
fn ports_expand_variadic_inputs() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: s, type: sum, params: {signs: '+-+'}}\n  - {id: g, type: gain, params: {gain: 2}}\n  - {id: z, type: nope}\n";
    let p = ports(&dg(y));
    let names = |id: &str| -> Vec<String> { p[id].iter().map(|x| x.name.clone()).collect() };
    assert_eq!(names("s"), ["in1", "in2", "in3", "out"]);
    assert_eq!(names("g"), ["in", "out"]);
    assert!(!p.contains_key("z"), "an unknown type has no ports");
    let v = serde_json::to_value(&p["s"][0]).unwrap();
    assert_eq!(v["dir"], "In");
    assert_eq!(v["kind"], "Signal");
    assert_eq!(v["optional"], false);
}

#[test]
fn tags_of_ieee9() {
    let (d, m) = ieee9();
    let t = tags(&d, &m).unwrap();
    let get = |n: &str| t.iter().find(|x| x.tag == n).unwrap();
    let a = get("branch-1_3-6.active");
    assert_eq!(
        (a.kind.as_str(), a.writable, a.refused.clone()),
        ("binary", true, None)
    );
    let g = get("generator-1_bus-2.mw");
    assert!(!g.writable);
    assert!(g.refused.as_deref().unwrap().contains("driven by wire"));
    let f = get("freq.hz");
    assert_eq!((f.kind.as_str(), f.writable), ("analog", false));
    assert_eq!(f.refused, None);
    assert_eq!((f.min, f.max), (None, None));
    let v = serde_json::to_value(f).unwrap();
    assert!(v["min"].is_null() && v["max"].is_null());
}

#[test]
fn sensor_fault_tag_lists_writable_with_modes() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i}}\n  - {id: s, type: sensor, params: {min: 0, max: 10}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: s.in}\n  - {from: s.out, to: o.in}\n";
    let t = tags(&dg(y), Path::new(".")).unwrap();
    let f = t.iter().find(|x| x.tag == "s.fault").unwrap();
    assert_eq!((f.writable, f.min, f.max), (true, Some(0.0), Some(5.0)));
    assert_eq!(f.modes.as_ref().unwrap().len(), 6);
    assert_eq!(f.modes.as_ref().unwrap()[4..], ["drift", "no_reading"]);
    // the output tag is read-only and has no modes
    let o = t.iter().find(|x| x.tag == "o").unwrap();
    assert_eq!((o.writable, o.modes.clone()), (false, None));
}

#[test]
fn tags_list_in_publish_order_and_fail_on_a_broken_diagram() {
    let t = tags(&dg(PASS), Path::new(".")).unwrap();
    let names: Vec<&str> = t.iter().map(|x| x.tag.as_str()).collect();
    assert_eq!(names, ["o", "i"], "published first, then inputs");
    assert_eq!((t[0].writable, t[0].refused.clone()), (false, None));
    assert_eq!((t[0].min, t[0].max), (None, None));
    assert_eq!((t[1].kind.as_str(), t[1].writable), ("analog", true));
    assert_eq!((t[1].min, t[1].max), (Some(0.0), Some(10.0)));
    let b = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i, kind: binary}}\n  - {id: o, type: output, params: {tag: o, kind: binary}}\nwires:\n  - {from: i.out, to: o.in}\n";
    let t = tags(&dg(b), Path::new(".")).unwrap();
    assert_eq!((t[1].kind.as_str(), t[1].writable), ("binary", true));
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    let e = tags(&dg(y), Path::new(".")).unwrap_err();
    assert_eq!(e.block.as_deref(), Some("g"));
}

#[test]
fn peek_reads_lowered_ports() {
    let (d, m) = ieee9();
    let model = ferrofire::model::Model::load_in(&to_yaml(&d), Some(&m)).unwrap();
    assert_eq!(model.peek("sf.hz"), Some(60.0));
    assert_eq!(model.peek("nope"), None);
    assert_eq!(
        model.peek("branch-1_3-6.active"),
        Some(1.0),
        "binary reads 1"
    );
    assert_eq!(model.peek("freq.hz"), Some(60.0));
}

#[test]
fn peek_reads_inputs_and_binary_values() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: i, type: input, params: {tag: i, default: 3}}\n  - {id: b, type: input, params: {tag: b, kind: binary, default: 1}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: i.out, to: o.in}\n";
    let model = ferrofire::model::Model::load_in(&to_yaml(&dg(y)), None).unwrap();
    assert_eq!(model.peek("i"), Some(3.0));
    assert_eq!(model.peek("b"), Some(1.0));
    assert_eq!(model.peek("o"), Some(3.0));
}

// ---- lessons ----------------------------------------------------------------------------------------------------

const TANK: &str = "tank-to-quadruple";

fn shared(d: &Path) -> ferrofire::studio::workspace::Shared {
    std::sync::Arc::new(std::sync::Mutex::new(
        ferrofire::studio::workspace::Workspace::open(d).unwrap(),
    ))
}

#[test]
fn lesson_get_never_contains_show_ops_or_improved() {
    let v = serde_json::to_value(lesson_get(TANK).unwrap()).unwrap();
    let s = v.to_string();
    for banned in ["\"show\"", "\"improved\"", "add_block", "\"op\":"] {
        assert!(!s.contains(banned), "{banned} leaked: {s}");
    }
    let first = &v["steps"][0];
    assert_eq!(first["hints"], 3, "a count, never the hint text");
    assert!(first["checks"][0]["text"].is_string());
    assert!(first["say"].is_string() && first["learn"].is_string());
    assert_eq!(first["kind"], "build");
    assert_eq!(v["steps"][1]["kind"], "observe");
    assert!(v["sources"]["johansson"]["cite"].is_string());
    assert_eq!(v["score"]["better"], "lower");
    assert!(matches!(lesson_get("nope"), Err(LessonError::NotFound(_))));
}

#[test]
fn lessons_list_summarizes_every_lesson() {
    let l = lessons_list();
    assert_eq!(l.len(), ferrofire::lessons::all().len());
    let t = l.iter().find(|s| s.name == TANK).unwrap();
    assert_eq!(t.steps, ferrofire::lessons::find(TANK).unwrap().steps.len());
    assert_eq!((t.kind, t.unverified), ("build", true));
    assert!(!t.title.is_empty() && !t.goal.is_empty());
}

#[test]
fn a_lesson_on_a_model_template_is_run_only() {
    let model = ferrofire::templates::all()
        .into_iter()
        .find(|t| t.manifest.form == ferrofire::templates::Form::Model)
        .unwrap();
    let y = format!(
        "name: m\ntitle: M\ngoal: g\nstart: {{kind: template, template: {}}}\nsteps:\n  - {{title: t, say: s, checks: [{{text: c, validates: true}}], hints: [a, b, c], learn: l}}\n",
        model.manifest.name
    );
    let l = ferrofire::lessons::Lesson::parse(&y).unwrap();
    assert_eq!(lesson_kind(&l), "run_only");
    // `start_diagram` has no diagram for a run-only lesson (`start_source` gives its model).
    assert!(ferrofire::lessons::start_diagram(&l)
        .unwrap_err()
        .contains("run-only model"));
    assert_eq!(
        lesson_kind(&ferrofire::lessons::find(TANK).unwrap()),
        "build"
    );
}

#[test]
fn a_run_only_lesson_starts_as_a_model_and_its_checks_run_on_it() {
    let d = dir("lte");
    let ws = shared(&d);
    let s = lesson_start(&ws, "pump-station-trip").unwrap();
    assert_eq!(s.diagram, "lesson-pump-station-trip");
    let (src, _) = ws.lock().unwrap().source(&s.diagram).unwrap();
    assert!(matches!(src, Source::Model { .. }));
    // the checks write their own inputs, so the untouched model passes step 1, and step 2 once the learner wrote
    let r = lesson_check(src.clone(), &d, "pump-station-trip", 0, &[]).unwrap();
    assert!(r.iter().all(|c| c.ok), "{r:?}");
    let red = |wrote: &[(String, f64)]| -> Vec<String> {
        let r = lesson_check(src.clone(), &d, "pump-station-trip", 1, wrote).unwrap();
        let bad = r.into_iter().filter(|c| !c.ok && !c.detail.is_empty());
        bad.map(|c| c.text).collect()
    };
    assert_eq!(red(&[]), ["You wrote pump.run = true"]);
    assert_eq!(red(&[("pump.run".into(), 0.0)]).len(), 1);
    assert_eq!(red(&[("valve.cmd".into(), 1.0)]).len(), 1);
    assert!(red(&[("pump.run".into(), 1.0)]).is_empty());
    // a second start is refused, the model is not overwritten
    assert!(matches!(
        lesson_start(&ws, "pump-station-trip"),
        Err(LessonError::Ws(
            ferrofire::studio::workspace::WsError::Exists(_)
        ))
    ));
}

#[test]
fn score_and_reset_on_a_run_only_lesson_refuse_in_plain_words() {
    let d = dir("lterr");
    let e = lesson_can_score("pump-station-trip").unwrap_err();
    assert!(
        matches!(&e, LessonError::Failed(m) if m == "lesson `pump-station-trip` has no score"),
        "{e:?}"
    );
    let e = lesson_reset("pump-station-trip", 0).unwrap_err();
    assert!(
        matches!(&e, LessonError::Failed(m) if m == "lesson `pump-station-trip` has no canvas, so there is nothing to reset"),
        "{e:?}"
    );
    assert!(lesson_can_score("tank-to-quadruple").is_ok());
    assert!(matches!(
        lesson_can_score("nope"),
        Err(LessonError::NotFound(_))
    ));
    let _ = d;
}

#[test]
fn lesson_start_refuses_a_taken_name_and_writes_nothing() {
    use ferrofire::studio::workspace::WsError;
    let d = dir("lstart");
    let ws = shared(&d);
    ws.lock()
        .unwrap()
        .create("lesson-tank-to-quadruple", Some(dg(PASS)))
        .unwrap();
    let before = to_yaml(
        &ws.lock()
            .unwrap()
            .get("lesson-tank-to-quadruple")
            .unwrap()
            .0,
    );
    let files = std::fs::read_dir(&d).unwrap().count();
    let e = lesson_start(&ws, TANK).unwrap_err();
    assert!(matches!(e, LessonError::Ws(WsError::Exists(_))), "{e}");
    let (now, rev) = ws.lock().unwrap().get("lesson-tank-to-quadruple").unwrap();
    assert_eq!((to_yaml(&now), rev), (before, 1));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), files);
    assert!(matches!(
        lesson_start(&ws, "nope"),
        Err(LessonError::NotFound(_))
    ));
    assert_eq!(ws.lock().unwrap().list().len(), 1);
}

#[test]
fn lesson_start_creates_the_lesson_diagram() {
    let d = dir("lstart2");
    let ws = shared(&d);
    let s = lesson_start(&ws, TANK).unwrap();
    assert_eq!((s.diagram.as_str(), s.rev), ("lesson-tank-to-quadruple", 1));
    assert!(ws
        .lock()
        .unwrap()
        .get(&s.diagram)
        .unwrap()
        .0
        .blocks
        .is_empty());
}

#[test]
fn lesson_check_on_a_blank_diagram_is_all_red_with_details() {
    let blank = dg("version: 2\ndt: 0.05\nblocks: []\nwires: []\n");
    // step 1 is observe: only simulate asserts, so a blank diagram fails each with a tag detail, after the two writes
    let r = lesson_check(&blank, Path::new("."), TANK, 1, &[]).unwrap();
    assert!(!r.is_empty());
    for c in &r {
        assert!(!c.ok, "{c:?}");
        let want = match c.text.starts_with("You wrote") {
            true => "not written yet",
            false => "not published",
        };
        assert!(c.detail.contains(want), "{c:?}");
    }
    assert_eq!(r[0].text, "You wrote pump1.v = 6");
    assert_eq!(r[1].text, "You wrote pump1.v = 1.5");
    let r0 = lesson_check(&blank, Path::new("."), TANK, 0, &[]).unwrap();
    assert!(r0
        .iter()
        .any(|c| !c.ok && c.detail.contains("not published")));
    assert!(r0.iter().all(|c| c.ok || !c.detail.is_empty()));
    assert!(matches!(
        lesson_check(&blank, Path::new("."), TANK, 99, &[]),
        Err(LessonError::NotFound(_))
    ));
    assert!(matches!(
        lesson_check(&blank, Path::new("."), "nope", 0, &[]),
        Err(LessonError::NotFound(_))
    ));
}

#[test]
fn hints_show_reset_and_score_follow_the_lesson() {
    let l = ferrofire::lessons::find(TANK).unwrap();
    for level in 1..=3 {
        assert_eq!(
            lesson_hint(TANK, 0, level).unwrap(),
            l.steps[0].hints[level - 1]
        );
    }
    for level in [0, 4] {
        assert!(matches!(
            lesson_hint(TANK, 0, level),
            Err(LessonError::NotFound(_))
        ));
    }
    assert!(matches!(
        lesson_hint(TANK, 99, 1),
        Err(LessonError::NotFound(_))
    ));
    assert!(matches!(
        lesson_hint("nope", 0, 1),
        Err(LessonError::NotFound(_))
    ));

    assert_eq!(
        serde_json::to_value(lesson_show(TANK, 0).unwrap()).unwrap(),
        serde_json::to_value(&l.steps[0].show).unwrap()
    );
    assert!(lesson_show(TANK, 0).unwrap().len() > 1);
    assert!(matches!(
        lesson_show(TANK, 99),
        Err(LessonError::NotFound(_))
    ));

    // reset is the computed start of the step: step 0 starts empty, step 2 starts with steps 0 and 1 applied
    assert!(lesson_reset(TANK, 0).unwrap().blocks.is_empty());
    assert!(!lesson_reset(TANK, 2).unwrap().blocks.is_empty());
    assert!(matches!(
        lesson_reset(TANK, 99),
        Err(LessonError::NotFound(_))
    ));

    // score: the reference scores as the reference, and does not beat itself
    let reference = ferrofire::studio::lessons::reference_at(&l, l.steps.len() - 1).unwrap();
    let s = lesson_score(&reference, Path::new("."), TANK).unwrap();
    assert_eq!(s.yours, s.reference);
    assert!(!s.beat_reference);
    assert!(matches!(
        lesson_score(&reference, Path::new("."), "nope"),
        Err(LessonError::NotFound(_))
    ));
}

#[test]
fn unused_program_warns() {
    let prog = "programs:\n  p:\n    vars: []\n    rungs: []\n";
    let v = validate(&dg(&format!("{LAG}{prog}")), Path::new("."));
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0].block, None);
    assert_eq!(v[0].severity, Some("warning"));
    assert!(v[0].message.contains("`p`"), "{}", v[0].message);
    // an error carries no severity
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {gain: 2}}\n";
    assert_eq!(validate(&dg(y), Path::new("."))[0].severity, None);
    assert!(serde_json::to_value(&v[0]).unwrap()["severity"] == "warning");
}

#[test]
fn only_unused_programs_warn() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: plc, params: {program: p}}\nprograms:\n  p:\n    vars: []\n    rungs: []\n  r:\n    vars: []\n    rungs: []\n";
    let v = validate(&dg(y), Path::new("."));
    let w: Vec<_> = v.iter().filter(|i| i.severity.is_some()).collect();
    assert_eq!(w.len(), 1, "{v:?}");
    assert!(w[0].message.contains("`r`"), "{}", w[0].message);
    // a block of another type with a `program` param does not use it
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: g, type: gain, params: {program: p}}\nprograms:\n  p:\n    vars: []\n    rungs: []\n";
    let v = validate(&dg(y), Path::new("."));
    assert!(v.iter().any(|i| i.severity == Some("warning")), "{v:?}");
}

#[test]
fn shared_and_missing_programs() {
    // two plc blocks sharing one program: no warning
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: a, type: plc, params: {program: p}}\n  - {id: b, type: plc, params: {program: p}}\nprograms:\n  p:\n    vars: []\n    rungs: []\n";
    let v = validate(&dg(y), Path::new("."));
    assert!(v.iter().all(|i| i.severity.is_none()), "{v:?}");
    // a plc block naming a program that does not exist: one error, and the
    // unrelated program `q` is the only warning
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: a, type: plc, params: {program: nope}}\nprograms:\n  q:\n    vars: []\n    rungs: []\n";
    let v = validate(&dg(y), Path::new("."));
    let e: Vec<_> = v.iter().filter(|i| i.severity.is_none()).collect();
    let w: Vec<_> = v.iter().filter(|i| i.severity.is_some()).collect();
    assert_eq!(e.len(), 1, "{v:?}");
    assert_eq!(w.len(), 1, "{v:?}");
    assert!(w[0].message.contains("`q`"), "{}", w[0].message);
}

#[test]
fn ladder_error_names_the_block_not_a_port() {
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: plc1, type: plc, params: {program: p}}\nprograms:\n  p:\n    vars: []\n    rungs:\n      - - {contact: nope}\n";
    let v = validate(&dg(y), Path::new("."));
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(
        (v[0].block.as_deref(), v[0].port.as_deref()),
        (Some("plc1"), None),
        "{v:?}"
    );
}

#[test]
fn tags_report_modes() {
    let y = "version: 1\ndt: 0.1\ninputs:\n  s.fault: {type: analog, modes: [ok, stuck]}\n  p: {type: analog}\nstates:\n  x: {ode: \"s.fault + p\", init: 0}\noutputs:\n  x: {type: analog}\n";
    let t = tags(
        Source::Model {
            name: "m".into(),
            text: y.into(),
        },
        Path::new("."),
    )
    .unwrap();
    let get = |n: &str| t.iter().find(|i| i.tag == n).unwrap();
    assert_eq!(
        get("s.fault").modes,
        Some(vec!["ok".into(), "stuck".into()])
    );
    assert_eq!(
        (get("s.fault").min, get("s.fault").max),
        (Some(0.0), Some(1.0))
    );
    assert_eq!(get("p").modes, None);
    assert_eq!(get("x").modes, None);
    assert!(serde_json::to_value(get("x"))
        .unwrap()
        .get("modes")
        .is_none());
}

#[test]
fn duplicate_input_tag_names_both() {
    let y = "version: 1\ndt: 0.1\ninputs:\n  s1.fault: {type: analog, modes: [ok, a]}\nstates:\n  s1.fault: {ode: \"0\", init: 0}\noutputs:\n  s1.fault: {type: analog}\n";
    let e = tags(
        Source::Model {
            name: "m".into(),
            text: y.into(),
        },
        Path::new("."),
    )
    .unwrap_err();
    assert!(
        format!("{e:?}").contains("`s1.fault` is already defined"),
        "{e:?}"
    );
}

fn pv(w: &[(&str, Value)], picked: &[&str]) -> Result<Preview, SimError> {
    let w: Vec<_> = w.iter().map(|(t, v)| (t.to_string(), *v)).collect();
    let p: Vec<String> = picked.iter().map(|s| s.to_string()).collect();
    preview(&dg(PASS), Path::new("."), &w, &p, 2.0)
}

#[test]
fn preview_runs_once_as_is_and_once_with_the_writes() {
    let p = pv(&[("i", Value::Analog(5.0))], &["o"]).unwrap();
    assert_eq!(p.base.t, p.scenario.t);
    assert!((p.base.t.last().unwrap() - 2.0).abs() < 1e-9);
    assert!(p.base.series["o"].iter().all(|v| *v == 0.0));
    assert!(p.scenario.series["o"].iter().all(|v| *v == 5.0));
    assert!(p.scenario.refused.is_empty());
}

#[test]
fn preview_traces_published_tags_only_written_first() {
    let p = pv(&[("i", Value::Analog(5.0))], &["nope.x", "o", "o"]).unwrap();
    assert_eq!(p.scenario.series.keys().collect::<Vec<_>>(), ["o"]);
    assert_eq!(p.base.series.keys().collect::<Vec<_>>(), ["o"]);
}

#[test]
fn preview_reports_a_refused_write() {
    let p = pv(&[("o", Value::Analog(1.0))], &["o"]).unwrap();
    assert_eq!(p.scenario.refused.len(), 1);
    assert!(p.base.refused.is_empty());
}

#[test]
fn preview_with_no_published_tag_to_trace_is_refused() {
    match pv(&[("i", Value::Analog(5.0))], &[]) {
        Err(SimError::Bad(m)) => assert_eq!(m, NO_TRACE_TAG),
        r => panic!("{r:?}"),
    }
}

#[test]
fn simulate_takes_a_mode_name_and_every_refusal_of_a_mode_tag_lists_the_modes() {
    const MODES: &str = "ok, stuck, fail_high, fail_low, drift";
    let y = "version: 2\ndt: 0.1\nblocks:\n  - {id: c, type: constant, params: {value: 5}}\n  - {id: s, type: sensor, params: {min: 0, max: 100}}\n  - {id: o, type: output, params: {tag: o}}\nwires:\n  - {from: c.out, to: s.in}\n  - {from: s.out, to: o.in}\n";
    let run = |value: serde_json::Value| {
        let mut r = req(0.5);
        r.writes = vec![TimedWrite {
            t: 0.0,
            tag: "s.fault".into(),
            value,
        }];
        sim(y, &r)
    };
    let t = run(json!("fail_high")).unwrap();
    assert_eq!((t.series["o"].last(), t.refused.len()), (Some(&100.0), 0));
    for bad in [json!("jam"), json!(null)] {
        let e = match run(bad) {
            Err(SimError::Bad(m)) => m,
            r => panic!("{r:?}"),
        };
        assert!(e.contains("s.fault") && e.contains(MODES), "{e}");
    }
    for bad in [json!(9), json!(-1), json!(true)] {
        let t = run(bad).unwrap();
        assert!(t.refused[0].contains(MODES), "{:?}", t.refused);
    }
}
