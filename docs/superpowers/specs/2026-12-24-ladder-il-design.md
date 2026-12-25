# Ladder editor: typed Instruction List

Bead: `ferrofire-o0r`. Date: 2026-12-24. Extends [the ladder editor design](2026-11-30-ladder-editor-design.md).

## Goal

The ladder dialog shows the program as Instruction List (IL) text and takes it back. The drawing follows the text as
the user types. Apply saves it as one `set_program`. Rungs to IL to rungs gives the same rungs.

## Non-goals

- A conforming IEC 61131-3 IL compiler: no jumps, labels, `JMP`, `RET`, `ST` of an intermediate result, or user
  function calls.
- Declaring variables in IL. Tags are made as today (tag picker, JSON, import).
- A change to Rust, the server API, the rung model or the scan.
- Syntax highlighting, completion, keeping the user's comments or layout.

## Decisions

- **Parser and printer are in the web editor** (`studio/web/src/il.ts`). The drawing must follow each key press, the
  dialog already holds the program, and `set_program` already saves it. Rust would need a new endpoint.
- **One text for the whole program.** A line `RUNG` starts each rung. The first rung may leave it out.
- **IL names, one ferrofire dialect.** The operator names are those of IEC 61131-3 IL. The standard conditions boxes
  with jumps, which a rung tree cannot hold, so each box is one instruction that runs on the current result. The docs
  say which forms are our own. All standard references are unverified (no copy of the standard was checked), and so
  is the bead's note that edition 3 deprecates IL.
- **Same checks as the drawing editor.** Text that adds a `mirrorCheck` complaint is refused.
- **Text is rewritten after Apply** in the printer's form. Comments are dropped.
- **Identity is up to defaults.** `nc: false` and `mode: normal` are not kept.
- **A draft locks the drawing.** While the text differs from the printed program, the drawing shows the draft, with no
  live view and no drawing edits. Apply or Revert ends the draft. A program that cannot be printed has no draft.

## Format

One instruction per line. Keywords ignore case, names do not. `(* ... *)` on one line is a comment.

| Rung element | At the start of a rung or group | Later |
|---|---|---|
| contact | `LD x`, `LDN x` | `AND x`, `ANDN x` |
| edge contact (own form) | `LD x R_EDGE`, `LD x F_EDGE` | `AND x R_EDGE`, `AND x F_EDGE` |
| compare `GT GE EQ NE LT LE` | `LD a` then `GT b` | `AND( a`, `GT b`, `)` |
| parallel | first leg, then `OR ...` for each other leg, or `LD(` ... `)` | `AND(` ... `)` |

Elements that are written the same in any position:

- Coils: `ST q`, `S q`, `R q`.
- Own forms: `MOVE src, dst` and `ADD a, b, dst` (also `SUB`, `MUL`, `DIV`).
- Timers (own form of `CAL`): `CAL TON t1(PT := T#1000ms)`, also `TOF`, `TP`. `PT` takes `T#<n>ms`, `T#<n>s`, a
  plain number of ms, or a `TIME` variable. The printer writes `T#<n>ms`.
- Counters: `CAL CTU c1(PV := 10, R := rst)`, `CAL CTD c2(PV := 10, LD := load)`. `PV` is a number. `R` (CTU only)
  and `LD` (CTD only) are optional and are the model's `reset`.

Numbers: an operand is a number when `Number(token)` is finite (the rule of `setOperand`), also inside `T#...`, so
`-5` and `1e+21` read back.

Edge contacts: `R_EDGE` and `F_EDGE` also go on `OR x`, which is a one-contact leg. After `LDN`, `ANDN` or `ORN` they
are a syntax error, because the server refuses a contact that is both `nc` and edge and `mirrorCheck` does not look.

Grouping. A group is a rung, or the inside of `LD(`, `AND(` or `OR(` up to its `)`. Inside a group the text reads
left to right.

- `LD`, `LDN` and `LD(` are only the first instruction of a group. A coil, `MOVE`, math or `CAL` may also be first.
- `AND` appends to the series of the group. It cannot be first.
- `OR` cannot be first, that is, with no instruction yet in the group. `LD( )` is an instruction, so `LD( )`, `OR b`
  is a parallel of an empty leg and `b`.
- `OR` turns the whole series so far into the first leg of a parallel. It adds another leg to a parallel only when that
  parallel was made by an `OR` of the same group, with no other instruction and no `)` since. So `LD a`, `OR b`,
  `OR c` is one parallel of three legs, `LD a`, `AND b`, `OR c` is `(a AND b) OR c`, and `LD(`, `LD a`, `OR b`, `)`,
  `OR c` is a parallel whose first leg is the parallel `a OR b`.
- A compare takes the plain `LD` directly before it in the same group as its left side. Only then may that operand be a
  number.
- Outer parentheses add no element. `LD( a`, `AND( a` and `OR( a` are the opener followed by a line `LD a`. `LD( )`
  is an empty first leg and `OR( )` an empty leg.

Printer: every rung gets a `RUNG` line, so `[]` prints as empty text and `[[]]` as `RUNG`, and both read back. A
parallel at the start of a group is written as its first leg inline and then the `OR` lines. It uses `LD(` for the
first leg when that leg is empty or is only a parallel (else the two would merge). A one-contact leg is `OR x`,
`ORN x` or `OR x R_EDGE`, any other leg is `OR(` ... `)`.

```
RUNG
LD start
OR motor
ANDN stop
ST motor
RUNG
LD level
GT 2.5
CAL TON t1(PT := delay)
ST alarm
```

API (pure, no React):

```ts
printIl(rungs: Node[][]): { text: string } | { error: string }
parseIl(text: string): { rungs: Node[][]; marks: Mark[]; starts: number[] } | { error: string }   // "line 3, column 5: ..."
checkIl(stored: Program, text: string): { program: Program } | { error: string }
```

`marks` are the variable and instance names (`rung`, `line`, `column`, `name`, `write`); `starts` is the first line of
each rung.

`checkIl` parses, keeps `stored.vars`, and runs the editor's `gesture` check (exported from `ladderEdit.ts`).
`gesture` compares complaints without their `Rung N: ` prefix, so a new or removed rung above an old complaint does not
count it as new. This also mends Delete rung.

UI: a `<details>` "Advanced: Instruction List" above "Advanced: JSON", with a textarea (same class and label pattern),
an error line with `role="alert"`, Apply and Revert.

- `shown` stays the stored program, and `commit` keeps using it. The drawing uses a second value, `drawn`: the last
  draft that passed `checkIl`, or `shown`. Only the layout, the key navigation, the SVG and the status line read
  `drawn`. A draft with no rungs draws as one empty rung.
- The draft exists while the program prints and the text differs from that print. A syntax or check error keeps the
  last good drawing.
- During a draft: no live view, no forcing, no toolbar edits or Import, no keyboard edits, no property panel. Export
  and Clear all forces stay.
- Apply is off while the text has an error or an edit is being saved. When the draft prints the same as the saved
  program (only comments, case or spacing changed), Apply only restores the printed text. Else it goes through
  `commit`, so Undo works. A refused save keeps the text.
- The text is reset when the printed program or the program name changes. A change of variables only (a tag added in
  the JSON box) keeps the typed text and checks it again. During a draft the JSON Apply leaves the dialog open.
- A program that cannot be printed: empty read-only textarea, the printer's error, no draft, no Apply, and all drawing
  edits and the live view stay.

## Errors

All read `line L, column C: message`, both 1-based. The first error stops the parse.

- Syntax: unknown instruction or parameter, missing or extra operand, bad time literal, a number where a variable is
  needed, `R_EDGE` or `F_EDGE` after `LDN`, `ANDN` or `ORN`.
- Structure: `(` never closed (at the opener), `)` with no group, `OR` or `AND` first in a group, `LD` not first (the
  text says to add `RUNG`), a compare that does not follow the `LD` of its left side.
- Checks: the `mirrorCheck` text, placed at the first use in that rung of the name it quotes (a write when it says
  the name cannot be written), else at the rung's first line. "Nothing can follow a coil" is of the second kind. The
  docs say that a coil ends its rung or branch, and show two outputs as a parallel of coils:
  `AND(`, `ST a`, `OR(`, `ST b`, `)`, `)`.
- Printer: a parallel with fewer than two legs, a contact that is both `nc` and edge, or a name that would not read
  back as itself (empty, with a space, comma, parenthesis, `(*` or `:=`, or one that reads as a number or `T#` literal).
  JSON still edits such a program.
  A printer error reads `rung N: message`, and non-finite numbers and unknown compare or math operators are refused
  too.

## Tests

- `il.test.ts` property test: seeded generator (no new dependency), some thousands of programs with every element,
  nested and empty legs, parallels at the start of legs, negative and very large numbers. `parseIl(printIl(r))`
  equals `r`.
- Fixed cases: the example above to its exact tree and back to the same text, three legs, `(a AND b) OR c`, a
  parallel as the whole first leg, `LD( )` then `OR b`, empty text to `[]`, a lone `RUNG` to `[[]]`.
- One case per error, with its line and column.
- `checkIl`: positions, and a `RUNG` added above a rung with an old complaint passes.
- `LadderDialog.test.ts`: typing redraws; an error keeps the last drawing; Apply sends one `set_program`; a comment
  only Apply frees the toolbar and drops the comment; Revert; a one-leg parallel leaves the toolbar on.
- One Playwright case: type a rung, Apply, the drawing shows it. Dark and light use existing classes.

## Risks

- The dialect looks like IL but is not portable to another tool. The docs say so; TC6 stays the exchange format.
- `LD a`, `GT b` means a compare, `LD a`, `AND b` means two contacts. Both follow IL reading of the current result.
- An outside edit of the program replaces unsaved text, as the JSON box does today.
