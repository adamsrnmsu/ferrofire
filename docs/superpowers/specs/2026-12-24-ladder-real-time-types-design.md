# Ladder types: REAL and TIME beside BOOL and INT

Bead: `ferrofire-iqz`. Date: 2026-12-24. Extends [the ladder design](2026-11-28-ladder-design.md).

## Goal

A ladder program declares `REAL` and `TIME` variables. Compare, move and math work on them, a timer takes its preset
from a `TIME` variable, and the field device, PLCopen TC6 and the studio editor carry the same program.

## Non-goals

- `STRING`, `WSTRING`, `TOD`, `DATE`, `DINT`, `WORD`, `LREAL`, `%ML`.
- Type checking between operands (the current rule stays: the destination type decides).
- Conversion function blocks, time units other than `s` and `ms` in TC6 literals, `TIME` counter presets.
- A change to `src/model.rs` or `src/expr.rs`.

## Decisions

- **`REAL` is the engine's 64-bit float.** It is not rounded to IEC 32-bit REAL, because every other signal is 64-bit.
- **`TIME` is a number of milliseconds.** `ET` and `preset_ms` already are. YAML literals and `init` are plain numbers.
- **`STRING` is refused.** The engine holds numbers only. Both YAML load and TC6 import say
  `type STRING is not supported: the simulation holds numbers only`. `STRING` and `WSTRING` match in any case,
  because the TC6 string element is `<string/>`.
- **Destination type decides.** `BOOL` takes `!= 0`; `INT` truncates toward zero and wraps (unchanged); `REAL` and
  `TIME` take the value as it is. So INT / INT into a REAL destination keeps the fraction. Mixed operands stay allowed,
  as `BOOL` and `INT` are today.
- **Divide by zero** leaves a `REAL` or `TIME` destination unchanged, as for `INT`.
- **Not finite:** in a program that declares a `REAL` or `TIME` variable, a move or math box whose result is infinity
  or NaN leaves an `INT`, `REAL` or `TIME` destination unchanged. A stored NaN would otherwise stay until restart. The
  check is `(v - v) == 0` in the lowered expression. Programs with only `BOOL` and `INT` lower as before.
- **Addresses:** `%ID`, `%QD`, `%MD` 0..1023 hold `REAL` or `TIME`. `%xW` stays `INT`, `%xX` stays `BOOL`. A variable
  with no address may have any type. These address forms are not checked against OpenPLC (unverified).
- **Inputs:** `REAL` and `TIME` latch the wired value unchanged (no truncation, no clamp).
- **Timer preset:** `preset_ms` is a number or the name of a `TIME` variable (not `INT`, not `ET`). The variable is
  read each scan where the box is solved, so a change applies to a running timer. `ET` is capped at the current preset.

## Format

```yaml
vars:
  - {name: level, address: "%ID0", type: REAL}
  - {name: delay, type: TIME, init: 3000}
rungs:
  - - {compare: '>', a: level, b: 2.5}
    - {timer: TON, instance: t1, preset_ms: delay}
    - {coil: alarm}
```

- `VarType` gets `Real` and `Time` (`"REAL"`, `"TIME"`). `Timer.preset_ms` becomes `Operand`.
- `init`: `BOOL` 0 or 1; `INT` whole, in range (unchanged); `REAL` and `TIME` any finite number.
- A port of a `REAL` or `TIME` variable is an analog signal. On a field device it binds to an `analog` tag (today's
  code treats every type but `INT` as binary, in `solo_model` and `fd::ladder::bind`; both must test for `BOOL`).
- Present programs serialize, lower and export byte-identical. A numeric preset emits the same expression text.
- TC6: types `REAL`, `TIME`. `initialValue` is `2.0` for REAL, `T#3000ms` for TIME. `PT` is a `T#` literal or a
  variable name. An operand `T#..` reads as milliseconds. On export, in compare, `MOVE`, `ADD` and `SUB`, a numeric
  literal is written `T#<n>ms` when the other operand or the destination is a `TIME` variable. This wins over `REAL`.
  Otherwise a literal beside a `REAL` variable (operand or destination) is written with a decimal point. In `MUL` and
  `DIV` the number is a scale factor and is never written `T#`. Other literals are written as today, also beside `ET`.

## Errors

Text reads `block.program.rung N: ...` or `variable \`v\`: ...`, as now.

- `STRING`: the message above. Other unknown types name the four supported ones.
- Address and type mismatch: `address \`%IW0\` does not fit type Real (X is BOOL, W is INT, D is REAL or TIME)`.
- Timer preset naming a missing variable: the existing "not a variable" text. A non-`TIME` variable:
  `preset \`n\` must be a TIME variable`.

## Tests

Existing tests that expect a refusal of `%MD0` (`tests/ladder.rs`, `tests/tc6.rs`, `ladderEdit.test.ts`) or of
`REAL` and `TIME` (`tests/tc6.rs`) change, because this behaviour changes. `%ML` stays refused. No golden changes.

- Scan trace: REAL compare, move and math (fraction kept, INT destination truncates, DIV by 0 holds), TIME preset from a
  variable changed during a run, TON, TOF and TP each with a variable preset.
- Byte identity: the tank example's lowered model is the same before and after.
- Field device: a REAL `%ID` / `%QD` pair on analog tags matches the `plc` block; binary tag refused.
- TC6 round trip of a REAL and TIME program, with a `TIME * 2` that stays a plain `2`; `<string/>` refused.
- A REAL overflow (MUL) keeps the old value of a REAL and of an INT destination.
- Web: `mirrorCheck` agrees with the server rules; add a REAL variable; timer preset accepts a variable name.
- Mutation to zero survivors on the changed `src/` lines.

## Risks

- A `REAL` or `TIME` input symbol (NaN on a wire), or a forced value, can still show infinity or NaN. Only move and
  math destinations are guarded. Programs with only `BOOL` and `INT` keep today's NaN behaviour.
- A `TIME` preset variable has no init field in the studio new-tag form. Set it in "Advanced: JSON".
- `preset_ms` as `Operand` changes the parse error for a wrong-typed preset.
- TC6 names follow the schema from memory (unverified), as before.
