# Studio Analyze: design

Date: 2026-12-12. Status: draft for review. This document is a design, not a plan and not code.

## Intent

Studio runs a model live. Today the user can watch tags and write values. The user cannot ask "what is happening" or "what happens if". Studio Analyze adds one panel on the live run that answers both questions in place.

The goal in the user's words: "in studio you can just hit do analysis and it does it right there on the live data so you can get a sense of what is happening or what the expected outcomes would be for a given scenario before you commit to doing a long set or campaign of runs for scenarios."

On 2026-12-13 the user removed the machine learning (ML) part: the Anomalies tab, the ML stack and outcome prediction. This document no longer covers them.

## Users

The user named three users. The third user, the data science and ML engineer, is out of scope since the user removed the ML part.

1. The system designer builds the cyber network and a first version of the power network or other physical process. This person is a computer science and cyber specialist. The designer gets plots that group by device type, a quick check that the power model is sane, and a way to try an attacker action before a long run.
2. The power engineer cares about the physics of the model. This person expects the tools of PowerWorld and MATLAB/Simulink, and scenario analysis. The engineer gets a power flow report, limit checks, losses, violations, and N-1 contingency results. N-1 means the loss of one element at a time.

## Decisions by the user

The user approved this picture and this order.

- One Analyze panel in Studio, on the live run, with two tabs: Power and Scenarios.
- Power tab: power flow (PF) results, limits, losses, violations, N-1.
- Scenarios tab: a what-if list (outages, load growth, generator out, breakers an attacker opens), with a compare to the base case.
- Plot work shows the tags that each tab points to. The beads are ferrofire-a54j (pop-out and expand) and ferrofire-nohw (group picker).
- Order: plots first, then power analysis, then scenarios.
- Tier 2 comes after tier 1. Tier 2 is PTDF/LODF (power transfer and outage distribution factors), short circuit, PV/QV curves, and optimal power flow (OPF).
- Time-domain dynamics are out of scope for now.

The user handed the "how" to Claude. Every pick in the Approaches section is Claude's pick.

## Goals

- One click starts analysis on the live run. The live run does not pause.
- Power results match MATPOWER and pandapower on the standard cases.
- Models without power (for example the waterway) still get the plot grouping and cyber-edit scenarios.

## Non-goals

- Time-domain dynamics (stability, transients).
- Tier 2 studies in the first release.
- Any ML: anomaly detection, outcome prediction, or an ML dependency.
- A campaign or batch runner. No such runner exists today (`src/probe.rs` `play` runs one script on one live run).

## Anti-goals

- Analysis that blocks or slows the live run. The run loop in `src/studio/run.rs` (`drive`) keeps wall-clock steps and stops the run on a missed budget only as it does today.
- Numbers that a power engineer cannot reproduce against MATPOWER or pandapower.
- A second copy of the power solver.

## Constraints

- Repo gates must pass: `make check` runs fmt-check, lint (clippy with `-D warnings`), test, crap (CRAP_MAX 9.99 per function), dry (any duplicate line fails), and deny.
- Mutation testing runs on changed lines only, with 0 survivors.
- New dependencies need a licence in `deny.toml` (MIT, Apache-2.0, BSD, ISC and similar). GPL fails.
- Heavy optional code goes behind cargo features. CI uses free runners. The test rig is arm64.
- Docs change with the code.

## Findings that shape the design

About the Studio front end (`studio/web/src`):

- There is no router. `App.tsx` picks the right panel with a chain of boolean toggles (line 267). A new Analyze tab is a new toggle plus a new branch in that chain.
- The browser gets the live run over server-sent events (SSE) at `/api/events` (`events.ts`, `http.rs`). Each event holds every tag value, with no deltas (`run.rs` `Probe::event`). The default rate is one event each 100 ms.
- The browser keeps history in the `LivePlots` component state (`LivePanel.tsx`), with a 120 s window (`live.ts`). The history is lost when the component unmounts. A pop-out tab (a54j) needs this state lifted.
- The server keeps only the latest event for each run. It has no history buffer.
- `TagInfo` has no group field. A group such as "all breakers" needs a join from tag prefix to block, to block type, to registry group (nohw).

About the power code (`src/power`):

- `pf::runpf` is a pure function on `&Case` and `&Opts`. It is safe on a clone on any thread. An N-1 re-solve warm starts from the base solution (`pf.rs`, `initial_voltages`).
- `Power::effective()` (`mod.rs`) is private. It zeroes inactive loads and applies angle shifts. A what-if on a bare clone would skip these. The builder must expose it or add a what-if entry point.
- Bus voltage limits (`VMAX`, `VMIN`, columns 11 and 12) are parsed in `case.rs` and then dropped. `RATE_A` is never used. `mva_max` reads `RATE_C`, the emergency rating. A PowerWorld-style loading percentage needs `RATE_A`.
- There is no loss tag, no violation list, and no N-1 driver. Q-limit pins are not reported.
- The feeder model (`src/power/feeder`) has its own solver. It reports per-phase voltage and branch current only. Feeder files up to version 1 have no ratings and no limits. Part B, "Feeder report", adds both.
- Timing: a 488-unknown Newton re-solve takes about 4.5 ms (`docs/profiling.md`). No case300 solve time exists in the repo.
- Open bead ferrofire-aeg: a flat start can be singular on shift-heavy cases. An islanding outage that zeroes VM restarts flat and can hit this.

About runs and data:

- No labeled data exists. No run series is stored. `probe record` writes CSV, but it is not aligned to `probe play` timing.
- Fault state is a writable tag `<id>.fault` (`industrial.rs`). The mode is in the stream. No event log records it.
- No attack code exists in the repo.

## Approaches

Part 1: where analysis runs.

- A. Studio server, on a clone of the live case, in `spawn_blocking`. `http.rs` already uses this for `simulate` (`blocking()`).
- B. A separate process.
- C. Inside the run thread.

Pick A. It reuses a proven pattern and shares no mutable state with the run. B adds process management with no gain. C breaks the "never share the live Model" rule and can slow the run.

Part 2: how results reach the browser.

- A. REST on a button press (POST, then a JSON reply).
- B. Push through the existing SSE stream.
- C. A new WebSocket.

Pick A. A press is a deliberate act and the result is a snapshot. Skip B and C, because nothing in the Analyze panel needs a live push.

Part 3: scenario format.

- A. Reuse the existing write model. A scenario is a list of tag writes plus an optional timed script, like `probe play` steps (`at`, `write`).
- B. A new scenario file format.
- C. Only power-specific outage edits.

Pick A, with one addition. Power what-ifs (line out, load growth, generator out) are edits to a case clone and use no tags. So a scenario is a small list of typed edits. Edit kinds are `write` (a tag write, for example a breaker an attacker opens) and `outage`, `load_scale`, `gen_out` (case edits). The list is stored as YAML in the diagram folder. It does not reuse the SCEPTRE range scenario in `range.rs`, which is a different thing with the same name.

## Design

### Part A: Plots (first)

Beads a54j and nohw come first because every Analyze tab points to tags on a plot.

- Lift `hist` and `picked` out of `LivePlots` into the store (`store.ts`), so a pop-out tab keeps its history.
- Add a pop-out and expand control for the plot (a54j).
- Add a group picker (nohw). The server returns each tag with its block type and registry group. The client builds groups such as "all breakers" from that. This also keeps group filtering client side, which works at the current event size.
- The Analyze panel will call "show these tags" with a list of tag names. The plot opens with that pick.

### Part B: Power tab

Data flow: the user presses Analyze. The browser sends POST `/api/diagrams/{name}/analyze/power`. The server clones the case from the live `Power`, runs `runpf` with `effective()` applied, and replies with JSON.

The reply holds:

- Bus table: voltage magnitude and angle, and the limit status against `VMAX` and `VMIN`.
- Branch table: MVA flow, loading percentage against `RATE_A`, and losses.
- Totals: generation, load, and losses.
- Violations: a list of voltage, thermal, and Q-limit items. Each item names a tag.
- N-1: for each branch and generator, one re-solve with that element out. Each row gives converged yes or no, the worst voltage, and the worst loading. The loop uses the warm start and runs on a thread pool the size of the free cores.

Code changes in `src/power`:

- Name the `VMAX` and `VMIN` columns and read them.
- Wire `RATE_A` for the loading percentage. Keep `RATE_C` for the emergency check.
- Expose a what-if entry point that applies `effective()`.
- Report Q-limit pins as violations.
- Add a feeder report with its own limits, voltage and current only. The section "Feeder report" below gives the rules.

UI sketch, in text: a table with tabs for Buses, Branches, Violations, and N-1. A violation row has a "plot" link that opens the tags in the plot. An N-1 row has a "run as scenario" link.

Non-power models: the Power tab is disabled when the diagram has no power block (`model.rs`, `power: Option<PowerDef>`). The tab shows "No power model in this diagram".

#### Feeder report

A feeder is a model with `power.feeder`, an unbalanced distribution network that `tools/dss-export` exports from OpenDSS. The user set the scope of its report on 2026-12-14 (bead ferrofire-nulq). The first release checks voltage and current only.

Data flow:

- The user presses the same Analyze button, and the browser calls the same route.
- Between two ticks, the run thread copies the solved feeder state. The copy holds the voltage of each phase node, the dead nodes, and the terminal 1 phase currents of each line and transformer.
- The run thread reads the currents from the tag values that the last solve wrote. The copy holds no strings and no matrix, so the run keeps its tick budget.
- The report is made from the copy, off the run thread. The feeder is not solved again, because the live run already solved it.
- If the last live feeder solve did not converge, the report says so and lists no violations.

Voltage limits:

- The default limits are ANSI C84.1 Range A: 0.95 pu to 1.05 pu.
- The check applies to each energized phase node, which is node 1, 2 or 3 of a bus. It uses the line-to-ground voltage against the `node_kv` base of the node. OpenDSS gives its per-unit voltages on the same base.
- The optional keys `power.vmin` and `power.vmax` in the model YAML replace the defaults for one feeder. A balanced case refuses them, because each of its buses has its own `VMIN` and `VMAX`.
- The load fields `vminpu` and `vmaxpu` are not limits. They are the points where the OpenDSS load model changes its behavior.
- A dead node shows the status "dead". It is not a low-voltage violation.
- This release does not check line-to-line voltage.

Current limits:

- `tools/dss-export` exports the OpenDSS `NormAmps` and `EmergAmps` of each line and transformer. The feeder file format goes to version 2.
- Loading is the largest phase current at terminal 1, divided by `NormAmps`, times 100. For a transformer, terminal 1 is winding 1, because OpenDSS rates a transformer from winding 1. The plan makes sure that the OpenDSS overload export uses the same rule.
- A loading above 100 percent is a thermal violation. `NormAmps` has the role that `RATE_A` has in the balanced report. The report shows `EmergAmps` next to `NormAmps` but does not judge by it.
- Switch lines, regulator transformers and elements with `NormAmps` 0 get no loading and no violation. A switch or a regulator is in series with a line that carries the same current and has its own rating.
- A version 1 feeder file still loads. Its report says that the ratings are unknown, and it has no thermal violations.

Report shape:

- The reply has a field `kind` with the value `balanced` or `feeder`. The balanced reply does not change otherwise.
- The feeder reply has a node table, an element table and a violation list. It has no totals.
- A feeder violation has the same fields as a balanced one. It names the published tags of the feeder, so the "plot" link works.
- The panel shows the views Nodes, Elements and Violations for a feeder.

N-1: this release has no N-1 for feeders. A distribution feeder is radial, so each outage only cuts off the part downstream of it. A request for N-1 on a feeder gets an error that says so.

### Part C: Scenarios tab

- The user builds a list of what-ifs from a form. The form offers outage, load growth, generator out, and a breaker write.
- POST `/api/diagrams/{name}/analyze/scenarios` runs each scenario on a clone and returns the same report shape as the Power tab, plus a delta against the base.
- The compare view shows base, scenario, and delta side by side for voltage, flow, loss, and violations.
- Tag writes in a scenario apply to the clone and not to the live run. Studio never writes to the live run from this tab.
- For non-power models, tag-write scenarios run a short offline run in the style of `actions::simulate` (`actions.rs`) on a fresh Model, and the tab shows the resulting trace. This gives the waterway a what-if.
- The same list can later feed a campaign runner. That runner is out of scope here.

### Part D: Fix suggestions for violations

The user asked for suggested fixes when the rule checks of the Power tab find a problem. A rule check is a limit check: bus voltage out of its range, branch loading over 100 percent, a generator held at its Q limit, an island, or a solve that does not converge.

- For each violation, the tool makes a short list of candidate fixes from these rules (Claude's proposal, in the order that operators use them):
  - Low voltage at a bus: raise the voltage setpoint of the nearest generators, switch in a shunt capacitor near the bus, change the tap of the transformer that feeds the bus, then shed load at the bus.
  - High voltage: the same actions in the other direction.
  - Branch overload: move generation between the generators at each end of the path, close an open parallel branch, then shed load past the branch.
  - Generator at its Q limit: the voltage actions above, at that generator's bus.
  - Island or no convergence: close the branch that separates the island, if it is out of service.
- "Nearest" means the fewest branches away. PTDF sensitivities replace this rule when tier 2 adds them. Tier 2a did this for the thermal rule: redispatch and load shed pick by PTDF relief. The voltage and Q limit rules keep the branch count.
- Each candidate is applied to a copy of the snapshot and solved again. The list shows only candidates that remove the violation and add no new one. It ranks them by the number of violations removed, then by the size of the change. Setpoint changes rank before switching, switching before redispatch, and redispatch before load shed.
- Each suggestion shows the action, the violations it removes, and the new worst value. A "try as scenario" button copies it into the Scenarios tab.
- The tool never applies a fix to the live run. The user applies it with a scenario or a tag write.
- The same fix rules run on each N-1 row that has violations, on request, because a full pass over every row costs too much time.
- Non-power models get no fix suggestions in this version.

## Verification

- Power flow: compare to MATPOWER and pandapower on case9 to case300. The repo already has this harness (`tests/verify_power.rs`, goldens made at test time). Gates stay at VM 1e-6 pu and flows 1e-4 MW.
- Loading, losses, and violations: add golden checks against pandapower results. Check the PowerWorld-class anchor with TAMU ACTIVSg200 (`tests/verify_tamu.rs`, `make tamu`).
- N-1: compare each outage case to a direct pandapower run with that branch out of service.
- Feeder report: compare to OpenDSS on the IEEE 13 and IEEE 123 fixtures. The exporter writes the per-unit node voltages, the loadings and the violations of OpenDSS into each fixture. The gates come from the measured spread. A node or element whose value is within one gate of its limit is listed, not compared.
- UI: vitest for the new store and group logic. Playwright for the pop-out and the Analyze tabs.
- Timing: a test that the live run keeps its step budget while an N-1 runs.

## Sub-projects and order

1. Plots: a54j (pop-out, lifted history), nohw (group picker, block type join).
2. Power tier 1: the limits and `RATE_A` wiring, the what-if entry point, the violation list, the PF report endpoint, and the Power tab.
3. Scenarios: the edit list, the compare view, the Scenarios tab.
4. Fix suggestions: the rule table, the candidate solve loop, the suggestion list in the Power tab, and the "try as scenario" link. It needs sub-projects 2 and 3.
5. Tier 2: PTDF/LODF first (reuses the DC matrix `make_bdc`), then short circuit, PV/QV, OPF. Tier 2b, short circuit, is IEC 60909 maximum case for 3-phase and line-to-ground faults, with typical defaults and optional YAML overrides. Tier 2c, PV and QV curves, is a port of MATPOWER `runcpf` (all loads and generators grow together to the nose) and a sweep of power flows at one load bus, checked against MATPOWER 8.1 run in Octave. Tier 2d, OPF, is a DC OPF on a Rust port of MATPOWER MIPS (the legacy `rundcopf` path, polynomial costs of degree 2 or less), checked against MATPOWER 8.1 run in Octave. AC OPF comes later on the same solver.

Related beads: ferrofire-aeg (flat start) affects sub-project 2 and 3. Claim a new bead for each sub-project before work starts.

## Decisions after the builder check

A builder read this document and asked 8 questions. Claude settled 7 of them. Decision 7 and question 5 were about the Anomalies tab and went away with the ML part. These decisions override the text above where the two differ.

1. The base state is the live state. The user asked for analysis "right there on the live data". The run thread owns the `Model`, and `Model` does not implement `Clone`. Between two ticks, the run thread answers a snapshot request with a copy of the effective power case (`Power::effective()`). The analysis runs on that copy, off the run thread. A snapshot costs one case copy, so the run keeps its tick budget.
2. A scenario has two kinds of edits. A power edit (outage, load scale, generator out, or a write to a power tag such as a branch status) applies to the snapshot at once, and the tab shows the result in under a second. A cyber edit (a write to a tag that reaches the power network only through device logic, such as a PLC coil that trips a breaker) needs the full model. It runs as a short offline run on a fresh `Model`, the same way as `simulate` in `src/studio/http.rs`. The run starts from the diagram, so its result is a preview from the initial state, and the tab labels it that way.
3. Q limits: `pf::Opts` already has `enforce_q_lims` (PYPOWER ENFORCE_Q_LIMS), off by default. The Power tab solves with it on and reports each generator held at a limit. The solver does not change. The MATPOWER and pandapower goldens run with the same option on both sides.
4. N-1 is one request with a time limit (default 30 s). The answer lists every outage that finished in that time, with a row for each outage that did not converge, and a line that tells how many outages were not run. A job queue with progress is out of scope until a case needs more than 30 s.
5. Branch loading is MVA flow divided by `RATE_A`, as MATPOWER does it. A branch with `RATE_A` = 0 has no limit and gets no loading number. The golden test compares the flows, which both tools give, and computes the loading from them.
6. A cyber-edit scenario runs for 60 s of model time by default. It traces the tags that the scenario writes and the tags that are picked in the plots. The compare view shows the base trace and the scenario trace in one plot for each tag.

## Open items for the builder

- Measure case300 and larger solve times to choose the N-1 thread budget.
- Decide the fix for ferrofire-aeg, or show "did not converge" as a result.
- Closed on 2026-12-14: the feeder report scope. The user set the voltage and current limits. Part B, "Feeder report", gives the decisions.
