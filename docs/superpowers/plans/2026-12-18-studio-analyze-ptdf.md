# Studio Analyze, tier 2a: PTDF/LODF, DC N-1 screen, PTDF in the thermal fix rules, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Power tab gets two new tools built on DC sensitivity factors. (1) A fast DC N-1 screen: every branch outage estimated at once, worst first, each row with a "Check with AC" button. (2) A branch view: pick a branch and see which buses, generators and outages move its flow most. The thermal fix rules (redispatch, shed) pick generators and loads by PTDF relief per MW, not by branch count.

**Architecture:** A new `src/power/ptdf.rs` ports PYPOWER 5.1.19 `makePTDF` and `makeLODF` on the existing `make_bdc` of `pf.rs`. It builds one `Dc` for the reference island of a case (single slack: the reference bus). LODF entries come from the PTDF on demand. The screen and the branch view combine `Dc` with the signed AC flows of one base solve. Two new routes serve them. `fixes.rs` builds one `Dc` per search and ranks thermal candidates by it.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright, PYPOWER 5.1.19 for the goldens. No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Users/Goals tier 2, "Nearest" rule (line 205), sub-project 5 (line 227). Bead ferrofire-18h3.10.1 (parent ferrofire-18h3.10, epic ferrofire-18h3). User decisions 2026-12-18: both views (DC screen and branch view); PTDF replaces "nearest" in the thermal rules only, voltage and Q-limit rules keep branch count.

## Global Constraints

- No new Rust crate and no new npm package.
- Factors are DC: lossless, VM = 1, `make_bdc` susceptances (tap included, phase shift injections left out, as `makePTDF`). Single slack: the first reference bus with an in-service generator (`bustypes` ref), as `makePTDF` with no `slack` argument. The slack column is 0.
- Factors cover the reference island only: in-service buses (type not `NONE`) reached from the slack over in-service branches, and the in-service branches between them. The slack is the bus `bustypes` picks (first REF bus with an in-service generator, else the first PV bus). `Snapshot.prefer` is not used. Any other bus or branch has no factor (`None`), never a number.
- LODF of branch l for the outage of branch k (both in the island): `(H[l,f_k] - H[l,t_k]) / (1 - (H[k,f_k] - H[k,t_k]))`, and -1 for l = k. The outage of k splits the grid (a bridge) when `|1 - (H[k,f_k] - H[k,t_k])| < 1e-10`. A bridge has no LODF: `lodf(l, k)` is `None` for every l, k itself included.
- Dense: factor the reduced B once (`lu::order` + `lu::refactor`), then `Factors::solve` per right-hand side. Mark the ceiling with a `ponytail:` comment (dense rows, about 2000 buses, as `pf.rs`).
- Estimated flows (screen and branch view) start from the signed AC flows of one base solve, `runpf_retry(&s.case, &analyze::opts(s), s.split)`: `PF_l + LODF[l,k] * PF_k`. Estimated MVA = `hypot(estimated PF_l, base QF_l)`. Loading is against `RATE_C` when above 0, else `RATE_A` (emergency, as AC N-1). No rating: no loading.
- Thermal fix rules: relief of bus row b for overloaded branch l = `-sign(PF_l) * H[l, b]`, the flow cut per MW injected at b (`PF_l` from the base AC solve `flows`, sign of 0 counts as positive). `MIN_RELIEF = 0.05`. A redispatch pair (down d, up u) has relief `relief(u) - relief(d)`. Candidates: downs = non-slack in-service generators in the island with `PG > PMIN`, lowest relief first; ups = with `PG < PMAX`, highest relief first; `NEAREST` (3) of each, ties in case row order. Keep pairs with relief above `MIN_RELIEF`. One side empty: the other side moves alone against the slack (relief 0), kept when its relief is above `MIN_RELIEF` (`relief(u)` up, `-relief(d)` down). Shed: loaded buses (`shed()` gives a ladder) with relief above `MIN_RELIEF`, highest first, `NEAREST` of them. Ruling (keeps 18h3.8 behavior where PTDF cannot help): when there is no `Dc`, or the overloaded branch has no factor (outside the island, for example after an N-1 split), redispatch and shed use the 18h3.8 `nearest` rules unchanged. Step sizes, the keep rule, the branch-close rule and the voltage and Q-limit rules do not change.
- Feeder: 422 `FEEDER_DC` = "PTDF and LODF cover balanced cases. A feeder report has voltage and current only." No power block: 422 `NO_POWER`. Base AC solve fails: 422 "Power flow did not converge". The screen and the branch view take no N-1 slot (one solve and arithmetic).
- `SENS_TOP = 10` rows per list in the branch view.
- JSON never carries NaN or infinity.
- UI and docs text follow Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap docs`, then `make mutate-changed BASE=<task base sha> TESTS="<the task's test binaries>"` with 0 survivors (one worker since PR #143, so the counts are true). Before the first mutation run of a task, break one changed line by hand and see the narrowed test command fail. A boundary mutant at exactly `MIN_RELIEF` or `1e-10` that no input can reach may be recorded as equivalent in the report, with the reason. Gates for Task 5: also `make web-check web-e2e`, `web-e2e` twice.
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-10-1`, worktree `~/git/ferrofire-wt-18h3-10-1`. One squashed commit for the PR at the end.

## Review Focus

1. A bridge outage (case9 `branch-1_1-4`, a generator step-up) must never give infinity or NaN: the screen row says it splits the grid with no numbers, the branch view leaves it out, and the JSON parses. Task 2 test `a_bridge_splits_the_grid_and_carries_no_number`.
2. A case with an out-of-service branch that leaves a second part: buses and branches outside the reference island get `None`, never a panic or a 0. Task 1 test `only_the_reference_island_has_factors`.
3. A thermal overload on a branch whose AC flow runs from its to bus (`PF < 0`): relief uses the sign, so the fixes still clear it and every pair raises a generator with higher relief. Task 4 test `relief_follows_the_flow_direction`.
4. A base that does not converge: both routes give 422 with the text, not a 500. Task 3 test `screen_and_sensitivity_refuse_what_they_cannot_do`.
5. The DC estimate must equal a DC re-solve with the branch out (the definition of LODF). Task 1 test `lodf_equals_a_dc_resolve_with_the_branch_out` on all six cases.

---

### Task 1: DC factors and their goldens

**Files:**
- Create: `src/power/ptdf.rs` (`pub mod ptdf;` in `src/power/mod.rs`)
- Modify: `src/power/pf.rs` (make `Net` and its fields, `ext2int`, `bustypes`, `reachable`, `Bdc` and its fields, `make_bdc` `pub(super)`; no behavior change)
- Create: `tests/golden/gen_ptdf.py`; commit `tests/golden/committed/ptdf_case9.json`, `ptdf_case14.json`
- Modify: `Makefile` (`golden` and `golden-analyze-committed` run `gen_ptdf.py`)
- Test: `tests/verify_ptdf.rs` (new binary)

**Interfaces:**
- Produces:
  - `pub struct Dc { .. }` with `pub slack: usize` (bus row), private bus and branch maps, branch ends, and the row-major PTDF.
  - `pub fn dc_factors(case: &Case) -> Result<Dc, String>`: `Err` when there is no reference or PV bus with an in-service generator (the `bustypes` text) or the reduced B is singular.
  - `impl Dc { pub fn ptdf(&self, branch_row: usize, bus_row: usize) -> Option<f64>; pub fn lodf(&self, branch_row: usize, outage_row: usize) -> Option<f64>; pub fn splits(&self, outage_row: usize) -> Option<bool>; pub fn branches(&self) -> impl Iterator<Item = usize> + '_; }` All take case rows. `branches()` gives the island's branch rows in case order. `splits` is `None` for a branch outside the island.
- `gen_ptdf.py pypower <dir> <case>...`: PYPOWER `ext2int`, `makePTDF(baseMVA, bus, branch)` (default slack), `makeLODF(branch, PTDF)`. Writes `<dir>/ptdf_<case>.json` = `{case, tools: {pypower}, slack: bus number, buses: [bus numbers in internal order], branches: [case branch rows in internal order], ptdf: [[..]], lodf: [[..]]}` with the whole LODF column of a bridge k as `null` (every row, the diagonal included), by the same `|1 - h_kk| < 1e-10` rule. PYPOWER gives huge finite numbers there, not infinity. Docstring in the style of `gen_analyze.py`. If PYPOWER's `makeLODF` fails on these inputs, compute LODF in the script from its `makePTDF` by the formula in Global Constraints and say so in the docstring.

- [ ] **Step 1: Write the failing tests in `tests/verify_ptdf.rs`.** Cases and loading as `tests/verify_analyze.rs` (`CASES`, `COMMITTED`, `dir`, a missing golden fails). Gates measured on all six cases, then 10x, floor 1e-9, each with a `// measured` comment.
  - `ptdf_matches_pypower`: every entry of every case.
  - `lodf_matches_pypower`: every finite entry; a `null` entry is `None` and the other way round.
  - `lodf_equals_a_dc_resolve_with_the_branch_out`: for every case and every in-island branch k that does not split (case118 and case300: every 10th branch row only, so the test stays fast in a debug build): `pf::runpf` with `dc: true` on the case with k out gives, on every other island branch l, `PF_l(base DC) + lodf(l, k) * PF_k(base DC)` within 1e-8 MW.
  - `the_slack_column_is_zero_and_a_bridge_splits`: case9: `ptdf(l, slack)` is 0 for all l; `splits(row of branch 1-4)` is `Some(true)`, `lodf(any l, that row)` is `None`; `splits(row of branch 4-5)` is `Some(false)`.
  - `only_the_reference_island_has_factors`: case9 with branches 4-5 and 5-6 out of service (bus 5 cut off; the same setup as the 18h3.8 island test): `ptdf(any, row of bus 5)` is `None`, `ptdf(row of 4-5, any)` is `None`, and the other buses have numbers.
- [ ] **Step 2: Run them, see them fail:** compile error (no `ptdf` module).
- [ ] **Step 3: Implement** the `pf.rs` visibility change, `ptdf.rs`, `gen_ptdf.py`, the Makefile lines. Run `make golden` and `make golden-analyze-committed`, commit the two committed goldens.
- [ ] **Step 4: Run `verify_ptdf`, `verify_power`, `verify_analyze`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="verify_ptdf"`), commit** `feat(power): PTDF and LODF from the DC matrix, checked against PYPOWER`.

### Task 2: DC N-1 screen and branch sensitivity

**Files:**
- Modify: `src/power/ptdf.rs`
- Test: `tests/analyze_ptdf.rs` (new binary)

**Interfaces:**
- Consumes: `Dc`, `analyze::opts`, `runpf_retry`, `Snapshot`.
- Produces, all `#[derive(Serialize, Clone, Debug, PartialEq)]`:
  - `pub struct ScreenRow { pub element: String, pub splits: bool, pub worst: Option<(String, f64)>, pub overloads: usize }`: `worst` is the other island branch with the highest estimated loading (percent), `overloads` the count above 100. A row that splits has `worst: None`, `overloads: 0`.
  - `pub struct Screen { pub rows: Vec<ScreenRow> }`: one row per island branch. Order: splits last; the others by `worst` loading, highest first, no loading after; ties in case row order.
  - `pub struct OutageShare { pub element: String, pub lodf: f64, pub flow_mw: f64, pub loading: Option<f64> }`
  - `pub struct Sens { pub branch: String, pub flow_mw: f64, pub buses: Vec<(String, f64)>, pub gens: Vec<(String, f64)>, pub outages: Vec<OutageShare> }`: `flow_mw` is the signed base AC `PF` (positive from the from bus). `buses`: `("bus-<n>", H)` with `|H| > 1e-9`, highest `|H|` first. `gens`: in-service generators in the island, `(gen_dev, H of their bus)`, `|H| > 1e-9`, highest `|H|` first. `outages`: every other island branch whose outage does not split, `flow_mw` the estimated flow of the picked branch, highest `|flow_mw|` first. Ties in case row order. Each list at most `SENS_TOP`.
  - `pub fn screen(s: &Snapshot) -> Result<Screen, String>`, `pub fn sensitivity(s: &Snapshot, branch: &str) -> Result<Sens, String>`. `Err` texts: "Power flow did not converge"; an unknown name: "No branch `<name>` in this power model"; a branch out of service or outside the island: "`<name>` is not in service in the reference island".
  - `pub const SENS_TOP: usize = 10; pub const FEEDER_DC: &str = ...` (text in Global Constraints).

- [ ] **Step 1: Write the failing tests in `tests/analyze_ptdf.rs`** on `committed("case9")` / `committed("case14")` snapshots (helper as in `tests/analyze_power.rs`).
  - `a_bridge_splits_the_grid_and_carries_no_number`: case9 screen: the `branch-1_1-4` row has `splits: true`, `worst: None`; `serde_json::to_string(&screen)` parsed back: every row with `splits: true` has `worst` null and `overloads` 0, and every other row has `worst` as `[string, number]` with a finite number.
  - `screen_rows_match_the_formula`: case14: for one non-split row, recompute its `worst` from `Dc::lodf` and a base `runpf_retry` by hand: same branch, loading within 1e-9.
  - `screen_puts_the_worst_first`: case14: non-split rows are in non-increasing `worst` loading; split rows are last.
  - `sensitivity_of_a_branch_lists_its_top_factors`: case14, `branch-1_1-2`: `flow_mw` equals the base AC `PF` of that row; `buses` sorted by `|H|` and at most `SENS_TOP`; no bus has `|H| <= 1e-9` (so the slack bus is absent); `outages` leaves out every split outage.
  - `sensitivity_refuses_unknown_and_open_branches`: unknown name and an out-of-service branch give the two `Err` texts.
- [ ] **Step 2: Run them, see them fail:** compile errors.
- [ ] **Step 3: Implement** `screen` and `sensitivity`.
- [ ] **Step 4: Run `analyze_ptdf`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="analyze_ptdf verify_ptdf"`), commit** `feat(power): DC N-1 screen and branch sensitivity`.

### Task 3: The two routes and the docs

**Files:**
- Modify: `src/studio/http.rs`
- Modify: `docs/studio.md` (route rows, section "Analyze: DC screen and branch sensitivity")
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Runs::power_snapshot`, `blocking`, `ptdf::{screen, sensitivity, FEEDER_DC}`.
- Produces: `POST /api/diagrams/{name}/analyze/screen` (body empty or `{}`), reply `ptdf::Screen`. `POST /api/diagrams/{name}/analyze/sensitivity`, body `{"branch": "<device>"}`, reply `ptdf::Sens`. Errors: no run 404, feeder 422 `FEEDER_DC`, no power 422 `NO_POWER`, an `Err` of `screen` or `sensitivity` 422 with its text, a body without `branch` 400.

- [ ] **Step 1: Write the failing tests in `tests/studio_analyze.rs`** on a running ieee9 (as the existing tests start it).
  - `the_dc_screen_lists_every_branch`: 200, one row per in-service branch of ieee9, the step-up branches have `splits: true`.
  - `sensitivity_names_buses_and_outages`: 200 for `branch-1_4-5`, `buses` not empty, `outages` not empty.
  - `screen_and_sensitivity_refuse_what_they_cannot_do`: ieee13 422 `FEEDER_DC` (both routes), `CONST` 422 `NO_POWER`, no run 404, `{"branch": "branch-9_9-9"}` 422 with the unknown text, `{}` on sensitivity 400. A base that does not converge (write a `bus-5.load_mw` large enough, found as the 18h3.8 test `a_base_that_does_not_converge_gets_one_list` found its value) gives 422 "Power flow did not converge" on both. If no tag write makes the live ieee9 base fail, drop that sub-case and say so in the report.
- [ ] **Step 2: Run them, see them fail:** 404 on the routes.
- [ ] **Step 3: Implement** the routes and the docs: route rows; a section that says what PTDF and LODF are in one sentence each, that the screen is an estimate from DC factors on the live AC flows, MVA from the estimated MW and the base MVAr, loading against `RATE_C` or `RATE_A`, the reference island only, branch outages only (generator outages stay in AC N-1), and that "Check with AC" runs the outage in the Scenarios tab.
- [ ] **Step 4: Run `studio_analyze`:** pass. `make docs` passes.
- [ ] **Step 5: Gates, mutation (`TESTS="studio_analyze analyze_ptdf"`), commit** `feat(studio): POST analyze/screen and analyze/sensitivity`.

### Task 4: PTDF picks the thermal redispatch and shed

**Files:**
- Modify: `src/power/fixes.rs` (`Rule` gets `dc: Option<&Dc>`, built once in `suggest` from `snap.case`; `thermal` and `redispatch` use relief; `pub const MIN_RELIEF: f64 = 0.05`)
- Modify: `docs/studio.md` (the fix rule table: thermal ranks by PTDF relief), spec line 205 (one sentence: tier 2a did this for thermal; voltage keeps branch count)
- Test: `tests/power_fixes.rs`

**Interfaces:**
- Consumes: `ptdf::{dc_factors, Dc}`.
- Produces: no new public names except `MIN_RELIEF`. `nearest` stays for the voltage, Q-limit and branch-close rules.

- [ ] **Step 1: Write the failing tests in `tests/power_fixes.rs`.** Relief is computed in the test from `dc_factors` of the snapshot case and the base AC `PF`, by the Global Constraints formula. Use case14: its generators at buses 3, 6 and 8 run at `PG = 0 = PMIN`, so they can only go up, and 4 candidates for "up" are cut to `NEAREST` = 3.
  - `ptdf_picks_other_generators_than_branch_count`: the test loops over the case14 branches and picks the first one whose relief top 3 of "up" generators differs from the branch-count top 3 (assert one exists). Force that branch to overload with an `mva_max` write. With `Duration::ZERO`, `not_run` equals the ladder count the test works out from the rules (relief pairs and one-sided moves above `MIN_RELIEF`, the branch closes, the relief sheds). With the normal budget, every `Redispatch` fix raises a generator of the relief top 3 and never one that is only in the branch-count top 3.
  - `redispatch_and_shed_relieve_the_branch`: for the fixes of that overload, every `Redispatch` pair has relief above `MIN_RELIEF` and its raised generator has higher relief than its lowered one, and every `Shed` fix is at a bus with relief above `MIN_RELIEF`.
  - `relief_follows_the_flow_direction`: a branch of case14 whose base AC `PF < 0`, forced to overload: its list has a fix, every fix removes the `Thermal`, and the `Redispatch` pairs pass the same relief checks.
  - `a_branch_without_factors_falls_back_to_nearest`: the case9 island setup of `an_island_gets_its_branch_closed` with an overload forced on a branch outside the reference island (or, if no such branch can carry load there, a base where `dc_factors` fails): the redispatch and shed ladders are the 18h3.8 ones (compare the `Duration::ZERO` `not_run` with the count by the `nearest` rules).
  - The existing thermal tests keep passing. If one needs a new setup because PTDF picks other generators, change the setup, keep the assertion, and say so in the report.
- [ ] **Step 2: Run them, see them fail** (nearest picks pairs with low or negative relief).
- [ ] **Step 3: Implement** the relief ranking.
- [ ] **Step 4: Run all of `power_fixes` and `studio_analyze`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="power_fixes"`), commit** `feat(power): rank thermal fixes by PTDF relief`.

### Task 5: The screen and the branch view in the Power tab

**Files:**
- Modify: `studio/web/src/api.ts` (types `ScreenRow`, `Screen`, `OutageShare`, `Sens`; `analyzeScreen(name)`, `analyzeSensitivity(name, branch)`)
- Create: `studio/web/src/Sensitivity.tsx` (`DcScreen` and `BranchSens` components; must not import from `AnalyzePanel.tsx`, bead ferrofire-65zz item 8)
- Modify: `studio/web/src/AnalyzePanel.tsx` (N-1 view button, Branches row button), `studio/web/src/analyze.ts` (text helpers)
- Test: `studio/web/src/analyze.test.ts` (vitest), `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the routes of Task 3, `runScenario(edits: Edit[])`.
- Text. N-1 view: a "Fast DC screen" button beside "Run N-1". Busy text "Running the DC screen...". Note above the table: "Estimates from DC factors and the live AC flows. Check a row with AC before you act on it." Table `aria-label="DC screen"`, columns Outage, Worst estimated loading (%), Estimated overloads, and a "Check with AC" button (aria-label `Check ${element} out with AC`) that calls `runScenario([{ kind: "outage", element }])`. A row that splits shows "Splits the grid" across the two number columns. Branches view: each in-service row gets a "Sensitivity" button (aria-label `Sensitivity of ${device}`); the result shows below the table: heading "Sensitivity of <device>", the line from `flowText(sens)`: "Flow 41.2 MW from bus 4 to bus 5" (to the from bus when negative), then tables "Buses" (Bus, MW per MW), "Generators" (Generator, MW per MW), "Outages" (Outage, Share, Estimated flow (MW), Estimated loading (%)). An empty list shows "None". Feeder reports show no new button.

- [ ] **Step 1: Write the failing tests**
  - vitest `flowText names the direction`: a positive and a negative `flow_mw`.
  - e2e `The DC screen lists outages and checks one with AC`: on ieee9, N-1 view, press "Fast DC screen", see the table with a "Splits the grid" row, press a non-split row's "Check with AC", see the Scenarios tab with that outage.
  - e2e `A branch shows its sensitivity`: Branches view, press `Sensitivity of branch-1_4-5`, see "Sensitivity of branch-1_4-5" and the three tables.
- [ ] **Step 2: Run them, see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: `make web-check web-e2e` twice:** pass.
- [ ] **Step 5: Rust gates (nothing should change), commit** `feat(studio): DC screen and branch sensitivity in the Power tab`.

### Task 6: Whole-branch check and PR

- [ ] All gates on the branch: `make fmt-check lint dry deny test crap docs web-check web-e2e`, mutation on every changed line (`BASE=origin/main TESTS="verify_ptdf analyze_ptdf studio_analyze power_fixes"`) with 0 survivors.
- [ ] Squash into one commit `feat(studio): PTDF/LODF screen, branch sensitivity, PTDF thermal fixes` (72 chars at most) and open the PR (open-pr skill). Notes: DC estimate, reference island only, branch outages only, single slack, dense ceiling, `MIN_RELIEF`.
