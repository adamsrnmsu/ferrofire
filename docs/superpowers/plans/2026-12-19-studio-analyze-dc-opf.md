# Studio Analyze, tier 2d: DC optimal power flow (OPF), implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Power tab gets an "OPF" view. A "Run OPF" button finds the generator dispatch with the lowest cost that meets the load and keeps every generator and branch inside its limits. The view shows the total cost, the dispatch, the price of power at each bus (LMP, locational marginal price) and the limits that bind.

**Architecture:** A new `src/power/mips.rs` ports the MATPOWER Interior Point Solver (MIPS, `mips.m` and `qps_mips.m`) on the sparse LU of `lu.rs`. Its interface takes cost, constraint and Hessian closures, so a later AC OPF can use it. A new `src/power/opf.rs` ports the legacy MATPOWER DC OPF path (`opf_setup` with `dcopf_solver`, then `qps_mips`). Generator costs come into `Case` from case files, inline YAML and a new generator block parameter. Goldens come from MATPOWER 8.1 `rundcopf` run in GNU Octave in the existing `ff-octave:trixie` image. One new route serves the result, and a new Power sub-tab shows it.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright. Goldens: MATPOWER 8.1 at commit `1a828c7af590714499284e36ee9c81273388c594`, GNU Octave 9.4.0 in `ff-octave:trixie` (`docker/octave/Dockerfile`). No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Decisions tier 2 (line 29), sub-project 5 (line 227). Bead ferrofire-18h3.10.4 (parent ferrofire-18h3.10). User decision 2026-12-19: port MIPS on `lu.rs`, no new dependency, DC OPF in this bead, AC OPF in a later bead. Solver research: `/private/tmp/claude-501/s/499842639668/scratchpad/opf-research.md`. MATPOWER source: `target/matpower-src` (`mips/lib/mips.m`, `mips/lib/qps_mips.m`, `mips/lib/t/t_mips.m`, `mips/lib/t/t_qps_mips.m`, `lib/opf_setup.m`, `lib/dcopf_solver.m`, `lib/opf_execute.m`, `lib/makeAang.m`, `lib/makeBdc.m`, `mp-opt-model/lib/mpopt2qpopt.m`).

## Global Constraints

- No new Rust crate and no new npm package. CI does not run Octave. Tests read only the committed goldens.
- MIPS port (`mips.m`), with MATPOWER default values:
  - Options a caller can change: `feastol` 1e-6 and `comptol` 1e-6 (`Opts::default()`). Fixed values: `GRADTOL` 1e-6, `COSTTOL` 1e-6, `MAX_IT` 150, `XI` 0.99995, `SIGMA` 0.1, `Z0` 1, `ALPHA_MIN` 1e-8, `MU_THRESHOLD` 1e-5, `MAX_STEPSIZE` 1e10.
  - Not ported: step control (off by default in MATPOWER, so `rho_min`, `rho_max` and `sc.red_it` have no use), `cost_mult` (always 1), `full_hist`, `verbose`, PARDISO, and the `gamma ./ z > z0` start branch (no input reaches it when `gamma = z0 = 1`).
  - Bound classes over `AA = [I; A]`, `ll = [xmin; l]`, `uu = [xmax; u]`: equality `|uu - ll| <= f64::EPSILON`, greater-than `uu >= 1e10 && ll > -1e10`, less-than `ll <= -1e10 && uu < 1e10`, box: not equal and both finite by the 1e10 test. `Ai` rows in the order `[ilt; -igt; ibx; -ibx]`, as `mips.m`.
  - The Newton step solves the KKT system `[M dg'; dg 0] [dx; dlam] = [-N; -g]` with `M = Lxx + sum_i (mu_i / z_i) a_i a_i'` and `N = Lx + sum_i a_i (mu_i h_i + gamma) / z_i`, where `a_i` is the gradient row of inequality `i`. The matrix is dense row-major, solved by `lu::lu_solve`, as `pf.rs` does for its dense Jacobian.
  - An LU `Err`, a NaN in the step, or a step norm above `MAX_STEPSIZE` is `Exit::NumericallyFailed`, as `mips.m` (MATLAB gives NaN on a singular matrix).
  - Ruling for a false "singular matrix": `lu.rs` refuses a pivot at or below 1e-13 of the largest entry of the whole matrix. Near the optimum, a binding limit puts entries near `mu / z` (1e8 or more) in `M`. If a golden that MATPOWER solves gives `NumericallyFailed` from an LU `Err`, add `pub fn lu_solve_exact(a: &[f64], n: usize, b: Vec<f64>) -> Result<Vec<f64>, String>` to `lu.rs` that refuses only a zero or non-finite pivot (give `refactor` the threshold as an argument), and call it from `mips.rs`. Its test in `tests/lu.rs`: `lu_solve_exact_takes_a_tiny_pivot` (a 2 x 2 matrix with a pivot of 1e-15 of its largest entry: `lu_solve` refuses it, `lu_solve_exact` solves it). Then add `lu` to the `TESTS` of the task that made the change.
- MIPS tests: the t_mips and t_qps_mips problems, with the expected values and digits of those MATPOWER tests, plus the Octave iteration count of each problem.
- DC OPF, the legacy MATPOWER path (`opf_setup` DC branch, `dcopf_solver`, `qps_mips`):
  - MIPS `feastol` is `VIOLATION = 5e-6`. MATPOWER sets `mips.feastol` to 0, and `mpopt2qpopt` replaces 0 with `opf.violation` (5e-6). `comptol` stays 1e-6.
  - The island: `sc::island(case, "OPF")`. The OPF solves the island only. The error text is "OPF needs a reference bus with a generator in service". Other buses go in `unreached`. MATPOWER solves a case whose reference bus has no generator. This port refuses it, as the PV curve and the short circuit do.
  - Variables `x = [Va (nb); Pg (ng)]` in per unit, in `Net` order (buses in case order, generators sorted by bus, as MATPOWER `ext2int`). Va of every REF bus is fixed at its `VA` (equal bounds). Pg has the bounds `[PMIN, PMAX] / baseMVA`.
  - Rows `A = [Pmis (nb); Pf (nl2); ang (nang)]`. `Pmis = [B, -Cg]` with `l = u = -(PD + GS) / baseMVA - Pbusinj` (from `make_bdc`). `Pf = Bf(il, :)` on Va with `l = -(RATE_A / baseMVA + Pfinj)`, `u = RATE_A / baseMVA - Pfinj`, for `il` the branches with `RATE_A != 0` and `RATE_A < 1e10`. `ang` rows as `makeAang`, below.
  - Angle rows: branch `k` gets a row when `(ANGMIN != 0 && ANGMIN > -360) || (ANGMAX != 0 && ANGMAX < 360) || (ANGMIN != 0 && ANGMAX == 0) || (ANGMIN == 0 && ANGMAX != 0)`. The row is `Va_f - Va_t` with `l = ANGMIN`, `u = ANGMAX` in radians, `-Inf` when `ANGMIN < -360`, `Inf` when `ANGMAX > 360`. So one zero limit with a non-zero other limit is a limit of 0 degrees, as MATPOWER.
  - Costs: `gencost` row of each generator, `MODEL` 2 (polynomial) only. While `NCOST > 2` and the first coefficient is 0, drop it (`opf_setup` does this). After that, `NCOST` must be 1, 2 or 3. Else: `Err` "OPF supports polynomial costs of degree 2 or less." For `c2 P^2 + c1 P + c0` with P in MW: `H = diag(2 c2 baseMVA^2)` on Pg, `c = c1 baseMVA`, and `sum c0` goes into the total cost. Only the first `ng` rows of `gencost` are P costs. Rows after them (Q costs) are not used.
  - A generator in service on the island with no `gencost` row, or an empty one: `Err` "OPF needs a cost for every generator in service. {gen_dev} has none."
  - Every generator in service on the island has `PMIN == PMAX`: `Err` "OPF needs a generator in service with PMIN below PMAX." This guard runs before MIPS (Review Focus 2).
  - Start point (`dcopf_solver`, `opf.start` 0): `lb = xmin`, `ub = xmax`, infinite bounds replaced by -1e10 and 1e10, `x0 = (lb + ub) / 2`. Bounded above only: `x0 = xmax - 1`. Bounded below only: `x0 = xmin + 1`. Then every Va is the `VA` of the first REF bus, in radians.
  - Outputs (`dcopf_solver`, `opf_execute`): `va_deg = Va 180/pi`, `pg_mw = Pg baseMVA`, `pf_mw = (Bf Va + Pfinj) baseMVA`, `lmp = (mu_u - mu_l)[Pmis] / baseMVA`, `mu_sf = mu_u[Pf] / baseMVA`, `mu_st = mu_l[Pf] / baseMVA`, `mu_pmin = lower[Pg] / baseMVA`, `mu_pmax = upper[Pg] / baseMVA`, `mu_angmin = mu_l[ang] pi/180`, `mu_angmax = mu_u[ang] pi/180`. `cost = f + sum c0`.
  - `Exit::MaxIterations`: `Err` "OPF did not converge in 150 iterations. Make sure that the generators can meet the load inside their limits." `Exit::NumericallyFailed`: `Err` "OPF stopped after {i} iterations on a numerical failure. Make sure that the generators can meet the load inside their limits."
  - A limit binds when its multiplier is above `PTOL = 1e-4` (MATPOWER `printpf`). `binding` is sorted by `mu`, largest first, then by name.
  - Report order: buses, generators and branches of the island in case row order, out-of-service rows left out.
- Goldens: MATPOWER `rundcopf` with `mpoption('verbose', 0, 'out.all', 0, 'opf.dc.solver', 'MIPS', 'exp.use_legacy_core', 1)`. Every golden JSON has the header fields `tool` ("MATPOWER 1a828c7af590714499284e36ee9c81273388c594"), `octave` ("9.4.0"), `image` (the `FROM` line of `docker/octave/Dockerfile`) and `core` ("legacy"), and a test asserts all four. Numbers have 17 significant digits. Iterations come from `r.raw.output.iterations`.
- Gates against the goldens: the same iteration count, `cost` within 1e-9 relative. `PG_GATE` (MW, for Pg and Pf), `VA_GATE` (degrees) and `PRICE_GATE` ($/MWh, for LMP and every `mu`) are 10 times the largest error measured over the four OPF goldens, with the measured value in a comment, as `QV_GATE` in `tests/verify_cpf.rs`. A count that differs is a port bug. Do not loosen it. To find where the runs part, run `gen_opf.m` with `'verbose', 2` and print the same columns from the Rust loop.
- Feeder: 422 `FEEDER_OPF` = "OPF covers balanced cases. A feeder report has voltage and current only." No power block: 422 `NO_POWER`, as the other routes.
- The OPF route takes the N-1 slot (`dc_reply(st, name, Some(...), ...)`, as `analyze/pv`), and gives 409 with the busy text when the slot is taken. The KKT matrix is dense and `import-case` accepts any size, so a large case can run for seconds.
- A generator block in service with no `pmax` is an error on the OPF path: "OPF needs PMAX for every generator in service. {dev} has none." A missing `pmin` stays 0. Without this rule, a generator with no limits is held at 0 MW with no signal.
- JSON never carries NaN or infinity. A branch with no flow limit has `rate_a_mw: null`.
- UI and docs text follow Simple English (Plain): short labels, no contractions. The view shows "DC OPF: no losses, no reactive power, no voltage limits."
- Gates for every Rust task: `make fmt-check lint dry deny docs test crap`, then `make mutate-changed BASE=<task base sha> TESTS="<the task's test binaries>"` with 0 survivors. Before the first mutation run of a task, break one changed line by hand and see the narrowed test command fail. Task 4 runs `make web-check web-e2e`, `web-e2e` twice.
- `make dry` scans `src/` only. Keep each function under `CRAP_MAX` 9.99 (see the split in Task 1 Step 4).
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-10-4`, worktree `~/git/ferrofire-wt-18h3-10-4`. One squashed commit for the PR at the end.
- Out of scope: AC OPF (a later bead on the same `mips.rs`), piecewise linear costs, reactive power costs, user constraints and costs (`mpc.A`, `mpc.N`), unit commitment, ramp limits, losses, MIPS step control.

## Review Focus

1. A case with more load than the total `PMAX` of the island: an `Err` with the OPF text, not a panic and not a result. The route gives 422. Task 2 test `more_load_than_generation_is_an_error`.
2. Every generator in service has `PMIN` equal to `PMAX`. The sum of the `Pmis` rows is then a sum of the `Pg` equality rows, so the KKT matrix is singular and MIPS cannot take a step. A generator block with no `pmin` and no `pmax` gets 0 for both, so a diagram meets this easily. Expected: an `Err` with a clear text before MIPS runs. Task 2 test `every_generator_fixed_is_an_error`. This was derived, not run: `gen_opf.m` also runs case9 with every `PMIN = PMAX` and writes what MATPOWER gives (`success`, `iterations`, message) to `opf_mips.json` or a separate field. If MATPOWER solves it, the guard text and the test follow MATPOWER and the ruling goes in the report.
3. Every cost 0: `cost` 0, every LMP and every `mu` 0 within `PTOL`, `binding` empty, no NaN. Task 2 test `zero_costs_give_zero_prices`.
4. `RATE_A` 0 means no limit: the congested golden case with its edited branch set to `RATE_A` 0 gives the dispatch of `opf_case9.json` within 1e-3 MW (two different problems, each solved to the MIPS tolerances), `rate_a_mw` is `null` on that branch, and no branch binds. Task 2 test `rate_a_zero_means_no_limit`.
5. The only generator on the reference bus is out of service: an `Err` with the island text (not a solve on a floating angle). Another generator out of service is left out of `gens` and the load is still met. Task 2 tests `a_reference_bus_without_a_generator_is_an_error`, `an_out_of_service_generator_is_left_out`.

---

### Task 1: The MIPS port and the Octave goldens

Why a task of its own: `mips.rs` is a numeric port with its own reference problems. A reviewer can accept or reject it apart from the OPF model.

**Files:**
- Create: `src/power/mips.rs` (`pub mod mips;` in `src/power/mod.rs`)
- Create: `tools/matpower-cases.sh` (the MATPOWER fetch, the committed-case `.py` to `.m` converter and the image build, moved out of `tools/golden-cpf.sh` unchanged), `tools/golden-opf.sh`, `tests/golden/gen_opf.m`
- Modify: `tools/golden-cpf.sh` (sources `tools/matpower-cases.sh`), `Makefile` (target `golden-opf-committed` in `.PHONY`, not part of `golden` or `test`), `NOTICE` (extend the MATPOWER entry)
- Commit: `tests/golden/committed/opf_mips.json`, `opf_case9.json`, `opf_case14.json`, `opf_case9_congested.json`, `opf_case9_angle.json`
- Test: `tests/verify_mips.rs` (new binary), `tests/lu.rs` (one test)

**Interfaces:**
- Produces in `mips.rs`:
  - `pub const GRADTOL: f64 = 1e-6; COSTTOL = 1e-6; MAX_IT: usize = 150;` and the fixed values of the Global Constraints as private `const`.
  - `pub type Rows = Vec<Vec<(usize, f64)>>;` one sparse row `(column, value)` for each constraint.
  - `#[derive(Clone, Copy, Debug, PartialEq)] pub struct Opts { pub feastol: f64, pub comptol: f64 }` with `Default` 1e-6 and 1e-6.
  - `pub struct Lin { pub a: Rows, pub l: Vec<f64>, pub u: Vec<f64>, pub xmin: Vec<f64>, pub xmax: Vec<f64>, pub x0: Vec<f64> }`, infinite bounds as `f64::INFINITY`.
  - `pub type Gh<'a> = &'a dyn Fn(&[f64]) -> (Vec<f64>, Vec<f64>, Rows, Rows);` returns `(h, g, dh, dg)`: `h(x) <= 0`, `g(x) = 0`, gradient rows.
  - `pub struct Nlp<'a> { pub f: &'a dyn Fn(&[f64]) -> (f64, Vec<f64>), pub hess: &'a dyn Fn(&[f64], &[f64], &[f64]) -> Vec<f64>, pub gh: Option<Gh<'a>>, pub lin: Lin }`. `hess(x, lam_nln, mu_nln)` gives the dense row-major `nx * nx` Hessian of the Lagrangian.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Exit { Converged, MaxIterations, NumericallyFailed }`
  - `#[derive(Clone, Debug, PartialEq)] pub struct Lambda { pub mu_l: Vec<f64>, pub mu_u: Vec<f64>, pub lower: Vec<f64>, pub upper: Vec<f64>, pub eqnonlin: Vec<f64>, pub ineqnonlin: Vec<f64> }`
  - `#[derive(Clone, Debug)] pub struct Solution { pub x: Vec<f64>, pub f: f64, pub exit: Exit, pub iterations: usize, pub lambda: Lambda }`
  - `pub fn mips(p: &Nlp, o: &Opts) -> Solution`
  - `pub fn qps_mips(h: &[f64], c: &[f64], lin: Lin, o: &Opts) -> Solution`: `h` dense row-major `nx * nx`, an empty slice for an LP. `f` has no constant term.
- Produces for Task 2: `tests/golden/committed/opf_case*.json` with `edit` (`null`, `{"branch": k, "rate_a": v}` or `{"branch": k, "angmin": a, "angmax": b}`, `k` a 1-based branch row), `success`, `iterations`, `f`, and in case row order: `bus.va`, `bus.lam_p`, `gen.pg`, `gen.mu_pmin`, `gen.mu_pmax`, `branch.pf`, `branch.mu_sf`, `branch.mu_st`, `branch.mu_angmin`, `branch.mu_angmax`.

- [ ] **Step 1: The golden script**

Move lines 7 to 30 of `tools/golden-cpf.sh` (the variables, the fetch, the converter and the image build) into `tools/matpower-cases.sh` with no change. Both golden scripts source it (`. tools/matpower-cases.sh`), so `COMMIT`, `IMAGE` and `SRC` stay set for their `docker run`. The converter already writes `gencost` to `target/cpf-cases/ff_<case>.m`. Keep that path. `tools/golden-opf.sh` is `tools/golden-cpf.sh` with `gen_opf.m` in place of `gen_cpf.m`. Makefile: `golden-opf-committed:` calls it, with a one-line comment like `golden-cpf-committed`.

`gen_opf.m`, with the options of the Global Constraints, `assert(mpopt.exp.use_legacy_core == 1)`, and the header writer of `gen_cpf.m`:
- `opf_case9.json`, `opf_case14.json`: `r = rundcopf(loadcase('/cases/ff_<case>.m'), mpopt)`, `assert(r.success)`, write the fields of the Interfaces block. `edit` is `null`.
- `opf_case9_congested.json`: from the `opf_case9` result, take the branches whose two buses each have two or more branches (the meshed part: in case9 this leaves out the three generator transformers). Pick the one with the largest `abs(PF) / RATE_A`. Set its `RATE_A = floor(0.8 * abs(PF))` and solve again. Assert `success`, `MU_SF + MU_ST > 1e-4` on that branch and `max(LAM_P) - min(LAM_P) > 1`. If an assert fails, use 0.6 in place of 0.8. Write the branch and the rate in `edit`.
- `opf_case9_angle.json`: from the same meshed branches, pick the one with the largest `abs(VA_f - VA_t)`. Set `ANGMAX = floor(8 * abs(d)) / 10`, `ANGMIN = -ANGMAX`, and solve again. Assert `success` and `MU_ANGMIN + MU_ANGMAX > 1e-4` on that branch. Write the edit.
- `opf_mips.json`: the problems of `t_mips.m` (`banana` f2 from `[-1.9; 2]`, `quad3` f3, `qp4` f4 with its `A`, `l`, `u`, `xmin`, `nl2` f5/gh5/hess5, `nl3` f6/gh6/hess6, `nl4` f7/gh7/hess7 with `xmin` 1 and `xmax` 5) through `mips`, and the problems of `t_qps_mips.m` (`lp3`, `qp2`, `infeasible`) through `qps_mips` with `comptol` 1e-8 as that test does. Add `unbounded`: `qps_mips([], -1, [], [], [], 0, [], [], struct('comptol', 1e-8))`. Copy the problem functions from `t_mips.m`. For each problem write `name`, `eflag` and `iterations` (`out.iterations`). When `eflag` is 1, also write `x`, `f` and the six `lambda` fields (empty arrays where `mips` gives none). A failed run can hold NaN or Inf, and `%.17g` would write `NaN`, which is not JSON.

Run `make golden-cpf-committed` and make sure that `git diff tests/golden/committed/cpf_*.json` is empty (the move changed nothing). Then run `make golden-opf-committed` (one docker job), so that later steps have their JSON. Commit only the JSON files and the scripts, never MATPOWER files.

- [ ] **Step 2: Write the failing tests**

`tests/lu.rs`: `solves_a_kkt_matrix_with_a_zero_block`: `a = [2, 0, 1; 0, 2, 1; 1, 1, 0]`, `b = [0, 0, 1]` gives `[0.5, 0.5, -1]` within 1e-12. This pins that `lu.rs` pivots past a zero diagonal (it takes the largest unpivoted entry of each column).

`tests/verify_mips.rs`, each problem built from the same functions as `gen_opf.m` (Rust closures):
- One test for each of the ten problems, named after it (`banana_matches_matpower`, ..., `unbounded_matches_matpower`): `exit` maps from `eflag` (1 `Converged`, 0 `MaxIterations`, -1 `NumericallyFailed`), `iterations` equal, and for a converged problem `x`, `f` and the six `Lambda` vectors within `MIPS_GATE` of the golden. Ruling for `infeasible` and `unbounded`: where the run fails depends on the LU pivots (`t_qps_mips.m` asserts only `s <= 0`). If the exit or the count differs from the golden, assert only `exit != Exit::Converged` and write both counts in the test comment. Also assert the expected values of the MATPOWER test at its digits (for example `qp4`: `x = [0, 2.8, 0.2, 0] / 3` within 1e-6, `mu_l = [6.58, 0] / 3` within 1e-6, `lower = [2.24, 0, 0, 1.7667]` within 1e-4).
- `MIPS_GATE`: 10 times the largest measured error, with the value in a comment.
- `the_goldens_come_from_the_legacy_core`: the four header fields of `opf_mips.json`.

- [ ] **Step 3: Run `make test-one T=verify_mips` and see the tests fail to compile**

- [ ] **Step 4: Implement `mips.rs`**

Header comment: a port of MIPS from MATPOWER 8.1 (`mips.m`, `qps_mips.m`), BSD 3-clause, notice in NOTICE. Doc comments name the `mips.m` part that each function ports. Split the loop so that each function stays under `CRAP_MAX`:
- `classify(lin) -> Sets`: the four bound classes, `Ae`, `be`, `Ai`, `bi`.
- `eval(p, sets, x) -> Point`: `f`, `df`, `g`, `h`, `dg`, `dh`.
- `conditions(...) -> [f64; 4]` (feascond, gradcond, compcond, costcond) and `converged(c, o) -> bool`. `mips.m` tests the four conditions in two places. Here one function does it.
- `newton_step(...) -> Option<(Vec<f64>, Vec<f64>)>`: assemble the KKT matrix, solve, `None` for `NumericallyFailed`.
- `step_len(v, dv) -> f64`: `min(XI * min(v_k / -dv_k over dv_k < 0), 1)`, used for both `alphap` and `alphad`.
- `multipliers(...) -> Lambda`: the `mu` filter `h < -feastol && mu < MU_THRESHOLD` to 0, then `mu_l`, `mu_u`, `lower`, `upper` as the end of `mips.m`.

`qps_mips` builds `f = x'Hx / 2 + c'x`, `df = Hx + c`, `hess` returns `h` (zeros for an LP), and calls `mips` with `gh: None`.

- [ ] **Step 5: Run `make test-one T=verify_mips` and `make test-one T=lu` until they pass**

If a guard line survives the mutation run, add a problem to `gen_opf.m` that reaches it, or delete the guard if no input reaches it.

- [ ] **Step 6: NOTICE.** In the MATPOWER entry, name `src/power/mips.rs` and `src/power/opf.rs` next to `cpf.rs`, and add that MIPS (`mips/` in the same repository, its own `LICENSE`) has the same BSD 3-clause text.

- [ ] **Step 7: Gates, then the mutation run with `TESTS="verify_mips lu"`.**

- [ ] **Step 8: Commit** `feat(power): MIPS interior point solver, checked against MATPOWER`

### Task 2: Costs in the case and the DC OPF engine

**Files:**
- Modify: `src/power/case.rs` (`Case.gencost`, read by `parse_py` and `parse_m`), the `Case { .. }` literals in `tests/verify_power.rs` and the test in `src/power/cpf.rs` (add `gencost: vec![]`)
- Create: `src/power/opf.rs` (`pub mod opf;` in `src/power/mod.rs`)
- Test: `tests/verify_opf.rs` (new binary), `tests/power.rs`

**Interfaces:**
- Consumes: `mips::{qps_mips, Lin, Opts, Exit, MAX_IT}`, `sc::{island, bus_name}`, `pf::make_bdc`.
- Produces in `case.rs`: `pub gencost: Vec<Vec<f64>>` on `Case` (MATPOWER gencost rows as read, empty when the case has none), and `pub const MODEL: usize = 0; NCOST: usize = 3; COST: usize = 4; POLYNOMIAL: f64 = 2.0;`.
- Produces in `opf.rs`:
  - `pub const VIOLATION: f64 = 5e-6; pub const PTOL: f64 = 1e-4; pub const FEEDER_OPF: &str;`
  - `#[derive(Serialize, Clone, Debug, PartialEq)] pub struct OpfBus { pub name: String, pub va_deg: f64, pub lmp: f64 }`
  - `#[derive(Serialize, Clone, Debug, PartialEq)] pub struct OpfGen { pub name: String, pub bus: String, pub pg_mw: f64, pub pmin_mw: f64, pub pmax_mw: f64, pub mu_pmin: f64, pub mu_pmax: f64 }`
  - `#[derive(Serialize, Clone, Debug, PartialEq)] pub struct OpfBranch { pub name: String, pub pf_mw: f64, pub rate_a_mw: Option<f64>, pub mu_sf: f64, pub mu_st: f64, pub mu_angmin: f64, pub mu_angmax: f64 }`
  - `#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)] #[serde(rename_all = "snake_case")] pub enum Limit { Pmin, Pmax, FlowFrom, FlowTo, AngMin, AngMax }`
  - `#[derive(Serialize, Clone, Debug, PartialEq)] pub struct Binding { pub name: String, pub limit: Limit, pub mu: f64 }`. `mu` in $/MWh, or $/h per degree for an angle limit.
  - `#[derive(Serialize, Clone, Debug)] pub struct OpfResult { pub converged: bool, pub iterations: usize, pub cost: f64, pub buses: Vec<OpfBus>, pub gens: Vec<OpfGen>, pub branches: Vec<OpfBranch>, pub binding: Vec<Binding>, pub unreached: Vec<String> }`. `converged` is true in every `Ok`: a run that does not converge is an `Err` with its reason, so the view can show why.
  - `pub fn dc_opf(case: &Case, gen_dev: &[String], branch_dev: &[String]) -> Result<OpfResult, String>`. Generator and branch names come from `gen_dev` and `branch_dev` by case row, bus names from `bus_name`.

- [ ] **Step 1: Write the failing tests**

`tests/power.rs`: `parse_m_reads_gencost` (`parse_m(M3).gencost == vec![vec![2.0, 0.0, 0.0, 2.0, 1.0, 0.0]]`), `parse_py_reads_gencost` (committed case9: row 0 is `[2, 1500, 0, 3, 0.11, 5, 150]`), `a_case_without_gencost_has_none` (M3 with the gencost line removed). `matpower_m_and_inline_yaml_agree` must still pass. If it compares `gencost`, compare bus, gen and branch only, because inline YAML gets costs in Task 3.

`tests/verify_opf.rs`. Load the committed cases as `verify_cpf.rs` does, apply `edit`, name generators `g{row}` and branches `b{row}` with the 0-based row, as `verify_sc.rs` `devs` does:
- `opf_matches_matpower_case9`, `_case14`, `_case9_congested`, `_case9_angle`: `converged` true, the gates of the Global Constraints, each value matched by case row. The whole `binding` list equals the list built from the golden multipliers above `PTOL`, in the same order (this pins every limit kind and the sort).
- `the_goldens_come_from_the_legacy_core`: the four header fields of the four files.
- `the_congested_case_separates_prices`: the LMP spread is above 1 $/MWh, and `binding` has the edited branch as `flow_from` or `flow_to`.
- `the_angle_case_binds_its_limit`: `binding` has the edited branch as `ang_min` or `ang_max`.
- `a_generator_at_pmax_binds`: case9 with the `PMAX` of generator 2 set to 0.8 of its `gen.pg` in `opf_case9.json`: `pg_mw` at that cap within `PG_GATE`, and `binding` has `g1` as `pmax`.
- `a_fixed_generator_is_held`: case9 with `PMIN = PMAX = 100` on generator 2 gives `pg_mw` 100 within `PG_GATE` (the equality bound path).
- `gencost_follows_the_generator_sort`: case9 with generator rows 1 and 3 swapped, and their gencost rows too, gives the same result for each name.
- `rejects_piecewise_linear_costs` (`MODEL` 1), `rejects_cubic_costs` (`NCOST` 4, first coefficient 0.01), `accepts_a_cubic_with_a_zero_lead` (`NCOST` 4, first coefficient 0, same result as the quadratic), `a_generator_without_a_cost_is_an_error` (`gencost` cut to 2 rows: the text names `g2`).
- `a_cut_off_bus_is_unreached`: case9 with branches 4-5 and 5-6 out: `unreached` is `["bus-5"]`, and the sum of `pg_mw` is the load of the other buses.
- The Review Focus tests 1 to 5.
- `the_report_is_finite`: serialize the congested result and make sure that every number is finite (walk the `serde_json::Value`, no `null` other than `rate_a_mw`).

- [ ] **Step 2: Run `make test-one T=verify_opf` and see the tests fail to compile**

- [ ] **Step 3: Read `gencost` in `case.rs`**

`parse_py` and `parse_m` read `gencost` when the key is there, rows as read (no padding). A missing key is an empty `Vec`.

- [ ] **Step 4: Implement `opf.rs`**

Header comment: a port of the MATPOWER 8.1 legacy DC OPF (`opf_setup`, `dcopf_solver`, `makeAang`), BSD 3-clause, notice in NOTICE. Doc comments name the MATPOWER function that each part ports. The gencost row of `Net` generator `k` is `case.gencost[net.gen_ext[k]]`. Reuse `make_bdc` for `B`, `Bf`, `Pfinj`, `Pbusinj`. Build `Lin` and `H`, call `qps_mips` with `Opts { feastol: VIOLATION, ..Default::default() }`, then map the multipliers as the Global Constraints list them.

- [ ] **Step 5: Run `make test-one T=verify_opf` until it passes**

Set `PG_GATE`, `VA_GATE` and `PRICE_GATE` from the measured errors. If a golden fails with `NumericallyFailed` from an LU `Err`, apply the LU ruling of the Global Constraints.

- [ ] **Step 6: Gates, then the mutation run with `TESTS="verify_opf verify_mips power"`.**

- [ ] **Step 7: Commit** `feat(power): DC OPF on MIPS, checked against MATPOWER rundcopf`

### Task 3: Costs in diagrams, the route and the docs

**Files:**
- Modify: `src/power/case.rs` (`IGen.cost`, `Inline::to_case` fills `gencost`), `src/model/diagram/mod.rs` (generator block: `spec("cost", false, ParamKind::List)`), `src/model/diagram/power.rs` (`gen_row` reads `cost`), `src/model/diagram/import.rs` (`generators` writes `cost` from a `MODEL` 2 gencost row), `models/ieee9.yaml` and `templates/ieee14/ieee14.yaml` (`cost` on each generator)
- Modify: `src/studio/http.rs` (route), `docs/studio.md` (route table row, a section "Analyze: OPF" after "Analyze: PV and QV curves", the generator `cost` parameter), `docs/verification.md` (one golden line), `docs/superpowers/specs/2026-12-12-studio-analyze-design.md` (line 227: one sentence for tier 2d)
- Test: `tests/studio_analyze.rs`, `tests/power.rs`, `tests/ieee9.rs` (the import-case tests)

**Interfaces:**
- Consumes: `opf::dc_opf`, `opf::FEEDER_OPF`.
- Produces: generator parameter `cost`: polynomial coefficients, highest power first, in $/h with P in MW (MATPOWER gencost order). Inline YAML `gens: [{..., cost: [0.11, 5, 150]}]`. `IGen.cost: Vec<f64>` (`#[serde(default)]`). `to_case` writes one `gencost` row for each generator: `[2, 0, 0, n, cost...]`, or an empty row when `cost` is empty.
- Produces: `POST /api/diagrams/{name}/analyze/opf` (body ignored) returns `OpfResult`. An `Err` is 422 with its text. It takes the N-1 slot (409 when taken).

- [ ] **Step 1: Write the failing tests**

- `tests/power.rs`: `inline_gen_cost_reaches_the_case`: inline YAML with `cost: [0.11, 5, 150]` on one generator and none on the other gives `gencost == [[2, 0, 0, 3, 0.11, 5, 150], []]`.
- `tests/ieee9.rs`: `import_case_writes_the_cost`: importing committed case9 gives `gen_1` the `cost` `[0.11, 5, 150]`.
- `tests/studio_analyze.rs`:
  - `opf_route_on_ieee9`: 200, three generators, `cost` equals `f` of `opf_case9.json` within 1e-6 relative, and every `lmp` is the same within 1e-6 (no losses, no congestion). Ruling if the ieee9 diagram differs from case9 in a DC quantity (X, tap, shift, PD, GS, PMIN, PMAX, cost): compare with `opf::dc_opf` on the snapshot case, and write the difference in the test comment.
  - `opf_route_refuses_a_feeder` (422 `FEEDER_OPF`).
  - `opf_route_needs_costs`: with the `cost` of `gen_1` removed by an edit, 422 with the text that names its device.
  - `opf_route_takes_the_n1_slot`: with the slot held, the route gives 409.
  - `opf_needs_pmax_on_a_diagram_generator`: the ieee9 template with `pmax` removed from `gen_2` gives 422 with "OPF needs PMAX for every generator in service. gen_2 has none."
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement the cost path and the costs of the templates.** ieee9: `gen_1` `[0.11, 5, 150]`, `gen_2` `[0.085, 1.2, 600]`, `gen_3` `[0.1225, 1, 335]` (case9 gencost). ieee14: from the case14 gencost rows, generator by bus (`gen_1` `[0.0430293, 20, 0]`, `gen_2` `[0.25, 20, 0]`, `gen_3`, `gen_6`, `gen_8` `[0.01, 40, 0]`).
- [ ] **Step 4: Add the route next to `analyze/qv`**: `dc_reply(st, name, None, opf::FEEDER_OPF, |s| opf::dc_opf(&s.case, &s.gen_dev, &s.branch_dev))`.
- [ ] **Step 5: Docs.** `docs/studio.md`: what the OPF finds, the legacy MATPOWER path, the fields of the reply and their units, how a limit binds (`PTOL`), the cost rule and its errors, the note "DC OPF: no losses, no reactive power, no voltage limits.", and the generator `cost` parameter with an example. `docs/verification.md`: the golden line with `make golden-opf-committed` (`tests/golden/gen_opf.m`, `tools/golden-opf.sh`). Spec line 227: "Tier 2d, OPF, is a DC OPF on a Rust port of MATPOWER MIPS (the legacy `rundcopf` path, polynomial costs of degree 2 or less), checked against MATPOWER 8.1 run in Octave. AC OPF comes later on the same solver." Run `make docs`.
- [ ] **Step 6: Gates, then the mutation run with `TESTS="studio_analyze power verify_opf ieee9"`.**
- [ ] **Step 7: Commit** `feat(studio): DC OPF route and generator costs`

### Task 4: The OPF view

**Files:**
- Create: `studio/web/src/Opf.tsx`, `studio/web/src/Opf.test.ts`
- Modify: `studio/web/src/AnalyzePanel.tsx` (`"OPF"` last in `SUBS`, `"opf"` in the `busy` and `dc()` kind unions, `opf` state cleared in `go()`), `studio/web/src/api.ts` (`analyzeOpf(name)`, and `OpfResult`, `OpfBus`, `OpfGen`, `OpfBranch`, `Binding` types that mirror `opf.rs` field for field), `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the route of Task 3.
- Produces: `export function Opf({ opf, busy, run }: { opf: OpfResult | undefined; busy: boolean; run(): void })`.

- [ ] **Step 1: Write the failing tests.** Vitest, in the style of `Stability.test.ts`:
  - The view shows "Total cost: 5216.03 $/h. Solved in 12 iterations." and the note "DC OPF: no losses, no reactive power, no voltage limits."
  - The dispatch table has a row for each generator with Pg, Pmin and Pmax in MW, and "Pmax" or "Pmin" in the Limit column when `binding` lists it.
  - The LMP table has a row for each bus with its LMP in $/MWh and its angle in degrees.
  - The binding table lists each binding limit with its shadow price, or shows "No limit binds." when `binding` is empty.
  - `unreached` shows "Not connected to the grid: bus-5".
  - Before a run: "Run the OPF to see the cheapest dispatch."
  - `a late opf reply after a new run is dropped` (the `dc()` guard already exists. This test pins it for OPF.)
  - A 422 from the route shows its text in the view.
  - Playwright: update "Left, Right, Home and End move between the Power views" (End now goes to OPF). New test: open OPF on the ieee9 template, run it, see the total cost and three generator rows.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** Tables only, no chart (`Plot` draws lines over a time-like x axis, which does not fit one price for each bus). Busy text: "Solving the OPF...". A new Analyze run clears the result.
- [ ] **Step 4: `make web-check web-e2e` (`web-e2e` twice), commit** `feat(studio): OPF view in the Power tab`

### Task 5: Gates and the PR

The controller runs this step, not an implementer: the whole-branch review, the squash, the push and the PR. Implementers stop after Task 4.


- [ ] **Step 1:** Whole-branch gates: `make fmt-check lint dry deny test crap docs web-check web-e2e`, and `make mutate-changed BASE=origin/main TESTS="verify_mips verify_opf lu power studio_analyze ieee9"` with 0 survivors.
- [ ] **Step 2:** Make sure that a bead for AC OPF on `mips.rs` exists (`bd search "AC OPF"`). If not, create it with `--deps discovered-from:ferrofire-18h3.10.4`.
- [ ] **Step 3:** Squash to one commit, subject `feat(studio): DC optimal power flow in the Power tab`. Open the PR with the `open-pr` skill. Notes: the legacy MATPOWER path and why (`exp.use_legacy_core`), `feastol` 5e-6 from `opf.violation`, the cost parameter on generators, the reference bus rule that differs from MATPOWER, the Octave image digest.
