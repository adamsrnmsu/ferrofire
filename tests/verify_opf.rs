//! DC OPF (`opf::dc_opf`) against MATPOWER 8.1 `rundcopf` (legacy core, MIPS), run in GNU Octave by
//! `make golden-opf-committed` (tests/golden/gen_opf.m) on the committed case9 and case14, a congested case9 and case9
//! with an angle limit, and on case30 to case300 as PYPOWER ships them (from `make golden`). A missing golden is a failure,
//! not a skip.
use ferrofire::power::case::*;
use ferrofire::power::opf::*;
use ferrofire::power::pf::{runpf, Opts as PfOpts};
use serde_json::Value;
use std::path::PathBuf;

const GOLDENS: [&str; 8] = [
    "case9",
    "case14",
    "case9_congested",
    "case9_angle",
    "case30",
    "case57",
    "case118",
    "case300",
];
/// Pg and Pf, MW: 10x the largest difference measured over the four goldens.
const PG_GATE: f64 = 1.2e-12; // measured 1.14e-13 (case14)
/// Va, degrees: 10x the largest difference measured over the four goldens.
const VA_GATE: f64 = 8.9e-14; // measured 8.88e-15 (case14)
/// LMP and every mu, $/MWh: 10x the largest difference measured over the four goldens.
const PRICE_GATE: f64 = 8.6e-13; // measured 8.53e-14 (case9_angle)
/// Pg at a binding limit, MW: MIPS stops inside a bound by its complementarity gap (measured 1.87e-9).
const AT_LIMIT: f64 = 1e-6;
const ISLAND: &str = "OPF needs a reference bus with a generator in service";
const DEGREE: &str = "OPF supports polynomial costs of degree 2 or less.";
/// The cases with gates of their own: more variables, so more rounding than on case9 and case14.
const BIG: [&str; 4] = ["case30", "case57", "case118", "case300"];
/// DC gates on [`BIG`] (Pg and Pf, Va, prices): 10x the largest difference measured over the four.
const BIG_GATES: [f64; 3] = [2.5e-9, 2.8e-10, 1.4e-11]; // measured 2.48e-10, 2.76e-11 (case300), 1.40e-12 (case300)

/// A binding list in the golden order. Multipliers equal to 1e-6 go by name: case118 holds 35 generators at PMIN with one
/// cost, so their multipliers differ only by rounding and their order says nothing.
fn tied(mut v: Vec<(String, Limit, f64)>) -> Vec<(String, Limit, f64)> {
    let key = |mu: f64| (mu * 1e6).round();
    v.sort_by(|a, b| key(b.2).total_cmp(&key(a.2)).then(a.0.cmp(&b.0)));
    v
}
/// The binding list of a result, largest first as it comes, then as [`tied`].
fn result_binding(r: &OpfResult) -> Vec<(String, Limit, f64)> {
    assert!(r.binding.windows(2).all(|w| w[0].mu >= w[1].mu));
    tied(
        r.binding
            .iter()
            .map(|b| (b.name.clone(), b.limit, b.mu))
            .collect(),
    )
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed")
}
fn golden(c: &str) -> Value {
    let p = dir().join(format!("opf_{c}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run `make golden-opf-committed`)", p.display())),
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
/// The case of a golden with its `edit` applied.
fn edited(c: &str) -> Case {
    let g = golden(c);
    let mut case = case_of(c.split('_').next().unwrap());
    let e = &g["edit"];
    if let Some(k) = e["branch"].as_u64() {
        let b = &mut case.branch[k as usize - 1];
        for (key, col) in [("rate_a", RATE_A), ("angmin", ANGMIN), ("angmax", ANGMAX)] {
            if let Some(v) = e[key].as_f64() {
                b[col] = v;
            }
        }
    }
    case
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
fn devs(n: usize, p: &str) -> Vec<String> {
    (0..n).map(|r| format!("{p}{r}")).collect()
}
fn run(case: &Case) -> Result<OpfResult, String> {
    dc_opf(
        case,
        &devs(case.gen.len(), "g"),
        &devs(case.branch.len(), "b"),
    )
}
fn ok(case: &Case) -> OpfResult {
    run(case).unwrap()
}
fn gen<'a>(r: &'a OpfResult, name: &str) -> &'a OpfGen {
    r.gens.iter().find(|g| g.name == name).unwrap()
}
fn binds(r: &OpfResult, name: &str, limits: &[Limit]) -> bool {
    r.binding
        .iter()
        .any(|b| b.name == name && limits.contains(&b.limit))
}
fn load(case: &Case) -> f64 {
    case.bus.iter().map(|b| b[PD]).sum()
}
fn total_pg(r: &OpfResult) -> f64 {
    r.gens.iter().map(|g| g.pg_mw).sum()
}

/// The binding list of the golden multipliers: above `PTOL`, largest first, then by name.
fn golden_binding(g: &Value) -> Vec<(String, Limit, f64)> {
    let mut out = vec![];
    let mut add = |p: &str, part: &Value, keys: &[(&str, Limit)]| {
        for (key, limit) in keys {
            for (r, mu) in nums(&part[key]).into_iter().enumerate() {
                if mu > PTOL {
                    out.push((format!("{p}{r}"), *limit, mu));
                }
            }
        }
    };
    add(
        "g",
        &g["gen"],
        &[("mu_pmin", Limit::Pmin), ("mu_pmax", Limit::Pmax)],
    );
    add(
        "b",
        &g["branch"],
        &[
            ("mu_sf", Limit::FlowFrom),
            ("mu_st", Limit::FlowTo),
            ("mu_angmin", Limit::AngMin),
            ("mu_angmax", Limit::AngMax),
        ],
    );
    tied(out)
}

/// Iterations, cost, the binding list and every value against the golden.
fn matches(c: &str) {
    let [pg_gate, va_gate, price_gate] = if BIG.contains(&c) {
        BIG_GATES
    } else {
        [PG_GATE, VA_GATE, PRICE_GATE]
    };
    let g = golden(c);
    let r = ok(&edited(c));
    assert!(r.converged);
    assert_eq!(
        r.iterations as u64,
        g["iterations"].as_u64().unwrap(),
        "{c}"
    );
    let f = g["f"].as_f64().unwrap();
    assert!(
        (r.cost - f).abs() <= 1e-9 * f.abs(),
        "{c}: {} vs {f}",
        r.cost
    );
    let bus = |k: fn(&OpfBus) -> f64| r.buses.iter().map(k).collect::<Vec<_>>();
    let gens = |k: fn(&OpfGen) -> f64| r.gens.iter().map(k).collect::<Vec<_>>();
    let brs = |k: fn(&OpfBranch) -> f64| r.branches.iter().map(k).collect::<Vec<_>>();
    let (gb, gg, gr) = (&g["bus"], &g["gen"], &g["branch"]);
    let pg =
        worst(&gens(|x| x.pg_mw), &nums(&gg["pg"])).max(worst(&brs(|x| x.pf_mw), &nums(&gr["pf"])));
    let va = worst(&bus(|x| x.va_deg), &nums(&gb["va"]));
    let price = [
        worst(&bus(|x| x.lmp), &nums(&gb["lam_p"])),
        worst(&gens(|x| x.mu_pmin), &nums(&gg["mu_pmin"])),
        worst(&gens(|x| x.mu_pmax), &nums(&gg["mu_pmax"])),
        worst(&brs(|x| x.mu_sf), &nums(&gr["mu_sf"])),
        worst(&brs(|x| x.mu_st), &nums(&gr["mu_st"])),
        worst(&brs(|x| x.mu_angmin), &nums(&gr["mu_angmin"])),
        worst(&brs(|x| x.mu_angmax), &nums(&gr["mu_angmax"])),
    ]
    .into_iter()
    .fold(0.0, f64::max);
    let (want, got) = (golden_binding(&g), result_binding(&r));
    let names = |v: &[(String, Limit, f64)]| -> Vec<(String, Limit)> {
        v.iter().map(|w| (w.0.clone(), w.1)).collect()
    };
    assert_eq!(names(&got), names(&want), "{c}");
    for (b, w) in got.iter().zip(&want) {
        assert!((b.2 - w.2).abs() <= price_gate, "{c}: {}", b.0);
    }
    assert!(
        pg <= pg_gate && va <= va_gate && price <= price_gate,
        "{c}: {pg:e} {va:e} {price:e}"
    );
}

#[test]
fn opf_matches_matpower_case9() {
    matches("case9");
}

#[test]
fn opf_matches_matpower_case14() {
    matches("case14");
}

#[test]
fn opf_matches_matpower_case9_congested() {
    matches("case9_congested");
}

#[test]
fn opf_matches_matpower_case9_angle() {
    matches("case9_angle");
}

#[test]
fn opf_matches_matpower_case30() {
    matches("case30");
}

#[test]
fn opf_matches_matpower_case57() {
    matches("case57");
}

#[test]
fn opf_matches_matpower_case118() {
    matches("case118");
}

#[test]
fn opf_matches_matpower_case300() {
    matches("case300");
}

#[test]
fn the_goldens_come_from_the_legacy_core() {
    for c in GOLDENS {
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

fn edited_branch(c: &str) -> String {
    format!("b{}", golden(c)["edit"]["branch"].as_u64().unwrap() - 1)
}

#[test]
fn the_congested_case_separates_prices() {
    let r = ok(&edited("case9_congested"));
    let lmp: Vec<f64> = r.buses.iter().map(|b| b.lmp).collect();
    let spread =
        lmp.iter().fold(f64::MIN, |a, &b| a.max(b)) - lmp.iter().fold(f64::MAX, |a, &b| a.min(b));
    assert!(spread > 1.0, "{lmp:?}");
    let b = edited_branch("case9_congested");
    assert!(
        binds(&r, &b, &[Limit::FlowFrom, Limit::FlowTo]),
        "{:?}",
        r.binding
    );
}

#[test]
fn the_angle_case_binds_its_limit() {
    let r = ok(&edited("case9_angle"));
    let b = edited_branch("case9_angle");
    assert!(
        binds(&r, &b, &[Limit::AngMin, Limit::AngMax]),
        "{:?}",
        r.binding
    );
}

#[test]
fn a_generator_at_pmax_binds() {
    let cap = 0.8 * nums(&golden("case9")["gen"]["pg"])[1];
    let mut case = case_of("case9");
    case.gen[1][PMAX] = cap;
    let r = ok(&case);
    let d = (gen(&r, "g1").pg_mw - cap).abs();
    assert!(d <= AT_LIMIT, "{d:e}");
    assert_eq!(gen(&r, "g1").pmax_mw, cap);
    assert!(binds(&r, "g1", &[Limit::Pmax]), "{:?}", r.binding);
}

#[test]
fn a_fixed_generator_is_held() {
    let mut case = case_of("case9");
    case.gen[1][PMIN] = 100.0;
    case.gen[1][PMAX] = 100.0;
    let r = ok(&case);
    assert!((gen(&r, "g1").pg_mw - 100.0).abs() <= PG_GATE);
    assert!((total_pg(&r) - load(&case)).abs() <= 1e-6);
}

#[test]
fn gencost_follows_the_generator_sort() {
    let base = case_of("case9");
    let mut case = base.clone();
    case.gen.swap(0, 2);
    case.gencost.swap(0, 2);
    let (a, b) = (ok(&base), ok(&case));
    assert_eq!(a.cost, b.cost);
    for (x, y) in [("g0", "g2"), ("g1", "g1"), ("g2", "g0")] {
        assert_eq!(gen(&a, x).pg_mw, gen(&b, y).pg_mw, "{x}");
        assert_eq!(gen(&a, x).bus, gen(&b, y).bus, "{x}");
    }
    assert_eq!(b.gens[0].name, "g0", "case row order");
}

#[test]
fn rejects_piecewise_linear_costs() {
    let mut case = case_of("case9");
    case.gencost[1] = vec![1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 300.0, 6000.0];
    assert_eq!(run(&case).unwrap_err(), DEGREE);
}

#[test]
fn rejects_cubic_costs() {
    let mut case = case_of("case9");
    case.gencost[1] = vec![2.0, 0.0, 0.0, 4.0, 0.01, 0.085, 1.2, 600.0];
    assert_eq!(run(&case).unwrap_err(), DEGREE);
}

#[test]
fn accepts_a_cubic_with_a_zero_lead() {
    let base = case_of("case9");
    let mut case = base.clone();
    case.gencost[1] = vec![2.0, 0.0, 0.0, 4.0, 0.0, 0.085, 1.2, 600.0];
    let (a, b) = (ok(&base), ok(&case));
    assert_eq!(a.cost, b.cost);
    assert_eq!(a.gens, b.gens);
}

#[test]
fn a_generator_without_a_cost_is_an_error() {
    let mut case = case_of("case9");
    case.gencost.truncate(2);
    let e = run(&case).unwrap_err();
    assert_eq!(
        e,
        "OPF needs a cost for every generator in service. g2 has none."
    );
    case.gencost.push(vec![]);
    assert_eq!(run(&case).unwrap_err(), e);
    // NCOST 3 with two coefficients
    case.gencost[2] = vec![2.0, 0.0, 0.0, 3.0, 0.1, 1.0];
    assert_eq!(run(&case).unwrap_err(), e);
}

#[test]
fn a_cut_off_bus_is_unreached() {
    let mut case = case_of("case9");
    for b in case.branch.iter_mut() {
        if b[F_BUS] == 5.0 || b[T_BUS] == 5.0 {
            b[BR_STATUS] = 0.0;
        }
    }
    let r = ok(&case);
    assert_eq!(r.unreached, vec!["bus-5".to_string()]);
    assert!(r.buses.iter().all(|b| b.name != "bus-5"));
    assert_eq!(r.branches.len(), 7);
    assert!((total_pg(&r) - 225.0).abs() <= 1e-6, "{}", total_pg(&r));
}

/// With no binding limit, the LMP at every bus is the marginal cost `2 c2 Pg + c1` of every generator, here below 0.
#[test]
fn prices_follow_the_marginal_cost() {
    let mut case = case_of("case9");
    case.gencost.iter_mut().for_each(|c| c[COST + 1] -= 100.0);
    let r = ok(&case);
    assert!(r.binding.is_empty(), "{:?}", r.binding);
    for (g, c) in r.gens.iter().zip(&case.gencost) {
        let mc = 2.0 * c[COST] * g.pg_mw + c[COST + 1];
        assert!(mc < 0.0, "{mc}");
        assert!(
            r.buses.iter().all(|b| (b.lmp - mc).abs() < 1e-6),
            "{mc} {:?}",
            r.buses
        );
    }
}

/// A phase shifter and a bus shunt: at every bus the generation less the load and the shunt is the flow out, and a
/// binding flow is at its limit.
#[test]
fn a_phase_shifter_keeps_the_balance() {
    let mut case = edited("case9_congested");
    case.branch[2][SHIFT] = 5.0;
    case.bus[4][GS] = 10.0;
    let r = ok(&case);
    for (b, row) in r.buses.iter().zip(&case.bus) {
        let pg: f64 = r
            .gens
            .iter()
            .filter(|g| g.bus == b.name)
            .map(|g| g.pg_mw)
            .sum();
        let out: f64 = (r.branches.iter().zip(&case.branch))
            .map(|(x, br)| {
                x.pf_mw
                    * ((br[F_BUS] == row[BUS_I]) as i32 - (br[T_BUS] == row[BUS_I]) as i32) as f64
            })
            .sum();
        assert!((pg - row[PD] - row[GS] - out).abs() < 1e-6, "{}", b.name);
    }
    let flow: Vec<&Binding> = r
        .binding
        .iter()
        .filter(|b| b.name.starts_with('b'))
        .collect();
    assert!(!flow.is_empty(), "{:?}", r.binding);
    for b in flow {
        let x = r.branches.iter().find(|x| x.name == b.name).unwrap();
        let sign = if b.limit == Limit::FlowFrom {
            1.0
        } else {
            -1.0
        };
        assert!(
            (x.pf_mw - sign * x.rate_a_mw.unwrap()).abs() < AT_LIMIT,
            "{x:?}"
        );
    }
}

/// A branch with no reactance (an infinite susceptance): an OPF error, not a panic.
#[test]
fn a_branch_without_reactance_is_an_error() {
    let mut case = case_of("case9");
    case.branch[3][BR_X] = 0.0;
    let e = run(&case).unwrap_err();
    assert!(e.starts_with("OPF stopped after"), "{e}");
}

/// Review Focus 1.
#[test]
fn more_load_than_generation_is_an_error() {
    let mut case = case_of("case9");
    let cap: f64 = case.gen.iter().map(|g| g[PMAX]).sum();
    let f = 1.1 * cap / load(&case);
    case.bus.iter_mut().for_each(|b| b[PD] *= f);
    let e = run(&case).unwrap_err();
    assert!(
        e.ends_with("Make sure that the generators can meet the load inside their limits."),
        "{e}"
    );
}

/// Review Focus 2.
#[test]
fn every_generator_fixed_is_an_error() {
    let pg = nums(&golden("case9")["gen"]["pg"]);
    let mut case = case_of("case9");
    for (g, p) in case.gen.iter_mut().zip(pg) {
        g[PMIN] = p;
        g[PMAX] = p;
    }
    let want = "OPF needs a generator in service with PMIN below PMAX.";
    assert_eq!(run(&case).unwrap_err(), want);
    // one rounding step apart is fixed too, as the solver sees it per unit
    case.gen
        .iter_mut()
        .for_each(|g| g[PMAX] = g[PMIN].next_up());
    assert_eq!(run(&case).unwrap_err(), want);
    // MATPOWER solves it
    let mips = std::fs::read_to_string(dir().join("opf_mips.json")).unwrap();
    let mips: Value = serde_json::from_str(&mips).unwrap();
    assert_eq!(mips["case9_fixed"]["success"], 1);
}

#[test]
fn an_inline_generator_without_pmax_is_an_error() {
    let y = "buses: [{id: 1, type: slack}, {id: 2, type: pq, pd: 10}]\nbranches: [{from: 1, to: 2, r: 0, x: 0.05}]\ngens: [{bus: 1, cost: [1, 0]}]\n";
    let case = |y: &str| {
        serde_saphyr::from_str::<Inline>(y)
            .unwrap()
            .to_case()
            .unwrap()
    };
    assert_eq!(
        run(&case(y)).unwrap_err(),
        "OPF needs PMAX for every generator in service. g0 has none."
    );
    let r = ok(&case(&y.replace("cost:", "pmax: 50, cost:")));
    assert!((r.gens[0].pg_mw - 10.0).abs() < 1e-6);
}

/// Review Focus 3.
#[test]
fn zero_costs_give_zero_prices() {
    let mut case = case_of("case9");
    for c in case.gencost.iter_mut() {
        c[COST..].iter_mut().for_each(|v| *v = 0.0);
    }
    let r = ok(&case);
    assert_eq!(r.cost, 0.0);
    assert!(r.binding.is_empty(), "{:?}", r.binding);
    assert!(r.buses.iter().all(|b| b.lmp.abs() < PTOL));
    assert!(r
        .gens
        .iter()
        .all(|g| g.mu_pmin.abs() < PTOL && g.mu_pmax.abs() < PTOL));
    assert!(r
        .branches
        .iter()
        .all(|b| [b.mu_sf, b.mu_st, b.mu_angmin, b.mu_angmax]
            .iter()
            .all(|m| m.abs() < PTOL)));
    assert!(finite(&serde_json::to_value(&r).unwrap()));
}

/// Review Focus 4.
#[test]
fn rate_a_zero_means_no_limit() {
    let mut case = edited("case9_congested");
    let b = edited_branch("case9_congested");
    let k: usize = b[1..].parse().unwrap();
    case.branch[k][RATE_A] = 0.0;
    let r = ok(&case);
    let want = nums(&golden("case9")["gen"]["pg"]);
    let got: Vec<f64> = r.gens.iter().map(|g| g.pg_mw).collect();
    assert!(worst(&got, &want) <= 1e-3, "{got:?}");
    assert_eq!(r.branches[k].rate_a_mw, None);
    assert_eq!(
        r.branches[k - 1].rate_a_mw,
        Some(case.branch[k - 1][RATE_A])
    );
    assert!(
        r.binding.iter().all(|b| !b.name.starts_with('b')),
        "{:?}",
        r.binding
    );
}

/// Review Focus 5.
#[test]
fn a_reference_bus_without_a_generator_is_an_error() {
    let mut case = case_of("case9");
    case.gen[0][GEN_STATUS] = 0.0;
    assert_eq!(run(&case).unwrap_err(), ISLAND);
}

/// Review Focus 5.
#[test]
fn an_out_of_service_generator_is_left_out() {
    let mut case = case_of("case9");
    case.gen[2][GEN_STATUS] = 0.0;
    let r = ok(&case);
    let names: Vec<&str> = r.gens.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["g0", "g1"]);
    assert_eq!(r.gens[1].bus, "bus-2");
    assert!((total_pg(&r) - load(&case)).abs() <= 1e-6);
}

#[test]
fn an_infinite_generator_limit_is_an_error() {
    let mut case = case_of("case9");
    case.gen[1][PMAX] = f64::INFINITY;
    assert_eq!(
        run(&case).unwrap_err(),
        "OPF needs finite PMIN and PMAX for every generator in service. g1 has no finite PMAX."
    );
    case.gen[1][PMAX] = 300.0;
    case.gen[1][PMIN] = f64::NEG_INFINITY;
    assert_eq!(
        run(&case).unwrap_err(),
        "OPF needs finite PMIN and PMAX for every generator in service. g1 has no finite PMIN."
    );
}

fn finite(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::Array(a) => a.iter().all(finite),
        Value::Object(o) => o
            .iter()
            .all(|(k, x)| finite(x) || k == "rate_a_mw" && x.is_null()),
        _ => true,
    }
}

#[test]
fn the_report_is_finite() {
    let mut case = edited("case9_congested");
    case.branch[0][RATE_A] = 0.0;
    let v = serde_json::to_value(ok(&case)).unwrap();
    assert!(v["branches"][0]["rate_a_mw"].is_null());
    assert!(finite(&v));
    assert!(!finite(&serde_json::json!({"x": f64::NAN})));
}

#[test]
fn non_finite_costs_are_errors() {
    for (i, bad) in [(4, f64::INFINITY), (5, f64::NAN), (6, f64::NEG_INFINITY)] {
        let mut case = case_of("case9");
        case.gencost[1][i] = bad;
        assert_eq!(
            run(&case).unwrap_err(),
            "OPF needs finite cost coefficients. g1 has one that is not."
        );
    }
}

// ---- AC OPF against MATPOWER 8.1 `runopf` (MIPS, `opf.violation` default) --------------------------------------------

const AC_GOLDENS: [&str; 12] = [
    "case9",
    "case14",
    "case9_congested",
    "case9_voltage",
    "case9_angle",
    "case9_load",
    "case9_qmax",
    "case9_vmin",
    "case30",
    "case57",
    "case118",
    "case300",
];
/// MW, MVAr: 10x the largest difference measured over the eight goldens.
const AC_POWER: f64 = 6.1e-10; // measured 6.09e-11 (case9_congested)
/// Vm in p.u. and Va in degrees.
const AC_VOLT: f64 = 3.8e-11; // measured 3.78e-12 (case9_congested)
/// LMPs and mu of P, Q, flow and angle limits.
const AC_PRICE: f64 = 4.0e-10; // measured 4.04e-11 (case9_vmin)
/// mu of a voltage limit, $/h per p.u. (values in the thousands).
const AC_VMU: f64 = 6.3e-7; // measured 6.27e-8 (case9_vmin, mu near 1.3e5)
/// runpf stops at a mismatch of 1e-8 p.u., the OPF at a scaled 5e-6: 10x the largest difference between the two states
/// measured over the eight goldens, in p.u. and degrees, then MW and MVAr.
const PF_VOLT: f64 = 6.9e-5; // measured 6.81e-6 (case9_congested)
const PF_POWER: f64 = 1.6e-3; // measured 1.54e-4 (case9_congested)
/// AC gates on [`BIG`] (MW and MVAr, Vm and Va, prices): 10x the largest difference measured over the four. The voltage
/// `mu` stays under `AC_VMU`.
const AC_BIG: [f64; 3] = [3.4e-8, 5.2e-9, 5.6e-9]; // measured 3.41e-9, 5.21e-10, 5.56e-10 (case30)
const AC_TAIL: &str = "Make sure that the generators can meet the load inside the generator, voltage and branch limits.";

fn ac_golden(c: &str) -> Value {
    let p = dir().join(format!("acopf_{c}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run `make golden-opf-committed`)", p.display())),
    )
    .unwrap()
}

/// A dispatchable load of 40 MW at bus 5 and a cost for every Qg, as `gen_opf.m`.
fn with_load(mut case: Case) -> Case {
    let mut g = [0.0; 21];
    g[..10].copy_from_slice(&[5.0, 0.0, 0.0, 0.0, -20.0, 1.0, 100.0, 1.0, 0.0, -40.0]);
    case.gen.push(g);
    case.gencost.push(vec![2.0, 0.0, 0.0, 3.0, 0.0, 27.0, 0.0]);
    let q = vec![2.0, 0.0, 0.0, 3.0, 0.01, 0.5, 2.0];
    case.gencost.extend(vec![q; case.gen.len()]);
    case
}

/// The case of an AC golden with its `edit` applied.
fn ac_case(c: &str) -> Case {
    let g = ac_golden(c);
    let mut case = case_of(c.split('_').next().unwrap());
    let e = &g["edit"];
    if let Some(k) = e["branch"].as_u64() {
        let b = &mut case.branch[k as usize - 1];
        for (key, col) in [("rate_a", RATE_A), ("angmin", ANGMIN), ("angmax", ANGMAX)] {
            if let Some(v) = e[key].as_f64() {
                b[col] = v;
            }
        }
    }
    for (key, k, col) in [("qmax3", 2, QMAX), ("qmin2", 1, QMIN)] {
        if let Some(q) = e[key].as_f64() {
            case.gen[k][col] = q;
        }
    }
    if let Some(v) = e["vmin9"].as_f64() {
        case.bus[8][VMIN] = v;
    }
    if let Some(v) = e["vmax"].as_f64() {
        case.bus.iter_mut().for_each(|b| b[VMAX] = v);
    }
    if e["load_bus"].is_u64() {
        case = with_load(case);
    }
    case
}

fn ac_run(case: &Case) -> Result<OpfResult, String> {
    ac_opf(
        case,
        &devs(case.gen.len(), "g"),
        &devs(case.branch.len(), "b"),
    )
}

/// The binding list of the golden multipliers, buses named by number.
fn ac_golden_binding(g: &Value, case: &Case) -> Vec<(String, Limit, f64)> {
    let mut out = golden_binding(g);
    for (key, limit) in [("mu_qmin", Limit::Qmin), ("mu_qmax", Limit::Qmax)] {
        for (r, mu) in nums(&g["gen"][key]).into_iter().enumerate() {
            if mu > PTOL {
                out.push((format!("g{r}"), limit, mu));
            }
        }
    }
    for (key, limit) in [("mu_vmin", Limit::Vmin), ("mu_vmax", Limit::Vmax)] {
        for (r, mu) in nums(&g["bus"][key]).into_iter().enumerate() {
            if mu > PTOL {
                out.push((format!("bus-{}", case.bus[r][BUS_I] as i64), limit, mu));
            }
        }
    }
    tied(out)
}

/// Iterations, cost, the binding list and every value against the golden.
fn ac_matches(c: &str) {
    let [power_gate, volt_gate, price_gate] = if BIG.contains(&c) {
        AC_BIG
    } else {
        [AC_POWER, AC_VOLT, AC_PRICE]
    };
    let g = ac_golden(c);
    let case = ac_case(c);
    let r = ac_run(&case).unwrap();
    assert!(r.converged);
    assert_eq!(
        r.iterations as u64,
        g["iterations"].as_u64().unwrap(),
        "{c}"
    );
    let f = g["f"].as_f64().unwrap();
    assert!(
        (r.cost - f).abs() <= 1e-9 * f.abs(),
        "{c}: {} vs {f}",
        r.cost
    );
    let (gb, gg, gr) = (&g["bus"], &g["gen"], &g["branch"]);
    let bus = |k: fn(&OpfBus, &AcBus) -> f64, key: &str| {
        let got: Vec<f64> = r
            .buses
            .iter()
            .map(|b| k(b, b.ac.as_ref().unwrap()))
            .collect();
        worst(&got, &nums(&gb[key]))
    };
    let gens = |k: fn(&OpfGen, &AcGen) -> f64, key: &str| {
        let got: Vec<f64> = r
            .gens
            .iter()
            .map(|x| k(x, x.ac.as_ref().unwrap()))
            .collect();
        worst(&got, &nums(&gg[key]))
    };
    let brs = |k: fn(&OpfBranch, &AcBranch) -> f64, key: &str| {
        let got: Vec<f64> = r
            .branches
            .iter()
            .map(|x| k(x, x.ac.as_ref().unwrap()))
            .collect();
        worst(&got, &nums(&gr[key]))
    };
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let power = max(&[
        gens(|x, _| x.pg_mw, "pg"),
        gens(|_, a| a.qg_mvar, "qg"),
        brs(|x, _| x.pf_mw, "pf"),
        brs(|_, a| a.qf_mvar, "qf"),
        brs(|_, a| a.pt_mw, "pt"),
        brs(|_, a| a.qt_mvar, "qt"),
    ]);
    let volt = max(&[bus(|_, a| a.vm_pu, "vm"), bus(|x, _| x.va_deg, "va")]);
    let price = max(&[
        bus(|x, _| x.lmp, "lam_p"),
        bus(|_, a| a.lmp_q, "lam_q"),
        gens(|x, _| x.mu_pmin, "mu_pmin"),
        gens(|x, _| x.mu_pmax, "mu_pmax"),
        gens(|_, a| a.mu_qmin, "mu_qmin"),
        gens(|_, a| a.mu_qmax, "mu_qmax"),
        brs(|x, _| x.mu_sf, "mu_sf"),
        brs(|x, _| x.mu_st, "mu_st"),
        brs(|x, _| x.mu_angmin, "mu_angmin"),
        brs(|x, _| x.mu_angmax, "mu_angmax"),
    ]);
    let vmu = max(&[
        bus(|_, a| a.mu_vmin, "mu_vmin"),
        bus(|_, a| a.mu_vmax, "mu_vmax"),
    ]);
    let (want, got) = (ac_golden_binding(&g, &case), result_binding(&r));
    let names = |v: &[(String, Limit, f64)]| -> Vec<(String, Limit)> {
        v.iter().map(|w| (w.0.clone(), w.1)).collect()
    };
    assert_eq!(names(&got), names(&want), "{c}");
    for (b, w) in got.iter().zip(&want) {
        let gate = match b.1 {
            Limit::Vmin | Limit::Vmax => AC_VMU,
            _ => price_gate,
        };
        assert!((b.2 - w.2).abs() <= gate, "{c}: {}", b.0);
    }
    assert!(
        power <= power_gate && volt <= volt_gate && price <= price_gate && vmu <= AC_VMU,
        "{c}: {power:e} {volt:e} {price:e} {vmu:e}"
    );
}

#[test]
fn ac_opf_matches_matpower_case9() {
    ac_matches("case9");
}

#[test]
fn ac_opf_matches_matpower_case14() {
    ac_matches("case14");
}

#[test]
fn ac_opf_matches_matpower_case9_congested() {
    ac_matches("case9_congested");
}

#[test]
fn ac_opf_matches_matpower_case9_voltage() {
    ac_matches("case9_voltage");
}

#[test]
fn ac_opf_matches_matpower_case9_angle() {
    ac_matches("case9_angle");
}

#[test]
fn ac_opf_matches_matpower_case9_load() {
    ac_matches("case9_load");
}

#[test]
fn ac_opf_matches_matpower_case9_qmax() {
    ac_matches("case9_qmax");
}

/// A Qmin and a lower voltage limit that bind.
#[test]
fn ac_opf_matches_matpower_case9_vmin() {
    ac_matches("case9_vmin");
}

#[test]
fn ac_opf_matches_matpower_case30() {
    ac_matches("case30");
}

#[test]
fn ac_opf_matches_matpower_case57() {
    ac_matches("case57");
}

#[test]
fn ac_opf_matches_matpower_case118() {
    ac_matches("case118");
}

#[test]
fn ac_opf_matches_matpower_case300() {
    ac_matches("case300");
}

#[test]
fn the_ac_goldens_come_from_the_legacy_core() {
    for c in AC_GOLDENS {
        let g = ac_golden(c);
        assert_eq!(g["core"], "legacy", "{c}");
        assert_eq!(
            g["tool"], "MATPOWER 1a828c7af590714499284e36ee9c81273388c594",
            "{c}"
        );
        assert_eq!(g["success"], 1, "{c}");
    }
}

/// The power balance through the power flow: the OPF dispatch and voltage set points give the same state in runpf.
#[test]
fn runpf_of_the_ac_dispatch_gives_the_same_state() {
    for c in AC_GOLDENS {
        let mut case = ac_case(c);
        let r = ac_run(&case).unwrap();
        for (x, g) in r.gens.iter().zip(case.gen.iter_mut()) {
            let bus = r.buses.iter().find(|b| b.name == x.bus).unwrap();
            (g[PG], g[QG]) = (x.pg_mw, x.ac.as_ref().unwrap().qg_mvar);
            g[VG] = bus.ac.as_ref().unwrap().vm_pu;
        }
        // the load of case9_load sits on a PQ bus, so its Qg is an injection there
        let solved = runpf(&case, &PfOpts::default()).unwrap();
        assert!(solved.success, "{c}");
        for (b, row) in r.buses.iter().zip(&solved.case.bus) {
            let ac = b.ac.as_ref().unwrap();
            assert!((ac.vm_pu - row[VM]).abs() < PF_VOLT, "{c} {}", b.name);
            assert!((b.va_deg - row[VA]).abs() < PF_VOLT, "{c} {}", b.name);
        }
        for (x, g) in r.gens.iter().zip(&solved.case.gen) {
            let q = x.ac.as_ref().unwrap().qg_mvar;
            assert!((x.pg_mw - g[PG]).abs() < PF_POWER, "{c} {}", x.name);
            assert!((q - g[QG]).abs() < PF_POWER, "{c} {}", x.name);
        }
        for (x, br) in r.branches.iter().zip(&solved.case.branch) {
            let ac = x.ac.as_ref().unwrap();
            let got = [x.pf_mw, ac.qf_mvar, ac.pt_mw, ac.qt_mvar];
            let want = [br[PF], br[QF], br[PT], br[QT]];
            assert!(worst(&got, &want) < PF_POWER, "{c} {}", x.name);
        }
    }
}

#[test]
fn an_infeasible_ac_case_is_an_error() {
    let mut case = case_of("case9");
    let cap: f64 = case.gen.iter().map(|g| g[PMAX]).sum();
    let f = 1.1 * cap / load(&case);
    case.bus.iter_mut().for_each(|b| b[PD] *= f);
    let e = ac_run(&case).unwrap_err();
    assert!(e.starts_with("OPF "), "{e}");
    assert!(e.ends_with(AC_TAIL), "{e}");
}

#[test]
fn ac_refuses_what_it_does_not_cover() {
    let base = case_of("case9");
    let mut case = base.clone();
    case.gencost[1] = vec![1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 300.0, 6000.0];
    assert_eq!(ac_run(&case).unwrap_err(), DEGREE);
    // a cubic cost for Qg
    let mut case = with_load(base.clone());
    *case.gencost.last_mut().unwrap() = vec![2.0, 0.0, 0.0, 4.0, 1.0, 0.0, 0.0, 0.0];
    assert_eq!(ac_run(&case).unwrap_err(), DEGREE);
    // PC1, PC2 or both: MATPOWER also refuses equal nonzero ones (`must have Pc1 < Pc2`)
    for (pc1, pc2) in [(0.0, 300.0), (10.0, 0.0), (300.0, 300.0)] {
        let mut case = base.clone();
        (case.gen[1][10], case.gen[1][11]) = (pc1, pc2);
        assert_eq!(
            ac_run(&case).unwrap_err(),
            "OPF does not cover PQ capability curves. g1 has one."
        );
    }
    let mut case = base.clone();
    case.gen[0][GEN_STATUS] = 0.0;
    assert_eq!(ac_run(&case).unwrap_err(), ISLAND);
}

#[test]
fn a_dispatchable_load_needs_one_q_limit_and_its_power_factor() {
    let mut case = with_load(case_of("case9"));
    case.gen[3][QMAX] = 5.0;
    assert_eq!(
        ac_run(&case).unwrap_err(),
        "OPF needs QMIN or QMAX equal to 0 for a dispatchable load. g3 has neither."
    );
    case.gen[3][QMAX] = 0.0;
    case.gen[3][PG] = -20.0;
    assert_eq!(
        ac_run(&case).unwrap_err(),
        "OPF needs PG and QG of a dispatchable load at its power factor. g3 is not."
    );
    case.gen[3][QG] = -10.0;
    let r = ac_run(&case).unwrap();
    let held = |r: &OpfResult| {
        let g = &r.gens[3];
        g.ac.as_ref().unwrap().qg_mvar - g.pg_mw / 2.0
    };
    assert!(held(&r).abs() < 1e-6, "{}", held(&r));
    // a leading load: the limit is QMAX
    (case.gen[3][QMIN], case.gen[3][QMAX]) = (0.0, 20.0);
    case.gen[3][QG] = 10.0;
    let r = ac_run(&case).unwrap();
    let g = &r.gens[3];
    let q = g.ac.as_ref().unwrap().qg_mvar;
    assert!(
        g.pg_mw < -1.0 && (q + g.pg_mw / 2.0).abs() < 1e-6,
        "{q} {}",
        g.pg_mw
    );
    // with no Q limit, or with PMAX above 0, the unit has no power factor to keep
    (case.gen[3][QMIN], case.gen[3][QMAX]) = (-20.0, 5.0);
    case.gen[3][PMAX] = 1.0;
    assert!(ac_run(&case).is_ok());
    (case.gen[3][QMIN], case.gen[3][QMAX]) = (0.0, 0.0);
    case.gen[3][PMAX] = 0.0;
    (case.gen[3][PG], case.gen[3][QG]) = (-20.0, 7.0);
    assert!(ac_run(&case).is_ok());
}

/// The AC fields go out beside the DC ones, and the DC report has none of them.
#[test]
fn only_the_ac_report_has_the_ac_fields() {
    let mut case = case_of("case9");
    case.branch[0][RATE_A] = 0.0;
    let ac = serde_json::to_value(ac_run(&case).unwrap()).unwrap();
    let dc = serde_json::to_value(ok(&case)).unwrap();
    for (part, key) in [
        ("buses", "vm_pu"),
        ("gens", "qg_mvar"),
        ("branches", "qt_mvar"),
    ] {
        assert!(ac[part][0][key].is_number(), "{part}");
        assert!(dc[part][0].get(key).is_none(), "{part}");
    }
    assert!(ac["branches"][0]["rate_a_mw"].is_null());
    assert_eq!(ac["branches"][0]["mu_sf"], 0.0);
}

#[test]
fn a_rate_a_of_1e10_is_no_limit() {
    let mut case = case_of("case9");
    case.branch[0][RATE_A] = 1e10;
    assert_eq!(ok(&case).branches[0].rate_a_mw, None);
    assert_eq!(ac_run(&case).unwrap().branches[0].rate_a_mw, None);
}

/// The angle case with the limited branch written the other way round: the lower limit binds, with the same multiplier.
/// A loose limit on an earlier branch moves it off the first angle row.
#[test]
fn a_reversed_angle_limit_binds_its_lower_side() {
    let check = |g: Value, mut case: Case, run: fn(&Case) -> Result<OpfResult, String>| {
        let k = g["edit"]["branch"].as_u64().unwrap() as usize - 1;
        let want = nums(&g["branch"]["mu_angmax"])[k];
        let br = &mut case.branch[k];
        (br[F_BUS], br[T_BUS]) = (br[T_BUS], br[F_BUS]);
        (case.branch[0][ANGMIN], case.branch[0][ANGMAX]) = (-90.0, 90.0);
        assert!(k > 0);
        let r = run(&case).unwrap();
        let x = &r.branches[k];
        // the loose limit changes the path of the solver, not the answer
        assert!((x.mu_angmin - want).abs() < 1e-4 * want, "{x:?} {want}");
        assert!(x.mu_angmax < PTOL && r.branches[0].mu_angmin < PTOL);
    };
    check(golden("case9_angle"), edited("case9_angle"), run);
    check(ac_golden("case9_angle"), ac_case("case9_angle"), ac_run);
}

/// A condenser (PMIN = PMAX = 0, one Q limit 0) is no dispatchable load: no power factor row holds it.
#[test]
fn a_condenser_is_not_a_dispatchable_load() {
    let mut case = with_load(case_of("case9"));
    case.gen[3][PMIN] = 0.0;
    let r = ac_run(&case).unwrap();
    let q = r.gens[3].ac.as_ref().unwrap().qg_mvar;
    assert!(q.abs() > 0.01, "{q}");
    // a power factor off by 1e-6 p.u. is still consistent
    case.gen[3][PMIN] = -40.0;
    case.gen[3][QG] = 1e-6 * case.base_mva;
    assert_eq!(case.gen[3][QG] / case.base_mva, 1e-6);
    assert!(ac_run(&case).is_ok());
}

/// case9 with a line of buses added at bus 5, `nb` buses in all.
fn long_case(nb: usize) -> Case {
    let mut case = case_of("case9");
    for i in 10..=nb {
        let (mut bus, mut br) = (case.bus[3], case.branch[0]);
        (bus[BUS_I], bus[PD], bus[QD]) = (i as f64, 0.0, 0.0);
        let from = if i == 10 { 5 } else { i - 1 };
        (br[F_BUS], br[T_BUS]) = (from as f64, i as f64);
        case.bus.push(bus);
        case.branch.push(br);
    }
    case
}

/// The size limit counts the rows of the fixed variables: 2000 buses fit only while their voltages are free. Both OPFs
/// refuse a case before they make the matrix.
#[test]
fn a_case_too_large_for_the_dense_solver_is_refused() {
    let mut case = long_case(2000);
    for b in &mut case.bus {
        (b[VMIN], b[VMAX]) = (1.0, 1.0);
    }
    let e = ac_run(&case).unwrap_err();
    assert_eq!(
        e,
        "OPF of 2000 buses needs about 0.8 GB in the dense solver (limit 0.5 GB)"
    );
    let e = run(&long_case(5000)).unwrap_err();
    assert_eq!(
        e,
        "OPF of 5000 buses needs about 0.8 GB in the dense solver (limit 0.5 GB)"
    );
}
