# Structured Text in the `plc` block and on the field device

Beads: `ferrofire-gba`, `ferrofire-b4lx`. Date: 2026-12-24. Extends [the ladder design](2026-11-28-ladder-design.md)
and [the field device design](2026-11-30-fd-ladder-design.md).

## Goal

A program in the `programs:` map may be IEC 61131-3 Structured Text (ST) instead of rungs. The `plc` block, the field
device and studio take it. It runs on the SAME solver as rungs: ST lowers through the code that lowers ladder.

## Non-goals

- `WHILE`, `REPEAT`, `EXIT`, `RETURN`, pointers, references, arrays, structs, user functions and function blocks,
  standard functions (`ABS`, `MIN`, `REAL_TO_INT`, ...), `VAR CONSTANT`, `RETAIN`, types beyond `BOOL INT REAL TIME`.
- TwinCAT dialect, TcUnit, any downloaded corpus.
- Conversion between ST and ladder, IL or TC6. No TC6 export or import of ST bodies.
- Claimed conformance. No copy of the standard or of matiec was checked. "As OpenPLC takes it" is unverified.

## Decisions

- **Front end only, no second solver.** A new child module `src/model/diagram/ladder/st.rs` parses ST and drives the
  existing `Scan`: `x := e` is `assign` with the current guard as power. `IF`, `ELSIF` and `CASE` become guards (both
  sides are compiled, a false guard keeps the old value). Timers and counters call `Scan::timer` and `Scan::counter`.
  Latency, held values, forcing, online edit and the field device follow with no new rules. Rejected: an interpreter,
  and translating ST to rungs (nested expressions would need visible temporary variables).
- **Stored as text.** `Program` gets `st: Option<String>`. With `st`, `rungs` must be empty, and `vars` is derived
  from the `VAR` blocks when the program is read (given `vars` are replaced). It is still serialized, so ports, wires,
  the live view, `<map>` and the web code work unchanged. Without `st`, `vars` and `rungs` stay required, with today's
  errors. Text whose declarations do not parse gives empty `vars`, and `check` reports the error.
- **Calls inside `IF` and `CASE` were added on 2026-12-27** (`ferrofire-bprr`): outputs hold while skipped and the time of
  a running timer goes on, as in the matiec source. `FOR` stays refused.
- **Several calls of one instance were added on 2026-12-27** (`ferrofire-dww0`): the time of each timer goes on once at the
  start of a scan, and the calls add none. The rule as first built:
- **Calls of function blocks are top level only** (not in `IF`, `CASE` or `FOR`), and each instance is called at most
  once. A timer that is not called would need its own time rule. Refused with line and column. All inputs are
  required, except `R` of `CTU` and `LD` of `CTD` (the `R` of `SR` is required).
- **Strict types**, so that nothing converts in silence. `AND OR XOR NOT` take `BOOL`. Arithmetic takes numbers.
  `BOOL := BOOL`, `INT := INT`, `REAL := REAL or INT`, `TIME := TIME`. `TIME` allows `+ -` with `TIME` and `* /` with a
  number. `REAL` cannot go into `INT`. Operands of `INT` and `REAL` may mix and give `REAL`. `MOD` takes two `INT`.
- **Integer division truncates toward zero inside the expression** when both operands are `INT`, so `7 / 2 * 2` is 6.
  Intermediates are 64-bit floats; `INT` wraps only when stored (as ladder does).
- **Divide by zero:** the quotient is 0. An assignment whose expression holds a `/` with a zero divisor also keeps the
  old value (ladder `DIV`). `MOD` by zero is 0 and does not hold the assignment.
- **No operand is copied.** Lowering builds `expr` text, and `expr` has no truncate function, so inline forms would
  copy a whole subtree and grow exponentially in a chain. Every `/` and `MOD` node puts its dividend, divisor and
  result into symbols (`Scan::emit`) before any reuse, and the assignment guard uses the divisor symbols. Conditions,
  the running "none taken yet" flag, call arguments and the `CASE` selector (once, not per label) are symbols too.
- **Not finite.** Every ST assignment to a non-`BOOL` variable keeps the old value when the result is infinity or NaN,
  also in a program with only `BOOL` and `INT` (a long product can overflow, and the `INT` wrap would store NaN).
  Ladder lowering does not change.
- **`R_TRIG` and `F_TRIG` behave as ladder `P` and `N` contacts**: previous `CLK` starts false, so `F_TRIG` gives no
  pulse on the first scan. matiec may pulse there when `CLK` is false (from memory, unverified). Online edit: each
  trigger pushes an `EdgeMem` (held previous `CLK`, the `CLK` symbol, key block, kind and instance), so a new instance
  takes `CLK` at the swap and does not pulse, and an old one keeps its memory.
- **Every declared instance exists**, called or not. An uncalled one stays at rest. Member types: `Q` and `Q1` are
  `BOOL`, `ET` is `TIME`, `CV` is `INT`.
- **`FOR` unrolls.** `FROM`, `TO` and `BY` are integer literals in -32768..32767, `BY` is not 0, the control variable
  is an internal `INT` that the body does not assign (so a nested `FOR` cannot reuse it). After the loop it holds the
  first value past the end, stored as any `INT` (it wraps).
- **Invalid ST is not saved by studio.** `set_program` refuses it with line and column, like other refused ops. A
  hand-edited file with an error loads as far as `check`, which reports the same text.

## Format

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

```yaml
programs:
  main:
    st: |
      PROGRAM main
      ...
      END_PROGRAM
```

- `PROGRAM name` ... `END_PROGRAM` is required, one per text. The name in the text is not used (the map key is).
  `CONFIGURATION` ... `END_CONFIGURATION` after it is skipped (its task interval is not used).
- `VAR`, `VAR_INPUT`, `VAR_OUTPUT`: `a, b : INT;` or `x AT %IW0 : INT := 5;`. Direction comes from the address only.
  Address, type and `init` rules are those of ladder (`var_ok`).
- Keywords and names ignore case. Names fold to lowercase and follow the ladder name rule; `pw` is reserved.
- Comments `(* *)` and `//`. Pragmas `{ }` are skipped.
- Operators, low to high: `OR`; `XOR`; `AND &`; `= <>`; `< > <= >=`; `+ -`; `* / MOD`; `NOT`, unary `-`.
  Literals: `TRUE FALSE`, integers, reals, `T#<n>ms`, `T#<n>s`.
- Calls: `TON TOF TP (IN, PT)` give `Q, ET`; `PT` is a `T#` literal or a `TIME` variable. `CTU (CU, R, PV)` and
  `CTD (CD, LD, PV)` give `Q, CV`; `PV` is an integer literal 0..32767; `R`, `LD` are any `BOOL` expression.
  `R_TRIG F_TRIG (CLK)` give `Q`. `SR (S1, R)` and `RS (S, R1)` give `Q1`. Arguments are named (`IN := x`), any order.
- `CASE` selector is `INT`; labels are integers, lists and ranges `a..b`.

## Errors

All syntax and type errors read `line L, column C: message`, 1-based, columns in characters. The first error stops.
`check` and `set_program` put `block.program: ` or `program: ` in front. Examples: `WHILE is not supported`,
`call a function block outside FOR`, `cannot assign REAL to INT variable \`n\``.

Bounds, each with its own message: text 64 KiB; nesting (statements, parentheses, unary operators) 32; 256 operands and
256 operators in one expression; 256 values in one label list (a range counts 2); unrolled size 1000. The unrolled size
counts each statement, each `ELSIF` and each `CASE` branch (so thousands of empty branches in a loop cannot pass), and
each `FOR` iteration counts 1 plus its body, so an empty or nested empty loop counts too. `check` computes it from the
literals and refuses before anything unrolls. They keep `expr` (recursive) and compile time
safe on untrusted text.

Field device: a file that the JSON and YAML readers refuse and whose first word after comments and pragmas is `PROGRAM`,
then white space and no `:` (a YAML key), is ST. The readers go first, so the `{` of JSON is never skipped as a pragma.
An unclosed `(*` there is ST too, so the error names it. On reload a YAML map that looks like ST (a key `program a`)
still needs `...`.
Errors are `ConfigError`s with the file name.
A JSON or YAML program with `st` works too. `<map>` and tag rules are unchanged. A raw `.st` file needs no `...` end
marker on reload: a cut file has no `END_PROGRAM` and is refused.

Studio: TC6 export of an ST program is refused in the HTTP handler: `an ST program has no TC6 form`. The library
`tc6::export` does not change.

## Tests

- `tests/st.rs` (in an `it_*` group): the tank start/stop in ST gives the same trace as the ladder example, scan for
  scan; `IF`/`ELSIF`/`ELSE`, `CASE`, `FOR`, `7 / 2 * 2`, wrap, divide by zero; each function block; a forced variable;
  online edit keeps timer state and a new `R_TRIG` with `CLK` true does not pulse; an uncalled instance reads rest; an
  `INT` only overflow keeps the old value; a 256 operand division chain and 32 nested `MOD` lower to text that grows
  linearly; a huge empty `FOR` and empty nested `FOR`s are refused; one refusal per rule with its exact line and column;
  each bound at limit and limit + 1.
- `tests/firstscan.rs`: each block also runs as a one-call ST program against the same JSON trace and `known_diff`
  (the fixture `.st` files use arrays and `ADSLOG`, so they are not loaded).
- Ladder programs serialize and lower byte-identical. A program with `st` round-trips through YAML.
- Fuzz target `fuzz/fuzz_targets/st.rs`: any text; a program that loads is stepped. In `FUZZ_TARGETS`.
- Field device: a `.st` file drives the seal-in like the `plc` block; reload; a cut file keeps the old program.
- Web: the text view, Apply, an error marks its line, import and export; one Playwright case.
- Mutation to zero survivors on changed `src/` lines.

## Risks

- Both sides of every branch are compiled and evaluated each step. Large unrolled loops cost time; the bound caps it.
- Real OpenPLC programs use standard functions and conversions that are refused. The message names the construct.
- Semantics of `F_TRIG` first scan, `MOD` by zero and the value after `FOR` may differ from matiec (unverified).
