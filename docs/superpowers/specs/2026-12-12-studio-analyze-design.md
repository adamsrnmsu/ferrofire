# Studio Analyze: design

Date: 2026-12-12. Status: draft for review. This document is a design, not a plan and not code.

## Intent

Studio runs a model live. Today the user can watch tags and write values. The user cannot ask "what is happening" or "what happens if". Studio Analyze adds one panel on the live run that answers both questions in place.

The goal in the user's words: "in studio you can just hit do analysis and it does it right there on the live data so you can get a sense of what is happening or what the expected outcomes would be for a given scenario before you commit to doing a long set or campaign of runs for scenarios."

The user decided that all machine learning (ML) must be written in Rust and live inside ferrofire.

## Users

The user named three users.

1. The system designer builds the cyber network and a first version of the power network or other physical process. This person is a computer science and cyber specialist. The designer gets plots that group by device type, a quick check that the power model is sane, and a way to try an attacker action before a long run.
2. The power engineer cares about the physics of the model. This person expects the tools of PowerWorld and MATLAB/Simulink, and scenario analysis. The engineer gets a power flow report, limit checks, losses, violations, and N-1 contingency results. N-1 means the loss of one element at a time.
3. The data science and ML engineer builds anomaly detection for cyber and resilience work. This person gets live anomaly scores on tags with a "since when" time. Later, this person gets a way to export labeled runs.

## Decisions by the user

The user approved this picture and this order.

- One Analyze panel in Studio, on the live run, with three tabs: Power, Scenarios, Anomalies.
- Power tab: power flow (PF) results, limits, losses, violations, N-1.
- Scenarios tab: a what-if list (outages, load growth, generator out, breakers an attacker opens), with a compare to the base case.
- Anomalies tab: Rust ML on live tags flags what looks wrong, with a score and a since-when time.
- Plot work shows the tags that each tab points to. The beads are ferrofire-a54j (pop-out and expand) and ferrofire-nohw (group picker).
- Order: plots first, then power analysis, then ML.
- Tier 2 comes after tier 1. Tier 2 is PTDF/LODF (power transfer and outage distribution factors), short circuit, PV/QV curves, and optimal power flow (OPF).
- Time-domain dynamics are out of scope for now.

The user handed the "how" to Claude. Every pick in the Approaches section is Claude's pick.

## Claude's proposal (the user did not object)

A physics solver answers steady-state what-if questions exactly and fast. So ML has two jobs. First, anomaly detection on live tags. Second, outcome prediction where physics is slow, such as long time-domain runs or campaign outcomes learned from earlier runs. The second job is later work and has no data today (see Findings).

## Goals

- One click starts analysis on the live run. The live run does not pause.
- Power results match MATPOWER and pandapower on the standard cases.
- Anomaly results show a score, the tag, and a since-when time.
- Models without power (for example the waterway) still get the Anomalies tab and the plot grouping.

## Non-goals

- Time-domain dynamics (stability, transients).
- Tier 2 studies in the first release.
- Training ML in Python, or any C or C++ ML dependency.
- A campaign or batch runner. No such runner exists today (`src/probe.rs` `play` runs one script on one live run).

## Anti-goals

- An ML tool that flags every tag. A tag with a noisy but normal signal must not stay red.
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
- The feeder model (`src/power/feeder`) has its own solver. It reports per-phase voltage and branch current only. It has no ratings or limits.
- Timing: a 488-unknown Newton re-solve takes about 4.5 ms (`docs/profiling.md`). No case300 solve time exists in the repo.
- Open bead ferrofire-aeg: a flat start can be singular on shift-heavy cases. An islanding outage that zeroes VM restarts flat and can hit this.

About runs and data:

- No labeled data exists. No run series is stored. `probe record` writes CSV, but it is not aligned to `probe play` timing.
- Fault state is a writable tag `<id>.fault` (`industrial.rs`). The mode is in the stream. No event log records it.
- No attack or anomaly code exists in the repo.

## Approaches

Part 1: where analysis runs.

- A. Studio server, on a clone of the live case, in `spawn_blocking`. `http.rs` already uses this for `simulate` (`blocking()`).
- B. A separate process.
- C. Inside the run thread.

Pick A. It reuses a proven pattern and shares no mutable state with the run. B adds process management with no gain. C breaks the "never share the live Model" rule and can slow the run. The Anomalies tab is the exception. It scores the same event stream the browser gets, so it runs as a subscriber to the run broadcast, not in the run thread.

Part 2: how results reach the browser.

- A. REST on a button press (POST, then a JSON reply).
- B. Push through the existing SSE stream.
- C. A new WebSocket.

Pick A for Power and Scenarios. A press is a deliberate act and the result is a snapshot. Pick B for Anomalies, with a new named SSE event, `analyze`, next to `run` and `range`. Anomalies must update live. Skip C, because SSE already carries the live data. The 256-event broadcast cap and the `resync` path (`http.rs`) already cover a slow client.

Part 3: the ML stack.

The user decided: use well-known, tested Rust libraries, not hand-written ML. All three options below meet that rule. Each still needs a small amount of glue code, because no Rust ML crate trains online: the glue fits a model on the baseline, then scores each new sample.

- A. linfa 0.9 (MIT or Apache-2.0, pure Rust by default, the best-known Rust ML toolkit, modeled on scikit-learn) for the models, plus augurs 0.10 (MIT or Apache-2.0, pure Rust, from Grafana Labs) for the time-series parts.
  - linfa-reduction: PCA. The residual of a sample against the PCA of its tag group is the group score.
  - linfa-clustering: Gaussian mixture and DBSCAN, for scores on groups whose normal state has more than one mode (for example a pump that is on or off).
  - augurs-outlier: the MAD and DBSCAN detectors that compare peer series at one time step (for example one breaker current against the other breakers in its group).
  - augurs-ets (or augurs-mstl): a forecast with a prediction band for each analog tag. A sample outside the band is a per-tag anomaly. The forecast also gives "expected value" lines for the plots.
  - linfa-ensemble (random forest) and linfa-elasticnet (ridge) for outcome prediction later.
  - Cost: ndarray 0.16, sprs and rand 0.8 come in as dependencies.
- B. smartcore 0.9 (Apache-2.0, pure Rust). One crate with PCA, random forest, ridge, k-means and kNN. It has no time-series forecast and no peer-outlier detector, and its 0.9.0 release is new (2026-12-12).
- C. tract-onnx 0.23 (MIT or Apache-2.0, pure Rust ONNX inference). ML engineers train in Python (scikit-learn, PyTorch), export ONNX, and ferrofire runs the model. This needs a trained model to exist first, and tree ensemble support in tract is limited.

Pick A. linfa and augurs are the most used and most active pure Rust options, both pass the license list in `deny.toml`, and together they cover per-tag, per-group and peer anomalies plus later outcome prediction. Skip anomaly_detection (GPL-3.0, fails `cargo deny`), ort (it links a prebuilt C++ runtime), and candle and burn (deep learning frameworks, far larger than the need). Add C later, when the ML engineers have a model of their own to load.

The new crates go behind a cargo feature, `analyze-ml`, in the default set next to `studio`. The quality gates build the default features, so the glue code gets the CRAP and mutation gates. The builder must make sure that the ndarray 0.16 that linfa needs does not clash with another crate, and that the rand 0.8 tree is the only rand version that the feature adds where possible.

Part 4: scenario format.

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
- Add a feeder report with its own limits. The first release can mark the feeder as "voltage and current only".

UI sketch, in text: a table with tabs for Buses, Branches, Violations, and N-1. A violation row has a "plot" link that opens the tags in the plot. An N-1 row has a "run as scenario" link.

Non-power models: the Power tab is disabled when the diagram has no power block (`model.rs`, `power: Option<PowerDef>`). The tab shows "No power model in this diagram".

### Part C: Scenarios tab

- The user builds a list of what-ifs from a form. The form offers outage, load growth, generator out, and a breaker write.
- POST `/api/diagrams/{name}/analyze/scenarios` runs each scenario on a clone and returns the same report shape as the Power tab, plus a delta against the base.
- The compare view shows base, scenario, and delta side by side for voltage, flow, loss, and violations.
- Tag writes in a scenario apply to the clone and not to the live run. Studio never writes to the live run from this tab.
- For non-power models, tag-write scenarios run a short offline run in the style of `actions::simulate` (`actions.rs`) on a fresh Model, and the tab shows the resulting trace. This gives the waterway a what-if.
- The same list can later feed a campaign runner. That runner is out of scope here.

### Part D: Anomalies tab (last)

- A subscriber to the run broadcast feeds each event to a detector set. The detectors run in a separate task and never block the run thread.
- The baseline (the user's decision, option C):
  - If the diagram has a saved baseline, the detectors use it from the first sample. The user makes a saved baseline with "mark this run as baseline" on a clean run. Studio saves the fitted detector state as a file in the diagram folder, next to the scenario files.
  - If the diagram has no saved baseline, the first N samples (default 5 minutes of run time) fit the baseline. The tab shows "learning" until then. The user can press "relearn" to refit.
  - The tab always shows which baseline is in use: the saved one with its date, or "learned from this run".
  - A saved baseline that names tags the diagram no longer has ignores those tags. A tag with no baseline value learns from the current run.
- Detectors (all from libraries, see Approaches part 3): a forecast band for each analog tag (augurs-ets), a PCA residual for each tag group from Part A (linfa-reduction), a peer-outlier score inside each group (augurs-outlier), and a Gaussian mixture score for groups with more than one normal mode (linfa-clustering). Binary tags use a rate-of-change count against the baseline. The glue fits each detector on the baseline and scores each new sample.
- Output for each tag: score, a flag, and the since-when time (the first sample of the current flagged streak).
- Guard against flag floods: a flag needs the score over a threshold for K samples in a row. A tag that flags for a long time moves into the baseline only when the user accepts it. The tab shows a top-N list and a count, not every tag.
- Pushed through the `analyze` SSE event at 1 Hz, not at the 10 Hz event rate.
- The scored tag list has the same cap as `MAX_STUDIO_TAGS` (50,000). The detector must cost a bounded time for each event. The builder must measure this.

### Part E: Fix suggestions for violations

The user asked for suggested fixes when the rule checks of the Power tab find a problem. A rule check is a limit check: bus voltage out of its range, branch loading over 100 percent, a generator held at its Q limit, an island, or a solve that does not converge.

- For each violation, the tool makes a short list of candidate fixes from these rules (Claude's proposal, in the order that operators use them):
  - Low voltage at a bus: raise the voltage setpoint of the nearest generators, switch in a shunt capacitor near the bus, change the tap of the transformer that feeds the bus, then shed load at the bus.
  - High voltage: the same actions in the other direction.
  - Branch overload: move generation between the generators at each end of the path, close an open parallel branch, then shed load past the branch.
  - Generator at its Q limit: the voltage actions above, at that generator's bus.
  - Island or no convergence: close the branch that separates the island, if it is out of service.
- "Nearest" means the fewest branches away. PTDF sensitivities replace this rule when tier 2 adds them.
- Each candidate is applied to a copy of the snapshot and solved again. The list shows only candidates that remove the violation and add no new one. It ranks them by the number of violations removed, then by the size of the change. Setpoint changes rank before switching, switching before redispatch, and redispatch before load shed.
- Each suggestion shows the action, the violations it removes, and the new worst value. A "try as scenario" button copies it into the Scenarios tab.
- The tool never applies a fix to the live run. The user applies it with a scenario or a tag write.
- The same fix rules run on each N-1 row that has violations, on request, because a full pass over every row costs too much time.
- Non-power models get no fix suggestions in this version.

## Verification

- Power flow: compare to MATPOWER and pandapower on case9 to case300. The repo already has this harness (`tests/verify_power.rs`, goldens made at test time). Gates stay at VM 1e-6 pu and flows 1e-4 MW.
- Loading, losses, and violations: add golden checks against pandapower results. Check the PowerWorld-class anchor with TAMU ACTIVSg200 (`tests/verify_tamu.rs`, `make tamu`).
- N-1: compare each outage case to a direct pandapower run with that branch out of service.
- Detectors: unit tests with synthetic series (step, drift, noise, constant, a pump that switches between two normal modes). Include a test that a noisy normal tag does not flag. The tests cover the glue code, not the libraries. Mutation test the changed lines.
- UI: vitest for the new store and group logic. Playwright for the pop-out and the Analyze tabs.
- Timing: a test that the live run keeps its step budget while an N-1 runs.

## Sub-projects and order

1. Plots: a54j (pop-out, lifted history), nohw (group picker, block type join).
2. Power tier 1: the limits and `RATE_A` wiring, the what-if entry point, the violation list, the PF report endpoint, and the Power tab.
3. Scenarios: the edit list, the compare view, the Scenarios tab.
4. Fix suggestions: the rule table, the candidate solve loop, the suggestion list in the Power tab, and the "try as scenario" link. It needs sub-projects 2 and 3.
5. Anomalies: the detector module, the subscriber, the `analyze` SSE event, the saved baseline file, the Anomalies tab.
6. Tier 2: PTDF/LODF first (reuses the DC matrix `make_bdc`), then short circuit, PV/QV, OPF.
7. Later: outcome prediction from stored runs.

Related beads: ferrofire-aeg (flat start) affects sub-project 2 and 3. Claim a new bead for each sub-project before work starts.

## Decisions after the builder check

A builder read this document and asked 8 questions. Claude settled 7 of them. These decisions override the text above where the two differ.

1. The base state is the live state. The user asked for analysis "right there on the live data". The run thread owns the `Model`, and `Model` does not implement `Clone`. Between two ticks, the run thread answers a snapshot request with a copy of the effective power case (`Power::effective()`). The analysis runs on that copy, off the run thread. A snapshot costs one case copy, so the run keeps its tick budget.
2. A scenario has two kinds of edits. A power edit (outage, load scale, generator out, or a write to a power tag such as a branch status) applies to the snapshot at once, and the tab shows the result in under a second. A cyber edit (a write to a tag that reaches the power network only through device logic, such as a PLC coil that trips a breaker) needs the full model. It runs as a short offline run on a fresh `Model`, the same way as `simulate` in `src/studio/http.rs`. The run starts from the diagram, so its result is a preview from the initial state, and the tab labels it that way.
3. Q limits: `pf::Opts` already has `enforce_q_lims` (PYPOWER ENFORCE_Q_LIMS), off by default. The Power tab solves with it on and reports each generator held at a limit. The solver does not change. The MATPOWER and pandapower goldens run with the same option on both sides.
4. N-1 is one request with a time limit (default 30 s). The answer lists every outage that finished in that time, with a row for each outage that did not converge, and a line that tells how many outages were not run. A job queue with progress is out of scope until a case needs more than 30 s.
5. Branch loading is MVA flow divided by `RATE_A`, as MATPOWER does it. A branch with `RATE_A` = 0 has no limit and gets no loading number. The golden test compares the flows, which both tools give, and computes the loading from them.
6. A cyber-edit scenario runs for 60 s of model time by default. It traces the tags that the scenario writes and the tags that are picked in the plots. The compare view shows the base trace and the scenario trace in one plot for each tag.
7. The `analyze` SSE event goes on the run's existing event stream, with its own cap.

Question 5 (how Anomalies learn what is normal): the user picked option C. Part D describes it.

## Open items for the builder

- Measure case300 and larger solve times to choose the N-1 thread budget.
- Decide the fix for ferrofire-aeg, or show "did not converge" as a result.
- Choose the final default for warm-up length, threshold, and K.
- Decide how long to keep a stored run for ML training. Nothing records runs today, and labels would need a joined event log of faults and writes.
- Decide whether `analyze` events need a cap for 50,000-tag diagrams.
- Decide the feeder report scope.
