# Model format

A model is a YAML file. The smallest useful one:

```yaml
version: 1
dt: 0.05
inputs:
  uppervalve.open: {type: analog, bool: true, default: 0}
states:
  lock.height:
    toward: {target: "uppervalve.open ? 15 : 5", rate: 0.5}   # fill to 15 while the upper valve is open
    init: 5
outputs:
  lock.height: {type: analog}
```

Full examples: `data/models/waterway.yaml` and `data/models/pump-station.yaml` in the repository. Models can also be drawn as block diagrams in
[Studio](studio.md).

## What a model can hold

- **States**: integrated with RK4 (`ode:`) or a rate-limited approach (`toward:`); `min`/`max` clamps.
- **Bodies**: 1-D movers with gate `barriers` and end `bounce` (the waterway boat).
- **Water blocks**: tank, valve, gates, weir, turbine, pump, chlorine dosing and vessel on a fluid port kind, as in `data/models/lock-and-dam.yaml`. The default
  coefficients are cited in [Water coefficients](water-coefficients.md). Models run on a release before v2026.12.1 publish different spillway and weir flows. Up to v2026.12.22 a spillway gate also has another flow at low water, where it now runs free over the sill (see the [changelog](https://github.com/adamsrnmsu/ferrofire/blob/main/CHANGELOG.md)).
- **Expressions**: `+ - * / % ^`, comparisons (1/0), `&& ||`, `c ? a : b`, `if()`, and the functions `min max abs sqrt exp ln pow clamp sign step floor sin cos gauss`. `gauss(seed, n)` is an approximately standard normal number (sum of 12 uniforms minus 6, so never beyond 6 sigma), a pure function of the floored integers `seed` and `n`: the same pair gives the same bits on every platform.
- **Power**: AC Newton-Raphson and DC power flow, ported from PYPOWER 5.1.19 (see [verification](verification.md)).
- **Power cases**: a PYPOWER `.py` (literal subset), a MATPOWER `.m`, or `inline:` in the model. A `NaN` or infinite value in a
  column that ferrofire reads is refused with its row and column; for no limit, write a large number such as `9999`.
- **Coupling**: `power.drive` sets loads from process values, for example a pump flow sets a bus load in MW.
- **Tags**: the waterway tags and the full PYPOWER/pybennu tag vocabulary (`bus-N.voltage`, `branch-1_F-T.active`, ...).
- **Branch flow tags**: each branch also serves six read-only tags from the last good power flow, as the pybennu PyPower provider does with the branch-flow fix (a fork branch, `fix/pypower-branch-flows`, not in upstream bennu): `source_mw`, `source_mvar`, `target_mw`, `target_mvar` (MW and Mvar at each end, as PYPOWER PF, QF, PT and QT: positive is into the branch), `current_from` and `current` (amps at the from end and at the to end). Current is |S| / (sqrt(3) * V), with S in MVA and V in kV (bus voltage in pu times the bus base kV). A branch that is out of service reads 0 on all six. A current reads 0 when the bus base kV is 0. After a failed solve the last good values stay, and before a first good solve they read 0. A write to one of these tags is ignored.
- **HELICS**: a `helics:` section makes `ferrofire run` a HELICS federate; see [HELICS](helics.md).
- **Hardware**: a `hardware:` list; see below.

## Named values (`modes:`)

An analog input can name its values: `f: {type: analog, modes: [ok, stuck, fail_high]}`. The wire value is the index of the name (`ok` is 0), so Modbus and DNP3 carry a plain number. The tag's range is fixed at `0` to `len-1` (`min`/`max` may be left out; if given they must match), a write outside it or a NaN is refused, and a fractional write such as 1.4 is accepted as written (expressions that read the tag should round it, `floor(f + 0.5)`). Rules: 2 to 16 names, each `[a-z][a-z0-9_]*`, no duplicates, analog inputs only, and a `default:` must be a whole index in range (a missing one is 0). `tags` lists the names under `modes`. Models without `modes:` are unchanged.

## Transport lines (`lines:`)

A `lines:` section moves discrete items along a line, for a belt, a pipe of parcels or any queue where an item must wait out a travel distance. A line watches a state that never decreases, its `coord` (the distance moved; usually an `ode` that integrates a speed), and puts an item on at each rising edge of its `put` expression through 0.5. An item leaves once `coord` has moved `length` since it went on. A stop therefore keeps every item in place, a speed ramp moves them by the integral of speed, and nothing is resampled.

```yaml
lines:
  b1.q:
    coord: b1.travel   # a state; a fall or a NaN is held at the largest value seen, so an item never un-exits
    length: 12         # distance to travel, > 0
    put: "feed"        # an item goes on at each rising edge through 0.5
    capacity: 64       # most items at once, 1 to 4096, default 64; the ring is allocated once at load
    pitch: 0.1875      # least distance between consecutive items, default length / capacity
    window: 0.1875     # photo-eye window at the exit end, default pitch
```

Each line publishes seven slots that expressions can read: `<line>.in` (items put on), `.out` (items that left), `.on` (items on the line), `.eye` (1 while an item is within `window` of the exit end), `.exit` (1 on a step in which an item left), `.blocked` (1 on a step in which a put was refused: the line was full or the item was closer than `pitch` to the one before) and `.rejected` (refusals so far). They are not tags until an output republishes them; `ferrofire explain MODEL.YAML q.eye` describes any of them (its `coord`, `length`, `put` and what it depends on). A `coord` that falls (a state with a `reset`, or a `toward` state that drops) holds the line at the largest value seen, so the line stays frozen until the coord climbs past its old maximum.

The line steps after the states have advanced, so the items and `coord` agree at the end of a step. An item leaves on the first step end at which `coord` has moved `length`, so it leaves up to one step late (an error of `speed * dt` of distance). A model without `lines:` is unchanged.

## Units and `explain`

Optional `units: m3/s` on an input, state or output is documentation only; `ferrofire explain MODEL.YAML TAG` prints it with the tag's kind (param, input, state, body, output, power tag), type, defining expression (`ode`, `toward`, `expr`, `drive`, or "AC power flow"), `default`/`init`, `min`/`max`, what it `depends on` and what it is `used by`. Offline, nothing is stepped; an unknown tag gets a "did you mean". Power tags get units from their field name (`MW`, `MVAr`, `pu`, `deg`, `kV`).

## Power options

`power:` takes `case`, `inline` or `feeder` (one of them), `islands: fail|deenergize|blackout`, `dc_fallback`, `drive`, `vmin`, `vmax` and `enforce_q_lims: true`.

`enforce_q_lims: true` behaves as PYPOWER's `ENFORCE_Q_LIMS = 1`:

- A generator whose reactive output leaves `[mvar_min, mvar_max]` is held at the limit. Its bus becomes PQ for that solve and the voltage deviates to suit. The flow is re-run until none violates.
- If the slack generator is held, the first PV bus becomes the slack and angles are shifted back to the original slack.
- If every PV and slack generator violates, the solve reports no solution (`bus-alert`).
- A system with several slacks cannot hold one (an error, as in PYPOWER).
- Writing `generator-N_bus-M.mvar_max` changes the limit live.
- A new solve starts from the scheduled `.mw` of each generator. The `.mw` tag shows the solved value, so the balance that moved to another generator does not carry over.

The default is off, because SCEPTRE's PyPower simulator runs without it.

### Islands

`islands: blackout` is `deenergize`, and when no unit is left every bus reads dead. Every diagram uses it.

With `islands: deenergize`, every island with an in-service generator stays energized with its own reference, frequency and drifting phase
angle, and an open branch between two live islands reads a sync-check angle and slip; islands without a unit read 0 V. With `fail`, the
solve raises `bus-alert` (the behaviour of SCEPTRE's PyPower simulator).

A generator that is the local slack of an island shows the balance in `.mw`. When the island rejoins, the generator goes back to its scheduled `.mw`.

## Hardware in the loop

`hardware:` is a list of devices the model exchanges values with: Modbus TCP devices, and the SEL AMS on a serial port ([below](#sel-ams)). A LabJack T4 is an example of such a device; the [hardware in the loop](hil.md) page shows the wiring and the rest of the bridge.

Device keys:

| Key | Default | Meaning |
|---|---|---|
| `name` | required | Device name. Each point becomes the model symbol `name.point`. |
| `endpoint` | required | `host:port`; with `ams`, the path of the serial port |
| `unit_id` | 1 | Modbus unit id |
| `period_ms` | 20 | How often the device is polled |
| `timeout_ms` | 200 | A request not answered in time marks the device down |
| `watchdog` | false | Rewrite every output every 200 ms (never more than 250 ms apart), for a device with its own watchdog |
| `reconnect_on_stop` | true | At a stop, if the connection is already lost, connect once (within `timeout_ms`) to write the `safe` values. `false` skips them when the link is down. |
| `points` | none | The Modbus points, keyed by name. An entry has exactly one of `points` and `ams`. |
| `ams` | none | Makes the entry a [SEL AMS](#sel-ams) |

Point keys:

| Key | Default | Meaning |
|---|---|---|
| `address` | required | Register or coil address |
| `table` | `holding` | `holding`, `input`, `coil` or `discrete` |
| `type` | `u16` (`bit` on a coil or discrete input) | `bit`, `u16`, `i16`, `u32`, `i32` or `f32` |
| `order` | `big` | Which word of a 32-bit type comes first, `big` or `little`. `big` is the high word first, as a LabJack sends it. |
| `dir` | `in` | `in`: device to model. `out`: model to device. |
| `initial` | 0 | An `in` point's value before the first answered poll |
| `safe` | 0 | An `out` point's value on a clean stop and on disarm |
| `min`, `max` | none | An `out` point is held to this range before it is written. One side can be left out. `min` above `max` is an error. The first time a value is held, a warning names the point. |
| `expr` | none | For an `out` point, the expression to write |

`device.ok` (1 while the last poll was answered) and `device.age_ms` are model symbols too, so an expression or an output can use them.

An I/O thread per device does the Modbus. A step only reads the latest inputs and hands over the latest outputs, so a silent or dead device never slows it. After `timeout_ms`, `ok` goes 0 and inputs hold; the thread reconnects after 1, 2, 4 ... 30 s and writes every output again. A NaN, infinite or out-of-range output value is not written: the last good one stays, and a warning names the point.

Devices are driven only by `ferrofire run` (add `--no-hardware` to leave them all alone). `check`, `explain` and tests never drive them. Until a device is enabled, inputs read `initial` and `ok` reads 0.

### SEL AMS

An entry with `ams:` drives the analog channels of a SEL Adaptive Multichannel Source (AMS) over a serial port. It was tested against a simulated AMS only. [The hardware in the loop page](hil.md#sel-ams) says what is not verified.

```yaml
hardware:
  - name: src
    endpoint: /dev/ttyUSB0
    ams:
      baud: 9600
      channels:
        1: {scale: 1000, max: 1.0, mag: "ia", ang: "ia_deg", freq: "60"}
```

The numbers above are placeholders, not a calibration.

| Key | Default | Meaning |
|---|---|---|
| `baud` | 9600 | Speed of the serial port (8 data bits, no parity, 1 stop bit) |
| `channels` | required | Keyed by channel number, 1 to 12 |
| `scale` | required | Raw counts per unit of `mag` |
| `max` | required | `mag` is held to `0..max`. `max` times `scale` must fit in 32 bits. |
| `mag` | required | Expression for the magnitude |
| `ang` | 0 | Expression for the angle in degrees. Any value is wrapped to 0 to 360. |
| `freq` | 60 | Expression for the frequency in Hz, rounded. A value outside 0 to 255 is not sent. |

Each channel makes the model symbols `name.ch1_mag`, `name.ch1_ang` and `name.ch1_freq` (for channel 1). `name.ok` is 1 while the port is open and the setup is written. It does not show that an AMS listens. `name.age_ms` is the time since the last bytes from the AMS.

`watchdog: true` and a `unit_id` other than 1 are refused. `period_ms` is how often changed values are looked for. `timeout_ms` is the timeout of the port. `reconnect_on_stop` works as for Modbus. Two `ams` entries with the same `endpoint` string are refused. Two different names for one port are not detected at load.

## Feeder models

`power: {feeder: PATH}` runs an unbalanced distribution feeder exported by `tools/dss-export` (OpenDSS, used at authoring time only) in pybennu's OpenDSS tag names. It is exclusive with `case` and `inline`, and none of `islands`, `dc_fallback`, `enforce_q_lims`, `ramp` or `tags` applies. A block diagram does the same with the [`feeder` block](studio.md#feeder-block).

`power.vmin` and `power.vmax` set the voltage limits in per unit for the feeder report in Studio. Each key is optional. The defaults are ANSI C84.1 Range A: `vmin` 0.95 and `vmax` 1.05. Both must be finite after the defaults fill in, and `0 < vmin < vmax`. A balanced case refuses both keys, because it uses the VMIN and VMAX of each bus.

`data/models/ieee8500.yaml` is the IEEE 8500 feeder: dt 50 ms, slices every step, and the full set of 367,942 tags (pybennu's 367,792 numeric fields, 129 switch `active_p*` tags and 21 `auto` tags) spread over 2 s. `ferrofire bundle` carries the feeder file like a case file. The 8500 data is fetched by `qa/bench/ieee8500/fetch.sh` and never committed. To run the 8500 gate and its report, see [Development](development.md#the-ieee-8500-gate).

### Regulator and capacitor controls

A feeder file can have two optional sections, `reg_controls` and `cap_controls`. `tools/dss-export` writes them from the OpenDSS RegControl and CapControl elements. The controls run in time mode on the model clock, as OpenDSS does with `controlmode=time`.

- A file without these sections has no controls. Its taps and capacitors move only on a write.
- Each control adds a binary tag, `transformer_<name>.auto` or `shunt_<name>.auto`. It starts at 1.
- A write to the tap or to the capacitor `active` tag sets `auto` to 0 and applies the value. Any write does this, also a write of the present value.
- A write of 1 to `auto` in manual gives control back. The delay starts again. In auto, a write of 1 changes nothing, so a master can write it on every poll.
- The dead time of a capacitor starts when it opens. A write of 0 to a capacitor that is open does not start it again.
- A control on a dead section holds its position and drops its timers.

A regulator steps one tap after `delay`, then one tap each `tapdelay`, while the voltage is outside `vreg` plus or minus half of `band`. As in OpenDSS, a step that already waits on `tapdelay` is not cancelled when the voltage comes back into the band. It moves the tap only if the voltage is out of the band again at that time. A tap at its limit starts no timer, but a timer that runs stays, so a reversal can act at the next `tapdelay`.

A capacitor switches on the kvar settings, with the optional voltage override, after `delay` or `delayoff`. A close that starts inside `deadtime` waits for the rest of the dead time and then `delay`.

A step where a timer is due first solves the writes of that step, from a protocol or from `power.drive`. The control reads that solution, so a load change or an open switch in the same step can still drop the timer. Then the due controls act and the step is solved again, as in OpenDSS.

A feeder with controls is solved to a tolerance of 1e-7, not 1e-4, with at most 100 iterations in one solve, not 30. A control compares a voltage with a band edge, so a voltage that is closer to the edge than the solver error can cross it at a different time than in OpenDSS. In an earlier trial, four IEEE 8500 schedules with large load steps every few seconds were run. Those schedules are not in the repository. At 1e-5 and 20 iterations, two of them ended two tap positions from OpenDSS. At 1e-7 and 200 iterations, all four matched. The tolerance and the limit changed together. The six IEEE 8500 schedules in the tests also match at 1e-5 with 100 iterations. At 1e-5 with 20 iterations, four of the six stop on a step that does not converge. A feeder without controls keeps 1e-4 and 30. These trials are from before the solver mixed its last iterations (below).

Each iteration of the solve mixes the results of the last three (Anderson acceleration). The solution and the tolerance are the same as without it, but the solve gets there sooner: the most iterations in one solve of the IEEE 8500 with controls went from 50 to 15.

The higher limit costs time, so `ferrofire bench` allows a feeder with controls a p99 step time of 30% of dt, not 25% (see [Tools](tools.md#check-bench-and-explain-knowing-ahead-of-time)).

Not modelled: line-drop compensation, remote regulated buses, reverse power, inverse time, `vlimit`, delta regulator windings, and capacitor control types other than `kvar`. The exporter prints a warning for each. The IEEE 13 and 123 regulators use line-drop compensation, so `make ieee13-export` and `make ieee123-export` write no controls. The IEEE 8500 export has 12 regulator controls and 9 capacitor controls.

## Health tags

`ferrofire run` serves and publishes four health tags after the model's own. They are readable (`READ` only). A model that names a `ferrofire.*` tag is refused unless you pass `--no-health-tags`.

| Tag | Meaning |
|---|---|
| `ferrofire.overruns` | Ticks that took longer than `dt` |
| `ferrofire.lag_ms` | How far behind its due time the last tick ended |
| `ferrofire.worst_tick_ms` | The slowest tick so far |
| `ferrofire.converged` | Whether the last solve converged |

`--no-health-tags` leaves the four out, so the tag set is the model's alone. It does not silence the operator log: for a late tick the engine still prints `Warn: tick took X ms (dt D ms); N late ticks, lag L ms`, at most once per 10 s, because that line is a log line and not a tag.
