//! pf::lu_solve (ww-1df.49): pins the behaviour of the dense elimination so the sparse one matches it.
use ferrofire::power::lu::{order, refactor, Csc};
use ferrofire::power::pf::lu_solve;

/// Deterministic xorshift in [-1, 1).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

fn matvec(a: &[f64], n: usize, x: &[f64]) -> Vec<f64> {
    (0..n)
        .map(|i| (0..n).map(|j| a[i * n + j] * x[j]).sum())
        .collect()
}

fn assert_solves(a: &[f64], n: usize, tol: f64) {
    let mut r = Rng(0x9e3779b97f4a7c15 ^ n as u64);
    let want: Vec<f64> = (0..n).map(|_| r.next() * 10.0).collect();
    let got = lu_solve(a, n, matvec(a, n, &want)).unwrap();
    for (w, g) in want.iter().zip(&got) {
        assert!((w - g).abs() < tol, "n={n}: want {w} got {g}");
    }
}

/// Random sparse matrix, `fill` off-diagonals per row, diagonal dominant unless `dominant` is false.
fn sparse(n: usize, fill: usize, seed: u64, dominant: bool) -> Vec<f64> {
    let mut r = Rng(seed);
    let mut a = vec![0.0; n * n];
    for i in 0..n {
        for _ in 0..fill {
            let j = ((r.next() + 1.0) / 2.0 * n as f64) as usize % n;
            a[i * n + j] = r.next();
        }
        a[i * n + i] = if dominant {
            4.0 * fill as f64 + 1.0
        } else {
            0.0
        };
    }
    a
}

#[test]
fn solves_random_sparse_systems() {
    for n in 1..40 {
        assert_solves(&sparse(n, 3, 7 + n as u64, true), n, 1e-9);
    }
    assert_solves(&sparse(300, 4, 99, true), 300, 1e-9);
}

#[test]
fn pivots_when_the_diagonal_is_zero() {
    // a permuted identity plus off-diagonal noise: every diagonal entry is zero
    let n = 12;
    let mut a = sparse(n, 2, 5, false);
    for i in 0..n {
        a[i * n + (i + 5) % n] = 3.0 + i as f64;
    }
    assert_solves(&a, n, 1e-9);
    // a small diagonal under a large off-diagonal in the same column
    assert_solves(&[1e-9, 1.0, 1.0, 1.0], 2, 1e-6);
}

#[test]
fn solves_a_kkt_matrix_with_a_zero_block() {
    // [M A'; A 0], the shape of the MIPS Newton step (power::mips)
    let a = [2.0, 0.0, 1.0, 0.0, 2.0, 1.0, 1.0, 1.0, 0.0];
    let x = lu_solve(&a, 3, vec![0.0, 0.0, 1.0]).unwrap();
    for (g, w) in x.iter().zip([0.5, 0.5, -1.0]) {
        assert!((g - w).abs() < 1e-12, "{x:?}");
    }
}

#[test]
fn lu_solve_exact_takes_a_tiny_pivot() {
    // a pivot of 1e-15 of the largest entry: below the 1e-13 of `lu_solve`
    let a = [1e3, 0.0, 0.0, 1e-12];
    assert!(lu_solve(&a, 2, vec![1.0, 1.0]).is_err());
    let x = ferrofire::power::lu::lu_solve_exact(&a, 2, vec![1.0, 1.0]).unwrap();
    assert_eq!(x, [1e-3, 1e12]);
    // a zero pivot is still singular
    let e = ferrofire::power::lu::lu_solve_exact(&[1.0, 1.0, 1.0, 1.0], 2, vec![1.0, 1.0]);
    assert_eq!(e.unwrap_err(), "singular matrix");
    // an infinite entry and an empty column: an error, not a panic
    let e =
        ferrofire::power::lu::lu_solve_exact(&[f64::INFINITY, 0.0, 0.0, 0.0], 2, vec![1.0, 1.0]);
    assert_eq!(e.unwrap_err(), "singular matrix");
}

#[test]
fn solves_a_network_like_matrix() {
    // laplacian of a 20 x 20 grid plus a shift: the shape of the reduced B matrix
    let w = 20;
    let n = w * w;
    let mut a = vec![0.0; n * n];
    for i in 0..n {
        for j in [i + 1, i + w]
            .into_iter()
            .filter(|&j| j < n && (j != i + 1 || j % w != 0))
        {
            a[i * n + j] = -1.0;
            a[j * n + i] = -1.0;
            a[i * n + i] += 1.0;
            a[j * n + j] += 1.0;
        }
        a[i * n + i] += 0.1;
    }
    assert_solves(&a, n, 1e-7);
}

#[test]
fn nothing_to_solve() {
    assert_eq!(lu_solve(&[], 0, vec![]).unwrap(), Vec::<f64>::new());
    assert_eq!(lu_solve(&[4.0], 1, vec![2.0]).unwrap(), vec![0.5]);
}

#[test]
fn singular_matrices_fail() {
    let sing = |a: Vec<f64>, n: usize| {
        let e = lu_solve(&a, n, vec![1.0; n]).unwrap_err();
        assert_eq!(e, "singular matrix");
    };
    sing(vec![0.0; 9], 3); // all zero
    sing(vec![1.0, 2.0, 2.0, 4.0], 2); // dependent rows
    sing(vec![1.0, 0.0, 0.0, 0.0], 2); // zero column
    sing(vec![1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 3); // zero row
    sing(vec![1.0, 1.0, 1.0, 1.0 + 1e-15], 2); // below 1e-13 of the largest entry
    sing(vec![f64::NAN, 0.0, 0.0, f64::NAN], 2);
    let mut a = sparse(30, 3, 3, true);
    for j in 0..30 {
        a[29 * 30 + j] = a[28 * 30 + j]; // duplicate row inside a bigger matrix
    }
    sing(a, 30);
}

#[test]
fn a_pivot_just_above_the_threshold_solves() {
    // the second pivot is 1e-12 of the scale: above 1e-13, so no error
    assert!(lu_solve(&[1.0, 1.0, 1.0, 1.0 + 1e-12], 2, vec![1.0, 1.0]).is_ok());
}

fn solve_sparse(c: &Csc, b: Vec<f64>) -> Result<Vec<f64>, String> {
    Ok(refactor(&order(c), c)?.solve(b))
}

#[test]
fn sparse_matches_dense() {
    for k in 0..30usize {
        let n = 1 + k * 10 + k % 7;
        let a = sparse(n, 3, 1000 + k as u64, true);
        let c = Csc::from_dense(&a, n);
        let b: Vec<f64> = (0..n).map(|i| (i % 5) as f64 - 2.0).collect();
        let want = lu_solve(&a, n, b.clone()).unwrap();
        let got = solve_sparse(&c, b).unwrap();
        for (w, g) in want.iter().zip(&got) {
            assert!((w - g).abs() < 1e-12, "n={n}: want {w} got {g}");
        }
        let f = refactor(&order(&c), &c).unwrap();
        assert!(f.nnz() >= n && f.nnz() <= n * n, "nnz {}", f.nnz());
    }
}

/// Symmetric tree-plus-chords matrix on `n` nodes, values scaled by `s`; `skip` drops those off-diagonal pairs.
fn net(n: usize, s: f64, skip: &[(usize, usize)]) -> Csc {
    let mut a = vec![0.0; n * n];
    for i in 1..n {
        for j in [i / 2, i.saturating_sub(3)] {
            if skip.contains(&(j, i)) {
                continue;
            }
            a[i * n + j] = -s;
            a[j * n + i] = -s;
            a[i * n + i] += s;
            a[j * n + j] += s;
        }
    }
    for i in 0..n {
        a[i * n + i] += 0.5 * s + 1.0;
    }
    Csc::from_dense(&a, n)
}

fn residual(c: &Csc, x: &[f64], b: &[f64]) -> f64 {
    let mut r: Vec<f64> = b.iter().map(|v| -v).collect();
    for (j, xj) in x.iter().enumerate() {
        for e in c.ptr[j]..c.ptr[j + 1] {
            r[c.idx[e]] += c.val[e] * xj;
        }
    }
    r.iter().fold(0.0f64, |m, v| m.max(v.abs()))
}

#[test]
fn refactor_reuses_one_order() {
    let n = 60;
    let o = order(&net(n, 1.0, &[]));
    let b: Vec<f64> = (0..n).map(|i| 1.0 + i as f64).collect();
    for v in 0..41 {
        let c = net(n, 0.5 + v as f64 * 0.37, &[]);
        let x = refactor(&o, &c).unwrap().solve(b.clone());
        assert!(residual(&c, &x, &b) < 1e-9, "variant {v}");
    }
}

#[test]
fn order_survives_removed_entries() {
    let n = 60;
    let o = order(&net(n, 1.0, &[]));
    let b: Vec<f64> = (0..n).map(|i| 1.0 + i as f64).collect();
    for skip in [
        vec![(1, 2)],
        vec![(1, 3), (5, 10)],
        vec![(2, 4), (3, 7), (10, 21)],
    ] {
        let c = net(n, 1.0, &skip);
        let x = refactor(&o, &c).unwrap().solve(b.clone());
        assert!(residual(&c, &x, &b) < 1e-9, "{skip:?}");
    }
}

#[test]
fn complex_expansion_solves() {
    // Y = [[2+j, -1, 0], [-1, 3, -j], [0, -j, 2]], x = [1, j, 1+j]  =>  b = [2, 2j, 3+2j]
    let e = [
        (0, 0, 2.0, 1.0),
        (0, 1, -1.0, 0.0),
        (1, 0, -1.0, 0.0),
        (1, 1, 1.0, 0.0), // 1 + 2 on the diagonal: a repeat adds
        (1, 1, 2.0, 0.0),
        (1, 2, 0.0, -1.0),
        (2, 1, 0.0, -1.0),
        (2, 2, 2.0, 0.0),
    ];
    let c = Csc::from_complex(3, &e);
    let x = solve_sparse(&c, vec![2.0, 0.0, 0.0, 2.0, 3.0, 2.0]).unwrap();
    for (g, w) in x.iter().zip([1.0, 0.0, 0.0, 1.0, 1.0, 1.0]) {
        assert!((g - w).abs() < 1e-12, "{x:?}");
    }
}

#[test]
fn singular_sparse_is_an_error() {
    let zero_col = Csc::from_dense(&[1.0, 0.0, 0.0, 0.0], 2);
    assert_eq!(
        solve_sparse(&zero_col, vec![1.0; 2]).unwrap_err(),
        "singular matrix"
    );
    // a connected block with no shunt: a pure laplacian
    let n = 5;
    let mut a = vec![0.0; n * n];
    for i in 1..n {
        a[i * n + i - 1] = -1.0;
        a[(i - 1) * n + i] = -1.0;
        a[i * n + i] += 1.0;
        a[(i - 1) * n + i - 1] += 1.0;
    }
    let c = Csc::from_dense(&a, n);
    assert_eq!(
        solve_sparse(&c, vec![1.0; n]).unwrap_err(),
        "singular matrix"
    );
}

/// A radial tree of 3-phase buses, 3x3 coupled line blocks, a shunt on every node: `nodes` complex nodes.
fn feeder(nodes: usize) -> Vec<(usize, usize, f64, f64)> {
    let mut e = vec![];
    let mut r = Rng(42);
    for i in 0..nodes {
        e.push((i, i, 0.01 + 0.01 * (r.next() + 1.0), 0.005));
    }
    for bus in 1..nodes / 3 {
        let parent = if bus % 7 == 0 { bus / 2 } else { bus - 1 };
        for pa in 0..3 {
            for ph in 0..3 {
                let (i, j) = (3 * bus + pa, 3 * parent + ph);
                let (g, b) = if pa == ph { (-8.0, 6.0) } else { (-0.5, 0.4) };
                e.extend([(i, j, g, b), (j, i, g, b), (i, i, -g, -b), (j, j, -g, -b)]);
            }
        }
    }
    e
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1]
}

fn trial(name: &str, nc: usize, e: &[(usize, usize, f64, f64)]) {
    use std::time::Instant;
    let c = Csc::from_complex(nc, e);
    let t = Instant::now();
    let o = order(&c);
    println!(
        "{name}: n={} nnz(A)={} order {:.1} ms",
        c.n,
        c.idx.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    let mut rt = vec![];
    let mut f = None;
    for _ in 0..50 {
        let t = Instant::now();
        f = Some(refactor(&o, &c).unwrap());
        rt.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let f = f.unwrap();
    let b: Vec<f64> = (0..c.n).map(|i| ((i * 7) % 13) as f64 - 6.0).collect();
    let mut st = vec![];
    let mut x = vec![];
    for _ in 0..500 {
        let t = Instant::now();
        x = f.solve(b.clone());
        st.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let rel = residual(&c, &x, &b) / b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    println!(
        "{name}: refactor ms p50 {:.3} p99 {:.3} max {:.3}; solve ms p50 {:.4} p99 {:.4} max {:.4}; nnz(L+U) {}; residual {rel:.2e}",
        pct(&mut rt.clone(), 0.5), pct(&mut rt.clone(), 0.99), pct(&mut rt, 1.0),
        pct(&mut st.clone(), 0.5), pct(&mut st.clone(), 0.99), pct(&mut st, 1.0), f.nnz()
    );
    assert!(rel < 1e-9);
}

#[test]
#[ignore = "manual measurement: needs target/ieee8500/Y.txt from qa/bench/ieee8500/export_y.sh"]
fn lu_feeder_scale() {
    trial("synthetic 8531", 8531, &feeder(8531));
    // made by qa/bench/ieee8500/export_y.sh; a missing file fails the trial instead of skipping the real 8500
    let path = std::env::var("FF_Y8500").unwrap_or("target/ieee8500/Y.txt".into());
    {
        let t = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{path}: {e}; run qa/bench/ieee8500/export_y.sh"));
        let mut l = t.lines();
        let nc: usize = l
            .next()
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let e: Vec<_> = l
            .map(|s| {
                let v: Vec<&str> = s.split_whitespace().collect();
                (
                    v[0].parse().unwrap(),
                    v[1].parse().unwrap(),
                    v[2].parse().unwrap(),
                    v[3].parse().unwrap(),
                )
            })
            .collect();
        trial("panel Y.txt", nc, &e);
    }
}
