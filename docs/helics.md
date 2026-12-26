# `ferrofire run` as a HELICS federate

A model with a `helics:` section makes `ferrofire run` join a [HELICS](https://helics.org) federation as a value federate. The
engine itself is the federate: one engine tick is one slice of a granted time step, and `ferrofire run` blocks in
`helicsFederateRequestTime` between steps, so a federation can run faster than real time and deterministically. The REP socket and
datagram publishing keep working beside it (one engine feeds both worlds).

This is not what bennu's pybennu HELICS provider does: that provider is a separate process that bridges HELICS to a *provider's*
REP socket (`qa/bench/physics` runs it in front of the field device). Here ferrofire's own model is the federate. With `config:` (see
"Endpoints and filters") the model is a combination federate that also receives messages; iterative time is not supported (see
"Not yet").

## The `helics:` section

```yaml
version: 1
dt: 0.1
inputs:
  valve.open: {type: analog, default: 0, min: 0, max: 1}
states:
  tank.level: {ode: "0.5 * valve.open - 0.2 * sqrt(max(tank.level, 0))", init: 2.5, min: 0, max: 10}
outputs:
  tank.level: {type: analog}
  tank.high:  {type: binary, expr: "tank.level > 3"}
helics:
  name: tank                    # federate name (default: the model file's name without .yaml)
  core: zmq                     # zmq (default), tcp, udp, ...: given to HELICS as the core type
  broker: tcp://127.0.0.1:23404 # given to HELICS as --broker_address (default: HELICS's own, localhost)
  period: 0.1                   # seconds of federate time per grant; default dt; must be a multiple of dt
  pace: lockstep                # lockstep (default): step as fast as grants arrive | wall: also hold to the wall clock
  library: /opt/helics/lib64/libhelics.so   # optional, see "libhelics"
  subscribe:                    # a peer's publication key -> a model input (or writable power tag)
    - {key: ctl/valve, tag: valve.open}
  publish:                      # a model tag -> a global publication key
    - {tag: tank.level, key: tank/level}
    - {tag: tank.high,  key: tank/high}
```

- A subscription is judged like a REP write: its tag's type and `min`/`max` apply, and an out-of-range value is dropped with one
  `Warn:` line per subscription. Only updated values are written.
- Analog tags travel as HELICS `double`, binary tags as `boolean`.
- Tags that do not exist, subscription targets that are not writable, and a `period` that is not a multiple of `dt` are errors when
  the model loads (`ferrofire check` does not look at the section). `period` larger than `dt` runs several model steps per grant.
- `ferrofire run` flags override the section: `--helics-broker ADDR`, `--helics-name NAME`, `--helics-lib PATH`. They need the
  section (it holds the subscriptions and publications).

## Time

Federates are created uninterruptible with `period` as their time period, so a grant is exactly the time asked for. In each
grant `ferrofire run`:

1. reads the subscriptions that changed and queues them as writes (after any REP writes, so HELICS wins on the same tick),
2. publishes the state of the model at this instant,
3. steps the model `period / dt` times (the first step applies the writes),
4. asks for the next grant and blocks until every federate is ready.

HELICS delivers a value at the receiver's next grant, so there is one grant of latency each way: the level a controller reads at
`t` is the state published at `t - period`, and its valve command acts on the step after it arrives. `qa/bench/helics` asserts this.

`SIGINT`/`SIGTERM` end the run even while it waits for peers or a grant. HELICS does not tell a federate that its peers have left
(it free-runs once it is alone), so a federate run ends on a signal, or on the federation closing down. If a signal interrupts a
blocked HELICS call, the process leaves with `_exit` (libhelics cannot shut that state down), after everything ferrofire owns is
stopped.

## libhelics

libhelics is loaded with `dlopen` when a run starts; ferrofire does not link it, so builds and models without `helics:` need
nothing. It is looked for in `helics: library:` / `--helics-lib`, then `$FERROFIRE_HELICS_LIB`, then the loader's search for
`libhelics.so.3` and `libhelics.so`. Any HELICS 3.x works (3.6.1 and 3.7.1 were run, together). Get one from:

- the release tarball `Helics-shared-<version>-Linux-<arch>.tar.gz` at <https://github.com/GMLC-TDC/HELICS/releases>
  (`lib64/libhelics.so`, with a libzmq beside it; needs only glibc), or
- the Python wheel (`pip download helics`, `helics/install/lib/libhelics.so`).

The `ff-rust` build image has the 3.7.1 tarball in `/opt/helics` (sha256 checked per architecture) and sets
`FERROFIRE_HELICS_LIB`, which is how `make test` runs `tests/helics.rs` (it is skipped, loudly, without the variable).

The code is feature `helics` (default on; `--no-default-features` removes it, and a model with a `helics:` section then fails to
load). The only `unsafe` is `src/helics/ffi.rs`, a thin layer behind the `Federate` trait; the grant loop is safe code tested with
a scripted fake federate.

## Worked example

`qa/bench/helics` (`make helics`, see [its README](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/bench/helics/README.md)): `helics_broker`, `ferrofire run example.yaml` as the
federate `tank`, and a Python federate `ctl` that runs a bang-bang controller on `tank/level`. It prints the values each side
exchanges and checks that the level followed the valve command, and that a `READ` over REP equals the value the controller
receives next.

## Field device

`ferrofire field-device` with a `<helics>` element is a HELICS combination federate too: the physics values it serves over Modbus,
DNP3 and the other protocols arrive as subscriptions, and what SCADA writes leaves as one message per grant, so a HELICS filter can
model the network between the control center and the field. The element is a map only; HELICS's own JSON holds everything HELICS
defines (field-device-spec.md, 3.1.1):

```xml
<helics>
  <config>rtu1.json</config>        <!-- relative to this XML file; must exist at load -->
  <pace>realtime</pace>             <!-- realtime (default) | latest -->
  <subscribe><analog><id>I0</id><name>tank.level</name><key>tank/level</key></analog></subscribe>
  <command><endpoint>out</endpoint><analog><id>O0</id><name>valve.open</name></analog></command>
</helics>
```

```json
{"name":"rtu1","coreType":"zmq","realtime":true,"rt_lag":0.2,"rt_lead":0.2,"period":0.1,"uninterruptible":true,
 "subscriptions":[{"key":"tank/level","type":"double"}],
 "endpoints":[{"name":"out","destinationTarget":"tank/cmd"}]}
```

- **The map.** A `<subscribe>` point is filled from the subscription `key` (analog = HELICS `double`, binary = `boolean`; only updated
  values are written, out-of-range ones are dropped and counted). A `<command>` lists the points whose queued writes leave through the
  endpoint, as the text `point:value,point:value` (the REP's format, no `WRITE=`); `point` is the physics tag's name, so name the
  command point after the tag it writes. `<format>json</format>` in a `<command>` writes its messages as a JSON list in place of
  the text, `[{"tag":"valve.open","value":0.5},{"tag":"pump.run","value":true}]`: the list OT-sim's I/O module sends to an
  updates endpoint, for a federate that reads that and not the text (`<format>text</format>`, the default, is the text above;
  any other word is a load error). A JSON number is the shortest that reads back as the same value, not six decimals, and a
  value JSON cannot hold (not finite) goes as `null`, which a receiver refuses. A key or endpoint the JSON lacks is a startup error naming it. The check runs after the federate has joined the broker (the federate is created from the JSON first), so start the broker first: with none running you wait about 20 s for "Unable to connect to broker" and never see the map error.
- **Pace.** `realtime` sets the HELICS realtime flag whatever the JSON says, so the device cannot run ahead of the wall clock and,
  being time-regulating, the physics cannot be granted past an RTU's next request (unless the physics is real time too). Make the physics real time
  as well, see "Real time on the physics". `rt_lag`, `rt_lead` come from the JSON; the shipped
  examples set both to 0.2 and ferrofire logs the effective values at start. The period is the JSON's `period`, else
  `cycle-time / 1000` seconds. There is no end time: the device runs until SIGINT/SIGTERM (which finalize the federate), a federate
  error, or the federation closing. A missed grant is not replayed: one send pass, and a warning at most every 10 s.
- **`latest`.** `<pace>latest</pace>` makes the device not hold the federation back: ferrofire sets the HELICS `event_triggered` flag
  (81), the device asks for `HELICS_TIME_MAXTIME` each time and is granted a time only when data reaches it, and the physics
  (still `lockstep`) runs several times faster than real time. The JSON then needs no `realtime`, `rt_*` or `period`. With neither
  `input_delay` nor `output_delay` in the JSON ferrofire sets `input_delay` 0.1 s itself; a device then sees physics values that
  much older, and commands reach the physics at its next grant. A config that sets both to 0 (JSON, or TOML found by its key names) is an error raised when the
  device's federate starts, not when the map is parsed: with no delay the physics and the device
  wait on each other and never start (spec, "Spike result"). `qa/bench/helics` (`make helics`, scenario
  `latest`) measures the speed against the physics federate. One federate and one JSON per device, so the broker count is
  unchanged. Smaller delays and other physics periods work too. The table gives the simulated seconds per wall second (one run
  each on a quiet host, two RTUs, HELICS 3.6.1, `zmq`). In all 20 runs every Modbus write reached the physics and came back in
  about 0.01 s:

  | physics period | default delay (0.1 s) | 0.05 s | 0.01 s | 0.001 s |
  |---|---|---|---|---|
  | 0.02 s | 32 | 35 | 16 | 16 |
  | 0.05 s | 91 | 61 | 38 | 38 |
  | 0.1 s | 123 | 76 | 76 | 75 |
  | 0.5 s | 376 | 380 | 378 | 377 |
  | 1 s | 754 | 754 | 718 | 745 |

  At a physics period of 0.1 s or less, a small delay costs up to 60 percent of the speed. Not tried: a delay above 0.1 s, other cores, and more
  than two RTUs.
- **Broker count.** `helics_broker -f N` counts every federate: the physics plus each device (`-f 3` for the bench's two RTUs).
- **One grant of latency each way.** A write on an RTU leaves at its next grant, the physics sees it at its next, and a subscriber
  sees the changed value at the grant after that: about 0.4 s on the bench (period 0.1, polling included).
- **The 2 s hold.** After the device sends a write it keeps the written value in its store for `ACK_HOLD` (2 s) so a stale
  subscription value does not flicker it back. A command a filter delays by more than 2 s therefore shows the new value, reverts,
  and shows it again when the delayed command lands. Use a delay under 2 s, or a separate read-back point.
- **Several devices from one JSON.** `--helics-name NAME` and `--helics-broker ADDR` (and `--helics-lib`) rewrite `name` and the
  broker address in a private copy of a JSON config (not TOML), so ten devices can share one template; filter `sourcetargets` must
  then use names that survive the rename (global names, or one JSON per device).
- **A stalled federate holds the others back.** HELICS does not tell peers that a federate left, and a stalled or killed RTU
  holds the physics. A clean stop finalizes the federate. ferrofire has no watchdog. See "Real time on the physics" and "A dead RTU".

### Real time on the physics

Do this when the devices run at `realtime` pace. Set these keys in the physics federate's JSON
(`qa/bench/helics/physics-rt.json`):

```json
"realtime":true,"rt_lag":0.5,"rt_lead":0.2
```

HELICS then grants the physics a time when it is `rt_lag` late, even if an RTU has not asked for one. HELICS 3.6.1 also accepts
the key `real_time`.

**RTUs that fall behind.** Without these keys a command can arrive about 10 s late, or never. It happened when real-time RTUs
fell behind the wall clock and HELICS forced their grants (`forced Granted Time` in the RTU log). The physics then got no new
grant, so it did not read the message and its clock stood still. The RTU had sent the command. Measured with all processes, only
the RTUs or only the physics stopped (SIGSTOP) for 2 to 4 s and the delay filter on rtu1 (HELICS 3.6.1, `zmq`, one host):

| physics JSON | RTU `rt_lag` | trials | read back over 12 s late | never |
|---|---|---|---|---|
| `physics.json` | 0.2 | 121 | 16 | 2 |
| `physics-rt.json` | 0.2 | 90 | 0 | 0 |

The slowest read back with `physics-rt.json` took 0.9 s after the processes ran again. A long `rt_lag` on the RTUs (30) also
stopped the loss with `physics.json` (90 trials), but it made the
`stall` and `kill` scenarios fail: the other RTU got no new values. `make helics` (scenario `behind`) checks this: it tells a late
command from a lost one.

**The cause is a bug in HELICS**, [issue 2924](https://github.com/GMLC-TDC/HELICS/issues/2924), not in ferrofire. A HELICS core that
holds a filter has a hidden federate for it. After forced grants, that federate and the broker can each wait for the other's old time. The broker
then holds the physics at that time, and the message waits with it. Most freezes end after 11 to 16 s; some do not end.

`qa/bench/helics/stall_repro.py` shows it with plain HELICS federates and no ferrofire. All three federates, or only the RTUs, stop for 3 s before each
command, and a run ends at its first command over 5 s late (2026-12-26, one host, `zmq`):

| HELICS | physics JSON | filter on rtu1 | commands | over 5 s late | of these, not within 30 s |
|---|---|---|---|---|---|
| 3.6.1 | `physics.json` | delay 0.5 s | 125 | 10 | 1 |
| 3.6.1 | `physics.json` | none | 103 | 0 | 0 |
| 3.6.1 | `physics-rt.json` | delay 0.5 s | 58 | 0 | 0 |
| 3.7.1 | `physics.json` | delay 0.5 s | 90 | 3 | 0 |
| main at 0f5f44a4 | `physics.json` | delay 0.5 s | 50 | 6 | 0 |
| the same with [PR 2925](https://github.com/GMLC-TDC/HELICS/pull/2925) | `physics.json` | delay 0.5 s | 120 | 0 | 0 |

PR 2925 was open on 2026-12-26. Until a HELICS release has it, run the physics in real time when an RTU has a filter. Other filter types were not tried.

### A dead RTU

The real-time keys above also keep the physics and the other RTUs running when an RTU stalls.
To cover a **killed** RTU as well, use the `tcp` core, not `zmq`. Set `"coreType":"tcp"` in the JSON of **every** federate and
start the broker with `helics_broker -t tcp`.

Measured with `make helics` and longer runs by hand (HELICS 3.6.1, one host):

| physics JSON | core | rtu1 | physics clock | what rtu2 serves |
|---|---|---|---|---|
| `physics.json` | zmq or tcp | `kill -9` or SIGSTOP | stops, still stopped after 60 s (tcp: watched for 40 s only), nothing in the zmq broker log | stops |
| `physics-rt.json` | zmq | SIGSTOP | 1.00 s per s | 1.00 s per s for 540 s, and its commands still arrive |
| `physics-rt.json` | zmq | `kill -9` | 1.00 s per s | **stops after about 6 to 12 s, and its commands no longer arrive** |
| `physics-rt.json` | tcp | `kill -9` | 1.00 s per s | follows the physics, and its commands still arrive |
| `physics-rt.json` | tcp | SIGSTOP | 1.00 s per s | follows the physics for 480 s (one run) |

Why zmq fails after a kill: a killed federate reads nothing, so messages for it back up. Then the broker's send to it blocks and
holds back all other sends. The likely reason is that the broker sends to all federates from one thread (not seen in a stack or
in the HELICS source). The broker logs no error.
Proof: while rtu2 got no new values, a new ZeroMQ PULL socket on the port of the dead rtu1 took 1632 waiting messages, and rtu2 went to the
current time at once. The ping and timeout settings of the broker (`--tick=1s --timeout=3s`, `--terminate_on_error
--granttimeout=2s`) and `--maxcount=100000` did not help. With `tcp` the send to a dead peer returns an error (`Broken pipe` in
the broker log) and the broker goes on. `tcpss`, `zmqss` and `udp` also passed one 40 s kill run each. The bench does not use them.

The price of `tcp`: the broker logs one `Broken pipe` error for every message to the dead RTU, about 80 lines per second on the
bench. Watch the size of the broker log, and restart the federation to bring the dead RTU back.

Other limits:

- A run is not deterministic after a forced grant.
- The dead RTU's last command stays in effect.
- libhelics logs a `forced Granted Time` warning at every forced grant, here about 10 per second.
- Do not use it with `<pace>latest</pace>`: the physics is then held to the wall clock.
- The keys go in the JSON, so this needs the `config:` form.
- Not tried: with `tcp`, a stall of more than 8 minutes, a dead RTU on another host, or a host that goes off the network. The `tcp`
  send to such a peer may block when the socket buffers fill, and then the other RTUs get no new values.
- A stalled RTU that runs again rejoins. It serves the current clock. With zmq: SIGCONT after 63 s, one run, and its commands
  reach the physics again. With tcp: SIGCONT after 480 s, one run. An rtu2 command
  still reached the physics. A command from the RTU that came back was not checked.

## Endpoints and filters

A model with `helics: {config: physics.json}` is created from HELICS JSON (`helicsCreateCombinationFederateFromConfig`): `name`,
`core`, `broker` and `period` in the YAML are then load errors ("set it in the HELICS config"), `pace: wall` is too (put
`realtime` in the JSON), and `period` is the JSON's (default `dt`; it must be a positive multiple of `dt`). `subscribe` and `publish`
only map: every key must exist in the JSON, with its kind. The old form (no `config:`) registers interfaces itself and is unchanged.

```yaml
helics:
  config: physics.json
  commands: [tank/cmd]            # endpoints whose messages are writes
  publish: [{tag: tank.level, key: tank/level}, {tag: valve.open, key: tank/valve}]
```

- **Message format and checking.** A message is `tag:value,tag:value`, judged like a REP `WRITE=`: every tag must be writable and
  the value must parse and pass its `min`/`max`, or the whole message is refused (nothing applied, one rate-limited `Warn:`, no
  reply). A message that opens with `[` is read as the JSON list a device's `<format>json</format>` command and OT-sim's I/O
  module write, `[{"tag":"valve.open","value":0.5}]`, and judged the same way: `value` is `true`, `false` or a finite number
  (a string, `null` or no `value` refuses the message), and keys other than `tag` and `value` are ignored. An endpoint takes
  both forms with no setting. A tag only subscribed as a model input is writable, but a tag a message writes must also be published under `outputs:`:
  the REP knows a tag only if it is published, and an unpublished input is refused as "unknown or read-only".
- **Order.** Messages apply after the values of the same tick, in arrival order, each read once. `commands` endpoints drain in the
  listed order.
- **Targeted or default endpoints.** `destinationTarget` (as in `qa/bench/helics/rtu1.json`) and a default `destination` both work,
  and ferrofire reads whatever endpoints the JSON defines. The physics endpoint is global (`"global": true`, here `tank/cmd`).
- **Filters** are HELICS's, on the sending endpoint, in the JSON. A fixed delay (`qa/bench/helics/rtu1-delay.json`):

  ```json
  "filters":[{"name":"d1","operation":"delay","properties":{"name":"delay","value":0.5},"sourcetargets":["rtu1/out"]}]
  ```

  and a random drop (HELICS configuration options reference, <https://docs.helics.org/en/latest/references/configuration_options_reference.html>,
  read 2026-11-30; the `random_drop` and `randomdelay` filters were not run here, so unverified in the bench):

  ```json
  "filters":[{"name":"lossy","operation":"random_drop","properties":{"name":"prob","value":0.1},"sourcetargets":["rtu1/out"]}]
  ```

  Filters work on messages only, never on values, and act one way (the command path; values come back unfiltered).

`qa/bench/helics/run.sh` (`make helics`) runs the original controller scenario, then the physics `tank-fed.yaml` (`physics.json`) with two
RTUs (`rtu.xml`, `rtu1.json`, `rtu2.json`): a physics value served over Modbus, a Modbus write reaching the physics as a message, and
the same with `rtu1-delay.json`, where the write lands about 0.5 s later. That delay run and the `behind` run use
`physics-rt.json` for the physics.

## Not yet

`RequestTimeIterative`, translators, and `only_transmit_on_change`. Each is a follow-up.
