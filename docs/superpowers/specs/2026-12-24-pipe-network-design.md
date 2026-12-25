# Pressurized pipe networks

Bead: `ferrofire-nlv`. The water blocks today are open-channel: each link has its own flow formula over the heads at its
two ends. This adds junctions with demand and Hazen-Williams pipes, where the heads are unknowns solved together.

## Goals

1. `junction` and `pipe` blocks in group `water`, next to `tank` and `reservoir`, with loops.
2. A steady solve of the network at each step. Tank levels stay states.
3. `pump` (same curve) and `valve` (same `cv`) work on a junction.
4. A template `water-network`, our own small example.

Diagrams with no `junction` and no `pipe` lower byte for byte and run bit for bit as today.

## Non-goals

- A Net1 template and an `.inp` importer.
- Minor losses, Darcy-Weisbach, PRV, PSV and FCV valves, emitters, pressure-driven demand.
- Water quality in the network (chlorine, age). Water hammer and any pipe storage.
- A tank minimum level or a volume curve. Time patterns (use `lookup1d`) and rule-based controls (use signal blocks).

## Decisions

1. **Global gradient algorithm** (Todini and Pilati), the EPANET method. The node matrix is a symmetric Laplacian over
   the junctions and the tank and reservoir heads are fixed. It takes loops with no loop bookkeeping.
2. **Reuse `crate::power::lu`** (`Csc`). Its API has no power names. The file does not move. The matrix pattern
   repeats, so the cached order is computed once. `lu_solve_csc` calls a matrix singular when a pivot is at most 1e-13
   of its largest entry, and a long thin pipe beside short wide ones can reach that. Add `lu_solve_csc_exact` (a zero
   pivot only, like `lu_solve_exact`) and use it. The matrix is positive definite, because every junction in it has a
   path to a fixed head.
3. **SI units**: m, m3/s, diameter in m, as the other water blocks. Head loss in a pipe is `h = r q |q|^0.852` with
   `r = 10.667 L / (C^1.852 D^4.871)`. The 10.667 is the US form `4.727 L / (C^1.852 D^4.871)` (ft, cfs) converted.
   The 4.727 is from memory of the EPANET 2.2 manual and is unverified. The docs must say so.
4. **A pipe is always solved. A `pump` or `valve` is solved only when one of its ends is a junction.** Between two tanks
   or reservoirs they keep their present formula, so old diagrams do not change.
5. **`weir`, `spillway_gate`, `turbine` and `miter_gate` cannot touch a junction.** They may still sit on a tank or a
   reservoir that also has pipes (an overflow weir).
6. **Solve once per step, at the end, after the states move.** Published heads and flows then match the published levels.
   Flows are held over the next step, so tanks are explicit Euler, as in EPANET. `substeps` does not change this.
7. **No stability check for pipe-fed tanks.** A head loss law steepens as flow grows, so a step that is too long makes a
   flicker about the equilibrium and no blow-up. The flicker can be large on a short wide pipe with a small tank: its
   size is about `(dt / (2 A r^0.54))^2.17`, which is 0.7 m for L 10 m, D 0.5 m, C 130, A 1 m2, `dt` 1 s. If it
   reaches the full bound, the tank spills. The empty bound is decision 8. The docs say this and say: shorten `dt`.
8. **An empty tank gives no water; a full tank spills**, as today. A tank gives its pipes only what it holds: the net
   flow out of it through pipes is at most `level * area / dt`, so a step cannot create water. Every solve starts with
   all check valves and tank outlets open. When it has converged, the worst link that breaks a rule (a pump with
   `q < -1e-6`, or an outflow from a tank whose net outflow is more than 1e-6 above that limit) is closed and the network
   is solved again, until none does. A link only closes within one solve, so it cannot flip back and forth, and nothing
   is stale after a tank refills. A tank that holds less than one step closes its outlet instead of giving part of it, so
   a tank with no supply can keep less than one step of water. The `inflow` input counts after it is in the tank.
9. **A closed link is left out of the matrix** and publishes flow 0. Closed means: a pump with `n = 0`, a valve with
   `position <= 1e-6`, or a link closed by decision 8. A very large resistance instead was tried in a Python model of
   the iteration and did not converge behind a closed link with a demand (rounding at heads near -1e6 m).
10. **Demand-driven where there is water.** A junction with an open path to a tank or reservoir always gets its demand,
    and negative pressure is published as it is. A junction with no open path (found by a walk from the fixed heads,
    before each solve) is dry: `head = elev`, `pressure = 0`, the flow of its links is 0 and its demand is not met.
11. **The solver is engine state, not expressions.** It lives in `src/model/water.rs` (so mutation testing reaches it)
    and writes slots, the way the power block does.

## Format

| Block | Ports | Params | Behaviour |
|---|---|---|---|
| `junction` | fluid `w`; in `demand` (optional, m3/s); out `head`, `pressure` (m) | `elev` (0, m), `demand` (0, m3/s) | the input replaces the param; a negative demand is an inflow; `pressure = head - elev` |
| `pipe` | fluid `a`, `b`; out `flow` (m3/s, positive from `a` to `b`) | `length`, `diameter` (m), `c` (all required) | Hazen-Williams |

Params are literal numbers. A wire joins a node (`tank`, `reservoir`, `junction`) and a link, as today.

On a junction:

- `pump`: `h(a) - h(b) = k q |q| - shutoff_head * n^2`, `n = max(speed, 0)`, `k` as today. It is closed when `n` is 0.
  The check valve is decision 8. `p_mw`, `running` and `status` keep their formulas.
- `valve`: `h(a) - h(b) = q |q| / (cv * position)^2`, closed when `position <= 1e-6`. `position` moves as today.

Engine:

- `Doc` gets `water: Option<water::Def>` (`#[serde(skip)]`, version 2 only): nodes (junction with its demand expression,
  or fixed with its head symbol and, for a tank, its level symbol) and solved links.
- `Model` declares `<junction>.head` and `<solved link>.flow` as symbols. Outputs of those names republish them.
- One helper, `settle()`, is `eval`, then the water solve and a second `eval` when `water` is some. It replaces the
  `eval` on load (before `seed`, inside `seed`, and after `power_update`), at the end of `step` and after a write. So
  seeded states and `power.drive` read solved heads and flows. A signal that reads a head and drives a pump or demand
  acts in the next solve. `adopt` solves too.
- A solved link takes no part in `check_stability`.

Iteration: each solve starts from the flows in the `flow` symbols (0 at load), so the solver holds no state: `adopt`
only solves again. Where `dh/dq` would be below `1e-2 s/m2`, use the straight line from zero to that point (flow
continuous, conductance at most 200). Done when `sum |dq| <= 1e-6 * sum |q| + 1e-6`. Limit 100 iterations in each pass.
Tighter limits (1e-9) failed on rounding noise in the Python model; with these, its cases converged in under 30
iterations, two fixed heads and pump curves included. It is a model of the method, not of the Rust code.

## Errors

Same shape as today, `block <id>: ...`:

- `pipe`: `length`, `diameter` or `c` missing or not greater than 0.
- A terminal not wired, or `a` and `b` on the same node (the present checks).
- `junction`: no solved link; no path through links to a `tank` or `reservoir`.
- A `weir`, `spillway_gate`, `turbine` or `miter_gate` wired to a junction.
- `dosing` in a diagram that has a pipe or junction.
- No convergence on load: `water network: no solution after 100 iterations`. At run time the last good values stay and
  one warning is logged.

## Tests

New `tests/pipes.rs` (in one `tests/it_*` group); unit tests in `src/model/water.rs`.

- **Series**: reservoir, two pipes through a junction with no demand, reservoir.
  `q = (dH / (r1 + r2))^(1/1.852)`, junction head `H1 - r1 q^1.852`. Relative tolerance 1e-8.
- **Parallel**: a junction with demand `D` fed by two pipes from one reservoir. `q1 / q2 = (r2 / r1)^(1/1.852)`,
  `q1 + q2 = D`.
- **Two loops**: at least six junctions and seven pipes. Continuity at each junction and the head loss sum round each
  loop are below 1e-8. No reference file is needed.
- **Tank**: it fills from a reservoir; ten steps match an explicit Euler loop written in the test; it settles at the
  reservoir head. An empty tank gives no water, and gives it again after a refill. A tank run dry with a smaller
  supply never delivers more than it took in.
- **Live**: a written demand changes heads and flows.
- **Dry and dead ends**: a junction behind a closed link reads pressure 0 and flow 0; a junction with six or more dead
  end pipes and no demand converges at 1000 m of head.
- **Pump**: reservoir, pump, junction, pipe, tank. The operating point satisfies curve and pipe together. Speed 0 and a
  head above shutoff give flow 0, and the pump runs again in the next solve after the head drops.
- **Valve**: closed gives 0; open matches `q = cv * position * sqrt(dh)`.
- **Unchanged**: a pump and a valve between tanks lower to the same text.
- **Errors**: one case for each line above.
- **Template**: it loads and steps; junction residuals hold; the tank level moves.

## Stages

1. Solver, engine hook, `junction` and `pipe` with `reservoir` and `tank`. A `pump` or `valve` on a junction is an error.
2. `pump` and `valve` on a junction.
3. `water-network` template and its docs.

## Risks

- A tank on a very short, wide pipe can flicker at a long `dt` (decision 7).
- Closing one link per pass and never reopening it in the same solve can leave a pump closed that another closure
  would have opened. The next solve starts open again.
- Rounding noise in a zero-flow link is about `200 * head * 2e-16`. Many thousands of dead ends at high elevation
  could reach the limit.
- The sparse order search uses an `n x n` bit matrix. It is fine for thousands of junctions, not for millions.
