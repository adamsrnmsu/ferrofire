# Inverter-based resource blocks: pv, wind_turbine, battery, inverter

Bead: `ferrofire-613`. Status: approach and short design approved by the user 2026-11-28; this document is the full
design for the builder. Branch `ibr`, from `islands` 1e4147d.

## Intent

The user needs a battery energy storage system, a wind turbine, solar and an inverter in the studio palette. Asked what
people will mostly do with them, the user chose plausible plant behaviour behind SCADA tags: a range builder draws a
solar farm, a wind farm or a BESS on the grid, an operator (or an attack) reads and writes the tags a real plant
exposes (P, Q, state of charge, available power, curtailment, status), and the numbers move the way a real plant's do.
Grid-dynamics studies with the WECC generic models are not the goal. Parameter names follow WECC where one maps, so
the WECC dynamic models can be added later without renaming what users have saved.

## How it works today (what this touches)

- A block is a `BlockType` row in `REGISTRY` (`src/model/diagram/mod.rs`): name, palette `group`, one-sentence `doc`,
  ports (`In`, `Out`, `Terminal`; kind signal, electrical or fluid), and params (`Num` expression, `Const` literal,
  `Text`, `Expr`, `List`). `GET /api/blocks`, the MCP block listing and the studio palette and inspector all read the
  registry as JSON; the editor holds no block semantics. Validation (`check_params`, `check_kind`, `check_wire`) is
  generic plus a per-family `check`.
- `lower()` turns a v2 diagram into a v1 `Doc` (inputs, states with ODEs, outputs as expressions, resets) that the
  unchanged engine compiles. Signal blocks lower in `signal.rs`, power blocks in `power.rs`, frequency blocks in
  `freq.rs`, water in `fluid.rs`. A block family is recognised by an `is_*` function that `check_kind` and
  `is_signal` consult.
- Power: `power.rs` turns every bus, line, transformer, generator and load into one inline `Case`. A wired input becomes
  a `power.drive` entry on a bennu tag (a generator's `p_set` drives `generator-N_bus-M.mw`, a load's `p` and `q`
  drive `load-1_bus-N.mw` and `.mvar`); bennu also exposes a generator's `mvar` as writable. Output ports are
  expressions over solved tags (`bus-N.voltage`, `.angle`, `.island`). Base is 100 MVA; powers are MW and Mvar.
- Frequency and islands (this branch): `freq.rs` gives each generator a speed state `dw` and angle `th`, summed per
  island over `isl_e`, `isl_h` and `isl_p` with `ISLAND_SUM`. A generator's `hz`, `dw` and `island` outputs are its
  island's. `freq::island_dw(d, sf, island)` returns the speed of any island number, and every bus has an `island`
  tag, so any block that knows its bus can read its island's frequency. Without a `system_frequency` block `dw` is 0.
  Only `generator` blocks count as units: an island with no in-service generator stays at 0 V (islands design,
  anti-goal 2).
- Studio: `Palette.tsx` groups the registry by `group` (a fixed `ORDER`, unknown groups after, alphabetically);
  `graph.ts` `GROUPS` gives a group its stripe colour (unknown groups get a hash colour); `Inspector.tsx` lists a
  block's params and ports from the registry and offers Explain for each `block.port` tag; `BlockNode.tsx` draws
  ports. Layouts pick regions by group (`layout/flow.rs`, `layout/subsystem.rs` treat `power` and `frequency` as the
  grid). `docs/studio.md` lists groups in the `/api/blocks` row and documents each block family.

## Goals

1. Four blocks in a new palette group `ibr`: `pv`, `wind_turbine`, `battery`, `inverter`, each defined, validated,
   lowered, listed over HTTP and MCP, and shown in the palette and inspector like any other block.
2. `pv`: irradiance (W/m2) and temperature in, available DC power (MW) out.
   `P = kwp/1000 * (G/1000) * (1 + gamma * (Tcell - 25))`, clamped at 0. `gamma` (per degC) defaults to -0.004
   (typical crystalline silicon; unverified, not read from a datasheet). `Tcell` comes from a wired `t_cell`; else from
   wired `t_amb` as `Tamb + (noct - 20) / 800 * G` (the standard NOCT relation; `noct` default 45, unverified);
   else 25.
3. `wind_turbine`: wind speed (m/s) in, available power (MW) out. Zero below `cut_in` and at or above `cut_out`, `p_rated_mw` from
   `rated_speed` up to `cut_out`, and `P = p_rated_mw * (v^3 - cut_in^3) / (rated_speed^3 - cut_in^3)` between cut-in
   and rated. Or, if the `curve_v` and `curve_p` lists are given, linear interpolation in that table (0 below the
   first point, 0 at or above `cut_out`, last value held up to it).
4. `battery`: state of charge integrated from the power it exchanges. Params `e_mwh`, `p_dis_max_mw`, `p_chg_max_mw`,
   `eta_rt` (round trip, default 0.9; each way is its square root), `soc_min`, `soc_max`, `soc_init`. Power in
   `p` (MW, discharge positive). `dSOC/dt = -(p / eta_d  for p > 0, p * eta_c  for p < 0) / (e_mwh * 3600)` with
   time in seconds. Outputs `soc` (0 to 1), `p_dis_avail` and `p_chg_avail` (MW the battery can give or take now, zero at
   the SOC limits, never enough to cross a limit within one step), `status`.
5. `inverter`: sits on a bus terminal `t` and injects P and Q into the power flow. One DC source per inverter: either
   `p_dc` from a `pv` or `wind_turbine`, or `p_set` (MW, discharge positive) with the limits `p_hi` and `p_lo` from a
   `battery`. Details under "Decided".
6. Tags on every block: P, Q (inverter), SOC (battery), available power (`p_avail`), curtailment (`p_curt`, MW the
   inverter could have produced and did not) and `status` (1 running, 0 not).
7. Closed-form tests per block: SOC after a known charge and discharge with the efficiency; points on the wind curve
   (below cut-in, at rated, between, at cut-out) and on the pv formula; the 1547 curve points; the MVA limit with each
   priority; ramp limit.
8. A model `models/ibr-plant.yaml` (a feeder with a pv farm, a wind farm and a BESS behind inverters on the 9-bus
   or a small bus) loadable by `ferrofire check`, `ferrofire bundle` and `ferrofire studio --dir models`.
9. Nothing that existing models publish changes, byte for byte; no existing model file changes.

## Non-goals

- The WECC generic dynamic models (REGC, REEC, REPC, WTGT, and the rest) or any electromagnetic detail: PLL, current
  loops, low-voltage ride-through shapes, fault current. Names align so these can come later; no equations do.
- Grid-forming inverters and virtual inertia. The inverter is grid-following and has no inertia.
- A DC bus with several sources and storage behind one inverter (hybrid DC coupling); use two inverters on one bus.
  (Later: docs/studio.md, "Hybrid DC bus", wires one from present blocks, with limits.)
- Weather data, sun position, cloud models, wake effects, a farm of many turbines as a collector network. The
  irradiance and wind inputs are signals the user wires, writes or drives from a signal block.
- Battery ageing, thermal behaviour, state of health, converter and transformer losses beyond `eta_rt`.
- Unbalanced or three-phase detail, hardware drivers, anything that drives a device output.

## Anti-goals

- An inverter that keeps an island alive on its own: with no in-service synchronous generator in its island it
  injects nothing and the island reads 0 V as today.
- A battery that goes outside its SOC limits, or an inverter that delivers more than its MVA rating, however it is
  commanded or written to.
- Any change to the published bytes, tag names or order of an existing model, or to what a diagram without these
  blocks lowers to.
- New engine syntax, a new port kind or new solver features for what the existing expression language can say.

## Approaches

1. **SCADA-level plant behaviour (chosen by the user).** Closed-form curves, one integrator for the battery, a
   rate-limited, limited P and Q output into the existing power flow. Plausible tags, testable by hand, no new engine.
2. WECC generic models now (REGC_A, REEC, REPC_A, WT3/WT4). Right for grid-dynamics studies, but it needs per-machine
   dynamics in the solver and the user chose against it; parameter names are kept so it can follow.
3. One monolithic `ibr` block with a `kind` param (pv, wind, battery). Fewer registry rows, but each kind has different
   ports and checks, and the palette would show one chip for three things.

## Decided by the user

- Four blocks: `pv`, `wind_turbine`, `battery`, `inverter`, in the studio palette and the v2 model.
- `pv`: irradiance (W/m2) and cell or ambient temperature in, DC power out; rated kWp and a temperature coefficient.
- `wind_turbine`: wind speed through a power curve with cut-in, rated and cut-out speeds, or a lookup table.
- `battery`: SOC integrated from power; energy capacity, charge and discharge power limits, round-trip efficiency,
  SOC limits.
- `inverter`: takes available DC power or a P setpoint and injects P and Q on a bus terminal into the power flow; MVA
  limit, ramp rate, P or Q priority at the limit, IEEE 1547-style frequency-watt and volt-var curves; no inertia.
- WECC (REGC, REEC, REPC) parameter names where one maps. Tags include P, Q, SOC, available power, curtailment, status.
- Closed-form checks per block (SOC with efficiency, power-curve points, 1547 curve points, MVA limit with each
  priority).
- The inverter responds to the frequency and voltage of its own island (islands are on this branch).
- How pv and wind feed an inverter, and how a battery pairs with one, are for this design to decide (below).

## Decided in this design (the orchestrator's calls)

Each is the orchestrator's call, with the reason.

1. **The DC wire is an ordinary signal wire carrying MW.** `pv` and `wind_turbine` output `p_dc` (also `p_avail`, same
   number); the inverter's optional input `p_dc` takes it. Reason: no new port kind, validation, layout or editor work;
   it matches how the hydro `turbine` feeds a `generator`'s `p_set` today.
2. **Battery pairing is a loop of signal wires.** The inverter's `p_set` (from a controller, an `input` tag or a
   constant) is the commanded AC power; the battery's `p_dis_avail` and `p_chg_avail` go to the inverter's `p_hi` and
   `p_lo` (`p_lo = -p_chg_avail`); the inverter's delivered `p` goes to the battery's `p`. The battery limits what the
   inverter can deliver; the inverter's power moves the battery. Reason: the limits depend on SOC (a state), not on
   `p`, so the loop has no algebraic cycle, and no block needs to know the other's type.
3. **Inverter power rule.** Target = `p_set` if wired, else `p_dc` (so a wired `p_set` on a pv inverter is a
   curtailment command: target = min(`p_set`, `p_dc`)); then limited to `[p_lo, p_hi]` (or to `[0, p_dc]` for a DC
   source), then frequency-watt, then the ramp, then the MVA limit. `p_dc` and `p_hi`/`p_lo` together on one inverter
   is a validation error. Reason: one rule covers a plant, a curtailed plant and a battery.
4. **Order of limits** is volt-var `q`, frequency-watt `p`, the `p` ramp (see 5), then the MVA limit with the chosen priority
   last. Reason: the MVA limit is the one that must never be exceeded.
5. **Ramp** is a rate limit on `p` (`rrpwr`, pu of `mbase` per second, up and down; `rrpwr_dn` if a different
   downward rate is wanted) plus a first-order lag `tg` (REGC_A `Tg`) on both P and Q. Reason: the plausible lag a
   SCADA trend shows, and the one-step delay of reading the solved voltage hides inside it.
6. **Grid-following means no unit status.** The inverter reads `bus.voltage` and its island's frequency
   (`island_dw` of `bus.island`, nominal when there is no `system_frequency` block) from the last solve. It is not a
   `generator` block for the frequency sums. If its bus is dead (`voltage == 0`) or `enable` is 0, `p`, `q` and
   `status` are 0. Reason: matches the anti-goal on islands and the fact that an inverter does not hold a grid up.
7. **Units.** `pv` takes `kwp` in kW as the user said; every power output is MW to match the grid; `mbase` in MVA.
8. **Group `ibr`** (stripe colour a distinct one, palette order after `frequency`), counted with `power` and `frequency`
   in the layout region checks so the inverter lays out on the one-line. Reason: a recognisable palette section for
   what the user asked for, without a family of one block per group.
9. **Cubic between cut-in and rated** for the wind curve, with `p_rated_mw` held to cut-out and zero after (hard
   cut-out, no hysteresis). Reason: the usual textbook curve, closed form, easy to test.
10. **No writable `status` or `p` on `pv` and `wind_turbine`;** curtailment is commanded at the inverter (`p_set`),
    which is also where a real plant takes it. A writable `enable` is an optional input on the inverter.

## Settled before the build (the orchestrator's calls, from the builder check)

Each is the orchestrator's call, with the reason; these refine the numbered decisions above and win where they differ
(notably 3, 6 and the `pq_flag` and `ddn`/`dup` names in the parameter list).

1. **Inverter needs a power source.** Neither `p_dc` nor `p_set` wired is a validation error. `p_set` alone: limits
   default to `[pmin, pmax] * mbase` (`pmax` 1, `pmin` -1 pu). With `p_dc`: `[0, p_dc]`; a wired `p_set` is
   `min(p_set, p_dc)` floored at 0. Reason: one defined default, no silent unlimited.
2. **Injection is a negative load, not a gen row.** One extra load row per inverter on its bus, with its own row and
   tag names (not shared with a `load` block, so no duplicate-driver error), appended after existing rows only when an
   inverter exists, so diagrams without inverters publish identical bytes. Island code ignores load rows for
   energization. A gen row risks reference or unit status and a changed tag set. The builder confirms bennu accepts a
   negative `mw` on a load; if not, report it as a blocker.
3. **Feedback timing.** Inverter P and Q are ODE states (lag `tg`, default 0.02 s, clamped to at least 2*dt as in the
   frequency block's `tau`), reading the last solved `bus.voltage` and island frequency. Dead bus is `voltage < 0.01`,
   not exactly 0. Closed-form tests run to steady state.
4. **Priority is `priority: p|q`** (Text param, default `p`, checked), no numeric `pq_flag`; the REEC PQFLAG numbering
   stays unverified and is not used. Frequency-watt keeps `fw_db_hz` and `fw_k` (droop as a fraction, 0.05); `ddn`,
   `dup`, `fdbd1`, `fdbd2` are dropped; docs note WECC `ddn` is about 1/`fw_k` pu. Reason: clearer, no wrong-direction
   flag risk. 1547 numbers stay marked unverified unless the builder reads the standard.
5. **Frequency-watt** is over-frequency only in v1: for `hz > f0 + db`, `P = P_pre - P_pre * (hz - f0 - db) / (f0 *
   fw_k)`, floored at the lower limit (0 for DC sources), where `P_pre` is the target before frequency-watt. `f0` from
   the `system_frequency` block, else 60. No under-frequency response
   in v1; added later (ferrofire-ih8) as `uf_db_hz` and `uf_k`, off by default, see `docs/studio.md`.
   Superseded (ferrofire-tj3y): the change is a share of `mbase`, not of `P_pre`.
6. **No `system_frequency` block:** `hz` output is 60 and frequency-watt is a no-op. With one: `hz = f0 * (1 +
   island_dw(bus.island))`.
7. **Reactive.** Optional input `q_set` (MVAr, injecting positive). Q demand = `q_set` (0 if unwired) plus volt-var
   `q` (`vv_q * mbase`) if the curve is given, clamped to `[qmin, qmax] * mbase`. Volt-var voltage is bus voltage in
   pu of bus nominal. Acceptance 4 uses `q_set` 6 with volt-var off.
8. **Ports (pinned in the registry before tests).** pv: in `g`, `t_cell`, `t_amb` (one of the temperatures wired);
   out `p_dc`, `p_avail`, `status`. wind_turbine: in `v`; out `p_dc`, `p_avail`, `status`. battery: in `p`; out `soc`,
   `p_dis_avail`, `p_chg_avail`, `status`. inverter: terminal `t`; in `p_dc`, `p_set`, `p_hi`, `p_lo`, `q_set`,
   `enable`; out `p`, `q`, `p_avail`, `p_curt`, `status`, `hz`, `v`.
9. **Availability and curtailment.** `p_avail` = `p_dc` for DC sources, `p_hi` for `p_set`-only inverters (0 if none).
   `p_curt = max(0, p_avail - p)` while running; when the bus is dead or `enable` is 0, `p_curt = p_avail` for DC
   sources and 0 otherwise.
10. **Battery time and availability.** Seconds, step = `d.dt`. `p_dis_avail = clamp((soc - soc_min) * e_mwh * 3600 *
    eta_d / dt, 0, p_dis_max)`; `p_chg_avail = clamp((soc_max - soc) * e_mwh * 3600 / (eta_c * dt), 0, p_chg_max)`;
    `eta_c = eta_d = sqrt(eta_rt)`. The SOC ODE also hard-clamps to `[soc_min, soc_max]`. Closed-form tests use a
    tolerance for the one-step lag.
11. **Wind table.** `curve_v` strictly increasing, same length as `curve_p`, at least 2 points, all `p >= 0`. With a
    table, `cut_in`, `rated_speed` and `p_rated_mw` are ignored; `cut_out` stays required. Below the first point 0;
    at or above `cut_out` 0; linear between points; last value held up to `cut_out`. Without a table `cut_in <
    rated_speed < cut_out` and `p_rated_mw > 0` are required.
12. **Bus type.** An inverter terminal must be on a `pq` bus (validation error on slack or pv); several inverters per
    bus are allowed. `models/ibr-plant.yaml` is a small feeder (slack plus three pq buses over lines), not a change
    to `ieee9`.
13. **Layout.** The change is `power || frequency || ibr` in the existing helper only; pv, wind_turbine and battery
    are in the grid region too. The builder verifies no existing layout test output changes (existing models have no
    ibr blocks). If a layout test fails for a new-model reason, fix the layout, not the test.
14. **Model file.** Models are listed explicitly (tests `include_str!`, Makefile copies by name), not globbed, so
    adding `models/ibr-plant.yaml` breaks no count; add its own test and wire it into `make check` via that test.
15. **Process.** Work on branch `ibr`, epic ferrofire-613 with child tasks (registry and validation, pv, wind,
    battery, inverter lowering, layout and studio, model and docs); one squashed local commit at the end; no push or
    PR until asked.

## Inverter parameters (WECC names where one maps)

`mbase` (MVA rating; REGC Mbase), `pq_flag` (REEC PQFLAG, which of P or Q wins at the MVA limit: I recall 1 for P
priority and 0 for Q priority; unverified, builder confirms against the REEC_A/REEC_C documentation and documents the
flag, or names it `priority: p|q` if the numbers are confusing), `pmax`, `pmin`, `qmax`, `qmin` (REEC, pu of `mbase`),
`tg` (REGC Tg), `rrpwr` (REGC Rrpwr), `ddn`, `dup`, `fdbd1`, `fdbd2` (REPC_A frequency droop and deadband).
1547 curves have no WECC name, so they are lists: `vv_v` and `vv_q` (4 points each, V in pu, Q as a fraction of `mbase`,
positive injecting), and `fw_db_hz` and `fw_k` (over-frequency deadband and droop). When a curve is not given the
function is off. Default points from IEEE 1547-2018 (Category B, from memory, unverified): volt-var (0.92, +0.44),
(0.98, 0), (1.02, 0), (1.08, -0.44); frequency-watt deadband 0.036 Hz and droop 5 % (kOF 0.05). The builder reads
IEEE 1547-2018 clauses 5.3 (voltage regulation, volt-var) and 5.4 (frequency support, frequency-watt) and the
tables they cite, corrects the numbers, and cites document and table in the code comment and `docs/studio.md`.
`ddn`/`dup` and `fw_k` are one thing: the builder picks one pair of names and says so.

## Constraints

- The engine stays as it is: states with ODEs, expressions, resets, `power.drive`. Rate limit and lags are an ODE with a
  clamped derivative; the lookup table is a piecewise expression or a small generated chain of `if()`.
- The power flow knows only buses, branches, generators and loads. An inverter must inject P and Q on a bus and
  leave island selection alone: either a gen row on a PQ bus that the island code does not promote to a reference, or
  a negative load. Either way the existing `generator`, `load` and `bus` outputs of a diagram without inverters are
  unchanged.
- `/api/blocks`, MCP listing and the editor stay generic: only registry rows, `GROUPS`, `ORDER` and layout group checks
  change in the web code.
- Registry length constant and any test that counts blocks or groups change with it; no existing test bound is
  loosened.
- Power units: MW and Mvar; base 100 MVA is fixed in `power.rs`.

## Acceptance

1. A pv inverter at irradiance 1000 W/m2 and 25 degC cell temperature on a stiff bus injects its `kwp` as `p`, 0 Q
   at unity; at 800 W/m2 and 45 degC cell it injects the formula's value; `p_curt` equals `p_avail - p` under a
   `p_set` command.
2. Wind points: 0 at 2 m/s (cut-in 3), `p_rated_mw` at rated and 20 m/s, 0 at 25 m/s (cut-out 25), the cubic value
   at the midpoint; a lookup table reproduces its own points and interpolates between them.
3. Battery: 100 MWh, `eta_rt` 0.81, 10 MW charged for 1 hour from 0.5 stores 10 * 0.9 / 100 = 0.09 and reads 0.59;
   discharging 10 MW for 1 hour from 0.5 lowers SOC by 10 / 0.9 / 100 = 0.1111; charging stops at `soc_max` and
   discharging at `soc_min`, `p_dis_avail` and `p_chg_avail` read 0 there.
4. Inverter at `mbase` 10 MVA with `p_set` 9 and a volt-var `q` demand of 6: P priority gives p 9, q 4.359 (sqrt(100 -
   81)); Q priority gives q 6, p 8 (sqrt(100 - 36)). Never above `mbase` either way.
5. 1547 curve points: the volt-var `q` at each of the four `vv_v` points and between them (linear); frequency-watt
   P is unchanged at the deadband edge and reduced by the droop beyond it.
6. The inverter's frequency and voltage are its island's: in a split grid with the inverter in the cut-off island, the
   frequency-watt response follows that island's `hz`, not island 1's. An island with an inverter and no generator
   stays at 0 V.
7. Existing models publish exactly what they do now; `models/ibr-plant.yaml` loads, bundles and runs under `make
   check`; studio web tests cover the palette group and the new chips.

## Left to the builder

The lowering of the inverter's injection (gen row versus negative load) and the island code it needs; exact port and
tag names beyond those above; how `ISLAND_SUM` or `island_dw` is used to read frequency; the verified 1547 and WECC
numbers and citations (anything not found in a source read stays marked unverified); lookup-table lowering;
the model file's topology and numbers; the docs section in `docs/studio.md`; module split (`ibr.rs` beside `power.rs`
and `freq.rs`); the order of tasks and tests, TDD per block.
