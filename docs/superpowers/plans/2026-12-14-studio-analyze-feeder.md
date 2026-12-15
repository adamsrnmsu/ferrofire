# Studio Analyze: the feeder report, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a live run of a feeder model (`power.feeder`), the user opens Analyze and sees each phase node against ANSI C84.1 Range A (or the model's own `vmin` and `vmax`), each line and transformer loading against its OpenDSS `NormAmps`, and a violation list that opens the tags in the plot.

**Architecture:** The exporter adds `norm_amps` and `emerg_amps` to each element and writes feeder file version 2, with a report that OpenDSS itself computed as a reference. Between two ticks, the run thread copies the solved feeder state into a `FeederSnapshot` that holds numbers only. A new pure module `src/power/feeder/report.rs` turns that copy into a `FeederReport` off the run thread. The analyze route returns it with `"kind": "feeder"`, and the Analyze panel shows it in three views.

**Tech Stack:** Rust (serde, axum 0.8, `std::sync::Arc`), Python 3 with OpenDSSDirect.py 0.7.0 in `ff-physics:22.04` (authoring time only), React 19 + TypeScript strict, vitest, Playwright.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Part B, section "Feeder report", and the feeder line under Verification. Bead ferrofire-nulq (discovered from ferrofire-18h3.6). The balanced report this plan sits next to: `docs/superpowers/plans/2026-12-14-studio-analyze-power.md`.

## Decisions

Each line is a decision and its reason. The spec section "Feeder report" holds the same rules for people.

1. Report shape: a new `FeederReport`, and the route reply becomes `AnyReport`, a serde enum tagged `kind`. Reason: the balanced `BusRes.bus` and `BranchRes.from`/`to` are `i64` bus numbers, but feeder buses have names (`sourcebus`, `rg60`), and the MVA, loss and totals fields have no feeder meaning. `Violation`, `ViolationKind` and `BusStatus` are reused unchanged, so the Violations view and its "plot" link work as they are.
2. Voltage on phase nodes only (node number 1, 2 or 3), line to ground, `|V| / (node_kv * 1000)`. Reason: `node_kv` is the line-to-ground base, and OpenDSS `puVmagAngle` and the published bus tags use it. Line-to-line voltage of delta loads is not checked in this release.
3. Limits: `RANGE_A = (0.95, 1.05)`, replaced by `power.vmin`/`power.vmax` of the model. The load `vminpu`/`vmaxpu` are model-switch points, not limits (user decision).
4. Current: the largest phase current at terminal 1, over `NormAmps`. For a transformer, terminal 1 is winding 1. Reason: OpenDSS rates a transformer from the kVA and kV of winding 1. Task 1 makes sure that the OpenDSS overload export uses the same rule.
5. Base rating `NormAmps`, as the balanced report uses `RATE_A`. `EmergAmps` is exported and shown, not judged. Reason: with no N-1 there is no emergency case to judge.
6. No N-1 for feeders in this release. Reason: a distribution feeder is radial, so each outage only cuts off the part downstream of it.
7. Not rated: switch lines (`switch: true`), transformers named in `regulators[]`, and `norm_amps` 0. They get no loading and no violation. Reason: each one is in series with a line that carries the same current and has its own rating.
8. File format version 2. `read` accepts 1 and 2. A version 1 file loads with `ratings: false`, and the report says the ratings are unknown. Reason: the templates tell users to export their own files, and those files must keep working.
9. Three rating states: the key is absent (version 1, unknown), 0 (no rating, skipped), or above 0. A version 2 line or transformer without both keys is an error.
10. Names: a node is `bus_<bus>.<node number>` (`bus_645.2`), the OpenDSS node name with the feeder's `bus_` prefix. An element is `branch_<line>` or `transformer_<name>`, its tag prefix. Reason: OpenDSS users know `bus.node`, and the name does not look like a tag field.
11. Tags: a voltage violation names `bus_<bus>.voltage_mag_p<k>`, where `k` is the position of the node in `buses[].nodes` plus 1 (the pybennu position rule in `derive_bus`). A node past position 3 has no tag, and its violation has `tags: []`. A thermal violation names `branch_<line>.current_mag_src_p<n>` or `transformer_<name>.current_mag_wdg1_p<n>`, where `n` is the node number of the worst phase (element tags key by node number).
12. Golden: OpenDSS writes the reference into each fixture as `reference.report`. The Rust test compares against the regenerated fixture, never against numbers written in this plan.

## Global Constraints

- No new Rust crate and no new npm package.
- The live run never pauses and never shares its `Model`. The run thread only copies numbers: no solve, no matrix product, no `String` per node or element. The static names travel in an `Arc<FeederInfo>` that `Feeder::new` builds once.
- `RANGE_A = (0.95, 1.05)`. `power.vmin` and `power.vmax` are optional, each one finite, and `0 < vmin < vmax` after the defaults fill in.
- Loading = 100 x max(terminal 1 phase current, A) / `norm_amps`. Above 100 is a thermal violation with `limit: 100.0`.
- Violation order as the balanced report: low voltage, high voltage, thermal, then by element name.
- JSON never carries NaN or infinity. A value with no meaning is `null`.
- OpenDSS runs only at authoring time, in `ff-physics:22.04` through `make feeder-fixtures`. The plan does not state OpenDSS numbers. Each OpenDSS fact that the code depends on gets a step that prints it.
- The events files keep `"version": 1` and do not change.
- `make dry` fails on any duplicate line, so the Rust feeder tests go in `tests/feeder.rs` and reuse its `load`, `fixture`, `solved` and `settle` helpers.
- UI text follows Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap`, then `make mutate-changed BASE=origin/main TESTS="<the task's test binaries>"` with 0 survivors. Gates for Task 4: `make web-check web-e2e`.
- One test binary: `make test-one T=<binary> ARGS="<filter>"`.
- Branch `feat/analyze-feeder`, worktree `~/git/ferrofire-wt-feeder`. One squashed commit for the PR at the end.

## Review Focus

1. The user writes a tag (a switch opens) and presses Analyze before the feeder converges again. The report must carry `converged: false`, the text of `FEEDER_UNSOLVED`, and no violations from stale numbers (Task 2 test `a_feeder_that_has_not_converged_reports_it_and_no_violations`).
2. A switch opens and a section goes dead. Its nodes show `dead` and are not low-voltage violations (Task 2 test `a_dead_section_is_dead_not_low_voltage`).
3. The user runs a feeder file from before this change (version 1, the ieee13 and ieee123 templates). It loads, the report says the ratings are unknown, and it still checks voltage (Task 1 test `a_version_1_file_still_loads_without_ratings`, Task 2 test `a_version_1_file_reports_ratings_unknown`).
4. A violation tag that the run does not publish makes the "plot" button do nothing. Bus tags key by position, and element tags key by node number (Task 3 test `every_feeder_violation_tag_is_a_tag_of_the_run`).
5. The IEEE 8500 runs at dt 50 ms with 8,534 nodes. The snapshot must stay a numeric copy (Task 2 `#[ignore]` test `snapshot_and_report_time_8500`, with the numbers in the commit body).

---

### Task 1: Ratings in the feeder file

**Files:**
- Modify: `tools/dss-export/export.py` (`VERSION`, `element_record`, a new `reference_report`, `export`)
- Modify: `tools/dss-export/README.md` (version 2, the two keys, `reference.report`)
- Modify: `src/power/feeder/file.rs` (`VERSION`, `Element`, `read`, `check_element`)
- Regenerate: `tests/fixtures/feeder/ieee13.feeder.json`, `tests/fixtures/feeder/ieee123.feeder.json`
- Test: `tests/feeder.rs`

**Interfaces:**
- Produces:
  - `file::VERSION: u64 = 2`. `read` accepts versions 1 to `VERSION`. Its refusal reads `format {f} version {v}, expected ferrofire-feeder version 1 or 2`.
  - On `Element`: `#[serde(default)] pub norm_amps: Option<f64>` and `#[serde(default)] pub emerg_amps: Option<f64>`, in amperes.
  - In a version 2 file, each `line` and `transformer` element has both keys, finite and >= 0. Other classes have neither. The refusal reads `element {name}: version 2 needs norm_amps and emerg_amps, finite and 0 or more`.
  - `reference.report` in the file: `{"vmin": 0.95, "vmax": 1.05, "nodes": {name: vm_pu}, "loading": {device: percent}, "violations": [[kind, element]]}`, with the names of Decisions 10 and the kinds `low_voltage`, `high_voltage` and `thermal`. Rust reads it only in tests (through `serde_json::Value`). `Reference` keeps its two fields.

- [ ] **Step 1: Print the OpenDSS facts this task relies on**

In `ff-physics:22.04`, compile `IEEE13Nodeckt.dss` as `prepare` does, then print for every line and transformer: `d.CktElement.NormalAmps()`, `d.CktElement.EmergAmps()`, and `d.Lines.IsSwitch()` for lines. Also print the transformer `kVA` and `kV` of winding 1, so the winding that `NormalAmps` refers to is visible. Run `export overloads` once and print its header and rows: write in the commit body whether it lists only the overloaded elements, and which current it reports. Record in the commit body which calls work in OpenDSSDirect.py 0.7.0, and how many lines show 400 A and 600 A. If OpenDSS fills a default rating where the DSS file sets none, every IEEE 13 line has a rating, and the trunk line can show a thermal violation. That is expected (it is what OpenDSS reports), but write it in the commit body, because the user decides whether a default rating counts (see the question at the end of this plan).

- [ ] **Step 2: Write the failing Rust tests in `tests/feeder.rs`**

- `fixtures_are_version_2_with_ratings`: both fixtures read, `version == 2`, every `line` and `transformer` has `norm_amps` and `emerg_amps` equal to `Some(x)` with `x >= 0`, and every other class has `None`.
- `a_version_1_file_still_loads_without_ratings`: take the ieee13 JSON, set `version` to 1, remove both keys from every element, write it to a temp file. `read` succeeds, and every `norm_amps` is `None`.
- `a_version_2_element_without_ratings_is_refused`: remove `norm_amps` from line `650632`. The error is the refusal text above for `650632`.
- `a_bad_rating_is_refused`: `norm_amps` of -1, and then a string, on line `650632`. Both are refused and name the element.
- In `rejects_bad_feeder_files`, the bad version becomes 3. The two expected texts end in `expected ferrofire-feeder version 1 or 2`.

- [ ] **Step 3: Run them to make sure they fail**

Run: `make test-one T=feeder`. Expected: the new tests fail (the fixtures are version 1, `norm_amps` does not exist).

- [ ] **Step 4: Implement the exporter**

`VERSION = 2`. `element_record` adds `norm_amps` and `emerg_amps` (floats, from the calls Step 1 found) for `line` and `transformer` only. A disabled element still gets them. `reference_report(elements, regulators)` runs in `export` after the base solve, before `fill_disabled`:
- Voltage: `abs(v[i]) / (kv[i] * 1000)` from the node voltages and `node_kv` that `export` already holds (OpenDSS values), for node numbers 1 to 3 and magnitude above 0. A node below `vmin` or above `vmax` is a violation.
- Loading: for each rated element (Decision 7), the largest of the first `NumConductors` entries of `CktElement.CurrentsMagAng()` whose `NodeOrder` number is 1 to 3, over `norm_amps`, times 100. Above 100 is a `thermal` violation.
- Cross-check: run `export overloads` to a temp file and read its `%Normal` column. Each rated element that it lists must match the loading above to 1e-6 relative. Print the listed elements that are not rated (a switch or a regulator) and do not compare them. If a rated element has another value, print both and stop. Do not change Decision 4 to match it. Ask the user.
- If the export lists no line and no transformer on a fixture, the cross-check proves nothing. Then, in a scratch run that is not committed, lower `normamps` on one line and one transformer until the export lists them, and compare those two.

- [ ] **Step 5: Implement the reader**

`read` accepts `1..=VERSION`. `check_element` gets the version and applies the version 2 rule.

- [ ] **Step 6: Regenerate the fixtures and check the diff**

Run: `make feeder-fixtures`. Expected: `git status --short tests/fixtures/feeder` lists only the two `.feeder.json` files. A short Python check (not committed) loads the old file from `git show HEAD:...` and the new one. With `version`, the two element keys and `reference.report` removed, the two documents are equal. If anything else changed (a node voltage, a tag), stop and report it.

- [ ] **Step 7: Run the tests to make sure they pass**

Run: `make test-one T=feeder`. Expected: every test passes, the old ones too (the reference voltages did not change).

- [ ] **Step 8: Gates, README, then commit**

README: the format line reads version 2. The `elements` row adds `norm_amps` and `emerg_amps` (A, line and transformer only, 0 is no rating, absent in version 1). The `reference` row adds `report`. Gates as Global Constraints, `TESTS="feeder"`. Commit `feat(feeder): export NormAmps and EmergAmps and an OpenDSS report reference (format version 2)`, with the Step 1 findings in the body.

### Task 2: The feeder report from a snapshot

**Files:**
- Create: `src/power/feeder/report.rs`
- Modify: `src/power/feeder/mod.rs` (`pub mod report;` and re-exports)
- Modify: `src/power/feeder/solve.rs` (`Network::dead`)
- Modify: `src/power/feeder/tags.rs` (`Feeder` fields `info` and `vlim`, `Feeder::snapshot`)
- Test: `tests/feeder.rs`

**Interfaces:**
- Consumes: `Element::norm_amps`, `emerg_amps`, `FeederFile::version` (Task 1).
- Produces, in `src/power/feeder/report.rs`:
  - `pub const RANGE_A: (f64, f64) = (0.95, 1.05)`.
  - `pub const FEEDER_UNSOLVED: &str = "The feeder is still solving. Press Analyze again."`
  - `#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)] #[serde(rename_all = "snake_case")] pub enum ElemRole { Line, Switch, Transformer, Regulator }`
  - `pub struct NodeInfo { pub node: String, pub tag: Option<String>, pub index: usize, pub kv: f64 }`: `node` per Decision 10, `tag` per Decision 11, `index` into the file's `nodes`.
  - `pub struct ElemInfo { pub device: String, pub role: ElemRole, pub e: usize, pub amps: [Option<(usize, String)>; 3], pub norm_amps: Option<f64>, pub emerg_amps: Option<f64> }`: `amps[k]` is the tag index and the tag name of the terminal 1 current magnitude for node number `k + 1`, or `None` when the element has no conductor there. `norm_amps` and `emerg_amps` are `None` for a switch or a regulator.
  - `pub struct FeederInfo { pub ratings: bool, pub nodes: Vec<NodeInfo>, pub elements: Vec<ElemInfo> }`: the phase nodes of every bus in `buses` order, then every line and transformer in file order. `ratings` is `version >= 2`.
  - `#[derive(Clone, Debug)] pub struct FeederSnapshot { pub info: Arc<FeederInfo>, pub vmin: f64, pub vmax: f64, pub converged: bool, pub vm: Vec<f64>, pub va: Vec<f64>, pub live: Vec<bool>, pub on: Vec<bool>, pub amps: Vec<[f64; 3]> }`: `vm` (pu), `va` (degrees) and `live` follow `info.nodes`. `on` and `amps` follow `info.elements`.
  - All `#[derive(Serialize, Clone, Debug, PartialEq)]`:
    - `pub struct FeederReport { pub converged: bool, pub error: Option<String>, pub vmin: f64, pub vmax: f64, pub ratings: bool, pub nodes: Vec<NodeRes>, pub elements: Vec<ElemRes>, pub violations: Vec<Violation> }`
    - `pub struct NodeRes { pub node: String, pub tag: Option<String>, pub kv: f64, pub vm: f64, pub va: f64, pub status: BusStatus }`: status `Dead`, `Low`, `High` or `Ok`.
    - `pub struct ElemRes { pub device: String, pub role: ElemRole, pub on: bool, pub amps: f64, pub phase: u8, pub norm_amps: Option<f64>, pub emerg_amps: Option<f64>, pub loading: Option<f64> }`: `amps` is the worst terminal 1 phase current and `phase` its node number, both 0 for an open element. `loading` is `None` when `ratings` is false, when the element is not rated, or when `norm_amps` is 0.
  - `pub fn report(s: &FeederSnapshot) -> FeederReport`
- Produces elsewhere:
  - `Network::dead(&self) -> &[bool]`, one flag per node (floating nodes are dead).
  - `pub vlim: (f64, f64)` on `Feeder`, set to `RANGE_A` by `Feeder::new`. Task 3 sets it from the model.
  - `Feeder::snapshot(&self) -> FeederSnapshot`: clones the `Arc`, copies `vlim` and `net.converged()`, and reads `vm`, `va` and `live` from `net.voltages()` and `net.dead()`. It reads `on` from `net.element_on(e)` and `amps` from `self.values` at the `ElemInfo::amps` indexes. No other work.

- [ ] **Step 1: Write the failing tests in `tests/feeder.rs`**

Each test builds a settled `Feeder` on the ieee13 fixture with the existing `solved` and `settle` helpers, unless it says otherwise.
- `every_phase_node_gets_one_row_named_bus_dot_node`: `nodes.len()` equals the count of bus nodes with a phase of 1 to 3. The row for bus `645` and its first phase is named `bus_645.<phases[0]>`.
- `node_rows_match_their_published_bus_tag`: for each row with a tag, `fd.get(fd.tag_index(tag))` equals `vm` within 1e-12. A bus with phases `[3, 2]` or `[2, 3]` (bus `645`) has the tag `voltage_mag_p1` on its first node. This test pins Decision 11.
- `limits_judge_every_live_node`: set `fd.vlim = (0.5, 1.0)`. Every live node with `vm > 1.0` is a `HighVoltage` violation with `limit == 1.0`, its node name as `element`, and `tags == [tag]`. No node is `Low`. With `(0.5, 2.0)`, there is no voltage violation.
- `a_dead_section_is_dead_not_low_voltage`: write `branch_671692.active = 0`, then settle. The nodes of buses `692` and `675` are `Dead`, and no violation names them.
- `loading_is_terminal_one_amps_over_norm_amps`: for each rated element, `amps` equals the largest of its `current_mag_src_p<n>` tags (line) or `current_mag_wdg1_p<n>` tags (transformer), and `loading == 100 * amps / norm_amps`.
- `switches_and_regulators_are_not_rated`: `branch_671692` has role `Switch`. `transformer_reg1` to `reg3` have role `Regulator`. All four have `norm_amps`, `emerg_amps` and `loading` equal to `None`.
- `an_overload_is_a_thermal_violation_naming_its_current_tag`: a copy of the fixture with `norm_amps` 1.0 on line `650632` and 0 on line `632670`. `branch_650632` gives a `Thermal` violation with `value` = its loading, `limit == 100.0`, and `tags == ["branch_650632.current_mag_src_p<n>"]`, where `n` is its `phase`. `branch_632670` has `loading: None` and no violation.
- `a_version_1_file_reports_ratings_unknown`: the version 1 copy from Task 1. `ratings == false`, every `loading` is `None`, and there is no thermal violation. The voltage violations equal those of the version 2 report.
- `a_feeder_that_has_not_converged_reports_it_and_no_violations`: write `branch_671692.active = 0` and take the snapshot before `solve`. `converged == false`, `error == Some(FEEDER_UNSOLVED)`, and `violations` is empty.
- `the_feeder_report_serializes_without_nan`: the dead-section report as JSON has no `NaN`, and `vm`, `va`, `kv` and `amps` are numbers in every row.
- `report_matches_opendss_13_123`: for both fixtures, the report on the settled feeder with `vlim` from `reference.report` against `reference.report`. Each node `vm` and each element `loading` is within its gate. The `(kind, element)` set is equal, after both sides drop the items whose OpenDSS value is within one gate of its limit. The test prints the dropped items and the measured worst spread of each column. First run with gates of 1e-3 pu and 0.1 percent, then set each gate to 10 times the largest measured spread, with the measured value in a comment, as `tests/verify_power.rs` `GATES` does. The gates must not go above the first values.
- `#[ignore]` `snapshot_and_report_time_8500`: `load8500()`, settle, then time 100 calls of `fd.snapshot()` and one `report`. It prints the mean of each.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=feeder`. Expected: compile error, `report`, `snapshot` and `vlim` not found.

- [ ] **Step 3: Implement**

`Feeder::new` builds `FeederInfo` while it adds the element blocks, because it knows each block's base index there. The current tag index for a line is `base + LINE_Q + slot * 12 + 2`, and for a transformer `base + XFMR_Q + slot * 12 + 2`. `report` reads only the snapshot. If `converged` is false, it fills the rows from the snapshot and returns no violations. Otherwise it judges `vm` against `vmin` and `vmax` on live nodes, takes the loading per Decision 4, and sorts the violations as the balanced report does.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=feeder`. Expected: all pass. Then run `make ieee8500-export` and `make test-one T=feeder ARGS="--ignored snapshot_and_report_time_8500 --nocapture"`. Write both times in the commit body. If the snapshot takes more than 5 ms, stop and report it, because the 8500 tick is 50 ms.

- [ ] **Step 5: Gates, then commit**

As Global Constraints, `TESTS="feeder"`. Commit `feat(feeder): report phase voltages against Range A and loading against NormAmps from a snapshot`.

### Task 3: Model limits, the live snapshot and the route

**Files:**
- Modify: `src/model.rs` (`PowerDef`, `check_power_options`, `power_feeder`, `Model::power_snapshot`)
- Modify: `src/power/mod.rs` (`Snap`, `Grid::snapshot`)
- Modify: `src/power/feeder/tags.rs` (`impl Grid for Feeder`: `snapshot`)
- Modify: `src/power/analyze.rs` (`AnyReport`, `FEEDER_N1`, remove `FEEDER`)
- Modify: `src/studio/run.rs` (`SnapReply`)
- Modify: `src/studio/http.rs` (`analyze_power`)
- Modify: `docs/model-format.md` (section "Feeder models"), `docs/studio.md` (section "Analyze: Power")
- Test: `tests/feeder.rs`, `tests/studio_analyze.rs`

**Interfaces:**
- Consumes: `Feeder::snapshot`, `Feeder::vlim`, `report::report`, `FeederReport`, `RANGE_A` (Task 2).
- Produces:
  - On `PowerDef`: `vmin: Option<f64>`, `vmax: Option<f64>`.
  - A balanced case with either key is refused: `power.vmin and power.vmax apply only to a feeder. A balanced case uses the VMIN and VMAX of each bus.`
  - For a feeder, `vlim = (vmin.unwrap_or(0.95), vmax.unwrap_or(1.05))`. Unless both are finite and `0 < vmin < vmax`, it is refused with `power.vmin {vmin} and power.vmax {vmax}: need 0 < vmin < vmax`.
  - `pub enum Snap { Balanced(Snapshot), Feeder(feeder::report::FeederSnapshot) }` in `src/power/mod.rs`. `Grid::snapshot(&self) -> Option<Snap>`, default `None`. `Power` returns `Snap::Balanced`, and `Feeder` returns `Snap::Feeder`.
  - `Model::power_snapshot(&self) -> Result<Snap, &'static str>`, with `Err(NO_POWER)` for no power block and for `None`.
  - `type SnapReply = Result<Snap, &'static str>` in `run.rs`.
  - In `src/power/analyze.rs`: `#[derive(Serialize)] #[serde(tag = "kind", rename_all = "snake_case")] pub enum AnyReport { Balanced(Report), Feeder(FeederReport) }`, and `pub const FEEDER_N1: &str = "N-1 covers balanced cases. A feeder report has voltage and current only."` The `FEEDER` const goes away.
  - Route `POST /api/diagrams/{name}/analyze/power`: a balanced run replies as today, plus `"kind": "balanced"`. A feeder run replies with the `FeederReport` fields plus `"kind": "feeder"`. A feeder with `{"n1": true}` gets 422 with the text of `FEEDER_N1`.

- [ ] **Step 1: Write the failing tests**

In `tests/feeder.rs`, with the existing model helper near `"version: 1\ndt: 0.05\npower:\n  feeder: {}\n{extra}"`:
- `power_vmin_and_vmax_set_the_feeder_limits`: `vmin: 0.9` and `vmax: 1.1` give a snapshot with `vmin == 0.9` and `vmax == 1.1`. With no keys, the snapshot has `RANGE_A`. With only `vmax: 1.08`, it has `(0.95, 1.08)`.
- `bad_power_vmin_or_vmax_is_refused`: `vmin: 1.1` alone, `vmin: 0`, and `vmax: .nan` are each refused with the text above.
- `power_vmin_on_a_balanced_case_is_refused`: an `inline` case with `vmin: 0.9` is refused with the balanced text.

In `tests/studio_analyze.rs`:
- `a_feeder_model_is_422_with_the_feeder_text` becomes `analyze_power_on_a_live_ieee13_returns_the_feeder_report`: 200, `kind == "feeder"`, `ratings == true`, `nodes` is not empty, and there is no `n1` key.
- `n1_on_a_feeder_is_422`: `{"n1": true}` on the ieee13 run gives 422, and `error` is `FEEDER_N1`.
- `analyze_power_on_a_live_ieee9_returns_the_report` adds `v["kind"] == "balanced"`.
- `a_snapshot_of_a_running_ieee9_is_its_effective_case` matches `Snap::Balanced`.
- `every_feeder_violation_tag_is_a_tag_of_the_run`: write a copy of the ieee13 fixture with `norm_amps` 1.0 on line `650632` to a temp folder. Run it with `vmin: 0.99` and `vmax: 1.0`, so there is at least one voltage violation and one thermal violation. Every `tags` entry of every violation is in the `TagInfo` list that the run start returned.

- [ ] **Step 2: Run them to make sure they fail**

Run: `make test-one T=feeder` and `make test-one T=studio_analyze`. Expected: compile errors (`vmin`, `Snap` and `FEEDER_N1` not found).

- [ ] **Step 3: Implement**

`check_power_options` refuses the two keys. `power_feeder` validates them and sets `fd.vlim`. The handler matches on the `Snap`: for `Balanced` it does what it does today, with the reply in `AnyReport::Balanced`. For `Feeder` it returns 422 `FEEDER_N1` when `n1` is set, and otherwise returns `json!(AnyReport::Feeder(report(&f)))`.

- [ ] **Step 4: Run the tests to make sure they pass**

Run: `make test-one T=feeder` and `make test-one T=studio_analyze`. Expected: all pass.

- [ ] **Step 5: Docs, gates, then commit**

`docs/model-format.md`, section "Feeder models": one paragraph about `vmin` and `vmax` (the defaults are Range A 0.95 and 1.05, and a balanced case refuses them). `docs/studio.md`, section "Analyze: Power": one paragraph about the feeder report (the views, the rules of Decisions 2 to 7, no N-1, ratings unknown for a version 1 file). Gates as Global Constraints, `TESTS="feeder studio_analyze"`. Commit `feat(studio): analyze a live feeder: Range A voltage and NormAmps loading`.

### Task 4: The feeder views in the Analyze panel

**Files:**
- Modify: `studio/web/src/api.ts` (types, `analyzePower` return type)
- Modify: `studio/web/src/analyze.ts` (helpers)
- Modify: `studio/web/src/AnalyzePanel.tsx`
- Modify: `Makefile` (`e2e-up` copies a feeder scratch model)
- Test: `studio/web/src/analyze.test.ts`, `studio/web/e2e/analyze.spec.ts`

**Interfaces:**
- Consumes: the route (Task 3).
- Produces:
  - In `api.ts`: `PowerReport` gains `kind: "balanced"`. New `FeederReport`, `NodeRes`, `ElemRes` and `ElemRole` mirror the Task 2 field names exactly, with `kind: "feeder"`. `type AnalyzeReply = PowerReport | FeederReport`, and `analyzePower(name, n1): Promise<AnalyzeReply>`.
  - In `analyze.ts`:
    - `worstFirst<T extends { loading: number | null }>(b: T[]): T[]`, the same rule as today, now generic.
    - `fmtRating(e: ElemRes, ratings: boolean): string`: the rules in this order: `"switch, not rated"` or `"regulator, not rated"` by role, then `"unknown"` when `ratings` is false, then `"no rating"` for `null` or 0, else the rating with no decimals (`"400 A"`). When `emerg_amps` is above 0, it adds `, emergency 600 A`.
    - `feederNotes(r: FeederReport): string[]`: always `Feeder report: voltage and current only. Limits ${vmin.toFixed(3)} to ${vmax.toFixed(3)} pu.`, and when `ratings` is false, also `Ratings unknown: this feeder file has no NormAmps. Export it again with tools/dss-export.`
    - `FEEDER_SUBS = ["Nodes", "Elements", "Violations"] as const`.

- [ ] **Step 1: Write the failing vitest tests**

- `worstFirst` sorts `ElemRes` rows by loading, with `null` last and the order of equals kept.
- `fmtRating`: a `switch` row gives `"switch, not rated"`. A line with `norm_amps` 400 and `emerg_amps` 600 gives `"400 A, emergency 600 A"`, or `"unknown"` with `ratings` false. With `emerg_amps` 0 it gives `"400 A"`. A line with `null` or 0 gives `"no rating"`.
- `feederNotes`: a version 2 report gives one line with `0.950 to 1.050 pu`, and `ratings: false` adds the second line.

- [ ] **Step 2: Run them to make sure they fail**

Run: `cd studio/web && npx vitest run src/analyze.test.ts`. Expected: `fmtRating` and `feederNotes` not exported.

- [ ] **Step 3: Implement the helpers and the panel**

If `rep.kind === "feeder"`, the panel shows the `FEEDER_SUBS` views, the `feederNotes` lines in place of the totals line, and no N-1 view. When the kind of the reply changes, the selected view goes back to the first view of that kind. Nodes table, `aria-label="Nodes"`: Node, V (pu), Angle (deg), Status, keyed by `node`. Elements table, `aria-label="Elements"`: Element (with " (off)" when open), Current (A), Rating, Loading (%), sorted by `worstFirst`, keyed by `device`. A `null` loading shows `fmtRating`, not "no limit". The Violations view is the existing component, unchanged. The keyboard rules of the tab list apply to the feeder views too.

- [ ] **Step 4: Add the feeder scratch model and write the e2e tests**

In `e2e-up`, copy `tests/fixtures/feeder/ieee13.feeder.json` to `/tmp/e2e/`, and write `/tmp/e2e/ieee13.yaml` with `version: 1`, `dt: 0.05` and `power: {feeder: ieee13.feeder.json, vmin: 0.99, vmax: 1.0}`. These limits make sure there is a voltage violation. In `analyze.spec.ts` (add `ieee13` to the `afterEach` stop list):
- "Analyze shows the ieee13 feeder report": run ieee13, press Analyze. The views are Nodes, Elements and Violations, there is no N-1 view, the Nodes table has one row per phase node of the fixture, and the notes line shows `0.990 to 1.000 pu`.
- "A feeder violation opens its tags in the plot": in the Violations view, the first row's "plot" button makes the plot picker show that row's tags as picked.

- [ ] **Step 5: Run the web gates**

Run: `make web-check web-e2e`. Expected: all pass. Run `web-e2e` twice.

- [ ] **Step 6: Commit**

Commit `feat(studio): show the feeder report in the Analyze panel`.

### Task 5: Whole-branch check and PR

- [ ] **Step 1:** `make fmt-check lint dry deny test crap web-check web-e2e`. Expected: all pass.
- [ ] **Step 2:** `make mutate-changed BASE=origin/main TESTS="feeder studio_analyze"`. Expected: 0 survivors.
- [ ] **Step 3:** Squash the branch into one commit `feat(studio): analyze a live feeder: Range A voltage and NormAmps loading`. Put the review fixes, the Task 1 OpenDSS findings and the 8500 snapshot time in the body. Open the PR with the `open-pr` skill. Close ferrofire-nulq when it merges.

## Question for the user

OpenDSS can give a line a default rating (400 A normal, 600 A emergency) when the DSS file sets none. Task 1 Step 1 prints what the IEEE 13 and IEEE 123 files do. The plan treats a default as a rating, because the OpenDSS overload export does the same. Then the IEEE 13 trunk line can show a thermal violation. If you want defaults treated as "no rating", the exporter cannot see the difference in the element. It would need to read the DSS text, which is a change to this plan.
