# ferrofire as a HELICS federate (ww-7mw.4)

`ferrofire run` with a `helics:` section joins a HELICS federation with its own engine ([docs/helics.md](../../../docs/helics.md)). This
is the worked example: a tank (`example.yaml`) and a bang-bang level controller written with the HELICS Python wheel
(`controller.py`).

```
make helics            # = make dut, then sh qa/bench/helics/run.sh
```

`run.sh` runs each scenario in a fresh container: this controller one, then the field-device bench (below: plain, delay, latest, behind, stall, kill).

`run.sh` starts one `ff-physics:22.04` container (HELICS 3.6.1 wheel, `helics_broker`, pyzmq; built from
[`qa/bench/physics/Dockerfile`](../physics/Dockerfile) when missing) holding

| process | role |
|---|---|
| `helics_broker -f 2` | the broker, two federates |
| `ferrofire run example.yaml` | federate `tank`: subscribes `ctl/valve` (the model input `valve.open`), publishes `tank/level` and `tank/high`; REP on 5555 |
| `controller.py` | federate `ctl`: opens the valve below 2.0 m, closes it above 3.0 m |

The controller prints one line per 0.1 s grant and judges the run (exit 1 on any `FAIL`):

```
t=0.1 level=2.500000 high=0 valve=0
t=0.2 level=2.468477 high=0 valve=0
...
t=7.5 level=2.957423 high=0 valve=1
ok:   REP read of tank.level (2.0523568407843906) equals the federate's next value (2.0523568407843906)
ok:   the level was updated at every one of 600 grants
ok:   tank/high agrees with the level at every grant
ok:   the level moved with the valve command 3 grants earlier (597 steps)
ok:   the controller both opened and closed the valve
ok:   the level settled in the band (min 1.935, max 3.038)
```

Values go both ways: the level and the high flag (ferrofire to the controller) and the valve command (controller to ferrofire).
The 3-grant lag is one grant for the command to reach ferrofire, one for the step it acts on, one for the new level to come back.

The REP check holds ferrofire at a grant (the controller waits half a second before asking for the next one), reads
`tank.level` over its REP socket, and compares it with the level HELICS then delivers: one engine, two interfaces.

Output goes to `target/helics/` (`controller.txt`, `ferrofire.out`, `broker.out`). Env: `FF_BIN` (default
`target-linux/debug/ferrofire`), `IMAGE`, `OUT`, `GRANTS` (600), `PFX` (container name prefix, `ff-helics`), `CORE` (one core for both `stall` and `kill`). Only the container
`<PFX>-run` is created and removed.

## Field devices (`rtu.xml`, `fdcheck.py`)

More runs, one broker each (`helics_broker -f 3`: the physics and two devices), all real time:

| process | role |
|---|---|
| `ferrofire run tank-fed.yaml` | federate `tank` from `physics.json`: publishes level, a clock, and the valve and drain tags; `tank/cmd` endpoint receives the RTUs' commands |
| `ferrofire field-device` (`rtu.xml` filled by `sed` for rtu1 and rtu2) | federates `rtu1` (Modbus 5021, commands `valve.open`, messages as text) and `rtu2` (5022, commands `drain.open`, messages as JSON); each reads the other's tag back |
| `fdcheck.py plain` / `delay` / `latest` / `behind` / `stall` / `kill` | raw Modbus/TCP client (function 3 read, 6 write) that judges the run |

`plain` uses `rtu1.json`; `delay` uses `rtu1-delay.json` (a 0.5 s `delay` filter on rtu1's endpoint). Both check: a physics value served
over Modbus, the physics clock following the wall clock (a 5 s window, 15 percent bound), a Modbus write reaching the physics as a
message (read back on the other RTU), and SIGTERM ending an RTU that is blocked because the physics is stopped (SIGSTOP). `plain`
requires both commands to land alike; `delay` requires rtu1's to land 0.3 to 0.9 s later. Output: `fd-<mode>.txt` and the process logs
in `target/helics/`.

`delay` and `behind` run the physics in real time (`physics-rt.json`). `behind` uses the `delay` setup, stops all three engines
(SIGSTOP) for 3 s, 12 times, and writes a command right after each SIGCONT. Every command must be read back within 5 s. A
command not read back in 30 s is LOST; one read back after 5 s is late. With `physics.json` this scenario failed in 3 of 3 runs
([docs/helics.md](../../../docs/helics.md), "Real time on the physics").

`stall_repro.py` shows the same fault with plain HELICS federates and no ferrofire: it is HELICS issue 2924. Its docstring has the command. It is
not part of `make helics`. Run it on a new HELICS release to see if the fault is gone.

`latest` uses `rtu1-latest.json`/`rtu2-latest.json` (no `realtime`, `rt_*` or `period`) with `<pace>latest</pace>`: the physics clock must
advance at least 3 simulated seconds per wall second (measured 90 to 110x), commands still land (about 0.01 s), SIGTERM still works.

`physics-rt.json` is `physics.json` plus `realtime`, `rt_lag` 0.5 and `rt_lead` 0.2. `stall` and `kill` use it too. `stall` uses the `zmq`
core and `kill` the `tcp` core (`run.sh` rewrites `coreType` and starts the broker with `-t tcp`). rtu1 gets SIGSTOP or `kill -9`. After 10 s (`stall`) or 20 s
(`kill`), rtu2 must serve a physics clock that follows the wall clock (15 percent bound), and an rtu2 command must reach the
physics. With `CORE=zmq` the `kill` run fails: rtu2 gets no new value
([docs/helics.md](../../../docs/helics.md), "A dead RTU"). With `physics.json` both fail.
