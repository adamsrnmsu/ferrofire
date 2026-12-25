//! TAMU ACTIVSg200 against the PowerWorld solved state stored in its MATPOWER file (manual: `make tamu`; the data is never
//! committed). Birchfield et al., IEEE Trans. Power Syst. 32(4), 2017, doi 10.1109/TPWRS.2016.2616385. Verification only: the
//! stored state is a PowerWorld Simulator solve (file header: "Created from ACTIV_SG_200.pwb, saved by PowerWorld Simulator,
//! version 20 Beta"), used as an independent reference with stated differences.
use ferrofire::power::analyze;
use ferrofire::power::case::*;
use ferrofire::power::pf;
use ferrofire::power::{Islands, Power};

fn load() -> Case {
    let p = std::env::var("TAMU_CASE").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/target/tamu/case_ACTIVSg200.m").into()
    });
    load_file(std::path::Path::new(&p))
        .unwrap_or_else(|e| panic!("{p}: {e} (run qa/bench/tamu/fetch.sh)"))
}

/// Worst |a - b| over a column and the row it sits at.
fn worst(a: &[f64], b: &[f64]) -> (f64, usize) {
    let mut w = (0.0, 0);
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if (x - y).abs() > w.0 {
            w = ((x - y).abs(), i);
        }
    }
    w
}

/// Worst differences of a solved case from the stored state: VM, VA (degrees), PG, QG (gens), as (value, row).
fn gaps(s: &Case, stored: &Case) -> [(f64, usize); 4] {
    let b = |c: &Case, k| c.bus.iter().map(|r| r[k]).collect::<Vec<_>>();
    let g = |c: &Case, k| c.gen.iter().map(|r| r[k]).collect::<Vec<_>>();
    [
        worst(&b(s, VM), &b(stored, VM)),
        worst(&b(s, VA), &b(stored, VA)),
        worst(&g(s, PG), &g(stored, PG)),
        worst(&g(s, QG), &g(stored, QG)),
    ]
}

/// Flat start: the stored Vm/Va/Qg are the answer, so the solver must not see them. Taps, switched-shunt Bs and limits stay as stored.
fn flat(stored: &Case) -> Case {
    let mut c = stored.clone();
    c.bus.iter_mut().for_each(|b| (b[VM], b[VA]) = (1.0, 0.0));
    c.gen.iter_mut().for_each(|g| g[QG] = 0.0);
    c
}

fn solve(c: &Case, q_lims: bool) -> Case {
    let o = pf::Opts {
        tol: 1e-10,
        max_it: 30,
        enforce_q_lims: q_lims,
        ..Default::default()
    };
    let s = pf::runpf(c, &o).unwrap();
    assert!(s.success, "no convergence (enforce_q_lims {q_lims})");
    s.case
}

/// Seeds of the input-rounding draws: 12345 is the one draw of the 2026-11-29 results, 1 to 19 show the spread around it.
const SEEDS: [u64; 20] = [
    12345, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
];

/// Pd, Qd and Pg moved by up to +-0.005 (half the file's 0.01 MW step; the file prints loads and gen outputs to two decimals), one draw per `seed`.
fn rounded_noise(c: &Case, seed: u64) -> Case {
    let mut c = c.clone();
    let mut x = seed;
    let mut u = || {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((x >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.01
    };
    c.bus
        .iter_mut()
        .for_each(|b| (b[PD], b[QD]) = (b[PD] + u(), b[QD] + u()));
    c.gen.iter_mut().for_each(|g| g[PG] += u());
    c
}

const COLS: [&str; 4] = ["VM (pu)", "VA (deg)", "PG (MW)", "QG (MVAr)"];
/// Gates, with Q limits enforced (what PowerWorld ran). Measured 2026-11-29: VM 1.4e-5, VA 9.3e-4, PG 2.9e-2, QG 6.2e-3, so about
/// 10x each. 0.005 MW of input rounding alone moves the solution by the same order (spread over `SEEDS` printed beside it); the file prints Vm
/// to 1e-7 and Va to 1e-6 deg, so the match is to 4 to 5 digits short of the print precision, consistent with the two-decimal inputs (in every column some draws move the solve by more than the gap and, except in VA, some by less: consistent, not proven).
const GATES: [f64; 4] = [1.4e-4, 1e-2, 0.3, 0.07];

#[test]
#[ignore = "manual: make tamu"]
fn activsg200_matches_its_stored_powerworld_state() {
    let stored = load();
    let f = flat(&stored);
    let on = solve(&f, true);
    let off = solve(&f, false);
    let (g_on, g_off) = (gaps(&on, &stored), gaps(&off, &stored));
    let g_noise = SEEDS.map(|seed| {
        let s = solve(&flat(&rounded_noise(&stored, seed)), true);
        let (moved, gap) = (gaps(&s, &on).map(|g| g.0), gaps(&s, &stored).map(|g| g.0));
        println!("seed {seed}: VM, VA, PG, QG moved by {moved:?}, gap to the stored state {gap:?}");
        (moved, gap)
    });
    let mut md = format!("| column | Q limits on: worst gap | gate | row | Q limits off: worst gap | 0.005 MW input noise moves the solve by, min to max of {} seeds | seeds that move it by the gap or more | seeds whose own gap to the stored state is inside the gate |\n|---|---|---|---|---|---|---|---|\n", SEEDS.len());
    let (n, mut noise_max) = (SEEDS.len(), [0.0; 4]);
    for i in 0..4 {
        let col = g_noise.map(|(moved, _)| moved[i]);
        let min = col.iter().copied().fold(f64::INFINITY, f64::min);
        noise_max[i] = col.iter().copied().fold(0.0, f64::max);
        let reach = col.iter().filter(|&&m| m >= g_on[i].0).count();
        let inside = g_noise.iter().filter(|(_, gap)| gap[i] < GATES[i]).count();
        md += &format!(
            "| {} | {:.3e} | {:.1e} | {} | {:.3e} | {:.3e} to {:.3e} | {reach} of {n} | {inside} of {n} |\n",
            COLS[i], g_on[i].0, GATES[i], g_on[i].1, g_off[i].0, min, noise_max[i]
        );
    }
    println!("{md}");
    std::fs::write(
        concat!(env!("CARGO_MANIFEST_DIR"), "/target/tamu/report.md"),
        &md,
    )
    .unwrap();
    // The Q-limit experiment must not go vacuous: VM and QG (the Q-sensitive columns) are worse with the limits off.
    for i in [0, 3] {
        assert!(
            g_off[i].0 > g_on[i].0,
            "{}: limits off {:.3e} not above limits on {:.3e}",
            COLS[i],
            g_off[i].0,
            g_on[i].0
        );
    }
    for i in 0..4 {
        assert!(
            g_on[i].0 < GATES[i],
            "{}: {:.3e} >= {:.1e} at row {}",
            COLS[i],
            g_on[i].0,
            GATES[i],
            g_on[i].1
        );
        // The docs call the gap consistent with the file's rounding: some draw must move the solve by at least the gap.
        assert!(
            noise_max[i] >= g_on[i].0,
            "{}: no seed moves the solve by the gap {:.3e} (max {:.3e})",
            COLS[i],
            g_on[i].0,
            noise_max[i]
        );
    }
}

/// Gate for the report's branch MVA against the stored branch flows (the file has no branch-flow gate before this one). Measured 2026-12-13:
/// worst gap 2.7e-2 MVA at branch row 242, the size of the PG gap above (0.029 MW) and so of the file's two-decimal rounding; gate 10x, equal to the PG gate.
const MVA_GATE: f64 = 0.3;

#[test]
#[ignore = "manual: make tamu"]
fn analysis_of_activsg200_converges_and_matches_its_stored_flows() {
    let stored = load();
    // Power supplies the device names; the case is the flat start of the other test, so the stored flows are not seen by the solver
    let mut snap = Power::new_with(stored.clone(), Islands::Fail, (false, true), &[], &[])
        .unwrap()
        .snapshot();
    snap.case = flat(&stored);
    let r = analyze::report(&snap);
    assert!(r.converged, "{:?}", r.error);
    assert_eq!(r.branches.len(), stored.branch.len());
    let mut worst = (0.0f64, 0usize);
    for (i, (b, s)) in r.branches.iter().zip(&stored.branch).enumerate() {
        let mva = s[PF].hypot(s[QF]).max(s[PT].hypot(s[QT]));
        if (b.mva - mva).abs() > worst.0 {
            worst = ((b.mva - mva).abs(), i);
        }
        // the loading of the report is the stored rating arithmetic, not a tolerance
        let want = (s[RATE_A] > 0.0).then(|| 100.0 * b.mva / s[RATE_A]);
        assert_eq!(b.loading.is_some(), want.is_some(), "row {i}");
        if let (Some(a), Some(w)) = (b.loading, want) {
            assert!((a - w).abs() < 1e-9, "row {i}: {a} vs {w}");
        }
    }
    println!("ACTIVSg200 report: worst branch MVA gap {:.3e} at row {} (gate {MVA_GATE:.1e}), {} violations", worst.0, worst.1, r.violations.len());
    assert!(
        worst.0 < MVA_GATE,
        "branch MVA gap {:.3e} at row {}",
        worst.0,
        worst.1
    );
}

#[test]
fn parse_m_skips_the_fields_activsg_files_carry() {
    let src = "function mpc = c\nmpc.version = '2';\nmpc.baseMVA = 100;\nmpc.bus = [\n\t1\t3\t0\t0\t0\t0\t1\t1.0\t0\t115\t1\t1.1\t0.9\t6.87\t0\t0\t0;\n];\nmpc.gen = [\n\t1\t10\t0\t5\t-5\t1\t100\t1\t20\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0;\n];\nmpc.branch = [\n];\nmpc.gencost = [\n\t2\t0\t0\t3\t0.1\t20\t0;\n];\nmpc.gentype = {\n\t'ST';\n};\nmpc.bus_name = {\n\t'ALPHA 1';\n};\n";
    let c = parse_m(src).unwrap();
    assert_eq!((c.bus.len(), c.gen.len(), c.branch.len()), (1, 1, 0));
    assert_eq!(c.gen[0][PG], 10.0);
}
