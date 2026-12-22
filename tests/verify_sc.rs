//! IEC 60909 short circuit (`sc::short_circuit`) against pandapower 3.5.6 calc_sc(case="max"). The goldens come from
//! `tests/golden/gen_sc.py`: `make golden` writes the cases it accepts to target/golden, `make golden-analyze-committed` the
//! two offline ones to tests/golden/committed. A missing golden is a failure, not a skip.
use ferrofire::power::case::*;
use ferrofire::power::sc::*;
use serde_json::Value;
use std::path::PathBuf;

/// The cases gen_sc.py accepts (case118 and case300 have a second generator on a bus or a generator on a PQ bus).
const CASES: [&str; 4] = ["case9", "case14", "case30", "case57"];
const COMMITTED: [&str; 2] = ["case9", "case14"];
const VARIANTS: [&str; 4] = ["default", "dyn", "ynd", "custom"];
/// Gates, relative: 10x the largest difference measured over every case and variant, floor 1e-9.
const IK3_GATE: f64 = 1e-9; // measured 3.1e-15 (case57), 10x is under the floor
const IK1_GATE: f64 = 1e-9; // measured 5.2e-11 (case14 ynd), 10x is under the floor
const Z1_GATE: f64 = 1e-9; // measured 3.3e-15 (case57), 10x is under the floor
/// case14 ynd: the LV side has no ground but the generator shunt of 7e-6 pu, so |Z0| is 7e4 pu and the matrix ill conditioned.
const Z0_GATE: f64 = 1.3e-9; // measured 1.28e-10 (case14 ynd)
const MBASE: usize = 6;

fn dir(committed: bool) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if committed {
        root.join("tests/golden/committed")
    } else {
        root.join("target/golden")
    }
}
fn golden(committed: bool, c: &str) -> Value {
    let p = dir(committed).join(format!("sc_{c}.json"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (run `make golden` or `make golden-analyze-committed`)",
            p.display()
        )
    }))
    .unwrap()
}
fn case_of(committed: bool, c: &str) -> Case {
    load_file(&dir(committed).join(format!("{c}.py"))).unwrap()
}
fn all() -> impl Iterator<Item = (bool, &'static str)> {
    (CASES.iter().map(|c| (false, *c))).chain(COMMITTED.iter().map(|c| (true, *c)))
}
fn devs(n: usize, p: &str) -> Vec<String> {
    (0..n).map(|r| format!("{p}{r}")).collect()
}
fn run(case: &Case, p: &Params) -> Result<ShortCircuit, String> {
    short_circuit(
        case,
        p,
        &devs(case.gen.len(), "g"),
        &devs(case.branch.len(), "b"),
    )
}
fn row<'a>(s: &'a ShortCircuit, bus: &str) -> &'a ScRow {
    s.rows
        .iter()
        .find(|r| r.bus == bus)
        .unwrap_or_else(|| panic!("no row {bus}"))
}
fn rel(got: f64, want: f64) -> f64 {
    (got - want).abs() / want.abs()
}
fn zrel(got: [f64; 2], want: [f64; 2]) -> f64 {
    (got[0] - want[0]).hypot(got[1] - want[1]) / want[0].hypot(want[1])
}
fn every_transformer(case: &Case, vg: Vg) -> Vec<BranchSc> {
    (0..case.branch.len())
        .map(|r| BranchSc {
            vector_group: is_transformer(case, r).then_some(vg),
            ..Default::default()
        })
        .collect()
}
/// The generator source on the lowest bus number: the goldens have at most one generator on a bus, and the REF one is the grid.
fn lowest_source(case: &Case) -> usize {
    let ty = |n: f64| case.bus.iter().find(|b| b[BUS_I] == n).unwrap()[BUS_TYPE];
    (0..case.gen.len())
        .filter(|&r| case.gen[r][GEN_STATUS] > 0.0 && ty(case.gen[r][GEN_BUS]) != REF)
        .min_by(|&a, &b| case.gen[a][GEN_BUS].total_cmp(&case.gen[b][GEN_BUS]))
        .unwrap()
}
/// The parameters of one golden variant, set as gen_sc.py sets them.
fn params(case: &Case, v: &str) -> Params {
    match v {
        "default" => Params::default(),
        "dyn" => Params {
            branches: every_transformer(case, Vg::Dyn),
            ..Default::default()
        },
        "ynd" => Params {
            branches: every_transformer(case, Vg::YNd),
            ..Default::default()
        },
        "custom" => {
            let mut p = Params {
                grid: GridSc {
                    s_sc_mva: Some(5000.0),
                    rx: Some(0.2),
                    x0x: Some(2.0),
                    r0x0: Some(0.2),
                },
                gens: vec![GenSc::default(); case.gen.len()],
                branches: vec![BranchSc::default(); case.branch.len()],
            };
            p.gens[lowest_source(case)] = GenSc {
                xdss: Some(0.15),
                rdss: Some(0.01),
                sn_mva: Some(250.0),
                cos_phi: Some(0.9),
            };
            let tr = |r: &usize| is_transformer(case, *r);
            if let Some(l) = (0..case.branch.len()).find(|r| !tr(r)) {
                p.branches[l] = BranchSc {
                    r0: Some(0.05),
                    x0: Some(0.3),
                    b0: Some(0.1),
                    ..Default::default()
                };
            }
            if let Some(t) = (0..case.branch.len()).find(tr) {
                p.branches[t] = BranchSc {
                    vector_group: Some(Vg::Dyn),
                    sn_mva: Some(200.0),
                    ..Default::default()
                };
            }
            p
        }
        _ => unreachable!("{v}"),
    }
}
fn f(v: &Value) -> Option<f64> {
    v.as_f64()
}
fn z(v: &Value) -> Option<[f64; 2]> {
    Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?])
}

/// Largest relative difference of ik3, ik1, z1, z0 over one case and variant; a null must be `None` and the other way round.
fn spread(committed: bool, c: &str, v: &str) -> [f64; 4] {
    let case = case_of(committed, c);
    let g = &golden(committed, c)["variants"][v];
    let s = run(&case, &params(&case, v)).unwrap_or_else(|e| panic!("{c} {v}: {e}"));
    let mut worst = [0.0f64; 4];
    let buses = g["buses"].as_array().unwrap();
    assert_eq!(s.rows.len(), buses.len(), "{c} {v}: rows");
    assert!(s.unreached.is_empty(), "{c} {v}: {:?}", s.unreached);
    for (i, n) in buses.iter().enumerate() {
        let r = row(&s, &format!("bus-{}", n.as_u64().unwrap()));
        let at = |k: &str| &g[k][i];
        worst[0] = worst[0].max(rel(r.ik3_pu, f(at("ik3_pu")).unwrap()));
        worst[2] = worst[2].max(zrel(r.z1, z(at("z1")).unwrap()));
        match (r.ik1_pu, f(at("ik1_pu")), r.z0, z(at("z0"))) {
            (Some(a), Some(b), Some(za), Some(zb)) => {
                worst[1] = worst[1].max(rel(a, b));
                worst[3] = worst[3].max(zrel(za, zb));
            }
            (None, None, None, None) => {}
            (a, b, za, zb) => panic!("{c} {v} {}: ik1 {a:?} {b:?}, z0 {za:?} {zb:?}", r.bus),
        }
    }
    worst
}

#[test]
fn sc_matches_pandapower() {
    let mut worst = [0.0f64; 4];
    for (k, c) in all() {
        for v in VARIANTS {
            let s = spread(k, c, v);
            eprintln!(
                "{c} committed={k} {v}: ik3 {:e} ik1 {:e} z1 {:e} z0 {:e}",
                s[0], s[1], s[2], s[3]
            );
            for (w, x) in worst.iter_mut().zip(s) {
                *w = w.max(x);
            }
        }
    }
    eprintln!(
        "worst: ik3 {:e} ik1 {:e} z1 {:e} z0 {:e}",
        worst[0], worst[1], worst[2], worst[3]
    );
    assert!(worst[0] <= IK3_GATE, "ik3 off by {:e}", worst[0]);
    assert!(worst[1] <= IK1_GATE, "ik1 off by {:e}", worst[1]);
    assert!(worst[2] <= Z1_GATE, "z1 off by {:e}", worst[2]);
    assert!(worst[3] <= Z0_GATE, "z0 off by {:e}", worst[3]);
}

#[test]
fn per_unit_does_not_depend_on_base_kv() {
    let case = case_of(true, "case9");
    let mut low = case.clone();
    low.bus.iter_mut().for_each(|b| b[BASE_KV] = 230.0);
    let p = Params::default();
    let (a, b) = (run(&case, &p).unwrap(), run(&low, &p).unwrap());
    assert_eq!(a.rows.len(), 9);
    for (x, y) in a.rows.iter().zip(&b.rows) {
        assert!(rel(y.ik3_pu, x.ik3_pu) <= 1e-12, "{}", x.bus);
        assert!(rel(y.sk3_mva, x.sk3_mva) <= 1e-12, "{}", x.bus);
        assert!(
            rel(y.ik1_pu.unwrap(), x.ik1_pu.unwrap()) <= 1e-12,
            "{}",
            x.bus
        );
        assert_eq!(y.kv, Some(230.0));
        let ka = y.ik3_pu * 100.0 / (3f64.sqrt() * 230.0);
        assert!(rel(y.ik3_ka.unwrap(), ka) <= 1e-12, "{}", x.bus);
        let ka1 = y.ik1_pu.unwrap() * 100.0 / (3f64.sqrt() * 230.0);
        assert!(rel(y.ik1_ka.unwrap(), ka1) <= 1e-12, "{}", x.bus);
        assert!(rel(y.sk3_mva, 1.1 * 100.0 / y.z1[0].hypot(y.z1[1])) <= 1e-12);
    }
}

#[test]
fn zero_kv_gives_no_ka() {
    let s = run(&case_of(true, "case14"), &Params::default()).unwrap();
    assert_eq!(s.rows.len(), 14);
    for r in &s.rows {
        assert_eq!((r.kv, r.ik3_ka, r.ik1_ka), (None, None, None), "{}", r.bus);
        assert!(r.ik3_pu.is_finite() && r.ik3_pu > 0.0, "{}", r.bus);
    }
    for r in &s.rows {
        let z0 = r.z0.unwrap();
        let all = [r.sk3_mva, r.ik1_pu.unwrap(), r.z1[0], r.z1[1], z0[0], z0[1]];
        assert!(all.iter().all(|x| x.is_finite()), "{r:?}");
    }
}

#[test]
fn a_cut_off_bus_is_unreached() {
    let mut case = case_of(true, "case9");
    for b in case.branch.iter_mut() {
        if (b[F_BUS], b[T_BUS]) == (4.0, 5.0) || (b[F_BUS], b[T_BUS]) == (5.0, 6.0) {
            b[BR_STATUS] = 0.0;
        }
    }
    let s = run(&case, &Params::default()).unwrap();
    assert_eq!(s.unreached, ["bus-5"]);
    assert_eq!(s.rows.len(), 8);
    assert!(s.rows.iter().all(|r| r.bus != "bus-5"));
    for r in &s.rows {
        assert!(
            r.ik3_pu.is_finite() && r.ik1_pu.unwrap().is_finite(),
            "{}",
            r.bus
        );
    }
}

/// Bus 1 REF with one generator, bus 2 PQ, one branch 1-2 with TAP 1.05.
fn two_bus(kv1: f64, kv2: f64) -> Case {
    let mut bus = [[0.0; 13]; 2];
    for (i, b) in bus.iter_mut().enumerate() {
        b[BUS_I] = i as f64 + 1.0;
        b[VM] = 1.0;
        b[VMAX] = 1.1;
        b[VMIN] = 0.9;
    }
    (bus[0][BUS_TYPE], bus[1][BUS_TYPE]) = (REF, PQ);
    (bus[0][BASE_KV], bus[1][BASE_KV]) = (kv1, kv2);
    let mut gen = [0.0; 21];
    (gen[GEN_BUS], gen[GEN_STATUS], gen[VG], gen[MBASE]) = (1.0, 1.0, 1.0, 100.0);
    let mut br = [0.0; 17];
    (
        br[F_BUS],
        br[T_BUS],
        br[BR_R],
        br[BR_X],
        br[TAP],
        br[BR_STATUS],
    ) = (1.0, 2.0, 0.01, 0.1, 1.05, 1.0);
    Case {
        base_mva: 100.0,
        bus: bus.to_vec(),
        gen: vec![gen],
        branch: vec![br],
        gencost: vec![],
        pmax_unset: vec![],
    }
}
fn with_vg(vg: Vg) -> Params {
    Params {
        branches: vec![BranchSc {
            vector_group: Some(vg),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn a_bus_with_no_zero_sequence_path_gets_no_lg_current() {
    let case = two_bus(100.0, 100.0);
    let s = run(&case, &with_vg(Vg::YNd)).unwrap();
    assert_eq!((row(&s, "bus-2").ik1_pu, row(&s, "bus-2").z0), (None, None));
    assert!(row(&s, "bus-1").ik1_pu.unwrap().is_finite());
    assert_eq!(
        s.zero_seq.as_deref(),
        Some("No path to ground in the zero sequence network for: bus-2. Set a grounded vector group, such as YNyn, on the transformer that feeds them.")
    );
    assert!(s.rows.iter().all(|r| r.ik3_pu.is_finite()));
    serde_json::from_str::<Value>(&serde_json::to_string(&s).unwrap()).unwrap();

    let s = run(&case, &with_vg(Vg::Dyn)).unwrap();
    assert_eq!(s.zero_seq, None);
    assert!(s.rows.iter().all(|r| r.ik1_pu.unwrap().is_finite()));

    // bus 2 is the HV winding: YNd grounds it, and bus 1 keeps the grid's own zero sequence path
    let s = run(&two_bus(50.0, 100.0), &with_vg(Vg::YNd)).unwrap();
    assert_eq!(s.zero_seq, None);
    assert!(row(&s, "bus-2").ik1_pu.unwrap().is_finite());
}

/// A line whose charging resonates with the grid in the zero sequence: with a grid of 1 pu, `x0` 1 and no resistance the
/// determinant is 0 at `a^2 - a - 1 = 0`, `a = b0 / 2 - 1`.
#[test]
fn a_singular_zero_sequence_keeps_the_3_phase_currents() {
    let mut case = two_bus(100.0, 100.0);
    case.branch[0][TAP] = 0.0;
    let grid = GridSc {
        s_sc_mva: Some(110.0),
        rx: Some(0.0),
        x0x: Some(1.0),
        r0x0: Some(0.0),
    };
    let with_b0 = |b0: f64| Params {
        grid: grid.clone(),
        branches: vec![BranchSc {
            r0: Some(0.0),
            x0: Some(1.0),
            b0: Some(b0),
            ..Default::default()
        }],
        ..Default::default()
    };
    let b0 = 3.0 + 5f64.sqrt();
    let s = run(&case, &with_b0(b0)).unwrap();
    assert!(s
        .rows
        .iter()
        .all(|r| r.ik3_pu.is_finite() && r.ik3_pu > 0.0));
    assert!(s
        .rows
        .iter()
        .all(|r| (r.ik1_pu, r.ik1_ka, r.z0) == (None, None, None)));
    assert_eq!(
        s.zero_seq.as_deref(),
        Some("The zero sequence network is singular. There are no line-to-ground currents.")
    );
    let s = run(&case, &with_b0(b0 / 2.0)).unwrap();
    assert!(s.zero_seq.is_none() && s.rows.iter().all(|r| r.ik1_pu.is_some()));
}

#[test]
fn an_override_moves_its_own_result() {
    let case = case_of(true, "case14");
    let base = run(&case, &Params::default()).unwrap();
    let src = lowest_source(&case);
    let mut p = Params {
        gens: vec![GenSc::default(); case.gen.len()],
        ..Default::default()
    };
    p.gens[src].xdss = Some(0.1);
    let s = run(&case, &p).unwrap();
    let bus = format!("bus-{}", case.gen[src][GEN_BUS] as i64);
    assert!(row(&s, &bus).ik3_pu > row(&base, &bus).ik3_pu);
    let line = (0..case.branch.len())
        .find(|&r| !is_transformer(&case, r))
        .unwrap();
    let mut p = Params {
        branches: vec![BranchSc::default(); case.branch.len()],
        ..Default::default()
    };
    p.branches[line].x0 = Some(10.0);
    let s = run(&case, &p).unwrap();
    let bus = format!("bus-{}", case.branch[line][T_BUS] as i64);
    assert!(row(&s, &bus).ik1_pu < row(&base, &bus).ik1_pu);
    assert_eq!(row(&s, &bus).ik3_pu, row(&base, &bus).ik3_pu);
}

#[test]
fn no_grid_is_an_error() {
    let mut case = case_of(true, "case9");
    case.gen[0][GEN_STATUS] = 0.0;
    assert_eq!(
        run(&case, &Params::default()).unwrap_err(),
        "Short circuit needs a reference bus with a generator in service"
    );
}

#[test]
fn assumed_names_what_uses_defaults() {
    let case = case_of(true, "case14");
    let s = run(&case, &params(&case, "custom")).unwrap();
    assert!(!s.assumed.grid);
    let src = lowest_source(&case);
    let gens: Vec<String> = (0..case.gen.len())
        .filter(|&r| r != src && case.gen[r][GEN_BUS] != 1.0)
        .map(|r| format!("g{r}"))
        .collect();
    assert_eq!(s.assumed.gens, gens);
    let first_line = (0..case.branch.len())
        .find(|&r| !is_transformer(&case, r))
        .unwrap();
    let first_tr = (0..case.branch.len())
        .find(|&r| is_transformer(&case, r))
        .unwrap();
    // a transformer with one of its two fields set still uses a default
    let mut p = params(&case, "custom");
    let second_tr = (first_tr + 1..case.branch.len())
        .find(|&r| is_transformer(&case, r))
        .unwrap();
    p.branches[second_tr].vector_group = Some(Vg::YNyn);
    assert_eq!(run(&case, &p).unwrap().assumed, s.assumed);
    let branches: Vec<String> = (0..case.branch.len())
        .filter(|&r| r != first_line && r != first_tr)
        .map(|r| format!("b{r}"))
        .collect();
    assert_eq!(s.assumed.branches, branches);
    let all = run(&case, &Params::default()).unwrap().assumed;
    assert!(all.grid);
    assert_eq!(all.gens.len(), case.gen.len() - 1);
    assert_eq!(all.branches.len(), case.branch.len());
}

#[test]
fn is_transformer_follows_from_ppc() {
    let mut case = two_bus(100.0, 100.0);
    assert!(is_transformer(&case, 0)); // TAP 1.05
    for tap in [0.0, 1.0] {
        case.branch[0][TAP] = tap;
        assert!(!is_transformer(&case, 0), "TAP {tap}");
    }
    case.branch[0][SHIFT] = 10.0;
    assert!(is_transformer(&case, 0)); // SHIFT alone
    case.branch[0][SHIFT] = 0.0;
    case.bus[1][BASE_KV] = 50.0;
    assert!(is_transformer(&case, 0)); // BASE_KV alone
                                       // the base voltages are looked up by bus number: a third bus at 50 kV, fed from bus 2
    case.bus[1][BASE_KV] = 100.0;
    let mut b3 = case.bus[1];
    (b3[BUS_I], b3[BASE_KV]) = (3.0, 50.0);
    case.bus.push(b3);
    let mut br = case.branch[0];
    (br[F_BUS], br[T_BUS]) = (2.0, 3.0);
    case.branch.push(br);
    assert!(!is_transformer(&case, 0));
    assert!(is_transformer(&case, 1));
}

#[test]
fn a_zero_impedance_branch_is_an_error() {
    let mut case = two_bus(100.0, 100.0);
    (
        case.branch[0][BR_R],
        case.branch[0][BR_X],
        case.branch[0][TAP],
    ) = (0.0, 0.0, 0.0);
    assert_eq!(
        run(&case, &Params::default()).unwrap_err(),
        "Short circuit: the positive sequence network is singular"
    );
}

/// Bus 1 PV, bus 2 REF, bus 3 PQ, lines 1-2 and 2-3. Generator rows: 0 on bus 3, 1 on bus 1 (MBASE 0), 2 and 3 on bus 2.
fn three_bus() -> Case {
    let mut case = two_bus(100.0, 100.0);
    case.bus.push(case.bus[1]);
    case.bus[2][BUS_I] = 3.0;
    (case.bus[0][BUS_TYPE], case.bus[1][BUS_TYPE]) = (PV, REF);
    (case.branch[0][TAP], case.branch[0][BR_B]) = (0.0, 0.02);
    let mut br = case.branch[0];
    (br[F_BUS], br[T_BUS]) = (2.0, 3.0);
    case.branch.push(br);
    let g = case.gen[0];
    case.gen = [3.0, 1.0, 2.0, 2.0]
        .iter()
        .map(|&b| {
            let mut x = g;
            x[GEN_BUS] = b;
            x
        })
        .collect();
    case.gen[1][MBASE] = 0.0;
    case
}

#[test]
fn every_other_generator_is_a_source() {
    let case = three_bus();
    let p = Params::default();
    let s = run(&case, &p).unwrap();
    assert_eq!(s.assumed.gens, ["g0", "g1", "g3"]);
    let with = |f: &dyn Fn(&mut Case)| {
        let mut c = case.clone();
        f(&mut c);
        run(&c, &p).unwrap()
    };
    // MBASE 0 is baseMVA; MBASE 200 is the same as sn_mva 200
    assert_eq!(with(&|c| c.gen[1][MBASE] = 100.0).rows, s.rows);
    let big = with(&|c| c.gen[1][MBASE] = 200.0);
    assert!(row(&big, "bus-1").ik3_pu > row(&s, "bus-1").ik3_pu);
    let mut sn = Params {
        gens: vec![GenSc::default(); 4],
        ..Default::default()
    };
    sn.gens[1].sn_mva = Some(200.0);
    assert_eq!(run(&case, &sn).unwrap().rows, big.rows);
    // the second generator on the grid bus feeds the fault, but the grid alone sets the zero sequence shunt there
    let off = with(&|c| c.gen[3][GEN_STATUS] = 0.0);
    assert!(row(&off, "bus-2").ik3_pu < row(&s, "bus-2").ik3_pu);
    let z0 = |s: &ShortCircuit| s.rows.iter().map(|r| r.z0).collect::<Vec<_>>();
    assert_eq!(z0(&off), z0(&s));
    // a second generator on bus 3 adds current, and the generator zero sequence shunt stays one per bus
    let two = with(&|c| c.gen.push(c.gen[0]));
    assert!(row(&two, "bus-3").ik3_pu > row(&s, "bus-3").ik3_pu);
    assert_eq!(z0(&two), z0(&s));
}
