# Studio blocks and UX: sensor, actuator, belt, plot filter, ladder entry, context menu, double-click

Date: 2026-12-01. Epic bead: ferrofire-ya3i. Status: approved by the user with four answers (section 0); the rest is
for the builders.

Every choice I made myself, where the request and the answers left a gap, is marked **(orchestrator's call)** with its
reason, so you can overrule it. Choices that are the user's own answers are marked **(user's answer N)**.
Code references are `file:line` in the `studio-blocks` worktree at commit dac4bcd6.

## 0. The user's answers (binding, they override anything below that differs)

1. Belt: discrete items. An engine transport-delay primitive, so items arrive unchanged after `length / speed` with
   speed varying over time; deterministic, bounded memory; photo-eye, item counters and a jam fault.
2. Sensor noise: both, `noise: none | jitter | gaussian`. Gaussian is a new seeded function in the expression engine
   (`src/expr.rs` `FUNCS`), deterministic for a given seed and step; existing models' bytes and results unchanged.
3. Double-click on a block jumps to its parameters in the inspector (select, scroll, focus the first field), with a
   Filter parameters box for long lists. No new all-blocks list view.
4. Faults: named writable tags. Each sensor and actuator publishes its own `<id>.fault` tag with named modes, shown by
   name in the inspector and live controls, writable over Modbus, DNP3 and the probe without wiring an input block.

## 1. Intent

The request, lightly cleaned up: add a generic sensor and a generic actuator block to ferrofire and to Studio, add a belt
block in an industrial section, make the plot tag list filterable, make the ladder logic editor easy to find, give
blocks a right-click menu (Delete and other options), and make double-click on a block open its parameters even when
the list is long.

Why: a training or cyber-range diagram needs the field-device layer between PLC and process, and its faults (stuck
sensor, failed-high sensor, frozen actuator, jammed belt) are what an operator or attacker pokes. Today you hand-build
it from `lag`, `rate_limiter`, `saturation` and `expression`. In Studio the plot tag picker is a flat run of checkboxes
in a 90 px box (`studio/web/src/PlotChart.tsx:59-77`, `theme.css:167-169`); the ladder editor is reachable only
through the inspector's "Edit ladder" (`Inspector.tsx:132-139`); and there is no context menu or double-click handler
anywhere in the canvas (`Canvas.tsx:107-145`).

## 2. Goals, non-goals, anti-goals

Goals

1. Three new registry blocks (`sensor`, `actuator`, `belt`) in a new `industrial` group.
2. Three small, general engine additions the blocks need: a seeded Gaussian expression function (`gauss`), a
   transport-delay primitive (`lines:`), and named modes on a model input tag (`modes:`). Each is additive and opt-in.
3. Faults are named, runtime-writable tags the block declares itself.
4. Plot picker: type to filter, select all shown, clear, show only picked.
5. A visible way into the ladder editor from the header, the node and the context menu.
6. Right-click menu on a block with Delete and a few other actions, reachable by keyboard.
7. Double-click a block: select it and land on its parameters, with a parameter filter for long lists.

Non-goals

- No belt layout, sorting, diverters, merges or two-way belts; one belt moves items one way.
- No new template and no change to `quadruple-tank`, `tank-start-stop` or any lesson check value (see
  `src/lessons.rs:406`, `tests/ladder.rs:1068-1410`).
- No saved plot views, no persisted tag selection, no nested menus, no edge or pane context menus.
- No new all-blocks parameter list view (user's answer 3).
- No hardware (Modbus) mapping for the new blocks beyond what ordinary wires to `hardware` blocks already give
  (`src/model/diagram/hw.rs:240-330`). The fault tags are ordinary input tags, so whatever already serves model input
  tags serves them (section 5.5).
- No true Gaussian: `gauss` is the sum-of-12-uniforms approximation (section 4.2). A tail-exact generator needs `ln`
  and `cos`, which are not bit-identical across platforms.

Anti-goals (must not happen)

- No change to the published bytes (tags, order, values) of any existing model or template. The engine additions are
  new names (a function, two optional YAML keys); nothing is edited for existing types, and a model that uses none of
  them compiles to the same slot table as before. A test pins this (section 6).
- No new heavy dependencies, Rust or npm. Menu and filter are plain React, copied from existing patterns. The PRNG is
  about ten lines of integer arithmetic, not a crate.
- Every existing test stays green. The pins that must change on purpose are listed in section 5.6.
- No loosened bounds: no wider tolerances, no raised Tab budget (section 7.2), no disabled axe rules.

## 3. Facts the design rests on

- A block is one entry of `static REGISTRY: [BlockType; 47]` (`src/model/diagram/mod.rs:252`), built with `block(...)`
  and the port/param helpers (`mod.rs:169-207,245-250`). Groups today: signal, control, power, frequency, ibr, water,
  hardware (`mod.rs:121-125`). **There is no `industrial` group**; it exists only as a template category
  (`src/templates.rs:13`). `ParamKind` is `Num, Const, Text, Expr, List, Points` (`mod.rs:135`); there is no enum kind,
  so a choice such as `noise` is a `Text` param checked in the block's `check`.
- Stateful signal blocks lower through `ode` (`x' = f`, RK4) and `follow` (a `toward` state, `src/model.rs:1405`:
  `move_toward(cur, target, rate * dt)`, `src/model.rs:424-431`) (`signal.rs:225-262`). **A rate of 0 holds the state
  exactly** (`d.abs() <= 0` is false for any `d != 0`, so it returns `cur + 0 * sign`), which is what the stuck faults
  use. `INSTANT = "1e300"` makes a state jump.
- `Model::step` (`src/model.rs:1393-1437`) reads `toward` targets, bodies and resets at instant t, advances the ODE
  states by RK4 over `substeps`, commits the `toward` and body results, applies bounds, adds `dt` to `time`, and
  evaluates the expression list once. Bodies (`Body`, `src/model.rs:381`, `declare_bodies` `:690`, `compile_bodies`
  `:890`) are the precedent for a state kind with its own slots and a commit phase; the transport line follows it.
- Expressions are `fn(&[f64; 3]) -> f64` over a value slice (`Func`, `src/expr.rs:13`; `FUNCS` has 13 entries,
  `:44-58`); they have no time symbol and no state. Time comes from a private state with `x' = 1`, as `zoh` does
  (`signal.rs:306-325`, with its `1e-9` guard and the `ponytail:` note that ticks assume the file's `dt`).
- **Writable tags exist only as model `inputs:`** (`InputDef`, `src/model.rs:124-134`; `write_spec` `:1266-1283`;
  `writable` `:1325`). A block publishes its own writable input by pushing an `InputDef` into `doc.inputs` during
  lowering: the plc does this for `<id>.force.<var>` and `<id>.forceval.<var>` (`ladder.rs:906-921`), declared only when
  compiled for a run (`Model::load_for_run`, `src/model.rs:1041`). Block outputs are published only through `output`
  blocks. The tags endpoint lists input tags with `writable`, `min`, `max` (`src/studio/actions.rs:372-399`).

## 4. Approaches (real choices)

### 4.1 Sensor and actuator: one block each, or small composable blocks

- A. One `sensor` block with an optional chain (gain, offset, lag, noise, quantise, clamp, fault).
- B. Several small blocks (`quantiser`, `noise`, `fault_override`) the user chains.
- C. A subsystem/macro that expands to existing blocks. Does not exist in the registry; would be a new feature.

Recommendation: **A** (orchestrator's call: the user asked for "a generic sensor block", fault injection needs one
place to hang the fault tag, and B multiplies palette entries and wires for a training audience). Cost: one larger
lowering function (about 50 lines) instead of reusing blocks as-is.

### 4.2 Noise: `noise: none | jitter | gaussian` (user's answer 2)

`noise` is a `Text` param, default `none`; `amplitude` (units) and `seed` apply to both other modes. `none` creates
no clock state and no extra expression, so a sensor without noise adds no state.

**`jitter`**: the repeatable two-sine jitter, `amplitude * 0.5 * (sin(7.3 c + seed) + sin(11.9 c + 1.7 seed))` with `c`
a private clock (section 5.1). Bounded by `amplitude`. Not statistical.

**`gauss(seed, n)`**, a new function in `FUNCS` (`src/expr.rs:44`, count 13 -> 14, arity 2):

- Value: an approximately standard normal number (mean 0, variance 1), a pure function of `(seed, n)`. `n` is the
  sample index, `seed` selects the stream. Both are floored to integers first (`x.floor() as i64 as u64`; Rust's
  saturating cast sends NaN to 0 and infinities to the extremes, so the result is still defined). Different `(seed, n)`
  give independent-looking values; the same pair gives the same value on every call, step, run and platform.
- PRNG: SplitMix64 (G. Steele, D. Lea, C. Flood, "Fast splittable pseudorandom number generators", OOPSLA 2014; the
  constants are those of Vigna's public-domain `splitmix64.c`: increment `0x9E3779B97F4A7C15`, multipliers
  `0xBF58476D1CE4E5B9` and `0x94D049BB133111EB`, shifts 30, 27, 31; the builder checks them against a source they read
  and cites the one used: unverified here, written from memory). It is counter-based: `state0 = mix(mix(seed) ^ n)`,
  then twelve outputs `x_i = mix(state += increment)`. No hidden state, so evaluating twice, out of order, or in an
  RK4 stage gives the same number.
- Uniform: `u_i = (x_i >> 11) as f64 * 2^-53`, exactly representable, in [0, 1).
- Gaussian: Irwin-Hall with 12 terms, `z = (u_0 + u_1 + ... + u_11) - 6.0`, summed in index order starting from `0.0`.
  Mean 0, variance exactly 1, excess kurtosis -0.1, support `[-6, 6]`. The builder cites the page or text read for the
  Irwin-Hall approximation (recalled here, unverified).
- Why this and not Box-Muller: Box-Muller needs `ln` and `cos` (and `sqrt`). `f64::ln` and `f64::cos` come from the
  platform libm and are not guaranteed bit-identical between Linux, macOS and Windows. The generator above uses only
  integer operations, one exact conversion, `+` and `-`, all correctly rounded IEEE 754 operations Rust does not
  reorder or fuse, so the same bits come out everywhere. Cost: tails stop at 6 sigma and the shape is Irwin-Hall, not
  exactly normal (section 6.4 puts this in the docs). **(orchestrator's call: the user asked for deterministic,
  repeatable goldens across platforms; that outweighs tail accuracy a training sensor cannot show.)**
- Sample index in a sensor: `n = floor(<id>.clk / dt + 1e-3)`, where `<id>.clk` is a private clock state (`x' = 1`)
  and `dt` is the diagram's `dt` (the `zoh` precedent). The `1e-3` guard keeps `n` constant for every RK4 stage inside a
  step (a stage sits at a ratio in `[k, k+1)`) and makes it equal `k+1` at the end of the step despite accumulated
  clock error. It holds while the accumulated error stays under `1e-3` of a step, which the builder measures for runs
  up to 10^6 steps and pins in a test; beyond that the index may lag by one. A model stepped at a `--dt` different from
  the file's `dt` samples at the file's ticks (same note as `zoh`). **(orchestrator's call: no engine time symbol, to
  keep the engine change to one function; the cost is this stated limit.)**
- Tests: see section 6.2. Existing models: a new function name cannot change an existing expression; `FUNCS` is
  searched by name (`src/expr.rs:352`).

### 4.3 Belt: discrete items on a transport delay (user's answer 1)

The model has no delay-line state and no transport delay (only `unit_delay` and `zoh`,
`src/model/diagram/mod.rs:274-337`). Options for the engine primitive:

- A. A generic delayed copy of a signal, `y(t) = u(tau)` with `integral(tau..t) v = L`. A stopped belt makes every new
  sample land at the same distance, so the buffer either grows with time or overwrites, and an item is not an
  object (no count, no spacing).
- B. **A first-in-first-out queue of items keyed by distance travelled** (chosen). Each item stores the belt's
  cumulative travel at the moment it was put on. It leaves when the belt has moved `length` further. Speed enters only
  through the travel coordinate, so a belt that speeds up, slows, stops, or jams is handled by the integrator that
  already makes that coordinate. Memory is a fixed ring.
- C. A chain of N lags. Smears the item and costs N states per belt.

Recommendation: **B** (orchestrator's call: it is the only option where an item is an object, arrives unchanged after
exactly the distance, and cannot grow memory; speed handling is free because travel is an ordinary RK4 state).

### 4.4 Where the blocks go

Recommendation (orchestrator's call): all three in one new group `industrial`. They are field devices, the user asked
for an industrial section, and one new group means one set of touch points (section 5.6). The alternative, sensor and
actuator in `control` and only the belt in `industrial`, scatters generic field devices across two palette sections.

### 4.5 Fault encoding: a named writable tag per device (user's answer 4)

Each sensor, actuator and belt declares `<id>.fault`, an analog input tag whose value is the index of a named mode.
Names and the mapping are in section 5.5. Replaces the earlier numeric code on an optional port: there is no `fault`
port and no `input` block to wire, so an unwired device is still attackable and a PLC or a probe reaches the tag the
way it reaches any other.

## 5. The engine additions and the blocks

### 5.1 Engine: transport line (`lines:`)

New model section `lines:`, an ordered map like `bodies:`; implementation in a new file `src/model/line.rs` (state,
`step`, tests), declared and compiled beside `declare_bodies` and `compile_bodies`, and stepped in `Model::step` as
below. A model without `lines:` allocates and does nothing extra.

```yaml
lines:
  b1.q:
    coord: b1.travel        # the name of a state (an ode or toward) that never decreases: distance moved
    length: 12              # distance an item travels before it leaves, > 0, a number
    put: "..."              # expression; an item is put on at each rising edge through 0.5
    capacity: 64            # most items on the line at once, 1..=4096, default 64
    pitch: 0.1875           # least distance between consecutive items, default length / capacity
    window: 0.1875          # photo-eye window at the exit end, default pitch
```

State, per line, allocated once at load and never again: a ring of `capacity` `f64` start coordinates, `head` and
`len`, the running maximum of `coord` seen, the previous `put` level, and three counters (`in`, `out`, `rejected`) as
`f64`. Memory is `8 * capacity + O(1)` bytes, at most 32 KiB plus a few words at the limit; the step does not
allocate.

Published slots, readable by expressions like any state, named `<line>.<field>`: `in` (items put on), `out` (items that
left), `on` (items on the line), `eye` (1 when any item is within `window` of the exit end), `exit` (1 on a step in
which at least one item left, else 0), `blocked` (1 on a step in which a put was refused, else 0), `rejected`
(cumulative refusals).

Step, inside `Model::step` (new, between the commit of `toward`/bodies and `self.time += dt`):

1. On entry (instant t values, like `toward`): `p = put.eval() > 0.5`; `rise = p && !prev`; `prev = p`;
   `d0 = max(coord_seen, v[coord])`.
2. After the ODE advance and commits: `d1 = max(d0, v[coord])` (a coordinate that falls or is NaN is held at its running
   maximum, so an item can never un-exit and the ring order stays sorted).
3. If `rise`: accept when `len < capacity` and (`len == 0` or `d0 - newest >= pitch`); the item's start is `d0`.
   Otherwise `rejected += 1` and `blocked = 1`.
4. Pop from the head while `d1 - head_start >= length`; each pop is `out += 1`, `exit = 1`.
5. `eye = 1` if any item has `length - window <= d1 - start` (scan from the head, which is the oldest, and stop at the
   first item outside the window: at most `len` steps, all bounded).
6. `self.eval()` at the end of `step` (already there) refreshes expressions that read the slots.

Because items store distance, **speed changes are handled by construction**: a stop keeps every item in place, a ramp
moves them by the integral of speed, and nothing is resampled. An item leaves on the first step end at which the belt
has moved `length` since it was put on, so its exit time is late by less than one step: the error bound is
`speed * dt` of distance.

Why a coordinate state and not a speed: `travel` is an ordinary RK4 `ode` state (`travel' = speed`), so the ramp of a
`follow` speed integrates to its closed form to RK4 accuracy without a second integrator in the line.

Errors at load (`line:` messages, all with a did-you-mean hint through `crate::hint`): unknown `coord` state,
`length <= 0` or non-finite, `capacity` outside `1..=4096`, `pitch <= 0` or `window <= 0`, unknown key (`deny_unknown_fields`).

Ordering: lines step after `bodies` and `toward`, before `time += dt` (orchestrator's call: the coordinate is the
post-advance value, the same instant the other commits see, so the belt's `travel` and its items agree at the step end).

### 5.2 `sensor`

Doc: "Reads a process value with scale, lag, noise, quantising, a range and a writable fault tag."

Ports

| Port | Dir | Kind | Notes |
|---|---|---|---|
| `in` | In | Signal | true process value, required |
| `out` | Out | Signal | the reading |
| `ok` | Out | Signal | 1 when the fault mode is `ok`, else 0 |

Params

| Param | Kind | Default | Unit | Meaning |
|---|---|---|---|---|
| `min` | Num, required | none | engineering units | bottom of range, also the `fail_low` value |
| `max` | Num, required | none | engineering units | top of range, also the `fail_high` value |
| `gain` | Num | 1 | none | scale |
| `offset` | Num | 0 | units | calibration offset |
| `t` | Num, literal must be > 0 | omitted = no lag | s | first-order lag time constant |
| `step` | Num, literal must be > 0 | omitted = no quantising | units | quantiser step |
| `noise` | Text | `none` | | `none`, `jitter` or `gaussian` |
| `amplitude` | Num | 0 | units | peak of `jitter`; standard deviation of `gaussian` |
| `seed` | Const | 0 | | `jitter`: phase in rad; `gaussian`: stream number (floored) |
| `drift_rate` | Num | `(max - min) / 100` | units/s | how fast `drift` moves the reading away |
| `init` | Num | `min` | units | lag state at t = 0 (only if `t` is set) |

`min` and `max` are required (orchestrator's call: `fail_high` and `fail_low` need real numbers, and a sensor with no
range is not a field device). `check` errors: `min >= max`; a literal `t <= 0`, `step <= 0` or `drift_rate <= 0`
(extend `positive()`, `signal.rs:69-77`); `noise` not one of the three words, with a did-you-mean hint;
`amplitude` set when `noise` is `none` is an error naming the fix, not silently ignored (orchestrator's call: a
silently dead param is the likeliest user mistake here).

Fault tag `<id>.fault`, modes in order (index = wire value):

| Index | Mode | Reading |
|---|---|---|
| 0 | `ok` | `out = r` |
| 1 | `stuck` | holds the last good reading |
| 2 | `fail_high` | `out = max` |
| 3 | `fail_low` | `out = min` |
| 4 | `drift` | `out = clamp(r + d, min, max)`, `d` ramping away at `drift_rate` up to the span |

Behaviour per step (this order, fixed). With `f = floor(<id>.fault + 0.5)`:

1. `c = gain * in + offset`.
2. Lag, if `t` is set: state `<id>.x` with `x' = (c - x) / t`, `x(0) = init`; else `y = c`.
3. Noise, if `noise` is not `none`: private clock `<id>.clk`, `clk' = 1`, `clk(0) = 0`, created only then.
   `jitter`: `j = amplitude * 0.5 * (sin(7.3 * clk + seed) + sin(11.9 * clk + 1.7 * seed))` (frequencies fixed, in
   rad/s). `gaussian`: `j = amplitude * gauss(seed, floor(clk / dt + 1e-3))`.
4. `r = y + j`.
5. Quantise, if `step` is set: `r = floor(r / step + 0.5) * step`.
6. Clamp: `r = clamp(r, min, max)`.
7. Fault: `hold` is `follow(init r, target r, rate = (f == 1) ? 0 : INSTANT)`, so it tracks `r` when healthy and freezes
   the instant the fault is raised (a rate of 0 holds exactly, section 3). `d` is `follow(0, target = (f == 4) ? (max -
   min) : 0, rate = (f == 4) ? drift_rate : INSTANT)`: it grows from 0 while `drift` is set and snaps back to 0 when
   the mode returns to `ok`. `out = f == 1 ? hold : f == 2 ? max : f == 3 ? min : clamp(r + d, min, max)`.
   Any `f` outside `0..=4` cannot occur: the tag's range is `0..=4` (section 5.5).
8. `ok = (f == 0)`.

The lowering adds states only for what is switched on: `hold` and `d` always (a fault is always possible), `x` only with
`t`, `clk` only with noise. (orchestrator's call: the fault states are cheap and a sensor whose faults could be
unavailable is not a useful target.)

Published: the fault tag only, writable. `out` and `ok` become tags through `output` blocks, read-only, as for every
block. Studio: the live label beside the output handle shows the reading (`BlockNode.tsx:9-79`), and a node whose
fault tag is not `ok` shows its mode name as a small badge in the existing issue/label slot (orchestrator's call: now
that modes have names, the badge is a one-line lookup and an instructor wants to see a faulted device at a glance).
Group colour: new `industrial` entry in `GROUPS` (`studio/web/src/graph.ts:164-175`).

### 5.3 `actuator`

Doc: "Moves a position toward a command with limits, a slew rate, a deadband and a writable fault tag."

Ports

| Port | Dir | Kind | Notes |
|---|---|---|---|
| `cmd` | In | Signal | commanded position, required |
| `powered` | In | Signal | optional, 0 stops motion (same convention as `valve`, `fluid.rs:318-323`) |
| `position` | Out | Signal | actual position |
| `error` | Out | Signal | `clamped command - position`, for PLC mismatch alarms |
| `at_limit` | Out | Signal | 1 when position is at `min` or `max` |
| `ok` | Out | Signal | 1 when the fault mode is `ok` |

Params

| Param | Kind | Default | Unit | Meaning |
|---|---|---|---|---|
| `min` | Num | 0 | units | bottom of travel |
| `max` | Num | 1 | units | top of travel |
| `stroke_s` | Num, literal > 0 | 10 | s | time to travel the full span; slew = `(max - min) / stroke_s` |
| `deadband` | Num | 0 | units | commands closer than this to the position are ignored |
| `init` | Num | `min` | units | position at t = 0 |

`stroke_s` mirrors the valve's (`fluid.rs:363-378`) so the two read alike. No lag param: a rate limit is the dominant
actuator dynamic and `follow` already gives a ramp. The earlier `safe` param is dropped: the two failure modes below
cover "fail open" and "fail closed" without one more number (orchestrator's call: a PLC valve's safe state is either
end of travel, and fewer params is the shorter inspector).

Fault tag `<id>.fault`, modes in order:

| Index | Mode | Behaviour |
|---|---|---|
| 0 | `ok` | follows the command |
| 1 | `stuck` | rate 0: stays where it is, ignores the command |
| 2 | `fail_min` | drives to `min` at the normal rate (fail closed on a valve, fail off on a drive) |
| 3 | `fail_max` | drives to `max` at the normal rate (fail open) |

(orchestrator's call: `fail_min` and `fail_max` over `fail_open` and `fail_closed`: a generic actuator has no
open/closed, and the names say which end of the travel without a convention.)

Behaviour: state `<id>.position = follow(init, target, rate)`; with `f = floor(<id>.fault + 0.5)`:

- `cl = clamp(cmd, min, max)`
- `tgt = f == 2 ? min : f == 3 ? max : (abs(cl - position) <= deadband ? position : cl)`
- `rate = ((max - min) / stroke_s) * (powered != 0 ? 1 : 0) * (f == 1 ? 0 : 1)` (the `powered` factor only when the
  port is wired).
- `error = cl - position`; `at_limit = (position <= min) or (position >= max)`; `ok = (f == 0)`.

Published and Studio as the sensor. `cmd` normally comes from a `plc` %Q or a controller; an `input` block on `cmd` is
how a range operator overrides it.

### 5.4 `belt`

Doc: "A motor-driven belt that carries discrete items from a feed to a discharge, with a photo-eye, item counters and a writable jam fault."

Ports

| Port | Dir | Kind | Notes |
|---|---|---|---|
| `run` | In | Signal | motor demand, 0..1 of max speed, required |
| `feed` | In | Signal | optional; an item is put on at each rising edge through 0.5; unwired = no items |
| `speed` | Out | Signal | m/s |
| `travel` | Out | Signal | metres moved since t = 0 |
| `eye` | Out | Signal | 1 when an item is in the photo-eye window at the exit end |
| `exit` | Out | Signal | 1 on a step in which an item left the belt |
| `count_in` | Out | Signal | items put on |
| `count_out` | Out | Signal | items that left |
| `on_belt` | Out | Signal | items on the belt now |
| `blocked` | Out | Signal | 1 on a step in which a put was refused (belt full or items too close) |
| `jammed` | Out | Signal | 1 while the fault mode is `jam` and `run` is above 0 |

Params

| Param | Kind | Default | Unit | Meaning |
|---|---|---|---|---|
| `length` | Num, literal > 0 | required | m | belt length |
| `max_speed` | Num, literal > 0 | required | m/s | speed at `run = 1` |
| `accel_s` | Num, literal > 0 | 2 | s | time from 0 to max speed |
| `max_items` | Const, integer 1..=4096 | 64 | items | the line's `capacity`, the memory bound |
| `pitch` | Num, literal > 0 | `length / max_items` | m | least distance between items |
| `eye_window` | Num, literal > 0 | `pitch` | m | photo-eye window length at the exit end |

`max_items`, `pitch` and `eye_window` map one for one to the line's `capacity`, `pitch`, `window`.

Fault tag `<id>.fault`, modes: `ok` (0), `jam` (1): the belt stops while `run` stays on, so a PLC can alarm on the
mismatch. (orchestrator's call: one mode, because the other belt failures (slip, overload trip) are speed
multipliers a user can do with `run`; a second mode can be added later without changing the tag, as `modes` is a list.)

Lowering: `<id>.speed = follow(0, clamp(run, 0, 1) * max_speed * (f == 1 ? 0 : 1), max_speed / accel_s)`;
`<id>.travel`, an `ode` with `travel' = speed`; and one line `<id>.q` with `coord: <id>.travel`, `length`, `put: feed`
(or `0` when unwired), `capacity`, `pitch`, `window`. Outputs are the line slots and the two states.

Closed forms for the tests (section 6.3): with constant speed `v` an item put on at `t0` leaves at the first step end
`>= t0 + length / v`; on the start-up ramp `travel = (max_speed / (2 accel_s)) t^2` for `t <= accel_s`, so an item put
on at rest leaves at `t = sqrt(2 length accel_s / max_speed)` when that is within the ramp, else at
`accel_s / 2 + length / max_speed`; a stop of `S` seconds delays every exit by `S + accel_s` (ramp down and up; corrected in task 6); a jam leaves `on_belt`
and every item position unchanged; `count_in - count_out = on_belt` at every step.

Published: the fault tag, writable. Everything else through `output` blocks. The cyber-range pokes are `run` (stop or
force the belt), `<id>.fault` (silent jam), and the `feed` source.

Studio: `belt` is in the `industrial` palette group; the node label shows type, id and live `speed`, plus the fault
badge of 5.2.

### 5.5 Named writable fault tags and how a block declares one

**Declaring.** Lowering pushes one `InputDef` into `doc.inputs`, exactly as `force_tags` does for the plc
(`ladder.rs:906-921`): tag `<id>.fault`, `ty: Analog`, `default: 0`, `min: 0`, `max: modes.len() - 1`, and a new
optional field `modes: Vec<String>` on `InputDef` (`src/model.rs:124`, `#[serde(default)]`, so existing files parse
unchanged). Unlike the plc force tags, which exist only in a run (`load_for_run`), the fault tag is declared in every
compile mode: it is part of the device's interface, so `tags`, `check`, `bundle`, `simulate` and a headless run all
list it, and a Modbus or DNP3 front end that serves model input tags serves it too (orchestrator's call: a
device you cannot attack outside Studio is no use to a cyber range). A diagram that also declares an `input` block
with the same tag fails the existing duplicate-tag check; the test asserts the message names both. Nothing is added for
diagrams without these blocks.

**Names to wire values.** The wire value is the index of the name in the block's declared mode list, as an ordinary
analog number (`ok` = 0). Modbus registers and DNP3 analog points carry numbers, not names, so the names live in the
tag's metadata and the number is what crosses the wire. The tag's range `0..=len-1` is enforced by the existing
write check (`write_spec`, `min`/`max`), so an out-of-range write is refused like any other. Lowering reads the tag as
`floor(tag + 0.5)`: a fractional write acts as the nearest mode and reads back as written (orchestrator's call: no
integer-only rule in `WriteSpec`, which every write path uses; `modes` as the only way a client learns the meaning is
enough).

**Load rules for `modes`:** 2 to 16 names, each `[a-z][a-z0-9_]*`, no duplicates, only on an analog non-bool input,
and `max == len - 1` when `max` is given (else it is set to that). Anything else is a load error with a hint.

**API.** `TagInfo` (`src/studio/actions.rs:354-364`) gains `modes: Option<Vec<String>>` (null for every existing tag, so
existing JSON consumers see one more null field; orchestrator's call: additive, and the TS type is updated with it).
`Model` gains `input_modes(tag) -> Option<&[String]>`.

**Studio.** The inspector, with a sensor, actuator or belt selected, shows a read-only "Fault tag" row: the tag name
and its mode list, so a student can see what can be written. The live panel's control for a tag with `modes` is a
`<select>` of names that writes the index (the same writer as today's numeric control, `LivePanel.tsx:47-80`;
`RunPanel.tsx:77` likewise); a tag without modes keeps the numeric control. The node badge is in 5.2. The probe and
the writes API accept the number (or the writes API accepts a mode name and maps it, which the builder may add if it is
a one-line lookup; the number is the contract).

### 5.6 Registry, group and pins

- `REGISTRY` length 47 -> 50 (`mod.rs:252`); the pin `assert_eq!(registry().len(), 47)` at `tests/ibr.rs:46` -> 50.
- The group allow-list test at `tests/diagram.rs:1087-1102` gains `industrial`.
- `FUNCS` 13 -> 14 (`src/expr.rs:44`); the function list in the module comment (`:6-7`) and in
  `docs/verification.md:361` gains `gauss`; the builder greps `docs/` for the list (`floor sin cos`) and updates every copy.
- New-group touch points: the `BlockType.group` doc comment (`mod.rs:121-125`); `docs/studio.md:52`; the studio colour
  map `GROUPS` (`studio/web/src/graph.ts:164`, unknown groups fall back to a hashed colour); palette `ORDER`
  (`studio/web/src/Palette.tsx:8`, unknown groups sort alphabetically after the known ones); the e2e order test
  (`studio/web/e2e/palette.spec.ts:20-25`, currently power, frequency, ibr, control, signal, water);
  `layout/subsystem.rs:9-16` (any other group falls to the "controls" region, acceptable); `layout/flow.rs:60-68`
  (acceptable). Palette position of `industrial`: after `water` (orchestrator's call: it keeps every existing section
  where it is).
- New blocks lower in `src/model/diagram/industrial.rs` with `is_industrial`, `check` and `lower` hooks, dispatched as
  `fluid.rs` is (`mod.rs:680-740`, `mod.rs:1134-1182`). `is_signal()` is the catch-all (`mod.rs:1134-1162`), so the new
  module claims its three types before it. (Fallback: arms in `signal.rs`; behaviour identical; builder's choice.)
- No existing block, template or lesson changes, so published bytes of existing models are unchanged.

## 6. Tests and docs

### 6.1 Engine: lines and modes

New `tests/line.rs` (YAML models, the harness at `tests/diagram.rs:301-320` for the belt):

- Closed forms: constant speed, one item at `t0`, exit within one step of `t0 + length / v` and never early; start-up
  ramp: exit time from the section 5.4 formula; a stop of `S` s mid-travel delays the exit by exactly `S` (within one
  step); a speed that doubles halves the remaining time.
- FIFO property test over a seeded random put pattern and a random speed profile, against an independent oracle (a plain
  `Vec` of start distances recomputed each step): same `in`, `out`, `on`, `eye`, `exit` on every step, never more than
  `capacity` items, `in - out = on` always.
- Bounds: `capacity` 4096 loads and steps without allocating (a counting allocator or `ring.capacity()` unchanged after
  10^5 steps); full belt refuses with `blocked` and `rejected`; `pitch` refuses a too-close put; a falling or NaN
  coordinate changes nothing.
- Determinism: two runs bit-identical; a model without `lines:` compiles to the same slot count and the same first
  100 steps as before (compare to a stored run of an existing model).
- Load errors: each of section 5.1, with its hint.
- `modes`: load rules of 5.5; `tags` shows `modes`, `min 0`, `max len - 1`; a write of `len` is refused and `len - 1`
  accepted.

### 6.2 Engine: `gauss`

In `tests/expr.rs` (or the module's unit tests):

- Pinned bits: `gauss(0, 0..8)`, `gauss(1, 0..8)`, `gauss(12345, 99)` compared as `f64::to_bits` hex against a reference
  vector generated by an independent implementation (a ten-line Python script using integers masked to 64 bits and
  `float` sums in the same order; the script and its output go in the commit body, not the tree). This is the
  cross-platform pin: the arithmetic is exact, so any platform must match.
- Statistics, fixed seed so they cannot flake, over `n = 0..200_000` for seed 0: mean in `[-0.01, 0.01]` (the standard
  error is 0.0022); variance in `[0.985, 1.015]`; skewness within `0.02`; excess kurtosis in `[-0.14, -0.06]` (the
  Irwin-Hall value is -0.1); fractions within 1, 2 and 3 sigma within 0.005 of 0.6827, 0.9545 and 0.9973 (a 12-term
  Irwin-Hall differs from the normal by well under that: the builder checks and states the observed values); lag-1
  autocorrelation under 0.01 in absolute value; correlation between seed 0 and seed 1 streams under 0.01; maximum
  absolute value at most 6. The bounds are the builder's to tighten to what a read of the distribution justifies,
  never to loosen.
- Purity: evaluating the same `(seed, n)` twice, and in reverse order, returns identical bits; non-integer arguments
  floor; NaN and huge arguments return a finite number in `[-6, 6]`.
- Pins: `FUNCS` count 14; an arity error message for `gauss(1)`; every existing expression test unchanged.
- Sensor noise (6.4) pins `gaussian` end to end at a few steps with `amplitude 0.5`.

### 6.3 Belt

In `tests/industrial.rs`: speed 1 at `t = 1` for `max_speed 2, accel_s 2`; `travel` closed form; an item through a
`length 10, max_speed 2` belt leaves at `t = 5 + accel_s / 2 = 6` within one step; two puts one `pitch` apart leave one
`pitch / speed` apart; stop and restart; `<id>.fault = jam` (value 1) stops speed and travel while `run` stays 1, sets
`jammed`, keeps `on_belt`; clearing it resumes and the items still leave in order; `eye` high exactly while the lead
item is in the window; `blocked` on a full belt; counter identities; validation (`length <= 0`, `max_speed <= 0`,
`max_items` 0 or 5000, non-integer `max_items`).

### 6.4 Sensor and actuator

- Sensor: scale (`in 4, gain 2, offset 1` gives 9); lag reaches 63.2% at `t` (like `tests/diagram.rs:322`); quantise
  (`step 0.5`: 1.26 gives 1.5, 1.24 gives 1.0); clamp; `noise jitter` stays within `amplitude` and equals
  `0.05 * (sin(7.3 t) + sin(11.9 t))` at a chosen time for `amplitude 0.1`, bit-identical for the same seed and
  different for another; `noise gaussian` equals `amplitude * gauss(seed, k)` at step `k` for `k` through 10^6 (the guard
  of 4.2), identical on two runs; `noise none` creates no `clk` state (state count); each fault mode written by name
  index: `stuck` holds the last reading and releases, `fail_high` gives `max`, `fail_low` gives `min`, `drift` moves at
  `drift_rate` and snaps back to 0 on `ok`, and `ok` output; a write of 5 is refused; validation (missing `min`,
  `min >= max`, `t = 0`, `step = -1`, `noise` misspelt with a hint, `amplitude` with `noise none`, unwired `in`, an
  `input` block with tag `<id>.fault`).
- Actuator: slew (`stroke_s 10`, `cmd 1`: 0.4 at `t = 4`, 1 by `t = 10`); scaled span `(8-2)/stroke_s`; clamp and
  `at_limit`; deadband; `powered` low halts mid-travel; `stuck` freezes, `fail_min` and `fail_max` drive to the ends and
  release; `error` each step; validation (`stroke_s <= 0`).
- Pins and API: counts and allow-list per 5.6; `tests/studio_actions.rs:344-358` still passes; `GET /api/blocks` lists
  the three in `industrial` and a diagram using them validates (`tests/studio_http.rs`); the tags endpoint lists each
  `<id>.fault` writable with `modes`, `min 0` and `max len - 1`, and the `output` tags read-only; a write through
  `POST /api/diagrams/{name}/run/writes` of a mode index is accepted. The builder checks how `src/bennu.rs` and the
  field-device front ends enumerate input tags and states in the test or the docs whether the fault tag is served
  over Modbus and DNP3 as is (unverified here); if a front end lists only published outputs, the fix is that front
  end's tag list and a bead is filed if it is more than a few lines.
- Unchanged bytes: load `quadruple-tank` and `tank-start-stop` and compare tags and a stored step run to the values in
  the existing tests; a new test steps one existing model 100 steps and compares every tag to a stored run made at
  dac4bcd6.
- Example diagram `docs/examples/industrial-line.yaml` (input, sensor, pid, actuator, belt with a photo-eye feeding a
  counter) used as a fixture. Not a template (orchestrator's call: a template is a lesson-grade promise).
- Mutation: `<wrapper> mutator --lines <n,...>` on the changed lines of each changed Rust file (`src/expr.rs`,
  `src/model.rs`, `src/model/line.rs`, `src/model/diagram/industrial.rs`, `src/studio/actions.rs`), 0 survivors.
- Docs: `## Industrial blocks` table in `docs/studio.md` in the style of the Water table (`:546-567`), the group list at
  `:52`, a Faults paragraph (named modes, the index on the wire, `<id>.fault`); `lines:` and `modes:` in
  `docs/model-format.md`; `gauss` where the function list is; rows in `docs/verification.md` beside `:132,:197,:366`.
  State plainly: jitter is repeatable, not statistical; `gauss` is a 12-term Irwin-Hall approximation, bounded at 6
  sigma, reproducible across platforms; the belt moves discrete items and an item leaves up to one step late.

## 7. Studio UX

### 7.1 Plot tag filter

```
Tags (212) v
| [ Filter tags...        ]  14 of 212 |
| [Select shown] [Clear] [x] Picked only |
| [x] gen1.p_mw                          |
| [ ] gen1.q_mvar                        |
```

- A filter input (`aria-label="Filter plot tags"`), case-insensitive; space-separated words must all match, so
  `bus 7 v` finds `bus7.v_pu` (orchestrator's call: no regex). A "n of m" count (`aria-live="polite"`).
- **Select shown** checks every match; **Clear** unchecks all; **Picked only** lists just checked tags. Checked tags
  survive filter changes. The list box grows from 90 px to about 200 px (`theme.css:151,167-169`).
- Select shown plots at most 24 tags per chart, with a one-line notice (orchestrator's call; one constant).
- Both drawers share the picker (`LivePanel.tsx:136`, `RunPanel.tsx:70`), so one change in `PlotChart.tsx:59-77`
  covers both. Selection is not persisted, as today (`PlotChart.tsx:57`; orchestrator's call).
- Rename the plot picker `PlotTagPicker`: `src/TagPicker.tsx` is the unrelated ladder tag combobox (orchestrator's call).
- Keyboard: filter input is first in the open picker; real buttons; Escape clears the filter, then closes.
- Tests: vitest for `matches(tag, query)`, Select shown / Clear / Picked only, the cap, selection surviving a filter
  change. Playwright `plot-filter.spec.ts` on a large bundled model: type `bus`, count drops, Select shown, series
  count matches. `e2e/simulate.spec.ts:14-15` and `e2e/views.mjs:82` should not need edits (they click `Tags (` and a
  checkbox by name); the builder confirms.

### 7.2 Finding the ladder editor

```
header: [Diagram v] ... [Validate] [Simulate] [Ladder] [Run live] ...
node:   | plc1          plc |
        | [ladder]          |        menu: Edit parameters / Edit ladder / ...
```

- Header button **Ladder**, shown only if a `plc` with a string `program` exists (the inspector's condition,
  `Inspector.tsx:132-139`). One plc opens it directly; several open a menu in the `ArrangeMenu` style
  (`ArrangeMenu.tsx:16-50`). Placed after Simulate (orchestrator's call). During a run it opens read-only like
  "View ladder" (`LivePanel.tsx:96-106`, `LadderDialog.tsx:36-40`).
- A small `<button aria-label="Edit ladder plc1" class="nodrag">` on every plc node, plus the menu item in 7.3.
- The inspector's "Edit ladder" and live "View ladder" stay as they are, so `e2e/helpers.ts:99-105` and
  `e2e/ladder.spec.ts:12,38,125` keep working.
- Tab budget (settled, orchestrator's call): stays at 14 presses (`MAX`, `e2e/a11y.spec.ts:49`); not raised. The
  existing keyboard test uses a diagram with a LabJack block and no plc (`a11y.spec.ts:69-86`), so the Ladder button is
  absent there and its observed worst case of 11 is unchanged. The button is a plc-only extra stop after Simulate, so a
  plc diagram's worst case is 11 + 1 = 12, inside 14. Reason: the budget is a regression guard, and the arithmetic shows
  the new stop fits without moving it. A new test in the same spec opens a plc diagram and asserts that the seven
  controls plus Ladder are each reached within 14; if it ever is not, the button moves after Run live rather than
  the bound moving.
- Components: `App.tsx:64-149`, `BlockNode.tsx`, `Canvas.tsx`, `LadderDialog.tsx` (opened from a callback).
- Tests: vitest `App.test.ts` (button absent without plc, present with one, opens dialog), `ui.test.ts` (node
  button); Playwright `ladder.spec.ts` new cases: open from header, node button, context menu.

### 7.3 Right-click menu on a block

```
| Edit parameters |
| Edit ladder     |  only on plc
| Duplicate       |
| Copy id         |
|-----------------|
| Delete      Del |
```

- Right-click selects the block (unless it is already in the selection) and opens the menu at the pointer.
  **Edit parameters** = double-click (7.4). **Edit ladder** opens the dialog. **Duplicate** adds a same-type,
  same-params block with a fresh id, offset one grid step, no wires. **Copy id** copies the id. **Delete** removes the
  selected block(s) and wires through `edit(removeOps(nodes, edges))` (`Canvas.tsx:126-131`).
- With several selected and the clicked block among them, Delete and Duplicate act on all; the rest are hidden.
- The item list is mine (orchestrator's call): you asked for "delete and some other options". Disable, rename, copy
  and paste are left out (no existing op for them). Backspace/Delete is unchanged (`Canvas.tsx:23,114`).
- Closes on Escape, outside click, pane click, scroll.
- Live-run gating (settled, orchestrator's call): the menu does not add a rule the canvas lacks. I read the code: `edit()`
  has no run check (`store.ts:284-287`) and `Canvas.tsx` passes `deleteKeyCode` and the drag, connect and add handlers
  unconditionally (`:114-141`), so in a run the Delete key and drags already edit the saved diagram (the run uses the
  model compiled at start, so the run is unaffected until restart). So during a run: Edit parameters, Edit ladder
  (opens read-only, as "View ladder" does, `LivePanel.tsx:96-106`) and Copy id stay enabled, and Delete and Duplicate
  stay enabled and act exactly as the Delete key does. Reason: a menu that is stricter than the keyboard is a
  surprise, and gating edits during a run would be a separate behaviour change for the whole canvas. Edit parameters
  during a run behaves as 7.4 says (selects, shows "Stop the run to edit parameters."). The builder re-confirms that
  `edit()` is still ungated at implementation time; if a run gate has been added by then, the menu follows it.
- Keyboard and a11y: the `ArrangeMenu` pattern (`aria-haspopup`, `role=menu`, `role=menuitem`). Open with the ContextMenu
  key or Shift+F10 on a focused node; focus the first item; Arrow keys, Home/End, Enter/Space, Escape returns focus
  to the node. Rendered inside the canvas wrapper, clamped to the viewport.
- Components: new `BlockMenu.tsx`; `Canvas.tsx` gets `onNodeContextMenu` and pane handlers to close it.
- Tests: vitest `BlockMenu.test.tsx` (items per type, selection rule, arrow roving, Escape focus, Duplicate id and no
  wires, Delete issues the same ops as the key); Playwright `block-menu.spec.ts` (right-click, Delete removes block
  and wires; Shift+F10 then ArrowDown/Enter), a menu-open view in `e2e/views.mjs` for axe. `e2e/editor.spec.ts:64`
  stays green.

### 7.4 Double-click: go to the parameters

```
double-click inverter3 -> inspector shows inverter3, Parameters scrolled
into view, first field focused:   Parameters  [ filter parameters... ]
```

- Double-click selects just that block, shows the Inspector, scrolls its **Parameters** table into view and focuses
  the first field. `zoomOnDoubleClick={false}` so the canvas does not also zoom (no handler exists today,
  `Canvas.tsx:107-145`).
- If Tutor or Lessons covers the inspector (`App.tsx:185`: tutor, lessons, run, inspector), double-click closes it
  (orchestrator's call; reopenable from the header). During a live run the right panel is `LivePanel`, which has no
  parameters, so it only selects and shows "Stop the run to edit parameters." (orchestrator's call).
- About "the long list of parameters for the whole diagram": **no such list exists** (user's answer 3: none is built). With nothing selected the
  inspector shows counts, a read-only model table and published tags (`Inspector.tsx:145-173`); with a block selected
  it shows only that block's params (`Inspector.tsx:86-143`). I read the request as "land on the right parameters fast
  however long the table is": scroll plus focus, and a **Filter parameters** box shown only when a block has more
  than 8 params (orchestrator's call: a box on a 3-row table is noise, and 8 rows is about where the 300 px inspector
  starts to scroll, unverified). The sensor's 11 params show it, and its read-only "Fault tag" row (5.5) is part of
  the table the filter searches. The user confirmed this reading (answer 3): double-click goes to that block's parameters, with the filter, and no
  all-blocks list view is added.
- Double-click on a `plc` goes to parameters like any block; the ladder is one button away.
- Keyboard: Enter on a focused node does the same; so does "Edit parameters". The inspector remounts per selected
  block (`Inspector.tsx:172`), so focus-on-mount runs once; an "edit request" counter in `App.tsx` re-focuses on a
  repeat double-click. Announce "Editing inverter3" via `aria-live`. A plain click never steals focus.
- Components: `Canvas.tsx`, `App.tsx`, `Inspector.tsx` (ref, `scrollIntoView`, filter), `theme.css`.
- Tests: vitest `Inspector.test.tsx` (focus lands on first param; filter hides/shows rows; commit on blur/Enter via
  `paramOp` unchanged, `Inspector.tsx:10-50`); Playwright `double-click.spec.ts` (field focused and visible in a long
  table, zoom unchanged, Lessons open then inspector shows, live run shows status). `e2e/inspector.spec.ts:34-61`
  (every param labelled by name) must stay green, so an empty filter removes nothing.

## 8. Cross-cutting

### 8.1 Order of work

(0) Engine, in this order, each with its tests: `gauss` in `FUNCS`; `modes:` on `InputDef` and `TagInfo`; `lines:` and
`src/model/line.rs`. (1) Registry, group and the three blocks with tests and docs (needs 0). (2) Studio colour, palette
order, fault-tag row, mode `<select>` and node badge (needs 1). (3) Plot filter, independent. (4) Context menu and
double-click together (shared "edit parameters" action). (5) Ladder entry (needs 4 for the menu item). Slices 0-2 and 3
touch disjoint files and can run in parallel. Separate stacked PRs, one commit each. The engine slice must land with
the pinned bytes test of section 6.4 green before anything depends on it.

### 8.2 Accessibility and budgets

Axe runs on every `views.mjs` view in both themes with only `heading-order` disabled (`e2e/a11y.spec.ts:26-45`). Add
views for the plot picker with a filter typed, the block menu open, a plc node, and the live panel with a mode
`<select>`. No rules get disabled. The Tab budget stays 14 (section 7.2).

### 8.3 Risks

- The `gauss` sample index depends on a float clock; the `1e-3` guard and its 10^6-step test (4.2) are the check. If the
  measured drift is worse, the fallback is a `toward` counter that adds exactly 1 per step, which is exact for any
  count below 2^53.
- `lines:` is a new state kind in the step; the differential test (6.1) against an oracle and the unchanged-bytes test
  (6.4) are the guards. It reads `coord` after the commits, so a `coord` that is an `ode` state is advanced by RK4 and one
  that is a `toward` state is advanced by the commit just before; both are covered.
- The `is_signal()` catch-all (`mod.rs:1134-1162`) must not claim the new types first.
- Declaring input tags in every compile mode (5.5) changes `tags` output only for diagrams that use the new blocks;
  the unchanged-bytes test covers every existing one.
- The fault tags' reach over Modbus and DNP3 depends on how those front ends list input tags: unverified (6.4).

## 9. Open questions for you

None. The four answers settle the earlier questions: parameters list (answer 3), fault encoding (answer 4), belt model
(answer 1) and noise (answer 2). The context menu contents are the orchestrator's call in 7.3 (Edit parameters, Edit
ladder, Duplicate, Copy id, Delete); say if you want Disable, Rename or Copy and paste added.
