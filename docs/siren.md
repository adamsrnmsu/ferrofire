# Hardware-in-the-loop bridge compatibility: bennu's Siren against ferrofire

Siren (`pybennu-siren`, the hardware-in-the-loop bridge in pybennu) talks to a power provider through two things only: a
`pybennu.distributed.Subscriber` on the publish group (`udp://<iface>;239.0.0.1:40000`) and a `Client` on the REP port
(`READ=` / `WRITE=` on `tcp://<provider>:5555`). ferrofire serves both for bennu compatibility, so it works as Siren's provider.

**Result: it works unchanged.** No Rust change, no new REP command, no payload quirk, no tag-name change. `make siren-check` runs
bennu's own Siren (pybennu 6.0.0 from the `ff-physics:22.04` image, its `labjack_t4` device, its scaling and polling) against
`ferrofire run data/models/soap.yaml` and passes both directions.

## Pointing the real SOAP rig at ferrofire

The topology is `sceptre-phenix-topologies/soap`. Three VMs matter:

| VM | address | what changes |
|---|---|---|
| `power-provider` (bennu, PyPower, `case300.py`) | 172.16.1.2 | **replace this one**: run `ferrofire run data/models/soap.yaml --server tcp://0.0.0.0:5555 --publish 'udp://*;239.0.0.1:40000'` (the model is the same case; the scenario's `publish_endpoint` is already `udp://*;239.0.0.1:40000`) |
| `siren` (bennu image, LabJack T4 on USB) | 172.16.1.10 | nothing: keep `siren.json` and `s7-labjack.json` as they are; its `server-endpoint` (`tcp://172.16.1.2:5555`) and `publish-endpoint` (`udp://172.16.1.10;239.0.0.1:40000`) already point at the provider |
| `rtu-*` (bennu field devices) and `ignition` | | nothing for Siren; the RTUs read the same publish group |

Give the ferrofire VM the provider's address (172.16.1.2) and the model file, and start it there.
The tags Siren uses exist in the model and are writable: `branch-1_243-244.active` (binary) and `generator-1_bus-243.mw` (MW).
`ferrofire explain data/models/soap.yaml <tag>` shows how each is solved.

Two behaviours of Siren (its code, not ferrofire's) to know on the rig:

- The first poll (5 s after start) writes whatever the wires say to the provider. A LabJack `FIO6` pulled low reads 0, so a PLC that
  holds the line closed must be driving `FIO6` high by then, or the first poll opens `branch-1_243-244`.
- Analog writes carry a 0.0 deadband: any change in `AIN0` is a WRITE of `generator-1_bus-243.mw`, and ferrofire's publish of the
  new value comes back out on `DAC0` (0-100 MW is 0-5 V).

## What `make siren-check` runs

`qa/bench/siren/run.sh` starts one `ff-physics:22.04` container with the release `ferrofire` binary and `data/models/soap.yaml`, then:

1. `ferrofire run` serves the model on `tcp://127.0.0.1:5555` and publishes to `239.0.0.1:40000`.
2. `pybennu-siren -c siren.json` runs with `qa/bench/siren/siren.json` and `s7-labjack.json`, which are the SOAP files (same tags, same
   pins, same 0-100 to 0-5 V scaling, polling 0.5 s); only the two endpoints differ.
3. `qa/bench/siren/check.py` plays the wires and judges: it writes the input pins and reads what Siren drove on the output pins.

The device is software: `qa/bench/siren/ljm_shim/labjack/ljm.py` answers the six `ljm` calls `labjack_t4.py` makes (`openS`,
`eReadName`, `eWriteName`, `eStreamStop`, `getHandleInfo`, `close`) from files in a directory, so another process can set `AIN0`
and `FIO6` and read the `DAC0` and `FIO4` writes with a timestamp. Siren and its T4 device class are bennu's, untouched. The real
LJM library installs without an account (`files.labjack.com/installers/LJM/Linux/AArch64/release/`, `--noexec` unpacks `libLabJackM.so`),
but its demo mode lives inside the Siren process and cannot be driven from outside, so a test could not set an input.

Checks (all must pass): after Siren's first poll DAC0 = 4.2 V and FIO4 = 1 (published 84 MW, line closed) and READ agrees;
N dispatches WRITTEN to ferrofire come out on DAC0 as MW/20 volts; N changes of AIN0 become ferrofire's `generator-1_bus-243.mw`;
`FIO6` low sets `branch-1_243-244.active` false, the solve follows (`bus-244.voltage` about 0.99 to 0.93 pu, exact values depend on the MW left by earlier randomized steps), FIO4 follows to 0;
`FIO6` high restores the first solve; N/3 flips each way on the breaker. `SAMPLES=300 make siren-check` for the numbers below (the make default is n=30). `POLL=0.05` sets Siren's
`device_polling_time` (default 0.5 s).

## Measured round trip (aarch64 container on a loaded laptop, 300 samples, publish period 0.1 s, Siren polling 0.5 s)

| path | n | min | p50 | p95 | p99 | max (ms) |
|---|---|---|---|---|---|---|
| ferrofire WRITE of `mw` to its publish | 300 | 7.2 | 52.0 | 103.3 | 107.0 | 108.3 |
| ferrofire WRITE of `mw` to the DAC0 write (publish to device output) | 300 | 9.5 | 54.1 | 105.6 | 109.1 | 109.6 |
| device AIN0 change to ferrofire's published `mw` | 300 | 197.2 | 344.3 | 484.8 | 521.7 | 561.7 |
| device FIO6 flip to ferrofire's published `active` | 100 | 112.0 | 368.8 | 572.6 | 773.3 | 773.3 |
| ferrofire WRITE of `active` to the FIO4 write (re-solve, publish, device) | 100 | 15.8 | 101.1 | 283.9 | 527.4 | 527.4 |

Provider to device is bounded by the publish period (0.1 s) plus a solve (the 300-bus case); device to provider is bounded by Siren's own
0.5 s poll, then a WRITE that ferrofire applies on its next 0.1 s step and publishes on the next period.

### Polling at 0.05 s

`device_polling_time` is a setting of Siren, so this needs no code. Both runs below are from 2026-12-23, on the same machine, one
after the other, 300 samples (100 for the breaker). All checks pass at both settings.

| path | p50 at 0.5 s | p50 at 0.05 s | p99 at 0.5 s | p99 at 0.05 s (ms) |
|---|---|---|---|---|
| ferrofire WRITE of `mw` to the DAC0 write | 51.0 | 56.7 | 107.2 | 105.2 |
| device AIN0 change to ferrofire's published `mw` | 338.2 | 86.1 | 537.5 | 151.0 |
| device FIO6 flip to ferrofire's published `active` | 361.3 | 77.8 | 705.0 | 195.9 |
| ferrofire WRITE of `active` to the FIO4 write | 51.5 | 55.8 | 154.7 | 265.2 |

At 0.05 s the device to provider path is about four times faster, and the 0.1 s publish period is then the largest part. The other
direction does not poll, so it does not change. The LabJack here is software. A real T4 adds its USB read time to each poll, and
that is not measured.

## Verified in software only

Everything above. Not tried: a physical T4 (real `eReadName` timing and USB), the S7 PLC, the relay, the phenix VM wiring, or
ferrofire as a VM in that topology. The model carries the bus shunts and transformer charging of the case. At the start it solves like PYPOWER's
case300 (`tests/ieee9.rs`). The latency samples above come from the older model without the shunts. The 300 samples are one run; the figures move with load.
