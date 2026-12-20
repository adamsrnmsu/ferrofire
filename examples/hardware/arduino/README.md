# Arduino UNO Q loopback rig

A Modbus TCP I/O board for ferrofire's hardware-in-the-loop bridge ([docs/hil.md](../../../docs/hil.md)). The UNO Q's Linux side runs a Modbus
TCP server (`ferrofire_modbus/python/main.py`, standard library only); the STM32U585 sketch (`ferrofire_modbus/sketch/sketch.ino`) samples
the pins and drives the outputs over the Arduino Bridge. `make hil-arduino` then measures a loop of ferrofire to the board and back.

**Untested on a board:** the Bridge calls, `analogWrite(A0, ...)` driving the DAC, and (PWM fallback only) that `analogWriteResolution(8)` makes `analogWrite(10, counts >> 4)`
a 0..255 duty on this core. The fallback sketch sets 8-bit resolution itself; confirm 3.3 V full scale at A2 on the first run.

**None of this code has run on a board.** It was written without one. What was run is the Modbus server and the check against a software
fake (`make hil-arduino-fake`). The Bridge calls and pin choices below follow Arduino's documentation, and the first run on a board may need
a fix. What to run, and what passing looks like, is at the end.

## Modbus map (unit id ignored, port 502)

| Pin | Address | Table | Type |
|---|---|---|---|
| A0..A3 volts | 0, 2, 4, 6 | input registers | float32, high word first (A0, A1 always 0, see below) |
| DAC0 volts (pin A0) | 1000 | holding registers | float32, written as a pair (FC 16), clamped to 0..3.3 V |
| D2..D5 | 2002..2005 | discrete inputs | bit |
| D6..D9 | 2006..2009 | coils | bit |

Same layout as the LabJack T4 where it can be (AIN float32 at 0, DAC float32 at 1000, digital lines from 2000). Watchdog: no write for
1 s sets DAC0 to 0 V and D6..D9 low (Python side); the sketch zeroes them itself after 2 s without a `set_out` from Linux (that only fires if the Python process dies, since it pushes every 2 ms even when Modbus is quiet). ferrofire's
`arduino_modbus` block rewrites its outputs every 200 ms, so a live run never trips it.

## What the board provides (Step 1: documentation findings)

- DAC: A0 (PA4, DAC1_CH1, Arduino name DAC0) and A1 (PA5, DAC2_CH1, DAC1) are the STM32U585's DAC outputs; the datasheet's header table lists
  `A0 / D14, PA4, DAC0` and `A1 / D15, PA5, DAC1`. Resolution up to 12 bits (`analogWriteResolution(12)`, then `analogWrite(A0, n)`).
  Consequence for the rig: **DAC0 is the pin named A0**, so the loopback jumper goes from A0 to **A2**, not A0 to A0, and `A0`/`A1` are not
  sampled (reading the pin the DAC drives would reconfigure it). The Modbus map keeps registers 0..3 and reports A0 and A1 as 0 V.
  `data/models/hil-loopback.yaml` reads `uno.a2` for this reason.
- ADC: 12 bits used here (`analogReadResolution(12)`; the part does up to 14 bits, and a forum thread reports odd values at 14), reference
  VREF+ about 3.3 V; the valid input is 0 to VREF+ and the analog pads are **not 5 V tolerant** (never above about 3.6 V).
- Logic level 3.3 V on all headers used. D3 (PB0) is only 3.6 V tolerant. Do not connect anything 5 V.
- PWM: D3, D5, D6, D9, D10, D11; default frequency about 500 Hz through `analogWrite`, and it is not changed by a sketch API (it takes
  Zephyr PWM code). Used only for the PWM fallback.
- Bridge (`Arduino_RouterBridge`): sketch `Bridge.begin()`, `Bridge.provide_safe(name, fn)` (runs between `loop()` passes), `Bridge.notify(name, args...)`;
  Python `from arduino.app_utils import Bridge`, `Bridge.provide(name, fn)`, `Bridge.notify(name, args...)`. A message is at most 256 bytes. We use two
  notifies: `inputs` (sketch to Python, `A0..A3` counts and the D2..D5 bits, every 2 ms) and `set_out` (Python to sketch, the DAC count and the D6..D9 bits,
  every 2 ms, changed or not: about 500 a second each way, which is the Bridge load to expect). Calls are never made from inside a `provide` callback (the forum reports deadlocks).

Sources: [Arduino UNO Q datasheet ABX00162/ABX00173](https://docs.arduino.cc/resources/datasheets/ABX00162-ABX00173-datasheet.pdf) (header table,
3.3 V domain, 5 V tolerance), [UNO Q full pinout](https://docs.arduino.cc/resources/pinouts/ABX00162-full-pinout.pdf),
[Bridge: call, notify, provide](https://mischianti.org/arduino-uno-q-bridge-how-python-and-the-stm32-sketch-talk-call-notify-provide/) (third party; Arduino's
own Bridge page was not retrievable here), [user manual](https://docs.arduino.cc/tutorials/uno-q/user-manual) and forum threads for the ADC 14-bit and PWM 500 Hz
notes. The DAC and PWM figures other than the pin names are from third-party guides and were not checked against the datasheet.

## Wiring

**True DAC (default)**: a jumper from **A0 (DAC0) to A2**, and one from **D6 to D2**. No parts.

**PWM fallback** (only if the DAC pin does not behave on your board; build the sketch with `-DDAC_PWM`, run the check with `--pwm`): D10 (PWM) through
two RC stages to A2, each stage 2.2 kΩ in series and 1 µF to ground (time constant 2.2 ms per stage). Calculated, not measured: at 500 Hz the PWM
ripple at A2 is about 1.3 % of the span, and the output settles to 2 % in about 13 ms. A first-order filter cannot give both at 500 Hz (under 2 %
ripple needs RC of 25 ms or more; settling in 10 ms needs 2.5 ms or less), so the 10 ms settling target is not met; the check waits 400 ms before it
reads and allows 5 % of span. A higher PWM frequency (Zephyr PWM code) would meet both; it is not done.

## Flashing and running

1. In Arduino App Lab, create an app with the files of `ferrofire_modbus/`: `sketch/sketch.ino` as the sketch and `python/main.py` as the Python file.
   (App Lab's app descriptor `app.yaml` is whatever App Lab generates; none is shipped here since its schema is App Lab's own.) Run the app. The
   Python side listens on port 502, which is privileged on Linux: if App Lab's user may not bind it, set `FERROFIRE_MODBUS_PORT=5020` (and
   `FERROFIRE_MODBUS_HOST`, see Safety) in the app's environment, or edit the two `os.environ.get` defaults at the bottom of `main.py`. Run by hand, the
   same are the arguments: `python3 main.py 5020 <board ip>`. Which user App Lab runs the app as was not checked here.
2. Jumpers as above. Note the board's IP (the UNO Q is on Wi-Fi or USB networking).
3. From the Mac, with the repo and Docker: `make hil-arduino HOST=<board ip>` (add `PORT=5020` if you changed it, `PWM=1` for the fallback).
   The release binary is built in the ff-rust container and run, together with the check, in the ff-physics container; that container reaches the board through Docker's NAT.
4. Or run ferrofire on the board's Linux side itself: copy the release binary (see Jetson, below, for how to build it for arm64), then on the board
   `ferrofire run data/models/hil-loopback.yaml` (endpoint `127.0.0.1:502` instead of the placeholder) and run the check from the Mac with
   `make hil-arduino HOST=<board ip> FERROFIRE_HOST=<board ip>`.

**Passing looks like** (the output of `arduino_check.py`):

```
analog read-back error: max <2 % of span (limit 2.0 %), 63 points
analog round trip (DAC0 write to A2 in band): p50 / p99 / max in ms
digital round trip (D6 to D2):                p50 / p99 / max, p99 at most 60 ms (3 scans of 20 ms)
PASS
```

and exit status 0. Add the board's numbers to [docs/bench/results/hil-arduino.md](../../../docs/bench/results/hil-arduino.md). What can fail first: the Bridge
argument types (the sketch sends ints; if a `notify` with five arguments is not accepted, split it), a Wi-Fi link whose round trip alone exceeds 60 ms (use
wired or USB networking), and `analogWrite(A0, ...)` not driving the DAC (use the PWM fallback).

## Safety

The Modbus server has no authentication and binds 0.0.0.0 by default: anyone on the network can write the DAC and coils. Use it on a bench network, or pass the
board's LAN address as `FERROFIRE_MODBUS_HOST` (or the second argument: `python3 main.py 502 <board ip>`). Inputs older than 100 ms (the sketch stopped pushing) make reads of A0..A3 and D2..D5
fail with Modbus exception 4, so ferrofire's `ok` goes false.

Nothing on the rig is a power circuit. Keep every pin within 0 to 3.3 V; the analog pins are not 5 V tolerant. ferrofire drives DAC0 and D6..D9 only in `ferrofire run`
(or a studio run armed in Hardware mode); a clean stop, Disarm, the Python watchdog (1 s) and the sketch's own (2 s) all return them to 0.

## The Jetson as the simulator box

An NVIDIA Jetson Orin Nano Super is linux/arm64, the platform ferrofire already builds for in the ff-rust container (Ubuntu 22.04, the same glibc as JetPack 6).

1. Build: `make hil-arduino-fake` builds `target-linux/release/ferrofire` and copies it to the host (or `docker run ... ff-rust:22.04 cargo build --release --bin ferrofire`, with `-v ff-target-...:/src/target-linux` or `make TARGET_VOLUME=0` so the file lands on the host); or install Rust on the Jetson
   and `cargo build --release` there.
2. Copy: `scp target-linux/release/ferrofire data/models/hil-loopback.yaml <user>@<jetson ip>:`.
3. On the Jetson, edit the `endpoint` in `hil-loopback.yaml` to `<uno q ip>:502` and run `./ferrofire run hil-loopback.yaml` (REP on port 5555).
4. From the Mac: `make hil-arduino HOST=<uno q ip> FERROFIRE_HOST=<jetson ip>`. `HOST` only labels the report here; the Jetson talks to the board. The numbers include the Mac to Jetson
   hop on each REP read and write, which is not part of the loop under test; the loop is Jetson to board and back, so run `arduino_check.py` on the Jetson itself
   (`python3 qa/bench/hil/arduino_check.py --uno <uno ip>:502 --ferrofire-bin ./ferrofire`, needs `pip install pyzmq`) for the Jetson's own loop figures, and report them
   separately from the Mac's in `docs/bench/results/hil-arduino.md`.
