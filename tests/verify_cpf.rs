//! PV and QV curves (`cpf::pv_curve`, `cpf::qv_curve`) against MATPOWER 8.1 `runcpf` (legacy core) and a MATPOWER power
//! flow sweep, run in GNU Octave by `make golden-cpf-committed` (tests/golden/gen_cpf.m) on case9 to case300 (case9 and
//! case14 committed, the others from `make golden`). A missing golden is a failure, not a skip.
use ferrofire::power::case::*;
use ferrofire::power::cpf::*;
use ferrofire::power::pf::{runpf, Opts};
use serde_json::Value;
use std::path::PathBuf;

const CASES: [&str; 6] = ["case9", "case14", "case30", "case57", "case118", "case300"];
/// PV points: MATPOWER and this port take the same steps, so each `lam` and `vm` must agree to the corrector tolerance
/// (measured 1.5e-13, case300).
const PV_GATE: f64 = 1e-6;
/// QV q_mvar, MVAr: 10x the largest difference measured over case9 and case14; the four larger cases stay under it
/// (measured 4.0e-12, case30).
const QV_GATE: f64 = 2.7e-11; // measured 2.67e-12 (case9)

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed")
}
fn golden(c: &str) -> Value {
    let p = dir().join(format!("cpf_{c}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run `make golden-cpf-committed`)", p.display())),
    )
    .unwrap()
}
fn case_of(c: &str) -> Case {
    // case9 and case14 are committed, `make golden` copies the others from PYPOWER
    let d = match c {
        "case9" | "case14" => dir(),
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/golden"),
    };
    load_file(&d.join(format!("{c}.py"))).unwrap()
}
fn nums(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}
fn worst(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}
/// The case with every load and every generator output times `f`.
fn scaled(c: &str, f: f64) -> Case {
    let mut case = case_of(c);
    case.bus.iter_mut().for_each(|b| {
        b[PD] *= f;
        b[QD] *= f;
    });
    case.gen.iter_mut().for_each(|g| g[PG] *= f);
    case
}

#[test]
fn base_matches_matpower() {
    for c in CASES {
        let pv = pv_curve(&case_of(c)).unwrap();
        let d = worst(&pv.vm[0], &nums(&golden(c)["base_vm"]));
        assert!(d <= 1e-8, "{c}: base Vm off by {d:e}");
    }
}

fn pv_matches(c: &str) {
    let g = golden(c);
    let pv = pv_curve(&case_of(c)).unwrap();
    let lam = nums(&g["pv"]["lam"]);
    assert_eq!(pv.lam.len(), lam.len(), "{c}: point count");
    let d = worst(&pv.lam, &lam);
    assert!(d <= PV_GATE, "{c}: lam off by {d:e}");
    // the larger cases keep the points `vm_points`, the small ones every point
    let rows = g["pv"]["vm"].as_array().unwrap();
    let at: Vec<usize> = match g["pv"].get("vm_points") {
        Some(v) => nums(v).iter().map(|&x| x as usize).collect(),
        None => (0..lam.len()).collect(),
    };
    assert_eq!(rows.len(), at.len(), "{c}: vm rows");
    assert_eq!(at.last(), Some(&(lam.len() - 1)), "{c}: the nose row");
    for (&i, row) in at.iter().zip(rows) {
        let d = worst(&pv.vm[i], &nums(row));
        assert!(d <= PV_GATE, "{c}: vm at point {i} off by {d:e}");
    }
    let max_lam = g["pv"]["max_lam"].as_f64().unwrap();
    assert!((pv.max_lam - max_lam).abs() <= PV_GATE, "{c}: max_lam");
    assert!(pv.nose && pv.stop.is_none(), "{c}: {:?}", pv.stop);
    let base = g["base_load_mw"].as_f64().unwrap();
    assert_eq!(pv.base_load_mw, base);
    assert_eq!(pv.margin_mw, pv.max_lam * base);
    let last = pv.lam.len() - 1;
    assert_eq!(pv.load_mw[last], base * (1.0 + pv.lam[last]));
}

#[test]
fn pv_matches_matpower_case9() {
    pv_matches("case9");
}

#[test]
fn pv_matches_matpower_case14() {
    pv_matches("case14");
}

#[test]
fn pv_matches_matpower_case30() {
    pv_matches("case30");
}

#[test]
fn pv_matches_matpower_case57() {
    pv_matches("case57");
}

#[test]
fn pv_matches_matpower_case118() {
    pv_matches("case118");
}

#[test]
fn pv_matches_matpower_case300() {
    pv_matches("case300");
}

fn qv_matches(c: &str) -> f64 {
    let g = &golden(c)["qv"];
    let bus = format!("bus-{}", g["bus"].as_i64().unwrap());
    let qv = qv_curve(&case_of(c), &bus).unwrap();
    assert_eq!(qv.bus, bus);
    assert!((qv.v0 - g["v0"].as_f64().unwrap()).abs() <= 1e-8);
    // both sides solve every grid point from 0.5 to 1.2 pu, plus the base voltage
    assert!(worst(&qv.v, &nums(&g["v"])) <= 1e-8, "{c}: v");
    assert_eq!((qv.v[0], qv.v[qv.v.len() - 1]), (QV_VMIN, QV_VMAX));
    assert_eq!(qv.stop, None);
    let lo = (0..qv.v.len())
        .min_by(|&a, &b| qv.q_mvar[a].total_cmp(&qv.q_mvar[b]))
        .unwrap();
    assert_eq!((qv.q_min_mvar, qv.v_at_q_min), (qv.q_mvar[lo], qv.v[lo]));
    // the Q minimum is inside the sweep, or at its lowest voltage and not found (case30, case118, case300)
    assert_eq!(qv.min_found, lo > 0, "{c}");
    assert_eq!(lo > 0, matches!(c, "case9" | "case14" | "case57"), "{c}");
    worst(&qv.q_mvar, &nums(&g["q_mvar"]))
}

#[test]
fn qv_matches_matpower_case9() {
    let d = qv_matches("case9");
    assert!(d <= QV_GATE, "case9: q_mvar off by {d:e}");
}

#[test]
fn qv_matches_matpower_case14() {
    let d = qv_matches("case14");
    assert!(d <= QV_GATE, "case14: q_mvar off by {d:e}");
}

#[test]
fn qv_matches_matpower_case30() {
    let d = qv_matches("case30");
    assert!(d <= QV_GATE, "case30: q_mvar off by {d:e}");
}

#[test]
fn qv_matches_matpower_case57() {
    let d = qv_matches("case57");
    assert!(d <= QV_GATE, "case57: q_mvar off by {d:e}");
}

#[test]
fn qv_matches_matpower_case118() {
    let d = qv_matches("case118");
    assert!(d <= QV_GATE, "case118: q_mvar off by {d:e}");
}

#[test]
fn qv_matches_matpower_case300() {
    let d = qv_matches("case300");
    assert!(d <= QV_GATE, "case300: q_mvar off by {d:e}");
}

#[test]
fn the_goldens_come_from_the_legacy_core() {
    for c in CASES {
        let g = golden(c);
        assert_eq!(g["core"], "legacy", "{c}");
        assert_eq!(
            g["tool"], "MATPOWER 1a828c7af590714499284e36ee9c81273388c594",
            "{c}"
        );
        assert_eq!(g["octave"], "9.4.0", "{c}");
        assert_eq!(
            g["image"],
            "debian:trixie@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2",
            "{c}"
        );
    }
}

/// The committed case9 reaches its nose at 2.485 times its base load (MATPOWER max_lam 1.485 at GROWTH 2).
#[test]
fn a_base_near_the_nose_still_finds_it() {
    let pv = pv_curve(&scaled("case9", 2.4)).unwrap();
    assert!(pv.nose, "{:?}", pv.stop);
    assert!(pv.max_lam > 0.0 && pv.max_lam < 0.05, "{}", pv.max_lam);
    assert!(pv.lam.len() < 10, "{} points", pv.lam.len());
}

#[test]
fn a_base_past_the_nose_is_an_error() {
    let e = pv_curve(&scaled("case9", 4.0)).unwrap_err();
    assert_eq!(e, "PV curve: the base case does not converge");
    let e = qv_curve(&scaled("case9", 4.0), "bus-5").unwrap_err();
    assert_eq!(e, "QV curve: the base case does not converge");
}

#[test]
fn pv_does_not_depend_on_the_start() {
    for c in CASES {
        let mut flat = case_of(c);
        flat.bus.iter_mut().for_each(|b| {
            b[VM] = 1.0;
            b[VA] = 0.0;
        });
        let solved = runpf(&case_of(c), &Opts::default()).unwrap();
        assert!(solved.success);
        let (a, b) = (pv_curve(&flat).unwrap(), pv_curve(&solved.case).unwrap());
        assert!((a.max_lam - b.max_lam).abs() <= 1e-9, "{c}");
    }
}

#[test]
fn a_cut_off_bus_is_unreached() {
    let mut case = case_of("case9");
    for b in case.branch.iter_mut() {
        if b[F_BUS] == 5.0 || b[T_BUS] == 5.0 {
            b[BR_STATUS] = 0.0;
        }
    }
    let pv = pv_curve(&case).unwrap();
    assert_eq!(pv.unreached, vec!["bus-5".to_string()]);
    assert_eq!(pv.buses.len(), 8);
    assert!(pv.buses.iter().all(|b| b.name != "bus-5"));
    assert!(pv.vm.iter().all(|row| row.len() == 8));
    // the island load is what is left: 315 - 90 MW
    assert_eq!(pv.base_load_mw, 225.0);
    let e = qv_curve(&case, "bus-5").unwrap_err();
    assert_eq!(e, "QV curve: bus-5 is not connected to a reference bus");
}

#[test]
fn the_bus_list_marks_the_load_buses() {
    let pv = pv_curve(&case_of("case9")).unwrap();
    let load: Vec<bool> = pv.buses.iter().map(|b| b.load_bus).collect();
    assert_eq!(
        load,
        [false, false, false, true, true, true, true, true, true]
    );
    assert_eq!(pv.buses[4].name, "bus-5");
    // the lowest Vm at the nose among the load buses
    let last = pv.vm.last().unwrap();
    let low = (3..9).min_by(|&a, &b| last[a].total_cmp(&last[b])).unwrap();
    assert_eq!(pv.weakest, Some(format!("bus-{}", low + 1)));
}

#[test]
fn the_weakest_bus_needs_a_load_bus() {
    let mut case = case_of("case9");
    let mut gen = case.gen[1];
    gen[PG] = 0.0;
    for b in 4..=9 {
        gen[GEN_BUS] = b as f64;
        case.gen.push(gen);
    }
    let pv = pv_curve(&case).unwrap();
    assert!(pv.nose && pv.buses.iter().all(|b| !b.load_bus));
    assert_eq!(pv.weakest, None);
}

/// case9 at 2.3 times its base: below 0.55 pu at bus 5 (0.64 pu at bus 7) the rest of the grid cannot carry its load.
#[test]
fn the_qv_down_sweep_stops_where_the_flow_fails() {
    let qv = qv_curve(&scaled("case9", 2.3), "bus-5").unwrap();
    let want = "The power flow did not converge below 0.55 pu.";
    assert_eq!(qv.stop.as_deref(), Some(want));
    assert_eq!((qv.v[0], qv.v.len()), (0.55, 67));
    assert!(qv.min_found);
    let qv = qv_curve(&scaled("case9", 2.3), "bus-7").unwrap();
    assert_eq!(qv.v[0], 0.64);
    assert!(!qv.min_found && qv.v_at_q_min == 0.64);
}

/// A bus 10 with no load on a line with no charging from bus 2 (VG 1.0): its base voltage is 1.0 pu within the Newton
/// tolerance, so the grid point 1.00 is skipped and the base voltage takes its place.
#[test]
fn qv_skips_the_grid_point_at_the_base_voltage() {
    let mut case = case_of("case9");
    let mut bus = case.bus[3];
    (bus[BUS_I], bus[PD], bus[QD]) = (10.0, 0.0, 0.0);
    case.bus.push(bus);
    let mut br = case.branch[0];
    (br[F_BUS], br[T_BUS], br[BR_R], br[BR_X], br[BR_B]) = (2.0, 10.0, 0.0, 0.05, 0.0);
    case.branch.push(br);
    let qv = qv_curve(&case, "bus-10").unwrap();
    assert!((qv.v0 - 1.0).abs() < 1e-6 && qv.v0 != 1.0, "{}", qv.v0);
    assert_eq!(qv.v.len(), 71);
    assert!(qv.v.contains(&qv.v0) && !qv.v.contains(&1.0));
}

#[test]
fn qv_refuses_a_generator_bus() {
    let e = qv_curve(&case_of("case9"), "bus-1").unwrap_err();
    assert_eq!(
        e,
        "QV curve needs a load bus. bus-1 has a generator in service."
    );
}

#[test]
fn qv_refuses_an_unknown_bus() {
    let e = qv_curve(&case_of("case9"), "bus-99").unwrap_err();
    assert_eq!(e, "QV curve: no bus bus-99");
}

#[test]
fn both_need_a_reference_generator() {
    let mut case = case_of("case9");
    case.gen[0][GEN_STATUS] = 0.0;
    let e = pv_curve(&case).unwrap_err();
    assert_eq!(
        e,
        "PV curve needs a reference bus with a generator in service"
    );
    let e = qv_curve(&case, "bus-5").unwrap_err();
    assert_eq!(
        e,
        "QV curve needs a reference bus with a generator in service"
    );
}

#[test]
fn pv_without_growth_is_an_error() {
    let e = pv_curve(&scaled("case9", 0.0)).unwrap_err();
    assert_eq!(e, "PV curve needs load or generation to grow on the island");
}

#[test]
fn pv_without_load_is_an_error() {
    let mut case = case_of("case9");
    case.bus.iter_mut().for_each(|b| b[PD] = 0.0);
    let e = pv_curve(&case).unwrap_err();
    assert_eq!(e, "PV curve needs load on the island");
}

fn finite(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::Array(a) => a.iter().all(finite),
        Value::Object(o) => o
            .iter()
            .all(|(k, x)| finite(x) || (k == "stop" || k == "weakest") && x.is_null()),
        _ => true,
    }
}

#[test]
fn the_report_is_finite() {
    let case = case_of("case14");
    let pv = serde_json::to_value(pv_curve(&case).unwrap()).unwrap();
    let qv = serde_json::to_value(qv_curve(&case, "bus-14").unwrap()).unwrap();
    assert!(finite(&pv) && finite(&qv));
    assert!(!finite(&serde_json::json!({"x": f64::NAN})));
}
