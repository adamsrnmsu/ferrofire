//! MIPS (`mips::mips`, `mips::qps_mips`) against MATPOWER 8.1 `mips` and `qps_mips`, run in GNU Octave by
//! `make golden-opf-committed` (tests/golden/gen_opf.m) on the problems of `t_mips.m` and `t_qps_mips.m`. Each test also
//! checks the expected values of the MATPOWER test at its digits. A missing golden is a failure, not a skip.
use ferrofire::power::mips::*;
use serde_json::Value;
use std::path::PathBuf;

/// x, f and every multiplier: 10x the largest difference measured over the converged problems.
const MIPS_GATE: f64 = 1.1e-12; // measured 1.07e-13 (nl4)
const INF: f64 = f64::INFINITY;

fn golden() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/committed/opf_mips.json");
    serde_json::from_str(
        &std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("{}: {e} (run `make golden-opf-committed`)", p.display())),
    )
    .unwrap()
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
/// `got` within `10^-digits` of `want`, as MATPOWER `t_is`.
fn is(got: &[f64], want: &[f64], digits: i32) {
    let d = worst(got, want);
    assert!(d < 10f64.powi(-digits), "got {got:?} want {want:?}");
}

/// Exit, iterations and, for a converged problem, x, f and the six multiplier vectors against the golden.
fn check(name: &str, s: &Solution) {
    let g = golden();
    let p = g["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap()
        .clone();
    let exit = match p["eflag"].as_i64().unwrap() {
        1 => Exit::Converged,
        0 => Exit::MaxIterations,
        _ => Exit::NumericallyFailed,
    };
    assert_eq!(
        (s.exit, s.iterations),
        (exit, p["iterations"].as_u64().unwrap() as usize),
        "{name}"
    );
    if exit != Exit::Converged {
        return;
    }
    let l = &s.lambda;
    let w = &p["lambda"];
    let d = [
        worst(&s.x, &nums(&p["x"])),
        (s.f - p["f"].as_f64().unwrap()).abs(),
        worst(&l.mu_l, &nums(&w["mu_l"])),
        worst(&l.mu_u, &nums(&w["mu_u"])),
        worst(&l.lower, &nums(&w["lower"])),
        worst(&l.upper, &nums(&w["upper"])),
        worst(&l.eqnonlin, &nums(&w["eqnonlin"])),
        worst(&l.ineqnonlin, &nums(&w["ineqnonlin"])),
    ];
    assert!(d.iter().all(|&e| e < MIPS_GATE), "{name}: {d:?}");
}

fn lin(a: Rows, l: Vec<f64>, u: Vec<f64>, xmin: Vec<f64>, xmax: Vec<f64>, x0: Vec<f64>) -> Lin {
    Lin {
        a,
        l,
        u,
        xmin,
        xmax,
        x0,
    }
}
/// No linear rows and no bounds.
fn free(x0: Vec<f64>) -> Lin {
    let n = x0.len();
    lin(vec![], vec![], vec![], vec![-INF; n], vec![INF; n], x0)
}
fn dense(rows: &[&[f64]]) -> Rows {
    rows.iter()
        .map(|r| r.iter().cloned().enumerate().collect())
        .collect()
}
fn quad(h: &[f64], c: &[f64], x: &[f64]) -> (f64, Vec<f64>) {
    let n = x.len();
    let hx: Vec<f64> = (0..n)
        .map(|i| (0..n).map(|j| h[i * n + j] * x[j]).sum())
        .collect();
    let f = (0..n).map(|i| 0.5 * x[i] * hx[i] + c[i] * x[i]).sum();
    (f, hx.iter().zip(c).map(|(a, b)| a + b).collect())
}
const H3: [f64; 9] = [5.0, -2.0, -1.0, -2.0, 4.0, 3.0, -1.0, 3.0, 5.0];
const C3: [f64; 3] = [2.0, -35.0, -47.0];
const H4: [f64; 16] = [
    1003.1, 4.3, 6.3, 5.9, 4.3, 2.2, 2.1, 3.9, 6.3, 2.1, 3.5, 4.8, 5.9, 3.9, 4.8, 10.0,
];
fn qp4_lin() -> Lin {
    lin(
        dense(&[&[1.0, 1.0, 1.0, 1.0], &[0.17, 0.11, 0.10, 0.18]]),
        vec![1.0, 0.10],
        vec![1.0, INF],
        vec![0.0; 4],
        vec![INF; 4],
        vec![1.0, 0.0, 0.0, 1.0],
    )
}
fn qps_opts() -> Opts {
    Opts {
        comptol: 1e-8,
        ..Opts::default()
    }
}

#[test]
fn banana_matches_matpower() {
    let a = 100.0;
    let f = |x: &[f64]| {
        let f = a * (x[1] - x[0] * x[0]).powi(2) + (1.0 - x[0]).powi(2);
        let df = vec![
            4.0 * a * (x[0].powi(3) - x[0] * x[1]) + 2.0 * x[0] - 2.0,
            2.0 * a * (x[1] - x[0] * x[0]),
        ];
        (f, df)
    };
    let hess = |x: &[f64], _: &[f64], _: &[f64]| {
        let d = 4.0 * a;
        vec![
            d * (3.0 * x[0] * x[0] - x[1] + 0.5 / a),
            -d * x[0],
            -d * x[0],
            d * 0.5,
        ]
    };
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin: free(vec![-1.9, 2.0]),
        },
        &Opts::default(),
    );
    check("banana", &s);
    is(&s.x, &[1.0, 1.0], 13);
    is(&[s.f], &[0.0], 13);
    assert!(s.lambda.mu_l.is_empty() && s.lambda.mu_u.is_empty());
    is(&s.lambda.lower, &[0.0; 2], 13);
    is(&s.lambda.upper, &[0.0; 2], 13);
}

#[test]
fn quad3_matches_matpower() {
    let f = |x: &[f64]| {
        let (f, df) = quad(&H3, &C3, x);
        (f + 5.0, df)
    };
    let hess = |_: &[f64], _: &[f64], _: &[f64]| H3.to_vec();
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin: free(vec![0.0; 3]),
        },
        &Opts::default(),
    );
    check("quad3", &s);
    is(&s.x, &[3.0, 5.0, 7.0], 13);
    is(&[s.f], &[-244.0], 13);
    is(&s.lambda.lower, &[0.0; 3], 13);
    is(&s.lambda.upper, &[0.0; 3], 13);
}

/// The expected values of the 4-d QP, in t_mips.m and t_qps_mips.m alike.
fn qp4_expected(s: &Solution) {
    is(&s.x, &[0.0, 2.8 / 3.0, 0.2 / 3.0, 0.0], 6);
    is(&[s.f], &[3.29 / 3.0], 6);
    is(&s.lambda.mu_l, &[6.58 / 3.0, 0.0], 6);
    is(&s.lambda.mu_u, &[0.0, 0.0], 13);
    is(&s.lambda.lower, &[2.24, 0.0, 0.0, 1.7667], 4);
    is(&s.lambda.upper, &[0.0; 4], 13);
}

#[test]
fn qp4_matches_matpower() {
    let f = |x: &[f64]| quad(&H4, &[0.0; 4], x);
    let hess = |_: &[f64], _: &[f64], _: &[f64]| H4.to_vec();
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin: qp4_lin(),
        },
        &Opts::default(),
    );
    check("qp4", &s);
    qp4_expected(&s);
}

#[test]
fn nl2_matches_matpower() {
    let f = |x: &[f64]| (-x[0] - x[1], vec![-1.0, -1.0]);
    let gh = |x: &[f64]| {
        let r = x[0] * x[0] + x[1] * x[1];
        let dh = vec![
            vec![(0, -2.0 * x[0]), (1, -2.0 * x[1])],
            vec![(0, 2.0 * x[0]), (1, 2.0 * x[1])],
        ];
        (vec![1.0 - r, r - 2.0], vec![], dh, vec![])
    };
    let hess = |_: &[f64], _: &[f64], mu: &[f64]| {
        let d = 2.0 * (mu[1] - mu[0]);
        vec![d, 0.0, 0.0, d]
    };
    let l = lin(
        vec![],
        vec![],
        vec![],
        vec![0.0; 2],
        vec![INF; 2],
        vec![1.1, 0.0],
    );
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: Some(&gh),
            lin: l,
        },
        &Opts::default(),
    );
    check("nl2", &s);
    is(&s.x, &[1.0, 1.0], 6);
    is(&[s.f], &[-2.0], 6);
    is(&s.lambda.ineqnonlin, &[0.0, 0.5], 6);
    assert!(s.lambda.mu_l.is_empty() && s.lambda.mu_u.is_empty());
    is(&s.lambda.lower, &[0.0; 2], 13);
    is(&s.lambda.upper, &[0.0; 2], 13);
}

#[test]
fn nl3_matches_matpower() {
    let f = |x: &[f64]| (-x[0] * x[1] - x[1] * x[2], vec![-x[1], -x[0] - x[2], -x[1]]);
    let gh = |x: &[f64]| {
        let (a, b, c) = (x[0] * x[0], x[1] * x[1], x[2] * x[2]);
        let dh = vec![
            vec![(0, 2.0 * x[0]), (1, -2.0 * x[1]), (2, 2.0 * x[2])],
            vec![(0, 2.0 * x[0]), (1, 2.0 * x[1]), (2, 2.0 * x[2])],
        ];
        (vec![a - b + c - 2.0, a + b + c - 10.0], vec![], dh, vec![])
    };
    let hess = |_: &[f64], _: &[f64], mu: &[f64]| {
        let (p, m) = (2.0 * (mu[0] + mu[1]), 2.0 * (mu[1] - mu[0]));
        vec![p, -1.0, 0.0, -1.0, m, -1.0, 0.0, -1.0, p]
    };
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: Some(&gh),
            lin: free(vec![1.0, 1.0, 0.0]),
        },
        &Opts::default(),
    );
    check("nl3", &s);
    is(&s.x, &[1.58113883, 2.23606798, 1.58113883], 6);
    is(&[s.f], &[-5.0 * 2f64.sqrt()], 6);
    is(&s.lambda.ineqnonlin, &[0.0, 2f64.sqrt() / 2.0], 7);
    is(&s.lambda.lower, &[0.0; 3], 13);
    is(&s.lambda.upper, &[0.0; 3], 13);
}

#[test]
fn nl4_matches_matpower() {
    let d2f = |x: &[f64]| {
        let s = 2.0 * x[0] + x[1] + x[2];
        vec![
            2.0 * x[3],
            x[3],
            x[3],
            s,
            x[3],
            0.0,
            0.0,
            x[0],
            x[3],
            0.0,
            0.0,
            x[0],
            s,
            x[0],
            x[0],
            0.0,
        ]
    };
    let f = |x: &[f64]| {
        let s = x[0] + x[1] + x[2];
        let df = vec![
            x[0] * x[3] + x[3] * s,
            x[0] * x[3],
            x[0] * x[3] + 1.0,
            x[0] * s,
        ];
        (x[0] * x[3] * s + x[2], df)
    };
    let gh = |x: &[f64]| {
        let p: f64 = x.iter().product();
        let g = x.iter().map(|v| v * v).sum::<f64>() - 40.0;
        let dg = vec![x.iter().map(|v| 2.0 * v).enumerate().collect()];
        let dh = vec![x.iter().map(|v| -p / v).enumerate().collect()];
        (vec![25.0 - p], vec![g], dh, dg)
    };
    let hess = |x: &[f64], lam: &[f64], mu: &[f64]| {
        let mut h = d2f(x);
        for i in 0..4 {
            for j in 0..4 {
                h[i * 4 + j] += if i == j {
                    2.0 * lam[0]
                } else {
                    -mu[0]
                        * (0..4)
                            .filter(|&k| k != i && k != j)
                            .map(|k| x[k])
                            .product::<f64>()
                };
            }
        }
        h
    };
    let l = lin(
        vec![],
        vec![],
        vec![],
        vec![1.0; 4],
        vec![5.0; 4],
        vec![1.0, 5.0, 5.0, 1.0],
    );
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: Some(&gh),
            lin: l,
        },
        &Opts::default(),
    );
    check("nl4", &s);
    is(&s.x, &[1.0, 4.7429994, 3.8211503, 1.3794082], 6);
    is(&[s.f], &[17.0140173], 6);
    is(&s.lambda.eqnonlin, &[0.1614686], 5);
    is(&s.lambda.ineqnonlin, &[0.55229366], 5);
    is(&s.lambda.lower, &[1.08787121024, 0.0, 0.0, 0.0], 5);
    is(&s.lambda.upper, &[0.0; 4], 7);
}

#[test]
fn lp3_matches_matpower() {
    let l = lin(
        dense(&[&[1.0, -1.0, 1.0], &[-3.0, -2.0, -4.0], &[3.0, 2.0, 0.0]]),
        vec![-INF, -42.0, -INF],
        vec![20.0, INF, 30.0],
        vec![0.0; 3],
        vec![INF; 3],
        vec![0.0; 3],
    );
    let s = qps_mips(&[], &[-5.0, -4.0, -6.0], l, &qps_opts());
    check("lp3", &s);
    is(&s.x, &[0.0, 15.0, 3.0], 6);
    is(&[s.f], &[-78.0], 6);
    is(&s.lambda.mu_l, &[0.0, 1.5, 0.0], 9);
    is(&s.lambda.mu_u, &[0.0, 0.0, 0.5], 9);
    is(&s.lambda.lower, &[1.0, 0.0, 0.0], 9);
    is(&s.lambda.upper, &[0.0; 3], 9);
}

#[test]
fn qp2_matches_matpower() {
    let l = lin(
        dense(&[&[1.0, 1.0], &[-1.0, 2.0], &[2.0, 1.0]]),
        vec![-INF; 3],
        vec![2.0, 2.0, 3.0],
        vec![0.0; 2],
        vec![INF; 2],
        vec![0.0; 2],
    );
    let s = qps_mips(&[1.0, -1.0, -1.0, 2.0], &[-2.0, -6.0], l, &qps_opts());
    check("qp2", &s);
    is(&s.x, &[2.0 / 3.0, 4.0 / 3.0], 7);
    is(&[s.f], &[-74.0 / 9.0], 6);
    is(&s.lambda.mu_l, &[0.0; 3], 13);
    is(&s.lambda.mu_u, &[28.0 / 9.0, 4.0 / 9.0, 0.0], 4);
    is(&s.lambda.lower, &[0.0; 2], 7);
    is(&s.lambda.upper, &[0.0; 2], 13);
}

#[test]
fn infeasible_matches_matpower() {
    let l = lin(
        dense(&[&[1.0, 1.0]]),
        vec![-INF],
        vec![-1.0],
        vec![0.0; 2],
        vec![INF; 2],
        vec![0.0; 2],
    );
    let s = qps_mips(&[], &[1.0, 1.0], l, &qps_opts());
    check("infeasible", &s);
}

#[test]
fn unbounded_matches_matpower() {
    let l = lin(vec![], vec![], vec![], vec![0.0], vec![INF], vec![0.0]);
    let s = qps_mips(&[], &[-1.0], l, &qps_opts());
    check("unbounded", &s);
}

#[test]
fn cycle_matches_matpower() {
    // Newton on x^3 - 2x + 2 from 0 goes 0, 1, 0, ...: MIPS stops at MAX_IT
    let f = |x: &[f64]| {
        let x = x[0];
        (
            x.powi(4) / 4.0 - x * x + 2.0 * x,
            vec![x.powi(3) - 2.0 * x + 2.0],
        )
    };
    let hess = |x: &[f64], _: &[f64], _: &[f64]| vec![3.0 * x[0] * x[0] - 2.0];
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin: free(vec![0.0]),
        },
        &Opts::default(),
    );
    check("cycle", &s);
    assert_eq!(s.iterations, MAX_IT);
}

#[test]
fn big_step_matches_matpower() {
    // the first Newton step is exactly MAX_STEPSIZE (1e10) long, and mips.m takes it
    let s = qps_mips(&[1.0], &[-1e10], free(vec![0.0]), &Opts::default());
    check("big_step", &s);
    is(&s.x, &[1e10], 13);
}

#[test]
fn a_nan_step_stops_at_the_last_point() {
    let f = |_: &[f64]| (0.0, vec![f64::NAN]);
    let hess = |_: &[f64], _: &[f64], _: &[f64]| vec![1.0];
    let s = mips(
        &Nlp {
            f: &f,
            hess: &hess,
            gh: None,
            lin: free(vec![2.0]),
        },
        &Opts::default(),
    );
    assert_eq!(
        (s.exit, s.iterations, s.x),
        (Exit::NumericallyFailed, 1, vec![2.0])
    );
}

#[test]
fn the_goldens_come_from_the_legacy_core() {
    let g = golden();
    let root = env!("CARGO_MANIFEST_DIR");
    let docker = std::fs::read_to_string(format!("{root}/infra/docker/octave/Dockerfile")).unwrap();
    let from = docker
        .lines()
        .find_map(|l| l.strip_prefix("FROM "))
        .unwrap();
    assert_eq!(
        g["tool"],
        "MATPOWER 1a828c7af590714499284e36ee9c81273388c594"
    );
    assert_eq!(g["octave"], "9.4.0");
    assert_eq!(g["image"], from);
    assert_eq!(g["core"], "legacy");
}
