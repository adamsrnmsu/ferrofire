# Runtime bench suite

This suite times the solvers, the engine step and the publish loop. Use it to show that a change makes ferrofire faster or slower.
It is not part of `make check`. The harness is `examples/perfbench.rs`. It is an example, so it is not in the release build.

## Run it

1. Make the data once, on the host (needs `python3` and a finished `make golden`):
   `qa/bench/perf/prep.sh`. The data goes to `target/perf`.
2. Run the suite: `make perf`. It builds `ferrofire` and `perfbench` in release mode, then runs every bench once.
3. Read the output. `B name seconds` is one bench. `FD cfg ...` is the field device run (CPU seconds, lower is better).

A bench is skipped with a note when its data is missing. `pub8500` needs the feeder from `sh tools/dss-export/export.sh 8500` (needs network).

One bench by hand, in the container, from the repo root: `target-linux/perf-bin/perfbench pf target/perf/cases/case300.py 1000`.
The last line has `total` (seconds) and `per-op` (milliseconds).

## The benches

| Name | What it does | Mode, data, loop count |
|---|---|---|
| pf300 | Newton power flow, case300 | `pf case300.py 1000` |
| pfq300 | same, with reactive limits | `pfq case300.py 300` |
| dcpf300 | DC power flow | `dcpf case300.py 6000` |
| dcopf300 | DC OPF | `dcopf case300.py 500` |
| report300 | `analyze::report` | `report case300.py 300` |
| ptdf300 | PTDF and LODF factors | `ptdf case300.py 3000` |
| pv300 | PV curve | `pv case300.py 8` |
| n1_300_1thr | N-1 screen, one thread | `n1 case300.py 1` |
| n1_300_all | N-1 screen, all threads | `n1x case300.py 8` |
| ring200 | engine step, ring of 200 generators | `ring x 12000` |
| ring200sf | same, with a system_frequency block | `ringsf x 4000` |
| pub8500 | engine tick plus publish to a loopback sink, ieee8500 | `pub data/models/ieee8500.yaml 1500` |
| pubsoap300 | same, soap.yaml | `pub data/models/soap.yaml 2000` |
| pubgrid250 | same, 250 bus grid | `pub target/perf/grid/R1/model.yaml 1500` |
| pubieee9 | same, ieee9 | `pub data/models/ieee9.yaml 60000` |
| publockdam | same, lock-and-dam | `pub data/models/lock-and-dam.yaml 200000` |
| fdrecv | field device receive path: 20000 datagrams of 120 tags into `Receiver` and `Store` (no sockets, no timers) | `fdrecv x 20000` |
| fd_M, fd_L, fd_G | `ferrofire run` and `ferrofire field-device` in one container for 20 s | `fdrun.sh target/perf/fd/M 20 BIN` |

`n1_300_all` is noisy (core placement). Compare `n1_300_1thr` instead of `n1_300_all`.

Every `fd_*` row can move about 2x between passes. The cause is core placement (P-core or E-core). The load does not change: in each pass the device gets the same number of datagrams (`dgrams_in`: M about 28050, L 32397, G 11600, `rcvbuf_err` 0). Do not use an `fd_*` row alone as proof of a gain. Check `dgrams_in` and `rcvbuf_err` on the `FD` line, and alternate base and new runs.

## Compare two builds

1. Make one worktree for the base and one for the change. Put `examples/perfbench.rs` in both.
2. Build each one and copy `ferrofire` and `perfbench` to two folders, for example `target-linux/perf-base` and `target-linux/perf-new`.
3. Run `qa/bench/perf/suite.sh <dir>` in the container for each folder. Alternate the runs: base, new, base, new, base, new.
   Never run all of one build first. Host load drifts, and alternating spreads it over both.
4. For each bench, take the median of the 3 runs of each build. Report the percent change and the min to max spread.
5. A gain is real only when it is larger than the spread. Say so when it is not.
6. Keep other containers off the host while you time. Note `docker ps -q | wc -l` for each run.
