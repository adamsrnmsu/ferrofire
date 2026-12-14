# Studio Analyze, sub-project 2: Power tier 1, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a live run of a diagram with a balanced power case, the user opens Analyze and sees bus voltages against their limits, branch loading against `RATE_A`, losses, a violation list that opens the tags in the plot, and an N-1 table, all from the live state and without slowing the run.

**Architecture:** The run thread answers a snapshot request between two ticks with a copy of the effective case (`Power::effective()`), so the live `Model` is never shared. A new pure module `src/power/analyze.rs` turns a snapshot into a report and an N-1 table, with `pf::runpf` on clones (N-1 on a scoped thread pool with a time limit). A new REST route returns the report. A new Analyze panel in the right aside shows it.

**Tech Stack:** Rust (std threads, serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright. Reference tools for goldens: PYPOWER 5.1.19 and pandapower 3.5.6 (the pins in `make golden`).

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Part B and "Decisions after the builder check" 1, 3, 4, 5. Bead ferrofire-18h3.6 (epic ferrofire-18h3).

## Global Constraints

- No new Rust crate and no new npm package. The N-1 pool is `std::thread::scope`.
- The live run never pauses and never shares its `Model` (spec anti-goal). Analysis runs in `blocking()` on a snapshot.
- Solve options for every analysis solve: `enforce_q_lims: true`, `tol: 1e-8`, `max_it: 10`, warm start from the snapshot voltages (builder decision 3).
- Branch loading = max(|S_from|, |S_to|) in MVA / `RATE_A` x 100. `RATE_A` = 0 means no limit and no loading number (decision 5).
- N-1 loading uses the emergency rating `RATE_C` when it is above 0, else `RATE_A` (spec: "Keep `RATE_C` for the emergency check").
- An analysis solve fails over to a flat start after a split, and keeps the live island numbers (`prefer`), exactly as `Power::runpf` and `Power::solve` do. Both call one shared function.
- A bus with `VMAX` <= `VMIN` (this includes a MATPOWER file that leaves both columns 0) has no voltage limit. No default limits are made up here. Studio diagrams and `power: inline` already default to 1.1 and 0.9 (`case.rs` `d_vmax`), and line blocks carry `rate` as `RATE_A`.
- N-1: one request, time limit 30 s by default, clamp 1 s to 120 s. Rows for every outage that finished, and a `not_run` count (decision 4).
- Branch losses as pandapower gives them: `PF + PT` MW and `QF + QT` MVAr.
- Every violation names the live-run tags that the plot opens, in the pybennu names the run already publishes: `bus-N.voltage`, `branch-C_F-T.current` and `branch-C_F-T.source_mw`, `generator-N_bus-B.mvar`.
- JSON never carries NaN or infinity. A value with no meaning is `null`.
- Cut, for the user to approve: feeder models (`power.feeder`) get no report in this plan. The route says so. Bead ferrofire-nulq tracks the feeder report.
- The N-1 "run as scenario" link and the Scenarios tab belong to ferrofire-18h3.7, not to this plan.
- UI text follows Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap`, then `make mutate-changed BASE=origin/main TESTS="<the task's test binaries>"` with 0 survivors. Gates for Task 6: `make web-check web-e2e`.
- One test binary in the container: `make test-one T=<binary>` (Task 1 adds this target).
- Branch `feat/analyze-power`, worktree `~/git/ferrofire-wt-power`. One squashed commit for the PR at the end.

## Review Focus

1. The live solve has failed (`bus-alert.active` = 1) when the user presses Analyze. The report must say "Power flow did not converge", carry `converged: false`, and list no violations from stale numbers (Task 1 test `a_case_that_does_not_converge_reports_it_and_no_violations`).
2. Part of the grid is dead (an island in `deenergize` mode, or a bus with type 4). Its buses show status `dead` and are not low-voltage violations (Task 1 test `dead_buses_are_dead_not_low_voltage`).
3. A case with no limits (a hand-written `power: inline` case with 9 bus columns, `RATE_A` = 0) shows values and "no limit", and no violations (Task 1 test `a_case_without_limits_has_no_violations`).
4. The run stops, or was never started, when the request comes in. The route answers 404 "no live run for this diagram" at once and does not hang (Task 4 test `a_snapshot_of_a_stopped_run_is_not_running`, Task 5 test `analyze_without_a_run_is_404`).
5. N-1 on a case that does not finish inside the time limit. The answer has the rows that finished and the count of the rest, and the run keeps its step budget (Task 3 test `a_zero_budget_runs_no_outage_and_counts_them_all`, Task 5 test `the_run_keeps_its_budget_while_n1_runs`).

---

### Task 1: Limits, snapshot type and the base report

**Files:**
- Modify: `src/power/case.rs` (constants after `BASE_KV`)
- Modify: `src/power/mod.rs` (`pub mod analyze;`, `Snapshot`, `Power::snapshot`, `Grid::snapshot`)
- Create: `src/power/analyze.rs`
- Modify: `Makefile` (target `test-one`)
- Test: `tests/analyze_power.rs`

**Interfaces:**
- Produces:
  - `case::VMAX: usize = 11`, `case::VMIN: usize = 12`.
  - `pub struct Snapshot { pub case: Case, pub gen_dev: Vec<String>, pub branch_dev: Vec<String>, pub deenergize: bool, pub split: bool, pub prefer: Option<usize> }` in `src/power/mod.rs`, `#[derive(Clone, Debug)]`. `split` and `prefer` are what `Power::solve` would use now.
  - `pub(crate) fn runpf_retry(eff: &Case, o: &pf::Opts, split: bool) -> Result<pf::Solved, String>` in `src/power/mod.rs`: the body of today's `Power::runpf`, which now calls it. `case` is `effective()` (bus types and switched-off loads and shunts applied, warm VM and VA). `gen_dev[g]` and `branch_dev[r]` are the device names that the tags use (`generator-1_bus-1`, `branch-1_1-4`).
  - `Grid::snapshot(&self) -> Option<Snapshot>`, default `None`. `Power` returns `Some`.
  - In `src/power/analyze.rs`, all `#[derive(Serialize, Clone, Debug, PartialEq)]`, snake_case enums:
    - `pub fn report(s: &Snapshot) -> Report`
    - `pub struct Report { pub converged: bool, pub error: Option<String>, pub buses: Vec<BusRes>, pub branches: Vec<BranchRes>, pub totals: Totals, pub violations: Vec<Violation> }`
    - `pub struct BusRes { pub bus: i64, pub tag: String, pub vm: f64, pub va: f64, pub vmin: Option<f64>, pub vmax: Option<f64>, pub status: BusStatus }`, `pub enum BusStatus { Ok, Low, High, Dead, NoLimit }`
    - `pub struct BranchRes { pub device: String, pub from: i64, pub to: i64, pub on: bool, pub mva: f64, pub rate_a: Option<f64>, pub rate_c: Option<f64>, pub loading: Option<f64>, pub loss_mw: f64, pub loss_mvar: f64 }`
    - `pub struct Totals { pub gen_mw: f64, pub gen_mvar: f64, pub load_mw: f64, pub load_mvar: f64, pub loss_mw: f64, pub loss_mvar: f64 }`
    - `pub struct Violation { pub kind: ViolationKind, pub element: String, pub value: f64, pub limit: f64, pub tags: Vec<String> }`, `pub enum ViolationKind { LowVoltage, HighVoltage, Thermal, QLimit }`
    - `pub(crate) fn opts(s: &Snapshot) -> pf::Opts` (the Global Constraints options, `deenergize` and `prefer` from the snapshot), used again by Task 3. Every analysis solve goes through `runpf_retry(.., s.split)`.

- [ ] **Step 1: Add the `test-one` target**

`test-one: image   # one tests/ binary in the container: make test-one T=analyze_power ARGS="name"` with recipe `$(IN) cargo test --test $(T) $(ARGS)`. Run `make test-one T=verify_power`. Expected: `test result: ok`.

- [ ] **Step 2: Write the failing tests in `tests/analyze_power.rs`**

Build cases with `case::parse_m` from inline MATPOWER text (as `tests/verify_power.rs` `two_bus` does), then `Power::new_with(..)`, `solve()`, `snapshot().unwrap()`, `analyze::report(&s)`.

- `case9_report_has_every_bus_and_branch_and_balances`: `case::load_file("tests/golden/committed/case9.py")` through `Power`. 9 buses, 9 branches. `totals.gen_mw - totals.load_mw - totals.loss_mw` within 1e-6. Every branch of case9 has `rate_a = Some(..)` and `loading` = 100 x `mva` / `rate_a`.
- `low_voltage_bus_is_a_violation_naming_its_voltage_tag`: two-bus case, `VMIN` 0.95, heavy load so bus 2 solves below 0.95. One violation, kind `LowVoltage`, element `bus-2`, `tags == ["bus-2.voltage"]`, `limit == 0.95`. Bus 2 status `Low`.
- `overloaded_branch_is_a_thermal_violation`: same case, `RATE_A` under the flow. Kind `Thermal`, element `branch-1_1-2`, `tags == ["branch-1_1-2.current", "branch-1_1-2.source_mw"]`, `value` = loading percent, `limit == 100.0`.
- `a_generator_held_at_its_q_limit_is_a_violation`: PV generator with `QMAX` below its need. Kind `QLimit`, element `generator-1_bus-2`, `tags == ["generator-1_bus-2.mvar"]`, `value == limit == QMAX`.
- `a_case_without_limits_has_no_violations`: bus rows of 9 columns, `RATE_A` 0. `violations` empty, every bus `NoLimit`, every `loading` `None`.
- `dead_buses_are_dead_not_low_voltage`: three buses, branch 2-3 out, `Islands::Deenergize`. Bus 3 status `Dead`, no violation for bus 3.
- `a_case_that_does_not_converge_reports_it_and_no_violations`: load far past the nose. `converged == false`, `error == Some("Power flow did not converge")`, `violations` empty.
- `a_split_grid_keeps_the_live_island_numbers`: three-bus case, `Islands::Deenergize`, open the middle branch so it splits, `solve()`, take a snapshot. `snapshot.split == true`, `snapshot.prefer == Some(row of the reference island)`, and the report's dead buses equal the buses that `Power::bus_island` says are 0.
- `the_report_serializes_without_nan`: `serde_json::to_string(&report)` of the dead-bus case succeeds and contains no `NaN`.

- [ ] **Step 3: Run them to make sure they fail**

Run: `make test-one T=analyze_power`. Expected: compile error, `analyze` and `snapshot` not found.

- [ ] **Step 4: Implement**

`Power::snapshot` clones `effective()`, `gen_dev`, and the branch device names (`add_branches` already builds them, keep them in a new `br_dev: Vec<String>` field). `report` solves the snapshot case with `opts(s)`. On `Err` or `success == false` it returns the snapshot's own values with `converged: false` and no violations. Bus status: island 0 is `Dead`, no limit is `NoLimit`, else compare `VM` with `VMIN` and `VMAX`. Q limit: an in-service generator whose `QG` is within 1e-6 of `QMAX` or `QMIN`, with `QMAX > QMIN`. Totals sum in-service generators and the effective `PD`, `QD`. Keep the violations in the order low and high voltage, thermal, Q limit, then by element name.

- [ ] **Step 5: Run the tests to make sure they pass**

Run: `make test-one T=analyze_power`. Expected: 9 passed.

- [ ] **Step 6: Gates, then commit**

`make fmt-check lint dry deny test crap`, then `make mutate-changed BASE=origin/main TESTS="analyze_power"`: 0 survivors. Commit `feat(power): report bus limits, branch loading, losses and violations from a snapshot`.

### Task 2: Goldens against PYPOWER and pandapower, Q limits on

**Files:**
- Create: `tests/golden/gen_analyze.py`
- Create: `tests/golden/committed/analyze_case9.json`, `analyze_case14.json` (offline set, the case data is already committed)
- Modify: `Makefile` (`golden` runs `gen_analyze.py` into `target/golden` for all six cases, with the same `uv run` pins; target `golden-analyze-committed` writes the two committed files)
- Test: `tests/verify_analyze.rs`

**Interfaces:**
- Consumes: `analyze::report`, `Snapshot` (Task 1).
- Produces: the golden file schema `{"case": str, "tools": {"pypower": str, "pandapower": str}, "pypower": Cols, "pandapower": Cols, "loading": [f64|null], "loss_mw": [f64], "violations": [[kind, element]]}`, where `Cols` holds `VM VA PG QG PF QF PT QT` as in `tests/verify_power.rs` `cols`, and `loading`, `loss_mw` and `violations` come from the PYPOWER flows with the Global Constraints rules. Task 3 adds an `n1` key to the same files.

- [ ] **Step 1: Write `gen_analyze.py`**

PYPOWER is the primary reference (same Newton and the same Q-limit loop as `pf.rs`). PYPOWER `runpf` with `ENFORCE_Q_LIMS=1`, `PF_TOL=1e-12`. pandapower `runpp(enforce_q_lims=True, tolerance_mva=1e-12)` on `from_mpc` of the same case. Record both tool versions. Run `make golden` and `make golden-analyze-committed`. Expected: `analyze_case{9,14,30,57,118,300}.json` in `target/golden`, and the two committed files. As in `tests/verify_power.rs`, a missing golden is a failure, not a skip.

- [ ] **Step 2: Write the failing tests in `tests/verify_analyze.rs`**

- `committed_analyze_goldens_match_without_make_golden`: case9 and case14 from `tests/golden/committed`, same checks as the next two tests.
- `q_limited_solutions_match_both_references`: for each case in `target/golden`, the report's bus `vm` and branch flows against both references within the spec floor (VM 1e-6 pu, flows 1e-4 MW). Print the measured spread per column. Then set each gate to 10x the largest spread measured, with the measured value in a comment, as `tests/verify_power.rs` `GATES` does.
- If pandapower holds a different set of generators at a Q limit than PYPOWER on a case, that case keeps the PYPOWER gate only, and gets one entry in a `Q_LIMIT_SET_DIFFERS: &[(&str, &str)]` table (case, the generators and the cause seen), as `WIDER` does in `tests/verify_power.rs`. No silent skip.
- `loading_losses_and_violations_match_the_reference_rules`: `loading` and `loss_mw` within 1e-4, and the set of `(kind, element)` equal to the golden `violations`.
- `goldens_record_their_pinned_versions`: `tools` equal the `make golden` pins.
- In `tests/verify_tamu.rs`, `#[ignore]` (runs in `make tamu`): `analysis_of_activsg200_converges_and_matches_its_stored_flows`. The report on ACTIVSg200 converges, its branch flows are inside the existing ACTIVSg200 flow gates, and every `loading` equals 100 x `mva` / `RATE_A` of the file (spec: the PowerWorld-class anchor).

- [ ] **Step 3: Run, make the gates from the measured spreads, run again**

Run: `make test-one T=verify_analyze`. Expected first: fail on the placeholder gates, with the spreads printed. After the gates are set: 3 passed.

- [ ] **Step 4: Gates, then commit**

As Task 1, with `TESTS="analyze_power verify_analyze"`. Commit `test(power): check the analysis against PYPOWER and pandapower with Q limits on`.

### Task 3: N-1 with a time limit

**Files:**
- Modify: `src/power/analyze.rs`
- Modify: `tests/golden/gen_analyze.py`, the committed `analyze_case9.json` and `analyze_case14.json`
- Test: `tests/analyze_power.rs`, `tests/verify_analyze.rs`

**Interfaces:**
- Consumes: `Snapshot`, `opts` (Task 1).
- Produces:
  - `pub fn n_minus_1(s: &Snapshot, budget: std::time::Duration, threads: usize) -> NMinus1`
  - `pub struct NMinus1 { pub rows: Vec<OutageRow>, pub not_run: usize, pub skipped: Vec<String> }`
  - `pub struct OutageRow { pub element: String, pub kind: OutageKind, pub converged: bool, pub dead_buses: usize, pub worst_vm: Option<(String, f64)>, pub worst_loading: Option<(String, f64)>, pub violations: usize }`, `pub enum OutageKind { Branch, Generator }`
  - `pub fn free_threads() -> usize`: `available_parallelism() - 1`, at least 1.

- [ ] **Step 1: Write the failing tests**

- `each_in_service_branch_and_generator_gets_one_row`: case14. Rows = in-service branches + in-service non-slack generators. The slack generator is in `skipped` as `generator-1_bus-1 (slack)`.
- `a_radial_branch_outage_shows_dead_buses`: case with a radial bus. That outage row has `converged == true` and `dead_buses == 1`. N-1 always solves with `deenergize: true`.
- `a_zero_budget_runs_no_outage_and_counts_them_all`: `Duration::ZERO`. `rows` empty, `not_run` = number of outages.
- `n1_loading_uses_rate_c_when_it_is_set`: two parallel branches, `RATE_A` 100 and `RATE_C` 150 on the one left in service. Its outage row's worst loading is against 150.
- `rows_come_back_in_case_order_whatever_the_thread_count`: case30 with threads 1 and 4 gives equal `rows`.
- In `tests/verify_analyze.rs`, `branch_outages_match_pandapower`: for case9 and case14 (committed) and case30 (`target/golden`), each branch row's converged flag, worst VM and worst loading against the golden `n1` key, VM 1e-6, loading 1e-3 percent.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=analyze_power`. Expected: compile error, `n_minus_1` not found.

- [ ] **Step 3: Implement**

The outage list is built first. Workers take the next index from an `AtomicUsize` and check the deadline before each solve. Each solve clones the snapshot case (warm start), sets `BR_STATUS` or `GEN_STATUS` to 0 and calls `pf::runpf` with `opts(s)` and `deenergize: true`. Rows are sorted back to outage order. Add `n1` to `gen_analyze.py`: pandapower `in_service = False` per line or transformer, `runpp(enforce_q_lims=True)`, record converged, worst VM bus, worst loading from the flows against `RATE_C` when above 0, else `RATE_A`. Run `make golden` and `make golden-analyze-committed`.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=analyze_power` and `make test-one T=verify_analyze`. Expected: all pass. Print the case300 N-1 time with `free_threads()` from a `#[ignore]` test `case300_n1_time` that reads `target/golden/case300.py`, run once with `ARGS="--ignored --nocapture"`, and write the number in the commit body (spec open item "measure case300").

- [ ] **Step 5: Gates, then commit**

As Task 1. Commit `feat(power): run N-1 on a snapshot with a time limit`.

### Task 4: The live snapshot

**Files:**
- Modify: `src/power/analyze.rs` (`NO_POWER`, `FEEDER`)
- Modify: `src/model.rs` (`Model::power_snapshot`)
- Modify: `src/studio/run.rs` (`Run`, `drive`, `Runs::power_snapshot`)
- Test: `tests/studio_analyze.rs` (new binary)

**Interfaces:**
- Consumes: `Grid::snapshot` (Task 1).
- Produces:
  - `pub const NO_POWER: &str = "No power model in this diagram"` and `pub const FEEDER: &str = "Power analysis covers balanced cases. A feeder report is not done yet."` in `src/power/analyze.rs`.
  - `Model::power_snapshot(&self) -> Result<Snapshot, &'static str>`: `Err(NO_POWER)` with no power block, `Err(FEEDER)` when `Grid::snapshot` is `None`.
  - `Runs::power_snapshot(&self, name: &str) -> Result<Result<Snapshot, &'static str>, RunError>`: `RunError::NotRunning` when no run.
  - `Run.snaps: Mutex<Vec<std::sync::mpsc::Sender<Result<Snapshot, &'static str>>>>`.

- [ ] **Step 1: Write the failing tests in `tests/studio_analyze.rs`**

- `a_snapshot_of_a_running_ieee9_is_its_effective_case`: start `models/ieee9.yaml` with `Runs::start`, write `bus-5.load_mw` = 200, wait for a run event that shows it, take a snapshot. Bus 5 `PD == 200`. Bus count 9.
- `a_snapshot_of_a_stopped_run_is_not_running`: stop the run, then `power_snapshot` returns `Err(RunError::NotRunning)` in under 100 ms.
- `a_model_without_power_has_no_snapshot`: a model with no `power:` block gives `Ok(Err(NO_POWER))`.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_analyze`. Expected: compile error.

- [ ] **Step 3: Implement**

At the top of the `drive` loop, after the stop check, drain `run.snaps` and send `m.power_snapshot()` to each. `Runs::power_snapshot` pushes a sender, unparks the run thread, and waits with `recv_timeout(1 s)`. A closed channel or the timeout returns `RunError::NotRunning`.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=studio_analyze`. Expected: 3 passed.

- [ ] **Step 5: Gates, then commit**

As Task 1, with `TESTS="studio_analyze"`. Commit `feat(studio): answer a power snapshot request between two run ticks`.

### Task 5: The route, and the run budget under N-1

**Files:**
- Modify: `src/studio/http.rs` (route and handler)
- Modify: `.config/nextest.toml` (a `[[profile.default.overrides]]` with `filter = 'binary(studio_analyze)'` and `threads-required = 4`, so local `make crap` gets it too, the gap PR #62 closed for HELICS)
- Modify: `docs/studio.md` (one section "Analyze: Power")
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Runs::power_snapshot` (Task 4), `analyze::report`, `analyze::n_minus_1`, `analyze::free_threads` (Tasks 1, 3).
- Produces: `POST /api/diagrams/{name}/analyze/power`, body `{"n1": bool, "budget_s": f64}` (both optional, defaults `false` and 30, clamp 1 to 120). Reply 200: the `Report` JSON, plus `"n1": NMinus1` when asked. 404 `no live run for this diagram`. 422 with the text of `NO_POWER` or `FEEDER` (Task 4).

- [ ] **Step 1: Write the failing tests**

Use the in-process router as `tests/studio_range_live.rs` does (`tower::ServiceExt::oneshot`).
- `analyze_power_on_a_live_ieee9_returns_the_report`: 200, `buses` length 9, `converged` true, no `n1` key.
- `analyze_power_with_n1_returns_rows`: `{"n1": true}`, `n1.rows` not empty, `n1.not_run == 0`.
- `analyze_without_a_run_is_404`.
- `every_violation_tag_is_a_tag_of_the_run`: on ieee9 with a load on bus 5 that gives at least one violation and still converges (find the value in this test and use it again in Task 6), every `tags` entry of every violation is in the `TagInfo` list that `Runs::start` returned. A missing tag would make the "plot" button do nothing.
- `analyze_a_model_without_power_is_422`: body text `No power model in this diagram`.
- `the_run_keeps_its_budget_while_n1_runs`: a model with a synthetic 300-bus case (a ring of 300 buses, a generator every 30 buses, a load on every bus, built in the test as `power: inline`, because case300 data is not committed) at `dt` 0.1, run live, read `overruns` from the latest event, run N-1 with `budget_s` 30, read `overruns` again. The count does not grow.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_analyze`. Expected: 404 from the router on the new path.

- [ ] **Step 3: Implement the handler**

Parse the body with the existing `body()` helper. `blocking(move || ...)` takes the snapshot, then the report, then N-1 when asked. `RunError` already maps to 404. An `Err(&str)` snapshot maps to `refuse(StatusCode::UNPROCESSABLE_ENTITY, text)`.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=studio_analyze`. Expected: 9 passed.

- [ ] **Step 5: Gates, then commit**

As Task 1. Commit `feat(studio): add the analyze power route`.

### Task 6: The Analyze panel and its Power tab

**Files:**
- Modify: `studio/web/src/api.ts` (types and `analyzePower`)
- Create: `studio/web/src/AnalyzePanel.tsx`, `studio/web/src/analyze.ts` (pure helpers)
- Modify: `studio/web/src/App.tsx` (an `analyze` toggle next to Tutor, a branch in the aside chain at line 267)
- Modify: `studio/web/src/theme.css`
- Test: `studio/web/src/analyze.test.ts`, `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the route (Task 5), the store action `{ type: "plotTags", tags }` (part 1).
- Produces: `analyzePower(name: string, n1: boolean): Promise<PowerReport>` and TypeScript types that mirror Task 1 and Task 3 field names exactly. In `analyze.ts`: `worstFirst(b: BranchRes[]): BranchRes[]` (loading descending, `null` last), `fmtLoading(x: number | null): string` (`"no limit"` for `null`, else `"87.5 %"`), `busLabel(s: BusStatus): string` (`ok`, `low`, `high`, `dead`, `no limit`).

- [ ] **Step 1: Write the failing vitest tests**

`worstFirst` puts `null` loadings last and keeps the order of equal loadings. `fmtLoading(null) === "no limit"`, `fmtLoading(87.46) === "87.5 %"`. `busLabel("no_limit") === "no limit"`.

- [ ] **Step 2: Run them to make sure they fail**

Run: `cd studio/web && npx vitest run src/analyze.test.ts`. Expected: module not found.

- [ ] **Step 3: Implement the helpers and the panel**

The "Analyze" button in the header shows only during a run. Opening the panel runs the base analysis at once (one click, spec goal). The panel has one tab, Power, with sub-tabs Buses, Branches, Violations and N-1, and a button "Analyze again". The N-1 sub-tab has a button "Run N-1" that sends `n1: true`. Each violation row has a "plot" button that dispatches `plotTags` with its `tags`. A 422 or 404 shows the server text in place of the tables. `converged: false` shows "Power flow did not converge" above the tables. The aside gets the class `analyze`, 520 px wide, tables scroll.

- [ ] **Step 4: Write `e2e/analyze.spec.ts`**

- "Analyze shows the ieee9 report": run ieee9, press Analyze, the Buses table has 9 rows, the Violations sub-tab says "No violations".
- "A violation opens its tags in the plot": write `bus-5.load_mw` with the value from the Task 5 test `every_violation_tag_is_a_tag_of_the_run` through `POST /api/diagrams/ieee9/run/writes`, press "Analyze again", a violation row appears, and its "plot" button makes the plot picker show that row's tags as picked.
- "N-1 lists the outages": press "Run N-1", the table has one row per in-service branch and non-slack generator of case9 (9 + 2).

- [ ] **Step 5: Run the web gates**

Run: `make web-check web-e2e`. Expected: all pass. Run `web-e2e` twice.

- [ ] **Step 6: Commit**

Commit `feat(studio): add the Analyze panel with the Power tab`.

### Task 7: Whole-branch check and PR

- [ ] **Step 1:** `make fmt-check lint dry deny test crap web-check web-e2e`. Expected: all pass.
- [ ] **Step 2:** `make mutate-changed BASE=origin/main TESTS="analyze_power verify_analyze studio_analyze"`. Expected: 0 survivors.
- [ ] **Step 3:** Squash the branch into one commit `feat(studio): analyze power on the live run: limits, loading, violations and N-1`, with the review fixes and the case300 N-1 time in the body. Open the PR with the `open-pr` skill. Close ferrofire-18h3.6 when it merges.
