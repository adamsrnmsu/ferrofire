//! Sparse LU for the power flow: Gilbert-Peierls left-looking factorisation (as in CSparse `cs_lu`) with partial
//! pivoting, columns taken in minimum-degree order of the pattern of A + A^T. The Jacobian and the reduced B matrix
//! follow the network graph, so fill stays near-linear where the dense elimination is O(n^3).

/// Column order: repeatedly eliminate the vertex of least degree (lowest index on ties) in the graph of A + A^T,
/// joining its neighbours. Adjacency is a bit matrix, so joining is a row OR.
fn min_degree(n: usize, cols: &[Vec<usize>]) -> Vec<usize> {
    let w = n.div_ceil(64);
    let mut adj = vec![0u64; n * w];
    for (j, rows) in cols.iter().enumerate() {
        for &i in rows.iter().filter(|&&i| i != j) {
            adj[i * w + j / 64] |= 1 << (j % 64);
            adj[j * w + i / 64] |= 1 << (i % 64);
        }
    }
    let row_deg = |adj: &[u64], v: usize| -> usize {
        adj[v * w..(v + 1) * w]
            .iter()
            .map(|x| x.count_ones() as usize)
            .sum()
    };
    let mut deg: Vec<usize> = (0..n).map(|v| row_deg(&adj, v)).collect();
    let mut order = Vec::with_capacity(n);
    for _ in 0..n {
        let v = (0..n).min_by_key(|&v| deg[v]).unwrap();
        deg[v] = usize::MAX;
        let rv: Vec<u64> = adj[v * w..(v + 1) * w].to_vec();
        for u in (0..n).filter(|&u| rv[u / 64] >> (u % 64) & 1 == 1) {
            for (k, bits) in rv.iter().enumerate() {
                adj[u * w + k] |= bits;
            }
            adj[u * w + u / 64] &= !(1 << (u % 64));
            adj[u * w + v / 64] &= !(1 << (v % 64));
            deg[u] = row_deg(&adj, u);
        }
        order.push(v);
    }
    order
}

/// Sparse columns, flat: column `k` is `idx[ptr[k]..ptr[k + 1]]` with values `val[..]` at the same positions.
struct Cols {
    ptr: Vec<usize>,
    idx: Vec<usize>,
    val: Vec<f64>,
}

impl Cols {
    fn new() -> Self {
        Cols {
            ptr: vec![0],
            idx: vec![],
            val: vec![],
        }
    }
    fn col(&self, k: usize) -> std::ops::Range<usize> {
        self.ptr[k]..self.ptr[k + 1]
    }
    fn close(&mut self) {
        self.ptr.push(self.idx.len());
    }
}

/// Rows reachable from `start` through the columns of L (a row pivoted at step j leads to the rows of L's column j),
/// appended to `post` in depth-first post-order. `seen[i] == stamp` marks visited rows.
fn reach(
    start: usize,
    (l, pinv): (&Cols, &[usize]),
    (seen, stamp): (&mut [usize], usize),
    (stack, post): (&mut Vec<(usize, usize)>, &mut Vec<usize>),
) {
    if seen[start] == stamp {
        return;
    }
    seen[start] = stamp;
    stack.push((start, 0));
    while let Some(&(i, c)) = stack.last() {
        let kids = if pinv[i] == usize::MAX {
            0..0
        } else {
            l.col(pinv[i])
        };
        match l.idx[kids.start + c..kids.end]
            .iter()
            .position(|&r| seen[r] != stamp)
        {
            Some(d) => {
                let r = l.idx[kids.start + c + d];
                seen[r] = stamp;
                stack.last_mut().unwrap().1 = c + d + 1;
                stack.push((r, 0));
            }
            None => {
                post.push(i);
                stack.pop();
            }
        }
    }
}

/// Compressed sparse columns of a square matrix: column `k` is `idx[ptr[k]..ptr[k + 1]]` (row numbers, ascending)
/// with values `val[..]` at the same positions.
pub struct Csc {
    pub n: usize,
    pub ptr: Vec<usize>,
    pub idx: Vec<usize>,
    pub val: Vec<f64>,
}

impl Csc {
    /// The nonzeros of dense row-major `a` (n x n).
    pub fn from_dense(a: &[f64], n: usize) -> Csc {
        let mut c = Csc {
            n,
            ptr: vec![0],
            idx: vec![],
            val: vec![],
        };
        for j in 0..n {
            for i in (0..n).filter(|&i| a[i * n + j] != 0.0) {
                c.idx.push(i);
                c.val.push(a[i * n + j]);
            }
            c.ptr.push(c.idx.len());
        }
        c
    }

    /// The real expansion of a complex `nc` x `nc` matrix given as `(row, col, re, im)` entries (repeats add):
    /// `[[G, -B], [B, G]]` with complex index `i` at rows `2i` (re) and `2i + 1` (im).
    pub fn from_complex(nc: usize, entries: &[(usize, usize, f64, f64)]) -> Csc {
        let mut e: Vec<(usize, usize, f64)> = Vec::with_capacity(entries.len() * 4);
        for &(i, j, g, b) in entries {
            e.extend([(2 * j, 2 * i, g), (2 * j, 2 * i + 1, b)]);
            e.extend([(2 * j + 1, 2 * i, -b), (2 * j + 1, 2 * i + 1, g)]);
        }
        e.sort_by_key(|&(c, r, _)| (c, r));
        let mut c = Csc {
            n: 2 * nc,
            ptr: vec![0; 2 * nc + 1],
            idx: vec![],
            val: vec![],
        };
        let mut last = (usize::MAX, usize::MAX);
        for (col, row, v) in e {
            if (col, row) == last {
                *c.val.last_mut().unwrap() += v;
            } else {
                c.idx.push(row);
                c.val.push(v);
                c.ptr[col + 1] += 1;
                last = (col, row);
            }
        }
        for k in 0..2 * nc {
            c.ptr[k + 1] += c.ptr[k];
        }
        c
    }

    fn col(&self, k: usize) -> std::ops::Range<usize> {
        self.ptr[k]..self.ptr[k + 1]
    }
}

/// A column order, from the pattern alone; reusable for any values (and any subset of the entries) on that pattern.
#[derive(Clone)]
pub struct Order {
    q: Vec<usize>,
}

/// Minimum-degree order of the pattern of A + A^T.
pub fn order(a: &Csc) -> Order {
    let cols: Vec<Vec<usize>> = (0..a.n).map(|j| a.idx[a.col(j)].to_vec()).collect();
    Order {
        q: min_degree(a.n, &cols),
    }
}

/// How many orders `csc_solve` keeps for each thread. A power flow, a continuation step and a KKT solve use one each.
const KEPT: usize = 4;

type Kept = Vec<(Vec<usize>, Vec<usize>, Order)>;

thread_local! {
    /// Recent `(ptr, idx, order)` of the matrices `csc_solve` saw (every LU solve goes through it), oldest first.
    static KEPT_ORDERS: std::cell::RefCell<Kept> = const { std::cell::RefCell::new(Vec::new()) };
    /// Orders computed (cache misses) by this thread; for the tests.
    #[cfg(test)]
    static MISSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `order`, but a matrix with the same pattern as a recent one reuses its order. Newton steps repeat one pattern, so
/// the minimum degree search runs once; a new pattern (a branch out, a breaker open) gets a fresh order.
fn cached_order(a: &Csc) -> Order {
    KEPT_ORDERS.with_borrow_mut(|kept| {
        if let Some((_, _, o)) = kept.iter().find(|(p, i, _)| *p == a.ptr && *i == a.idx) {
            return o.clone();
        }
        #[cfg(test)]
        MISSES.with(|m| m.set(m.get() + 1));
        let o = order(a);
        if kept.len() == KEPT {
            kept.remove(0);
        }
        kept.push((a.ptr.clone(), a.idx.clone(), o.clone()));
        o
    })
}

/// P A Q = L U: `q` the column order, `pivrow[k]` the row pivoted at step k, L unit lower (rows in original numbering),
/// U strictly upper (columns by step) with its diagonal apart.
pub struct Factors {
    q: Vec<usize>,
    pivrow: Vec<usize>,
    l: Cols,
    u: Cols,
    udiag: Vec<f64>,
}

/// Scratch for one column step: `x` the dense work column, `seen` the reach marks, `post` the reached rows.
struct Work {
    x: Vec<f64>,
    seen: Vec<usize>,
    stack: Vec<(usize, usize)>,
    post: Vec<usize>,
}

/// Largest unpivoted entry of the work column (row, |value|); (n, -1) when there is none. NaN never wins.
fn pick_pivot(w: &Work, pinv: &[usize], n: usize) -> (usize, f64) {
    w.post
        .iter()
        .filter(|&&i| pinv[i] == usize::MAX)
        .map(|&i| (i, w.x[i].abs()))
        .fold((n, -1.0), |m, y| if y.1 > m.1 { y } else { m })
}

/// Left-looking step: load column `c` of A, solve L x = it over the reached rows and append the U entries to `u`.
fn load_and_solve(a: &Csc, c: usize, lu: (&Cols, &mut Cols, &[usize]), w: &mut Work, k: usize) {
    let (l, u, pinv) = lu;
    w.post.clear();
    for e in a.col(c) {
        let i = a.idx[e];
        w.x[i] = a.val[e];
        reach(i, (l, pinv), (&mut w.seen, k), (&mut w.stack, &mut w.post));
    }
    for &i in w.post.iter().rev().filter(|&&i| pinv[i] != usize::MAX) {
        let (xi, j) = (w.x[i], pinv[i]);
        u.idx.push(j);
        u.val.push(xi);
        let r = l.col(j);
        for (&row, &lv) in l.idx[r.clone()].iter().zip(&l.val[r]) {
            w.x[row] -= lv * xi;
        }
    }
    u.close();
}

/// Factor `a` in the order `o`, no ordering inside (singular when a pivot is at most 1e-13 of the largest entry).
pub fn refactor(o: &Order, a: &Csc) -> Result<Factors, String> {
    refactor_tol(o, a, 1e-13)
}

/// `refactor`, singular when a pivot is at most `tol` of the largest entry.
fn refactor_tol(o: &Order, a: &Csc, tol: f64) -> Result<Factors, String> {
    let n = a.n;
    let scale = a.val.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    let mut lu = Factors {
        q: o.q.clone(),
        pivrow: vec![],
        l: Cols::new(),
        u: Cols::new(),
        udiag: vec![],
    };
    let mut pinv = vec![usize::MAX; n]; // row -> pivot step
    let mut w = Work {
        x: vec![0.0; n],
        seen: vec![usize::MAX; n],
        stack: vec![],
        post: vec![],
    };
    for k in 0..n {
        let c = lu.q[k];
        load_and_solve(a, c, (&lu.l, &mut lu.u, &pinv), &mut w, k);
        let (p, pv) = pick_pivot(&w, &pinv, n);
        // max: an infinite entry makes 0 * scale NaN, and a column with no pivot left (pv -1) must still fail
        if pv <= (tol * scale).max(0.0) {
            return Err("singular matrix".into());
        }
        let d = w.x[p];
        pinv[p] = k;
        lu.pivrow.push(p);
        lu.udiag.push(d);
        for &i in w.post.iter().filter(|&&i| pinv[i] == usize::MAX) {
            lu.l.idx.push(i);
            lu.l.val.push(w.x[i] / d);
        }
        lu.l.close();
        for &i in &w.post {
            w.x[i] = 0.0;
        }
    }
    Ok(lu)
}

impl Factors {
    /// Entries held in L and U, diagonal included.
    pub fn nnz(&self) -> usize {
        self.l.idx.len() + self.u.idx.len() + self.udiag.len()
    }

    pub fn solve(&self, mut b: Vec<f64>) -> Vec<f64> {
        for (k, &p) in self.pivrow.iter().enumerate() {
            let yk = b[p];
            for e in self.l.col(k) {
                b[self.l.idx[e]] -= self.l.val[e] * yk;
            }
        }
        let mut y: Vec<f64> = self.pivrow.iter().map(|&r| b[r]).collect();
        let mut sol = vec![0.0; y.len()];
        for k in (0..y.len()).rev() {
            let z = y[k] / self.udiag[k];
            for e in self.u.col(k) {
                y[self.u.idx[e]] -= self.u.val[e] * z;
            }
            sol[self.q[k]] = z;
        }
        sol
    }
}

/// Solve A x = b for dense row-major `a` (n x n). Err when singular.
pub fn lu_solve(a: &[f64], n: usize, b: Vec<f64>) -> Result<Vec<f64>, String> {
    dense_solve(a, n, b, 1e-13)
}

/// `lu_solve` that refuses only a zero pivot. A KKT matrix near the optimum has true pivots far below 1e-13 of its
/// largest entry (MIPS: `mu / z` of a binding limit is 1e8 or more).
pub fn lu_solve_exact(a: &[f64], n: usize, b: Vec<f64>) -> Result<Vec<f64>, String> {
    dense_solve(a, n, b, 0.0)
}

fn dense_solve(a: &[f64], n: usize, b: Vec<f64>, tol: f64) -> Result<Vec<f64>, String> {
    csc_solve(&Csc::from_dense(a, n), b, tol)
}

/// `lu_solve` for a matrix that is already sparse. It shares the order cache with `lu_solve`, so the same pattern
/// on each call (a Newton step) orders once.
pub fn lu_solve_csc(a: &Csc, b: Vec<f64>) -> Result<Vec<f64>, String> {
    csc_solve(a, b, 1e-13)
}

/// `lu_solve_csc` that refuses only a zero pivot: a pipe network's matrix is positive definite, and a long thin pipe
/// beside short wide ones has true pivots far below 1e-13 of its largest entry.
pub fn lu_solve_csc_exact(a: &Csc, b: Vec<f64>) -> Result<Vec<f64>, String> {
    csc_solve(a, b, 0.0)
}

#[inline]
fn csc_solve(c: &Csc, b: Vec<f64>, tol: f64) -> Result<Vec<f64>, String> {
    Ok(refactor_tol(&cached_order(c), c, tol)?.solve(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arrow matrix: the full row and column `hub`, and the diagonal.
    fn arrow(n: usize, hub: usize) -> Vec<f64> {
        let mut a = vec![0.0; n * n];
        for i in 0..n {
            a[i * n + i] = 4.0;
            a[i * n + hub] = 1.0;
            a[hub * n + i] = 1.0;
        }
        a[hub * n + hub] = 4.0;
        a
    }

    fn misses() -> usize {
        MISSES.with(|m| m.get())
    }

    #[test]
    fn a_repeated_pattern_reuses_the_order_and_a_new_one_gets_its_own() {
        let n = 6;
        let (a, b) = (arrow(n, 0), arrow(n, 5));
        let before = misses();
        let x = lu_solve(&a, n, vec![1.0; n]).unwrap();
        let mut a2 = a.clone();
        a2[1] = 2.0; // new value, same pattern
        lu_solve(&a2, n, vec![1.0; n]).unwrap();
        assert_eq!(misses() - before, 1, "same pattern must not reorder");
        let y = lu_solve(&b, n, vec![1.0; n]).unwrap();
        assert_eq!(misses() - before, 2, "new pattern must reorder");
        let (ca, cb) = (Csc::from_dense(&a, n), Csc::from_dense(&b, n));
        assert_ne!(order(&ca).q, order(&cb).q);
        assert_eq!(cached_order(&ca).q, order(&ca).q);
        assert_eq!(cached_order(&cb).q, order(&cb).q);
        // the solves match a fresh order to the bit
        let fresh = |c: &Csc| refactor(&order(c), c).unwrap().solve(vec![1.0; n]);
        assert_eq!(x, fresh(&ca));
        assert_eq!(y, fresh(&cb));
    }

    #[test]
    fn a_sparse_solve_shares_the_order_cache_with_the_dense_one() {
        let n = 6;
        let a = arrow(n, 2);
        let before = misses();
        let x = lu_solve(&a, n, vec![1.0; n]).unwrap();
        let y = lu_solve_csc(&Csc::from_dense(&a, n), vec![1.0; n]).unwrap();
        assert_eq!(misses() - before, 1, "the pattern is the same");
        assert_eq!(x, y);
        let mut zero = a.clone();
        zero[0] = 0.0; // a zero diagonal is pivoted around; only a singular matrix is refused
        zero[1] = 0.0;
        zero[n] = 0.0;
        assert!(lu_solve_csc(&Csc::from_dense(&zero, n), vec![1.0; n]).is_ok());
        assert!(lu_solve_csc(&Csc::from_dense(&vec![0.0; n * n], n), vec![1.0; n]).is_err());
    }

    #[test]
    fn the_oldest_pattern_is_dropped_after_four_more() {
        let n = 6;
        let first = Csc::from_dense(&arrow(n, 0), n);
        cached_order(&first);
        for hub in 1..=KEPT {
            cached_order(&Csc::from_dense(&arrow(n, hub), n));
        }
        let before = misses();
        cached_order(&Csc::from_dense(&arrow(n, KEPT), n));
        assert_eq!(misses(), before, "the newest is kept");
        cached_order(&first);
        assert_eq!(misses(), before + 1, "the oldest was dropped");
    }

    #[test]
    fn eliminates_the_hub_of_a_star_late() {
        // column 0 and row 0 full: eliminating the hub first would join every leaf to every other; the last two
        // vertices are the hub and one leaf, tied at degree 1
        let n = 6;
        let cols: Vec<Vec<usize>> = (0..n)
            .map(|j| if j == 0 { (0..n).collect() } else { vec![0, j] })
            .collect();
        let hub = min_degree(n, &cols).iter().position(|&v| v == 0).unwrap();
        assert!(hub >= n - 2, "hub eliminated at step {hub}");
    }

    #[test]
    fn eliminates_the_end_of_a_path_first() {
        // path 0-1-2-3 stored one-sided (upper triangle): the ends have degree 1, the middle 2
        let cols = vec![vec![0], vec![0, 1], vec![1, 2], vec![2, 3]];
        let o = min_degree(4, &cols);
        assert!(o[0] == 0 || o[0] == 3, "{o:?}");
        let mut s = o.clone();
        s.sort();
        assert_eq!(s, [0, 1, 2, 3]);
    }

    #[test]
    fn joins_the_neighbours_of_an_eliminated_vertex() {
        // 4-cycle 0-1-2-3-0: eliminating any vertex links its two neighbours, so the rest stays a triangle and
        // the order is a permutation whose second pick has degree 2 (not 1)
        let cols = vec![vec![0, 1, 3], vec![0, 1, 2], vec![1, 2, 3], vec![0, 2, 3]];
        let o = min_degree(4, &cols);
        assert_eq!(o.len(), 4);
        assert_eq!(o[0], 0); // all degree 2: ties go to the first index
    }
}
