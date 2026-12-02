# Studio Blocks and UX Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ferrofire gets generic `sensor`, `actuator` and `belt` blocks in a new `industrial` group, each with a named writable `<id>.fault` tag, and Studio gets a filterable plot tag picker, a visible ladder entry, a block right-click menu and double-click to a block's parameters.

**Architecture:** Three small additive engine features carry the blocks: a seeded `gauss(seed, n)` expression function, a `modes:` list on model input tags, and a `lines:` transport-line state (a ring of start distances keyed to a never-decreasing coordinate state). The blocks lower to existing states (`ode`, `follow`) plus those features in a new `src/model/diagram/industrial.rs`. Studio changes are plain React copied from existing patterns (`ArrangeMenu`, the inspector, `PlotChart`); no new dependency.

**Tech Stack:** Rust (`src/expr.rs`, `src/model.rs`, `src/model/line.rs`, `src/model/diagram/`, `src/studio/actions.rs`), TypeScript/React/React Flow (`studio/web`, vitest, Playwright).

**Spec:** `docs/superpowers/specs/2026-12-01-studio-blocks-ux-design.md` (section 0, the user's four answers, is binding over anything else in it). Epic bead `ferrofire-ya3i`; task beads are `ferrofire-ya3i.<n>` for Task n. Worktree `ferrofire-wt-blocks`, branch `studio-blocks`, base commit `dac4bcd6`.

## Global Constraints

- Rust runs only in the `ff-rust` container through the Makefile (`make check`, `make test`, `make lint`; a single test binary via a wrapper script that execs the Makefile's `IN` command). Never `make image`, never touch `docker/Dockerfile`, never rebuild or retag `ff-rust:22.04` or `ff-physics:22.04`. A transient `error[E0463]`, linker signal 9 or timing flake is rerun once and noted, never worked around in code.
- Web: `cd studio/web && npm ci` once, then `make web-check` (tsc + vitest + licence check) and `make web-e2e` (Playwright, Chrome).
- Published bytes (tags, order, values) of every existing model and template are unchanged. Every engine addition is a new name (a function, two optional YAML keys) and does nothing when absent. `quadruple-tank`, `tank-start-stop` and every lesson check value stay as they are.
- Every existing test stays green and no bound is loosened: no wider tolerance, no raised Tab budget (stays 14, `studio/web/e2e/a11y.spec.ts:49`), no disabled axe rule.
- No new dependency, Rust or npm. The PRNG is integer arithmetic in the function body.
- `REGISTRY` length 47 -> 50 (`src/model/diagram/mod.rs:252`, pin `tests/ibr.rs:46`); `FUNCS` 13 -> 14 (`src/expr.rs:44`); new group `industrial`, palette position after `water`.
- Fault tags: `<id>.fault`, analog input tag, default 0, `min 0`, `max len-1`, wire value = index of the mode name, declared in every compile mode, read as `floor(tag + 0.5)`. Modes: sensor `ok stuck fail_high fail_low drift`; actuator `ok stuck fail_min fail_max`; belt `ok jam`.
- `modes` load rules: 2 to 16 names, each `[a-z][a-z0-9_]*`, no duplicates, analog non-bool inputs only, `max == len-1` when given (set when absent).
- `gauss` is SplitMix64 counter-based plus a 12-term Irwin-Hall sum minus 6.0 (bounded at 6 sigma, integer ops and exact IEEE `+`/`-` only, so bit-identical across platforms). Cite the source read for the SplitMix64 constants and for Irwin-Hall; the spec's recollection of them is unverified until a source is read.
- Docs say plainly: jitter is repeatable, not statistical; `gauss` is an approximation bounded at 6 sigma; the belt moves discrete items and an item leaves up to one step late.
- Tag selection and plot filter state are not persisted. No saved views, nested menus, edge or pane menus, all-blocks parameter list, belt layout, Modbus mapping for the new blocks.
- Numbers from a standard or paper are cited; anything not from a source read is marked `unverified`. No hardware connections. No claude.ai links in any file, commit or PR text.
- Mutation: per changed `src/` Rust file, `<wrapper> mutator --lines <new-side lines from git diff -U0 dac4bcd6 -- <file>> <file>`, 0 survivors, `.mutate.lock` written before and removed after; `--test-command` may narrow the run.
- Commits: explicit paths only (never `git add -A`, never `target*/` or `dist/`), conventional subject, plain-English body with numbers, hooks passing (never `--no-verify`), ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Never push. Beads are claimed by the implementer and closed by the orchestrator.
- TDD: each behaviour change starts with a failing test that is seen failing.

## Review Focus

Failure modes the spec implies that no headline test covers, most likely first. Each has its pinning test in the owning task.

1. A client writes a fault value that is fractional (2.4), negative, equal to `len`, or NaN: it must be refused when out of range and act as the nearest mode when fractional, never pick a wrong mode silently (Tasks 2 and 4).
2. A belt with `feed` held high, a feed that rises at t = 0, `run` negative or above 1, or `run` 0 with items on it: one item per rising edge, `run` clamped to 0..1, items stay put when stopped (Task 6).
3. `gauss` given NaN, infinity or huge arguments, or a sensor run past 10^6 steps: finite value in `[-6, 6]`, same sample index on every RK4 stage (Task 1 and Task 4).
4. Plot filter with no match, with regex characters in the query (`gen(1`, `.`), and with a model of several thousand tags: empty list with "0 of m", no exception, no per-keystroke lag (Task 8).
5. Duplicate of a block whose id ends in a number (`sensor1`, `s9`) or when the fresh id is taken, and a context menu opened at the right or bottom edge of the viewport: unique id, menu fully on screen (Task 10).

## File Structure

| File | Responsibility |
|---|---|
| `src/expr.rs` | `gauss` entry in `FUNCS` and its pure helper |
| `src/model.rs` | `InputDef.modes`, `Model::input_modes`, `lines:` declare/compile/step hooks |
| `src/model/line.rs` (new) | transport-line state, `step`, unit tests |
| `src/model/diagram/industrial.rs` (new) | `is_industrial`, `check`, `lower` for `sensor`, `actuator`, `belt`; fault-tag declaration helper |
| `src/model/diagram/mod.rs`, `signal.rs` | registry entries, group doc, dispatch before the `is_signal()` catch-all, `positive()` reuse |
| `src/studio/actions.rs` | `TagInfo.modes` |
| `studio/web/src/{api,graph,Palette,Inspector,LivePanel,RunPanel,BlockNode,PlotChart,Canvas,App}.tsx/.ts`, `theme.css` | Studio UI |
| `studio/web/src/BlockMenu.tsx` (new) | context menu |
| `docs/examples/industrial-line.yaml` (new) | example fixture, not a template |
| `docs/{studio,model-format,verification,studio-guide}.md`, `mkdocs.yml` | docs, folded into the task that changes the behaviour |

---

### Task 1: `gauss(seed, n)` expression function (bead ferrofire-ya3i.1)

**Files:**
- Modify: `src/expr.rs` (`FUNCS` at `:44`, module comment `:6-7`)
- Test: `tests/expr.rs` if present, else the module's unit tests in `src/expr.rs`
- Modify: `docs/verification.md:361` and every other copy of the function list (`grep -rn "floor sin cos" docs/`)

**Interfaces:**
- Consumes: `Func = fn(&[f64; 3]) -> f64` (`src/expr.rs:13`), `FUNCS` searched by name (`:352`).
- Produces: expression function `gauss(seed, n)` arity 2; `fn gauss(seed: f64, n: f64) -> f64` (private) in `src/expr.rs`. Value is a pure function of the floored integers, in `[-6, 6]`. Later tasks (Task 4) write it in sensor lowering.

- [ ] **Step 1: Write failing tests**: `gauss_is_pure_and_floors` (same `(seed, n)` twice and in reverse order give equal `to_bits`; `gauss(1.9, 2.7) == gauss(1, 2)`), `gauss_nan_and_huge_are_finite_in_range` (NaN, +-inf, 1e300, -1e300 give `|z| <= 6`), `gauss_arity_error` (`gauss(1)` error message names arity), `funcs_count_is_14`, `gauss_statistics_seed0` (n = 0..200_000: mean in [-0.01, 0.01], variance in [0.985, 1.015], skew within 0.02, excess kurtosis in [-0.14, -0.06], 1/2/3-sigma fractions within 0.005 of 0.6827/0.9545/0.9973, lag-1 autocorrelation |r| < 0.01, seed 0 vs seed 1 correlation |r| < 0.01, max |z| <= 6; state the observed values in the commit body, tighten but never loosen), and `gauss_pinned_bits` for `gauss(0, 0..8)`, `gauss(1, 0..8)`, `gauss(12345, 99)` as `to_bits` hex.
- [ ] **Step 2: Generate the pinned vector** from an independent ten-line Python script (integers masked to 64 bits, float sum in index order); keep the script and its output in the commit body only. Before writing it, read a SplitMix64 source and an Irwin-Hall description; cite both in the code comment.
- [ ] **Step 3: Run tests, see them fail** with the Task 1 wrapper command `<wrapper> cargo test --lib expr` (or `--test expr`). Expected: FAIL, unknown function `gauss`.
- [ ] **Step 4: Implement** `gauss` in `src/expr.rs` exactly as spec 4.2: `state0 = mix(mix(seed_u64) ^ n_u64)`, twelve `mix(state += 0x9E3779B97F4A7C15)` outputs, `u = (x >> 11) as f64 * 2^-53`, `z = sum - 6.0`; `x.floor() as i64 as u64` for both arguments. Bump the array to 14.
- [ ] **Step 5: Docs**: add `gauss` to the function lists; one sentence on determinism and the 6 sigma bound. Run `make test` for `expr` and the docs-lists check if any (`make check`). Expected: PASS.
- [ ] **Step 6: Mutation** on the changed lines of `src/expr.rs`; 0 survivors.
- [ ] **Step 7: Commit** `feat(expr): seeded gauss(seed, n) function` with the paths changed.

---

### Task 2: `modes:` on model input tags (bead ferrofire-ya3i.2)

**Files:**
- Modify: `src/model.rs` (`InputDef` `:124-134`, `write_spec` `:1270`, input loading and duplicate-tag check)
- Modify: `src/studio/actions.rs` (`TagInfo` `:355`, tags endpoint `:372-399`)
- Modify: `studio/web/src/api.ts` (`TagInfo` gains `modes?: string[] | null`)
- Test: `tests/line.rs` (new; Task 3 adds the lines cases to the same file), `tests/studio_actions.rs`
- Modify: `docs/model-format.md` (`modes:` under inputs)

**Interfaces:**
- Consumes: nothing new.
- Produces: `InputDef.modes: Option<Vec<String>>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`); `Model::input_modes(&self, tag: &str) -> Option<&[String]>`; `TagInfo.modes: Option<Vec<String>>`; the load rules of the Global Constraints, each a load error with a hint. Task 4 to 6 build `InputDef`s with `modes: Some(..)`.

- [ ] **Step 1: Write failing tests**: in `tests/line.rs`, `modes_load_rules` (one case per rule: 1 name, 17 names, name `Ok`, name `1a`, duplicate, `modes` on a bool input; each expects an error containing a hint), `modes_set_range` (`max` absent becomes `len-1`, `max` mismatched is an error), `modes_write_range` (`write_spec` gives min 0 max len-1; a write of `len` is refused, `len-1` accepted, 2.4 accepted and reads back as 2.4, NaN and -1 refused); in `tests/studio_actions.rs`, `tags_report_modes` (a tag with modes lists them, every existing tag has `modes: null`); an existing-file test that a model without `modes` serialises without the key.
- [ ] **Step 2: Run, see fail**: `<wrapper> cargo test --test line --test studio_actions`. Expected: FAIL, unknown field or missing `modes`.
- [ ] **Step 3: Implement** the field, the load validation, `input_modes`, `TagInfo.modes` and the TS type. The duplicate-tag error already exists; add a test that a user `input` block named `s1.fault` against a block-declared tag fails with a message naming both (the block half lands in Task 4; here pin it with a hand-written `inputs:` duplicate).
- [ ] **Step 4: Run tests, expect PASS**; `make check`; `make web-check` (the TS type only).
- [ ] **Step 5: Mutation** on changed lines of `src/model.rs` and `src/studio/actions.rs`; 0 survivors.
- [ ] **Step 6: Commit** `feat(model): named modes on input tags`.

---

### Task 3: `lines:` transport-line primitive (bead ferrofire-ya3i.3)

**Files:**
- Create: `src/model/line.rs`
- Modify: `src/model.rs` (`declare_bodies` `:690` and `compile_bodies` `:890` are the pattern; `Model::step` `:1393`; `mod line;`)
- Test: `tests/line.rs` (YAML models), unit tests in `src/model/line.rs`
- Modify: `docs/model-format.md` (`lines:` section), `docs/verification.md` (rows beside `:132,:197,:366`)

**Interfaces:**
- Consumes: slot table and state kinds as `Body` uses them; the unchanged-bytes baseline stored at `dac4bcd6`.
- Produces: YAML section `lines:` (ordered map) with `coord`, `length`, `put`, `capacity` (1..=4096, default 64), `pitch` (default `length/capacity`), `window` (default `pitch`); published slots `<line>.in|out|on|eye|exit|blocked|rejected`; `pub struct Line` with `fn step_entry(&mut self, put: f64, coord: f64)` and `fn step_exit(&mut self, coord: f64)` (names are the implementer's; the behaviour is the spec 5.1 step list steps 1 to 5, in that order, with the ring allocated once at load). Task 6 lowers the belt to one line.

- [ ] **Step 1: Write failing tests** in `tests/line.rs`: `exit_time_constant_speed` (one item, exit within one step of `t0 + length/v`, never early), `exit_time_ramp` (speed follow ramp, exit at `sqrt(2 L a / vmax)` or `a/2 + L/vmax` as the spec 5.4 formula, within one step), `stop_delays_exit_by_stop_time` (stop of S s delays by S within one step), `speed_doubling_halves_remaining_time`, `fifo_matches_oracle` (seeded random put pattern and speed profile, a plain `Vec` of start distances recomputed each step; `in out on eye exit` equal on every step, `in - out == on`, never more than `capacity`), `no_alloc_after_load` (`capacity` 4096, ring capacity unchanged after 10^5 steps), `full_line_blocks_and_counts_rejected`, `pitch_refuses_close_put`, `falling_or_nan_coord_changes_nothing`, `bit_identical_runs`, `no_lines_section_same_slots_and_100_steps` (an existing model's slot count and first 100 steps equal a stored run made at `dac4bcd6`), and one `load_error_*` per rule of spec 5.1 (`length <= 0`, `capacity` 0 or 4097, `coord` not a state, `pitch <= 0`, unknown key) with its hint.
- [ ] **Step 2: Run, see fail**: `<wrapper> cargo test --test line`. Expected: FAIL, unknown section `lines`.
- [ ] **Step 3: Implement** `Line` and its declare/compile/step wiring: entry reads (put level, coord) at instant t before the ODE advance, exit reads coord after the commits and before `self.time += dt`, as spec 5.1. Serde `deny_unknown_fields` like the sibling sections.
- [ ] **Step 4: Run, expect PASS**; `make check`; `make test` (all existing tests green).
- [ ] **Step 5: Docs**: `lines:` reference with the slot list and the "up to one step late" statement.
- [ ] **Step 6: Mutation** on changed lines of `src/model.rs` and `src/model/line.rs`; 0 survivors.
- [ ] **Step 7: Commit** `feat(model): lines transport primitive for discrete items`.

---

### Task 4: `industrial` group and `sensor` block (bead ferrofire-ya3i.4)

**Files:**
- Create: `src/model/diagram/industrial.rs`
- Modify: `src/model/diagram/mod.rs` (`REGISTRY` `:252`, group doc `:121-125`, dispatch `:680-740` and `:1134-1182`, `is_signal()` catch-all), `src/model/diagram/signal.rs` (`positive()` `:69-77` extended for `drift_rate`)
- Modify: `studio/web/src/graph.ts` (`GROUPS` `:164`), `studio/web/src/Palette.tsx` (`ORDER` `:8`), `studio/web/e2e/palette.spec.ts:20-25`
- Modify pins: `tests/ibr.rs:46` (47 -> 50 lands with Task 6; this task moves it to 48 and the allow-list test `tests/diagram.rs:1087-1102` gains `industrial`)
- Test: `tests/industrial.rs` (new), `tests/diagram.rs`, `tests/studio_http.rs`, `tests/studio_actions.rs`
- Modify: `docs/studio.md` (group list `:52`, new `## Industrial blocks` table in the Water table style `:546-567`, Faults paragraph)

**Interfaces:**
- Consumes: `InputDef.modes` (Task 2); `gauss` (Task 1); `follow`, `ode` lowering helpers (`signal.rs:225-262`); the plc force-tag push pattern (`ladder.rs:906-921`).
- Produces: `industrial::{is_industrial, check, lower}` hooks claiming `sensor`, `actuator`, `belt` ahead of `is_signal()`; `fn declare_fault_tag(doc: &mut Doc, id: &str, modes: &[&str])` (pushes the `InputDef` of the Global Constraints in every compile mode; Tasks 5 and 6 reuse it); the `sensor` registry entry (ports `in`, `out`, `ok`; params per spec 5.2) and its lowering per spec 5.2 steps 1 to 8 in that fixed order.

- [ ] **Step 1: Write failing tests** in `tests/industrial.rs` (harness `tests/diagram.rs:301-320`): `sensor_scale` (in 4, gain 2, offset 1 gives 9), `sensor_lag_632` (like `tests/diagram.rs:322`), `sensor_quantise` (step 0.5: 1.26 -> 1.5, 1.24 -> 1.0), `sensor_clamp`, `sensor_jitter_formula_and_seed` (amplitude 0.1 equals `0.05 * (sin(7.3 t) + sin(11.9 t))` at a chosen step; same seed bit-identical, other seed different), `sensor_gaussian_equals_gauss_of_step` (`amplitude * gauss(seed, k)` at step k, and again at k = 10^6 which pins the `1e-3` guard; two runs identical), `sensor_noise_none_has_no_clk_state`, one test per fault mode by index (`stuck` holds and releases, `fail_high` gives max, `fail_low` gives min, `drift` moves at `drift_rate` and snaps to 0 on `ok`), `sensor_ok_output`, `sensor_fault_write_5_refused_fractional_acts_nearest` (Review Focus 1), `sensor_validation` (missing `min`, `min >= max`, `t = 0`, `step = -1`, `noise` misspelt with did-you-mean hint, `amplitude` with `noise none`, unwired `in`, `input` block tagged `<id>.fault` names both), `registry_has_industrial_sensor`, `existing_models_unchanged` (`quadruple-tank` and `tank-start-stop` tags and a stored 100-step run at `dac4bcd6`), `blocks_api_lists_sensor_in_industrial` and `tags_api_lists_fault_writable_with_modes` (`tests/studio_http.rs`, `tests/studio_actions.rs`; `tests/studio_actions.rs:344-358` still passes).
- [ ] **Step 2: Run, see fail**: `<wrapper> cargo test --test industrial`. Expected: FAIL, unknown block type `sensor`.
- [ ] **Step 3: Implement** the group, the dispatch, `declare_fault_tag`, the `sensor` entry and lowering. `noise` is a `Text` param checked in `check`; `drift_rate` default `(max - min) / 100`; `init` default `min`. Follow spec 5.2's rule that `hold`, `d` always exist, `x` only with `t`, `clk` only with noise.
- [ ] **Step 4: Studio wiring**: `industrial` colour in `GROUPS`, `ORDER` after `water`, update `e2e/palette.spec.ts` order; confirm a hashed-colour fallback is not used.
- [ ] **Step 5: Front ends**: read how `src/bennu.rs` and the field-device front ends enumerate input tags; state in `docs/studio.md` whether `<id>.fault` is served over Modbus and DNP3 as is (mark `unverified` if not proven by a test). If they list only published outputs and the fix is over a few lines, leave bead `ferrofire-s1co` open with the finding in its notes.
- [ ] **Step 6: Run** `make check`, `make test`, `make web-check`, then `make web-e2e` for `palette.spec.ts`. Expected: PASS.
- [ ] **Step 7: Docs** as listed; state jitter is repeatable not statistical and gauss is an approximation.
- [ ] **Step 8: Mutation** on changed lines of `industrial.rs`, `mod.rs`, `signal.rs`; 0 survivors.
- [ ] **Step 9: Commit** `feat(diagram): industrial group and sensor block`.

---

### Task 5: `actuator` block (bead ferrofire-ya3i.5)

**Files:**
- Modify: `src/model/diagram/industrial.rs`, `src/model/diagram/mod.rs` (registry entry), `tests/ibr.rs:46` (48 -> 49)
- Test: `tests/industrial.rs`
- Modify: `docs/studio.md` (Industrial table row)

**Interfaces:**
- Consumes: `declare_fault_tag` (Task 4), `follow` helper; the valve's `powered` convention (`fluid.rs:318-323`) and `stroke_s` (`fluid.rs:363-378`).
- Produces: `actuator` registry entry (ports `cmd`, `powered`, `position`, `error`, `at_limit`, `ok`; params `min`, `max`, `stroke_s`, `deadband`, `init`) and lowering per spec 5.3, fault modes `ok stuck fail_min fail_max`.

- [ ] **Step 1: Write failing tests** in `tests/industrial.rs`: `actuator_slew` (stroke_s 10, cmd 1: 0.4 at t = 4, 1 by t = 10), `actuator_scaled_span` (min 2, max 8), `actuator_clamp_and_at_limit`, `actuator_deadband`, `actuator_powered_low_halts_midtravel`, `actuator_stuck_freezes_and_releases`, `actuator_fail_min_and_fail_max_drive_to_ends_and_release`, `actuator_error_each_step`, `actuator_validation` (`stroke_s <= 0`, `min >= max`, unwired `cmd`), `actuator_fault_tag_range`.
- [ ] **Step 2: Run, see fail**: `<wrapper> cargo test --test industrial actuator`. Expected: FAIL, unknown block.
- [ ] **Step 3: Implement** the entry and lowering from spec 5.3 (`tgt`, `rate` formulas as written there; the `powered` factor only when wired).
- [ ] **Step 4: Run** `make check`, `make test`. Expected: PASS.
- [ ] **Step 5: Mutation** on changed lines; 0 survivors. **Step 6: Commit** `feat(diagram): actuator block`.

---

### Task 6: `belt` block and the example diagram (bead ferrofire-ya3i.6)

**Files:**
- Modify: `src/model/diagram/industrial.rs`, `src/model/diagram/mod.rs`, `tests/ibr.rs:46` (49 -> 50)
- Create: `docs/examples/industrial-line.yaml`
- Test: `tests/industrial.rs`
- Modify: `docs/studio.md` (belt row, closed forms), `docs/model-format.md` if it lists block types, `docs/studio-guide.md` (a short "field devices and faults" section), `mkdocs.yml` only if a new page is added (none planned)

**Interfaces:**
- Consumes: `lines:` (Task 3), `declare_fault_tag` (Task 4), `follow`/`ode` helpers.
- Produces: `belt` registry entry (ports `run`, `feed`, `speed`, `travel`, `eye`, `exit`, `count_in`, `count_out`, `on_belt`, `blocked`, `jammed`; params `length`, `max_speed`, `accel_s`, `max_items`, `pitch`, `eye_window`) lowering to `<id>.speed` follow, `<id>.travel` ode (`travel' = speed`), and line `<id>.q`; fault modes `ok jam`; fixture `docs/examples/industrial-line.yaml` (input, sensor, pid, actuator, belt with photo-eye feeding a counter).

- [ ] **Step 1: Write failing tests** in `tests/industrial.rs`: `belt_speed_and_travel_closed_form` (max_speed 2, accel_s 2: speed 1 at t = 1, `travel = vmax/(2 a) t^2` up to a), `belt_item_exit_time` (length 10, max_speed 2: leaves at t = 6 within one step), `belt_two_puts_one_pitch_apart_leave_pitch_over_speed_apart`, `belt_stop_and_restart`, `belt_jam_stops_speed_and_travel_sets_jammed_keeps_on_belt_and_resumes_in_order`, `belt_eye_high_only_while_lead_item_in_window`, `belt_blocked_on_full`, `belt_counter_identity` (`count_in - count_out == on_belt` every step), `belt_feed_held_high_is_one_item` and `belt_run_clamped_0_to_1` (Review Focus 2), `belt_validation` (`length <= 0`, `max_speed <= 0`, `max_items` 0, 5000, 2.5), `registry_len_is_50`, `example_diagram_validates_and_runs` (`docs/examples/industrial-line.yaml` loads, steps 1000 steps, photo-eye counter equals items fed minus on belt).
- [ ] **Step 2: Run, see fail**: `<wrapper> cargo test --test industrial belt`. Expected: FAIL, unknown block.
- [ ] **Step 3: Implement** the entry and lowering per spec 5.4; `max_items`, `pitch`, `eye_window` map to `capacity`, `pitch`, `window`; `run` clamped with `clamp(run, 0, 1)`; unwired `feed` lowers to `put: 0`.
- [ ] **Step 4: Run** `make check`, `make test`, `make lint`. Expected: PASS.
- [ ] **Step 5: Docs** as listed, with the "an item leaves up to one step late" statement.
- [ ] **Step 6: Mutation** on changed lines of `industrial.rs`, `mod.rs`; 0 survivors. **Step 7: Commit** `feat(diagram): belt block with discrete items`.

---

### Task 7: Studio fault tag UI (bead ferrofire-ya3i.7)

**Files:**
- Modify: `studio/web/src/Inspector.tsx` (read-only "Fault tag" row near `:86-143`), `studio/web/src/LivePanel.tsx` (control `:47-80`), `studio/web/src/RunPanel.tsx:77`, `studio/web/src/BlockNode.tsx` (badge in the issue/label slot, `:9-79`), `studio/web/src/theme.css`, `studio/web/src/api.ts`
- Test: `studio/web/src/ui.test.ts` (or a new `FaultTag.test.ts`), `studio/web/e2e/live-writes.spec.ts`, `studio/web/e2e/views.mjs` (live panel with a mode select, for axe)
- Modify: `docs/studio.md` (Faults paragraph: the select and the badge)

**Interfaces:**
- Consumes: `TagInfo.modes` (Task 2) in the TS type; the `industrial` blocks (Tasks 4-6).
- Produces: `modeName(tag: TagInfo, value: number): string | undefined` (pure, in `graph.ts` or `live.ts`) used by the badge and the select; the live control for a tag with `modes` is a `<select>` of names writing the index through the existing writer; tags without `modes` keep the numeric control.

- [ ] **Step 1: Write failing vitest cases**: `modeName` for values 0, 1, 2.4 (nearest), out of range (undefined); badge shown iff the node's fault tag value is not 0; select options equal the mode names in order; selecting one calls the existing write function with the index.
- [ ] **Step 2: Run, see fail**: `make web-check` (vitest). Expected: FAIL.
- [ ] **Step 3: Implement** the row, select and badge; add a `views.mjs` view of the live panel with a mode select.
- [ ] **Step 4: Run** `make web-check`; `make web-e2e` (`live-writes.spec.ts`, `a11y.spec.ts`, `inspector.spec.ts`). Expected: PASS, axe clean with no rule disabled.
- [ ] **Step 5: Commit** `feat(studio): named fault modes in inspector, live panel and node badge`.

---

### Task 8: Plot tag filter, `PlotTagPicker` (bead ferrofire-ya3i.8)

**Files:**
- Modify: `studio/web/src/PlotChart.tsx` (`TagPicker` at `:60`, rename to `PlotTagPicker`; `defaultTags` `:57`), `studio/web/src/LivePanel.tsx:136`, `studio/web/src/RunPanel.tsx:70`, `studio/web/src/theme.css` (`:151,:167-169`, list box 90 px -> about 200 px)
- Create: `studio/web/e2e/plot-filter.spec.ts`
- Test: `studio/web/src/plot.test.ts` (or `PlotChart.test.ts`), `studio/web/e2e/views.mjs` (picker with a filter typed)
- Modify: `docs/studio.md`, `docs/studio-guide.md` (plot tag filter paragraph)

**Interfaces:**
- Consumes: `TagInfo` (`api.ts`). `src/TagPicker.tsx` is the unrelated ladder combobox and stays.
- Produces: `matches(tag: string, query: string): boolean` (case-insensitive, space-separated words all must match, plain substring, no regex), `export const MAX_SELECT_SHOWN = 24`, `PlotTagPicker({ tags, picked, onChange })` with `aria-label="Filter plot tags"`, an `aria-live="polite"` "n of m" count, buttons Select shown, Clear and a Picked only checkbox, Escape clears the filter then closes.

- [ ] **Step 1: Write failing vitest cases**: `matches` (`bus 7 v` finds `bus7.v_pu`; case-insensitive; empty query matches all; `gen(1` and `.` are plain text and never throw), Select shown checks matches capped at 24 with a one-line notice, Clear unchecks all, Picked only lists checked tags, picks survive a filter change, a query with no match shows "0 of m" and an empty list (Review Focus 4), 5000-tag filter completes under a stated budget measured once and pinned with margin.
- [ ] **Step 2: Run, see fail**: `make web-check`. Expected: FAIL, `matches` not exported.
- [ ] **Step 3: Implement** the picker; filter input first in the open picker, real buttons.
- [ ] **Step 4: Playwright** `plot-filter.spec.ts` on a large bundled model: type `bus`, count drops, Select shown, series count matches. Confirm `e2e/simulate.spec.ts:14-15` and `e2e/views.mjs:82` need no edit.
- [ ] **Step 5: Run** `make web-check`, `make web-e2e`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(studio): filterable plot tag picker`.

---

### Task 9: Double-click to parameters and the parameter filter (bead ferrofire-ya3i.9)

**Files:**
- Modify: `studio/web/src/Canvas.tsx` (`:107-145`: `onNodeDoubleClick`, `zoomOnDoubleClick={false}`), `studio/web/src/App.tsx` (`:64-149`, `:185` right-panel choice; an `editRequest` counter), `studio/web/src/Inspector.tsx` (`:10-50` `paramOp` unchanged, `:86-143` Parameters table, `:172` remount per block), `studio/web/src/BlockNode.tsx` (Enter on a focused node), `studio/web/src/theme.css`
- Create: `studio/web/e2e/double-click.spec.ts`
- Test: `studio/web/src/Inspector.test.tsx` (create if absent; else the existing pattern in `ui.test.ts`), `studio/web/e2e/inspector.spec.ts:34-61` stays green
- Modify: `docs/studio.md`, `docs/studio-guide.md`

**Interfaces:**
- Consumes: store selection and `edit()` (`store.ts:284-287`); `App.tsx` right-panel precedence (tutor, lessons, run, inspector).
- Produces: `editParameters(id: string): void` in `App.tsx` (selects only that block, closes Tutor or Lessons if they cover the inspector, bumps `editRequest`; during a live run only selects and shows "Stop the run to edit parameters."), passed to `Canvas` as `onEditParameters(id)`; Task 10's menu item calls the same function. `Inspector` takes `editRequest: number` and focuses the first field and scrolls the Parameters table into view on mount and whenever it changes; a "Filter parameters" box (`aria-label="Filter parameters"`) shown only when a block has more than 8 params, empty filter removes nothing; `aria-live` announces "Editing <id>"; the sensor's read-only Fault tag row is searched by the filter.

- [ ] **Step 1: Write failing vitest cases**: first param field focused after `editRequest` change; repeat request re-focuses; filter hidden at 8 params and shown at 9; filter hides and shows rows by name; empty filter shows all (inspector.spec labelling); commit via `paramOp` unchanged; a plain click does not steal focus; during a run `editParameters` only selects.
- [ ] **Step 2: Run, see fail**: `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement** the handler, `zoomOnDoubleClick={false}`, focus and scroll, the filter and Enter on a focused node.
- [ ] **Step 4: Playwright** `double-click.spec.ts`: on a sensor (11 params) double-click focuses and shows the first field in a long table; viewport zoom unchanged; Lessons open then double-click shows the inspector; during a live run the status text shows.
- [ ] **Step 5: Run** `make web-check`, `make web-e2e`. Expected: PASS, `inspector.spec.ts:34-61` green.
- [ ] **Step 6: Commit** `feat(studio): double-click a block to its parameters with a filter`.

---

### Task 10: Block context menu and ladder discoverability (bead ferrofire-ya3i.10)

**Files:**
- Create: `studio/web/src/BlockMenu.tsx`
- Modify: `studio/web/src/Canvas.tsx` (`onNodeContextMenu`, close on pane click, scroll, Escape; Delete via `edit(removeOps(nodes, edges))` as `:126-131`), `studio/web/src/BlockNode.tsx` (plc node button `aria-label="Edit ladder <id>"` with class `nodrag`; ContextMenu key and Shift+F10), `studio/web/src/App.tsx` (header **Ladder** button after Simulate, shown only when a `plc` with a string `program` exists, one plc opens directly, several open an `ArrangeMenu`-style menu `ArrangeMenu.tsx:16-50`; read-only during a run like `LivePanel.tsx:96-106`, `LadderDialog.tsx:36-40`), `studio/web/src/theme.css`
- Create: `studio/web/e2e/block-menu.spec.ts`
- Test: `studio/web/src/BlockMenu.test.tsx`, `studio/web/src/App.test.ts`, `studio/web/src/ui.test.ts`, `studio/web/e2e/ladder.spec.ts` (new cases), `studio/web/e2e/a11y.spec.ts` (new plc-diagram Tab test), `studio/web/e2e/views.mjs` (menu open, plc node)
- Modify: `docs/studio.md`, `docs/studio-guide.md` (where to find the ladder; the menu items)

**Interfaces:**
- Consumes: `editParameters(id)` (Task 9); `LadderDialog` opener; `removeOps`; store ops for adding a block.
- Produces: `BlockMenu({ x, y, ids, types, onClose, onEdit, onLadder, onDuplicate, onDelete })` with `role=menu`/`menuitem`, items Edit parameters, Edit ladder (plc only), Duplicate, Copy id, Delete; `freshId(base: string, taken: Set<string>): string` (increments a trailing number, never collides); `menuPosition(x, y, w, h, vw, vh): {x: number; y: number}` (clamps on screen); `plcWithProgram(nodes): string[]` (ids of plcs with a string program).

- [ ] **Step 1: Write failing vitest cases**: item lists per type (plc has Edit ladder, others not); multi-selection shows only Delete and Duplicate; right-click on an unselected block selects it, on a selected one keeps the selection; Duplicate gives a same-type same-params block with a fresh id one grid step away and no wires; `freshId("sensor1", {"sensor1","sensor2"}) == "sensor3"` and `freshId("s9", {"s9"}) == "s10"` (Review Focus 5); `menuPosition` near the right and bottom edges stays inside; Delete issues the same ops as the Delete key; Arrow, Home, End roving, Escape returns focus to the node; Ladder header button absent without a plc, present with one, opens the dialog; node button opens it; menu stays enabled during a run per spec 7.3 (re-check `store.ts:284-287` has no run gate; if one has been added follow it).
- [ ] **Step 2: Run, see fail**: `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement** the menu, header button and node button using the `ArrangeMenu` pattern (`aria-haspopup`, focus first item, closes on Escape, outside click, pane click, scroll).
- [ ] **Step 4: Playwright**: `block-menu.spec.ts` (right-click, Delete removes block and wires; Shift+F10 then ArrowDown and Enter); `ladder.spec.ts` new cases open from header, node button and menu; `a11y.spec.ts` new test: on a plc diagram each of the seven header controls plus Ladder is reached within 14 Tabs (`MAX` unchanged; if not, move the button after Run live, never raise the bound); `views.mjs` views for the open menu and a plc node run through axe with no rule disabled. `e2e/editor.spec.ts:64`, `e2e/helpers.ts:99-105` and `e2e/ladder.spec.ts:12,38,125` stay green.
- [ ] **Step 5: Run** `make web-check`, `make web-e2e`, `make check`. Expected: PASS.
- [ ] **Step 6: Final gates for the branch**: `make check`, `make test`, `make lint`, `make web-check`, `make web-e2e`; fold nothing else in.
- [ ] **Step 7: Commit** `feat(studio): block context menu and ladder entry points`.
