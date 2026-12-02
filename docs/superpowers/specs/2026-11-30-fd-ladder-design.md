# Field device runs ladder programs from studio

Bead: `ferrofire-5mi5`. Status: design for the builder. Date: 2026-11-30.

## Intent

The user asked whether a ferrofire field device can take a ladder file produced by ferrofire studio and run it. Today it
cannot. `ferrofire field-device` (`src/fd/`, `docs/field-device-spec.md`) runs only bennu's `<logic>` text block from the
sceptre `config.xml`. Ladder programs run only in the `plc` block inside a model (`src/model/diagram/ladder.rs`,
`docs/ladder.md`), and TC6 import and export live in `src/model/diagram/tc6.rs`. On a SCEPTRE range the usual answer is
OpenPLC beside a bennu field device. The user picked option 1 over option 2 (studio exporting lossy `<logic>` lines):
the field device itself runs the ladder program, like OpenPLC would, and "hopefully the same ferrofire binary could
run it". So: one binary, `ferrofire field-device`, no new executable. A range builder draws the control program in
studio, exports it, points `config.xml` at the file, and the RTU stand-in is a PLC that Modbus, DNP3 and IEC 104 clients
see like any other device.

## Goals

1. `config.xml` names a ladder program file; `ferrofire field-device` loads and runs it. Two file forms: studio's program
   (one entry of the `programs:` map, as JSON or YAML) and PLCopen TC6 `.xml`, including OpenPLC Editor files, through
   the existing importer.
2. The program runs in the device's scan cycle with the same solver and semantics as the `plc` block: read inputs,
   solve rungs top to bottom, write outputs; TON/TOF/TP, CTU/CTD, compare, move, math (`docs/ladder.md`).
3. IEC 61131-3 variables map onto the device's tags: `%I` variables read tags, `%Q` variables write tags. Writes take
   the existing path to the provider and are served over every protocol like any other tag.
4. An unmapped, mistyped or misdirected variable is refused at startup with an error that names it.
5. `ferrofire watch` restarts the device when the ladder file changes, as it does for the config.
6. The studio round trip is documented: build, export, point `config.xml` at the file.
7. Tests: the seal-in program against a provider model (tank start/stop) driven over Modbus, matching the `plc`-block run
   step for step; and an OpenPLC-style TC6 file deployed the same way.

## Non-goals

- Structured Text, IL, FBD, SFC; online edit of a running program; forcing variables from the field device.
- OpenPLC's own Modbus map file or runtime protocol. The device already serves Modbus from its tags.
- A hot swap that keeps timer and counter state across a program change. The device restarts.
- Several ladder programs or tasks on one device. One device, one program.
- New protocol, provider or wire behaviour. Datagram, `WRITE=` and the protocol servers are untouched.

## Anti-goals

- A second ladder solver. The fd must not grow its own interpreter of rungs that can drift from the `plc` block.
- Any change to the bytes of a stock bennu `config.xml`, its parse result, its `<logic>` behaviour, or the published bytes
  of an existing model. A config with no `<ladder>` element takes no new code path.
- Copying or linking OpenPLC code (GPL-3; behaviour comes from IEC 61131-3 and PLCopen only, as in the plc design).
- Driving real hardware. Tests use `127.0.0.1` fakes only.

## Constraints

- The `plc` block has no standalone interpreter. `ladder::lower` turns a program into v1 `Doc` states and expression
  outputs inside a diagram, and `Model::compile` runs them (`docs/ladder.md`, "How it runs"). "Same solver" therefore
  means reusing `lower`, not porting rung logic.
- The fd cycle (`src/fd/scan.rs`): every `cycle-time` ms (default 1000, plus the work), `Logic::scan` reads the store,
  queues writes; each `Output` sends queued external writes as one `WRITE=` and acks into the store; then
  `apply_internal`. Lines never see a result written in the same cycle (SPEC 3.4). Ladder must fit that shape.
- Tags have a fixed kind from the config (`binary` or `analog`, SPEC 3.2). Ladder variables are `BOOL` or `INT`.
- `Config::parse` takes an XML string and has no file access besides what the caller gives it; tests parse strings.
  A ladder file read must not break that (the loader resolves it, relative to the config's directory).
- `ferrofire watch` hashes the firmware and the config file only, and restarts on a stable change (`src/watch.rs`).
- A diagram's `programs:` shape and TC6 import rules (one LD pou, names folded to lowercase, subset refusals) are fixed
  by `docs/ladder.md` and `docs/studio.md`; the fd consumes them, it does not change them.

## Approaches

1. **The field device runs the program (chosen by the user).** Same binary, a new `<ladder>` element, the ladder
   lowered onto the existing model engine inside the device. Cost: a bridge between store tags and model tags.
2. Studio exports lossy `<logic>` lines. Rejected by the user: counters, timers and seal-ins do not survive a
   textual substitution dialect, and the result would not be the program the user drew.
3. OpenPLC beside a bennu field device, exchanging I/O over Modbus. What ranges do today; stays available, not replaced.

Within approach 1, how to run the solver (orchestrator's call, see below): a private one-block `Model` compiled from the
program by `lower`, stepped once per device cycle. The alternative, extracting a standalone interpreter from `lower`'s
output, was rejected as a second evaluator and a larger change.

## Decided by the user

- Option 1: the same `ferrofire field-device` binary runs the ladder program; no new executable.
- `config.xml` names a ladder file exported from studio, in studio's program form or as PLCopen TC6 `.xml` (OpenPLC
  Editor files included, via the existing importer). The exact element is left to the design (below).
- Stock bennu `config.xml` files without the new element are byte-for-byte unaffected.
- The program runs in the device's scan cycle with the plc block's solver and semantics; the scan period is tied to the
  device's cycle time and stated.
- `%IX`/`%IW` read the device's datastore points (provider-fed and protocol-written); `%QX`/`%QW` write its output
  points, so they go to the provider over the existing write path and are served over Modbus, DNP3 and IEC 104.
- Unmapped or mistyped variables are refused at startup with clear errors.
- `ferrofire watch` restarts or hot-swaps the device when the program file changes.
- Studio "Export for field device" only if small; the round trip is documented either way.
- Tests: seal-in against a provider model, over Modbus, matching the plc-block run step for step (deterministic where
  the cycle allows, otherwise stated tolerances), plus an OpenPLC-style TC6 file deployed the same way. HIL rule: only
  `127.0.0.1` fakes.

## Orchestrator's calls

- **The element is `<ladder>`, a child of `<field-device>`, beside `<logic>`:**
  `<ladder><file>start_stop.json</file><program>start_stop</program><map>...</map></ladder>`. Reason: it matches the
  existing child-per-feature layout (SPEC 3.1) and a stock parser ignores unknown children, so old config consumers do
  not break. `<file>` is required, relative paths resolve against the config's directory. `<program>` picks the pou or
  program name and is required only when a TC6 file holds several LD pous (the importer lowercases names).
- **The file form is sniffed from content, not the extension.** First non-blank character `<` is TC6, else JSON or
  YAML parsed as a `Program`. Reason: OpenPLC users name files freely, and the failure message can name the form tried.
- **`<logic>` and `<ladder>` may coexist, and run in the same slot.** Both read the store as it was at the start of the
  cycle and queue their writes; ladder results are queued after logic's, so nothing sees another's same-cycle result.
  A tag written by a `<logic>` line and by a `%Q` variable is a startup error. Reason: one writer per tag keeps the
  order irrelevant and the run deterministic; a two-writer tag would hide a range-design mistake.
- **Mapping is by variable name with explicit override.** A variable maps to the tag of the same name; a
  `<map><var name="start" tag="var_rtu1_I1"/></map>` entry overrides it. There is no address convention (`%IX0.0` to the
  Nth input point), because stock `config.xml` tag names carry no ordering and OpenPLC's own map is a separate file that
  a guess would silently diverge from. The `%I`/`%Q` address fixes direction only: `%I` must not be written by the
  program's own rungs (the existing check), and a `%Q` variable must be a tag the device can write. Internal variables
  (`%M` or no address) need no tag. Reason: explicit names are greppable and fail loudly.
- **Startup refuses, naming the variable:** no tag of that name and no map entry; a `%I` or `%Q` variable mapped to an
  unknown tag; kind mismatch (`BOOL` needs a `binary` tag, `INT` an `analog` one); a `%Q` tag that only an `<input>`
  point backs (the provider would overwrite it); two `%Q` variables on one tag; a map entry for a variable the program
  does not have. A TC6 or program file that the importer or `ladder::check` refuses fails the load with their message
  and the file name. All are `ConfigError`s, so `--strict` is not needed to get them.
- **The program runs in a private `Model`, one step per device cycle.** The fd builds a diagram with one `plc` block
  (`scan: 1`), one `input` block per `%I` variable and one `output` block per `%Q` variable, calls `lower` and
  `Model::compile`, sets `dt = cycle_ms / 1000`, writes the mapped store values into the model's input tags each
  cycle, steps once, and queues the `%Q` outputs for tags whose value changed (same compare-and-queue rule as
  `<logic>`). Reason: this is the same solver by construction, and the scan period is exactly the cycle time.
  A `plc` block with `scan: n` therefore matches a device whose cycle is `n * dt`.
- **Scan period is `cycle-time` (default 1000 ms), plus the work, as for `<logic>`.** Timer presets round up to whole
  cycles exactly as `docs/ladder.md` says for scans (PT 3000 ms on a 500 ms cycle fires on the 6th true scan). The
  period drifts by the cycle's work time, so a test against the plc block compares scan by scan, not by wall clock.
- **Words:** `INT` inputs read an `analog` tag truncated toward zero and clamped to -32768..32767, as the plc input
  latch does. An `INT` output queues an integral double. A Modbus holding register over such a tag needs a
  `min-value`/`max-value` range that holds the integers the program writes (SPEC 4.1 scaling); that is the config
  author's job and is documented.
- **`ferrofire watch` hashes the ladder file with the config.** It reads the config's `<ladder><file>` (a small
  read of that element, path resolved against the config) and adds the file to the pair it already hashes; a stable
  change on either restarts the device. The device restarts, it does not hot-swap, so timer and counter state is lost
  on a program change. Reason: restart is the existing, tested path and a swap would need state-migration rules.
- **Studio gets no new code unless the builder finds it under about 20 lines.** Export already writes TC6 and an
  OpenPLC-style file is accepted. A `GET .../programs/{program}` route that returns the program's JSON would give the
  other form; it is optional. The round trip is documented in `docs/field-device-ladder.md` either way.
- **Docs.** New `docs/field-device-ladder.md` (element, mapping rule, scan semantics, deploy and watch, round trip, the
  Modbus range note), with a short pointer in `docs/field-device-spec.md` section 3.1 and in `docs/ladder.md`.
- **Tests, as named in the bead.** A fd test config with the tank-start-stop program (`<ladder>`, a `127.0.0.1` fake
  provider that models the tank, Modbus on `127.0.0.1`), the same program as a `plc` block in
  `models/tank-start-stop.yaml`, compared scan by scan on the `motor` and `alarm` outputs; a second run with a
  hand-written OpenPLC-style TC6 file (`tests/fixtures/tc6/start_stop_ton.xml` or its sibling). Config-load tests cover
  every refusal above and the no-`<ladder>` stock config parsing unchanged.

## Left to the builder

- Where the loader reads the file: the config parse is string-in, so the file read and the model build sit in
  `fd::load`/`Config::from_device` with the base directory passed in, keeping `Config::parse` tests string-only.
- Whether the output of scan N is queued on the same cycle or the next. The plc block shows an output one `dt` after the
  scan that solved it; the fd must match the plc block's output sequence scan for scan, and the test pins whichever
  step order does. State the choice in `docs/field-device-ladder.md`.
- Whether `JSON` is parsed with `serde_yaml` (JSON is YAML) or `serde_json`; both are already in the tree, check first.
- How a cycle with the provider down behaves: the existing queue-and-retry applies to ladder writes unchanged.
- The `watch` stability rule for the ladder file: same two-poll rule as the pair today.
- The tolerance wording if the Modbus-driven comparison cannot be exact; prefer scan-count equality and say so.
- Mutation on added lines, per the repo gate; and a bead for anything found on the way (for example the studio JSON
  export route, or `functionBlock`/ST programs).

## Builder-check answers (orchestrator's calls)

Each is the orchestrator's call, made to serve the approved request; none changes what the user asked for.

- **Model access.** Add one additive `pub fn` in `src/model/diagram/ladder.rs` (re-exported) that builds the private
  one-block `Model` (plc `scan: 1`, input and output blocks) from a `Program` and a var-to-tag map. `lower`, `check`
  and `compile` keep their behaviour and visibility. Proof: existing model tests and byte-compare tests stay green.
  Reason: the fd cannot reach `pub(super)` items, and a constructor is the smaller surface than widening them.
- **Tank fake.** The test writes its own small deterministic fake on `127.0.0.1`: it holds a level, advances one step per
  fd cycle (driven by the test, not wall time), accepts `WRITE=`, and publishes `high` as binary. The reference is the
  plc block fed the same recorded `high` trace, not the whole tank diagram. Reason: keeps the test small and exact.
- **Comparison unit.** Per scan: reference `Model` sampled after each scan (every `scan` ticks) against the fd value
  queued after the matching cycle. The builder picks the queue-this-cycle or next-cycle order that makes them equal and
  states it in `docs/field-device-ladder.md`. Presets round up (3000 ms at 500 ms fires on the 6th true scan).
- **`%I` sources.** Any known tag may be read by `%I`, whether input, output or protocol-written, and whether or not a
  `<logic>` line or `%Q` writes it (it sees the start-of-cycle value). Only unknown tags and kind mismatches refuse.
  Several `%I` variables may share one tag.
- **`%Q` targets.** Valid: a tag with an `<output>` backing, or a device-local tag (internal write path), as `<logic>`
  may target. Refused: input-only tags. A tag with both backings is valid. Client writes to the same tag are not
  forbidden; the next scan overwrites them, as `<logic>` does.
- **One-writer check.** Add a read-only `Logic::targets()` accessor (no behaviour change) returning each line's `lhs`;
  every logic line counts, since a line has exactly one left-hand side.
- **Parse versus load.** `Config::parse` stays string-only and checks the XML shape: `<ladder>` without `<file>`, a
  duplicate `<ladder>`, a malformed `<map>` entry, a duplicate map name. `load`/`Config::from_device` (with the base
  directory) reads the file, checks tags and kinds, and attaches a `Ladder` engine to `Config` like `logic`;
  `scan::run` takes it beside `logic`.
- **Cycle order.** One store snapshot at the top of the cycle goes to both engines; ladder reads it, and its outputs
  queue after logic's with the same compare-and-queue rule. Stated in the doc.
- **NaN and conversions.** The bridge copies the store value into the model's input tag and the model's own input latch
  converts (NaN behaves as in the plc block); no extra conversion in the fd. Kind mismatch is refused at load, so no
  BOOL/analog cross-reading occurs at runtime.
- **Program file shapes.** Accept a bare `Program` (what studio's per-program route returns); also a one-key map or a
  `programs:` map when `<program>` names the entry or there is exactly one. TC6: `<program>` optional with one LD pou;
  an unknown or ambiguous name is a `ConfigError` listing the available lowercased names.
- **`watch` and a bad ladder file.** A missing or unreadable ladder file hashes as absent (as a missing config does) and
  the existing two-poll stability rule applies. A restart onto a missing file fails the load naming the file, and the
  crashed-child backoff applies. `watch` reads `<ladder><file>` with the XML crate already used, falling back to
  hashing the config alone if that fails.
- **Studio export route.** Firm skip. File a bead for a JSON program download route; document "export TC6" as the round
  trip.
- **`<map>` rules.** Matching is exact and case-sensitive on the variable name as the program holds it (TC6 names are
  lowercase after import; the doc says so). Internal variables may not appear in `<map>` (refusal).
- **Gates.** `make check IN="$IN"` (tests plus clippy as the Makefile defines), `npm run check` only if web code
  changes, mutator on changed lines per the task rules. Reuse the free-port helpers in `fd/mod.rs` tests and the
  Modbus helper in `tests/fd_fep.rs`; real sockets stay on `127.0.0.1`.
