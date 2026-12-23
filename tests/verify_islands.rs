//! Island verification (spec: docs/superpowers/specs/2026-11-28-verification-design.md, goal 6). The island rules of
//! docs/studio.md ("Power ports and islands") are reimplemented here by brute force (breadth-first search over an adjacency
//! matrix, where the solver uses reachability lists) and checked over seeded random splits of case14 and case30, then against
//! PYPOWER 5.1.19 solving each energized island as its own case (`target/golden/case*_split_*.json`, `make golden`).
//! A missing golden is a failure, not a skip.
//! The brute-force comparison solves each island with the same Newton solver as the code under test (measured spread 0), so
//! it checks island numbering, reference-bus choice and the dead-bus convention, not solver accuracy; the PYPOWER test covers
//! the solved values. Single-bus islands have no PYPOWER reference (runpf raises on them), so a closed-form test covers them.
use ferrofire::power::case::*;
use ferrofire::power::pf::{self, Opts};
use std::collections::VecDeque;
use std::path::PathBuf;

fn gdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/golden")
}
fn case_of(name: &str) -> Case {
    let p = gdir().join(format!("{name}.py"));
    load_file(&p).unwrap_or_else(|e| panic!("{e} (run `make golden` first)"))
}
fn golden(name: &str) -> serde_json::Value {
    let p = gdir().join(format!("{name}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run `make golden` first)", p.display())),
    )
    .unwrap()
}
fn opts(prefer: Option<usize>) -> Opts {
    Opts {
        tol: 1e-12,
        max_it: 30,
        deenergize: true,
        prefer,
        ..Default::default()
    }
}

/// One energized island by the documented rules: its case bus rows (ascending) and its reference bus row.
struct Isl {
    buses: Vec<usize>,
    refbus: usize,
}

/// The rules of docs/studio.md, written out again from the text:
/// 1. An island is a set of in-service buses joined by in-service branches (type-4 buses are out).
/// 2. A unit is an in-service gen on a REF or PV bus; an island with none is dead.
/// 3. The reference island is island 1: the one holding the bus `prefer` names, if it is energized; else the most loaded
///    (sum of bus Pd, summed in bus order), ties by the in-service Pmax sum, then the lowest bus row. The others follow by lowest bus row.
/// 4. An island's reference bus is its REF bus with a unit, else the bus of its largest unit (ties: lowest bus, then gen row).
///
/// Returns (energized islands in island-number order, dead components).
fn brute(case: &Case, prefer: Option<usize>) -> (Vec<Isl>, Vec<Vec<usize>>) {
    let n = case.bus.len();
    let row = |num: f64| case.bus.iter().position(|b| b[BUS_I] == num).unwrap();
    let alive: Vec<bool> = case.bus.iter().map(|b| b[BUS_TYPE] != NONE).collect();
    let mut adj = vec![vec![false; n]; n];
    for b in case.branch.iter().filter(|b| b[BR_STATUS] > 0.0) {
        let (f, t) = (row(b[F_BUS]), row(b[T_BUS]));
        if alive[f] && alive[t] {
            adj[f][t] = true;
            adj[t][f] = true;
        }
    }
    let mut seen = vec![false; n];
    let mut comps: Vec<Vec<usize>> = vec![];
    for s in (0..n).filter(|&s| alive[s]) {
        if seen[s] {
            continue;
        }
        let (mut c, mut q) = (vec![], VecDeque::from([s]));
        seen[s] = true;
        while let Some(x) = q.pop_front() {
            c.push(x);
            for y in 0..n {
                if adj[x][y] && !seen[y] {
                    seen[y] = true;
                    q.push_back(y);
                }
            }
        }
        c.sort_unstable();
        comps.push(c);
    }
    // in-service gens on live buses as (bus row, gen row), by bus then gen row
    let mut gens: Vec<(usize, usize)> = (0..case.gen.len())
        .filter(|&g| case.gen[g][GEN_STATUS] > 0.0)
        .map(|g| (row(case.gen[g][GEN_BUS]), g))
        .filter(|&(b, _)| alive[b])
        .collect();
    gens.sort_unstable();
    let units = |c: &[usize]| -> Vec<(usize, usize)> {
        gens.iter()
            .copied()
            .filter(|&(b, _)| c.contains(&b) && [PV, REF].contains(&case.bus[b][BUS_TYPE]))
            .collect()
    };
    let (live, dead): (Vec<_>, Vec<_>) = comps.into_iter().partition(|c| !units(c).is_empty());
    let rank = |c: &[usize]| -> (f64, f64) {
        let load = c.iter().map(|&b| case.bus[b][PD]).sum::<f64>();
        let cap = gens
            .iter()
            .filter(|&&(b, _)| c.contains(&b))
            .map(|&(_, g)| case.gen[g][PMAX])
            .sum::<f64>();
        (load, cap)
    };
    let mut first = 0;
    let sticky = prefer
        .filter(|&p| alive[p])
        .and_then(|p| live.iter().position(|c| c.contains(&p)));
    match sticky {
        Some(i) => first = i,
        None => {
            for i in 1..live.len() {
                let (a, b) = (rank(&live[i]), rank(&live[first]));
                if a.0 > b.0 || (a.0 == b.0 && a.1 > b.1) {
                    first = i;
                }
            }
        }
    }
    let order: Vec<usize> = std::iter::once(first)
        .chain((0..live.len()).filter(|&i| i != first))
        .collect();
    let isls = order
        .into_iter()
        .map(|i| {
            let u = units(&live[i]);
            let refbus = match u.iter().find(|&&(b, _)| case.bus[b][BUS_TYPE] == REF) {
                Some(&(b, _)) => b,
                None => {
                    let mut best = u[0];
                    for &x in &u[1..] {
                        if case.gen[x.1][PMAX] > case.gen[best.1][PMAX] {
                            best = x;
                        }
                    }
                    best.0
                }
            };
            Isl {
                buses: live[i].clone(),
                refbus,
            }
        })
        .collect();
    (isls, dead)
}

/// The island solved alone: every other bus type 4, its reference bus the only REF, its other unit buses PV.
fn alone(case: &Case, isl: &Isl) -> Case {
    let mut c = case.clone();
    let has_gen = |r: usize| {
        case.gen
            .iter()
            .any(|g| g[GEN_STATUS] > 0.0 && g[GEN_BUS] == case.bus[r][BUS_I])
    };
    for (r, b) in c.bus.iter_mut().enumerate() {
        b[BUS_TYPE] = if !isl.buses.contains(&r) {
            NONE
        } else if r == isl.refbus {
            REF
        } else if [PV, REF].contains(&case.bus[r][BUS_TYPE]) && has_gen(r) {
            PV
        } else {
            PQ
        };
    }
    c
}

/// xorshift64*, seeded: the splits are the same on every host.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Gates of the brute-force check (spec task 11): an island solved with the documented reference must equal the same island
/// solved alone to VM 1e-10 pu, VA 1e-8 degrees. Both run the same Newton at 1e-12, so the measured spread is far below.
const VM_GATE: f64 = 1e-10;
const VA_GATE: f64 = 1e-8;

#[test]
fn islands_follow_the_documented_rules_over_random_splits() {
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let (mut multi, mut compared, mut skipped, mut dead_seen, mut non_slack_first) =
        (0, 0, 0, 0, 0);
    let (mut worst_vm, mut worst_va) = (0.0f64, 0.0f64);
    for round in 0..200 {
        let name = if round % 2 == 0 { "case14" } else { "case30" };
        let mut case = case_of(name);
        let scale = match round % 5 {
            0 => 0.0, // every load zero: island 1 falls to the Pmax tie-break, then the lowest bus
            _ => 0.6 + 0.5 * rng.unit(),
        };
        case.bus.iter_mut().for_each(|b| {
            b[PD] *= scale;
            b[QD] *= scale;
        });
        let opened = 1 + rng.below(8);
        for _ in 0..opened {
            let k = rng.below(case.branch.len());
            case.branch[k][BR_STATUS] = 0.0;
        }
        // a third of the rounds name the previous reference island's bus, as the model does while it stays split
        let prefer = (round % 3 == 0).then(|| rng.below(case.bus.len()));
        let (isls, dead) = brute(&case, prefer);
        let s = match pf::runpf(&case, &opts(prefer)) {
            Ok(s) => s,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        // island numbers, always checked (convergence does not enter into them)
        let mut want = vec![0; case.bus.len()];
        for (k, isl) in isls.iter().enumerate() {
            isl.buses.iter().for_each(|&b| want[b] = k + 1);
        }
        assert_eq!(s.island, want, "round {round} {name} open {opened}");
        if isls.len() > 1 {
            multi += 1;
        }
        dead_seen += dead.len();
        non_slack_first += (case.bus[isls[0].refbus][BUS_TYPE] != REF) as usize;
        // dead buses: VM = VA = 0 and zero flows on every branch that touches one, and no output from a gen on one
        for c in &dead {
            for &b in c {
                assert_eq!(
                    (s.case.bus[b][VM], s.case.bus[b][VA]),
                    (0.0, 0.0),
                    "dead bus {b}"
                );
            }
        }
        let alive = |num: f64| {
            let r = case.bus.iter().position(|b| b[BUS_I] == num).unwrap();
            want[r] > 0
        };
        for (k, b) in s.case.branch.iter().enumerate() {
            let src = &case.branch[k];
            if !(alive(src[F_BUS]) && alive(src[T_BUS]) && src[BR_STATUS] > 0.0) {
                assert_eq!(
                    [b[PF], b[QF], b[PT], b[QT]],
                    [0.0; 4],
                    "round {round} branch {k} is dead or open"
                );
            }
        }
        for (g, row) in s.case.gen.iter().enumerate() {
            if !alive(case.gen[g][GEN_BUS]) || case.gen[g][GEN_STATUS] <= 0.0 {
                assert_eq!((row[PG], row[QG]), (0.0, 0.0), "gen {g} is dead or off");
            }
        }
        if !s.success {
            skipped += 1;
            continue;
        }
        // each energized island equals itself solved alone with the brute-force reference as the only REF
        let mut ok = true;
        let mut got = vec![];
        for isl in &isls {
            match pf::runpf(&alone(&case, isl), &opts(None)) {
                Ok(a) if a.success => got.push(a.case),
                _ => ok = false,
            }
        }
        if !ok {
            skipped += 1;
            continue;
        }
        compared += 1;
        for (isl, a) in isls.iter().zip(&got) {
            for &b in &isl.buses {
                let (dm, da) = (
                    (s.case.bus[b][VM] - a.bus[b][VM]).abs(),
                    (s.case.bus[b][VA] - a.bus[b][VA]).abs(),
                );
                worst_vm = worst_vm.max(dm);
                worst_va = worst_va.max(da);
                assert!(
                    s.case.bus[b][VM] > 0.0,
                    "round {round}: energized bus {b} reads 0 V"
                );
                assert!(
                    dm < VM_GATE,
                    "round {round} {name} bus {b}: VM differs by {dm:e}"
                );
                assert!(
                    da < VA_GATE,
                    "round {round} {name} bus {b}: VA differs by {da:e}"
                );
            }
        }
    }
    println!(
        "200 splits: {multi} with 2+ energized islands, {compared} solved and compared, {skipped} skipped (no convergence or singular), \
         {dead_seen} dead islands, island 1 without the slack {non_slack_first} times; worst VM {worst_vm:e}, VA {worst_va:e}"
    );
    assert!(
        multi >= 30,
        "only {multi} multi-island splits: the generator is too gentle"
    );
    assert!(
        compared >= 150,
        "only {compared} compared: too many skipped"
    );
    assert!(
        dead_seen >= 10 && non_slack_first >= 5,
        "dead {dead_seen}, non-slack first {non_slack_first}: the rules are not all exercised"
    );
}

#[test]
fn the_reference_island_stays_first_while_it_is_energized() {
    // case14 with 4-5 .. split in two, the heavier half is island 1; naming a bus of the lighter half swaps them,
    // and naming a bus of a dead island (or a type-4 bus) changes nothing.
    let mut case = case_of("case14");
    for k in [8, 9, 10, 14] {
        case.branch[k][BR_STATUS] = 0.0;
    }
    let (plain, _) = brute(&case, None);
    assert_eq!(plain.len(), 2);
    let light = plain[1].buses[0];
    let s0 = pf::runpf(&case, &opts(None)).unwrap();
    assert_eq!(s0.island[plain[0].buses[0]], 1);
    let s1 = pf::runpf(&case, &opts(Some(light))).unwrap();
    assert_eq!(s1.island[light], 1, "the named island is island 1");
    assert_eq!(s1.island[plain[0].buses[0]], 2);
    let (sticky, _) = brute(&case, Some(light));
    assert_eq!(sticky[0].buses, plain[1].buses);
}

/// Gates against PYPOWER, the Task 2 ones (tests/verify_power.rs GATES): VM 2.5e-11, VA 1.2e-9, PG and flows 2e-9.
const GATES: [(&str, f64); 6] = [
    ("VM", 2.5e-11),
    ("VA", 1.2e-9),
    ("PG", 2e-9),
    ("QG", 2e-9),
    ("PF", 2e-9),
    ("QF", 2e-9),
];

fn col(v: &serde_json::Value, k: &str) -> Vec<f64> {
    v[k].as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

#[test]
fn each_island_matches_pypower_solving_it_alone() {
    println!("split island column spread gate");
    for cname in ["case14", "case30"] {
        for k in 0..3 {
            let name = format!("{cname}_split_{k}");
            let g = golden(&name);
            assert_eq!(g["tool"], "PYPOWER 5.1.19", "{name}");
            let mut case = case_of(cname);
            let scale = g["scale"].as_f64().unwrap();
            case.bus.iter_mut().for_each(|b| {
                b[PD] *= scale;
                b[QD] *= scale;
            });
            for r in g["open"].as_array().unwrap() {
                case.branch[r.as_u64().unwrap() as usize][BR_STATUS] = 0.0;
            }
            let s = pf::runpf(&case, &opts(None)).unwrap();
            assert!(s.success, "{name}");
            let row = |num: i64| {
                case.bus
                    .iter()
                    .position(|b| b[BUS_I] as i64 == num)
                    .unwrap()
            };
            let isls = g["islands"].as_array().unwrap();
            // the island numbers are the golden's order (PYPOWER side ranks by the rule in Python)
            for (i, isl) in isls.iter().enumerate() {
                assert_eq!(isl["success"], 1, "{name} island {}", i + 1);
                let buses: Vec<usize> = isl["buses"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| row(b.as_i64().unwrap()))
                    .collect();
                assert!(
                    buses.iter().all(|&b| s.island[b] == i + 1),
                    "{name}: island {} buses",
                    i + 1
                );
                let refrow = row(isl["ref"].as_i64().unwrap());
                let gi: Vec<usize> = isl["gen"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_u64().unwrap() as usize)
                    .collect();
                let bi: Vec<usize> = isl["branch"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_u64().unwrap() as usize)
                    .collect();
                let va0 = s.case.bus[refrow][VA]
                    - col(isl, "VA")[buses.iter().position(|&b| b == refrow).unwrap()];
                let pick = |col_: &str| -> (Vec<f64>, Vec<f64>) {
                    let want = col(isl, col_);
                    let have: Vec<f64> = match col_ {
                        "VM" => buses.iter().map(|&b| s.case.bus[b][VM]).collect(),
                        "VA" => buses.iter().map(|&b| s.case.bus[b][VA] - va0).collect(),
                        "PG" => gi.iter().map(|&g| s.case.gen[g][PG]).collect(),
                        "QG" => gi.iter().map(|&g| s.case.gen[g][QG]).collect(),
                        "PF" => bi.iter().map(|&b| s.case.branch[b][PF]).collect(),
                        _ => bi.iter().map(|&b| s.case.branch[b][QF]).collect(),
                    };
                    (want, have)
                };
                for (c, gate) in GATES {
                    let (want, have) = pick(c);
                    assert_eq!(want.len(), have.len(), "{name} {c}");
                    let d = want
                        .iter()
                        .zip(&have)
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0, f64::max);
                    println!("{name} {} {c} {d:.2e} {gate:.1e}", i + 1);
                    assert!(d < gate, "{name} island {} {c}: {d:e} >= {gate:e}", i + 1);
                }
            }
            let listed: usize = isls
                .iter()
                .map(|i| i["buses"].as_array().unwrap().len())
                .sum();
            let dead: Vec<usize> = g["dead"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|c| {
                    c.as_array()
                        .unwrap()
                        .iter()
                        .map(|b| row(b.as_i64().unwrap()))
                })
                .collect();
            assert_eq!(
                listed + dead.len(),
                case.bus.len(),
                "{name}: every bus is energized or dead"
            );
            for b in dead {
                assert_eq!(
                    (s.island[b], s.case.bus[b][VM], s.case.bus[b][VA]),
                    (0, 0.0, 0.0),
                    "{name}: dead bus {b}"
                );
            }
        }
    }
}

#[test]
fn a_single_bus_island_matches_the_closed_form() {
    // case14 bus 8 (row 7) holds the only gen on it; cut its branches so it stands alone, then give it a load and a shunt.
    // Alone, the gen holds its setpoint: VM = Vg, and the gen covers the load plus the shunt, with no branch flow:
    // PG = Pd + Gs VM^2, QG = Qd - Bs VM^2 (the shunt at VM draws Gs VM^2 MW and injects Bs VM^2 MVAr).
    let mut case = case_of("case14");
    let bus = 7;
    let num = case.bus[bus][BUS_I];
    let mut cut = 0;
    for b in case.branch.iter_mut() {
        if b[F_BUS] == num || b[T_BUS] == num {
            b[BR_STATUS] = 0.0;
            cut += 1;
        }
    }
    assert!(cut > 0);
    let (pd, qd, gs, bs) = (7.0, 3.0, 2.0, 5.0);
    case.bus[bus][PD] = pd;
    case.bus[bus][QD] = qd;
    case.bus[bus][GS] = gs;
    case.bus[bus][BS] = bs;
    let g = case
        .gen
        .iter()
        .position(|g| g[GEN_BUS] == num && g[GEN_STATUS] > 0.0)
        .unwrap();
    let vg = case.gen[g][VG];
    let s = pf::runpf(&case, &opts(None)).unwrap();
    assert!(s.success);
    assert_ne!(s.island[bus], 0, "the unit keeps the bus energized");
    assert_eq!(s.island.iter().filter(|&&i| i == s.island[bus]).count(), 1);
    let v2 = vg * vg;
    // measured 2.7e-15: gate 1e-11, about 1e-12 of the largest value (PG 9 MW)
    let near = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-11, "{what}: {a} vs {b}");
    near(s.case.bus[bus][VM], vg, "VM");
    near(s.case.gen[g][PG], pd + gs * v2, "PG");
    near(s.case.gen[g][QG], qd - bs * v2, "QG");
    for b in &s.case.branch {
        if b[F_BUS] == num || b[T_BUS] == num {
            assert_eq!([b[PF], b[QF], b[PT], b[QT]], [0.0; 4]);
        }
    }
}
