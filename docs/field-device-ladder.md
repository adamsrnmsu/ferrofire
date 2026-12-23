# Ladder programs on a field device

`ferrofire field-device` can run a ladder program from studio (or from OpenPLC Editor) in its scan cycle, so an RTU
stand-in is a PLC that Modbus, DNP3 and IEC 104 clients see like any other device. It is the same binary and the same
solver as the `plc` block ([ladder.md](ladder.md)); the device builds a private one-block model from the program and
steps it once per cycle. No OpenPLC code is used (GPL-3); behaviour follows IEC 61131-3 and PLCopen only. Design:
`docs/superpowers/specs/2026-11-30-fd-ladder-design.md`.

## The element

`<ladder>` is a child of `<field-device>`, beside `<logic>`; a config without it takes no new code path.

```xml
<ladder>
  <file>start_stop.xml</file>          <!-- required; relative paths resolve against the config's directory -->
  <program>start_stop</program>        <!-- optional unless the file holds several programs -->
  <map><var name="start" tag="var_rtu1_I1"/></map>   <!-- optional name overrides -->
</ladder>
```

The file form is sniffed from content, not the extension (a BOM and leading blank lines are skipped). First non-blank
character `<` is PLCopen TC6, read by the importer (one `program` pou with an LD body per program; names lowercased, so
`<program>` and `<map>` use the lowercase names). Anything else is studio's program as JSON or YAML: a bare program, a
`programs:` map or a one-key map of name to program. `<program>` picks the entry and is optional when there is exactly
one. A file the importer or `ladder::check` refuses fails the load with their message and the file name; an unknown or
ambiguous `<program>` lists the available names.

`tests/fixtures/tc6/start_stop_ton.xml` (used by the tests) is hand-written from memory of the PLCopen schema, not a
file OpenPLC Editor saved; treat it as unverified until bead `ferrofire-d5o` replaces it.

## Mapping variables to tags

A variable maps to the device tag of the same name, exact and case-sensitive on the name the program holds it under; a
`<map><var name=".." tag=".."/></map>` entry overrides that. There is no `%IX0.0`-to-point address convention. The
address only fixes direction: `%I` variables read tags, `%Q` variables write them. Internal variables (`%M` or no
address) need no tag and may not appear in `<map>`.

`%I` may read any known tag (provider-fed, protocol-written, or one a `<logic>` line or a `%Q` variable writes), and
several `%I` variables may share a tag. `%Q` may write a tag with an `<output>` point or a device-local tag. Client writes
to a `%Q` tag are not forbidden; the next scan overwrites them.

Startup refuses, with an error that names the variable and, for file problems, the file: no tag and no map entry; a
variable mapped to an unknown tag; a kind mismatch (`BOOL` needs a `binary` tag, `INT` an `analog` one); a `%Q` tag that
only an `<input>` point backs (the provider would overwrite it); two `%Q` variables on one tag; a tag written by both a
`<logic>` line and a `%Q` variable; a map entry for a variable the program lacks, or for an internal one. These are
`ConfigError`s, so `--strict` is not needed.

A program with no `%I`, no `%Q` or no rungs loads and runs as a no-op.

## Scan semantics

The scan period is `cycle-time` (default 1000 ms) plus the work, as for `<logic>`. The model steps at
`dt = cycle-time / 1000`, one step per cycle. Timer presets round up to whole cycles, as in [ladder.md](ladder.md): a TON
with PT 3000 ms fires on the 7th true scan at 500 ms, and on the 6th at 700 ms. The timer needs (n - 1)
scans of time to pass: 5 x 700 = 3500 ms is enough, so it fires on scan 6, and 4 x 700 = 2800 ms is short. A `plc` block with `scan: n` matches a device
whose cycle is `n * dt`.

Order inside a cycle: `<logic>` runs first and queues its writes; the ladder then reads the store as the cycle began (the
queued writes are not visible to it) and, after one step, queues each `%Q` value that differs from the tag's queued (else
stored) value. Neither engine sees the other's result in the same cycle. Outputs are queued on the same cycle as the scan
that solved them (inputs, step, outputs), which is what makes the device equal the plc block scan for scan
(`seal_in_matches_the_plc_block_scan_for_scan` in `src/fd/ladder.rs`).

The ladder wins over a pending Modbus or protocol write on its output: a `%Q` tag whose queued or stored value differs is
replaced (`Store::write_if_queued`, so a write landing mid-scan is overridden on the next scan rather than lost halfway).
`<logic>` instead skips a tag that already has a queued write. `Ladder::scan` returns nothing; the cycle's log lines still
come from `<logic>` and the outputs.

If the provider is down, ladder writes stay queued and are retried each cycle; the outage is logged once and the ladder
keeps scanning.

## Words

An `INT` input reads an `analog` tag truncated toward zero and clamped to -32768..32767, as the plc input latch does (the
device adds no conversion; NaN behaves as it does in the plc block). An `INT` output queues an integral double. A Modbus
holding register over such a tag needs `min-value`/`max-value` (SPEC 4.1 scaling) wide enough for the integers the program
writes; that is the config author's job.

## Round trip with studio

1. Build the program in studio's ladder dialog.
2. Export (the dialog's Export button, `GET .../programs/{program}/tc6`) to a `.xml` file.
   A second way is JSON. Put the diagram name and the program name in this address. Leave out the header when studio has
   no token. Then name the `.json` file in step 3.

   ```bash
   curl -fsS -H "Authorization: Bearer $TOKEN" -o name.json http://127.0.0.1:7654/api/diagrams/DIAGRAM/programs/PROGRAM
   ```
3. Copy it next to `config.xml` and add `<ladder><file>name.xml</file></ladder>` (and a `<map>` if tag names differ).
4. Restart `ferrofire field-device`, or let `ferrofire watch` do it: it hashes the firmware, the config and the file the
   config's `<ladder><file>` names (a relative path resolves against the config's directory), and restarts the device
   when any of them has the same new hash on two consecutive polls, logging `watch: restart: ladder changed`. The device
   restarts rather than hot-swapping, so timer and counter state is lost on a program change, and the first scan of the new program sends every `%Q` value once, even one that equals the stored value (0 at start), so the provider takes the new state of every output. A deleted or half-written
   ladder file hashes as absent; the restart waits for it to be stable, and a restart onto a missing file fails with
   the file name and backs off like any failed start.

An OpenPLC Editor project exported as PLCopen XML takes the same path (a studio export loads and runs on the real binary, checked by hand, but `tests/it_fd/fd_ladder.rs` deploys only JSON and the hand-written fixture). Modbus clients then read the `%Q` coils the device
serves (`tests/it_fd/fd_ladder.rs` drives start, high and stop over Modbus and compares the changes with a plc block).

## Not supported

Structured Text, IL, FBD and SFC bodies, function and function-block pous, online edit or forcing from the device, hot
swap, and more than one program per device.
