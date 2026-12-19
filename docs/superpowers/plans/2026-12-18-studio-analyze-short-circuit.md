# Studio Analyze, tier 2b: IEC 60909 short circuit (3-phase and line-to-ground), implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Power tab gets a "Short circuit" button. It shows, for every bus of the grid island, the initial symmetrical short circuit current for a 3-phase fault and for a line-to-ground fault (IEC 60909 maximum, `c = 1.1`, flat 1.0 pu before the fault). Typical defaults fill the sequence data a MATPOWER case lacks. Optional keys in the model YAML replace them for the grid, each generator and each branch.

**Architecture:** A new `src/power/sc.rs` builds the positive and zero sequence bus admittance matrices of a case, factors each once with the sparse complex LU of `lu.rs` (`Csc::from_complex`, `order`, `refactor`), and solves for the diagonal of each impedance matrix. The math is a port of pandapower 3.5.6 `calc_sc(case="max")` for the elements a MATPOWER case has. `Power` keeps the YAML overrides, `Snapshot` carries them, and one new route serves the report.

**Tech Stack:** Rust (serde, axum 0.8), React 19 + TypeScript strict, vitest, Playwright, pandapower 3.5.6 for the goldens. No new crate and no new npm package.

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Users/Goals tier 2 (line 29), sub-project 5 (line 227). Bead ferrofire-18h3.10.2 (parent ferrofire-18h3.10, epic ferrofire-18h3). User decisions 2026-12-18: typical defaults plus optional YAML overrides; 3-phase and line-to-ground in this PR; IEC 60909 as pandapower `calc_sc`, checked one-to-one against it.

## Global Constraints

- No new Rust crate and no new npm package.
- Maximum case only: `C_MAX = 1.1` at every bus (pandapower gives 1.1 at every bus for `case="max"` with `lv_tol_percent=10`, low voltage included). No minimum case, no peak current `ip`, no thermal current `ith`, no fault impedance. Flat 1.0 pu before the fault.
- Element roles, the same as pandapower `from_ppc`:
  - The grid: the first in-service generator on each bus of type REF in `Snapshot.case`. The REF type there is the live slack (`Power::effective()`: the case's slack, or the bus a `bus_slack` tag write made the slack). A split does not promote a bus. A REF bus whose generators are all off has no grid. It is a Thevenin source with `s_sc_mva`, `rx`, `x0x`, `r0x0`. Its own generator data is not used.
  - A generator source: every other in-service generator. Ruling: a second generator on a bus and a generator on a PQ bus are sources too. pandapower makes them `sgen` elements, which the golden script turns off, and asserts the golden cases have none. Cost if wrong: such a case gives more current than pandapower with those sgens off.
  - A transformer: an in-service branch with `TAP` not 0 and not 1, or `SHIFT` not 0, or `BASE_KV` of its two buses not equal. Every other in-service branch is a line. The HV winding (the first letter of the vector group) is the bus with the higher `BASE_KV`, the from bus on a tie (as `from_ppc`). Ruling: pandapower makes a branch with unequal `BASE_KV`, no tap and no shift an `impedance` element, and the golden script skips such a case. So no golden covers that clause. Cost if wrong: those branches get K_T and a vector group where pandapower has neither.
  - Loads, `PD`, `QD`, `GS`, `BS`, `PG`, `QG`, line charging in the positive sequence, transformer taps (nominal ratio 1), phase shifts and transformer magnetizing in the positive sequence are not used.
- Defaults (each one a `pub const` in `sc.rs`): grid `S_SC_MVA = 10000`, `RX = 0.1`, `X0X = 1.0`, `R0X0 = 0.1`. Generator `XDSS = 0.2` pu on the machine base, `RDSS_X = 0.05` (R''d = 0.05 X''d, IEC 60909-0 for a generator of 100 MVA or more above 1 kV), `COS_PHI = 0.85`, `sn_mva` = `MBASE` when above 0, else `baseMVA`. Line `r0 = 3 r`, `x0 = 3 x`, `b0 = b` (system per unit). Transformer vector group `YNyn`, `sn_mva = baseMVA`, `MAG0 = 1.0` (100 percent), `MAG0_RX = 0`, `SI0_HV = 0.9`. Ruling: the transformer rating default is `baseMVA`, not `RATE_A`. `RATE_A` is a thermal limit, often a placeholder (committed case14 has 9900 on every branch), and K_T with 9900 MVA would cut the transformer impedance about 12 times. The golden script sets `sn_mva` by the same rule.
- Positive sequence admittance (system per unit, all values from the effective case):
  - Line: series `1 / (r + jx)`, no charging.
  - Transformer: series `1 / ((r + jx) K_T)`, ratio 1, no shift. `x_T = |x| sn / baseMVA` (per unit on the transformer rating). `K_T = 0.95 C_MAX / (1 + 0.6 x_T)`.
  - Grid shunt at its bus: `z = C_MAX / (s_sc_mva / baseMVA)`, `x = z / sqrt(rx^2 + 1)`, `r = rx x`, `y = 1 / (r + jx)`.
  - Generator shunt at its bus: `z = (rdss + j xdss) baseMVA / sn` (rdss = RDSS_X xdss unless set), `K_G = C_MAX / (1 + xdss sin(phi))`, `sin(phi) = sqrt(max(0, 1 - cos_phi^2))`, `y = 1 / (z K_G)`. Each generator has its own K_G. (pandapower applies the last K_G of a bus to the sum: the goldens have one generator source per bus, so the two agree there.)
- Zero sequence admittance:
  - Line: series `1 / (r0 + j x0)` plus `j b0 / 2` at each end.
  - Grid shunt at its bus: `x0 = x0x x`, `r0 = r0x0 x0` (x of the positive grid above), `y0 = 1 / (r0 + j x0)`. It replaces, not adds to, the generator shunt below on that bus.
  - Generator: pandapower's shunt `GEN_Y0 = 1 / (1e3 + 1e3 j)` MW, that is `(0.5e-3 - 0.5e-3 j) / baseMVA` pu, once on each bus that has a generator source and no grid. Comment it: pandapower adds it, it keeps a generator bus from floating, and the goldens need it.
  - Transformer: `z0k = (r + jx) K_T` (the same K_T as positive). By vector group:
    - `YNyn`: T model. `z1 = SI0_HV z0k`, `z2 = (1 - SI0_HV) z0k`, `z3 = j MAG0 |r + jx|` (with `MAG0_RX = 0`, no K_T). `zt = z1 z2 + z2 z3 + z1 z3`. Series `z3 / zt` between the buses, shunt `z2 / zt` at the from bus, shunt `z1 / zt` at the to bus.
    - `YNyn` with HV on the to bus: the same with from and to swapped.
    - `Dyn`: no series path. Shunt `1 / z0k` at the LV bus.
    - `YNd`: no series path. Shunt `1 / z0k` at the HV bus. Task 1 checks it against pandapower `ynd`. If pandapower differs, follow pandapower and write the formula in the doc comment.
- Faults at bus k, `Z1kk` and `Z0kk` the diagonal entries of the inverse matrices:
  - 3-phase: `ik3_pu = C_MAX / |Z1kk|`, `sk3_mva = C_MAX baseMVA / |Z1kk|`.
  - Line-to-ground: `ik1_pu = 3 C_MAX / |2 Z1kk + Z0kk|` (Z2 = Z1).
  - kA when `BASE_KV > 0`: `ik_ka = ik_pu baseMVA / (sqrt(3) BASE_KV)`. Else the kA field is `None`.
- Islands: the report covers the in-service buses reached from a grid bus over in-service branches (`ext2int` and `reachable` of `pf.rs`, starting from every REF bus with an in-service generator). The other in-service buses are listed by name in `unreached`. No REF bus with an in-service generator: `Err` "Short circuit needs a reference bus with a generator in service".
- A singular positive sequence matrix is an `Err` with plain text.
- Zero sequence, per connected group: take the graph of the reached buses with an edge for each zero sequence series path (lines, `YNyn`). A group with no shunt to ground (no grid, no `GEN_Y0`, no transformer shunt, every line `b0` 0) floats. Its buses get `None` in every line-to-ground field, and `zero_seq` is "No path to ground in the zero sequence network for: bus-7, bus-8. Set a grounded vector group, such as YNyn, on the transformer that feeds them." The rule is structural: decide it before the factorization. Factor the zero sequence matrix of the grounded groups only. pandapower keeps an open transformer as a 1e20 branch and gives a floating group a huge |Z0|: the golden script writes `null` where |Z0kk| in system per unit is above 1e9 or is NaN, so both sides agree. `zero_seq` is `None` when no group floats.
- YAML, `power.short_circuit` (balanced cases only, a feeder refuses it):
  ```yaml
  short_circuit:
    grid: {s_sc_mva: 5000, rx: 0.2, x0x: 2.0, r0x0: 0.2}
    gens:
      generator-2_bus-2: {xdss: 0.15, rdss: 0.01, sn_mva: 250, cos_phi: 0.9}
    branches:
      branch-1_4-5: {r0: 0.05, x0: 0.3, b0: 0.1}
      branch-1_4-7: {vector_group: Dyn, sn_mva: 200}
  ```
  Every field is optional, unknown fields are refused. Values must be finite: `s_sc_mva`, `xdss`, `sn_mva` above 0; `rx`, `r0x0`, `rdss`, `r0` at 0 or above; `x0x` above 0; `cos_phi` above 0 and at most 1; `r0`, `x0` not both 0. `vector_group` is one of `YNyn`, `Dyn`, `YNd`. A line refuses `vector_group` and `sn_mva`; a transformer refuses `r0`, `x0`, `b0`. An unknown device name is refused. Each error starts with `power.short_circuit:` and names the device and field.
- `assumed` in the report names what still uses a default: `grid` (true when any grid field is a default), the generator sources and the branches with any default field, by device name.
- Feeder: 422 `FEEDER_SC` = "Short circuit covers balanced cases. A feeder report has voltage and current only." No power block: 422 `NO_POWER`. The route takes no N-1 slot and ignores its body.
- JSON never carries NaN or infinity.
- UI and docs text follow Simple English: short labels, no contractions.
- Gates for every Rust task: `make fmt-check lint dry deny test crap docs`, then `make mutate-changed BASE=<task base sha> TESTS="<the task's test binaries>"` with 0 survivors. Before the first mutation run of a task, break one changed line by hand and see the narrowed test command fail. Gates for Task 3: also `make web-check web-e2e`, `web-e2e` twice.
- One test binary in the container: `make test-one T=<binary> ARGS="<name>"`.
- Branch `feat/18h3-10-2`, worktree `~/git/ferrofire-wt-18h3-10-2`. One squashed commit for the PR at the end.

## Review Focus

1. A transformer whose far side has no other path to ground (`YNd` feeding a bus that only this transformer reaches): that bus has `None` line-to-ground fields and is named in `zero_seq`, the other buses and every 3-phase number still come, and the JSON parses. Task 1 test `a_bus_with_no_zero_sequence_path_gets_no_lg_current`.
2. A case with `BASE_KV` 0 (committed case14): per unit values and MVA come, kA fields are `None`, never 0 or infinity. Task 1 test `zero_kv_gives_no_ka`.
3. A bus cut off from every grid bus: it is in `unreached`, not in the rows, and no panic. Task 1 test `a_cut_off_bus_is_unreached`.
4. A YAML override with a typo in a device name or a field on the wrong branch kind: the model refuses to load with a clear text, it does not ignore the key. Task 2 test `short_circuit_overrides_are_checked`.
5. Changing `BASE_KV` must not change the per unit currents or the MVA, only kA. Task 1 test `per_unit_does_not_depend_on_base_kv`.

---

### Task 1: The short circuit engine and its goldens

**Files:**
- Create: `src/power/sc.rs` (`pub mod sc;` in `src/power/mod.rs`)
- Modify: `src/power/pf.rs` only if an item `sc.rs` needs is still private (visibility only)
- Create: `tests/golden/gen_sc.py`; commit `tests/golden/committed/sc_case9.json`, `sc_case14.json`
- Modify: `Makefile` (`golden` and `golden-analyze-committed` run `gen_sc.py` with pandapower)
- Test: `tests/verify_sc.rs` (new binary)

**Interfaces:**
- Produces, in `sc.rs`:
  - `#[derive(Deserialize, Clone, Debug, Default, PartialEq)] #[serde(deny_unknown_fields)]` `GridSc { s_sc_mva, rx, x0x, r0x0: Option<f64> }`, `GenSc { xdss, rdss, sn_mva, cos_phi: Option<f64> }`, `BranchSc { r0, x0, b0, sn_mva: Option<f64>, vector_group: Option<Vg> }`; `enum Vg { YNyn, Dyn, YNd }` with serde names `YNyn`, `Dyn`, `YNd`.
  - `#[derive(Clone, Debug, Default, PartialEq)] pub struct Params { pub grid: GridSc, pub gens: Vec<GenSc>, pub branches: Vec<BranchSc> }` indexed by case row (`gens.len()` = generator rows, `branches.len()` = branch rows; an empty `Vec` means all defaults).
  - `pub fn short_circuit(case: &Case, p: &Params, gen_dev: &[String], branch_dev: &[String]) -> Result<ShortCircuit, String>`.
  - `#[derive(Serialize, Clone, Debug, PartialEq)]` `ScRow { bus: String /* "bus-5" */, kv: Option<f64>, ik3_pu: f64, ik3_ka: Option<f64>, sk3_mva: f64, ik1_pu: Option<f64>, ik1_ka: Option<f64>, z1: [f64; 2], z0: Option<[f64; 2]> }`, `Assumed { grid: bool, gens: Vec<String>, branches: Vec<String> }`, `ShortCircuit { rows: Vec<ScRow> /* reached buses, case order */, unreached: Vec<String>, zero_seq: Option<String>, assumed: Assumed }`. `z1`, `z0` are `[re, im]` of `Z1kk`, `Z0kk` in system per unit.
  - `pub fn is_transformer(case: &Case, row: usize) -> bool` (used by Task 2 to check overrides).
- `gen_sc.py pandapower <dir> <case>...`: reuse `gen_pandapower.py` the way `gen_analyze.py` does (its `from_ppc` route, `baseKV = 100` when all are 0 or less). Set the defaults above on the net (grid on the `ext_grid`; generators `vn_kv` = bus `vn_kv`, `sn_mva`, `xdss_pu`, `rdss_ohm = RDSS_X xdss vn^2 / sn`, `cos_phi`; lines `r0/x0/c0` from 3r, 3x, c; transformers `sn_mva = baseMVA` with `vk_percent` and `vkr_percent` recomputed for that rating, `vk0 = vk`, `vkr0 = vkr`, `mag0_percent = 100`, `mag0_rx = 0`, `si0_hv_partial = 0.9`). Set every `sgen` out of service. Assert there is no `impedance` element, one generator per REF bus, no generator on a PQ bus and at most one generator source per bus: a case that fails an assert is skipped with a printed line. Run `calc_sc(case="max", fault="3ph")` and `fault="1ph"` for four variants: `default`; `dyn` (every transformer `Dyn`); `ynd` (every transformer `YNd`); `custom` (grid 5000, 0.2, 2.0, 0.2; the generator source on the lowest bus number: xdss 0.15, rdss 0.01 pu, sn 250, cos 0.9; the first line in case order: r0 0.05, x0 0.3, b0 0.1; the first transformer in case order, if the case has one: `Dyn`, sn 200). case9 has no transformer under the rule above, so its `default`, `dyn` and `ynd` variants are equal. The committed transformer coverage is the three case14 transformers; the generated cases add more. Write `<dir>/sc_<case>.json` = `{case, tools.pandapower, variants: {name: {buses: [bus numbers], ik3_pu, ik1_pu, z1: [[re, im]], z0: [[re, im]]}}}`, converted from kA and ohm with the bus `vn_kv` and `baseMVA`. A NaN or infinite value is `null`. Docstring in the style of `gen_ptdf.py`.

- [ ] **Step 1: Write the failing tests in `tests/verify_sc.rs`.** Cases and loading as `tests/verify_ptdf.rs` (`CASES` = case9, case14 and the generated cases `gen_sc.py` accepts, at least two of case30, case57, case118, case300; `COMMITTED` = case9, case14; a missing golden fails). The test builds `Params` for each variant the way the script does. Gates measured on all cases, then 10x, floor 1e-9 relative, each with a `// measured` comment.
  - `sc_matches_pandapower`: every case, every variant, every bus: `ik3_pu`, `ik1_pu`, `z1`, `z0` (a `null` is `None` and the other way round).
  - `per_unit_does_not_depend_on_base_kv`: case9 with every `BASE_KV` set to 230: `ik3_pu`, `sk3_mva`, `ik1_pu` equal the 345 kV run within 1e-12 relative; `ik3_ka` equals `ik3_pu * 100 / (sqrt(3) * 230)`.
  - `zero_kv_gives_no_ka`: committed case14 (`BASE_KV` 0): every `kv`, `ik3_ka`, `ik1_ka` is `None`, every `ik3_pu` is finite and above 0.
  - `a_cut_off_bus_is_unreached`: case9 with branches 4-5 and 5-6 out of service: `unreached == ["bus-5"]`, no row for bus 5, the other 8 rows finite.
  - `a_bus_with_no_zero_sequence_path_gets_no_lg_current`: a 2-bus `Case` built in the test: bus 1 REF with one generator, bus 2 PQ, both 100 kV, one branch 1-2 with `TAP` 1.05; override `vector_group: YNd`. Bus 2 `ik1_pu` is `None`, bus 1 `ik1_pu` is finite, `zero_seq` names `bus-2`, `ik3_pu` is finite for both buses. With `Dyn` instead, `zero_seq` is `None` and both buses have a finite `ik1_pu`. With bus 1 at 50 kV and bus 2 at 100 kV and `YNd`, the HV winding is bus 2: bus 2 is grounded and finite.
  - `no_grid_is_an_error`: case9 with the bus 1 generator off: `Err` "Short circuit needs a reference bus with a generator in service".
  - `assumed_names_what_uses_defaults`: case14 with the `custom` overrides: `assumed.grid` is false, the overridden generator and branches are not listed, every other generator source and branch is.
- [ ] **Step 2: Run them, see them fail:** compile error (no `sc` module).
- [ ] **Step 3: Implement** `sc.rs`, `gen_sc.py`, the Makefile lines. Run `make golden` and `make golden-analyze-committed`, commit the two committed goldens. Mark the dense-free choice: one sparse factorization and one solve per bus; a `ponytail:` comment names the cost (n solves of a 2n real system) and the upgrade path (selected inversion) for large cases.
- [ ] **Step 4: Run `verify_sc`, `verify_power`, `verify_ptdf`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="verify_sc"`), commit** `feat(power): IEC 60909 short circuit, checked against pandapower`.

### Task 2: YAML overrides, the route and the docs

**Files:**
- Modify: `src/model.rs` (`PowerDef.short_circuit: Option<ScDef>`; feeder refuses it; `power_balanced` hands it to `Power`)
- Modify: `src/power/mod.rs` (`Power` keeps `sc: sc::Params`; `pub fn set_short_circuit(&mut self, grid, gens: &[(String, GenSc)], branches: &[(String, BranchSc)]) -> Result<(), String>`; `Snapshot.sc: sc::Params`)
- Modify: `src/studio/http.rs` (route `POST /api/diagrams/{name}/analyze/short_circuit`; `dc_reply` takes the feeder text as a parameter)
- Modify: `docs/studio.md` (route row, a "Short circuit" section with the YAML block, the defaults table and the limits), `docs/verification.md` (a row for IEC 60909 short circuit against pandapower `calc_sc`), the spec (one sentence under sub-project 5: tier 2b is IEC 60909 maximum, 3-phase and line-to-ground, defaults plus YAML)
- Test: `tests/analyze_power.rs` (YAML), `tests/studio_analyze.rs` (route)

**Interfaces:**
- Consumes: `sc::short_circuit`, `sc::Params`, `GridSc`, `GenSc`, `BranchSc`, `sc::is_transformer`.
- Produces: `pub const FEEDER_SC: &str` in `sc.rs`; the route returns `ShortCircuit` as JSON.
- `ScDef` in `model.rs`: `grid: Option<GridSc>`, `gens: Ordered<GenSc>`, `branches: Ordered<BranchSc>`, `deny_unknown_fields`. Value checks and the line or transformer checks happen in `set_short_circuit`, with the texts in Global Constraints.

- [ ] **Step 1: Write the failing tests.**
  - `analyze_power.rs` `short_circuit_overrides_are_checked`: an unknown generator name, `vector_group` on a line, `r0` on a transformer, `cos_phi: 1.5`, `s_sc_mva: 0`, and an unknown field each refuse to load; each error starts with `power.short_circuit:` and names the device or field. A valid block loads.
  - `analyze_power.rs` `a_feeder_refuses_short_circuit`: a feeder model with `short_circuit` gives `power.short_circuit does not apply to a feeder`.
  - `studio_analyze.rs` `short_circuit_reports_every_bus`: the ieee9 template run: 200, 9 rows, every `ik3_ka` and `ik1_ka` finite and above 0, `assumed.grid` true.
  - `studio_analyze.rs` `short_circuit_uses_the_yaml`: the same model with `grid: {s_sc_mva: 1000}`: the bus 1 `ik3_pu` is lower than the default run, `assumed.grid` true (other grid fields default).
  - `studio_analyze.rs` `short_circuit_refuses_a_feeder`: the feeder template gives 422 `FEEDER_SC`.
- [ ] **Step 2: Run them, see them fail.**
- [ ] **Step 3: Implement** the model key, `set_short_circuit`, `Snapshot.sc`, the route and the docs.
- [ ] **Step 4: Run `analyze_power`, `studio_analyze`, `verify_sc`:** pass.
- [ ] **Step 5: Gates, mutation (`TESTS="analyze_power studio_analyze verify_sc"`), commit** `feat(studio): short circuit route and YAML overrides`.

### Task 3: Short circuit in the Power tab

**Files:**
- Modify: `studio/web/src/AnalyzePanel.tsx` (a "Short circuit" button next to "Fast DC screen"), `studio/web/src/api.ts` (`shortCircuit(name)` and its types)
- Create: `studio/web/src/ShortCircuit.tsx`
- Test: `studio/web/src/ShortCircuit.test.tsx` (vitest), `studio/web/e2e/analyze.spec.ts` (Playwright)

**Interfaces:**
- Consumes: the route and `ShortCircuit` JSON of Task 2.

- [ ] **Step 1: Write the failing tests.**
  - vitest `ShortCircuit.test.tsx`: a table with columns "Bus", "kV", "3-phase kA", "3-phase MVA", "Line to ground kA". When `kv` is null the kA columns show the per unit value with " pu". A null line-to-ground value shows "-". When `zero_seq` is set it shows above the table. When `assumed` is not empty a line says "Typical values used for:" and lists "grid" and the counts, such as "3 generators, 9 branches". `unreached` shows as "Not connected to the grid: bus-5".
  - Playwright `analyze.spec.ts` `short circuit shows every bus`: start the ieee9 template, open Power, press "Short circuit", see 9 rows and the "Typical values used for" line.
- [ ] **Step 2: Run them, see them fail.**
- [ ] **Step 3: Implement.** The panel clears the short circuit table on a new base Analyze, as it does the DC screen.
- [ ] **Step 4: Run `make web-check web-e2e`:** pass, `web-e2e` twice.
- [ ] **Step 5: Gates, commit** `feat(studio): short circuit table in the Power tab`.

### Task 4: Whole-branch check and PR

- [ ] **Step 1:** `make fmt-check lint dry deny test crap docs web-check web-e2e`, then `make mutate-changed BASE=origin/main TESTS="verify_sc analyze_power studio_analyze"`: all pass, 0 survivors.
- [ ] **Step 2:** Squash to one commit `feat(studio): IEC 60909 short circuit in the Power tab`, push, open the PR with the `open-pr` skill. Related: bead ferrofire-18h3.10.2, tiers 2c and 2d (ferrofire-18h3.10.3, ferrofire-18h3.10.4). Notes: maximum case only; defaults are typical values; the RATE_A ruling; the pandapower quirks the port does not copy (last K_G of a bus).
