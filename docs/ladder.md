# Ladder logic (`plc` block)

A `plc` block runs one ladder program (a key of the diagram's `programs:` map, shape in [Studio](studio.md)) inside
the same deterministic simulation as the plant it is wired to. Behaviour follows IEC 61131-3 and PLCopen only; clause
numbers are marked unverified in the code. A program may also be [Structured Text](#structured-text) instead of rungs.

## Types and addresses

| Type | Value | `init` | Addresses |
|---|---|---|---|
| `BOOL` | 0 or 1 | 0 or 1 | `%IX`, `%QX`, `%MX` 0.0 to 127.7 |
| `INT` | 16-bit whole number | whole, -32768..32767 | `%IW`, `%QW`, `%MW` 0 to 1023 |
| `REAL` | the engine's 64-bit float, not rounded to IEC 32-bit REAL | any finite number | `%ID`, `%QD`, `%MD` 0 to 1023 |
| `TIME` | a number of milliseconds | any finite number | `%ID`, `%QD`, `%MD` 0 to 1023 |

`%ML` and every other address are refused. A variable with no address may have any type. The `%ID`, `%QD` and `%MD`
forms are not checked against OpenPLC (unverified). A port of a `REAL` or `TIME` variable is an analog signal.

`STRING` and `WSTRING` are refused: `type STRING is not supported: the simulation holds numbers only`. Every other
type is refused too. Operands of different types can be mixed. The destination type decides what is stored.

## Scan model

- A **scan** reads the inputs, solves the rungs top to bottom, then writes the outputs. It runs every `scan` steps of
  `dt` (`scan` is a whole number, default 1), so the scan period is `scan * dt`.
- **Latency.** Scan 1 runs on the first step (t = 0). Its outputs are held states, so they show from the next step: one
  `dt` of latency. Outputs hold their value between scans, and an input that changes and changes back between two scans
  is never seen.
- **Step size.** The scan timing assumes the model steps at the file's `dt`; another step size moves the scan instants.
- **Inputs.** Read at the scan instant. A bit is true when the wired value is not 0; a word truncates toward zero and
  clamps to -32768..32767; a `REAL` or `TIME` takes the value unchanged.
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

## Timer and counter descriptions

A timer or counter element takes an optional `desc`. A blank one is not written. TC6 import and export keep it as the
`documentation` of the instance variable. Structured Text and Instruction List have no place for it. Apply of
Instruction List in the studio keeps the stored `desc` of each instance that keeps its name.

## Timers

`{timer: TON|TOF|TP, instance: t1, preset_ms: n}` is a series box: power in is `IN`, power out is `Q`. `n` is a number
of milliseconds or the name of a `TIME` variable (not an `INT`, not `t1.ET`). A variable preset is read at every scan
where the box is solved, so a change applies to a running timer, and `ET` is capped at the current preset. A timer that
is done stays done and keeps its `ET` until `IN` changes, also when the preset changes, as in Structured Text. `t1.Q` and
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

A counter preset `n` is a whole number from 0 to 32767 or the name of an `INT` variable (not `c1.CV`). A variable
preset is read at every scan where the box is solved. So `CTU` `Q` is `CV >= PV` with the value of now: `Q` drops when
`PV` grows past `CV`, and a smaller `PV` keeps `CV`. `CTD` takes the new value at the next load. A negative variable
value is not refused: `CTU` `Q` is then true at once.

`c1.CV` and `c1.Q` read like variables (rung order applies, as for timers); counters keep held states `P.t.<inst>.cv`,
`.q` and `.in` (the previous `CU`/`CD`, for the edge). Operands are a variable or a number.

- **Fit to the destination.** A bit destination takes `value != 0`. A word destination truncates toward zero and wraps
  modulo 2^16 into -32768..32767 (32767 + 1 = -32768, 200 * 200 = -25536, -32768 DIV -1 = -32768). A `REAL` or
  `TIME` destination takes the value as it is, so `INT` DIV `INT` into a `REAL` keeps the fraction.
- **DIV** into a word truncates toward zero (7 DIV -2 = -3). Divide by zero leaves the destination unchanged.
- **Not finite.** In a program that declares a `REAL` or `TIME` variable, a move or math box whose result is infinity
  or NaN leaves an `INT`, `REAL` or `TIME` destination unchanged. A bit destination still takes `value != 0`. A `REAL`
  or `TIME` input, or a forced value, can still show infinity or NaN. Programs made of rungs with only `BOOL` and `INT`
  have no such check.
- **Preset** is taken as written: must be a whole number in 0..32767 (checked).

IEC 61131-3 (3rd ed., 2013) counters (6.6.3.6) and arithmetic (6.6.2) clauses are unverified; wrap and
divide-by-zero are implementation choices the standard leaves open (unverified).

## Structured Text

A program may be `{st: "<text>"}` in place of `vars` and `rungs`. It runs on the same scan model as rungs: latency,
held values, forcing, online edit and the field names in the live data are the same.

```
PROGRAM main
VAR
  start AT %IX0.0 : BOOL;
  level AT %ID0 : REAL;
  motor AT %QX0.0 : BOOL;
  delay : TIME := T#3s;
  n : INT;
  t1 : TON;
END_VAR
motor := (start OR motor) AND level < 2.5;
t1(IN := level > 2.0, PT := delay);
IF t1.Q THEN n := n + 1; ELSIF start THEN n := 0; END_IF;
CASE n OF
  0: motor := FALSE;
  1, 5..9: motor := TRUE;
ELSE n := 0;
END_CASE;
END_PROGRAM
```

The dialect follows IEC 61131-3 ST as OpenPLC takes it. No copy of the standard or of the OpenPLC compiler (matiec) was
checked, so this is unverified, except where a rule below says so.

**Text.** One `PROGRAM name` ... `END_PROGRAM` per text. The name in the text is not used. A `CONFIGURATION` block after
it is skipped. Keywords and names ignore case. Names fold to lowercase. Comments are `(* *)` and `//`. Pragmas `{ }`
are skipped.

**Variables.** `VAR`, `VAR_INPUT` and `VAR_OUTPUT` blocks. Only the address makes a variable an input or an output.
Types, addresses and initial values are those of the table above. A function block instance is declared with its type,
such as `t1 : TON;`.

**Statements.** Assignment, `IF`, `ELSIF`, `ELSE`, `CASE` (integers, lists and ranges), `FOR` and function block calls.

**Functions.** An expression may call these IEC 61131-3 functions.

| Function | Value | Inputs |
|---|---|---|
| `ABS(IN)` | the absolute value | a number |
| `MIN(IN1, IN2, ...)`, `MAX(IN1, IN2, ...)` | the smallest or largest of two or more | numbers, or all `TIME` |
| `LIMIT(MN, IN, MX)` | `MIN(MAX(IN, MN), MX)`, so `MX` when `MN` is above `MX` | numbers, or all `TIME` |
| `SEL(G, IN0, IN1)` | `IN1` when `G` is true, else `IN0` | `G` is `BOOL`; `IN0` and `IN1` have one type, or are `INT` and `REAL` |

- `INT` and `REAL` mix and give `REAL`. All `INT` gives `INT`, so `/` on the result cuts toward zero.
- Inputs are given by position, or all by name (`LIMIT(MN := 0, IN := n, MX := 9)`) in any order.
- A divide by zero in any input keeps the old value of the assignment. This includes the input that `SEL` does not take.
- A NaN input of `ABS`, `MIN`, `MAX` or `LIMIT` gives NaN. A NaN in the input that `SEL` does not take is dropped.
- `ABS(-32768)` is 32768 inside the expression. It wraps to -32768 when it is stored in an `INT`.
- A variable may have the name of a function. The name followed by `(` in an expression is the function.
- A function is not a statement. Its value must be used.

**Operators**, from low to high: `OR`; `XOR`; `AND` or `&`; `=` `<>`; `<` `>` `<=` `>=`; `+` `-`; `*` `/` `MOD`; `NOT`
and unary `-`. Literals are `TRUE`, `FALSE`, integers, reals, `T#<n>ms` and `T#<n>s`.

**Types are strict.** `AND`, `OR`, `XOR` and `NOT` take `BOOL`. Arithmetic takes numbers. `MOD` takes two `INT`. `INT`
and `REAL` mix and give `REAL`. A `REAL` cannot go into an `INT`. `TIME` allows `+` and `-` with `TIME`, and `*` and `/`
with a number.

**Divide and MOD.** `INT` by `INT` cuts toward zero inside the expression, so `7 / 2 * 2` is 6. A value wraps only when
it is stored. A divide by zero gives 0, and an assignment that holds such a divide keeps the old value. `MOD` by zero
gives 0 and the assignment runs. The `MOD` rule may differ from matiec (unverified).

**Not finite.** Every ST assignment to an `INT`, `REAL` or `TIME` variable keeps the old value when the result is
infinity or NaN. This also applies to a program with only `BOOL` and `INT`.

**Function blocks.** `TON`, `TOF` and `TP` take `IN` and `PT` and give `Q` and `ET`. `PT` is a `T#` literal or a `TIME`
variable. `CTU` takes `CU`, `PV` and `R`, and `CTD` takes `CD`, `PV` and `LD`. Both give `Q` and `CV`. `PV` is a whole
number from 0 to 32767 or an `INT` variable. `R` and `LD` may be left out. `R_TRIG` and `F_TRIG` take `CLK` and give `Q`. `SR` takes `S1` and
`R`, and `RS` takes `S` and `R1`. Both give `Q1`. Inputs are named (`IN := x`).

- A call is allowed inside `IF` and `CASE`, but not inside `FOR`. One instance may have calls in several places, such as
  the same timer in `IF` and `ELSE` or in several `CASE` states. They share its state: each call goes on from the last one.
- When one scan makes several calls of a timer, they run in order and the scan's time counts once.
- `PT` is read at each call while the timer runs. A timer that is done stays done and keeps its `ET` until `IN` changes,
  also when a later call gives a longer `PT`. This is what the matiec source does (read, not run).
- On a scan that skips the call, every output holds, and an edge is compared with the last scan that made the call.
- The time of a running timer goes on while its call is skipped. A 5 s `TON` that runs for 2 s and is then skipped for 8 s
  sets `Q` at the next call if `IN` is still true. This is what the matiec source does (read, not run).
- Every declared instance exists. One that is not called stays at rest.
- The previous `CLK` of a trigger starts false, so `F_TRIG` gives no pulse on the first scan. matiec may differ
  (unverified).
- A trigger that an online edit adds starts from the value `CLK` has at the swap (that of its last call, if it has
  several), so it does not pulse.

**FOR.** The loop is unrolled when the program is compiled. `FROM`, `TO` and `BY` are whole number literals from -32768
to 32767, and `BY` is not 0. The control variable is an `INT` with no `%I` or `%Q` address, and the body cannot assign
it. After the loop it holds the first value past the end.

**Errors** read `line L, column C: message`. The first error stops. Studio does not save a program with an error.
`WHILE`, `REPEAT`, `EXIT`, `RETURN`, arrays, structs, pointers, other standard functions (such as `SQRT`, `MUX` and
type conversions) and your own functions or function blocks are refused.

**Bounds.** Text 64 KiB. Nesting 32 levels, function calls included. 256 operands and 256 operators in one expression,
where a function call counts as an operator, and 256 values in one
`CASE` label list. The unrolled program is at most 1000: each statement, `ELSIF` and `CASE` branch counts 1, and each
turn of a `FOR` counts 1 plus its body. The compiled program makes at most 10000 signals: a `/` or `MOD` makes three,
`MIN` and `MAX` make two for each input after the first, `LIMIT` makes four, and a plain assignment makes one or two. A function block
call inside `IF` or `CASE` makes one more for each member it holds, four at most. Each declared timer makes one, each
call of a timer makes two more (`TON` three), and each call of a trigger after its first makes one.

An ST program has no TC6 form, so studio refuses to export it.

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

### Structured Text in studio

For a program with `st`, the dialog shows the text with line numbers. It does not show the ladder tools, the drawing or
Instruction List. **Apply** saves the text as one `set_program`, and **Revert** drops what you typed. Undo and Redo
step through saved texts. If the server refuses the text, the dialog shows why, marks the line and puts the cursor
there. Your text stays. **Write as Structured Text** shows on an empty program and saves a small one to start from.
**Import** also takes a `.st` file, which replaces the program. **Export** saves `<program>.st`. During a run a table
shows the value of each variable and instance member. The dialog cannot force them. The table is hidden while changes
wait for **Apply to run**.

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

### Instruction List

The dialog shows the program as Instruction List (IL) text under "Advanced: Instruction List", and takes it back.
`studio/web/src/il.ts` holds the printer and the parser (`printIl`, `parseIl`). Rungs to IL to rungs gives the same
rungs, except that `nc: false` and `mode: normal` are not kept.

The operator names are those of IEC 61131-3 IL, but this is a ferrofire dialect and not a conforming IL. Another tool
may not read it. Use TC6 to exchange programs. The references to the standard are unverified: no copy of the standard
was checked.

**Typing.** The drawing follows the text as you type. While the text differs from the saved program it is a draft: the
drawing shows the draft, with no live view, no forcing, no drawing edits and no Import. Export and "Clear all forces"
stay. **Apply** saves the draft as one `set_program`, so Undo puts the old program back. A refused save keeps your
text. Apply writes the text again in one form, so comments are lost. If only comments, case or spaces changed, nothing
is sent. **Revert** drops the draft. A change to the program from elsewhere also drops it. A new tag keeps your text, and the dialog stays open.

**Errors.** An error reads `line L, column C: message`, and the drawing stays at the last text that had no error.
Syntax errors come first. Then the same checks as for the drawing edits run: text that adds a problem the saved
program does not have is refused. Variables are not declared in IL: make tags as before.

One instruction per line. Keywords ignore case, names do not. `(* ... *)` on one line is a comment. A line `RUNG`
starts each rung. The first rung may leave it out.

| Rung element | At the start of a rung or group | Later |
|---|---|---|
| contact | `LD x`, `LDN x` | `AND x`, `ANDN x` |
| edge contact (own form) | `LD x R_EDGE`, `LD x F_EDGE` | `AND x R_EDGE`, `AND x F_EDGE` |
| compare `GT GE EQ NE LT LE` | `LD a` then `GT b` | `AND( a`, `GT b`, `)` |
| parallel | first leg, then `OR ...` for each other leg, or `LD(` ... `)` | `AND(` ... `)` |

These are written the same in any position:

- Coils: `ST q`, `S q` (set), `R q` (reset).
- Own forms for move and math: `MOVE src, dst` and `ADD a, b, dst` (also `SUB`, `MUL`, `DIV`).
- Timers, an own form of `CAL`: `CAL TON t1(PT := T#1000ms)`, also `TOF` and `TP`. `PT` takes `T#<n>ms`, `T#<n>s`,
  a number of milliseconds or a `TIME` variable. The printer writes `T#<n>ms`.
- Counters, an own form of `CAL`: `CAL CTU c1(PV := 10, R := rst)` and `CAL CTD c2(PV := 10, LD := load)`. `PV` is a
  number or an `INT` variable name. `R` (CTU only) and `LD` (CTD only) are optional and are the reset of the counter.

A group is a rung, or the inside of `LD(`, `AND(` or `OR(` up to its `)`.

- `LD`, `LDN` and `LD(` can only be the first instruction of a group. `AND` and `OR` cannot be first.
- `OR` makes everything so far in the group the first leg of a parallel. `OR` lines that follow each other add legs to
  that parallel. So `LD a`, `OR b`, `OR c` has three legs, and `LD a`, `AND b`, `OR c` is `(a AND b) OR c`.
- `OR x` is a leg with one contact. A longer leg is `OR(` ... `)`. `OR( )` is an empty leg and `LD( )` an empty first
  leg.
- A compare takes the plain `LD` directly before it as its left side. Only there may `LD` take a number.
- `R_EDGE` and `F_EDGE` cannot follow `LDN`, `ANDN` or `ORN`.

A coil ends its rung or branch. Write two outputs as a parallel of coils:

```
RUNG
LD start
AND(
ST lamp
OR(
ST horn
)
)
```

A program with a parallel of fewer than two legs, a contact that is both NC and edge, or a name that does not read back
(for example one with a space) has no IL text. The box then stays empty and read only and shows the reason. The
drawing edits and the live view still work, and the JSON box still edits such a program.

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
and `P.forceval.v` (default 0). While `P.force.v` is not 0, `v` is `P.forceval.v` with the input fitting of its type, so a
forced INT is truncated and clamped like a wired one, and a forced REAL or TIME is taken as it is. Every rung and wire reads the forced value.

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

Two more saved files were tried (one MIT, `tests/fixtures/tc6/openplc_blanchette_mit.xml`; one with no stated licence,
not in the tree). The first imports and loads. The second has a network that is not series/parallel because a timer's `Q`
fans out. It imports, split into rungs as described below. A comparison drawn
without `EN` is read as fed by the left rail when the body has exactly one. A `negated`, `edge` or `storage` mark on a
block pin, `inVariable` or `outVariable` is refused, except a rising edge on a counter's `CU` or `CD`. A saved file
writes a variable's description as `<documentation><p xmlns="http://www.w3.org/1999/xhtml">` with CDATA, which import
reads and export writes. A timer or counter instance keeps its description the same way (`desc` on its element).

**What maps to other elements.** These are read, and export writes the elements they became:

- An `RS` or `SR` block becomes a `BOOL` variable with the instance's name (and its description). Each wired input is a
  rung that drives a set or reset coil on that variable, and `Q1` is a contact on it. `RS` writes set then reset, so
  reset wins. `SR` writes reset then set, so set wins. An input may come from power elements or an `inVariable`. These
  rungs come before the rungs that read `Q1`. The block needs an input wired from a left rail, or a body with one rail.
- An `outVariable` fed by contacts, coils or a block's power output is a coil on that variable.
- An `outVariable` fed by a timer's `ET` or a counter's `CV` is a `move` in a rung of its own, right after the block's
  rung. It runs with or without power. It is refused if the block's rung also uses the target variable, because that
  rung would see the value of the scan before.
- A coil may feed another element. A coil passes its power on.
- A network that is not series/parallel is split when the `Q` of a timer or counter feeds several elements. The box
  ends its own rung. Each element it fed reads `inst.Q` through a contact, in a rung after it. No variable is added,
  and export writes the split rungs. It is still refused if one of those elements is also wired to the box's own rung,
  or if a part still does not reduce. It is also refused if a latch would move a reading rung above the box's rung.
  A rung after the box may not write a bit that the box's rung reads, unless the box feeds that coil, because the box
  would see the bit one scan late. A network with more than 100 timers and counters is not split.
  Compare, math and move boxes have no `Q` to read, so they are not split.

**Names.** IEC 61131-3 identifiers ignore case ("Case shall not be significant in identifiers"; 6.1.2 in the third
edition, 2.1.2 in the second; the clause numbers are those of the published contents pages, the wording is unverified), so the importer folds every pou, variable,
instance and reference name to lowercase: OpenPLC's `Start_PB`, `Motor` and `TON0` load as `start_pb`, `motor` and
`ton0`, and `TON0.Q` reads `ton0.Q`. Two spellings of one name in a pou (`Motor` and `MOTOR`), or two pous that differ
only in case, are refused with both spellings in the message. Export writes ferrofire's (lowercase) names, so an export
of an import is not byte-identical to the OpenPLC file; names do not round-trip into mixed case.

**Provenance.** The namespace (`http://www.plcopen.org/xml/tc6_0201`) and the element and attribute names below follow
the published PLCopen TC6 schema. The test fixture `tests/fixtures/tc6/start_stop_ton.xml` is labelled
"hand-written from schema, not saved by OpenPLC Editor". `openplc_blanchette_mit.xml` in the same folder is a file that
OpenPLC Editor saved, and `tests/tc6.rs` imports it. Behaviour
comes from PLCopen and IEC 61131-3, with no OpenPLC code copied.

**Building an export in OpenPLC Editor.** Export places every element, every pin (`relPosition`) and every wire
(`position` points, from the input pin back to the source pin), so the editor can draw and build the file. The three
`export_*.xml` test fixtures were checked with the loader and code generator of OpenPLC Editor (editor `d18889e`) and
its compiler `iec2c`: they load, generate ST and compile. The drawing was not looked at in the editor's window. The
ST differs from ferrofire in these cases:

- A block whose output reaches no coil and no `outVariable` (a rung that ends in a timer, say) is called after all the
  other rungs. A later rung that reads its `Q` sees the value of the scan before. End such a rung with a coil.
- ST reads a variable again at each use. If a coil or a box writes a variable that the same rung already read, a later
  part of that rung sees the new value.
- IEC 61131-3 has typed values. A program that mixes types in one box (an `INT` or `CV` compared with a `TIME` or `ET`,
  for example) exports, but `iec2c` refuses it.

**What is read.**

- `interface`: `localVars`, `inputVars` and `outputVars` variables (`name`, `address`, BOOL, INT, REAL or TIME,
  `initialValue/simpleValue`; TRUE and FALSE read as 1 and 0, and the value of a TIME may be `T#3s` or `T#250ms`). A
  variable of type `TON`, `TOF`, `TP`, `CTU` or `CTD` is an instance and is implied by its block, so it is not a
  program variable. A variable's optional `desc` is its `documentation`, written as `<documentation><p
  xmlns="http://www.w3.org/1999/xhtml">text</p></documentation>` and read from any text inside `documentation`
  (trimmed; blank is none). A program with no `desc` exports byte-identically to before.
- `leftPowerRail`, `rightPowerRail`, `contact` (`negated`, `edge` none, rising or falling, child `variable`), `coil` (`storage` none, set or reset, child
  `variable`), `block`, `inVariable` and `outVariable` (child `expression`), links by `connectionPointIn/connection
  refLocalId`. `comment` is ignored.
- Blocks: `RS` (`S`, `R1`) and `SR` (`S1`, `R`) with power out `Q1`; `TON`/`TOF`/`TP` (`IN`, `PT` as `T#3s`, `T#250ms` or a variable name; power out `Q`), `CTU` (`CU`, `R`,
  `PV` as a number or a variable name) and `CTD` (`CD`, `LD`, `PV`) with power out `Q`; `GT GE LT LE EQ NE` (`EN`, `IN1`, `IN2`; power out `OUT`);
  `ADD SUB MUL DIV` (`EN`, `IN1`, `IN2`) and `MOVE` (`EN`, `IN`) with power out `ENO` and the destination an
  `outVariable` fed by `OUT`. Operands are `inVariable` expressions: a number, a `T#` literal (read as milliseconds)
  or a variable, `inst.Q`, `inst.ET` or `inst.CV`. The `instanceName` is the timer or counter instance. Using
  `EN`/`ENO` for power in boxes is how OpenPLC Editor's code generator reads them.
- Literals on export: in a compare, `MOVE`, `ADD` or `SUB`, a number is written `T#<n>ms` when the other operand or
  the destination is a `TIME` variable or a timer's `ET`. Otherwise a number beside a `REAL` variable (operand or destination) is written
  with a decimal point, also in `MUL` and `DIV`, where it is a scale factor and never `T#`. Every other operand of
  these boxes is written plain.
- A rung is a network of elements linked to each other, with the rails taken out: elements that only touch the same
  rail are not linked. Several rungs may share one left rail (OpenPLC Editor draws a whole diagram that way, often
  with one right rail too); a left rail with nothing on it is an empty rung. Rung order is the `position y`: of the
  left rail when it feeds one network or its elements have no `position`, else of the network's top-most element; ties
  go to the rails' document order, then the smallest `localId`. Several `connection`s in one `connectionPointIn` are
  an OR join (a parallel); one element feeding several is a fan-out. Two legs that rejoin before an element stay a
  parallel inside their rung. Legs from one left rail that each end in their own coil are separate rungs, unless those
  coils are wired into one pin (one `connectionPointIn`) of a right rail: then they are one rung that starts with a
  parallel. Export writes a rung that way, so it imports back as one rung. Coils on separate pins of a shared right
  rail stay separate rungs. That OpenPLC Editor gives each rung its own pin is unverified. The graph is reduced by
  series and parallel steps; branches are ordered by their first element's document position (coil write order follows
  it). A parallel directly inside a parallel branch is flattened, as the links cannot tell them apart.

**What is refused**, naming the `localId` or the variable and never guessing:

- a graph that is not series/parallel reducible (a bridge, a cycle, a bypass wire): the message lists the `localId`s left
  over; an element not connected to a left rail; two rails in one network;
- a counter `PV` that is neither a number nor a variable name;
- edge coils, a negated edge contact, negated coils, coil storage other than none, set or reset;
- `STRING` and `WSTRING` (the simulation holds numbers only), `TOD` and every other type but BOOL, INT, REAL and TIME;
  `%ML` and any address outside the supported ranges; interface groups other than local, input and output;
- an unknown LD element (`jump`, `label`, `return`, `connector`, `inOutVariable`, `vendorElement`, ...), an unknown block
  type, a block input it does not know, a time literal in another unit (`T#1m`, `T#1s500ms`), an invalid variable name
  (letters, digits and `_`, starting with a letter, and not `pw`; case is folded, anything else is refused naming the
  identifier as written and never renamed), two spellings of one name, a duplicate `localId`, a dangling `refLocalId`.

**Checked here and not here.** Import checks structure only. A `rightPowerRail`'s links must name power elements (the
rail otherwise only joins the legs that share a pin), and an `outVariable` fed by a block takes its `OUT`, its power output, `ET` or `CV`. Values (a
negative or fractional counter preset, two blocks with one `instanceName`, a counter reset naming an undeclared
variable) are left to `ladder::check`, which runs on load. It accepts a negative timer `PT`: the `ET` of that timer
stays 0. A body with no left rail is an empty program and a rail with nothing on it an empty rung.

**Round trip.** `export` writes the same subset with elements on a grid (columns of 100, rows of 80 per branch; variables
stacked under their block), one element per line, a fixed `creationDateTime` so the bytes are deterministic. Importing an
export gives the same program, except that a contact `nc: false` and a coil `mode: normal` come back as the absent
field, and a parallel nested directly in a parallel branch comes back flat.
