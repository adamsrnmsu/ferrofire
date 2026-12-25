# IEEE 8500-node feeder in real time: design

Bead: ferrofire-7ou (follow-on), epic to be created with this document. The panel's full report, with every measurement
and where it came from, is in `2026-11-26-ieee8500-panel.md` next to this file.

## Intent

ferrofire should run the IEEE 8500-node test feeder, an unbalanced three-phase distribution feeder, as a provider in
real time. It should step at 0.05 s, publish the tags field devices read every step and the full tag set on a slow
clock (amended 2026-11-27, below), and its results should match OpenDSS. The user's purpose is a
**scale benchmark**: show that ferrofire handles a big distribution feeder on ordinary range VMs, with no special
hardware. There is no range event date and no existing bennu configuration whose tag names must be matched.

A second goal applies to every model, not only this one: **know ahead of time whether a model will keep up**. Range
staff should learn that from a command run before an event, not from a silent overrun during it.

## Why ordinary CPUs are enough

The user asked why OPAL-RT, RTDS and Speedgoat need special hardware. They run electromagnetic-transient (EMT)
simulation:
- the time step is 1-50 µs;
- the deadline is hard;
- they connect to physical relays and inverters through analog I/O.

ferrofire does quasi-static phasor power flow:
- one steady-state solution per 50-100 ms step;
- the deadline is soft;
- results reach field devices over DNP3 or Modbus, polled every second or so.

EMT, IEC 61850 Sampled Values, waveforms and hardware in the loop are out of scope here (see Non-goals).

## Goals

1. The 8500 feeder runs as a ferrofire model at `dt = 0.05 s` and meets the bench pass rule (below) on an idle arm64
   core and on the target range VM class.
2. Static agreement with OpenDSS: every node is within 1e-3 pu of an OpenDSS run at tolerance 1e-8.
3. Dynamic agreement: with regulator and capacitor controls in time mode, trajectories match OpenDSS within one tap
   position and one control delay, and final tap and capacitor states are identical.
4. **Amended 2026-11-27:** the tags field devices read are published every step; the full set is published on a slow
   clock (see "Amendment after the baseline"). Originally: every tag published every step. The skeptic counted about
   103,000 tags under pybennu's bus and line scheme (the baseline measured 368,756), which
   is about 80 MB/s of datagram text at 20 Hz as published today. A stock bennu field device receives them unchanged.
5. `ferrofire bench MODEL` exists and works for every model, not only the 8500. Every running provider publishes
   overrun, lag, worst-tick and converged tags.
6. One self-contained executable per model (`ferrofire bundle`), on x86_64 and aarch64.

## Non-goals

- EMT, waveforms, harmonics, IEC 61850 Sampled Values, hardware in the loop.
- GPU offload. One solve takes about 0.17 ms on one core (measured); range VMs usually have no GPU. Revisit only for
  batched scenario sweeps, or a model about 100 times larger.
- Partitioning the feeder across cores. Revisit only if an on-target bench overruns after the single-thread work below.
- PV and inverter controls, fuses, reclosers, line-drop compensation, and load models other than the one below. The
  stock feeder has none of these. They are follow-up beads if scenarios need them.
- Loading OpenDSS into ferrofire, bundled or with `dlopen`. The user chose a solver inside ferrofire. OpenDSS is used
  only at authoring time and in tests.
- Vendoring the 8500 data files. The licence of the feeder data is unverified, so models read user-supplied files.

## Anti-goals (a failure even if it works)

- A step that overruns, or a solve that does not converge, without a tag and a log line saying so.
- Results that drift from OpenDSS with no test catching it.
- Any LGPL or other non-permissive code inside the executable.
- A slower 9-bus or waterway: existing models must not regress (their trace-equality tests stay green).

## Constraints

- The gates in `docs/quality.md` apply to all new Rust code:
  - clippy `-D warnings`;
  - CRAP < 10 per function;
  - dryer < 0.8;
  - mutation testing, 0 survivors (scoped runs; whole-tree takes hours, bead ferrofire-xkw);
  - cargo-deny licences.
- Builds run in the `ff-rust` container. OpenDSS for authoring and tests runs in the existing `ff-physics:22.04` image
  (OpenDSSDirect.py 0.7.0).
- The datagram v1 wire format and the REP protocol do not change.
- The time base is the existing engine, which schedules absolute deadlines (`bennu::engine`); its behaviour for
  existing models is unchanged.

## Approaches considered

| | Approach | Trade-off | Verdict |
|---|---|---|---|
| A | **Native solver, "exporter" form.** A Python script, run at authoring time and not shipped, has OpenDSS compile the `.dss` files and export the network admittance matrix, plus the data for regulators, capacitors, switches, loads and controls. Rust solves on a sparse LU. | One executable, permissive licences, all code gated. Unbalance, mutual coupling and the service transformers all arrive inside the exported matrix, so Rust needs none of those models. 3-6 weeks (estimate). Authors need OpenDSS at build time. | **Picked by the user** |
| B | Load DSS C-API (OpenDSS) with `dlopen` from the VM image, as `src/helics/ffi.rs` loads libhelics | 1-2 weeks; exact OpenDSS behaviour. Needs a native library on every VM; KLUSolveX is LGPL-2.1; the engine sits outside the gates. | Rejected by the user; kept as a named fallback |
| C | Balanced positive-sequence equivalent in today's solver | Cheapest. But 1,870 of 2,522 primary buses are single-phase, and one regulator bank sits at taps 11, 7 and 1 across its phases, so the feeder it models is not the 8500. | Rejected |

## Design

### Authoring path

- `tools/dss-export/export.py`, run in `ff-physics:22.04`, takes a `.dss` master file and writes an exported feeder
  directory. The directory holds:
  - the sparse system admittance matrix with every element in;
  - the primitive admittance blocks of the 12 regulators, 10 capacitors and switch lines, so Rust can restamp them;
  - a load table: bus, phases, kW, kvar, Vminpu, Vmaxpu, Vlowpu and model;
  - the regulator and capacitor control settings;
  - node and bus names in OpenDSS order;
  - the OpenDSS reference solution at tolerance 1e-8.
- The file format is the builder's call, with these requirements:
  - it carries a version;
  - Rust reads it without new crates beyond what cargo-deny allows;
  - `ferrofire bundle` carries it, as it already carries case files.
- A model references the exported directory from its `power` section. A v2 diagram gets a "Feeder" power block that
  points at it. Whether that block lowers onto a new v1 power kind, or onto a new `power.feeder` key, is the builder's
  call.

### Solver (Rust)

- **Method:** fixed-point current injection on a sparse LU of the exported admittance matrix. Panel figures for the
  8500: 3-17 iterations per event at 1e-4 (measured); a solve takes 0.17-0.18 ms at p50 (measured in a Rust prototype).
- **Ordering once:** the fill-reducing ordering is computed once at load, on the all-switches-closed pattern. Later
  changes refactor numerically on that ordering; fill stayed constant across 41 variants (measured). Today `factor()`
  orders on every call, which costs 154-189 ms at this size.
- **Restamps:** three small restamps (tap, capacitor, switch), each touching a few entries.
- **Loads:** OpenDSS load model 1 as the 8500 data uses it.
  - Constant power between Vminpu and Vmaxpu.
  - Below Vminpu, current falls linearly down to Vlowpu.
  - Constant impedance outside those limits.
  - The simpler flat version is wrong by 3e-3 to 1e-2 pu once loads fall below 0.88 (measured).
- **Iteration cap:** 30 per step (20 until 2026-12-24: 4 of 14,772 switch ticks of the 8500 need up to 26). Unfinished work carries to the next step, and the `converged` tag reads false until
  it finishes. With controls (2026-12-24), the tolerance is 1e-7 and the cap is 100 per solve.
- **Dead sections:** an isolated section with no source must not make the matrix singular. The builder chooses how:
  a tiny shunt as OpenDSS uses, or island detection that zeroes the section. Voltages there read 0.
- **Controls:** regulator and capacitor controls run in time mode on the step clock: band, delay, tap limits, and
  capacitor on/off by voltage. Static control mode broke real time in the panel's tests, so it is not used.
- **Operator writes:**
  - each regulator and capacitor gets an auto/manual tag; a manual write holds;
  - a regulator on a dead section holds its tap (OpenDSS runs it to +16);
  - switches and breakers are writable as today.
- **Sparse LU entry:** `lu.rs` gains a sparse input path, with ordering split from numeric factorisation. Converting
  `pf.rs` (the balanced solver) to sparse storage is a separate bead and not needed here.

### Tags

- Names follow pybennu's OpenDSS provider scheme for buses, lines, transformers, regulators, capacitors and switches.
  This is the scheme the skeptic counted at about 103,000 tags. The builder confirms it against pybennu's source and
  records any departure.
- **Superseded 2026-11-27** by "Amendment after the baseline". Originally: every tag is published every step (user's
  choice). The publish path must sustain that inside the bench pass rule
  without changing the wire format. The builder measures the current cost first (`engine_tick` snapshots and formats
  every tag as text), then optimises inside the format: for example, reuse buffers and avoid re-formatting unchanged
  values. Whether stock bennu field devices accept datagrams carrying only changed tags is unverified. If they do, that
  is an option; if not, every step carries every tag.

### Knowing ahead of time

- **`ferrofire bench MODEL [--dt S] [--seconds N] [--json]`** times the whole tick with the model's real tag set: apply
  writes, solve, snapshot, format, chunk, and send to a local sink.
  - It drives the worst event classes:
    - cold start;
    - each writable switch opened and reclosed;
    - each tap stepped;
    - each capacitor toggled;
    - a large load swing;
    - a few hundred simulated seconds with controls acting.
  - For each class it reports p50, p99 and max against dt, maximum iterations, non-converged steps, bytes and
    datagrams per publish, and the lag the engine would build up.
  - **Pass rule:** max < 50% of dt, p99 < 25% of dt, and no non-converged step outside cold start. The exit code is
    non-zero on a fail. With controls (2026-12-24), the p99 limit is 30% of dt.
  - The result and host class can be written into a bundle, so that `ferrofire run` warns when it runs on a different
    host class.
- **`ferrofire validate` static screen:**
  - It refuses a case whose storage will not fit; the balanced solver today would ask for about 2 GB at this size.
  - It predicts the worst tick (refactor + iteration cap × (solve + injection) + publish) from constants calibrated
    by a short micro-benchmark on the host, and warns above 25% of dt (30% with controls).
  - It warns on published tag count.
- **Run-time tags on every provider:** `ferrofire.overruns`, `ferrofire.lag_ms`, `ferrofire.worst_tick_ms` and
  `ferrofire.converged`, plus a rate-limited log line. This absorbs bead ferrofire-11m.

### Parallelism

- Single thread by default.
- If the on-target bench shows overruns after the work above, the first step is to move the solve to one worker
  thread, while the tick publishes last-good values with `converged = false`.
- The next step is low-rank updates for taps and capacitors.
- One thread per feeder when a range runs several.
- No GPU, and no per-lateral partitioning (see Non-goals).

## Phasing (each step useful on its own)

1. **Bench and guard:** `ferrofire bench`, the run-time tags and the validate size guard, for every existing model.
2. **Sparse LU trial (1-2 days):** a sparse input to `lu.rs`, with ordering split from the numeric factorisation,
   taken through CRAP and mutation testing. This prices the remaining work, and its result decides whether the
   3-6 week estimate holds.
3. **Baseline:** run bennu's own OpenDSS provider on the 8500 and record solve time, publish time and message size.
   This is the bar to beat.
4. **Exporter and network solve:**
   - the export script, the solve, the load model and the restamps;
   - tests against OpenDSS on IEEE 13 and 123, then the 8500, using the panel's 60 tap, capacitor and switch events
     plus capacitor close, reclose and per-phase switching;
   - the 8500 then runs with operator-driven taps and capacitors.
5. **Controls (time-boxed):** regulator and capacitor controls with delays, auto/manual tags and dead-bus hold, checked
   against OpenDSS time mode.
6. **Publish path (amended 2026-11-27):** device tags every step, the full set spread over a slow clock.
7. **Range VM benchmark:** on x86_64 and aarch64 range VMs under contention. If it fails: a worker-thread solve, then
   low-rank updates.

## Acceptance

1. Static: every node within 1e-3 pu of OpenDSS at 1e-8, for the base case and every one of the 60 panel events.
2. Dynamic: time-mode trajectories within one tap and one control delay, with identical final states.
3. `ferrofire bench` passes at `dt = 0.05 s`, publishing as amended 2026-11-27 (device slices every step, the full set
   spread over its slow clock):
   - on one arm64 core;
   - on an x86_64 and an aarch64 range VM under contention, or with a reported number when the VM class cannot pass,
     together with the next step from Parallelism.
4. A bundled 8500 provider feeds a stock bennu field device, and `ferrofire probe` reads a regulator tap and a bus
   voltage. The full-set receipt test (Settled, 1) reports its loss and value age.
5. Existing tests unchanged and green; the gates hold.

## Settled after the builder check

Calls marked "my call" were made by the orchestrator, not the user; check them.

1. **Every tag at 20 Hz is the user's target, and the result is measured, not assumed.** (Superseded 2026-11-27 by
   "Amendment after the baseline"; the receipt test stays, run against a device's slice and the slow full set.)
   - Acceptance gains a receipt test: a stock bennu field device subscribed to the full set for 10 minutes. It reports
     datagrams lost and the age of the newest value per tag.
   - Because this is a scale benchmark, a measured shortfall on a VM class is an acceptable result when it comes with
     its numbers and the next step (my call). Publish work (phase 6) is planned as expected work, not as a contingency.
2. **The 0.05 s step is the user's target.** The worker-thread solve (Parallelism, step 1) is planned as expected work
   after phase 5, not as a contingency.
3. **Tag scheme (my call).**
   - pybennu's OpenDSS provider source is local, in the bennu checkouts (`~/git/sceptre-bennu`, and `bennu/` in the
     everything-burger worktrees). The builder reads the exact names there.
   - Bennu is GPL-3.0, so nothing is copied; only the naming is followed.
   - Line, transformer and regulator quantities (currents, powers, taps) are in scope. The export therefore also
     carries each element's primitive admittance and its terminal node indices.
4. **Dynamic oracle (my call).**
   - The oracle is OpenDSS in `controlmode=time` with `stepsize = dt`, one solve per step.
   - Delays count from the first step whose solved voltage is outside the band.
   - A tap or capacitor change applies on the next step's solve.
   - Pass: every regulator's tap differs from OpenDSS by at most one position at every step. Each tap or capacitor
     change happens within ±1 step of the delay, quantised to dt. Final states are equal.
   - If the controls miss their time box, ship operator-driven taps and capacitors (manual tags only) and file the
     controls as a follow-up bead. Option B stays closed.
5. **Loads (my call).** Only OpenDSS load model 1 (above). The panel flagged ZIP loads as needed for convincing
   voltage-attack scenarios, so ZIP goes in a follow-up bead; the export records each load's model number so it can be
   added without a format change.
6. **Test data (my call).**
   - The 8500, IEEE 13 and IEEE 123 `.dss` files are fetched at test time from the dss-extensions test-case repository
     by a pinned commit, the way `bench/physics` copies bennu's feeder. They are not vendored.
   - `tools/dss-export/events.py` regenerates the panel's event set deterministically: each tap ±1, each capacitor
     open and close, each switch open and reclose, per-phase switching, and a 2-switch island.
   - IEEE 13 and 123 run in `make check`, using cached exports committed as test fixtures (small).
   - The 8500 runs in `make ieee8500`, a manual gate that is part of acceptance, not CI.
7. **Target VMs (user: not known yet).** Plan for the worst case: 2 shared vCPUs, x86_64 and aarch64. Benchmark first
   on the Lima arm64 phenix rig, which is available. Report a number per VM class as each becomes available.
8. **The sparse LU (my call).**
   - A new sparse path beside the dense one, using the 2n-real expansion the panel prototyped, with ordering
     (`order(pattern) -> Order`) split from numeric factorisation (`refactor(&Order, values)`). The dense path is left
     as it is for existing models.
   - If the phase 2 trial runs past 2 days, or cannot pass CRAP and mutation testing, work stops and the user decides
     before phase 4.

## Left to the builder

- The exported file format.
- How the dead-section singularity is avoided.
- Whether the feeder is a new v1 power kind or a new key.
- Publish optimisations within the wire format.
- Thread layout, if a worker thread turns out to be needed.
- Calibrating the static estimate's constants.

## Amendment after the baseline (2026-11-27)

The baseline (`docs/bench/results/ieee8500-baseline.md`) measured 368,756 tags under pybennu's scheme, 16.6 MB and
11,485 datagrams per full publish, and stock bennu losing part of 21 % of its publishes at one publish every 2.5 s.
Every tag at 20 Hz would be about 7.4 million tag values, about 330 MB/s, which every listening field device would also
have to parse. Ferrofire's measured publish ceiling is about 3.2 million tag values a second on one core (8,112 tags at
398 Hz, `docs/bench/max-rate.md`).

**The user's decision:** publish the tags field devices read every step (20 Hz), and the full set on a slow clock.

**What this rests on (read, not assumed).** A stock bennu field device applies each point of each datagram on its own:
`InputModule.cpp` splits a datagram into points, applies the ones it knows and counts the rest as unknown. A multi-
datagram cycle is already a run of partial messages (8,112 tags, about 160 datagrams a cycle, lost nothing on stock), and
the live range ran per-RTU groups to stock RTUs (`datagram-v1-bench.md`, section G). So a message carrying only some
tags is safe, and the wire format does not change.

**My calls (check them):**
- **Device tags are the existing slices.** `publish_slices` in the model and `--publish-tags ENDPOINT=a,b,c` or
  `ENDPOINT=@config.xml` (a bennu field-device config) already give each RTU an endpoint carrying only its tags. They
  publish every publish period, which for the 8500 is every step.
- **The full set gets its own period**, `publish_full_rate` in the model and `--full-rate SECONDS` on `run`. Unset, it
  is the publish period, so every existing model publishes exactly as before; the 8500 model sets 2 s (pybennu's own
  clock).
- **The full set is spread, not burst.** With a full period N times the publish period, each publish tick sends the next
  1/N of the full set's tags, in snapshot order, wrapping round. The whole set refreshes every full period and each
  tick's cost stays flat (368,756 / 40 is about 9,200 tags a tick, inside the measured 8,112-tag envelope). Sending it in
  one tick cannot meet max < 50 % of dt.
- **REP reads stay exact:** every tag's value is current at every step, so a READ of any tag sees the latest solve. The
  phase 4 bench decides whether computing every tag every step fits; if it does not, the fallback is computing element
  quantities only for tags a slice, this tick's share of the full set, or a REP read needs.
- **String-valued pybennu fields** (`name`, `bus`, `phases`, `source_bus`, `dest_bus`, `winding*_bus`,
  `winding_pattern_*`) are not published: ferrofire tags are analog or binary. Values are not rounded to 3 decimals as
  pybennu does.
- **Plans.** Phases 4 and 6 are one plan (exporter, network solve, tags, writes, dead sections, event parity, the full-set
  clock). Controls (phase 5, time-boxed) and the range VM run (phase 7, live rig, arm64 now, x86 when a VM class exists)
  are separate plans, each approved on its own. The v2 diagram "Feeder" block is a follow-up bead.
