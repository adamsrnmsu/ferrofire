# Studio Analyze, sub-project 4: fix suggestions, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When the Power tab finds a violation, an island or a solve that does not converge, the user presses "Suggest fixes" and gets a short, ranked list of actions. Each action was solved on a copy of the live power model and clears the problem with no new violation. A "Try as scenario" button sends the action to the Scenarios tab. An N-1 row with violations gets the same button, on request.

**Architecture:** The run thread gives a clone of the live `Power` (one read job between two ticks). Off the run thread, `power::fixes::suggest` makes candidate actions from a rule table. Every candidate is a list of power tag writes. Each candidate is solved through `Power::scenario`, the same path the Scenarios route uses, so "Try as scenario" shows the same result by construction. A shared time-boxed thread pool (taken out of `n_minus_1`) runs the candidates.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright. No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Part D ("Fix suggestions for violations"), and "Decisions after the builder check" 1 and 2. Bead ferrofire-18h3.8 (epic ferrofire-18h3). Builds on 18h3.6 (Power tab, N-1) and 18h3.7 (Scenarios tab, `runScenario`, `Power::scenario`).

## Global Constraints

- No new Rust crate and no new npm package.
- Studio never writes a fix to the live run. A fix runs on a clone of `Power`. The user applies it only through the Scenarios tab or a tag write (spec Part D).
- Balanced models only. A feeder gets 422 `FEEDER_FIXES` = "Fix suggestions cover balanced cases. A feeder report has voltage and current only." A model with no power block gets 422 `NO_POWER`, as the Power route does.
- Every candidate is a list of `(tag, f64)` writes on power tags. It is solved as `analyze::report(&p.scenario(&(base ++ fix)).1)`. The base report is `analyze::report(&p.scenario(&base).1)`. `base` is the request's edits as writes (empty for the Power tab).
- A candidate is kept when it converges, `analyze::delta(base, cand)` has the problem's violation in `removed`, and no candidate violation is new by `analyze::is_new` (made `pub(crate)`): none that the base lacks, and none worse than in the base. Ruling: the bead's "violation-free" means this. A fix for one violation cannot be asked to clear every other violation of the base. For an island: the count of dead buses (status dead, bus type not `NONE`) goes down and no violation is new by `is_new`. For a base that does not converge: the candidate converges, and `removes` is empty.
- A candidate never writes a tag that a base edit writes. So an N-1 row never gets "close the branch that is out" as its fix.
- Rule table, per problem. "Nearest" = fewest in-service branches away (BFS from the bus, ties in case row order), at most `NEAREST = 3`.
  - Low voltage at bus b: (setpoint) raise `VG` of each of the 3 nearest in-service generators; (setpoint) move `TAP` of each in-service transformer (`TAP != 0`) with an end at b, down when b is its to bus, up when b is its from bus; (switching) at b and the 2 nearest other buses, switch on a shunt that is off (`shunt-1_bus-<n>.active` = 1.0) when its `nominal_mvar` is above 0 (one step, size |`nominal_mvar`|); (switching, user decision 2026-12-17) at b, add new shunt capacity: `bus-<n>.shunt_mvar` = `BS` + 10 MVAr per step, 5 steps. The action text says "new capacitor, not in the model"; (shed) cut `PD` and `QD` at b by the same fraction, when `PD > 0`.
  - High voltage at bus b: the same setpoint actions in the other direction, switching on an off shunt with `nominal_mvar` below 0 (a reactor), and new capacity at b in 10 MVAr steps down (`BS` may go below 0, a new reactor). No load shed.
  - Thermal on branch f-t: the sending end s is f when `PF >= 0`, else t. `PF` comes from one solve of the base in `fixes` (`runpf_retry(&snap.case, &analyze::opts(&snap), snap.split)`, read from `Solved.case`), because `BranchRes` has no signed flow; r is the other end. (redispatch) for the 3 nearest non-slack generators to s (`PG > PMIN`) and the 3 nearest to r (`PG < PMAX`), move the same MW down at the s generator and up at the r generator, each pair once. When one side has no such generator, move the other side alone (the slack takes the rest). (switching) close each out-of-service branch with both ends within 1 branch of f or t. (shed) cut load at each of the 3 nearest loaded buses to r.
  - Q limit on generator g at bus b: at `QMAX`, the low-voltage actions at b plus `VG` of g down; at `QMIN`, the high-voltage actions at b plus `VG` of g up.
  - Island (dead buses not of type `NONE`): (switching) close each out-of-service branch with one end on a dead bus and the other on a live bus.
  - No convergence: (switching) close each out-of-service branch.
- A ladder is one action on one element, tried at step 1, 2, ... up to its last step. The ladder stops at the first step that is kept. Steps: `VG` 0.01 pu, 5 steps, `VG` kept in [0.9, 1.1]; `TAP` 0.00625, 8 steps, kept in [0.9, 1.1]; a shunt switch has 1 step; new shunt capacity 10 MVAr, 5 steps; shed 10 % of the bus load, 10 steps; redispatch 10 % of the branch's `|PF|` MW, 5 steps, each generator kept in [`PMIN`, `PMAX`]; a branch close has 1 step. A step that leaves the range ends the ladder.
- Tags written: `<gen_dev>.voltage` (VG), `<branch_dev>.turns_ratio` (TAP), `shunt-1_bus-<n>.active` (shunt on), `bus-<n>.shunt_mvar` (new capacity), `bus-<n>.load_mw` and `bus-<n>.load_mvar` (PD, QD), `<gen_dev>.mw` (PG), `<branch_dev>.active` = 1.0 (close). Values are absolute (new value, not a change).
- Ranking inside one problem: violations removed (more first), then class (`setpoint` < `switching` < `redispatch` < `shed`), then size (smaller first), then the action text. For a base that does not converge: fewer violations first, then the same keys. Size: |ΔVG| pu, |ΔTAP|, |`nominal_mvar`| per shunt switched, |ΔBS| MVAr of new capacity, 1 per branch closed, MW moved, MW shed. Same edits listed once. At most `MAX_FIXES = 5` per problem.
- The search shares the N-1 slot: while an N-1 or a fix search runs on the server, a second one gets 409 "An N-1 or a fix search is already running. Try again when it ends." Time budget: `budget_s`, default 30, clamped to 1..=120. Ladders that did not start count in `not_run`.
- JSON never carries NaN or infinity.
- UI text follows Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap docs`, then `make mutate-changed BASE=<task base sha> TESTS="<the task's test binaries>"` with 0 survivors. Gates for Task 5: also `make web-check web-e2e`, `web-e2e` twice.
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-8`, worktree `~/git/ferrofire-wt-18h3-8`. One squashed commit for the PR at the end.

## Review Focus

1. A fix for an N-1 row must not undo the outage (closing the branch that the row took out). Task 3 test `a_fix_never_writes_a_tag_the_base_edits_write`.
2. "Try as scenario" must reproduce the fix: the fix's edits posted to `analyze/scenarios` show the problem in `delta.removed` and an empty `delta.added`, on ieee9, whose generator `mw` tags are driven by wires. Task 4 test `every_fix_reproduces_through_the_scenarios_route`.
3. Redispatch must never write the slack generator's `mw` (its PG is solved, so the write does nothing) and must keep every generator in [PMIN, PMAX]. Task 3 test `redispatch_skips_the_slack_and_keeps_pg_in_range`.
4. The budget runs out mid-search. The reply still lists every problem, keeps the fixes found, and counts the ladders that did not start. Task 2 test `a_zero_budget_lists_every_problem_and_runs_nothing`.
5. A high voltage must never get a load shed, and a low voltage at a bus with no load gets no shed. Task 2 test `high_voltage_never_sheds_and_an_empty_bus_never_sheds`.

---

### Task 1: The thread pool, the power copy, and shared write mapping

**Files:**
- Modify: `src/power/analyze.rs` (new `pool`, `n_minus_1` uses it)
- Modify: `src/power/mod.rs` (`Grid::balanced`)
- Modify: `src/model.rs` (`Model::power_copy`, private `power_writes` shared with `power_scenario`)
- Test: `tests/analyze_power.rs`, `tests/studio_analyze.rs`

**Interfaces:**
- Produces:
  - `pub(crate) fn pool<T: Send>(n: usize, budget: Duration, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<(usize, T)>` in `analyze.rs`: runs `f(0..n)` on `threads.max(1)` scoped threads until the deadline. Results sorted by index. An index not started is absent. `n_minus_1` keeps its behavior and uses it, so the worker loop exists once (the `dry` gate).
  - `fn balanced(&self) -> Option<Power> { None }` on `Grid`. `Power` returns `Some(self.clone())`.
  - `pub fn power_copy(&self, writes: &[(String, Value)]) -> Result<Option<(Power, Vec<(usize, f64)>)>, String>` on `Model`: `Ok(None)` when there is no power block, the grid is a feeder, or a tag is not a power tag. `Err("`<tag>` is a read-only power tag")` as `power_scenario` gives. `power_scenario` and `power_copy` share one private `power_writes` mapping.

- [ ] **Step 1: Write the failing tests**
  - `tests/analyze_power.rs` `pool_runs_every_index_once_in_order`: `pool(20, 10 s, 4, |i| i * 2)` gives `(i, 2i)` for 0..20 in order.
  - `pool_with_no_budget_runs_nothing`: `pool(20, Duration::ZERO, 4, ..)` is empty.
  - `tests/studio_analyze.rs` `a_power_copy_of_ieee9_maps_its_writes`: on a running ieee9, `read_model(|m| m.power_copy(&[("branch-1_4-5.active", Binary(false))]))` gives `Some` with one write `(index of that tag, 0.0)`. A copy of ieee13 (feeder) and of the `CONST` model gives `None`. A read-only tag (`branch-1_4-5.current`) gives the `Err` text.
- [ ] **Step 2: Run them, see them fail** (`make test-one T=analyze_power ARGS=pool`, `make test-one T=studio_analyze ARGS=power_copy`): compile errors.
- [ ] **Step 3: Implement** `pool`, the `n_minus_1` change, `Grid::balanced`, `power_writes`, `power_copy`.
- [ ] **Step 4: Run the tests and the existing N-1 tests:** all pass.
- [ ] **Step 5: Gates, mutation (`TESTS="analyze_power studio_analyze"`), commit** `refactor(power): share the analysis thread pool and copy the live power model`.

### Task 2: Fix search core, voltage and Q-limit rules

**Files:**
- Create: `src/power/fixes.rs` (`pub mod fixes;` in `src/power/mod.rs`)
- Test: `tests/power_fixes.rs` (new test binary)

**Interfaces:**
- Consumes: `analyze::{report, delta, pool, Report, Violation, ViolationKind}`, `Power::{scenario, tag_index}`, `Snapshot::{gen_dev, branch_dev}`.
- Produces, all `#[derive(Serialize, Clone, Debug, PartialEq)]`:
  - `#[serde(rename_all = "snake_case")] pub enum FixClass { Setpoint, Switching, Redispatch, Shed }` (also `PartialOrd, Ord` in that order).
  - `pub struct FixEdit { pub tag: String, pub value: f64 }`
  - `pub struct Fix { pub class: FixClass, pub action: String, pub size: f64, pub edits: Vec<FixEdit>, pub removes: Vec<Violation>, pub violations: usize, pub worst_vm: Option<(String, f64)>, pub worst_loading: Option<(String, f64)> }`. `edits` are base writes first, then the fix writes, so the client posts them as they are. `violations` is the candidate's violation count. `worst_vm` and `worst_loading` use the N-1 rules (`analyze::worst_vm` made `pub(crate)`, loading against `RATE_A`).
  - `#[serde(tag = "problem", rename_all = "snake_case")] pub enum Problem { Violation { violation: Violation }, Island { buses: Vec<i64> }, NotConverged }`
  - `pub struct FixList { #[serde(flatten)] pub problem: Problem, pub fixes: Vec<Fix> }`
  - `pub struct Fixes { pub converged: bool, pub lists: Vec<FixList>, pub not_run: usize }`
  - `pub fn suggest(p: &Power, base: &[(usize, f64)], budget: Duration, threads: usize) -> Fixes`. Lists in order: violations in report order, then the island, then no convergence. A problem with no fix keeps its list with `fixes: []`.
  - `pub const NEAREST: usize = 3; pub const MAX_FIXES: usize = 5;` and the step constants of Global Constraints.
  - `pub(crate) fn nearest(case: &Case, from_row: usize) -> Vec<(usize, usize)>`: `(bus row, branches away)` for every bus reachable over in-service branches, nearest first, ties in row order.
  - `pub(crate) fn rank(fixes: &mut Vec<Fix>)`: sort by the Ranking keys, drop repeated `edits`, keep `MAX_FIXES`.
- This task builds the low-voltage, high-voltage and Q-limit rules. Task 3 adds thermal, island and no convergence to the same rule match.

- [ ] **Step 1: Write the failing tests in `tests/power_fixes.rs`** on `committed("case9")` / `committed("case14")` (helper as in `tests/analyze_power.rs`). Force a voltage violation in the raw `Case` before `Power::new_with`: set the bus's `VMIN` 0.005 pu above its solved `VM` (or `VMAX` 0.005 below), so the first ladder steps can clear it. Force thermal and Q-limit violations with `p.set(p.tag_index(..), x)`. Assert the base report has the named violation first in each test.
  - `nearest_counts_branches_from_a_bus`: case9 from bus 5's row gives buses `[(5,0),(4,1),(6,1),(1,2),(3,2),(7,2),(9,2),(8,3),(2,4)]` (as bus numbers; the function returns rows).
  - `rank_orders_by_removed_then_class_then_size`: hand-made `Fix` values in mixed order come out in key order. Two with equal `edits` leave one. Seven leave five.
  - `low_voltage_on_case9_gets_a_setpoint_first`: `VMIN` of bus 5 just above its solved `VM`, so `LowVoltage` at `bus-5` is the only violation. The first list's problem is that violation. `fixes[0].class == Setpoint`. Every fix's `removes` has it.
  - `every_fix_clears_its_problem_through_the_scenario_path`: for each fix of the test above, map `edits` to indices, `report(&p.scenario(&w).1)`: the target `(kind, element)` is gone and every violation was in the base.
  - `high_voltage_never_sheds_and_an_empty_bus_never_sheds`: a high voltage (`VMAX` of a bus just below its `VM`) gets no `Shed` fix. A low voltage at a bus with `PD == 0` (case9 bus 4) gets no `Shed` fix.
  - `an_off_shunt_near_a_low_bus_is_switched_on`: case14 (shunt at bus 9), `shunt-1_bus-9.active` = 0 on `p`, `VMIN` of bus 9 just above its solved `VM`. A `Switching` fix writes `shunt-1_bus-9.active` = 1.0.
  - `new_capacity_is_offered_and_named_as_new`: case9, low voltage at bus 5 (no shunt there). A `Switching` fix writes `bus-5.shunt_mvar` = 10 k for some k in 1..=5, and its action text has "not in the model".
  - `a_tap_moves_down_for_a_low_to_bus`: case14, a low voltage at the to bus of a transformer. Its tap fixes write a `turns_ratio` below the case value. At its from bus: above.
  - `a_q_limit_gets_its_own_setpoint_moved`: case9, `generator-1_bus-2.mvar_max` low enough to pin it. Its list has a fix that writes `generator-1_bus-2.voltage` below the case value, and every fix removes the `QLimit`.
  - `a_zero_budget_lists_every_problem_and_runs_nothing`: `Duration::ZERO`: one list per base violation, every `fixes` empty, `not_run` > 0.
  - `suggest_leaves_the_live_power_model_as_it_was`: `p.snapshot()` arrays equal before and after.
- [ ] **Step 2: Run them, see them fail:** compile error (no `fixes` module).
- [ ] **Step 3: Implement `src/power/fixes.rs`.** A ladder is `(problem index, class, action text, fn(step) -> Option<Vec<(usize, f64)>>)`. `pool` runs ladders. Group results by problem, then `rank`.
- [ ] **Step 4: Run the tests:** all pass.
- [ ] **Step 5: Gates, mutation (`TESTS="power_fixes"`), commit** `feat(power): suggest voltage and Q-limit fixes solved on a copy`.

### Task 3: Thermal, island and no-convergence rules

**Files:**
- Modify: `src/power/fixes.rs`
- Test: `tests/power_fixes.rs`

**Interfaces:**
- Consumes: Task 2's ladder, `rank`, `nearest`.
- Produces: the thermal, island and no-convergence arms of the rule match. No new public names.

- [ ] **Step 1: Write the failing tests**
  - `an_overload_gets_redispatch_or_a_shed`: case9, a branch `mva_max` write below its flow (thermal on that branch only). Fixes include a `Redispatch`. Every fix removes the `Thermal`.
  - `redispatch_skips_the_slack_and_keeps_pg_in_range`: for each `Redispatch` fix of that test: no edit writes the slack generator's `mw`, every written `mw` is in [PMIN, PMAX] of its row, and a paired move sums to 0 MW.
  - `an_open_parallel_branch_is_closed_for_an_overload`: case14 with one branch near the overloaded one opened on `p` (`.active` = 0). A `Switching` fix writes that branch's `.active` = 1.0 with `size` 1.
  - `an_island_gets_its_branch_closed`: case9, the 8-2 branch's `.active` = 0 set on `p` (bus 2 dead; take the device name from `snapshot().branch_dev`). The island list (`buses: [2]`) has a fix that closes that branch.
  - `a_fix_never_writes_a_tag_the_base_edits_write`: the same outage as a base edit instead (`base = [(index, 0.0)]`). No fix writes that tag. Every fix's `edits` start with the base write.
  - `a_base_that_does_not_converge_gets_one_list`: case9, a `bus-5.load_mw` so large the solve fails. `converged` false, one list with problem `not_converged`.
- [ ] **Step 2: Run them, see them fail** (the rules are missing, so the asserts fail).
- [ ] **Step 3: Implement** the three arms.
- [ ] **Step 4: Run all of `power_fixes`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="power_fixes"`), commit** `feat(power): suggest thermal, island and convergence fixes`.

### Task 4: The fixes route and the docs

**Files:**
- Modify: `src/studio/http.rs` (route, `FixesReq`, `FEEDER_FIXES` use, the shared 409 text)
- Modify: `src/power/fixes.rs` (`pub const FEEDER_FIXES`)
- Modify: `docs/studio.md` (route row, section "Analyze: Fix suggestions")
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Model::power_copy`, `fixes::suggest`, `edits()`, `n1_slot`, `blocking`, `Runs::read_model`.
- Produces: `POST /api/diagrams/{name}/analyze/fixes`, body `{"edits": [Edit], "budget_s": f64}`, both optional. Reply: `fixes::Fixes` as JSON. Errors: no run 404, a `load_scale` edit 400 "Fix suggestions take outage and write edits only.", an edit outside the power model 422 `CASE_EDITS_OFFLINE`, a read-only tag 422 with its text, feeder 422 `FEEDER_FIXES`, no power 422 `NO_POWER`, slot taken 409.

- [ ] **Step 1: Write the failing tests in `tests/studio_analyze.rs`** on a running ieee9 with `bus-5.load_mw` written to give a low voltage (the e2e value `BUS5_LOAD`, or one found the same way).
  - `fixes_list_the_live_violations`: 200, `lists[0].problem == "violation"`, its fixes are not empty.
  - `every_fix_reproduces_through_the_scenarios_route`: post each fix's `edits` as `{"kind": "write", ...}` to `analyze/scenarios`: `delta.removed` has the violation, `delta.added` is empty.
  - `fixes_never_write_the_live_run`: the written tags of every fix read their old values in the next run event.
  - `fixes_for_an_n1_row_start_with_its_outage`: body `{"edits": [{"kind": "outage", "element": "branch-1_4-5"}]}`: every fix's `edits[0]` is `branch-1_4-5.active` = 0.
  - `fixes_refuse_what_they_cannot_do`: `load_scale` 400, ieee13 422 `FEEDER_FIXES`, `CONST` 422 `NO_POWER`, no run 404.
  - `a_second_search_waits_for_the_first`: take the slot as the N-1 test does: 409 with the new text.
- [ ] **Step 2: Run them, see them fail:** 404 on the route.
- [ ] **Step 3: Implement** the route and the docs (route row, a section with the rule table, the steps and the ranking in Simple English). Say that the fix base always de-energizes islands, so on an `islands: fail` model its problems can differ from the Power tab report. Change the 409 text in `n1_slot` and its existing test.
- [ ] **Step 4: Run `studio_analyze`:** pass. `make docs` passes.
- [ ] **Step 5: Gates, mutation (`TESTS="studio_analyze power_fixes"`), commit** `feat(studio): POST analyze/fixes`.

### Task 5: Fix lists in the Power tab

**Files:**
- Modify: `studio/web/src/api.ts` (types `FixClass`, `FixEdit`, `Fix`, `FixList`, `Fixes`, `analyzeFixes(name, edits)`)
- Create: `studio/web/src/Fixes.tsx`
- Modify: `studio/web/src/AnalyzePanel.tsx` (Violations view button, N-1 row button)
- Test: `studio/web/src/analyze.test.ts` (vitest), `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the route of Task 4, `runScenario(edits: Edit[])` of `AnalyzePanel`.
- `Fixes.tsx` must not import from `AnalyzePanel.tsx` (bead ferrofire-65zz item 8 is an import cycle there already). Put shared text helpers in `analyze.ts`.
- Produces: `Fixes` component, props `{ reply: Fixes; title: string; tryIt(edits: Edit[]): void; plot(tags: string[]): void }`, and `problemText(l: FixList): string` in `analyze.ts`.
- Text: a violation list is headed with `fmtViolation`. An island: "Dead buses: 2, 7". No convergence: "The power flow does not converge". Empty list: "No fix found by these rules." `not_run > 0`: "<n> fix searches did not run: the time budget ended." Columns: Action, Clears, Worst V (pu), Worst loading (%), and a "Try as scenario" button. Busy text: "Searching for fixes...". The Violations view has a "Suggest fixes" button when the report has violations or did not converge. Each N-1 row with `violations > 0` gets "Suggest fixes", and its list shows below the N-1 table titled "Fixes with <element> out". Feeder reports show no button.
- "Try as scenario" calls `tryIt(fix.edits.map(e => ({ kind: "write", tag: e.tag, value: e.value })))`, which is `runScenario`.

- [ ] **Step 1: Write the failing tests**
  - vitest `problemText names each problem`: one case per `problem`.
  - e2e `Suggest fixes lists a fix and tries it as a scenario`: on ieee9 with the low-voltage write the file already uses, open Violations, press "Suggest fixes", see a row with "Try as scenario", press it, see the Scenarios tab with the new entry and the violation under "Cleared violations".
  - e2e `An N-1 row with violations offers fixes`: run N-1, press a row's "Suggest fixes", see "Fixes with" and the outage name.
- [ ] **Step 2: Run them, see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: `make web-check web-e2e` twice:** pass.
- [ ] **Step 5: Rust gates (nothing should change), commit** `feat(studio): fix suggestions in the Power tab`.

### Task 6: Whole-branch check and PR

- [ ] All gates on the branch: `make fmt-check lint dry deny test crap docs web-check web-e2e`, mutation on every changed line (`BASE=origin/main TESTS="analyze_power studio_analyze power_fixes"`) with 0 survivors.
- [ ] Squash into one commit `feat(studio): suggest fixes for power violations, solved on a copy` and open the PR (open-pr skill). Notes: the step sizes, the 5-fix cap, the shared N-1 slot, and that "nearest" is branch count until PTDF (tier 2).
