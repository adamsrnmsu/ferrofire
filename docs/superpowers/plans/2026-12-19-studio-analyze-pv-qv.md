# Studio Analyze, tier 2c: PV and QV curves (voltage stability margin), implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Power tab gets a "Stability" view. A "PV curve" button grows every load and every generator together until the voltage collapses, and shows the load margin, the weakest bus and the bus voltages against the total load. A "QV curve" button sweeps the voltage of one load bus and shows the reactive power that bus needs at each voltage, and its reactive margin.

**Architecture:** A new `src/power/cpf.rs` ports MATPOWER 8.1 `runcpf` (legacy loop, pseudo arc length, fixed step, nose stop, no limits) on top of the dense Newton parts of `pf.rs`. The QV curve is a sweep of ordinary Newton power flows with the chosen bus held at each voltage. Goldens come from MATPOWER 8.1 run in GNU Octave in a Debian arm64 container. Two new routes serve the reports, and a new Power sub-tab draws them.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright. Goldens: MATPOWER 8.1 at commit `1a828c7af590714499284e36ee9c81273388c594`, GNU Octave from Debian trixie apt, in a new image `ff-octave:trixie`. No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Users/Goals tier 2 (line 29), sub-project 5 (line 227). Bead ferrofire-18h3.10.3 (parent ferrofire-18h3.10, epic ferrofire-18h3). User decisions 2026-12-19: PV and QV in one PR; PV load growth scales all loads at constant power factor and all generators in proportion to their base output; goldens from MATPOWER `runcpf` in an Octave container. Research notes with the full `runcpf` algorithm: `/private/tmp/claude-501/s/499842639668/scratchpad/cpf-research.md` (copies of the MATPOWER sources in `.../scratchpad/mpsrc/`).

## Global Constraints

- No new Rust crate and no new npm package. CI does not run Octave. Only the committed goldens are used by tests.
- PV curve, as MATPOWER `runcpf(base, target)` with default options:
  - Base: the island case solved by Newton (tol 1e-8, 10 iterations) from the case VM and VA, generator buses at VG. Not converged: `Err` "PV curve: the base case does not converge".
  - Target: base loads `PD`, `QD` times `GROWTH = 2.0`, and `PG` of every in-service generator not on a REF bus times `GROWTH`. `QG` is not scaled. So `Sxfr = (GROWTH - 1) (Cg PG_nonref - (PD + j QD)) / baseMVA`, and the injection at lambda is `S(lam) = Sb + lam Sxfr`. With `GROWTH = 2`, lambda is the fraction the load grew. The REF bus takes up the rest.
  - `Sxfr` all zero: `Err` "PV curve needs load or generation to grow on the island".
  - State `x = [Va(pv); Va(pq); Vm(pq); lam]`, angles in radians. Tangent `z` over `[Va(all); Vm(all); lam]`, 2-norm 1, entries of ref Va and pv/ref Vm 0.
  - Pseudo arc length (parameterization 3): `P = z_prev' (x - x_prev) - step`. The augmented Jacobian is `[J_pf, dF/dlam; dP/dx, dP/dlam]`, `dF/dlam = -[Re Sxfr(pv,pq); Im Sxfr(pq)]`.
  - First tangent: solve with the last row `[0 ... 0 1]` (natural), right side `e_last`, then normalize. Each later tangent: the last row is the previous tangent, right side `e_last`, normalize.
  - Predictor: `x_hat = x + step z`. Corrector: Newton on `[F; P] = 0`, `F` the power mismatch at `S(lam)`, tol 1e-8 on the inf-norm of the whole vector with the P row, 10 iterations.
  - `STEP = 0.05` fixed (no step adaptation). `NOSE_TOL = 1e-5`. `MAX_STEPS = 2000`.
  - Nose: the event value is `z_lam` of the tangent at each new point. A sign change with `|z_lam| > NOSE_TOL` rolls back to the previous point and retries with `step * ef_prev / (ef_prev - ef_new)` (secant). A retry that undershoots is accepted, and the next step is `step_scale * (rolled-back step - accepted step)` with the secant of the two ef values, as `cpf_detect_events`. More than 26 rollbacks: `Err` "PV curve: could not locate the nose". `|z_lam| <= NOSE_TOL`: accept the point, stop, `nose = true`.
  - A corrector that does not converge ends the curve at the last accepted point: `nose = false`, `stop` "The power flow did not converge after a load growth of 61.2 percent. The curve ends there." `MAX_STEPS` reached: `nose = false`, `stop` "No nose in 2000 steps. The curve ends there."
  - Q, P, V and flow limits are not used (MATPOWER default). The UI and the docs say: "Generator limits are not used. The real margin can be smaller."
- QV curve at one bus `k`:
  - `k` must be a bus of the island, of type PQ, with no in-service generator. Errors: "QV curve: no bus bus-99", "QV curve: bus-7 is not connected to a reference bus", "QV curve needs a load bus. bus-2 has a generator in service." Base not converged: "QV curve: the base case does not converge".
  - Hold `k` at `Vset` as a PV bus with no Q limit. `q_mvar = Im(V_k conj(Ybus V)_k) baseMVA + QD_k` (the reactive power a source at `k` must inject).
  - Points on an absolute grid: `V0` (the base solved Vm at `k`), plus `i / 100` for `i` in `50..=120`, skipping a grid point within 1e-6 of `V0`. The up sweep takes the grid points above `V0` in ascending order, the down sweep the points below `V0` in descending order. Each point is solved by Newton (tol 1e-8, 10 iterations) warm from the previous point of the same sweep (the base solution for the first). The down sweep stops at the first point that does not converge: `stop` "The power flow did not converge below 0.62 pu." (the last converged `v`). The up sweep stops the same way, with no text. `QV_VMIN = 0.5`, `QV_VMAX = 1.2`, `QV_STEPS = 100` (points per pu).
  - Report rows in ascending `v`. `q_min_mvar` and `v_at_q_min` from the lowest `q_mvar`. `min_found` is false when the lowest `q_mvar` is the lowest-voltage point.
- Island: the in-service buses reached from a REF bus with an in-service generator (the rule of `sc.rs` `island`). Give `island` a `what: &str` argument for its error, "{what} needs a reference bus with a generator in service". `sc.rs` passes "Short circuit", so its text does not change. Other buses go in `unreached`.
- Report names: `buses` in case order, each `{name: "bus-5", load_bus: bool}` (load bus = PQ with no in-service generator). `load_mw[i] = base_load_mw (1 + lam[i])`, `base_load_mw` the sum of `PD` on the island. `margin_mw = max_lam base_load_mw`. `weakest` = the load bus with the lowest Vm at the last point, `None` without a load bus.
- Feeder: 422 `FEEDER_STAB` = "PV and QV curves cover balanced cases. A feeder report has voltage and current only." No power block: 422 `NO_POWER`.
- A PV curve is hundreds of Newton solves, so both routes take the N-1 slot (`n1_slot(&runs, true)`, 409 when taken), as `analyze/fixes` does. The slot moves into the blocking task.
- `base_load_mw` 0 or below: `Err` "PV curve needs load on the island" (the chart x axis is the load).
- JSON never carries NaN or infinity.
- UI and docs text follow Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap docs`, then `make mutate-changed BASE=<task base sha> TESTS="<the task's test binaries>"` with 0 survivors. Before the first mutation run of a task, break one changed line by hand and see the narrowed test command fail. Task 3 also runs `make web-check web-e2e`, `web-e2e` twice.
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-10-3`, worktree `~/git/ferrofire-wt-18h3-10-3`. One squashed commit for the PR at the end.

## Review Focus

1. A base case close to the nose (case9 loads and generation times 2.6): the curve has a few points, `nose` is true, `max_lam` is small and positive, no panic. Task 1 test `a_base_near_the_nose_still_finds_it`.
2. A base case past the nose (case9 times 4): an `Err` with the base text, not a panic or an empty curve. Task 1 test `a_base_past_the_nose_is_an_error`.
3. The warm start in `Snapshot.case` must not change the answer: a flat start and a solved start give the same `max_lam` within 1e-9. Task 1 test `pv_does_not_depend_on_the_start`.
4. A bus that is cut off is in `unreached`, and QV at that bus gives its error. Task 1 test `a_cut_off_bus_is_unreached`.
5. A new Analyze run while a PV or QV request runs: the late reply must not bring back an old chart. Task 3 test `a late pv reply after a new run is dropped`.
6. A second PV click, or an N-1 run, while a PV curve runs: 409 with the busy text, shown in the view, and the first curve still arrives. Task 2 test `pv_route_takes_the_n1_slot`.

---

### Task 1: The PV and QV engine and its Octave goldens

**Files:**
- Create: `src/power/cpf.rs` (`pub mod cpf;` in `src/power/mod.rs`)
- Modify: `src/power/pf.rs` (visibility only: `pub(super)` on the Newton parts `cpf.rs` uses), `src/power/sc.rs` (`island` gets `what`, `pub(super)`)
- Create: `docker/octave/Dockerfile`, `tools/golden-cpf.sh`, `tests/golden/gen_cpf.m`; commit `tests/golden/committed/cpf_case9.json`, `cpf_case14.json`
- Modify: `Makefile` (new target `golden-cpf-committed`, not part of `golden` or `test`), `NOTICE` (MATPOWER BSD 3-clause text, if not there), `.gitignore` only if `target/` is not already ignored
- Test: `tests/verify_cpf.rs` (new binary)

**Interfaces:**
- Produces in `cpf.rs`:
  - `pub const GROWTH: f64 = 2.0; STEP = 0.05; NOSE_TOL = 1e-5; MAX_STEPS: usize = 2000; QV_VMIN = 0.5; QV_VMAX = 1.2; QV_STEPS = 100.0;` and `pub const FEEDER_STAB: &str`.
  - `#[derive(Serialize, Clone, Debug, PartialEq)] pub struct PvBus { pub name: String, pub load_bus: bool }`
  - `#[derive(Serialize, Clone, Debug)] pub struct PvCurve { pub buses: Vec<PvBus>, pub lam: Vec<f64>, pub load_mw: Vec<f64>, pub vm: Vec<Vec<f64>> /* vm[point][bus], bus order of buses */, pub base_load_mw: f64, pub max_lam: f64, pub margin_mw: f64, pub nose: bool, pub weakest: Option<String>, pub stop: Option<String>, pub unreached: Vec<String> }`
  - `#[derive(Serialize, Clone, Debug)] pub struct QvCurve { pub bus: String, pub v0: f64, pub v: Vec<f64>, pub q_mvar: Vec<f64>, pub q_min_mvar: f64, pub v_at_q_min: f64, pub min_found: bool, pub stop: Option<String> }`
  - `pub fn pv_curve(case: &Case) -> Result<PvCurve, String>`
  - `pub fn qv_curve(case: &Case, bus: &str) -> Result<QvCurve, String>`

- [ ] **Step 1: The Octave image and the golden script**

`docker/octave/Dockerfile`: `FROM debian:trixie@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2`, `apt-get install -y --no-install-recommends octave` (use `docker/apt-retry` if that is the house pattern). `tools/golden-cpf.sh`: fetch MATPOWER at commit `1a828c7af590714499284e36ee9c81273388c594` into its own empty folder `target/matpower-src/` with `git init` plus `git fetch --depth 1 https://github.com/MATPOWER/matpower.git <commit>` and `git checkout FETCH_HEAD` (the commit hash verifies the content), build `ff-octave:trixie` if missing, then one `docker run --rm` with the source read-only and `tests/golden/committed` writable, running `tests/golden/gen_cpf.m`. Makefile `golden-cpf-committed:` calls the script, with a one-line comment like the other golden targets.

`gen_cpf.m`, for `case9` and `case14`:
- `mpopt = mpoption('verbose', 0, 'out.all', 0, 'cpf.stop_at', 'NOSE', 'exp.use_legacy_core', 1)`. The port follows the legacy loop, so the goldens must come from it. Write `"core": "legacy"` into the JSON. Ruling if the legacy core cannot be selected: use the default core, write `"core": "mp-core"`, and compare only `max_lam` and the points before the first rollback.
- PV: `mt = mb; mt.bus(:, [PD QD]) *= 2; mt.gen(:, PG) *= 2; r = runcpf(mb, mt, mpopt)`. Write `base_vm` (the solved base Vm, from `runpf(mb)`), `max_lam`, `lam` (`r.cpf.lam`), `vm` (`abs(r.cpf.V)'`, one row per point, case bus order), `base_load_mw`.
- QV at bus 5 of case9 and bus 14 of case14, the research method: set that bus to type PV, add a generator with `QMAX 9999`, `QMIN -9999`, `PG 0`, sweep `VG` as the Global Constraints (V0 point, up, down, warm start from the previous result of the same sweep, stop the down sweep at the first failure). Write `bus`, `v0`, `v`, `q_mvar` (the added generator's `QG`), ascending in `v`.
- Header fields: `tool` (MATPOWER commit), `octave` (`version()`), `image` (the digest), `core`. Numbers with at least 15 significant digits.

Commit only the two JSON files and the scripts, never MATPOWER case files or the source.

Run `make golden-cpf-committed` now (one docker job), so that the Step 2 tests have their JSON. Then compare `base_vm` with a ferrofire base solve of the committed case (a throwaway check, or write `base_matches_matpower` first). Ruling if they differ by more than 1e-8: the MATPOWER and committed case data differ. Then `tools/golden-cpf.sh` writes the committed case to a MATPOWER `.m` file in `target/` (from `tests/golden/committed/<case>.py`, with uv and PYPOWER 5.1.19 as the other golden targets use), and `gen_cpf.m` loads that file instead of `loadcase('<case>')`.

- [ ] **Step 2: Write the failing tests in `tests/verify_cpf.rs`**

Load committed case9 and case14 as `verify_sc.rs` does.
- `base_matches_matpower` (each case): the ferrofire base solve Vm equals `base_vm` within 1e-8. This catches a case data difference first.
- `pv_matches_matpower_case9`, `pv_matches_matpower_case14`: same point count, every `lam` and every `vm` within 1e-6, `max_lam` within 1e-6, `nose` true. Ruling if the points differ only after the first rollback: compare `max_lam` and the points before the first rollback, and write the reason in the test comment.
- `qv_matches_matpower_case9`, `qv_matches_matpower_case14`: compare `q_mvar` at every `v` both sides solved. The last point of each sweep may differ by one grid step. Set the gate from the measured error with a margin of 10 (as `Z0_GATE` in `verify_sc.rs`), named `QV_GATE`, and write the measured value in its comment.
- `the_goldens_come_from_the_legacy_core`: `core` is `"legacy"` (drop this test only under the Step 1 ruling).
- `a_base_near_the_nose_still_finds_it`, `a_base_past_the_nose_is_an_error`, `pv_does_not_depend_on_the_start`, `a_cut_off_bus_is_unreached` (Review Focus 1 to 4).
- `qv_refuses_a_generator_bus`, `qv_refuses_an_unknown_bus` (the error texts).
- `pv_without_growth_is_an_error` (every PD, QD and non-REF PG 0), `pv_without_load_is_an_error` (every PD 0, generators still grow).
- `the_report_is_finite`: serialize both reports and check every number is finite (walk the `serde_json::Value`, no `null`).

- [ ] **Step 3: Run `make test-one T=verify_cpf` and see the tests fail to compile**

- [ ] **Step 4: Implement `cpf.rs`**

Reuse `ext2int`, `bustypes`, `branch_y`, `make_ybus`, `make_sbus`, `initial_voltages`, `mismatch`, `jacobian`, `newtonpf` and `lu_solve` from `pf.rs`. The augmented Jacobian is the `jacobian` block with one more row and column. Header comment: a port of MATPOWER 8.1 `runcpf` (legacy loop) and its `cpf_*` helpers, BSD 3-clause, notice in NOTICE. Doc comments name the MATPOWER function each part ports.

- [ ] **Step 5: Run `make test-one T=verify_cpf` until it passes, then the gates and the mutation run with `TESTS="verify_cpf verify_sc"`.**

- [ ] **Step 6: Commit** `feat(power): PV and QV curves, checked against MATPOWER runcpf`

### Task 2: Routes and docs

**Files:**
- Modify: `src/studio/http.rs` (routes), `docs/superpowers/specs/2026-12-12-studio-analyze-design.md` (line 227: one sentence for tier 2c, as #145 added for 2b), `docs/studio.md` (a "PV and QV curves" section after "Short circuit"), `docs/verification.md` (one line: the goldens and how to make them again)
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `cpf::pv_curve`, `cpf::qv_curve`, `cpf::FEEDER_STAB`.
- Produces: `POST /api/diagrams/{name}/analyze/pv` (body ignored) returns `PvCurve`. `POST /api/diagrams/{name}/analyze/qv` with body `{"bus": "bus-5"}` returns `QvCurve`. An `Err` is 422 with its text. Both take the N-1 slot (409 when taken): a `dc_reply` variant that moves the slot into the blocking task.

- [ ] **Step 1: Write the failing tests**: `pv_route_on_ieee9` (200, `nose` true, `load_mw[0]` equals the case load), `qv_route_on_ieee9` (200 at a load bus of the ieee9 template, `v` ascending), `qv_route_refuses_a_generator_bus` (422 with the text), `pv_route_refuses_a_feeder` (422 `FEEDER_STAB`), `pv_route_takes_the_n1_slot` (with the slot held, the route gives 409), `pv_follows_a_moved_slack` (a `bus_slack` tag write that moves the slack changes `load_mw` or `max_lam`, because the routes read `Snapshot.case`).
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Add the two routes next to `analyze/short_circuit`.**
- [ ] **Step 4: Docs.** `docs/studio.md`: what each curve shows, how the load grows, the margin, the limits sentence, the errors. `docs/verification.md`: the goldens line with `make golden-cpf-committed`. Run `make docs`.
- [ ] **Step 5: Gates, mutation with `TESTS="studio_analyze verify_cpf"`, commit** `feat(studio): PV and QV routes`

### Task 3: The Stability view

**Files:**
- Create: `studio/web/src/Stability.tsx`, `studio/web/src/Stability.test.ts`
- Modify: `studio/web/src/AnalyzePanel.tsx` (a new Power sub-tab "Stability" for balanced reports), `studio/web/src/api.ts` (`analyzePv`, `analyzeQv`, `PvCurve`, `QvCurve` types that mirror `cpf.rs` field for field), `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the two routes of Task 2.

- [ ] **Step 1: Write the failing tests.** Vitest: the PV view shows "Load can grow by 1234 MW (61 percent) before the voltage collapses. The weakest bus is bus-5.", the limits sentence, and a `stop` text when set. The QV view shows "bus-5 can take 45.6 MVAr more reactive load before the voltage collapses." when `q_min_mvar < 0`, and "bus-5 needs reactive power now." when it is 0 or above. `a late pv reply after a new run is dropped` (Review Focus 5). The guard does not exist yet: `dc()` in `AnalyzePanel.tsx` calls its setter even after `seq` moved on. Put the `my === seq.current` check into `dc` itself, so the DC screen, sensitivity, short circuit, PV and QV all get it. A 409 shows the busy text in the view (Review Focus 6). Playwright: open Stability on the ieee9 template, run PV, see the chart and the margin text, pick a bus, run QV, see its chart.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** PV chart: x is `load_mw`, one line for each of the weakest 6 load buses by Vm at the last point, the weakest first. Reuse `Plot` from `PlotChart.tsx` if its x axis can show plain numbers with a unit. Else draw a small SVG with `scale` and `path` from `plot.ts`. QV chart: x is `v`, y is `q_mvar`. The QV bus picker lists the load buses of the last PV reply, the weakest bus first and selected. Before a PV run the QV button is off, with the text "Run the PV curve first." A new Analyze run clears both charts. Busy texts: "Growing the load..." and "Sweeping the bus voltage...".
- [ ] **Step 4: `make web-check web-e2e` (`web-e2e` twice), commit** `feat(studio): PV and QV charts in the Power tab`

### Task 4: Gates and the PR

- [ ] **Step 1:** Whole-branch gates: `make fmt-check lint dry deny test crap docs web-check web-e2e`, and `make mutate-changed BASE=origin/main TESTS="verify_cpf verify_sc studio_analyze"` with 0 survivors.
- [ ] **Step 2:** Squash to one commit, subject `feat(studio): PV and QV voltage stability curves in the Power tab`. Open the PR with the `open-pr` skill. Notes: limits not used, fixed step 0.05, which MATPOWER core made the goldens, the Octave image digest.
