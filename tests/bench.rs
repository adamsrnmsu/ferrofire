//! `ferrofire bench`: the report, the pass rule and the exit status.
use ferrofire::bench::{
    bench, cpu_of, host, max_lag, moved, passes, percentile, table, BenchArgs, Class, Host, Report,
};
use ferrofire::model::{Kind, Model, WriteSpec};
use std::process::Command;

const IEEE9: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models/ieee9.yaml");

fn args(model: &str, seconds: f64) -> BenchArgs {
    BenchArgs {
        model: model.into(),
        dt: None,
        seconds,
        json: false,
    }
}

fn class(r: &Report, name: &str) -> Class {
    r.classes.iter().find(|c| c.name == name).unwrap().clone()
}

fn names(r: &Report) -> Vec<&str> {
    r.classes.iter().map(|c| c.name.as_str()).collect()
}

fn tmp(name: &str, yaml: &str) -> String {
    let p = std::env::temp_dir().join(format!("ff-bench-{}-{name}.yaml", std::process::id()));
    std::fs::write(&p, yaml).unwrap();
    p.to_string_lossy().into()
}

#[test]
fn bench_ieee9_passes_and_has_every_class() {
    let r = bench(&args(IEEE9, 2.0)).unwrap();
    assert_eq!(
        names(&r),
        ["cold", "steady", "toggle", "step", "swing", "loads"]
    );
    for c in &r.classes {
        assert!(c.ticks > 0, "{}", c.name);
        assert!(c.bytes_per_publish > 0.0, "{}", c.name);
        assert!(c.datagrams_per_publish >= 1.0, "{}", c.name);
        assert!(c.p50_ms <= c.p99_ms && c.p99_ms <= c.max_ms, "{}", c.name);
        assert!(c.max_ms > 0.0, "{}", c.name);
        assert_eq!(c.non_converged, 0, "{}", c.name);
        // whole datagrams of at most ~1400 B, most of them full
        let each = c.bytes_per_publish / c.datagrams_per_publish;
        assert!((1000.0..1500.0).contains(&each), "{}: {each}", c.name);
    }
    // the verdict follows wall-clock ticks, so a loaded host may fail it: check it matches the rule
    assert_eq!(r.pass, passes(&r), "{}", table(&r));
    assert_eq!(r.dt, 100.0, "milliseconds");
    assert!(r.load_ms > 0.0);
    assert_eq!(r.max_iterations, None);
    assert_eq!(r.model, IEEE9);
    assert_eq!(r.host, host());
}

#[test]
fn bench_counts_ticks_per_class_from_the_model() {
    let r = bench(&args(IEEE9, 2.0)).unwrap();
    assert_eq!(class(&r, "cold").ticks, 1);
    assert_eq!(class(&r, "steady").ticks, 20, "seconds / dt");
    let m = Model::load(&std::fs::read_to_string(IEEE9).unwrap()).unwrap();
    let writable: Vec<_> = m
        .tags()
        .filter(|(t, _)| m.writable(t))
        .map(|(t, k)| (t.to_string(), k, m.get(t)))
        .collect();
    let binary = writable.iter().filter(|w| w.1 == Kind::Binary).count();
    let analog = writable
        .iter()
        .filter(|w| w.1 == Kind::Analog && w.2 != Some(ferrofire::model::Value::Analog(0.0)))
        .count();
    assert_eq!(class(&r, "toggle").ticks, 2 * binary);
    assert_eq!(class(&r, "step").ticks, 2 * analog);
    assert_eq!(class(&r, "swing").ticks, 20);
}

#[test]
fn bench_dt_and_seconds_set_the_steady_ticks() {
    let a = BenchArgs {
        dt: Some(0.05),
        ..args(IEEE9, 1.0)
    };
    let r = bench(&a).unwrap();
    assert_eq!(r.dt, 50.0);
    assert_eq!(class(&r, "steady").ticks, 20);
    let r = bench(&args(IEEE9, 0.0)).unwrap();
    assert_eq!(class(&r, "steady").ticks, 1, "at least one");
}

#[test]
fn bench_rejects_bad_arguments() {
    let bad = |a: BenchArgs| bench(&a).unwrap_err();
    let a = || args(IEEE9, 1.0);
    assert!(bad(BenchArgs {
        dt: Some(0.0),
        ..a()
    })
    .contains("--dt"));
    assert!(bad(BenchArgs {
        dt: Some(-1.0),
        ..a()
    })
    .contains("--dt"));
    assert!(bad(BenchArgs {
        dt: Some(f64::NAN),
        ..a()
    })
    .contains("--dt"));
    assert!(bad(args(IEEE9, -1.0)).contains("--seconds"));
    assert!(bad(args(IEEE9, f64::NAN)).contains("--seconds"));
    assert!(bad(args("/no/such/model.yaml", 1.0)).contains("/no/such/model.yaml"));
}

#[test]
fn bench_runs_a_model_with_no_events() {
    let path = tmp(
        "const",
        "version: 1\ndt: 0.1\noutputs:\n  x: {type: analog, expr: \"1\"}\n",
    );
    let r = bench(&args(&path, 1.0)).unwrap();
    assert_eq!(names(&r), ["cold", "steady"]);
    assert_eq!(r.pass, passes(&r));
    assert!(r.refused_writes.is_empty());
}

#[test]
fn bench_moves_inputs_and_keeps_to_their_limits() {
    let yaml = "version: 1\ndt: 0.1\ninputs:\n  \
        sw: {type: binary, default: false}\n  \
        v: {type: analog, default: 0, min: 0, max: 5}\n  \
        w: {type: analog, default: 2}\noutputs:\n  sw: {type: binary}\n  v: {type: analog}\n  w: {type: analog}\n  y: {type: analog, expr: \"v + w\"}\n";
    let r = bench(&args(&tmp("inputs", yaml), 1.0)).unwrap();
    assert_eq!(names(&r), ["cold", "steady", "toggle", "step", "swing"]);
    assert_eq!(class(&r, "toggle").ticks, 2);
    assert_eq!(class(&r, "step").ticks, 4, "an input at 0 is still moved");
    assert_eq!(class(&r, "swing").ticks, 20);
}

#[test]
fn bench_reports_refused_writes() {
    let r = bench(&args(IEEE9, 1.0)).unwrap();
    assert!(r
        .refused_writes
        .contains(&"generator-1_bus-2.mw".to_string()));
    assert!(r
        .refused_writes
        .contains(&"generator-1_bus-3.mw".to_string()));
    // the slack unit's mw is refused in every model (slack-write): the solver sets it
    assert!(r
        .refused_writes
        .contains(&"generator-1_bus-1.mw".to_string()));
    assert!(table(&r).contains("refused writes: generator-1_bus-1.mw, generator-1_bus-2.mw"));
}

fn report(dt: f64, name: &str, max: f64, p99: f64, nc: usize) -> Report {
    Report {
        model: "m".into(),
        host: Host {
            arch: "a".into(),
            cpu: "c".into(),
            cores: 1,
        },
        dt,
        load_ms: 1.0,
        pass: false,
        classes: vec![Class {
            name: name.into(),
            ticks: 10,
            p50_ms: 1.0,
            p99_ms: p99,
            max_ms: max,
            non_converged: nc,
            bytes_per_publish: 100.0,
            datagrams_per_publish: 1.0,
        }],
        lag_ms: 0.0,
        refused_writes: vec![],
        max_iterations: None,
        controls: false,
    }
}

#[test]
fn pass_rule_boundaries() {
    assert!(passes(&report(100.0, "steady", 49.0, 24.0, 0)));
    assert!(!passes(&report(100.0, "steady", 50.0, 24.0, 0)));
    assert!(!passes(&report(100.0, "steady", 49.0, 25.0, 0)));
    assert!(!passes(&report(100.0, "steady", 51.0, 24.0, 0)));
    assert!(!passes(&report(100.0, "steady", 49.0, 26.0, 0)));
    assert!(passes(&report(100.0, "cold", 49.0, 24.0, 1)));
    assert!(!passes(&report(100.0, "steady", 49.0, 24.0, 1)));
    assert!(!passes(&report(100.0, "swing", 49.0, 24.0, 1)));
    assert!(
        !passes(&report(100.0, "cold", 60.0, 24.0, 1)),
        "cold start still has to fit"
    );
    let mut two = report(100.0, "steady", 1.0, 1.0, 0);
    two.classes
        .push(report(100.0, "step", 90.0, 1.0, 0).classes.remove(0));
    assert!(!passes(&two), "every class counts");
}

#[test]
fn percentile_is_nearest_rank() {
    let v: Vec<f64> = (1..=100).rev().map(f64::from).collect();
    assert_eq!(percentile(&v, 0.5), 50.0);
    assert_eq!(percentile(&v, 0.99), 99.0);
    assert_eq!(percentile(&v, 1.0), 100.0);
    assert_eq!(percentile(&[3.0, 1.0, 2.0], 0.5), 2.0);
    assert_eq!(percentile(&[7.0], 0.0), 7.0);
    assert_eq!(percentile(&[], 0.5), 0.0);
}

#[test]
fn lag_builds_only_from_late_ticks() {
    assert_eq!(max_lag(&[0.05, 0.05], 0.1), 0.0);
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} vs {b}");
    close(max_lag(&[0.15, 0.05, 0.05], 0.1), 0.05);
    close(max_lag(&[0.15, 0.15, 0.05], 0.1), 0.10);
    close(max_lag(&[0.15, 0.0, 0.0, 0.15], 0.1), 0.05);
    close(max_lag(&[0.05, 0.05, 0.25], 0.1), 0.15);
}

#[test]
fn moved_is_ten_percent_inside_the_limits() {
    let spec = |min, max| WriteSpec {
        kind: Kind::Analog,
        min,
        max,
        modes: false,
    };
    let inf = f64::INFINITY;
    assert!((moved(2.0, &spec(-inf, inf)) - 2.2).abs() < 1e-12);
    assert!((moved(-2.0, &spec(-inf, inf)) + 2.2).abs() < 1e-12);
    assert_eq!(moved(0.0, &spec(-inf, inf)), 1.0);
    assert_eq!(moved(2.0, &spec(0.0, 2.1)), 2.1);
    assert_eq!(moved(0.0, &spec(2.0, 5.0)), 2.0);
    assert_eq!(moved(0.0, &spec(0.0, 0.5)), 0.5);
}

#[test]
fn cpu_comes_from_model_name_then_cpu_part_then_unknown() {
    assert_eq!(
        cpu_of("processor\t: 0\nmodel name\t: Xeon X\nCPU part\t: 0xd0c\n"),
        "Xeon X"
    );
    assert_eq!(cpu_of("processor\t: 0\nCPU part\t: 0xd0c\n"), "0xd0c");
    assert_eq!(cpu_of("processor\t: 0\n"), "unknown");
    assert_eq!(cpu_of(""), "unknown");
    let h = host();
    assert_eq!(h.arch, std::env::consts::ARCH);
    assert!(h.cores >= 1);
}

#[test]
fn table_shows_the_classes_and_the_verdict() {
    let mut r = report(100.0, "steady", 1.5, 1.0, 0);
    let t = table(&r);
    assert!(
        t.starts_with("m: dt 100 ms, load 1.0 ms; c (1 cores, a)\n"),
        "{t}"
    );
    assert!(t.contains("steady"));
    assert!(t.contains("max iterations n/a"));
    assert!(t.contains("FAIL"));
    r.pass = true;
    r.max_iterations = Some(7);
    r.refused_writes = vec!["a.b".into(), "c.d".into()];
    let t = table(&r);
    assert!(t.contains("PASS") && !t.contains("FAIL"));
    assert!(t.contains("max iterations 7"));
    assert!(t.contains("refused writes: a.b, c.d"));
}

fn ff(extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["bench", IEEE9])
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn bench_json_is_the_report() {
    let o = ff(&["--seconds", "2", "--json"]);
    let r: Report = serde_json::from_slice(&o.stdout).unwrap();
    // pass depends on wall-clock timing, so check the exit status follows it
    assert_eq!(o.status.code(), Some(i32::from(!r.pass)));
    assert_eq!(r.classes.len(), 6);
    assert_eq!(r.model, IEEE9);
}

#[test]
fn bench_prints_the_table_by_default() {
    let o = ff(&["--seconds", "1"]);
    let out = String::from_utf8_lossy(&o.stdout);
    let verdict = if o.status.success() { "PASS" } else { "FAIL" };
    assert!(out.contains(verdict) && out.contains("steady"), "{out}");
}

#[test]
fn bench_fail_exits_nonzero() {
    let o = ff(&["--dt", "0.000001", "--seconds", "0.001"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stdout).contains("FAIL"));
}

#[test]
fn bench_error_exits_nonzero() {
    let o = Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["bench", "/no/such.yaml"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("/no/such.yaml"));
}

#[test]
fn bench_loads_class_drops_every_second_load_switch() {
    // five load switches (two inputs are not `load*`): 0, 2 and 4 go false together for 10 ticks, then back for 10
    let mut yaml =
        String::from("version: 1\ndt: 0.1\ninputs:\n  other: {type: binary, default: true}\n");
    for i in 0..5 {
        yaml += &format!("  load{i}: {{type: binary, default: true}}\n");
    }
    yaml += "  loadx: {type: analog, default: 1}\noutputs:\n  other: {type: binary}\n  loadx: {type: analog}\n";
    for i in 0..5 {
        yaml += &format!("  load{i}: {{type: binary}}\n");
    }
    let r = bench(&args(&tmp("loads", &yaml), 1.0)).unwrap();
    assert_eq!(class(&r, "loads").ticks, 20);
    // an ieee9 and a model without load switches: the class is left out when there is nothing to switch
    let none = "version: 1\ndt: 0.1\ninputs:\n  sw: {type: binary, default: false}\noutputs:\n  sw: {type: binary}\n";
    let r = bench(&args(&tmp("noloads", none), 1.0)).unwrap();
    assert!(!names(&r).contains(&"loads"));
}

#[test]
fn loads_events_switch_the_right_tags() {
    let yaml = "version: 1\ndt: 0.1\ninputs:\n  a: {type: binary, default: true}\n  load1: {type: binary, default: true}\n  load2: {type: binary, default: true}\n  load3: {type: binary, default: false}\n  load4: {type: binary, default: true}\n";
    let yaml = format!("{yaml}outputs:\n  a: {{type: binary}}\n  load1: {{type: binary}}\n  load2: {{type: binary}}\n  load3: {{type: binary}}\n  load4: {{type: binary}}\n");
    let m = Model::load(&yaml).unwrap();
    let ev = ferrofire::bench::load_events(&ferrofire::bench::writables(&m));
    assert_eq!(ev.len(), 2);
    let tags = |i: usize| -> Vec<_> { ev[i].0.iter().map(|w| w.0.as_str()).collect() };
    assert_eq!(tags(0), ["load1", "load3"]);
    assert_eq!(tags(1), ["load1", "load3"]);
    assert!(ev[0]
        .0
        .iter()
        .all(|w| w.1 == ferrofire::model::Value::Binary(false)));
    assert_eq!(ev[1].0[0].1, ferrofire::model::Value::Binary(true));
    assert_eq!(
        ev[1].0[1].1,
        ferrofire::model::Value::Binary(false),
        "restored to what it was"
    );
    assert_eq!((ev[0].1, ev[1].1), (10, 10));
}

/// The YAML reader's node budget (250,000) caps a generated model near 30,000 tags; the 8500's 367,921 are timed in
/// the ignored `ieee8500_model_scans_and_runs` of tests/feeder.rs.
#[test]
fn bench_writable_scan_is_linear() {
    let n = 15_000;
    let mut yaml = String::from("version: 1\ndt: 0.1\ninputs:\n");
    for i in 0..n {
        yaml += &format!("  a{i}: {{type: analog}}\n  b{i}: {{type: binary}}\n");
    }
    yaml += "outputs:\n";
    for i in 0..n {
        yaml += &format!("  a{i}: {{type: analog}}\n  b{i}: {{type: binary}}\n");
    }
    let m = Model::load(&yaml).unwrap();
    assert_eq!(m.tags().count(), 2 * n);
    let t = std::time::Instant::now();
    let w = ferrofire::bench::writables(&m);
    let took = t.elapsed();
    assert_eq!((w.analog.len(), w.binary.len()), (n, n));
    // a scan per tag would be 4.5e8 string compares; linear is milliseconds
    assert!(took < std::time::Duration::from_millis(250), "{took:?}");
}

#[test]
fn prediction_lines_warn_above_a_quarter_of_dt() {
    use ferrofire::bench::prediction_lines;
    let l = prediction_lines(7.0, 0.04, false);
    assert_eq!(l, ["Info: predicted worst tick 7.0 ms (18% of dt 0.04)"]);
    // exactly 25% is not above it
    let l = prediction_lines(10.0, 0.04, false);
    assert_eq!(l, ["Info: predicted worst tick 10.0 ms (25% of dt 0.04)"]);
    let l = prediction_lines(10.04, 0.04, false);
    assert_eq!(l.len(), 2);
    assert_eq!(l[0], "Info: predicted worst tick 10.0 ms (25% of dt 0.04)");
    assert_eq!(
        l[1],
        "Warn: predicted worst tick 10.0 ms is above 25% of dt 0.04; run ferrofire bench"
    );
    // with controls the limit is 30%
    assert_eq!(prediction_lines(12.0, 0.04, true).len(), 1);
    assert_eq!(
        prediction_lines(12.04, 0.04, true)[1],
        "Warn: predicted worst tick 12.0 ms is above 30% of dt 0.04; run ferrofire bench"
    );
}

#[test]
fn a_report_with_controls_has_a_longer_p99_limit_and_the_same_max() {
    let with = |max, p99| Report {
        controls: true,
        ..report(100.0, "steady", max, p99, 0)
    };
    assert!(passes(&with(49.0, 29.0)));
    assert!(!passes(&with(49.0, 30.0)));
    assert!(!passes(&with(50.0, 29.0)));
    assert!(!passes(&report(100.0, "steady", 49.0, 29.0, 0)));
    assert!(table(&with(49.0, 29.0)).contains("p99 < 30% of dt"));
    assert!(table(&report(100.0, "steady", 49.0, 29.0, 0)).contains("p99 < 25% of dt"));
    // a report from before the field has no controls
    let mut old = serde_json::to_value(with(49.0, 29.0)).unwrap();
    old.as_object_mut().unwrap().remove("controls");
    assert!(!serde_json::from_value::<Report>(old).unwrap().controls);
}

#[test]
fn a_model_with_no_feeder_predicts_nothing() {
    let yaml = std::fs::read_to_string(IEEE9).unwrap();
    assert_eq!(
        ferrofire::bench::predict(&yaml, None, 0.1).unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn bench_a_feeder_reports_iterations_and_a_spread_publish() {
    let fx = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/feeder/ieee13.feeder.json"
    );
    let every = tmp(
        "f13",
        &format!("version: 1\ndt: 0.05\npower:\n  feeder: {fx}\n"),
    );
    let spread = tmp(
        "f13s",
        &format!("version: 1\ndt: 0.05\npublish_full_rate: 0.5\npower:\n  feeder: {fx}\n"),
    );
    let (a, b) = (
        bench(&args(&every, 1.0)).unwrap(),
        bench(&args(&spread, 1.0)).unwrap(),
    );
    let n = a.max_iterations.unwrap();
    assert!((1..=20).contains(&n), "{n}");
    assert_eq!(
        names(&a),
        ["cold", "steady", "toggle", "step", "swing", "loads"]
    );
    // a tenth of the tags per publish: about a tenth of the bytes
    let (x, y) = (
        class(&a, "steady").bytes_per_publish,
        class(&b, "steady").bytes_per_publish,
    );
    assert!(y > x / 12.0 && y < x / 8.0, "{x} against {y}");
}
