# Hardware in the loop

Hardware in the loop means a real device is part of the simulation: its inputs feed model tags and model tags drive its outputs. ferrofire does this over Modbus TCP in two ways. The LabJack T4 is the tested device, but any Modbus/TCP device works through the field device's `fep` mode (see [Clients and gateways](field-device-clients.md)).

1. The field device bridges a LabJack T4 (a small Ethernet data-acquisition unit) to simulation tags. It replaces bennu's Siren on the SOAP rig.
2. Hardware blocks in the model itself (`hardware:` in the [model format](model-format.md#hardware-in-the-loop), or blocks in a diagram) talk to a device from `ferrofire run`. An Arduino UNO Q loopback rig tests this.

## The field device bridges a LabJack T4

A T4 on Ethernet is a Modbus TCP server. Its analog pins are 32-bit floats over two registers (high word first), its digital lines 0/1
registers, and it answers a request in a few milliseconds, so the field device's `fep` mode can poll it every 20 ms instead of Siren's
0.5 s and tie each pin to a simulation tag.

| Pin | Modbus address | Type | `<type>` | Direction |
|---|---|---|---|---|
| AIN0 to AIN3 | 0, 2, 4, 6 | float32 | `f32` | read (input-register) |
| DAC0, DAC1 | 1000, 1002 | float32 | `f32` | read and write (holding-register) |
| FIO4 to FIO7 | 2004 to 2007 | 0 or 1 | `binary` | read and write (holding-register) |

(LabJack's published Modbus map for the T4: `AIN#(0:13)` FLOAT32 at 0, `DAC#(0:1)` FLOAT32 at 1000, `DIO#(0:22)` UINT16 at 2000; on the T4 FIO4 to FIO7
are DIO4 to DIO7. A line is read or written as it is configured on the T4 itself: set a line to output in LJM or LabJack's Kipling before
the bridge drives it.)

A 32-bit point is the number itself in its tag: `<type>f32</type>` on a register element, `<word-order>big</word-order>` (the default; `little`
for a device that sends the low word first). One poll reads each run of contiguous registers in one request; one write is one FC16 of the
two registers. See [Clients and gateways](field-device-clients.md) for the keys.

### Swapping Siren out of the SOAP rig

The SOAP topology runs `siren` in a VM with `siren.json` (the simulation's REP `tcp://172.16.1.2:5555` and publish group
`239.0.0.1:40000`) and `s7-labjack.json` (T4 pins). To bridge the T4 with the field device instead:

1. Plug the T4 into the rig's network with a fixed address instead of USB (LabJack's Kipling sets the Ethernet configuration), and note it.
2. Copy `examples/hil/soap-labjack-t4.xml`. It does what `siren.json` plus `s7-labjack.json` do: FIO6 and AIN0 (0 to 5 V) become
   `branch-1_243-244.active` and `generator-1_bus-243.mw`; those two tags go out to FIO4 and DAC0, 0 to 100 scaled to 0 to 5 V (`mw_to_sim
   = ain0 * 20`, `dac0 = mw_from_sim * 0.05` in its `<logic>`). The DAC0 register has `<min-value>0</min-value><max-value>5</max-value>`. A value outside 0 to 5 V is written as 0 or 5 V. The T4 never gets more than its rails.
3. Replace `T4_IP_PLACEHOLDER` in the file with the T4's address, and the `<input>` (publish group) and `<output>` (REP) endpoints if the rig's differ. While the T4 does not answer (`t4_up` is 0), the file's logic holds the two to-simulation tags at their last value, so a wrong address or an unplugged cable does not open the branch or zero the generator; still check the address first.
4. Run `ferrofire field-device` with the file as its file option on the machine that replaces the Siren VM (any machine that reaches the T4,
   the provider's REP and the publish group), and stop Siren.

!!! warning
    Run only one writer per T4 pin. Siren and the field device on the same pin fight.

The example sets a 10 ms `<cycle-time>` and a 20 ms `<scan-rate>`: polls and write-downs run on the cycle tick, so a scan under the
cycle-time is the cycle-time, and a smaller cycle-time shortens the delay from a model write to the device output by about one cycle.

### Delay

Measured by `make test-one T=hil_fd ARGS="-- --ignored --nocapture"` against a fake T4 on 127.0.0.1 and a `ferrofire run` model publishing every
0.1 s ([the HIL delay report](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/hil-fd.md)), next to Siren's figures from `make siren-check`.

## Hardware blocks in the model

A diagram's `modbus_device`, `labjack_t4` and `arduino_modbus` blocks are driven over Modbus TCP by one thread per device; the tick only reads the
latest inputs and hands over the latest outputs, so it never waits on a device. They are driven only by `ferrofire run` (unless `--no-hardware`) and by a
Studio run armed in Hardware mode ([Studio](studio.md)); `check`, `bench`, `explain`, `simulate` and a run started over MCP never open a socket. A clean
stop and Disarm write every output's `safe` value. Every output is held to its point's `min` and `max` before it is written. A warning names the point the first time that changes a value. A `safe` value outside `min` and `max` is held too. The `labjack_t4` DACs are held to 0 to 5 V. The `arduino_modbus` DAC is held to 0 to 3.3 V. If the connection to a device is already lost at stop, ferrofire connects once, bounded by the device `timeout_ms`, and then writes the `safe` values. A device in the `hardware:` list can set `reconnect_on_stop: false` to skip that connect when the link is down (see [model format](model-format.md)). A diagram block always reconnects. On a device that does not answer, a stop can take up to twice `timeout_ms`, once to connect and once to write. If the `safe` values cannot be written, an error in the log names the device. A block with `watchdog` is rewritten at least every 250 ms, whatever its `period_ms`. Stopping `ferrofire studio` with SIGINT or SIGTERM stops its runs the same way; a kill -9 cannot.

## SEL AMS

A `hardware:` entry with `ams:` drives a SEL Adaptive Multichannel Source (AMS) on a serial port ([model format](model-format.md#sel-ams)). In a diagram, the [`sel_ams` block](studio.md#hardware-blocks) makes the same entry. `ferrofire run` (unless `--no-hardware`) and a Studio run armed in Hardware mode open the port. The Studio arm check also opens it and writes nothing.

This is **simulated only**. No AMS was available. The protocol comes from the README and the driver of SCEPTRE's Siren, not from a vendor manual.

- On each connect ferrofire sends `AT`, the default state of the Siren driver, then `ET`. After that it sends one line for each channel that changed.
- A clean stop and Disarm send magnitude 0 on all 12 channels, then `AT`. After that nothing more is sent, also after a reconnect. A Disarm during a reconnect wait tries to connect at once, one time. If that try fails, the zero output waits for the next try, up to 30 s.
- `ER05` and `ER08` from the AMS are treated as a lost link. ferrofire reconnects and sends the setup again. `ER01` and `ER02` give one warning. How a real AMS frames an error is unverified.
- There is no watchdog. After a `kill -9`, a crash or an unplugged cable, the AMS can keep its last outputs.
- A three phase change arrives over about 66 ms at 9600 baud, not at one instant.

**Measure the scale with the relay disconnected.** `scale` has no default. A wrong value puts the wrong voltage or current on the relay. Connect the relay only after you measured the outputs.

## The Arduino UNO Q loopback rig

[the Arduino rig README](https://github.com/adamsrnmsu/ferrofire/blob/main/examples/hardware/arduino/README.md) has the board's map, its documentation findings, wiring, flashing and the safety notes. In short:
the UNO Q's Linux side serves the Modbus map (A0..A3 float32 volts at 0..6, DAC0 float32 at 1000, D2..D5 at 2002..2005, D6..D9 coils at 2006..2009), with
a 1 s watchdog that zeroes DAC0 and D6..D9. Jumper A0 (the DAC pin) to A2 and D6 to D2, then:

- `make hil-arduino-fake`: the check against a software fake of the board on 127.0.0.1 (ff-physics container, the release ferrofire), then the same
  with ferrofire in another container, then a negative control (a DAC 5 % of span off must fail). No hardware; passes without hardware.
- `make hil-arduino HOST=<board ip>`: the same check against the real board. Needs the board, so it is not part of the automated checks.

`qa/bench/hil/arduino_check.py` runs ferrofire on `data/models/hil-loopback.yaml` (dt 2 ms, scan 20 ms) and ramps DAC0 through 0.5 to 3.0 V in 0.25 V steps and toggles D6.
It requires the read-back on A2 within 2 % of the 3.3 V span (5 % with `--pwm`, the PWM and RC filter fallback) and D2 following D6 within 3 scan periods
(60 ms) at p99, and prints p50, p99 and max of both round trips. Results: [the Arduino loopback results](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/hil-arduino.md).

Why the model's dt is 2 ms: the loop is one model step, one device cycle writing the output and polling, a second cycle's poll that sees it, and a step. At dt 20 ms
the digital p99 was 100 ms, at 5 ms 64 ms (over the 60 ms bound), at 2 ms with the server pushing a written output to the board at once, 26 to 35 ms.
ferrofire idles at about 0.7 % of a core at dt 2 ms.

### The Jetson as the simulator box

An NVIDIA Jetson Orin Nano Super (linux/arm64, like the ff-rust container) can run ferrofire next to the board: copy the release binary and
`data/models/hil-loopback.yaml` to it, point the model's `endpoint` at the UNO Q, run `ferrofire run hil-loopback.yaml`, and run
`make hil-arduino HOST=<uno ip> FERROFIRE_HOST=<jetson ip>` (or `qa/bench/hil/arduino_check.py --ferrofire-host <jetson ip>`) so the check drives a ferrofire that runs
elsewhere. Details and the Jetson-only variant: [the Arduino rig README](https://github.com/adamsrnmsu/ferrofire/blob/main/examples/hardware/arduino/README.md). The second leg of `make hil-arduino-fake` is this shape
(ferrofire and the check in separate containers). The Jetson's own loop has not been measured.
