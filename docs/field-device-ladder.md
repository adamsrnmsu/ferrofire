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
`<program>` and `<map>` use the lowercase names). A file whose first word after comments and pragmas is `PROGRAM` is
Structured Text (usually `.st`), in the subset of [ladder.md](ladder.md). It holds one program, so any `<program>` is
accepted. A comment `(*` there that is not closed is an ST error too. Its names are lowercased too. An error in it names the file, the line and the column. Anything else is studio's program as JSON or YAML: a bare program, a
`programs:` map or a one-key map of name to program. Such a program may hold `st:` text in place of rungs. `<program>` picks the entry and is optional when there is exactly
one. A file the importer or `ladder::check` refuses fails the load with their message and the file name; an unknown or
ambiguous `<program>` lists the available names.

`tests/fixtures/tc6/start_stop_ton.xml`, which the field device tests deploy, is hand-written from memory of the PLCopen
schema. OpenPLC Editor did not save it. The importer is also tested on a file that OpenPLC Editor saved,
`tests/fixtures/tc6/openplc_blanchette_mit.xml` (`tests/tc6.rs`). No test deploys that file on a field device.

## Mapping variables to tags

A variable maps to the device tag of the same name, exact and case-sensitive on the name the program holds it under; a
`<map><var name=".." tag=".."/></map>` entry overrides that. There is no `%IX0.0`-to-point address convention. The
address only fixes direction: `%I` variables read tags, `%Q` variables write them. Internal variables (`%M` or no
address) need no tag and may not appear in `<map>`.

`%I` may read any known tag (provider-fed, protocol-written, or one a `<logic>` line or a `%Q` variable writes), and
several `%I` variables may share a tag. `%Q` may write a tag with an `<output>` point or a device-local tag. Client writes
to a `%Q` tag are not forbidden; the next scan overwrites them.

Startup refuses, with an error that names the variable and, for file problems, the file: no tag and no map entry; a
variable mapped to an unknown tag; a kind mismatch (`BOOL` needs a `binary` tag; `INT`, `REAL` and `TIME` an `analog` one); a `%Q` tag that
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

A `REAL` or `TIME` variable (`%ID`, `%QD`, `%MD`) also takes an `analog` tag. The input reads the value unchanged and
the output queues it unchanged. A `TIME` is a number of milliseconds. See [ladder.md](ladder.md#types-and-addresses).

## Round trip with studio

1. Build the program in studio's ladder dialog.
2. Export (the dialog's Export button, `GET .../programs/{program}/tc6`) to a `.xml` file.
   A second way is JSON. Put the diagram name and the program name in this address. Leave out the header when studio has
   no token. Then name the `.json` file in step 3.

   ```bash
   curl -fsS -H "Authorization: Bearer $TOKEN" -o name.json http://127.0.0.1:7654/api/diagrams/DIAGRAM/programs/PROGRAM
   ```
3. Copy it next to `config.xml` and add `<ladder><file>name.xml</file></ladder>` (and a `<map>` if tag names differ).
4. Restart `ferrofire field-device`, or let `ferrofire watch` do it. See the next section.

An OpenPLC Editor project exported as PLCopen XML takes the same path (a studio export loads and runs on the real binary, checked by hand, but `tests/it_fd/fd_ladder.rs` deploys only JSON and the hand-written fixture). Modbus clients then read the `%Q` coils the device
serves (`tests/it_fd/fd_ladder.rs` drives start, high and stop over Modbus and compares the changes with a plc block).

## Changing the program while the device runs

`ferrofire watch` hashes the firmware, the config and the file that `<ladder><file>` names (a relative path resolves
against the config's directory). It acts when a new set of hashes is the same on two polls in a row.

- Only the ladder file changed: the device keeps running. The watcher logs `watch: reload: ladder changed` and sends the
  device `SIGUSR1`. The device reads the file, checks it as at start, and swaps programs between two scans.
- The firmware or the config changed (also together with the ladder file): the watcher restarts the device. All state is
  lost.

A swap keeps variables, timers, counters and protocol sessions. The rules are those of a live program change in studio:
a value stays when its name and its type stay. A new variable starts as at load. A `%Q` tag that the new program no
longer writes keeps its last value.

A file that does not parse or fails a check (missing, a variable with no tag, a kind mismatch) is refused. The old
program runs on, and the device logs one line, `ladder: new program refused, the old one runs on:`, with the reason. The
watcher does not ask again until the file changes. If the device restarts later for another reason, it loads the file
that is on disk, so a bad file then fails the start.

The last line of a YAML program must be `...`, the YAML end marker, for a swap. A YAML file that is cut at the end of a
line can be a valid shorter program, and the marker shows that the file is whole. Without it the device refuses the file and
keeps the old program. JSON (which studio exports) and PLCopen XML need no marker, because a cut file does not parse. A
`.st` file needs none either: a cut file has no `END_PROGRAM` (or no `END_CONFIGURATION`) and is refused. A
start does not need the marker. Do not start a device while its program file is written.

The tags and point addresses come from the config only, so a ladder file cannot change them. To use a new tag, add it to
the config, which restarts the device.

A device with a ladder that runs without the watcher takes `SIGUSR1` too (`kill -USR1 <pid>`). A device without a
ladder, or a firmware that has no handler for the signal, ends on it. The watcher signals the process that it started.
If the firmware is a wrapper script, the script must `exec` the device. If it does not, the signal ends the script, the
watcher starts it again, and all state is lost.

## Not supported

Structured Text bodies in TC6 files, IL, FBD and SFC bodies, function and function-block pous, and more
than one program per device. No protocol or port of the device can edit the program or force a variable. To change a program
that runs, replace its file, as described above.
