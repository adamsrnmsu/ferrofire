//! Power flow of the 39-bus and 68-bus IEEE PES TR-18 small-signal benchmarks against the published solutions (manual:
//! `make tr18`; no licence is stated, so the data is never committed). Power flow only: the dynamics are not checked.
//! tests/golden/gen_tr18.py builds target/tr18/ from the published files and says which table each number comes from.
use ferrofire::power::case::*;
use ferrofire::power::pf;

const COLS: [&str; 4] = ["|V| (pu)", "angle (deg)", "Pg (MW)", "Qg (MVAr)"];

fn file(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/tr18")
        .join(name)
}

fn solve(n: &str) -> Case {
    let p = file(&format!("case{n}.m"));
    let case = load_file(&p).unwrap_or_else(|e| panic!("{e} (run make tr18)"));
    let o = pf::Opts {
        tol: 1e-10,
        max_it: 30,
        ..Default::default()
    };
    let s = pf::runpf(&case, &o).unwrap();
    assert!(s.success, "case{n}: no convergence");
    s.case
}

/// Worst |solved - published| of each column and the bus it sits at. `nan` in the file means the bus has no unit.
fn gaps(s: &Case, sol: &str) -> [(f64, f64); 4] {
    let text = std::fs::read_to_string(file(sol)).unwrap();
    let mut w = [(0.0, 0.0); 4];
    let mut seen = [0; 4];
    for line in text.lines() {
        let x: Vec<f64> = line
            .split_whitespace()
            .map(|c| c.parse().unwrap())
            .collect();
        let bus = s.bus.iter().find(|b| b[BUS_I] == x[0]).unwrap();
        let unit = s.gen.iter().find(|g| g[GEN_BUS] == x[0]);
        let got = [
            Some(bus[VM]),
            Some(bus[VA]),
            unit.map(|g| g[PG]),
            unit.map(|g| g[QG]),
        ];
        for i in 0..4 {
            if x[i + 1].is_nan() {
                continue;
            }
            let d = (got[i].unwrap() - x[i + 1]).abs();
            seen[i] += 1;
            if d >= w[i].0 {
                w[i] = (d, x[0]);
            }
        }
    }
    // every bus and every unit is compared, so a short file cannot pass
    assert_eq!(seen, [s.bus.len(), s.bus.len(), s.gen.len(), s.gen.len()]);
    w
}

/// Gates on |V|, angle, Pg and Qg: half the last printed digit of each table. y0.csv holds 8 digits; its gates are about 2 to 3
/// times half the last one.
const TABLE9: [f64; 4] = [5e-5, 5e-3, 5e-3, 5e-3];
const Y0: [f64; 4] = [1e-7, 1e-5, 1e-4, 1e-4];
const TABLE1: [f64; 4] = [5e-5, 5e-5, 5e-3, 5e-3];

/// (case, solution file, what it is, gate). No gate: the report's input Tables 6 and 8 print the reactive load of bus 24
/// 0.2 MVAr away from the load its own solution used (Table 9), so those inputs cannot reproduce it.
const RUNS: [(&str, &str, &str, Option<[f64; 4]>); 5] = [
    (
        "39",
        "sol39.txt",
        "39-bus, inputs of Tables 7 and 8, vs Table 9",
        None,
    ),
    (
        "39",
        "sol39_y0.txt",
        "39-bus, inputs of Tables 7 and 8, vs y0.csv",
        None,
    ),
    (
        "39t9",
        "sol39.txt",
        "39-bus, loads of Table 9, vs Table 9",
        Some(TABLE9),
    ),
    (
        "39t9",
        "sol39_y0.txt",
        "39-bus, loads of Table 9, vs y0.csv",
        Some(Y0),
    ),
    (
        "68",
        "sol68.txt",
        "68-bus, data16m_benchmark.m, vs Table 1",
        Some(TABLE1),
    ),
];

#[test]
#[ignore = "manual: make tr18"]
fn tr18_power_flows_match_the_published_solutions() {
    let mut md = format!(
        "| network and source | {} |\n|---|---|---|---|---|\n",
        COLS.join(" | ")
    );
    let got = RUNS.map(|(n, sol, what, _)| {
        let g = gaps(&solve(n), sol);
        md += &format!("| {what} |");
        g.iter()
            .for_each(|(d, bus)| md += &format!(" {d:.2e} (bus {bus}) |"));
        md += "\n";
        g
    });
    println!("{md}");
    std::fs::write(file("report.md"), &md).unwrap();
    for ((_, _, what, gate), g) in RUNS.iter().zip(got) {
        let Some(gate) = gate else {
            // the gap the docs explain by the bus 24 load must still be there
            assert!(g[3].0 > TABLE9[3], "{what}: Qg gap gone, {:.3e}", g[3].0);
            continue;
        };
        for i in 0..4 {
            assert!(
                g[i].0 <= gate[i],
                "{what}, {}: {:.3e} > {:.1e} at bus {}",
                COLS[i],
                g[i].0,
                gate[i],
                g[i].1
            );
        }
    }
}
