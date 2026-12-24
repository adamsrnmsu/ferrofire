# Ladder logic (`plc` block)

A `plc` block runs one ladder program (a key of the diagram's `programs:` map, shape in [Studio](studio.md)) inside
the same deterministic simulation as the plant it is wired to. Behaviour follows IEC 61131-3 and PLCopen only; clause
numbers are marked unverified in the code.

## Scan model

- A **scan** reads the inputs, solves the rungs top to bottom, then writes the outputs. It runs every `scan` steps of
  `dt` (`scan` is a whole number, default 1), so the scan period is `scan * dt`.
- **Latency.** Scan 1 runs on the first step (t = 0). Its outputs are held states, so they show from the next step: one
  `dt` of latency. Outputs hold their value between scans, and an input that changes and changes back between two scans
  is never seen.
- **Step size.** The scan timing assumes the model steps at the file's `dt`; another step size moves the scan instants.
- **Inputs.** Read at the scan instant. A bit is true when the wired value is not 0; a word truncates toward zero and
  clamps to -32768..32767.
- **Rung order.** Every coil and internal variable keeps its value from the previous scan. A rung that reads a variable
  before a later rung writes it sees last scan's value; a rung below the write sees this scan's value.
- **Coils.** Normal copies the rung power; `set` latches true and `reset` latches false, and both keep the old value
  while their power is false. A reset below a set wins when both have power.
- **Edge contacts.** `{contact: v, edge: p}` passes power for the one scan in which `v` turns on, and `edge: n` for
  the one scan in which it turns off. The contact keeps the value of `v` from the previous scan in the held state
  `P.e.<path>`. It starts at 0, so an input that is already on fires `p` once on the first scan. An edge contact
  cannot also be `nc: true`, and `check` refuses the pair. `P` and `N` follow IEC 61131-3 and PLCopen TC6 behavior.
  The IEC text is unverified here.
- **Parallel.** Each branch starts with the power at the branch point; the power out is true if any branch is.

## Timers

`{timer: TON|TOF|TP, instance: t1, preset_ms: n}` is a series box: power in is `IN`, power out is `Q`. `t1.Q` and
`t1.ET` can be read by contacts like a variable (rung order applies: a rung above the timer sees last scan's value).
Time counts in whole scans, as in OpenPLC. For TON and TOF the scan where `IN` changes starts the time and adds none.
`ET` is the scans after that one, in ms, capped at `PT`, and `Q` follows once `ET` reaches `PT`. So `PT` rounds up to the
next scan (PT 3000 ms on a 500 ms scan fires on the 7th true scan; PT 700 ms fires on the 3rd). TP counts the first
scan.

- **TON** counts while `IN` is true and clears when it drops; `Q` once the count reaches `PT`.
- **TOF** `Q` is true while `IN` is; after `IN` drops it stays true for `PT` and then clears. A new `IN` restarts it.
  Like TON, the drop scan adds no time, so Q is true for the drop scan and then until `ET` reaches `PT`
  (PT 1500 ms on a 500 ms scan: the drop scan and 2 more, 3 scans, as TP's pulse). Settled; pinned by
  `tof_holds_then_drops`.
- **TP** a rising `IN` makes `Q` true for `PT`; `IN` is ignored until the pulse ends, and a held `IN` does not
  retrigger. `ET` holds `PT` after the pulse while `IN` stays true, then returns to 0.
- **`PT <= 0`:** TON `Q` is true on the second true scan, TOF `Q` is true on the drop scan and false after it, TP never pulses; `ET` is 0.

IEC 61131-3 (3rd ed., 2013) timer clause (6.6.3.5) is unverified; the rules above are the settled design.
Each timer keeps held states `P.t.<inst>.acc`, `.q`, `.et` (and `.in` for TP's edge).

## Counters, compare, move, math

| Element | Power in | Power out | Rule |
|---|---|---|---|
| `{counter: CTU, instance: c1, preset: n, reset: v}` | `CU` | `c1.Q` = `CV >= PV` | counts rising edges of `CU` (a held input counts once), saturates at `PV`; `reset` true clears `CV` and wins over a rising `CU` |
| `{counter: CTD, instance: c1, preset: n, reset: v}` | `CD` | `c1.Q` = `CV <= 0` | `reset` is `LD`: true sets `CV = PV` and wins; each rising edge of `CD` counts down, floor 0. With no `reset` it is never loaded and stays 0 |
| `{compare: '>', a: x, b: y}` | any | in AND (a op b) | ops `< <= > >= == !=`; reads, never writes |
| `{move: x, to: v}` | any | unchanged | copies `x` to `v` only while power is true |
| `{math: ADD\|SUB\|MUL\|DIV, a: x, b: y, to: v}` | any | unchanged | runs only while power is true |

`c1.CV` and `c1.Q` read like variables (rung order applies, as for timers); counters keep held states `P.t.<inst>.cv`,
`.q` and `.in` (the previous `CU`/`CD`, for the edge). Operands are a variable or a number.

- **Fit to the destination.** A bit destination takes `value != 0`. A word destination truncates toward zero and wraps
  modulo 2^16 into -32768..32767 (32767 + 1 = -32768, 200 * 200 = -25536, -32768 DIV -1 = -32768).
- **DIV** truncates toward zero (7 DIV -2 = -3). Divide by zero leaves the destination unchanged.
- **Preset** is taken as written: must be a whole number in 0..32767 (checked).

IEC 61131-3 (3rd ed., 2013) counters (6.6.3.6) and arithmetic (6.6.2) clauses are unverified; wrap and
divide-by-zero are implementation choices the standard leaves open (unverified).

## How it runs

Each plc block `P` lowers onto the plain v1 model: a step counter `P.s.tick` (an `ode` state gaining 1 per step, rate
baked from `dt`), the scan instant `P.s.scan` (`floor(tick + 0.5) % scan == 0`, so rounding error never moves it), the
latched inputs `P.i.<var>`, one held state `P.v.<var>` per non-input variable, one output `P.w.<var>.<n>` per coil write
(the "next" value, chained in rung order), and one output `P.<var>` per `%Q` variable, the symbol a wire uses.

## Editor and live view

The live data of a running plc block `P` is the `ladder` map of the studio's `RunEvent` (an additive object of
numbers; absent when the diagram has no plc block). Keys, all prefixed by the block id:

- `P.<var>`: every variable, inputs included (an input shows its latched wire, `P.i.<var>`; the others their held
  value `P.v.<var>`). Bits are 0 or 1.
- `P.<inst>.Q` and `P.<inst>.ET` for each timer, `P.<inst>.Q` and `P.<inst>.CV` for each counter.
- `P.pw.<path>`: the power leaving each element, 0 or 1. Paths are 0-based: `r2.1` is element 1 of rung 2; a leg of
  a parallel at `r2.1` adds `.<leg>.<index>`, so `r2.1.0.3` is element 3 of leg 0. A parallel's own path reports the
  joined power. The names `pw` (variable or instance) are refused by `check`, so a power key never clashes with a
  variable or instance key.

Power semantics: the wire into element N+1 is lit iff N's power-out is 1 (the left rail is 1). A contact is drawn
true iff its variable is true, whatever the power; a coil is lit iff its power-in is 1 (also for set and reset: the
variable's own value is in `P.<var>`). The power keys are held states updated on scan instants, not live expressions
of the inputs, so between scans they are the last solved scan. Inputs are the exception: `P.<var>` of an input is the
live wire, so between scans a contact on a changed input is drawn true or false at once while the power keys still
show the last scan (test `input_key_is_live_while_power_is_held`); every other variable equals its held value (test
`power_between_scans_matches_held`). They are always compiled, not only for a run. Measured in release on the
200-rung program of `power_outputs_cost`: compile 3.7 ms to 4.6 ms and 13.5 us to 23.6 us per step; the tank example
is unchanged (about 1 us per step).

### Editing

`studio/web/src/ladderEdit.ts` holds the gestures as pure functions, `Program -> Program` or `{error}`, keyed by the
paths above (`r2.1.0.3` an element, `r2.s1` the gap before element 1 of rung 2, `r2.1.0.s2` a gap in leg 0 of the
parallel at `r2.1`, `r2.s0` an empty rung): `insertAt`, `insertAfter`, `branch`, `addLeg`, `remove`, `addRung`,
`removeRung`, `moveRung`, `setPreset`, `setOperand`, `addVar`, `proposeAddress`, `suggest` and `mirrorCheck`. The
editor's rules keep the textbook shape: a coil is the last element of its rung or branch (a rung may end in a parallel
of coils), nothing follows it, coils and move and math destinations are not `%I` variables, a gesture that would make
`mirrorCheck` complain about something the program did not already have is refused. Programs that break these rules are
drawn as stored and stay editable (delete, preset), they are never reshaped, and slots after a coil are not offered.
`mirrorCheck` copies what `ladder::check` refuses (names, addresses, init, instance names, reads and writes, compare
operator, counter preset); duplicate addresses are not a server rule and not checked.

### Reading the picture

Studio draws these keys on the ladder (`live` in `studio/web/src/ladder.ts`, set lookups only, nothing evaluated in
the browser). The wire into an element is thick when the previous element's `P.pw.<path>` is 1 (the left rail counts as
1 whenever the block has any key in the event); each element's right lead follows its own `P.pw.<path>`. A contact
is drawn heavy when its variable `P.<var>` is 1, whether or not power reaches it, so a closed contact with no power in
is heavy on a dark wire. A coil's body is filled when the power into it is 1 (set and reset included). A timer shows
`ET <n> ms` from `P.<inst>.ET` and a counter `CV <n>` from `P.<inst>.CV`. Keys are those of one scan, so while a
changed input has not been scanned yet its contact is heavy and the wire after it is still dark.

### Forcing variables

While compiled for a Studio run, each variable `v` of plc block `P` gets two input tags: `P.force.v` (binary, default 0)
and `P.forceval.v` (default 0). While `P.force.v` is not 0, `v` is `P.forceval.v` with the BOOL or INT fitting, so a
forced INT is truncated and clamped like a wired one. Every rung and wire reads the forced value.

- An input (`%I`) reads the forced value in place of its wire.
- An output or internal variable takes the forced value when a scan starts and at every write by a rung. So a coil
  cannot change it. A force takes effect at the next scan.
- After a release, an input follows its wire again and a variable with a normal coil is computed again. A set or reset
  bit, a `move` or `math` target while its box does not write (no power, or a `DIV` by 0), or a variable that no rung
  writes **keeps the forced value**.
- Timer and counter members (`t1.Q`, `c1.CV`) cannot be forced.

The tags are written through `POST .../run/writes`. While the run drives hardware (`armed`), a new force (`P.force.v`
not 0) is refused. A release (`P.force.v` = 0) is always taken. No force can be on in an armed run, so a write to
`P.forceval.v` alone changes nothing there and is taken. After Disarm, forces are taken again. The tags exist for the
run only (`check`, `bundle`, `simulate` and the tags list of a stopped diagram do not show them), and forces are not
saved in the diagram.

In the drawing of a live run, clicking a contact or a coil forces its variable to the opposite of what it reads now.
Clicking a forced one flips the forced value (it stays forced). The orange `F` beside it (and its dashed orange symbol,
readable in greyscale as the `F`) releases it with `force = 0`. A coil's fill still shows the power into it, not the
forced value: the tooltip gives the value. "Clear all forces" in the dialog writes `force = 0` for
every variable of the block. The live panel shows how many forces are on ("3 forced") with its own "Clear all forces",
so you see them with the dialog closed. The gestures are `forceWrites`, `clearWrites` and `clearAllWrites` in
`studio/web/src/ladder.ts`. The writes go through the same `run/writes` call as the live controls, and a refusal is
shown in the dialog's status line or the event log.

### Online edit

You can change the programs while a run goes and put them into the run with **Apply to run** (`POST .../run/apply`).
The new logic is compiled beside the run and swapped in between two steps.

- The run keeps its time, its plant (tanks, belts, the power solver), its timers, its counters, its forces and the
  values of its variables. A changed `init` does not move a value that the run already has.
- A new variable starts at its `init`. A new timer or counter starts at rest. A removed one is gone.
- A variable that changed type starts at its `init`, and a force on it is gone. A timer or counter instance that changed
  kind starts at rest.
- An edge contact keeps its memory when its whole rung is unchanged, also when the rung moves. On a new or changed rung
  it starts from the value its variable has at the swap, so an inserted rung does not fire on a value that is already
  there. A variable that a rung below the contact writes again in the same scan can still give one pulse. A change that
  was not scanned yet is not seen on a changed rung. Identical rungs are told apart by their order, so a copy inserted above
  one takes its memory, and the lower one counts as new.
- A program that does not load is refused, and the run goes on with the old logic.
- Apply is refused while the run drives hardware (Disarm first). It is also refused when anything but `programs` and
  block positions changed. Restart the run for those changes. A new `%I` variable needs a new wire, so it needs a
  restart too.

## Example: tank start/stop

`data/models/tank-start-stop.yaml` (`dt: 0.1`, `scan: 5`, so a scan every 0.5 s) wires a supply reservoir through a valve
into a tank. The plc opens the valve from a seal-in rung and raises a high-level alarm:

- Rung 1: `(start OR motor) AND NOT stop -> motor`. `motor` is read before its own coil writes it, so the contact sees
  the previous scan's value: that is the seal-in. `motor` (`%QX0.0`) is wired to `feed.cmd`.
- Rung 2: `high -> TON 3000 ms -> alarm`. `high` (`%IX0.2`) is `compare(tank.level > 2)`; 3000 ms on a 500 ms scan is
  the 7th true scan.

Hand trace (pinned by `example_matches_hand_trace` in `tests/ladder.rs`): `start` is true for scan 2 (step 5), so
`motor` shows from step 5 and stays on through the seal-in after `start` drops. The level crosses 2 m between step 179
and step 184, so scan 38 (step 185) is the first with `high` true; the alarm shows on the 7th true scan, scan 44
(step 215). `stop` at scan 61 (step 300) clears `motor` and the valve closes; `high` stays true, so the alarm stays on.
Try it: `ferrofire check data/models/tank-start-stop.yaml --steps 600 --write start=true@5 --write start=false@6`.

A field device can run an exported program in its own scan cycle: see [field-device-ladder.md](field-device-ladder.md).

## PLCopen TC6 import and export

`ferrofire::model::diagram::tc6` (`src/model/diagram/tc6.rs`) reads and writes the LD subset of a PLCopen TC6 project:
`import(xml) -> Vec<(pou name, Program)>` (one program per `pou` with an `LD` body; pous with another body are skipped)
and `export(name, &Program) -> String`.

Studio's ladder dialog has Import and Export buttons: Export downloads `<program>.xml` from
`GET .../programs/{program}/tc6`; Import reads a chosen file and sends it as one `import_tc6 {xml}` op through
`POST .../ops` (so it bumps the rev like any op). **A file with exactly one LD pou** is imported under the dialog's
current program name (`import_tc6 {xml, into}`): it replaces that program, which is the one the `plc` block runs, and
the dialog's Undo puts the old program back. The pou name need not follow the name rule, because the program takes the dialog's name. **A file with several LD pous** keeps each pou's (lowercased) name as a
program and opens the first; the status line says which program the block still runs and to switch it in the Inspector.
A file the importer refuses (no LD pou, an unsupported address, a name outside the rule below in a file with several LD pous) leaves the programs
unchanged and shows `<file> is outside the supported ladder subset: <importer message>` in the dialog.

**What OpenPLC Editor writes.** Checked against three example projects from the OpenPLC Editor repository
(they are GPL-2.0 and not in this tree): every block carries `EN` and `ENO`, wired from the left rail or
the previous block's `ENO`. That is always-on power with no logic, so a timer or counter's `EN` (wired from the rail or
an `ENO`) and a right rail's `ENO` link are read and dropped; an `EN` wired from a contact is refused, as dropping it
would lose the gate. One left rail with many pins serves a whole diagram, split into rungs as described below. Only `program` pous are imported: `function`
and `functionBlock` pous are skipped, and a file with no program pou with an LD body is refused saying so.

**Names.** IEC 61131-3 identifiers ignore case ("Case shall not be significant in identifiers"; 6.1.2 in the third
edition, 2.1.2 in the second; unverified, the standard is not in the tree), so the importer folds every pou, variable,
instance and reference name to lowercase: OpenPLC's `Start_PB`, `Motor` and `TON0` load as `start_pb`, `motor` and
`ton0`, and `TON0.Q` reads `ton0.Q`. Two spellings of one name in a pou (`Motor` and `MOTOR`), or two pous that differ
only in case, are refused with both spellings in the message. Export writes ferrofire's (lowercase) names, so an export
of an import is not byte-identical to the OpenPLC file; names do not round-trip into mixed case.

**Provenance (unverified).** No file saved by OpenPLC Editor is in the tree. The namespace
(`http://www.plcopen.org/xml/tc6_0201`) and every element and attribute name below follow the published PLCopen TC6
schema from memory and are unverified. The test fixture `tests/fixtures/tc6/start_stop_ton.xml` is labelled
"hand-written from schema, not saved by OpenPLC Editor"; a real saved file would replace it. Behaviour
comes from PLCopen and IEC 61131-3 only, with no OpenPLC code.

**What is read.**

- `interface`: `localVars`, `inputVars` and `outputVars` variables (`name`, `address`, BOOL or INT, `initialValue/simpleValue`;
  TRUE and FALSE read as 1 and 0). A variable of type `TON`, `TOF`, `TP`, `CTU` or `CTD` is an instance and is implied by
  its block, so it is not a program variable. A variable's optional `desc` is its `documentation`, written as
  `<documentation><xhtml xmlns="http://www.w3.org/1999/xhtml">text</xhtml></documentation>` and read from that form or a
  bare `<documentation>text</documentation>` (trimmed; blank is none). The element name and both forms are unverified
  until a saved file from the editor is read. A program with no `desc` exports byte-identically to before.
- `leftPowerRail`, `rightPowerRail`, `contact` (`negated`, `edge` none, rising or falling, child `variable`), `coil` (`storage` none, set or reset, child
  `variable`), `block`, `inVariable` and `outVariable` (child `expression`), links by `connectionPointIn/connection
  refLocalId`. `comment` is ignored.
- Blocks: `TON`/`TOF`/`TP` (`IN`, `PT` as `T#3s` or `T#250ms`; power out `Q`), `CTU` (`CU`, `R`, `PV`) and `CTD` (`CD`, `LD`,
  `PV`) with power out `Q`; `GT GE LT LE EQ NE` (`EN`, `IN1`, `IN2`; power out `OUT`); `ADD SUB MUL DIV` (`EN`, `IN1`,
  `IN2`) and `MOVE` (`EN`, `IN`) with power out `ENO` and the destination an `outVariable` fed by `OUT`. Operands are
  `inVariable` expressions: a number or a variable, `inst.Q`, `inst.ET` or `inst.CV`. The `instanceName` is the timer or
  counter instance. Using `EN`/`ENO` for power in boxes is the importer's reading of the schema, unverified.
- A rung is a network of elements linked to each other, with the rails taken out: elements that only touch the same
  rail are not linked. Several rungs may share one left rail (OpenPLC Editor draws a whole diagram that way, often
  with one right rail too); a left rail with nothing on it is an empty rung. Rung order is the `position y`: of the
  left rail when it feeds one network or its elements have no `position`, else of the network's top-most element;
  ties go to the rails' document order, then the smallest `localId`. Several `connection`s in one `connectionPointIn`
  are an OR join (a parallel); one element feeding several is a fan-out. Two legs that rejoin before an element stay a
  parallel inside their rung. Legs from the rail that each end in their own coil never join, so they are separate
  rungs; this means a rung that STARTS with a parallel of such legs exports on one rail and imports back as separate
  rungs (the same scan result, a different drawing). The graph is reduced by series and parallel steps; branches are
  ordered by their first element's document position (coil write order follows it). A parallel directly inside a
  parallel branch is flattened, as the links cannot tell them apart.

**What is refused**, naming the `localId` or the variable and never guessing:

- a graph that is not series/parallel reducible (a bridge, a cycle, a bypass wire): the message lists the `localId`s left
  over; an element not connected to a left rail; two rails in one network; a coil that feeds another element;
- edge coils, a negated edge contact, negated coils, coil storage other than none, set or reset;
- REAL, STRING, TIME, TOD and every other type but BOOL and INT; `%MD`, `%ML` and any address outside the supported ranges;
  interface groups other than local, input and output;
- an unknown LD element (`jump`, `label`, `return`, `connector`, `inOutVariable`, `vendorElement`, ...), an unknown block
  type, a block input it does not know, a time literal in another unit (`T#1m`, `T#1s500ms`), an invalid variable name
  (letters, digits and `_`, starting with a letter, and not `pw`; case is folded, anything else is refused naming the
  identifier as written and never renamed), two spellings of one name, a duplicate `localId`, a dangling `refLocalId`.

**Checked here and not here.** Import checks structure only. A `rightPowerRail`'s links must name power elements (the
rail is otherwise ignored), and an `outVariable` must take its block's `OUT`. Values (a negative or fractional counter
preset, a negative timer `PT`, two blocks with one `instanceName`, a counter reset naming an undeclared variable) are
left to `ladder::check`, which runs on load . A body with no left rail is an empty program and a rail with
nothing on it an empty rung.

**Round trip.** `export` writes the same subset with elements on a grid (columns of 100, rows of 80 per branch; variables
stacked under their block), one element per line, a fixed `creationDateTime` so the bytes are deterministic. Importing an
export gives the same program, except that a contact `nc: false` and a coil `mode: normal` come back as the absent
field, and a parallel nested directly in a parallel branch comes back flat.
