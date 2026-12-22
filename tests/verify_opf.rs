//! DC OPF (`opf::dc_opf`) against MATPOWER 8.1 `rundcopf` (legacy core, MIPS), run in GNU Octave by
//! `make golden-opf-committed` (tests/golden/gen_opf.m) on the committed case9 and case14, a congested case9 and case9
//! with an angle limit. A missing golden is a failure, not a skip.
use ferrofire::power::case::*;
use ferrofire::power::opf::*;
use serde_json::Value;
use std::path::PathBuf;

const GOLDENS: [&str; 4] = ["case9", "case14", "case9_congested", "case9_angle"];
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
    load_file(&dir().join(format!("{c}.py"))).unwrap()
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
    out.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    out
}

/// Iterations, cost, the binding list and every value against the golden.
fn matches(c: &str) {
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
    let want = golden_binding(&g);
    let got: Vec<(String, Limit)> = r
        .binding
        .iter()
        .map(|b| (b.name.clone(), b.limit))
        .collect();
    let names: Vec<(String, Limit)> = want.iter().map(|w| (w.0.clone(), w.1)).collect();
    assert_eq!(got, names, "{c}");
    for (b, w) in r.binding.iter().zip(&want) {
        assert!((b.mu - w.2).abs() <= PRICE_GATE, "{c}: {}", b.name);
    }
    assert!(
        pg <= PG_GATE && va <= VA_GATE && price <= PRICE_GATE,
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
