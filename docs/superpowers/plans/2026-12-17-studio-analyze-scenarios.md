# Studio Analyze, sub-project 3: Scenarios tab, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a live run, the user builds a what-if (outage, generator out, load growth, tag write) in a new Scenarios tab of the Analyze panel and sees it next to the base case: base, scenario and change for a power edit in under a second, or a base trace and a scenario trace for a cyber edit. The live run never changes.

**Architecture:** One request holds one scenario. The run thread runs a read job on `&Model` between two ticks. The job returns the live snapshot and a second snapshot from a clone of `Power` with the writes applied through `Power::set`, or `None` when a write names a tag outside a balanced power model. With two snapshots, `analyze::report` solves each and `analyze::delta` subtracts them. With `None`, `actions::preview` runs the saved diagram offline twice from its initial state, once as it is and once with the writes at t = 0.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright. No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Part C and "Decisions after the builder check" 2 and 6. Bead ferrofire-18h3.7 (epic ferrofire-18h3). Part 4 (ferrofire-18h3.8) posts its "try as scenario" edits to the route of this plan.

## Global Constraints

- No new Rust crate and no new npm package.
- Studio never writes to the live run from this tab (spec Part C). The run thread gives a read job only `&Model`. Power edits go to a clone of `Power`. Cyber edits run on a fresh `Model` loaded from the saved diagram.
- One scenario per request to the run route. The scenario list is saved as YAML in `<dir>/scenarios/<name>.yaml` (user decision 2026-12-17), so it outlives a page reload and a later campaign runner can read it. The folder sits beside `bundles/`. The workspace poll never reads it, because `name_ok` refuses a dot and the file is not in the top folder.
- Edit JSON, a tagged list: `{"kind": "outage", "element": "<device>"}`, `{"kind": "load_scale", "factor": <f64 above 0>}`, `{"kind": "write", "tag": "<tag>", "value": <number or bool>}`. `outage` is the write `<element>.active = false` and takes a branch or a generator device, as N-1 rows name them. The form's "Generator out" sends `outage`. Several `load_scale` edits multiply.
- Power path: every write names a power tag of a balanced model. A clone of `Power` takes the writes through `Power::set`, with its ramp removed, so a write takes its end value at once. A wire that drives a power tag does not hold it here, because a snapshot has no logic. 18h3.8 needs this for redispatch on driven generators.
- Both snapshots of a scenario de-energize islands, as N-1 does (`deenergize: true`), so a radial outage that N-1 solved also solves here. Solve options are `analyze::opts`. Loading is against `RATE_A`, as on the Power tab. The UI says so.
- `load_scale` multiplies `PD` and `QD` of every bus of the edited snapshot, after the writes.
- Delta = scenario less base, row by row in case order. `delta` is `null` when either side did not converge. Violations are compared by `(kind, element)` only.
- Cyber path: when one write names a tag outside a balanced power model, every write of the scenario runs offline at t = 0. The default length is 60 s of model time (`seconds`), with the `simulate` step limits. The traced tags are the written tags that are published, then the picked tags that are published, with no repeats. The other tags are dropped without an error. When no tag is left, the route answers 400 `NO_TRACE_TAG`, so a preview never records every tag of the model. The client always sends the picked tags, or the default pick of the live plot. The base run has no writes. The UI label is "Preview from the initial state".
- `outage` and `load_scale` need the power path. On the cyber path they get 422 `CASE_EDITS_OFFLINE`.
- The route needs a live run for both paths, because the run thread tells which path a scenario takes. No run gives 404.
- JSON never carries NaN or infinity. A trace keeps its existing rule (`NaN` serializes as `null`).
- Cut, approved by the user 2026-12-17: a violation row gets no "try as scenario" button here. A violation has no edit of its own. Part 4 puts the button on each fix suggestion and calls `runScenario` from Task 6.
- UI text follows Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap docs`, then `make mutate-changed BASE=origin/main TESTS="<the task's test binaries>"` with 0 survivors. Gates for Task 5: `make web-check web-e2e`, `web-e2e` twice.
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-7`, worktree `~/git/ferrofire-wt-18h3-7`. One squashed commit for the PR at the end.

## Review Focus

1. A write to a power tag that a wire drives, such as a breaker that a PLC coil closes, or an ieee9 generator `mw` that `pset_*` drives. The live run refuses such a write. The scenario must apply it on the snapshot and show the physical result (Task 2 test `a_driven_power_tag_is_written_on_the_snapshot`, Task 4 test `a_driven_power_tag_is_a_power_edit_on_the_snapshot`).
2. A scenario that does not converge, such as large load growth or the slack generator out. The reply must have the base, the scenario with `converged: false`, and `delta: null`. The tab must show the banner and no change table (Task 1 test `no_delta_when_a_side_does_not_converge`, Task 4 test `the_slack_generator_out_answers_with_or_without_convergence`).
3. A picked plot tag that the offline model does not publish (a force tag of the live run, a `block.port` pick), or a written input that is not published. The preview must drop it, not answer 400 (Task 3 test `preview_traces_published_tags_only_written_first`).
4. "Run as scenario" on an N-1 row of a radial outage, on a model with `islands: fail`. N-1 solved it with dead buses, so the scenario must too (Task 1 test `scenario_snapshots_de_energize_like_n1`).
5. A model with a generator ramp. A write of `mw` or `active` must show its end value in the scenario, not the first ramp step (Task 1 test `a_ramped_generator_write_takes_its_end_value_at_once`).

---

### Task 1: The scenario snapshot and the delta

**Files:**
- Modify: `src/power/mod.rs` (`#[derive(Clone)]` on `Power`, `Ramp` and `Tag`, `Power::scenario`, `Grid::scenario`)
- Modify: `src/power/analyze.rs` (`BusDelta`, `BranchDelta`, `Delta`, `delta`, `scale_loads`, `CASE_EDITS_OFFLINE`)
- Test: `tests/analyze_power.rs`

**Interfaces:**
- Produces:
  - `Power::scenario(&self, writes: &[(usize, f64)]) -> (Snapshot, Snapshot)`: the base snapshot now, and the snapshot of a clone with `ramp = None` and each `(tag index, value)` set through `Power::set`. Both have `deenergize = true`.
  - `Grid::scenario(&self, _writes: &[(usize, f64)]) -> Option<(Snapshot, Snapshot)>`, default `None` (a feeder). `Power` returns `Some(Power::scenario(..))`.
  - In `src/power/analyze.rs`, all `#[derive(Serialize, Clone, Debug, PartialEq)]`:
    - `pub struct BusDelta { pub bus: i64, pub vm: f64, pub va: f64 }`
    - `pub struct BranchDelta { pub device: String, pub mva: f64, pub loading: Option<f64>, pub loss_mw: f64 }` (`loading` is `None` when either side has none)
    - `pub struct Delta { pub buses: Vec<BusDelta>, pub branches: Vec<BranchDelta>, pub totals: Totals, pub added: Vec<Violation>, pub removed: Vec<Violation> }`
    - `pub fn delta(base: &Report, scen: &Report) -> Option<Delta>`: `None` unless both converged. `added` are scenario violations with no base violation of the same `(kind, element)`. `removed` is the other way round.
    - `pub fn scale_loads(s: &mut Snapshot, factor: f64)`
    - `pub const CASE_EDITS_OFFLINE: &str = "Outage and load growth work on a balanced power model only. Check the element name, and do not mix them with a write to a tag outside the power model."`

- [ ] **Step 1: Write the failing tests in `tests/analyze_power.rs`**

A "direct solve" edits the raw `Case` columns of `tests/golden/committed/case9.py`, builds `Power::new_with(c, Islands::Deenergize, (false, true), &[], &[])`, solves, and reports its snapshot. A "scenario" uses `committed("case9")` and `p.scenario(&[(p.tag_index(tag).unwrap(), x)])`, then `analyze::report` of the second snapshot. Compare with the spec floor: every bus `vm` within 1e-6 pu, every branch `mva` within 1e-4, and the same set of violation `(kind, element)`. Never `assert_eq!` two reports: the two solves start from other points.

- `a_branch_outage_scenario_matches_a_direct_solve_of_the_edited_case`: `branch-1_4-5.active` = 0 against `c.branch[1][BR_STATUS] = 0.0`.
- `a_generator_out_scenario_matches_a_direct_solve`: `generator-1_bus-2.active` = 0 against `c.gen[1][GEN_STATUS] = 0.0`.
- `setpoint_and_load_writes_match_a_direct_solve`: `generator-1_bus-3.voltage` = 1.04 and `bus-5.load_mw` = 150 against `c.gen[2][VG] = 1.04` and `c.bus[4][PD] = 150.0`.
- `load_growth_matches_a_direct_solve`: `scale_loads(&mut edited, 1.2)` with no write, against `PD` and `QD` times 1.2 on every bus.
- `a_scenario_leaves_the_live_power_model_as_it_was`: take `p.snapshot()`, run `p.scenario(..)` with the outage and the load write, take `p.snapshot()` again. The `bus`, `gen` and `branch` arrays are equal, and `p.get(i)` of each written tag is as before.
- `a_ramped_generator_write_takes_its_end_value_at_once`: `p.enable_ramp(Some(1.0), &[])`, scenario `generator-1_bus-2.mw` = 50. The edited snapshot has `gen[1][PG] == 50.0`, and `p.snapshot().case.gen[1][PG]` is the value from before the scenario.
- `scenario_snapshots_de_energize_like_n1`: the `THREE` case with `Islands::Fail`, scenario `branch-1_2-3.active` = 0. Both snapshots have `deenergize == true`. The scenario report converges, and bus 3 is `Dead`.
- `delta_is_scenario_less_base_field_by_field`: case9, scenario `bus-5.load_mw` = base + 50. For each bus, `d.vm == s.vm - b.vm` and `d.va == s.va - b.va`. For each branch, `d.mva == s.mva - b.mva`, `d.loss_mw == s.loss_mw - b.loss_mw` and `d.loading == Some(s.loading.unwrap() - b.loading.unwrap())`. Sign checks, so a swapped subtraction fails: bus 5 `d.vm < 0`, `d.totals.load_mw` within 1e-9 of +50, `d.totals.loss_mw > 0`. With `two_bus(100.0, 0.95, 0.0, "", 1)` (no `RATE_A`), `d.branches[0].loading == None`.
- `delta_subtracts_every_total`: an inline two-bus case whose bus 2 has `PD` 50, `QD` 20, `GS` 5 and `BS` 10, with `scale_loads` 1.2. Each of the eight `Totals` fields of `d.totals` equals the scenario field less the base field, and each is not 0. case9 has no bus shunt, so it cannot catch a swapped shunt subtraction.
- `delta_lists_added_and_removed_violations`: `two_bus(300.0, 0.95, 0.0, "", 1)` with `scale_loads` 0.5: `removed` is one `LowVoltage` on `bus-2`, `added` is empty. `two_bus(100.0, ..)` with 3.0: `added` is one `LowVoltage` on `bus-2`, `removed` is empty.
- `no_delta_when_a_side_does_not_converge`: `two_bus(300.0, ..)` with `scale_loads` 100. `delta(&b, &s)` and `delta(&s, &b)` are both `None`.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=analyze_power`. Expected: compile error, `scenario`, `delta` and `scale_loads` not found.

- [ ] **Step 3: Implement**

`Power::scenario` clones `self`, sets `ramp = None`, calls `set` for each write, and returns `(self.snapshot(), copy.snapshot())` with `deenergize` set to `true` on both. Mark the clone with `// ponytail: clones the tag table too, on the run thread; share it behind an Arc if a scenario shows in the overrun count`. `delta` zips the rows of both reports by index. `Totals` subtracts field by field.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=analyze_power`. Expected: all pass.

- [ ] **Step 5: Gates, then commit**

Gates with `TESTS="analyze_power"`. Commit `feat(power): solve a scenario on a copy of the live power model and subtract the base`.

### Task 2: Read jobs on the run thread, and the path of a scenario

**Files:**
- Modify: `src/studio/run.rs` (`Run.snaps` becomes `Run.jobs`, `Runs::read_model`, `Runs::power_snapshot`, `drive`)
- Modify: `src/model.rs` (`Model::power_scenario`)
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Grid::scenario` (Task 1).
- Produces:
  - `type Job = Box<dyn FnOnce(&Model) + Send>` and `Run.jobs: Mutex<Vec<Job>>` in place of `Run.snaps`.
  - `Runs::read_model<T: Send + 'static>(&self, name: &str, f: impl FnOnce(&Model) -> T + Send + 'static) -> Result<T, RunError>`: queue the job, unpark the run thread, wait `SNAP_WAIT`. No run, or no answer in time, is `RunError::NotRunning`.
  - `Runs::power_snapshot` keeps its signature and becomes `self.read_model(name, |m| m.power_snapshot())`.
  - `Model::power_scenario(&self, writes: &[(String, Value)]) -> Result<Option<(Snapshot, Snapshot)>, String>`: `Ok(None)` when the model has no power block, a tag is not a power tag (`tag_index` is `None`), or the grid is a feeder. `Err("`<tag>` is a read-only power tag")` when a power tag is not writable. `Value::Binary(b)` is 0 or 1. `write_refusal` is not asked, because a snapshot has no logic.
  - `const TRIP_PLC: &str` in `tests/studio_analyze.rs`: the `TRIP` diagram of `tests/diagram.rs`, with the `not` block and the outputs replaced by a plc block. Its program `guard` has the vars `cmd` (`%IX0.0`) and `close` (`%QX0.0`) and one rung `[{contact: cmd, nc: true}, {coil: close}]`. The wires are `trip.out -> plc1.cmd` and `plc1.close -> br.closed`. Task 4 uses it again.

- [ ] **Step 1: Write the failing tests in `tests/studio_analyze.rs`**

Load each model with `Model::load(text)`.
- `power_tags_give_two_snapshots`: ieee9 text, `[("branch-1_4-5.active", Binary(false))]`. `Some((b, e))`, the row of `branch-1_4-5` has `BR_STATUS` 1 in `b` and 0 in `e`. Find the row by `e.branch_dev`.
- `a_write_outside_the_power_model_needs_the_offline_run`: `TRIP_PLC`, `[("trip", Binary(true))]` gives `Ok(None)`. The same with `branch-1_2-3.active` first and `trip` second also gives `Ok(None)`.
- `a_model_without_power_needs_the_offline_run`: `CONST`, `[("o", Analog(1.0))]` gives `Ok(None)`.
- `a_read_only_power_tag_is_refused_by_name`: ieee9, `branch-1_4-5.current` gives `Err("`branch-1_4-5.current` is a read-only power tag")`.
- `a_driven_power_tag_is_written_on_the_snapshot`: `TRIP_PLC`, `m.write_refusal("branch-1_2-3.active").is_some()`, and `power_scenario` with it at `false` gives `Some((_, e))` with that branch at `BR_STATUS` 0.
- The three snapshot tests of part 2 stay as they are and still pass. They now cover `read_model`.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_analyze`. Expected: compile error, `power_scenario` not found.

- [ ] **Step 3: Implement**

In `drive`, the loop takes `run.jobs` where it took `run.snaps` and calls each job with `&m`. `read_model` wraps `f` in a job that sends its answer on a channel.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=studio_analyze`. Expected: all pass.

- [ ] **Step 5: Gates, then commit**

Gates with `TESTS="studio_analyze"`. Commit `feat(studio): run read jobs on the live model between ticks and pick the path of a scenario`.

### Task 3: The offline preview

**Files:**
- Modify: `src/studio/actions.rs` (`write_value`, `trace`, `simulate`, `Preview`, `preview`)
- Test: `tests/studio_actions.rs`

**Interfaces:**
- Produces:
  - `pub(crate) fn write_value(tag: &str, v: &serde_json::Value) -> Result<Value, SimError>`: today's body, with the tag passed in. `sorted_writes` calls it.
  - `fn trace(src: &Source, dir: &Path, seconds: f64, writes: Vec<(f64, &str, Value)>, tags: &[String]) -> Result<Trace, SimError>`: today's body of `simulate` after `sorted_writes`. `simulate` becomes `trace(&src, dir, r.seconds, sorted_writes(&r.writes)?, &r.tags)`.
  - `#[derive(Debug, Clone, PartialEq, Serialize)] pub struct Preview { pub base: Trace, pub scenario: Trace }`
  - `pub fn preview(src: impl Into<Source>, dir: &Path, writes: &[(String, Value)], picked: &[String], seconds: f64) -> Result<Preview, SimError>`: load the model once for its published tags (`m.tags()`), keep the written tags that are published and then the picked tags that are published, with no repeats. When none is left, return `SimError::Bad(NO_TRACE_TAG.into())`, because an empty list makes `pick_tags` record every tag. Then `trace` with no writes, and `trace` with every write at t = 0.
  - `pub const NO_TRACE_TAG: &str = "Pick a published tag to trace. The written tags are not published."`

- [ ] **Step 1: Write the failing tests in `tests/studio_actions.rs`**

Use the `PASS` model of `simulate_applies_timed_writes` (input `i`, output `o`).
- `preview_runs_once_as_is_and_once_with_the_writes`: writes `[("i", Analog(5.0))]`, picked `["o"]`, 2 s. `base.t == scenario.t`, `base.t` ends at 2.0, every `base.series["o"]` is 0.0, every `scenario.series["o"]` is 5.0, `scenario.refused` is empty.
- `preview_traces_published_tags_only_written_first`: writes `[("i", Analog(5.0))]`, picked `["nope.x", "o", "o"]`. `scenario.series` has the keys `["o"]` only, and no error. `i` is an input that `PASS` does not publish, so it is dropped too.
- `preview_reports_a_refused_write`: a write to a tag that is not writable (`o`) is in `scenario.refused`, and `base.refused` is empty.
- `preview_with_no_published_tag_to_trace_is_refused`: writes `[("i", Analog(5.0))]`, picked `[]`. `Err(SimError::Bad(NO_TRACE_TAG))`.
- The `simulate_*` tests stay as they are and still pass.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_actions`. Expected: compile error, `preview` not found.

- [ ] **Step 3: Implement**

As the Interfaces block says. No other change to `simulate`.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=studio_actions`. Expected: all pass.

- [ ] **Step 5: Gates, then commit**

Gates with `TESTS="studio_actions"`. Commit `feat(studio): preview tag writes offline against a base run from the same initial state`.

### Task 4: The scenarios route

**Files:**
- Modify: `src/studio/http.rs` (route, `Edit`, `ScenarioReq`, `Edits`, `edits`, `power_compare`, `analyze_scenarios`, `impl From<SimError> for ApiErr`)
- Modify: `docs/studio.md` (a row in the route table, a section "Analyze: Scenarios")
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Runs::read_model`, `Model::power_scenario` (Task 2), `analyze::{report, delta, scale_loads, CASE_EDITS_OFFLINE, AnyReport}` (Task 1), `actions::{preview, write_value}` (Task 3).
- Produces: `POST /api/diagrams/{name}/analyze/scenarios`.
  - Body: `{"edits": [Edit, ...], "tags": [string]?, "seconds": f64?}`. `tags` and `seconds` are for the cyber path. `seconds` defaults to `PREVIEW_S = 60.0`.
  - 200 power path: `{"path": "power", "base": <Power tab report, kind "balanced">, "scenario": <same>, "delta": Delta | null}`.
  - 200 cyber path: `{"path": "cyber", "seconds": f64, "base": Trace, "scenario": Trace}`.
  - 400: a body that does not parse (an unknown `kind` too), no edit, a factor that is not above 0, a write value that is not a number or a bool, a `SimError::Bad`.
  - 404: no diagram, or no live run.
  - 422: a read-only power tag (the text from Task 2), `CASE_EDITS_OFFLINE`, an offline model that does not load (`{"issues": [...]}` as `simulate` answers).
  - Rust: `#[serde(tag = "kind", rename_all = "snake_case")] enum Edit { Outage { element: String }, LoadScale { factor: f64 }, Write { tag: String, value: serde_json::Value } }`, `struct Edits { writes: Vec<(String, Value)>, factor: Option<f64>, power_only: bool }`, `fn edits(es: Vec<Edit>) -> Result<Edits, ApiErr>`, `fn power_compare(base: &Snapshot, scen: &Snapshot) -> Value`. The `simulate` handler maps its errors through the new `From<SimError>`.

- [ ] **Step 1: Write the failing tests**

Use `app`, `call` and `live_ieee9` of this file. `SCEN` is `/api/diagrams/g/analyze/scenarios`. Each test that names a tag first asserts that the tag is in the run's tags. A test on a live `TRIP_PLC` waits for an event with `branch-1_2-3.active` = 1 before it posts, because the coil closes the breaker a step or two after the start.
- `an_outage_scenario_returns_base_scenario_and_change_in_under_a_second`: `[{"kind": "outage", "element": "branch-1_4-5"}]`. 200 in under 1 s, `path` `power`, `base.kind` `balanced`, the scenario row of `branch-1_4-5` has `on` false, `delta.buses` has 9 rows, and each `delta.buses[i].vm` equals `scenario.buses[i].vm - base.buses[i].vm`.
- `load_growth_scales_every_load`: `[{"kind": "load_scale", "factor": 1.1}]`. `scenario.totals.load_mw` within 1e-9 of 1.1 x `base.totals.load_mw`.
- `a_power_scenario_never_writes_the_live_run`: read `bus-5.load_mw` from the latest event. Post `bus-5.load_mw` = 400 and the outage of `branch-1_4-5`. Wait for three newer events (higher `k`). Each still has the old `bus-5.load_mw` and `branch-1_4-5.active` = 1. `Runs::power_snapshot` still has the old `PD` and `BR_STATUS` 1.
- `a_plc_coil_scenario_previews_the_trip_and_leaves_the_live_run_alone`: run `TRIP_PLC`. Write `trip` = true, with tags `["bus-3.voltage", "branch-1_2-3.active", "nope.x"]`. 200, `path` `cyber`, `seconds` 60, `base.t` ends at 60, `scenario.series` has the first two tags and not `nope.x`. Check the last values, not the first steps: base `bus-3.voltage` above 0.9 and `branch-1_2-3.active` 1, scenario 0.0 and 0.0. Three newer live events still show `branch-1_2-3.active` = 1 and `bus-3.voltage` above 0.9.
- `a_driven_power_tag_is_a_power_edit_on_the_snapshot`: run `TRIP_PLC`, write `branch-1_2-3.active` = false. `path` `power`, scenario bus 3 status `dead`.
- `one_write_outside_the_power_model_runs_every_write_offline`: run `TRIP_PLC`, write `trip` = true and `load-1_bus-3.mw` = 0.2. `path` `cyber`, `scenario.refused` empty.
- `a_model_without_power_previews_a_tag_write`: start waterway from its template, as `new_from_template_creates_a_model_for_waterway_and_it_runs_and_has_tags` in `tests/studio_http.rs` does. Write `uppervalve.open` = 1 with tags `["lock.height"]`. The last scenario `lock.height` is above the last base value + 5.
- `seconds_sets_the_preview_length`: `TRIP_PLC`, `seconds` 5. `base.t` ends at 5.
- `a_cyber_scenario_with_nothing_to_trace_is_400`: `TRIP_PLC`, write `trip` = true, no `tags`. 400 with `NO_TRACE_TAG`.
- `a_scenario_keeps_the_run_budget`: live `ring300()` at `dt` 0.1, as `the_run_keeps_its_budget_while_n1_runs` does. Read `overruns`, post an outage of its first branch, read `overruns` again from a newer event. The count does not grow. This measures the cost of the `Power` clone on the run thread.
- `case_edits_without_the_power_path_are_422`: `load_scale` with a `trip` write on `TRIP_PLC`, `outage` of `branch-9_9-9` on ieee9, and `load_scale` on `CONST`. Each answers 422 with `CASE_EDITS_OFFLINE`.
- `a_read_only_power_tag_is_422`: `branch-1_4-5.current` on ieee9.
- `bad_scenario_bodies_are_400`: `{}`, `{"edits": []}`, factor 0, factor -1, value `"x"`, and `kind` `"explode"`.
- `a_scenario_without_a_run_is_404`.
- `the_slack_generator_out_answers_with_or_without_convergence`: outage of `generator-1_bus-1` on ieee9. 200, and `delta` is `null` exactly when `scenario.converged` is false.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_analyze`. Expected: 404 from the router on the new path.

- [ ] **Step 3: Implement the handler**

Parse with `body()`, then `edits()`. Take the source with `st.ws.lock().unwrap().source(&name)?`. In `blocking`, call `runs.read_model(&name, move |m| m.power_scenario(&writes))`. Map an `Err(String)` to 422. `Some((b, mut s))`: apply `scale_loads` when `factor` is set, then `power_compare`. `None` with `power_only`: 422 `CASE_EDITS_OFFLINE`. `None` otherwise: `actions::preview`.

- [ ] **Step 4: Write the docs**

In `docs/studio.md`, add the row `| POST /api/diagrams/{name}/analyze/scenarios | {edits, tags?, seconds?} | base, scenario and change of the live power case, or two offline traces, see [Analyze: Scenarios](#analyze-scenarios) |`. Add the section "Analyze: Scenarios" after "Analyze: Power". It gives the three edit kinds with a JSON example of each, the rule that picks the path, and these facts: a snapshot ignores drives and ramps, both sides de-energize islands, loading is against `RATE_A`, the preview runs the saved diagram (which can differ from the diagram that the live run started from), and the live run never changes. Run `make docs`. Expected: strict build passes.

- [ ] **Step 5: Run the tests to make sure they pass**

Run: `make test-one T=studio_analyze`. Expected: all pass.

- [ ] **Step 6: Gates, then commit**

Gates with `TESTS="studio_analyze studio_actions"`. Commit `feat(studio): add the analyze scenarios route`.

### Task 5: The scenario file

**Files:**
- Modify: `src/studio/http.rs` (`Edit` gets `Serialize` and `Clone`, `Saved`, `scenarios_path`, `get_scenarios`, `put_scenarios`, two routes, the diagram delete handler removes the file)
- Modify: `docs/studio.md` (two rows in the route table, the file in "Analyze: Scenarios")
- Test: `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Edit` (Task 4), `serde_saphyr` (already a dependency).
- Produces:
  - `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)] struct Saved { scenarios: Vec<SavedScenario> }` and `struct SavedScenario { edits: Vec<Edit> }` with the same derives. YAML shape:

    ```yaml
    scenarios:
      - edits:
          - {kind: outage, element: branch-1_4-5}
          - {kind: load_scale, factor: 1.2}
      - edits:
          - {kind: write, tag: trip, value: true}
    ```
  - `fn scenarios_path(dir: &Path, name: &str) -> PathBuf`: `dir/scenarios/<name>.yaml`.
  - `GET /api/diagrams/{name}/analyze/scenarios`: 200 `{"scenarios": [...]}` as JSON. No file gives `{"scenarios": []}`. A file that does not parse gives 422 with the text "scenarios/<name>.yaml does not parse: <why>". No diagram gives 404. No live run is needed.
  - `PUT /api/diagrams/{name}/analyze/scenarios`, body `{"scenarios": [...]}`: every scenario needs at least one edit, and every edit passes the checks of `edits()` from Task 4 (factor above 0, a write value that is a number or a bool). 400 otherwise, and the file does not change. Write the YAML to a temp file in `scenarios/` and rename it, as `Workspace::save` saves a diagram. Make the folder when it does not exist. 200 `{"scenarios": [...]}` as saved. An empty list removes the file.
  - Deleting a diagram removes its scenario file. A missing file is not an error.

- [ ] **Step 1: Write the failing tests in `tests/studio_analyze.rs`**

- `saved_scenarios_round_trip_through_the_file`: PUT two scenarios (an outage with a load factor, and a `trip` write), then GET gives the same JSON. The file `scenarios/g.yaml` exists and parses with `serde_saphyr` to the same `scenarios`.
- `no_scenario_file_reads_as_an_empty_list`: GET on a new diagram gives `{"scenarios": []}`.
- `a_bad_scenario_list_is_400_and_the_file_stays`: PUT a good list, then PUT `[{"edits": []}]`, a factor 0, and a value `"x"`. Each is 400, and GET still gives the good list.
- `a_hand_written_scenario_file_that_does_not_parse_is_422`: write `scenarios/g.yaml` with `scenarios: [{edits: [{kind: explode}]}]`. GET is 422, and the text names `scenarios/g.yaml`.
- `an_empty_list_removes_the_file`: PUT a list, then PUT `{"scenarios": []}`. The file does not exist.
- `deleting_a_diagram_removes_its_scenario_file`: PUT a list, DELETE the diagram, the file does not exist.
- `the_workspace_poll_ignores_the_scenario_folder`: PUT a list, call the workspace rescan, and the diagram list has no new entry and no error event.
- `scenario_routes_for_a_missing_diagram_are_404`: GET and PUT.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=studio_analyze`. Expected: 405 or 404 from the router on GET and PUT.

- [ ] **Step 3: Implement**

As the Interfaces block says. Reuse the checks of `edits()`, do not repeat them. Write the temp file and rename it with the same steps as `Workspace::save` (a unique temp name, `sync_all` before the rename).

- [ ] **Step 4: Write the docs**

In `docs/studio.md`, add the GET and PUT rows to the route table. In "Analyze: Scenarios", give the file path, the YAML example above, and the rule that a later campaign runner reads this file. Run `make docs`. Expected: strict build passes.

- [ ] **Step 5: Run the tests to make sure they pass**

Run: `make test-one T=studio_analyze`. Expected: all pass.

- [ ] **Step 6: Gates, then commit**

Gates with `TESTS="studio_analyze"`. Commit `feat(studio): save the scenario list as YAML beside the diagrams`.

### Task 6: The Scenarios tab, the compare view, and "run as scenario" on N-1 rows

**Files:**
- Modify: `studio/web/src/api.ts` (types and `analyzeScenario`)
- Modify: `studio/web/src/analyze.ts` (helpers)
- Modify: `studio/web/src/RunPanel.tsx` (export `parseValue`)
- Create: `studio/web/src/ScenariosTab.tsx`
- Modify: `studio/web/src/AnalyzePanel.tsx` (top tabs Power and Scenarios, scenario state, `runScenario`, export `Violations`, the N-1 button)
- Modify: `studio/web/src/theme.css`
- Test: `studio/web/src/analyze.test.ts`, `studio/web/e2e/analyze.spec.ts`, `studio/web/e2e/a11y.spec.ts`

**Interfaces:**
- Consumes: the route (Task 4), the scenario file routes (Task 5), `Plot` and `defaultTags` from `PlotChart.tsx`, `useTags` from `live.ts`, `state.plot.picked` from the store.
- Produces:
  - In `api.ts`: `type Edit = { kind: "outage"; element: string } | { kind: "load_scale"; factor: number } | { kind: "write"; tag: string; value: number | boolean }`, `BusDelta`, `BranchDelta`, `Delta` with the Task 1 field names, `type ScenarioReply = { path: "power"; base: PowerReport; scenario: PowerReport; delta: Delta | null } | { path: "cyber"; seconds: number; base: Trace; scenario: Trace }`, `analyzeScenario(name: string, edits: Edit[], tags: string[]): Promise<ScenarioReply>`, `loadScenarios(name: string): Promise<Edit[][]>`, `saveScenarios(name: string, list: Edit[][]): Promise<void>`.
  - In `analyze.ts`: `editLabel(e: Edit): string` (`"branch-1_4-5 out"`, `"load x 1.2"`, `"trip = true"`), `fmtChange(x: number | null, d = 3): string` (`"+0.012"`, `"-0.500"`, `"0.000"` for a value that rounds to 0, `"-"` for `null`), `byChange<T>(rows: T[], change: (r: T) => number | null): T[]` (largest absolute change first, `null` last, equal ones keep their order), `powerElements(tags: TagInfo[], kind: "branch" | "generator"): string[]` (the devices of the `<kind>-*.active` tags, writable or not, in tag order), `comparePlots(base: Trace, scen: Trace): { tag: string; lines: Line[] }[]` (one entry for each key of `scen.series`, the lines named `base` and `scenario`).
  - In `AnalyzePanel.tsx`: `runScenario(edits: Edit[]): void`. It adds the scenario to the list, shows the Scenarios tab, and runs it. Part 4 calls it from a fix suggestion.

- [ ] **Step 1: Write the failing vitest tests in `analyze.test.ts`**

- `editLabel` for an outage of a branch, an outage of a generator, a load factor and a bool write.
- `fmtChange(0.0123) === "+0.012"`, `fmtChange(-0.5) === "-0.500"`, `fmtChange(-0.0001) === "0.000"`, `fmtChange(null) === "-"`.
- `byChange` puts `-3` before `2`, `null` last, and keeps the order of equal changes.
- `powerElements` returns `["branch-1_4-5"]` for the tags `branch-1_4-5.active`, `branch-1_4-5.current` and `bus-5.voltage`, and `[]` for a model with no power tags.
- `comparePlots` returns one entry for each scenario tag, with `base` before `scenario`.

- [ ] **Step 2: Run them to make sure they fail**

Run: `cd studio/web && npx vitest run src/analyze.test.ts`. Expected: the new helpers are not exported.

- [ ] **Step 3: Implement the helpers, the tab and the link**

- The panel gets two top tabs, Power and Scenarios, with the same arrow, Home and End keys as the Power views. Make the existing `tabKeys` take the list, the current tab, the setter and the id prefix. The Scenarios tab works when the Power tab shows a 404 or 422 text.
- The form has a select "Edit" with Outage, Generator out, Load growth and Tag write. The first three show only when `powerElements(tags, "branch")` is not empty. Outage and Generator out pick from `powerElements`. Load growth takes "Load factor" (default 1.1, above 0). Tag write picks a writable tag and a value parsed with `parseValue`. "Add edit" puts the edit in a draft with a remove button. "Run scenario" calls `runScenario(draft)` and clears the draft.
- The list loads with `loadScenarios` when the panel opens. Each add and each remove saves the whole list with `saveScenarios`. A save error shows the server text in the tab and keeps the list in the panel. A result is not saved, only the edits.
- The list shows each scenario as its edit labels, with "Show", "Run again" and "Remove". Running sends `state.plot.picked ?? defaultTags(tags)` as `tags`. The last run is shown.
- Power compare: a line with load and loss for base, scenario and change, and the note "Loading is against RATE_A.". Then the tables "Bus changes" (Bus, V base, V scenario, Change) and "Branch changes" (Branch, MVA base, MVA scenario, Change, Loading), both in `byChange` order. Then `Violations` under the headings "New violations" and "Cleared violations", with their plot buttons. When the scenario did not converge, show `failBanner(scenario.error)` and "No change table: the scenario did not converge." in place of the tables.
- Cyber compare: "Preview from the initial state: {seconds} s of model time on the saved diagram. The live run does not change." Then one `Plot` for each `comparePlots` entry, titled with the tag, and the refused writes.
- Each N-1 row gets a button "run as scenario", with `aria-label` "Run {element} out as a scenario", that calls `runScenario([{ kind: "outage", element }])`.
- A request error shows the server text in the tab, as the Power tab does.

- [ ] **Step 4: Run the vitest tests**

Run: `cd studio/web && npx vitest run src/analyze.test.ts`. Expected: all pass.

- [ ] **Step 5: Write the Playwright tests in `e2e/analyze.spec.ts`**

- "An outage scenario shows the change against the base": `analyze(page)` on ieee9, tab Scenarios, Edit Outage, element `branch-1_4-5`, "Add edit", "Run scenario". The table "Bus changes" has 9 rows, the list shows "branch-1_4-5 out", and the note "Loading is against RATE_A." shows.
- "The scenario list outlives a reload": add an outage scenario, reload the page, open Analyze and the Scenarios tab. The list shows "branch-1_4-5 out". Remove it, reload, and the list is empty. Clean up with a PUT of an empty list in `afterEach`.
- "An N-1 row runs as a scenario": "Run N-1", press "Run branch-1_4-5 out as a scenario". The Scenarios tab is selected and "Bus changes" has 9 rows.
- "A tag write on tank-start-stop previews from the initial state": run tank-start-stop, Analyze, tab Scenarios. The Edit select offers only Tag write. Write `start` = true, add, run. `start` is an input that is not published, and `defaultTags` takes analog tags only, so the traced tag is `tank.level`. The preview text shows, and a plot titled `tank.level` shows. Then `GET /api/diagrams/tank-start-stop/run` still has `motor` = 0.
- In `e2e/a11y.spec.ts`, the existing Analyze check also opens the Scenarios tab with one outage scenario shown, and axe finds no violation.

- [ ] **Step 6: Run the web gates**

Run: `make web-check web-e2e`, then `web-e2e` again. Expected: all pass both times.

- [ ] **Step 7: Commit**

Commit `feat(studio): add the Scenarios tab with a compare view and run N-1 rows as scenarios`.

### Task 7: Whole-branch check and PR

- [ ] **Step 1:** `make fmt-check lint dry deny test crap docs web-check web-e2e`. Expected: all pass.
- [ ] **Step 2:** `make mutate-changed BASE=origin/main TESTS="analyze_power studio_analyze studio_actions"`. Expected: 0 survivors.
- [ ] **Step 3:** File the follow-ups as beads with `--deps discovered-from:ferrofire-18h3.7`: anything the reviews defer.
- [ ] **Step 4:** Squash the branch into one commit `feat(studio): analyze scenarios: power edits on a snapshot copy, cyber edits as an offline preview`, with the review fixes in the body. Open the PR with the `open-pr` skill. Close ferrofire-18h3.7 when it merges.
