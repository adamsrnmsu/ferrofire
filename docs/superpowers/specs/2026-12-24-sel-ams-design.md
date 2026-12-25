# SEL AMS serial client for the HIL bridge

Bead: `ferrofire-ijx`. Status: design. Date: 2026-12-24. Follows the [HIL bridge design](2026-11-28-hil-bridge-design.md).

No AMS is available. Everything here is checked against a simulated peer only.

## Sources

Both are in `sceptre-bennu`, under `src/pybennu/pybennu/siren/hil_device/`: `sel_ams_README.md` and Siren's driver
`sel_ams.py`. Neither is a vendor manual. Where they disagree, this spec says so.

## Goal

`ferrofire run` and an armed studio run drive the AMS analog channels from the model: magnitude, angle and frequency per
channel, sent on change over a serial port. A diagram block `sel_ams` has them as inputs.

## Non-goals

- Contact inputs from the relay (the `T` and `C` status lines) and contact outputs (`NO01`).
- Ramps (`AI`), test sequences of more than one state, and the meaning of the setup lines beyond sending them.
- Siren's bus and branch maths (`base_kv`, P and Q to angle, three phases from one tag). The diagram computes these.
- Changes to Siren or to the Modbus devices.

## Protocol

9600 baud (configurable), 8N1, ASCII, each line ended by CR LF.

- **Setup**, on every connect: `AT` (abort), then the lines of the driver's `DEFAULT_STATE` verbatim (`NT` to
  `NS0101010101010101`, all 12 magnitudes 0), then `ET`.
- **Update**, one line per changed channel: `AN01` `c` `mmmmmmmm` `pppp` `ff`. `c` is the channel, one hex digit 1 to C.
  `m` is the magnitude in raw counts, `p` is the angle in tenths of a degree (0 to 3599), `f` is the frequency in Hz. All
  are upper case hex. Magnitude 398966321 on channel 1 at 240 degrees and 60 Hz is `AN01117C7BE3109603C`.
- **From the AMS**: the bytes `ER01`, `ER02`, `ER05` and `ER08` are errors. As the driver does, the worker finds them
  anywhere in the received bytes, with or without CR LF. Each match is used once. Only the last 3 bytes are kept for a
  match that is split between two reads. How a real AMS frames an error is unverified.

The README example is `AS117C7BE3109603C`. `AS` is the form inside the setup state. The live form `AN01` is from the
driver only. The README calls the last field "number of samples". The driver sends the frequency there (`3C` is 60).
This spec follows the driver.

## Decisions

1. **The scale is a required number per channel; there is no default.** `scale` is raw counts per unit of the model
   value: `counts = round(x * scale)`. The README gives 8098421 for current and 4049210 for voltage. The driver uses the
   two names the other way round, and the README's table of counts matches neither. A wrong guess puts twice the voltage
   on a relay. The user measures and sets it.
2. **`max` is required per channel.** The magnitude is held to `0..max` (model units) before scaling, with one warning,
   as Modbus limits are. Load fails if `max * scale` does not fit in 32 bits, or if either is not above 0.
3. **Zero output** is `AN01` with magnitude 0 on all 12 channels, then `AT`. It is sent on disarm and on a clean stop.
   Angle 0 and 60 Hz go with it. Whether `AT` alone zeroes the sources is unverified, so both are sent.
4. **Arming is the same as for other devices.** Only `ferrofire run` (not with `--no-hardware`) and a studio run in
   Hardware mode open the port. MCP cannot arm.
5. **Send on change, latest value wins.** Frames are compared, not floats, so a change below one count sends nothing.
   One frame is 21 bytes, about 22 ms at 9600 baud; all 12 channels take about 263 ms. The thread drains the port
   before it takes new values, so no queue builds up. A disarm or a stop is seen between two lines, setup included.
6. **It is one more link type in the existing device.** `DeviceSpec` gets an optional AMS part. `Device`, `latest`,
   `put`, `disarm` and the studio's disarm flow stay. Each channel is three `out` points, `ch<N>_mag`, `ch<N>_ang`,
   `ch<N>_freq`. The worker is in `src/hw/device/ams.rs`.
7. **Serial port through `tokio-serial`'s blocking port** (`open_native`) on the device's own thread. No new dependency
   and no runtime. Behind the `proto-serial` feature; without it, load fails and names the feature.
8. **`ok` means the port is open and the setup was written.** It does not prove that an AMS listens. `age_ms` is the
   time since the last bytes from the AMS (since the start before the first ones).
9. **A disarm ends all setup.** After a disarm or a stop is asked for, a (re)connect opens the port and sends no setup
   line and never `ET`. If the zero output is not yet written, it is written (12 lines, `AT`). After it, nothing is sent.
   A disarm during a reconnect wait ends that wait, one time: after an `ER05` the outputs may still be live.
10. **The port has a timeout** (`timeout_ms`, default 200). `serialport` defaults to zero, which would make a write on a
    full buffer fail at once. The reconnect delay goes back to 1 s only after the link has run 30 s with no error, so a
    repeated `ER05` cannot restart the outputs every second.

## Format

Model YAML, in the `hardware:` list. `ams:` makes the entry an AMS. An entry has exactly one
of `points` or `ams`. With `ams`, `watchdog: true` and a `unit_id` other than 1 are refused. `period_ms` is how often the
thread looks for changed values, `timeout_ms` is the port timeout, and `reconnect_on_stop` works as for Modbus.

```yaml
hardware:
  - name: src
    endpoint: /dev/ttyUSB0
    ams:
      baud: 9600                      # default
      channels:
        1: {scale: 1000, max: 1.0, mag: "ia", ang: "ia_deg", freq: "60"}
```

The numbers above are placeholders, not a calibration. `mag` is required. `ang` defaults to 0 (degrees, any value,
wrapped to 0 to 360). `freq` defaults to 60 (Hz, rounded).

Diagram block `sel_ams` (group `hardware`): params `endpoint` (required), `baud`, and `channels`, a required list of
`{ch, scale, max}`. Ports: inputs `ch<N>_mag`, `ch<N>_ang`, `ch<N>_freq` per listed channel; outputs `ok`, `age_ms`.
An input with no wire reads 0, 0 and 60. It lowers to the YAML above. Two AMS entries (YAML or blocks) with the same
`endpoint` string are refused at load. The compare is exact, because paths are case sensitive. Two names for one port (a
symbolic link) are not seen; the second open then fails, because the port is opened as exclusive.

The studio's arm check opens the port and writes nothing. It shows "port opened, AMS not asked", not "answered". If the port does not open, it shows "port not opened".

## Errors

| Case | Behaviour |
|---|---|
| Unknown key, channel outside 1 to 12, duplicate channel, no channels, missing or bad `scale`, `max` or `baud`, both or neither of `points` and `ams`, `watchdog: true` or a `unit_id` other than 1 with `ams`, two AMS entries on one `endpoint` | load fails and names the device |
| Port missing or a write fails | `ok` false, one warning, reconnect after 1, 2, 4 ... 30 s, then setup and all channels again |
| `ER05` or `ER08` from the AMS | treated as a lost device (the driver restarts the AMS on these). After a disarm, no setup is sent |
| `ER01` or `ER02` | one warning |
| NaN or infinite input, or frequency outside 0 to 255 | last good value stays, one warning |
| Zero output cannot be written at stop | error in the log: the outputs may still be live |

## Tests

A simulated AMS on a pty records every line. In the Linux container:

- the setup sent is `AT`, the `DEFAULT_STATE` lines, `ET`, in order;
- the README example values give the channel body of `AS117C7BE3109603C`, sent as `AN01...`;
- an unchanged value sends nothing; a changed one sends one line for that channel only;
- clamp to `0..max`, angle wrap (-120 is 2400), NaN keeps the last value;
- disarm and drop send 12 zero lines then `AT`; `ER05` leads to a new setup, both as `ER05` alone and `ER05` with CR LF;
- after a disarm, `ER05` leads to no setup and no `ET`;
- a second `ER05` soon after a setup waits at least 2 s;
- `check` and a run without hardware never open the port;
- load errors above; the block's ports and lowering.

## Risks

- **The protocol is unverified.** A real AMS may reject lines, need delays after `ET`, or read a field differently. The
  first use must be with the relay disconnected and the outputs measured.
- **No watchdog is known.** After `kill -9`, a crash or an unplugged cable, the AMS keeps its last outputs. The setup's
  test time is `FFFFFFFE` (about 119 hours).
- **Phases are not simultaneous.** A three phase change arrives over about 66 ms.
