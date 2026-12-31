# Studio reference

This page is the full reference. For a tour with screenshots, see the [Studio guide](studio-guide.md).

`ferrofire studio` serves a directory of block-diagram models (version 2 YAML, one `<name>.yaml` each) to a canvas and
to AI agents. It has three faces over one in-process workspace, so they cannot disagree:

- a JSON web API,
- a live event stream (server-sent events),
- an MCP server (streamable HTTP at `/mcp`, or over stdio).

The browser editor is built from `studio/web` (`make web`, Node on the host) and embedded in the binary by the next
`cargo build`. A binary built without it serves a short notice at `GET /` instead. The release binaries have the editor built in.

The editor has, in one place: a block canvas with live runs, a ladder-logic editor ([Ladder logic](ladder.md)), a hardware mode,
fifteen starter [templates](templates.md), six guided [lessons](#lessons) with a tutor, and suggestions. Each is described under its own
heading below. The API table in this page lists the core routes; the lessons, suggest and tutor routes are under their headings.

A diagram can also be run live: the model steps in real time on the server and its values stream over the same event
channel (see "Live run").

## Start it

```sh
ferrofire studio --dir models/            # http://127.0.0.1:7654, no auth
ferrofire studio --dir models/ --listen 0.0.0.0:7654 --token "$TOKEN"
ferrofire studio --dir models/ --mcp-stdio  # MCP on stdin/stdout, no HTTP listener
```

| Flag | Meaning |
|---|---|
| `--dir DIR` | where the diagrams live (default `.`); bundles go to `DIR/bundles/` |
| `--listen ADDR` | default `127.0.0.1:7654`; anything but a loopback address needs `--token` |
| `--token T` | required as `Authorization: Bearer T` on every API, MCP and event request (`?token=T` also works on `/api/events`, for `EventSource`) |
| `--base-x86-64 PATH`, `--base-aarch64 PATH` | the ferrofire executable to bundle into for that architecture; the running executable fills its own slot. Bundling needs a Linux (ELF) base: on macOS the running executable is Mach-O, so pass `--base-aarch64` and `--base-x86-64` with the binaries from a Linux [release archive](install.md) |
| `--range DIR` | load a SCEPTRE range (see [Range](#range)). Studio refuses to start if the directory has no hosts |
| `--range-connect` | connect the range at start, as the Connect button does. It needs `--range`. See [Range](#range) |
| `--range-allow-loopback` | let a range from `POST /api/range` name loopback addresses (`127.0.0.0/8`, `::1`). It is off by default, so that a POST cannot make Studio connect to its own host |
| `--mcp-stdio` | serve MCP on stdin/stdout instead of HTTP. There is no listener, so `--listen` is not checked and `--token` is refused |

!!! warning "Anyone who reaches the studio can edit models and start runs"
    The default address is loopback, with no token. To serve other machines, pass `--listen` with a non-loopback address and `--token`:
    the studio refuses to start without the token. See [Security](#security).

Diagram names match `^[a-z0-9][a-z0-9_-]{0,63}$`. Nothing is read or written outside `DIR`. Every accepted change is
written at once (temp file, then rename) and gets the next revision (1, 2, 3, ...); there is no save step.

## JSON API

Bodies and replies are JSON. Errors are `{"error": "..."}`; a revision conflict also carries `current`. POST, PUT and
DELETE need `Content-Type: application/json`.

| Method and path | Body | Returns |
|---|---|---|
| `GET /api/blocks` | | the block registry: type, `group` (`signal`, `control`, `power`, `frequency`, `ibr`, `water`, `industrial`, `hardware`), one-sentence `doc`, `about` (what it is, in plain words), `connects` (what it may be wired to), ports, params (each with a `label`, a `section`, a plain `help`, and where they apply a `unit`, what an `empty` field means and the `choices` it takes; the words are in `src/model/diagram/help.yaml`), and for `bus` a drawing hint `shape: "bar"` (absent on every other block) |
| `GET /api/diagrams` | | `[{name, rev, blocks, kind}]`; `kind` is `diagram` or `model` (a run-only model, `blocks` 0) |
| `POST /api/diagrams` | `{name, diagram?}` | `{rev}` |
| `GET /api/diagrams/{name}` | | `{kind: "diagram", diagram, rev, ports}`, or `{kind: "model", text, rev, dt}` for a run-only model (`dt` is null when the text has none); `ports` maps each block id to its ports (variadic inputs expanded) as `{name, dir, kind, optional}` (`kind` is `Signal`, `Electrical` or `Fluid`) |
| `PUT /api/diagrams/{name}` | `{diagram, base_rev?}` | `{rev}` |
| `DELETE /api/diagrams/{name}` | | `{}` |
| `POST /api/diagrams/{name}/ops` | `{ops, base_rev?}` | `{rev}` |
| `POST /api/diagrams/{name}/validate` | | `{issues}` |
| `POST /api/diagrams/{name}/simulate` | `{seconds, writes?, tags?}` | `{t, series, refused}`; 422 `{issues}` if it does not load, 400 for a bad request |
| `GET /api/diagrams/{name}/tags` | | `{tags: [{tag, kind, writable, min, max, refused}]}` in publish order, then the model's `input` tags (`kind` is `analog` or `binary`, infinite limits are `null`, `refused` says why a tag is not writable); 422 `{issues}` if the diagram does not load |
| `GET /api/diagrams/{name}/explain?tag=` | | `{text}` |
| `GET /api/diagrams/{name}/feeder` | | what is inside the feeder: `{name, vmin, vmax, source, buses, links, hung}`, see [Look inside a feeder](#look-inside-a-feeder); 404 if the model has no feeder |
| `POST /api/diagrams/{name}/bundle` | `{arch}` (`x86_64` or `aarch64`) | `{path, url}` |
| `GET /api/diagrams/{name}/devices/tags` | | `{tags}` as `.../tags`, only the tags an RTU can serve, see [Devices](#devices) |
| `POST /api/diagrams/{name}/devices/configs` | | `{configs: {device: config.xml}}`; 400 `{error}` naming the device and tag |
| `GET /api/templates` | | `[{name, title, category, form, description, source, try_first, needs_data}]` |
| `POST /api/templates/{template}/new` | `{name}` | `{rev, kind, notice}`; 404 no such template, 400 bad name, 409 name taken |
| `POST /api/import` | `{name, format, text}` (`py` or `m`) | `{rev, warnings}` |
| `GET /api/bundles/{file}` | | the executable |
| `POST /api/diagrams/{name}/run` | `{publish_ms?, hardware?}` | `{tags}`: starts a live run (see below; `hardware: true` drives the diagram's hardware blocks, see "Hardware mode"); 409 if it already runs or four are going, 422 `{error, issues}` if it does not load |
| `POST /api/diagrams/{name}/run/writes` | `{writes: [{tag, value}]}` | `{refused: [{tag, reason}]}`; 404 if not running; a run's tag list also holds `<plc>.force.<var>` and `<plc>.forceval.<var>` for every variable of a plc block, declared only when compiled for a run (not by `tags`, `check`, `bundle` or `simulate`), see [Ladder logic](ladder.md) |
| `GET /api/diagrams/{name}/run/history` | | `{tags, t, rows}`: the last 600 simulated seconds of the run, one row per time in `t` and one value per tag in each row (`null` where a tag had none), so a page that opens on a run draws its plot from before; a run with many tags keeps fewer samples over the same time (at most 500,000 values); 404 if not running |
| `POST /api/diagrams/{name}/run/clock` | `{speed?, paused?, step?}` | the `RunEvent` after it: sets the speed (0.1 to 50, 1 is real time), stops or starts the time, or with `step: true` stops it and takes one step; see [Speed and the past](#speed-and-the-past); 422 for a speed out of range or a run with hardware, 404 if not running |
| `POST /api/diagrams/{name}/run/look` | `{t}` | the `RunEvent` of the newest kept moment that is not after `t`; the run is paused; 422 with a reason if that moment is not kept, or for a run with hardware |
| `POST /api/diagrams/{name}/run/back` | `{t}` | the `RunEvent` after it: puts the run back to that moment and goes on from there; 422 with a reason as for `look`, or when the model cannot go back |
| `POST /api/diagrams/{name}/run/apply` | | `{rev}`: puts the saved ladder programs into the live run and keeps its state, see [Online edit](ladder.md#online-edit); 404 if not running; 422 while hardware is armed, when more than programs and block positions changed, or when the diagram does not load (with `issues`) |
| `POST /api/diagrams/{name}/run/disarm` | | `{}`: writes every hardware output its `safe` value and stops writing, the run goes on; 404 if not running |
| `POST /api/diagrams/{name}/analyze/power` | `{n1?, budget_s?}` | the power report of the live run, plus `n1` when asked, see [Analyze: Power](#analyze-power) |
| `POST /api/diagrams/{name}/analyze/fixes` | `{edits?, budget_s?}` | ranked fixes for each problem of the live power case, see [Analyze: Fix suggestions](#analyze-fix-suggestions) |
| `POST /api/diagrams/{name}/analyze/screen` | empty or `{}` | the DC N-1 screen of the live power case, see [Analyze: DC screen and branch sensitivity](#analyze-dc-screen-and-branch-sensitivity) |
| `POST /api/diagrams/{name}/analyze/sensitivity` | `{branch}` | the branch view of one branch, see [Analyze: DC screen and branch sensitivity](#analyze-dc-screen-and-branch-sensitivity) |
| `POST /api/diagrams/{name}/analyze/short_circuit` | empty or `{}` | the IEC 60909 short circuit currents of the live power case, see [Analyze: Short circuit](#analyze-short-circuit) |
| `POST /api/diagrams/{name}/analyze/pv` | empty or `{}` | the PV curve of the live power case, see [Analyze: PV and QV curves](#analyze-pv-and-qv-curves) |
| `POST /api/diagrams/{name}/analyze/qv` | `{bus}` | the QV curve of one load bus, see [Analyze: PV and QV curves](#analyze-pv-and-qv-curves) |
| `POST /api/diagrams/{name}/analyze/opf` | empty, `{}` or `{"mode": "ac"}` | the DC or AC optimal power flow of the live power case, see [Analyze: OPF](#analyze-opf) |
| `POST /api/diagrams/{name}/analyze/scenarios` | `{edits, tags?, seconds?}` | base, scenario and change of the live power case, or two offline traces, see [Analyze: Scenarios](#analyze-scenarios) |
| `GET /api/diagrams/{name}/analyze/scenarios` | | `{scenarios: [{edits}]}`, the saved list, empty when there is no file, see [Analyze: Scenarios](#analyze-scenarios); 422 if the file does not parse or has a bad edit |
| `PUT /api/diagrams/{name}/analyze/scenarios` | `{scenarios: [{edits}]}` | the list as saved; 400 if a scenario has no edit or an edit is not valid, an empty list removes the file |
| `GET /api/diagrams/{name}/safety` | | `{tags, blocks, rtus}`: the names that a rule can use, and the RTUs that a test writes through, see [Analyze: Safety](#analyze-safety) |
| `POST /api/diagrams/{name}/safety/prove` | `{rules, seconds}` | for each rule, the moments at which one write breaks it, see [Analyze: Safety](#analyze-safety) |
| `POST /api/diagrams/{name}/safety/margin` | `{event, limit, action, hmi_poll?, horizon?}` | how long there is to act before a limit breaks, see [Analyze: Safety](#analyze-safety) |
| `POST /api/diagrams/{name}/hardware/check` | | `{devices: [{block, endpoint, ok, note?, error?, outputs: [{port, safe}], watchdog, inputs: [{port, value}]}]}`: connects to each hardware block's device and polls it once; writes nothing. A `sel_ams` only has its port opened, and `note` says so |
| `GET /api/diagrams/{name}/run` | | the latest run event; 404 if not running |
| `DELETE /api/diagrams/{name}/run` | | `{}`; 404 if not running |
| `GET /api/runs` | | `[name]` of the diagrams that are running |
| `GET /api/diagrams/{name}/programs/{program}` | | the program as `{"<program>": {vars, rungs}}`, a file the field device reads with `<ladder><file>`; 404 no such program. Details: [Ladder in the field device](field-device-ladder.md) |
| `GET /api/diagrams/{name}/programs/{program}/tc6` | | the program as PLCopen TC6 XML (`application/xml`); 404 no such program. Details: [Ladder logic](ladder.md) |
| `GET /api/events` | | server-sent events |
| `GET /`, `GET /assets/{file}` | | the editor (or a short notice when none is embedded); no token needed, Host and Origin still checked. Any other GET outside `/api` and `/mcp` also serves the editor page |

Status codes: 400 bad name, body or op; 401 missing or wrong token; 403 foreign Host or Origin; 404 no such diagram;
409 exists, or stale `base_rev`; 415 not JSON; 422 the diagram does not load, or an `arrange` the layout cannot do.

### Edit operations

`ops` is a list of objects with an `op` field, applied in order and atomically (all or none):

`add_block {id, type, params?, at?, in?}` (`in` is the subsystem to put it in), `remove_block {id}` (also drops its wires; a subsystem goes with all that is in it), `set_params {id, params}` (`null`
removes a param), `set_disabled {id, disabled}` and `rename_block {id, to}` (both below), `move {id, at: [x, y]}`, `connect {from: "block.port", to: "block.port"}`,
`disconnect {from, to}`, `set_model {dt?, substeps?, params?: [[name, value]], publish?: [tag]}`,
`make_subsystem {id, title?, ids, in?, at?}`, `dissolve_subsystem {id}` and `rename_subsystem {id, title}` (see [Subsystems](#subsystems)),
`arrange {layout, ids?, in?, direction?, coords?}` (below), `set_devices {devices}` (replaces the RTUs and FEPs, see [Devices](#devices)), `set_program {name, program: {vars, rungs}}` (creates or
replaces the ladder program `name`, which must be a valid id: lowercase letters, digits and `_`, so a TC6 `pou` named
`Main`, or a variable or instance named `TON0`, fails `set_program` (`set_program` never renames); `import_tc6` folds TC6 names to lowercase first, so those load as `main` and `ton0`; never deletes one: to drop an abandoned program, `replace_diagram` without it). Program contents are not checked at edit time, only by `validate` and `import_tc6 {xml, into?}` (each `pou` with an LD body
becomes a program, as `set_program` would, its name and every name in it folded to lowercase because IEC identifiers ignore case; two names that differ only in case are refused; `into` names the program to set when the file has exactly one LD pou, and fails otherwise; with `into` the pou name is not checked, because the program takes the `into` name; a bad file fails the whole edit). `GET /api/diagrams/{name}` carries
`programs`. `validate` reports a program no `plc` block names as an issue with `severity: "warning"` (no block); the
model still loads. Errors have no `severity`.

Ops check structure only (known type, wire ends that exist, direction and kind that fit, one driver per input), so a
half-built diagram is editable; `validate` checks that it loads. Without `base_rev` the last write wins; with a stale
`base_rev` the edit is refused with 409 and the current revision (over MCP the tool error is the same JSON,
`{"error": "...", "current": N}`). An edit is computed on a snapshot taken under the workspace lock and committed
under it again, so a slow `arrange` never blocks other calls; if the diagram changed in between, the edit is
refused with the same 409 when `base_rev` was given; without `base_rev` it is redone on the new snapshot (up to 5
times), so last-write-wins holds. A file that does not parse on disk refuses every edit and `replace` until it is
fixed or removed.

`set_params` on a variadic block (`sum`, `product`, `and`, `or`, `expression`) whose ports shrink (fewer `signs`,
a smaller `n`) also removes the wires to the ports that are gone. `set_model` takes `substeps` from 1 to 10000.
Deleting a diagram whose file is already gone succeeds. A diagram whose file on disk was changed by hand is picked
up before an edit; one that does not parse refuses every edit and replace (400, naming the parse error) until the file
is fixed or removed, so an edit never saves over the user's hand edit. Changes on disk are noticed by mtime and size.

### Subsystems

A subsystem is a box that groups blocks on the canvas, to keep a big diagram readable. It is a label and nothing more: the
solver ignores it, and no tag, value or id changes when you make one or take it away. A diagram without one is stored as
before. In the file:

```yaml
version: 2
dt: 0.1
subsystems:
  - {id: pump_house, title: Pump house, at: [320, 120]}
  - {id: spare, in: pump_house, at: [0, 200]}   # a box in a box
blocks:
  - {id: pump, type: pump, in: pump_house, at: [40, 60]}   # `at` is the place inside the box
```

A box and a block never share an id. `validate` refuses a box that is not there, an id used twice and a box that is in itself.

`make_subsystem {id, title?, ids, in?, at?}` puts `ids` (blocks and boxes of one canvas) in a new box; `at` is their top-left
corner when left out. With `ids: []` it makes an empty box in `in`. `dissolve_subsystem {id}` takes a box away and puts what was in
it back where it was. `rename_subsystem` changes the title only (80 characters at most). `move` and `remove_block` take the id of a box too.

In the editor:

1. Pick blocks with Shift and a drag, or with Shift and clicks.
2. Right-click one of them, choose **Make a subsystem** and give it a name.
3. Double-click the box, or press **Open** on it, to go in. **← Back** and the names above the canvas bring you out.

Each wire over the edge of a box makes a port on it with the name of the port inside, such as `pump.flow`. Drop a wire on the box, or
drag one from its **+**, and a list of the free ports inside that fit opens. Inside a box, a port that is outside is a name on the edge of the
canvas. Duplicate and Copy take the whole box with the wires in it, and the copies get fresh ids. **Take the box away** keeps the blocks, Delete
removes them. In a run the box shows the worst that is inside: a fault, then an open breaker, then a forced value. Validate and Explain say where
a block is, as `Pump house › pump`.

### Arrange

`arrange {layout, ids?, in?, direction?, coords?}` lays blocks out automatically and rewrites their `at`, once, in the
edit's single revision; nothing re-lays out later. `layout` is `one_line`, `layered`, `flow`, `geographic`,
`subsystem` or `force`. `layered` puts inputs left and outputs right (`direction` `lr`, the default) or top to bottom
(`tb`); separate pieces of the diagram sit side by side, left to right in block order. `ids` arranges only those
blocks, which keep their old top-left corner, and the rest stay put (an arranged block is pushed clear of them).
It works on one canvas: the inside of the subsystem `in`, or the outer canvas without it, where a subsystem counts as one block.
Sizes: a block is 160 x 64, a subsystem 200 wide and 60 high plus 20 for each row of ports (an input and an output share one), a `bus` a bar 24 high and `max(160, 120 * wires on bus.t)` wide, the grid 20, gaps 80
between columns and 60 between rows. The layout does not need a valid diagram: wires that do not resolve are ignored.
It is deterministic.
`flow` is `layered` over the fluid graph (each link's `a` upstream of its `b`), with signal blocks above the block they
drive and below the block they read. `geographic` needs `coords`, a map of block id or bus `number` to `[x, y]`: they are
scaled to fit 4000 x 3000 keeping the aspect ratio (y up), blocks without coordinates sit next to the block they are
wired to, and the rest go in a column to the right; a non-finite coordinate or no match is a 422. `subsystem` lays grid
(`power`, `frequency`, `ibr`), plant (`water`) and controls (everything else) out as `one_line`, `flow` and `layered`, left to
right, 200 apart. `force` is Fruchterman-Reingold from the current positions and refuses more than 2000 blocks.

`one_line` draws power diagrams: one row per voltage level (`base_kv`, high first) and distance from the unit
buses, where a unit is a generator or a forming inverter (the slack, else the lowest `number`, when an island has none). Generators and forming inverters sit above their bar, loads below,
lines and transformers at the midpoint of their buses in the band under the upper one, a breaker 20 to the right of
the line its `on` names. Rows are 396 apart and, unlike the other layouts, their y values are not snapped to the grid.
Blocks that are not part of the network go to the right, laid out as `layered` (`direction` does not apply).

The reply is `{rev, moved}`: `moved` lists `{id, from, to}` for each block that changed (`from` is `null` for a block
that had no position), and is present only when an arrange ran. Replaying `moved` as `move` ops with the arrange's
`rev` as `base_rev` undoes it.

Errors (422 over HTTP, a tool error over MCP; the message is in `error`): `unknown block `zz` in ids`, `coords only
apply to the geographic layout`, `unknown layout `x` (use one_line, layered, flow, geographic, subsystem, force)`.
A malformed field (`"direction": "up"`) is a 400 as for any op. A stale `base_rev` is the usual 409.

### Events

`GET /api/events` sends `change`, `deleted` and `error` events, each with the `Event` JSON as data (`name`, `rev`,
`kind`, `form`, `diagram`, `ports`, `error`, `text`, `dt`), and `resync` (no data) when a slow reader fell behind and should reload everything.

The `text` and `dt` fields are set only for a run-only model. The same stream carries `range` events when a range is connected (see [Range](#range)).

### Live run

A live run compiles the diagram as it is when started and steps it on its own thread at its `dt` of wall clock, or faster or
slower (see [Speed and the past](#speed-and-the-past)), until it is stopped, its diagram is deleted, or the server exits. Closing the browser does not stop it.
There is one run per diagram and at most four at a time. Editing the diagram during a run does not change the run, until you apply ladder program changes with
[Apply to run](ladder.md#online-edit).

While a run goes, `/api/events` also sends `run` events, every `publish_ms` of wall time (default 100, clamped to 50..=1000, and
rounded to a whole number of steps), and at once after a change of its clock or a write to a paused run. The data is a `RunEvent`: `name`, `rev` (the revision the run steps: its start, or the last apply), `t`
(simulated seconds), `step_ms` (the longest step since the last event), `overruns` (steps so far that finished after
their deadline plus `dt`), `values` (every listed tag, binary as 0 or 1), `ports` (every block output port keyed
`block.port`; an `input` block's port holds its tag's value), `hardware` (`off`, `armed` or `disarmed`, see "Hardware mode"), `ladder` (what each `plc` block shows live, see
[Ladder logic](ladder.md#editor-and-live-view); the key is absent when no block is a `plc`), `ripple` (see below), `clock` (see [Speed and the past](#speed-and-the-past)) and `stopped`. The final event of a run has `stopped` set
to `stopped`, `deleted` or `error: ...` (a panic, or a value that is not finite). `resync` is sent to a reader that
fell behind, as for diagram events.

For 8 seconds of wall time after a write that changed a value, the event also holds `ripple`: `{tags, cause, effect}`.
`tags` are the tags the write changed. `cause` are their blocks: the block a tag names, the block behind a power device
(`branch-1_7-8.active`), or an `input` block and the device it drives. `effect` are the blocks downstream whose own
outputs moved since the write. Downstream means along signal wires, both ways along electrical wires and pipes, between a
block and the block a parameter names (a breaker and its line), and between the system frequency and each generator. Moved
means by more than 1% for a voltage or a frequency and more than 5% for anything else; angles, synchronism checks and
ages do not count, because they move all the time. A load also counts when its bus goes dark or comes back. A block that
moved stays in `effect` until the 8 seconds are over, and a new write starts over. It compares values from before and
after the write, so on a plant that moves by itself a block can be listed that would have moved anyway.

Writes are checked one by one, by the tag's kind, writability and limits (`tags` lists them, and `start` returns the
same list). An accepted write is applied before the next step, or at once when the run is paused. A refused one comes back in `refused` with its reason;
the others still apply and the run goes on.

#### Speed and the past

Each step is `dt` long at any speed, so a run gives the same numbers at 0.1x and at 50x. Only the wall time between two steps
changes. A change of speed starts from the current step: steps that were late before it are not made up for. `overruns` counts the
steps that ended after the next one was due at the speed asked for.

The `clock` of a `RunEvent` holds `speed` (as asked for), `reached` (measured over about the last second; less than `speed` when
the computer cannot keep up), `paused`, `from` (the oldest moment that is kept, `null` when none is), `no_back` (why the model cannot go back,
else `null`) and `locked` (why the run has to stay at real time, else `null`).

A run keeps one checkpoint per simulated second for the last 600 seconds, in at most about 64 MB. A model too big for that keeps
fewer seconds. `look` reads a checkpoint and changes nothing but the pause. `back` puts the model back to it: values, integrators,
timers, the power solver and transport lines are as they were, waiting writes are dropped, and what came after is forgotten. The
same writes from there give the same numbers again. A model with a distribution feeder, a HELICS section or hardware blocks can be looked
at but not put back. Applying a ladder program starts the past anew.

A run that was started with hardware stays at real time, armed or disarmed: `clock`, `look` and `back` answer 422 and it keeps no past.

`time_scale` in the head of a diagram says how many seconds the model's own clock moves per second of the run, for a model that is
built to run faster than the real plant (`net1`: 360, one hour in 10 s). It is above 0, and the solver does not read it. Studio shows it next
to the speed.

Disk is polled once a second. A file changed by hand, or by another studio process, is reloaded and broadcast. A file
that no longer parses keeps the last good diagram in memory and sends an `error` event; it is never overwritten.

### Disabled and renamed blocks

`set_disabled {id, disabled}` writes `disabled: true` on the block in the YAML. The field is left out when the block is
enabled. The file keeps a disabled block and its wires, but every compile (validate, run, simulate, tags, explain,
bundle) leaves them out, and drops a `publish` entry that only a disabled `output` block had. A block that loses a
required input this way gets the usual "not connected" error. The wire still holds that input, so delete the wire before
you connect another block there. Lesson checks do not count a disabled block.

`rename_block {id, to}` changes the block id, its wire ends, a breaker's `on` that names it, and each `tag` or
`publish` entry that is `id.port` (a port of that block) or `id.fault`. Other tags keep their text. Files outside the
diagram (lesson checks, saved scenarios, a bennu subscriber) still use the old names. A taken or invalid `to` is
refused and nothing changes.

## Editor

Open `http://127.0.0.1:7654/` (with a token: `http://host:7654/?token=TOKEN`). The page reads `?token=` once, keeps it in
`sessionStorage`, removes it from the address bar and sends it as `Authorization: Bearer` on every request (as `?token=`
on the event stream). The page and its files need no token; the data does.

It has one screen, in two states:

- **Editor.** A palette of every block type (grouped, searchable, drag or click to add), the canvas (zoom and fit buttons, and a
  map from 20 blocks up; a diagram too big to read whole opens on its middle, and the fit button shows all of it), and an inspector for
  the selected block (parameters, ports, and Explain for its tags). Double-click a block (or focus it and press Enter) to select it and
  land on its parameters: the inspector scrolls the Settings into view and focuses the first field, closing Tutor or Lessons if
  they covered the inspector. A block with 9 or more parameters (a sensor has 11) gets a **Find a setting** box (words must all
  appear, any case, plain text; it searches the name, the label, the group and the help of each, and the read-only fault tag line); an empty filter shows every row. Parameters stand in groups that fold. In a long list a group with nothing set and nothing needed starts folded. A field that takes
  only a number refuses other text: nothing is saved, the field goes back to the stored value and a message says why. A field that
  also takes an expression saves the text, and validation checks it. The canvas does not
  zoom on a double-click. During a live run the inspector is the live panel, so a double-click only selects and says "Stop the run to
  edit parameters." A `feeder` block opens its inside on a double-click or Enter instead, also in a run (see [Look inside a feeder](#look-inside-a-feeder)).
  Right-click a block (or focus it and press the ContextMenu key or Shift+F10) for a menu: Look inside (a `feeder` or a [subsystem](#subsystems)), Make a subsystem, Edit parameters (the same as a
  double-click), Edit ladder (a `plc` only),
  Duplicate (same type and parameters, a fresh id that raises a trailing number, 160 px down and right, no wires; a
  duplicated `plc` gets its own copy of the ladder program), Rename (a box for the new id: Enter applies, Escape
  cancels, a refused id shows why), Copy, Copy id, Disable or Enable, and Delete (the same ops
  as the Delete key). With several blocks selected the menu shows Duplicate, Copy, Make a subsystem, Disable or Enable and Delete, and
  acts on all. A disabled block is drawn dashed and faded with the word "disabled", and its wires are faded. It closes on Escape (focus returns to the block), an outside or pane click, or a pan or scroll, and
  is moved to stay inside the window. During a live run it behaves as the keyboard does: Delete and Duplicate still edit the saved
  diagram (the run uses the model compiled at its start). When the diagram has a `plc` with a program, the header has a **Ladder**
  button after Simulate (one plc opens its ladder directly, several open a list), and every `plc` block has a small ladder button of its own
  (`Edit ladder <id>`); during a run these open the dialog too, and edits wait for [Apply to run](ladder.md#online-edit).
  Every canvas action is one `ops` request carrying
  `base_rev`. **Undo** and **Redo** in the header (Cmd or Ctrl+Z, and with Shift, or Ctrl+Y) step your own edits of the open diagram, one
  request at a time, up to 50 back. An undo puts the whole diagram back as it was, so an edit from elsewhere ends it: the
  buttons go grey, and the next edit of yours starts a new list. The list is in the page, so a reload clears it. In a text field and in the
  ladder dialog these keys are the field's or the dialog's own. An edit made elsewhere (an agent over MCP, a file changed by hand) appears on the canvas with an "Edited
  elsewhere" toast; a stale edit of your own is answered with "changed elsewhere, reloaded". The Arrange menu runs the
  `arrange` op (with two or more blocks picked it arranges only those), fits the view and leaves an "Arranged N blocks.
  Undo" toast for 30 seconds; Undo replays `moved` with the arrange's `rev` as `base_rev`, and says "Can't undo: the
  diagram changed since it was arranged" if anything was edited meanwhile. A `bus` is drawn as a bar, and Show
  kinds draws one labelled frame per block group from the current positions (a view; nothing is stored). Validate shows the issues
  as a pill and a red outline on the block. Simulate opens a drawer: seconds, timed writes and tags in, plots out, with
  any refused writes listed. The Tags picker (here and in the live panel) has a filter box: type words (all must appear, any case) to narrow the list, and use `*` for any text and `?` for one character to match a whole tag (`*.active`, `bus-?.voltage`). **Select shown** plots the matches. One plot holds 24 number tags and 200 on/off tags, counting those already picked; with more than that shown the button is off, and a note says how many there are and offers a filter that fits. The group select starts with the on/off tags that flipped in the plot and all on/off tags. **Clear** unchecks all, **Picked only** lists the checked ones (the list draws the first 200 matches), and Escape clears the filter then closes the picker. The picked tags of the live plot are kept for the browser tab, over a reload. On/off tags are drawn as lanes, one under the other: a band while on, a thin line while off, the state now in words, and the ones that flipped first. The Normalize select (also in both drawers) shows the analog plot as None, Percent of rating (the absolute value over the `mva_max` tag of the same block, else its `mw_max`, and a tag with neither is left out and named under the plot), Change from start of plot, Scale 0 to 1 (each line on its own range) or Absolute value. The axis title names the unit. Bundle builds the executable for an architecture and downloads it; Import reads a Python or
  MATLAB case. A selected `plc` block has an Edit ladder button: a wide dialog that draws the block's program as a
  textbook ladder in SVG. Both power rails, rungs numbered `Rung 001...`, contacts as `-| |-` (a slash for normally
  closed), coils as `-( )-` with `S` or `R` inside, right-aligned to the right rail, parallel branches stacked and joined
  by vertical connectors, and boxes with named pins for timers, counters, compare, move and math. Over each element
  go the variable's description (only when it has one), its tag and its address; a missing field omits its line. A program
  with shapes the editor would not make (a coil mid-rung, an empty leg, a parallel in a parallel) is drawn as stored.
  Under the drawing a status line and an "Advanced: JSON" disclosure hold the program as text; Apply sends it as one
  `set_program` op with the open `rev` as `base_rev`. A parse error, a refused program or a 409 shows in the dialog and
  changes nothing. An "Advanced: Instruction List" disclosure above it shows the program as text that you can
  edit: the drawing follows as you type, and its Apply saves the rungs as one `set_program` ([ladder](ladder.md),
  Instruction List). The drawing is edited by clicking ("Editing the ladder", below). While a run is live the inspector's
  live panel has a View ladder button per `plc` block, and the same dialog shows the power flow of the run's `ladder`
  map: energized wire is a thicker accent stroke, a true contact a heavier symbol, a lit coil a filled body, a timer's
  `ET n ms` and a counter's `CV n` under its tag; an event with no key of the block lights nothing. The drawing is the
  saved program. While it differs from the program the run steps (`state.runPrograms`, taken when the run's revision is
  the open one), the dialog shows "Pending changes" with **Apply to run**, and no power flow and no forcing. A page that
  joins a run after the diagram changed cannot know what the run steps, so its banner says the run may have older
  logic. A refused apply shows its reason in the banner.
- **Phone.** At 700 px wide and below, the header is two rows at most. The diagram picker, the issue label, Run live or
  Stop and Range stay in it. The other buttons are under **More** (Escape or a tap outside closes it). Hardware mode stays
  next to Run while it is on. The palette, the canvas and the side panel stack, and the page scrolls down, not sideways.
- **Live run.** Run live starts a run (see "Live run"). The inspector becomes a list of switches and number inputs, one
  per writable tag, plus an event log of writes and refusals. A switch is blue when on and gray when off, with its state in
  words (`closed` or `open` for a `.closed` tag); red is for faults and errors. Blocks show their output values, and rolling plots fill
  the drawer. After Stop the plots stay as **Last run** until you close them, open Simulate, start a run or open another diagram. Reloading the page, or opening it from another browser, finds the run still going, with Stop. A reload opens the diagram that the tab had open (`ferrofire-open` in `sessionStorage`), unless the link names one.

  **Copy** (or Cmd or Ctrl+C) keeps the picked blocks, where they sit, the wires between them, their `disabled` flag and
  the ladder program of a `plc`. **Paste** (Cmd or Ctrl+V, or right-click the empty canvas) adds them with fresh ids at
  the pointer, or in the middle of the canvas, as one undo step. The copy stays while the page is open, also after you
  open another diagram. These keys do nothing in a text field, in a dialog or while text is selected.

The ◐ button switches between light and dark. The page follows `prefers-color-scheme` until you press it; after that the
choice is kept in `localStorage` (`ff-theme`).

The editor holds no block semantics: types, groups, ports, parameters, tags and issues all come from the API. How the editor is tested, and how to take its screenshots, is under [Editor tests and screenshots](#editor-tests-and-screenshots).

### Editing the ladder

The Edit ladder dialog edits the drawing itself. A selection is an element or a slot (a gap, or an empty rung or leg);
click one, or move with the arrow keys (left and right in drawing order, up and down between legs and rungs; shift
extends over a series). The toolbar inserts NO and NC contacts, coils, set and reset coils, TON/TOF/TP, CTU/CTD,
compare, move and math at a selected slot or after a selected element (with nothing selected, at the end of the last
rung); the tools that name a variable open a tag picker, a combobox over names, addresses, descriptions and (for
reads) timer and counter members such as `t1.Q`, `t1.ET`, `c1.CV`; a coil's picker offers outputs and internals only.
"New tag…" asks for name, BOOL, INT, REAL or TIME, input, output or internal, address (proposed: the next free `%IX` or
`%QX` for BOOL, `%IW` or `%QW` for INT, `%ID` or `%QD` for REAL and TIME) and description, and the new variable and the
element go in one `set_program`. A timer's preset field takes milliseconds or the name of a `TIME` variable. A counter's takes a count or the
name of an `INT` variable. The form
has no initial value: set `init` of a `TIME` preset variable in "Advanced: JSON". Branch (`b`) wraps the
selected series in a parallel and selects the empty second leg; Add leg (`l`) appends a leg to the enclosing parallel;
Delete (Delete or Backspace) removes the element or an empty leg, a leg left empty goes, and a parallel with one leg left
flattens. Add, delete, up and down move whole rungs; the last rung is replaced by an empty placeholder so a program is
never undrawable. Presets, operands, comparison and math operators, a counter's reset and a contact's or coil's tag, and a contact's Edge (none, `p` or `n`, drawn as a P or N letter) edit
in a field row under the drawing (Enter or leaving the field sends it; Enter on a selected element focuses it). Enter on a
slot opens the picker, Escape closes it, then clears the selection, then closes the dialog.

Every gesture is one `set_program` with the open `rev` as `base_rev` through the store's `edit`, so a 409 and the
server's answer show in the status line (a live region) and the drawing keeps the stored program. The editor refuses
what the server would (`mirrorCheck` in `ladderEdit.ts` copies the rules of `ladder::check`) and the textbook shape: a
coil ends its rung or branch and nothing follows it, no write to an `%I` variable, no instance name clash; the message
shows in the status line and nothing is sent. Undo and Redo step one gesture and live in the dialog (they resend the
previous program; the store has no general undo) so they are gone when it closes. You can edit while a run is
live: the changes wait until you press **Apply to run** (see [Online edit](ladder.md#online-edit)). During a run a click
on a contact or coil symbol forces it, so select it by a click on its tag text above the symbol, or with the keyboard.
While changes are pending, a click selects as usual. Keys and buttons stop at the dialog so Delete does not delete the block on the canvas behind it. Slots at the edge
of a branch can lie on top of each other (the one before a parallel and the first of its legs); a click takes the top
one, the arrow keys reach both.

While a run is live the same dialog forces variables: click a contact or coil to force it to the opposite of its reading,
click a forced one to flip the forced value, click the `F` beside it to release it, or press "Clear all forces". A set or
reset bit, a MOVE or MATH target while its box does not write, or a variable that no rung writes keeps the forced value
after the release. With the keyboard, Tab reaches each contact, coil and `F`, and Enter or
Space does what a click does. The live panel counts the forces that are on and clears them all. While Analyze, Tutor,
Lessons or the Range view takes its place, the count and the button show above the page. A run that drives hardware takes no new force (see [Ladder logic](ladder.md)). The toolbar also has Import (a TC6 `.xml` file, one `import_tc6` op; on a
refusal the dialog shows `<file> is outside the supported ladder subset: <importer message>` and nothing changes; a file
with one LD pou replaces the program the dialog shows, which the block runs, and Undo restores it; a file with several
opens the first and the status line says which program the block runs and how to switch) and Export (downloads `<program>.xml`).

## Power ports and islands

Ports added with islands (all read-only outputs):

| Block | Port | Meaning |
|---|---|---|
| generator | `island` | its island number: 0 off or dead, 1 the reference island, 2 and up the other energized islands |
| generator | `dw`, `hz` | speed deviation (pu) and frequency of its island, from the `system_frequency` block; 0 with no such block |
| line, transformer, breaker | `sync_angle` | degrees, wrapped to (-180, 180]: bus angle at the `a` end minus the `b` end while the branch is open between two different energized islands, else 0 |
| line, transformer, breaker | `sync_slip_hz` | frequency of the `a` island minus the `b` island under the same condition, else 0 (0 with no `system_frequency`) |
| line, transformer, breaker | `close_angle` | the `sync_angle` the branch had when it was last closed; 0 until then |

A breaker's ports are those of the branch it names.

The island rules (tested against a brute-force reimplementation and PYPOWER per island in `tests/verify_islands.rs`):

1. An island is a set of in-service buses joined by closed (in-service) branches; type-4 buses are out of the network.
2. An island holds a unit when it has an in-service generator or grid-forming inverter on a reference or PV bus. Every island with a unit stays
   energized and is solved on its own; the rest are dead.
3. Dead-bus convention: a bus in a dead island, or out of the network, reads `VM = VA = 0`; every branch with a dead end,
   or open, reads zero flow; a generator on a dead bus reads zero `PG` and `QG`.
4. Island 1 is the reference island. When a grid splits it is the most loaded island (sum of bus load, summed in bus
   order), ties by the in-service `pmax` sum, then the lowest bus row. While it stays split and that island keeps a unit it
   stays island 1 even if load moves to the other, so the system frequency never jumps between islands. The other
   energized islands are numbered 2 and up by their lowest bus row. An unsplit grid is island 1 and publishes what it
   always did.
5. The reference bus of an island is its slack if that has an in-service unit, else the bus of its largest in-service unit
   (by `pmax`, ties the lowest bus, then the lowest generator row). Its angle is the one in the case data.
6. Each unit carries a speed and a phase angle state; units in one island share a speed. A unit that is out of service
   follows the speed and angle of the island its bus is in, so it rejoins without a step.
7. Per-island angle offset: the published bus angles of an island other than 1 move by that island's angle minus island 1's.
   That offset is accumulated phase, not wrapped, so while split those `bus-N.angle` values keep growing (about 360
   degrees per Hz of slip per second) and only `sync_angle` is wrapped to (-180, 180].
8. When two islands join, the units' speeds and angles are pulled together with time constant `max(0.1, 2 * dt)` seconds,
   so the merged frequency settles to the inertia-weighted mean instead of jumping: after 5 time constants about 0.7 % of
   the gap is left, after 11 it is below 1e-6 pu for a gap of 0.0166 pu (1 Hz).

The `system_frequency` block's own outputs and AGC report island 1; each governor follows the island of the unit it drives. Not modelled: swing between machines
inside one island, and the shock of closing out of phase (`close_angle` only records it).

Writes to a generator's `mw`: the slack unit's `mw` (the first unit on a slack bus, `generator-1_bus-N.mw`) is
read-only in every model, and a write is refused with "slack generator, its output is the power-flow balance". The
refusal is fixed at load and never depends on run time: a unit that is only an island's reference while split keeps a
writable `mw`, a write to it is acknowledged, and the solver then overrides it with the island's balance. A wired `p_set` refuses the write as before.

The machine equations are RK4 (measured order 3.86 on a damped oscillator, `tests/verify_dynamics.rs`), but the network is
solved once per step and the `toward` states (rate limits) are held at their start-of-step value inside the RK stages, so
the coupling to the power flow is first order in `dt`. Measured on `data/models/ieee9.yaml` with unit 3 tripped at 1 s and
run to 20 s against a run at dt 0.003125: the largest frequency error on a 0.1 s grid is 3.93e-4 Hz at dt 0.1, 1.90e-4
at 0.05, 8.85e-5 at 0.025 and 3.79e-5 at 0.0125 (fitted order 1.12); the nadir (59.439 Hz) is off by 3.81e-4 Hz at dt 0.1 (the test pins both below 4.33e-4 Hz). First order is the measured end-to-end order of the whole run, which also includes the zero-order-hold and the time-constant blocks; the rate-limit part is isolated by the separate `toward` test.

## Feeder block

The `feeder` block (power group) runs an unbalanced distribution feeder from a feeder file, the same one `power: {feeder: PATH}` takes (see [Feeder models](model-format.md#feeder-models)).

| Param | Meaning |
|---|---|
| `file` | the feeder file, a relative path inside the diagram's folder. Required. `..` and absolute paths are refused. A symlink in the folder is followed, even to a file outside it. |
| `vmin`, `vmax` | voltage limits of the feeder report, in per unit. Defaults 0.95 and 1.05. |
| `max_interval` | the longest time between two solves, in seconds of model time. Default 1. |

- The diagram publishes the feeder's own tags, under the same names as a run-only feeder model. The tags of `output` blocks come first.
- The block has no ports. A feeder has too many tags for ports, and an expression cannot name a model tag. No block in the diagram can read or drive the feeder. Read and write its tags from outside, as with any tag.
- A diagram has one `feeder` block. It cannot share a diagram with a `bus`, `line`, `transformer`, `breaker`, `generator`, `load` or `inverter` block. Other blocks can be there.
- A bundle carries the feeder file with the diagram.
- A run in Studio is refused above 50,000 tags, as for a run-only model. The file is read each time the diagram is checked.

### Look inside a feeder

**Open** on the block, a double-click, Enter, **Look inside** in its menu or in the inspector, and **Look inside the feeder** on a
run-only model show the parts of the file in place of the canvas. [The guide](studio-guide.md#look-inside-a-feeder) has the steps.

`GET /api/diagrams/{name}/feeder` gives the parts. It reads only the feeder file, so it needs no run and no model build:

| Field | Meaning |
|---|---|
| `name`, `vmin`, `vmax` | the name in the file, and the voltage limits of the diagram |
| `source` | the index of the bus that the supply feeds, or `null` |
| `buses` | `[{name, kv, phases}]`. `kv` is line to neutral. The voltage tags are `bus_<name>.voltage_mag_p1` and on, one per entry of `phases` |
| `links` | `[{kind, device, from, to, phases, on, winding}]`, one per pair of buses that an element joins. `kind` is `line`, `switch`, `transformer`, `regulator`, `reactor` or `capacitor`. `device` is the first part of its tags, `from` and `to` are indices of buses, `on` is the state in the file, and `winding` is the one with the tap of a regulator |
| `hung` | `[{kind, device, bus, kw, kvar, on}]`: a `load`, `capacitor` or `reactor` on one bus, with the power in the file |

It answers 404 for a model with no feeder, and 422 with the reason when the file cannot be read. For a template whose data is
not here yet, the reason names the command that gets it.

- The page draws a tree from the supply. A switch that the file has open does not decide where a bus goes, and is drawn as a tie. The file has no
  coordinates, so the picture is not a map.
- The colour of a bus is its phase that is furthest from the middle of `vmin` and `vmax`. A phase at 0 counts only when all of them are at 0:
  then the bus is `dark`.
- Above 300 buses the page draws the 300 nearest to the bus that you look for. It opens the IEEE 8500 feeder (4,876 buses) this way. That
  feeder has too many tags for a run in Studio, so it has no live values.
- Nothing inside can be edited. A switch, load or tap changes with a write to its tag, from Live controls or from outside.

## IBR blocks

The `ibr` palette group (inverter-based resources). `pv` and `wind_turbine` are closed-form expressions with no state;
`sun` has no state either; `battery` has one state of charge; `inverter` has two lagged states (P, Q), or four in `mode: wecc` (`ip`, `iq`, `vf`, `pord`; the plant voltage loop adds `vflt`, `qflt` and, with `ki`, `qi`). Powers are MW; the DC wire is an ordinary signal wire carrying MW.

| Block | Ports | Params |
|---|---|---|
| `pv` | in `g` (W/m2), `t_cell` or `t_amb` (degC, optional); out `p_dc`, `p_avail` (same number), `status` | `kwp` (kW), `gamma` (-0.004 per degC), `noct` (45) |
| `wind_turbine` | in `v` (m/s); out `p_dc`, `p_avail` (same number), `status` | `cut_in`, `rated_speed`, `p_rated_mw`, `cut_out`; or `curve_v` and `curve_p` with `cut_out`; optional wake: `upstream`, `spacing_m`, `rotor_m`, `ct`, `wake_k` (0.075); literal numbers |
| `battery` | in `p` (MW, discharge positive); out `soc` (0 to 1), `p_dis_avail`, `p_chg_avail` (MW), `status` | `e_mwh`, `p_dis_max_mw`, `p_chg_max_mw`, `eta_rt` (0.9), `soc_min` (0), `soc_max` (1), `soc_init` (0.5) |
| `sun` | in `hour` (local standard time, h), `dni`, `dhi` (W/m2, optional); out `g`, `dni`, `dhi` (W/m2), `cos_zenith`, `cos_aoi` | `lat`, `lon` (degrees, north and east positive), `day` (1 to 366), `utc_offset` (0 h), `tilt` (0), `azimuth` (180), `albedo` (0.25); literal numbers |
| `inverter` | terminal `t` (a `pq` bus; `pv` or `slack` when forming); in `p_dc`, `p_set`, `p_hi`, `p_lo`, `q_set`, `enable` (all optional); out `p`, `q`, `p_avail`, `p_curt`, `status`, `hz`, `v` | `mbase` (MVA), `pmax` (1), `pmin` (-1), `qmax` (1), `qmin` (-1) in pu of `mbase`, `tg` (0.02 s), `priority` (`p`), `dc_limit` (`lagged`), `rrpwr`, `rrpwr_dn` (pu of `mbase` per s; numbers, not expressions), `vv_v`, `vv_q`, `fw_db_hz`, `fw_k`, `uf_db_hz`, `uf_k`, `olrt` (s, off by default), `mode` (`following`, `forming` or `wecc`; see [WECC-style control mode](#wecc-style-control-mode) for its params), and for `mode: forming` `h_v` (s), `droop` (0.05), `v_set` (1.0) |

`pv`: `p_dc = kwp/1000 * (G/1000) * (1 + gamma * (Tcell - 25))`, with `G` and the temperature factor each floored at
0. `Tcell` is `t_cell` if wired, else `t_amb + (noct - 20) / 800 * G`, else 25. `status` is 1 while `G > 0`. `gamma`
-0.004 and `noct` 45 are typical crystalline-silicon values and are unverified (no datasheet was read).

`wind_turbine`: 0 below `cut_in` and at or above `cut_out` (hard cut-out, no hysteresis); `p_rated_mw` from
`rated_speed` up; between them `p_rated_mw * (v^3 - cut_in^3) / (rated_speed^3 - cut_in^3)`. With a table, `cut_in`,
`rated_speed` and `p_rated_mw` are ignored: 0 below the first `curve_v` point, linear between points, the last value
held up to `cut_out`. `status` is 1 from `cut_in` (the first table point) up to `cut_out`. Example: cut-in 3, rated 12,
`p_rated_mw` 3, 7.5 m/s gives 3 * (421.875 - 27) / (1728 - 27) = 0.6964 MW.

Wake: `upstream` (1 to 50) says how many turbines stand in a row in front of this one, `spacing_m` apart. It needs
`rotor_m` (rotor diameter, m) and `ct` (thrust coefficient, above 0 and below 1). The block then uses `v * f` in place
of `v`, in the curve or table and in `status`:

```
d(x) = (1 - sqrt(1 - ct)) / (1 + 2 * wake_k * x / rotor_m)^2
f = 1 - sqrt(sum for j = 1..upstream of d(j * spacing_m)^2), at least 0
```

`d` is the Jensen (Park) deficit (equation 24 of <https://arxiv.org/abs/1702.00166>). The deficits add as the root of
the sum of squares (Katic; Table 1 of <https://arxiv.org/abs/2011.00894>). `wake_k` 0.075 is the WAsP value for land.
WAsP recommends 0.04 as a lower limit offshore (<https://wasp.dtu.dk/software/wasp/wake-effect-model>). Example: `ct`
0.8, 5 rotor diameters apart, one turbine in front gives `f` = 0.819498, two give 0.798994.

Weather as a time series: wire a `constant` 1 into an `integrator` (`k` = 1/3600 counts hours in real time, a larger
`k` runs faster) and feed it to a `lookup1d` whose `x` is hours and `y` is the series; paste the CSV columns into `x`
and `y`. The ends are held, so after the last point the value stays. Each point adds one branch to the expression, so
this is not for a year of hourly data. The `wind-collector` [template](templates.md) does this for one day of wind.

Limits: all turbines in the row have the same `rotor_m` and `ct`. There is no wind direction, partial wake overlap,
`Ct` curve, turbulence or wake delay. The factor is constant, so it applies also when the turbines in front are cut
out. A waked turbine then keeps producing above the free-stream cut-out speed: with `ct` 0.8 and one turbine in front,
27 m/s reads as 22.1 m/s, under a `cut_out` of 25, while the turbine in front has stopped.

`battery`: `soc' = -(p / eta_d if p > 0, else p * eta_c) / (e_mwh * 3600)`, time in seconds, `eta_c = eta_d =
sqrt(eta_rt)`; the state is hard-clamped to `[soc_min, soc_max]` (numbers, not expressions). `p_dis_avail =
clamp((soc - soc_min) * e_mwh * 3600 * eta_d / dt, 0, p_dis_max_mw)` and `p_chg_avail = clamp((soc_max - soc) * e_mwh *
3600 / (eta_c * dt), 0, p_chg_max_mw)`, with `dt` the diagram step, so following either for one step never crosses a
limit. `status` is 1 while either is above 0. A default `soc_init` of 0.5 is pulled inside `[soc_min, soc_max]` when
the limits exclude it. Pairing with an inverter: `p_dis_avail` to `p_hi`, `-p_chg_avail` to `p_lo`, the inverter's `p`
back to the battery's `p`. Example: 100 MWh, `eta_rt` 0.81, 10 MW charged for an hour from 0.5 reads 0.59.

`sun` gives the irradiance on a panel. Wire `g` to `pv.g`. It is an estimate: no clouds, no refraction, no shading
and no tracker.

```
gamma = 2*pi/365 * (day - 1 + (hour - 12)/24)
eqtime = 229.18*(0.000075 + 0.001868 cos gamma - 0.032077 sin gamma - 0.014615 cos 2gamma - 0.040849 sin 2gamma)
decl = 0.006918 - 0.399912 cos gamma + 0.070257 sin gamma - 0.006758 cos 2gamma + 0.000907 sin 2gamma
       - 0.002697 cos 3gamma + 0.00148 sin 3gamma
w = (hour*60 + eqtime + 4*lon - 60*utc_offset)/4 - 180
cos_zenith = sin lat sin decl + cos lat cos decl cos w
s = azimuth - 180, b = tilt
cos_aoi = sin decl sin lat cos b - sin decl cos lat sin b cos s + cos decl cos lat cos b cos w
          + cos decl sin lat sin b cos s cos w + cos decl sin b sin s sin w
g = dni * max(cos_aoi, 0) + dhi*(1 + cos b)/2 + albedo*(dni*cos_zenith + dhi)*(1 - cos b)/2
```

`eqtime` is in minutes, `decl` in radians and `w` in degrees. `azimuth` is a compass bearing, so 180 faces south.
`tilt` 0 is flat. With no `dni` wire, `dni` is a clear sky, `1353 * 0.7^(AM^0.678)` with `AM = 1 / cos_zenith`. With no
`dhi` wire, `dhi` is a tenth of the `dni` output. A negative wired value reads 0. At night (`cos_zenith` at or below 0)
`g` is 0 and a clear sky `dni` is 0. The `dni` and `dhi` outputs still show wired values. To move the sun, wire a
`constant` 1 into an `integrator` with `k` 1/3600 and `init` at the start hour, and wire that to `hour`.

The sun angles are from the NOAA "General Solar Position Calculations"
(<https://gml.noaa.gov/grad/solcalc/solareqns.PDF>). The incidence angle is the form of Duffie and Beckman. The clear
sky is from pveducation.org (Air Mass), and the sky and ground terms are the isotropic model of pvlib. On the NREL SPA
example the zenith and incidence angles are within 0.4 degrees of SPA. The clear sky values are rough near sunrise and
sunset.

`inverter`: grid-following and with no inertia, unless `mode: forming` (see [Grid-forming inverter](#grid-forming-inverter)). `mode: wecc` is grid-following too, with its own control (see [WECC-style control mode](#wecc-style-control-mode)). This section is about `following`. It needs `p_dc` (from a `pv` or `wind_turbine`) or `p_set` (MW, discharge
positive); `p_dc` with `p_hi` or `p_lo` is refused. P target: with `p_dc`, `p_dc` floored at 0, or `min(p_set, p_dc)`
floored at 0 (a curtailment command); `p_set` alone is clamped to `[p_lo, p_hi]` (wired from a battery) or, unwired,
`[pmin, pmax] * mbase`. Q target: `q_set` (0 unwired, Mvar injecting positive) clamped to `[qmin, qmax] * mbase`. Then
the MVA limit: `priority: p` keeps P (cut to `mbase`) and limits `|q|` to `sqrt(mbase^2 - p^2)`; `priority: q` the
mirror. Example: `mbase` 10, `p_set` 9, `q_set` 6 gives p 9, q 4.359 with P priority and q 6, p 8 with Q priority. P and
Q are each a first-order lag of their target with time constant `tg` (at least twice the diagram step); one constant
for both keeps the pair inside the MVA circle. When `p_dc` falls, the lagged P stays above it for a moment. `dc_limit: instant`
(needs `p_dc`; the default is `lagged`) cuts `p` to `p_avail` in the same step. `p_avail` is `max(p_dc, 0)`, else `p_hi`, else 0. With `p_dc` wired,
`p_curt = max(p_avail - p, 0)`. Without it, `p_curt` is the discharge that `p_set` asked for and the inverter did not
deliver: `max(min(p_set, limit) - max(p, 0), 0)`, where `limit` is `p_hi`, else `pmax * mbase`. An idle or charging
battery reads 0, and a command cut by the MVA limit, the ramp or frequency-watt reads the MW held back. It also reads
the gap for a short time while `p` rises to a new command. The bus voltage read is the last solve's: a bus below 0.01
pu or `enable` 0 reads `p`, `q`, `status` 0 and `p_curt` the whole `p_avail` of a DC source (0 for a `p_set`-only one);
the inverter keeps no island alive (an island with no generator is at 0 V as before).

Grid response. `hz` is `f0 * (1 + dw)` of the island the inverter's bus is in (`f0` from the `system_frequency` block,
whose island speeds the generators drive), 60 with no such block. Volt-var: `vv_v` (4 strictly increasing voltages, pu of bus
nominal) and `vv_q` (Q as a fraction of `mbase`, injecting positive) give `q = mbase * pwl(v)`, linear between points and
the end values held outside them; it is added to `q_set` before the `[qmin, qmax]` clamp and is off when the curves are
absent. Frequency-watt is on when `fw_db_hz` (0.036) or `fw_k` (0.05) is given: for `hz > f0 + fw_db_hz` the P
target falls to `P_pre - mbase * (hz - f0 - fw_db_hz) / (f0 * fw_k)`, floored at 0 for a DC source and at `p_lo`, else
`pmin * mbase`, for a set-point-only one; at or below the edge nothing changes. A target already below that floor
(`p_lo` above `p_hi`) stays where it is. The cut is a share of the rating
`mbase`, not of the present output: `mbase` 10 at 60.336 Hz cuts 1 MW from 10 MW and from 5 MW alike. A
set-point-only inverter can therefore go from discharge to charge, and a charging one charges more; give `pmin: 0` to
one that cannot absorb. WECC `ddn` is about 1/`fw_k` pu.

Under-frequency response is off unless `uf_db_hz` (0.036) or `uf_k` (0.05) is given. For `hz < f0 - uf_db_hz` the P
target rises to `P_pre + mbase * (f0 - uf_db_hz - hz) / (f0 * uf_k)`. It rises no higher than what is available. With
`p_dc` wired that is `p_avail`, so only a curtailed plant (`p_set` below `p_dc`) can rise. With no `p_dc` it is `p_hi`,
else `pmax * mbase`. Wire `p_hi` from the battery `p_dis_avail` so that the state of charge limits the rise. A charging
battery first charges less, then discharges, and an idle one (a target of 0) discharges. The ramp and the MVA limit act
after it. The base is `mbase`, the same as for over-frequency.

Response time: `olrt` is the open loop response time of volt-var and frequency-watt, in seconds to 90% of a change. It
is off by default. It slows only what these two functions ask for. A set point and a change of `p_dc` still follow with
the lag `tg` alone. It needs `vv_v`, a frequency-watt or an under-frequency param. The shortest time that shows is about
eight diagram steps. IEEE 1547-2018 defaults: `olrt: 5` for Category B volt-var and for frequency-droop, `olrt: 10` for
Category A volt-var. One `olrt` serves both functions.

Ramp: `rrpwr` limits dP/dt up to that many pu of `mbase` per second, `rrpwr_dn` (default `rrpwr`) down; P only, inside
the `tg` lag. Both must be literal numbers. Order: volt-var Q, frequency-watt P, ramp, MVA limit.

Both frequency-watt equations and their base (power per unit of the rating) are Table 23 of IEEE 1547-2018, as printed on
page 2 of its [errata of 4 June 2018](https://standards.ieee.org/wp-content/uploads/import/documents/erratas/1547-2018_errata.pdf).
The errata does not give the deadband 0.036 Hz and droop 0.05. Those follow clause 6.5.2.7 as reproduced in AESO's draft
"DER Primary Frequency Response" (2025), section 5.3, and NREL 88609, and as coded in EPRI's OpenDER 2.1.3
(`frequency_droop.py`); the standard itself was not read. Two differences from the standard: `P_pre`
is the present target, not the output frozen when the frequency leaves the deadband, and the base is `mbase`, since the
block has no separate active power rating.

Volt-var has no default curve. IEEE 1547-2018 Table 8 defaults, as reproduced in [NREL 88609](https://docs.nlr.gov/docs/fy24osti/88609.pdf) Table 2, a [Sandia webinar](https://www.sandia.gov/app/uploads/sites/273/2023/11/2023_Vermont_Webinar_Vartanian1.pdf) and EPRI's [OpenDER](https://github.com/epri-dev/OpenDER), are: Category A `vv_v: [0.9, 1, 1, 1.1]`, `vv_q: [0.25, 0, 0, -0.25]`; Category B `vv_v: [0.92, 0.98, 1.02, 1.08]`, `vv_q: [0.44, 0, 0, -0.44]`. The Category A curve repeats the point 1.0, which `vv_v` refuses (it must strictly increase), so write it as `[0.9, 0.999, 1.001, 1.1]`. The Table 24 frequency-droop defaults (0.036 Hz, 0.05, the same for Categories I to III) are also in the [NERC guideline](https://www.nerc.com/globalassets/who-we-are/standing-committees/rstc/spiderwg/guideline-ieee_1547-2018_bps_perspectives_postpubs.pdf) Table 1.6 and the [MISO guideline](https://cdn.misoenergy.org/MISO%20Guideline%20for%20IEEE%20Std%201547388042.pdf) Table 8. The standard's default open loop response is 5 s for frequency-droop and Category B volt-var, and 10 s for Category A volt-var. Set `olrt` for that response. Do not raise `tg` for it: `tg` is the converter lag (`Tg` of REGC_A, typical value 0.02 s in the [WECC solar model specification](https://www.wecc.org/sites/default/files/documents/meeting/2024/WECC-Solar-PV-Dynamic-Model-Specification-September-2012.pdf) of September 2012) and slows every change, so a solar plant would give more than its panels do after a cloud. The standard itself was not read.

Injection rule (a deliberate deviation from the design's one load row per inverter, so that diagrams without an
inverter publish unchanged bytes): the bus has one load device, `load-1_bus-N`, so its `mw` and `mvar` are driven as the bus's own load (its `load` block, else 0) less every
inverter's `p` and `q`; the load block's `p` and `q` outputs still read its own value, and a write to that tag is
refused. A raw write to the bus-wide `load-1_bus-N.active` also switches off every inverter's share of that bus (one
load device per bus). The inverter's own `p` and `q` still read their values. Do not write it on a bus that has an
inverter. Several inverters per bus add up; a `slack` or `pv` bus is refused. Diagrams without an inverter lower as
before.

Recipes. A solar or wind plant: `pv.p_dc` (or `wind_turbine.p_dc`) to `inverter.p_dc`, the inverter's `t` on a `pq` bus; wire
`inverter.p_set` as well to curtail it (`p_curt` reads what was held back). A battery: a command to `inverter.p_set`,
`battery.p_dis_avail` to `inverter.p_hi`, `battery.p_chg_avail` through a `gain` of -1 to `inverter.p_lo`, and
`inverter.p` back to `battery.p`.

Tags exist only for blocks you publish with an `output` block, and every inverter, battery and source value is read-only
(a write to `<inv>.p` or a breaker tag is refused); to operate a plant, wire an `input` block to the port. Typical reads:
`<inv>.p`, `.q`, `.p_avail`, `.p_curt`, `.status`, and `.hz` and `.v`, which are not published unless an `output`
block is wired to them; `<battery>.soc`; `<pv>.p_dc` and `<wind_turbine>.p_dc`.

`data/models/ibr-plant.yaml` is the worked example: a slack bus and three `pq` buses over lines, a 5 MW solar farm (`env.g`,
`env.t_cell` inputs), a 3 MW wind farm (`env.v` input) and a 2 MW / 10 MWh battery (`bess.cmd` input, MW, discharge
positive) each behind an inverter, two more inputs to try curtailment (`pv.cap`, a MW cap wired to the solar inverter's
`p_set`, default 6 so nothing is held back; `wind.en`, 1 on and 0 trips the wind inverter), a 4 MW town load and a `system_frequency` block, with `output` blocks republishing
every inverter's P, Q, `p_avail`, `p_curt` and `status` and the battery's SOC. At `env.g` 1000, `env.t_cell` 25 and `env.v` 12 the
solar inverter reads 5 MW and the wind inverter 3 MW. Not modelled: the WECC generic models as such (`mode: wecc` shows part of
their behavior and is not a validated WECC model; no result is compared with a WECC tool), a DC bus voltage or DC-side losses, cloud models, wake effects of
wind direction, partial overlap, a `Ct` curve, turbulence or delay, battery ageing or
thermal behaviour, converter losses beyond `eta_rt`, unbalanced detail.

### WECC-style control mode

`mode: wecc` gives the inverter a current control in the style of the REEC_A and REGC_A renewable models, at the time
scale that one power flow per step can show. It is not a validated WECC model. No result of it is compared with a WECC
tool. The equations are our reading of secondary sources. The ports, the power sources (`p_dc` or `p_set`), the `pq` bus
rule and the outputs are those of `following`.

All params of this table are literal numbers. The names match the
PowerWorld model help for [REEC_A](https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Exciter%20REEC_A.htm),
[REGC_A](https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Machine%20Model%20REGC_A.htm) and
[REPC_A](https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Plant%20Controller%20REPC_A.htm), and EPRI's
[generic model user guide](https://restservice.epri.com/publicdownload/000000003002027129/0/Product) (3002027129). `vref`
is our name for the `Vref` reference signal of REPC_A, which is not a model parameter. The WECC specifications themselves
were not read. Defaults from another tool (ANDES) or our own choice are not WECC values.

| Param | Default | Meaning |
|---|---|---|
| `imax` | 1.0 | current limit, pu of `mbase` |
| `trv`, `tpord` | 0.02 s | lag of the measured voltage and of the power order |
| `vdip`, `vup` | 0.8, 1.2 | a voltage outside this range is a dip |
| `dbd1`, `dbd2` | -0.02, 0.02 | dead band of the voltage error in a dip |
| `kqv` | 1 | reactive current per pu of voltage error in a dip |
| `iqh1`, `iql1` | 999, -999 | limits of that reactive current, pu |
| `vref0` | 1.0 | voltage reference of the dip injection |
| `dpmax`, `dpmin` | 999, -999 | rate limits of the power order, pu per second |

Also used: `mbase`, `pmax`, `pmin`, `qmax`, `qmin` (`qmax` and `qmin` are literal numbers in this mode), `tg`, `priority`, `dc_limit` and
`rrpwr`. Here `rrpwr` limits only a rising active current, in pu of current per second.

States `ip` and `iq` are currents in pu of `mbase`. `iq` is positive when it injects reactive power. `v` is the bus
voltage of the last solve. `live` means `v` is 0.01 pu or more and `enable` is not 0. `Pref` is the P target of
`following` divided by `mbase`. `Qref = clamp(q_set / mbase, qmin, qmax)`. Every lag is at least twice the diagram step.

- `vf` follows `v` with the lag `trv`. `dip` is `vf < vdip` or `vf > vup`.
- `pord` follows `Pref` (0 when not live) with the lag `tpord`, at a rate inside `[dpmin, dpmax]`. A live dip freezes it.
- `ipcmd = pord / max(vf, 0.01)`. `iqcmd = Qref / max(vf, 0.01)`. In a dip,
  `clamp(kqv * deadband(vref0 - vf, dbd1, dbd2), iql1, iqh1)` is added to `iqcmd`.
- The dead band is the offset form: `deadband(x, lo, hi) = max(x - hi, 0) + min(x - lo, 0)`.
- The current limit: `priority: p` keeps `ip` (cut to `imax`) and limits `|iq|` to `sqrt(imax^2 - ip^2)`; `priority: q`
  is the mirror.
- `ip` and `iq` follow their commands (0 when not live) with the lag `tg`. `rrpwr` bounds a rise of `ip`.
- The limit acts again on the lagged pair. Then `p = ip * v * mbase` and `q = iq * v * mbase`, and `dc_limit: instant`
  cuts `p` to `p_avail`. Both read 0 when not live.

`vf` is seeded from the initial solve of the case, which comes before any diagram input is applied. So an input that moves
the voltage a lot at t = 0 can start as a dip. The `v` read is one step old, so a large `kqv` on a weak bus can
oscillate. A dip that does not clear keeps `pord` frozen.

The plant part is in the style of REPC_A. It sits in the same block, on the bus voltage and the Q of this inverter only.
The voltage loop is on when `kp` or `ki` is given. The frequency droop is on when `ddn` or `dup` is given. With none of
the four, the inverter is as above.

| Param | Default | Meaning |
|---|---|---|
| `kp`, `ki` | 0, 0 | proportional and integral gain of the voltage loop |
| `kc` | 0 | reactive droop: pu of voltage per pu of Q |
| `vref` | 1.0 | plant voltage reference, pu |
| `dbd` | 0 | half width of the dead band of the voltage error, pu |
| `tfltr` | 0.02 s | lag of the measured voltage and Q of the plant |
| `vfrz` | 0.8 | below this voltage the integral is frozen, pu |
| `ddn`, `dup` | 0, 0 | frequency droop gain for high and low frequency, pu of power per pu of frequency |
| `fdbd1`, `fdbd2` | 0, 0 | edges of the frequency dead band, pu of frequency; `fdbd1` is 0 or less |

- `e = vref - (vflt + kc * qflt)`, with `vflt` and `qflt` the voltage and `q / mbase` behind `tfltr`. The dead band
  `deadband(e, -dbd, dbd)` then applies.
- `qi` follows `ki * e`, stays inside `[qmin, qmax]`, and is frozen while `v < vfrz` or not live.
- `Qref = clamp(q_set / mbase + kp * e + qi, qmin, qmax)`.
- `ef = (f0 - hz) / f0` and `dP = ddn * min(ef - fdbd1, 0) + dup * max(ef - fdbd2, 0)`. The P target plus `dP` stays
  inside the limits of the P target. So a curtailed plant can rise, and a plant at its full DC power cannot.
  `hz` and `f0` come from the `system_frequency` block. Without it the droop does nothing.

The `v` read is one step old, so a large `kp` on a weak bus can oscillate.

Left out: the inner control loops (PLL, current loops, the REEC Q and V PI loops, constant power factor), the REGC_A low
and high voltage current management, the REEC_A VDL tables and dip timers, the other parts of REPC_A (line drop
compensation, plant Q control, lead-lag, error limits, the active power PI, a remote bus, several inverters under one
controller), and the other generic models. Refused with `mode: wecc`: `vv_v`, `vv_q`, `fw_db_hz`, `fw_k`, `uf_db_hz`, `uf_k`, `rrpwr_dn`, `h_v`,
`droop` and `v_set`.

### Grid-forming inverter

`mode: forming` makes the inverter a virtual synchronous machine at phasor level. The default, `following`, changes nothing.

The inverter is then a unit of its island, as a generator is. It holds its bus at `v_set` pu. It can be the reference of an
island with no generator, so it can run that island alone. Its terminal must be on a `pv` or `slack` bus. In the power case
it is a generator named `generator-N_bus-M`, numbered after the real generators. The last unit on a bus sets its voltage.
So on a bus that it shares with a generator, `v_set` wins over the `vg` of the generator, also when `v_set` is the default.

- Inertia: `h_v` seconds on `mbase`. The `system_frequency` block counts it as `h_v * mbase / base_mva`. With one
  unit and no droop response, a step of `dP` MW gives `-dP * f0 / (2 * h_v * mbase)` Hz/s.
- Droop: `droop` pu on `mbase`. The mechanical power `pm` follows `P_set - (mbase / droop) * dw` with the lag `tg`.
  These are the equations of a `governor` with `r = droop` on a generator with the same inertia. At steady state,
  units share a load change in `pm` in proportion to `mbase / droop`. With `d` above 0 the `p` of the island's
  reference unit also carries all of the damping term `d * dw * base_mva`.
- `P_set` is the same target as in `following`: `p_set`, or `p_dc`, or both. `pm` stays between the limits (`p_dc`,
  `p_hi` and `p_lo`, or `pmax` and `pmin`) and within `mbase`.
- With no `system_frequency` block it only holds the voltage and energizes the island. It has no droop.

`p` and `q` are what the power flow needs from the unit. **The limits bound `pm`, not `p`.** When an island asks for
more than the inverter has, the load stays served at full voltage, `p` reads more than the limit, and the frequency falls
because `pm - p` stays below 0. With `d` of 0 it falls without end. Nothing sheds load and no limit trips the unit.
A battery that reaches `soc_min` has `p_dis_avail` of 0, so through `p_hi` it takes the unit out of service (`status` 0)
unless `p_set` is below 0. With such a charge command the unit stays in and supplies `p` that the battery does not have,
so energy is not conserved.

The unit is out of service, with `status` 0, when `enable` is 0, or when it has nothing to give (`p_dc`, `p_hi` or `pmax`
at 0 or less) and `p_set` does not ask it to charge. Its island is then dead if it holds no other unit. This is also
true when the whole diagram has no unit left, with or without a forming inverter: every bus reads dead, and `bus-alert`
stays off because the grid is solved. It comes back when a unit does.

For a black start, set `enable` to 0, open the breaker, then set `enable` to 1. The island takes its load in one step.

Refused with `mode: forming`: `q_set`, `qmax`, `qmin`, `priority`, `rrpwr`, `rrpwr_dn`, `dc_limit`, `vv_v`, `vv_q`, `fw_db_hz`, `fw_k`,
`uf_db_hz`, `uf_k`, and the `mode: wecc` params `imax`, `trv`, `tpord`, `vdip`, `vup`, `kqv`, `dbd1`, `dbd2`, `iqh1`, `iql1`,
`vref0`, `dpmax`, `dpmin`, `kp`, `ki`, `kc`, `vref`, `dbd`, `tfltr`, `vfrz`, `ddn`, `dup`, `fdbd1` and `fdbd2`. `h_v`
is required, and `mbase` must be a number.

What it is not: there are no current or MVA limit dynamics (Q and `p` have no limit), no PLL, no EMT and no fault current.
The Analyze tools see a generator row. Do not read the short circuit result for it as the fault current of an inverter.
The island's reference unit takes a load step first, and there is no swing between units, as for generators.

### Hybrid DC bus

Several sources and one battery can share one inverter. No special block is needed. `data/models/dc-hybrid.yaml` is the
worked example: 5 MW of solar, 3 MW of wind and a 2 MW / 10 MWh battery behind one 6 MVA inverter. `plant.demand` (MW)
is the power the plant should deliver. Wire it like this, with `S` the `sum` of the sources' `p_dc`:

| To | From |
|---|---|
| `inverter.p_dc` | `sum` of `S` and `battery.p_dis_avail` |
| `inverter.p_set` | the demand |
| `inverter` param `dc_limit` | `instant` |
| `battery.p` | `expression` `max(in1 - in2, -in3)` of `inverter.p`, `S`, `battery.p_chg_avail` |
| curtailed power (an output) | `expression` `max(in1 - in2 - in3, 0)` of `S`, `inverter.p`, `battery.p_chg_avail` |

The sources serve the demand first. The battery covers a shortfall, up to `p_dis_avail`. A surplus that the inverter does
not take charges the battery, up to `p_chg_avail`. The rest is curtailed. In every step `S + battery.p = inverter.p +
curtailed`.

Limits:

- The battery never charges from the grid. The inverter has a DC source, so its power never goes below 0.
- Keep `dc_limit: instant`. With the default, `lagged`, `inverter.p` follows its target only with the lag `tg` (here 0.2 s,
  twice the step), so after a source drop the inverter gives power that the DC bus does not have:
  - `battery.p` exceeds `p_dis_max_mw`, by up to the size of the drop. Example: 8 MW of sources drop to 0 at 6 MW demand,
    and the 2 MW battery reads 4.4 MW. With `instant` it reads 2 MW.
  - At `soc_min` nothing supplies that energy. Example: an empty battery and 5 MW of solar switched on and off every
    second for 60 s deliver 26.8 MJ more than the sources gave. With `instant` they never deliver more.
- With `instant`, `p` can also step up at once when the sources come back before the lag has run out, whatever `rrpwr` is.
- Read curtailment from the expression, not from `inverter.p_curt`. The inverter's `p_avail` and `p_curt` include what
  the battery could give.
- One battery only. Two batteries need a rule that shares the power between them, and none is given here.

## Templates

**New from template** (next to Import) lists the starter models by category (power, water, industrial) with their
description, source, licence and what to try first, asks for a name (default: the template's) and opens the result.
The same over HTTP (`GET /api/templates`, `POST /api/templates/{template}/new`) and MCP (`list_templates`,
`create_from_template {template, name}`); the CLI has `ferrofire template list` and `ferrofire template new`.

A template is a **diagram** (version 2: canvas, edits, validate) or a **run-only model** (version 1, the
dialog says "run-only: no canvas"). A run-only model is a `<name>.yaml` the editor lists and shows as text. It runs
live, simulates and lists its tags (`GET .../tags`, `.../simulate`, `.../run`, and the same MCP tools), explains a tag, bundles, and can be
deleted. `ops`, `PUT` and `validate` on it answer 409 `run-only model ...`. A version 1 file put
in the directory by hand is picked up the same way. A model with more than 50,000 tags (the IEEE 8500 feeder has
367,942) is refused at run start, 422, with a message naming `ferrofire run` and `ferrofire top`: its event stream
would stall the browser. `GET .../tags` and `.../simulate` are not limited: the 8500 feeder's tag list is a 43 MB reply. `notice` in the create reply names data that must be fetched first, when a template has such.

The set (sources and licences are in [templates](templates.md) and each `data/templates/<name>/template.yaml`):

| Category | Diagram | Run-only model |
|---|---|---|
| power | `ieee9`, `ieee14`, `banshee-feeder1`, `banshee-microgrid`, `kundur-two-area`, `wind-collector` | `ieee13`, `ieee123`, `ieee8500` (data fetched: `make ieee13-export` and so on) |
| water | `lock-and-dam`, `net1`, `water-network` | `waterway`, `pump-station` |
| industrial | `quadruple-tank` | |

## Lesson files

A lesson is `data/lessons/<name>/lesson.yaml`, compiled into the binary (`src/lessons.rs`, registered in its `TABLE`; a test
fails when a directory is not registered). Unknown fields are refused. `ferrofire lesson check [name|path] [--json]`
runs every step's checks on the lesson's reference solution and exits 1 on a red check; a path checks a draft that is
not registered yet. `make test-one T=lessons` is the same walk plus the rules below.

```yaml
name: tank-to-quadruple            # [a-z0-9][a-z0-9_-]{0,63}, equals the directory
title: ...
goal: ...                          # plain language
start: {kind: empty}               # or {kind: template, template: ieee9, remove: [block ids]}
sources:                           # every number's citation, by key
  johansson: {cite: ..., locator: "p. 457, eq. (1)", licence: ...}
  own_run: {cite: ..., locator: ..., unverified: true}   # anything not found in a source read
steps:
  - title: ...
    say: ...                       # what and why, plain words, names the tags the checks read
    kind: build                    # or observe: nothing to build, passes on the reference already
    learner_writes: true           # optional: say tells the learner to make the writes the checks script; Check asks for them
    show: [ops]                    # studio ops; the reference is start + every step's show
    checks:                        # one of validates | has_block | wired | assert per check
      - {text: ..., validates: true}
      - {text: ..., has_block: {type: integrator, min: 2}}             # ids never matter
      - {text: ..., wired: {from: integrator.out, to: expression.in3}} # type.port, ids never matter
      - text: ...
        source: johansson          # optional; an unverified source marks the check
        blocks: [tank1]            # optional: blocks to colour on the canvas
        assert: {simulate: {seconds: 1500, writes: [{t: 0, tag: pump1.v, value: 6}]}, tag: tank1.level, stat: final, op: approx, value: 40.36, tol: 1%}
    hints: [nudge, where to look, the exact thing]
    learn: ...
score:                             # optional
  metric: {tag: tank1.level, stat: settle_s(0.02), simulate: {seconds: 1500}}
  better: lower                    # or higher
  published: {value: ..., tol: ..., source: key}   # optional
  margin: 0.01                     # relative; default 1 percent
improved: [ops]                    # applied after the last step's reference; must beat it by more than the margin
```

Check semantics. `stat` is `final`, `min`, `max`, `mean_last(s)` (the mean of the samples in the final `s` seconds) or
`settle_s(band)` (the last time `|x - final| > band * |final|`, an absolute band when `|final|` is under 1e-6, and 0 when
the series never leaves the band). `op` is `lt le gt ge eq approx`; `approx` needs a `tol`, absolute unless written
with `%` (a percent of `value`). Asserts that share a `simulate` block share one run. An assert runs its own `writes`, so it does not show that the learner
did anything. In a step with `learner_writes: true` Check adds a row for each distinct `tag` and value those scripts write.
A row is red until the learner made that write to `lesson-<name>`, in a live run or in Simulate, on any step since Start.
The studio keeps these writes in memory, so after a restart the learner makes them again. `ferrofire lesson check` runs
the reference and has no such rows. Only `assert` tags are name-bound;
a tag the learner's diagram does not publish is a red check ("tag X not published"), as is a diagram that does not
load or a run over the 200,000-step cap. Runs are sampled at most 5,000 times, so a time is good to the sample spacing.

Two YAML gotchas. In a block's `params`, quote the key `"n"` (YAML 1.1 reads a bare `n` as false), and a tag or text
value of `y`, `n`, `yes`, `no`, `on` or `off` as a string.

The self-check (`tests/lessons.rs`): every step's checks pass on its reference; every `build` step's start fails at
least one check; every `observe` step with a scripted write has `learner_writes` or is on the test's short list of steps
that ask for no write; every source is cited or `unverified`, and an `observe` step's checks each name one; a `published`
benchmark is within its `tol` of the reference; `improved` beats the reference by more than `margin`.

## Lessons

Six guided lessons in studio (`data/lessons/<name>/lesson.yaml`, embedded in the binary). Each step has checks the server
evaluates, three hints and a short "what you learned"; every cited number names its source, and numbers not found in
one are marked unverified.

| Lesson | What it teaches |
|---|---|
| `tank-to-quadruple` | One tank to the quadruple-tank process |
| `lock-fill-and-empty` | Fill and empty a navigation lock |
| `ieee9-gen3-trip` | Trip a generator on the IEEE 9-bus system |
| `banshee-feeder-1` | Read a microgrid feeder (run-only) |
| `kundur-tie-line` | Open a tie line in the Kundur two-area system |
| `pump-station-trip` | Run a pump station and trip its feeder (run-only) |

Check one with `ferrofire lesson check <name>`. To add a lesson, follow the [authoring guide](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/lessons/authoring.md).

### The lessons panel

The header's Lessons button opens a side panel (it replaces the Inspector while open). Pick a lesson, Start (or
Continue when `lesson-<name>` exists), then per step: Check (green and red rows with the server's `detail`, also for each write the step asks you to make; the blocks
a check names are outlined green or red on the canvas, an issue outline wins), Hint (levels 1, 2, 3 in turn), Show me
(confirmed; applies the step's reference ops through `/ops`), Undo, Reset to step start, and Next step once every
check is green. After the last step Score shows yours, the reference, the published number with its citation and an
`[unverified]` mark, and "you beat the reference" only when the server says so. Progress (step, hints used, the diagram
as each step began) is in `localStorage` under `ferrofire.lesson.<name>`. Undo keeps the lesson diagram as it was
before each accepted edit (50 deep, in memory) and puts it back with `PUT` at the rev the editor knows; a 409 is a
"Can't undo" toast and nothing is overwritten. Reset restores the snapshot taken when the step began, or, with none,
asks and uses the server's computed start. Run-only lessons show a note, not a canvas.

## Lessons API

A lesson is read-only data; the learner's work is an ordinary workspace diagram named `lesson-<name>`, edited with
the ordinary routes (`/ops`, `PUT`), so every edit already reaches `GET /api/events` and nothing else is stored on
the server. Steps count from 0. A step or lesson that does not exist, and a hint level outside 1 to 3, is a 404.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /api/lessons` | | `[{name, title, goal, steps, kind, unverified}]`; `kind` is `build` or `run_only` (a lesson on a run-only model) |
| `GET /api/lessons/{name}` | | the lesson as a learner sees it: `{name, title, goal, kind, sources, steps: [{title, say, kind, checks: [{text, blocks, source}], hints, learn}], score}` (`hints` is a count; no `show` ops, no `improved`, no check values) |
| `POST /api/lessons/{name}/start` | `{}` | `{diagram, rev}`: creates `lesson-<name>` from the lesson's start; 409 when that name is taken, and then nothing is written |
| `GET /api/lessons/{name}/steps/{n}/hints/{level}` | | `{hint}`; level 1 a nudge, 2 where to look, 3 the exact thing |
| `POST /api/lessons/{name}/steps/{n}/check` | `{}` | `{results: [{id, text, ok, blocks, detail, unverified}]}` for the diagram `lesson-<name>` (404 if not started). A missing tag or a diagram that does not load is a red result with a `detail`, never an error. A `learner_writes` step has first a result `w1`, `w2` ... per write it asks for |
| `POST /api/lessons/{name}/steps/{n}/show` | `{}` | `{ops}`: the step's reference edit operations, the only route that returns the reference; apply them with `/ops` |
| `POST /api/lessons/{name}/steps/{n}/reset` | `{}` | `{diagram}`: the computed start of the step (the lesson's start plus every earlier step's reference); the learner's diagram is not touched, `PUT` it to apply |
| `POST /api/lessons/{name}/score` | `{}` | `{yours, reference, published, beat_reference, unverified}` for `lesson-<name>`; 422 when the diagram does not run or the lesson has no score |

A `lesson-<name>` diagram is only ever checked and scored by its own lesson: the route reads that diagram and no
other. The MCP tools `lessons_list`, `lesson_get`, `lesson_start`, `lesson_hint`, `lesson_check`, `lesson_show`,
`lesson_reset` and `lesson_score` answer the same JSON; `tests/studio_mcp.rs` keeps the two equal.

## Suggestions

No model and no network. With a block selected, or a wire being dragged from a port, the palette marks the blocks whose
ports `canConnect` would accept (a bold outline) and lists them first in each group; blocks people usually wire next
carry "often wired next" in their tooltip. Expression parameters (`expr` and the like) suggest the diagram's `params`,
the block's input ports and the published tags in a datalist.

| Method and path | Returns |
|---|---|
| `GET /api/suggest?type=<block type>[&port=<port>]` | `{suggestions: [{to: "type.port", count}]}`: what is wired from that type (and port) across the shipped diagram templates and each lesson's reference, most often first, then by name; unknown types give `[]` |
| `GET /api/suggest?kind=param&diagram=&block=&param=` | `{names}`: for an expression parameter only; any other parameter gives `[]`; 404 for an unknown diagram, 400 for an unknown block |

The table is built on the first request and kept in memory; run-only model templates are not counted. The MCP tool
`suggest` takes the same query as arguments (`type`, `port`, or `kind`, `diagram`, `block`, `param`).

## Tutor

An optional AI tutor in the editor's **Tutor** panel, on your own Anthropic API key. It is HTTP only (no MCP tool) and
off until a key is set.

- **Key.** Enter it in the panel (or start the server with `FERROFIRE_AI_KEY`). It is kept in server memory only: never
  written to disk, never returned by any route (`GET /api/tutor/key` says only `{"configured": true|false}`), never in
  an event, diagram, bundle, log line or error message (errors are scrubbed of the key and any `x-api-key` text). It is
  sent only to `api.anthropic.com`, in the `x-api-key` header. `POST /api/tutor/key` is refused unless `--listen` is a
  loopback address and the connecting socket is loopback (the Host header is not trusted).
- **What is sent** when you ask: your question, the open diagram's tool results (the tutor reads it with `get_diagram`,
  `validate`, `tags`, `explain` and `simulate`), the system prompt (`docs/lessons/tutor-prompt.md` in the repository) and, for a lesson
  diagram, the lesson's text up to your current step. Never the reference solution or the hints. The panel says so before
  the first call and does nothing until you confirm.
- **Build for me** is off by default. When on, the tutor also gets an `edit` tool that applies studio ops with the
  `base_rev` it read, so an edit made under it by you in another tab is refused, and Undo works.
- **Models.** `claude-haiku-5-5` for questions and `claude-sonnet-5-5` when build for me is on; the
  `FERROFIRE_TUTOR_MODEL` environment variable (an env var only; there is no `tutor.model` setting) replaces both. Calls are non-streaming, at most
  8 tool rounds and 2048 output tokens each; a 429, a 5xx or a truncated reply gives one error line in the panel (a reply cut off at the token limit is shown with "[answer was cut off]", or refused if it was mid tool call).
- **Turn it off.** Remove the key in the panel (`DELETE /api/tutor/key`) or never set one: no request leaves the machine.

## Water blocks

The `water` palette group lowers onto the same engine as the signal blocks. The exception is a pipe network (`junction`,
`pipe`, and a `pump` or `valve` on a junction): the engine solves it, and the version 1 model language cannot express it
(see Pipe networks below). A
**fluid** terminal wires only to another fluid terminal, and one end must be a node (`tank`, `reservoir`, `junction`),
the other a link (every other water block). Each link terminal `a`, `b` reaches exactly one node; a node's `w` takes any number of
links; a link whose two ends reach the same node is refused. Units are m, m², m³/s, s and MW.

Heads: a tank's head is `elev + level`, a reservoir's is its `head`. `dh = ha - hb`; positive flow runs `a` to `b`.
`sq(x)` is `sign(x) * sqrt(|x|)` with a linear segment, `x / 0.1`, below 0.01 m, so explicit integration does not
chatter at equal levels. `sqp(x)` is the one-way form: 0 for `x <= 0`, else the smaller of `sqrt(x)` and `x / 0.1`. A
link never draws from a dry tank (`level > 0` on its source end), so a tank stops at level 0 with zero flow.

| Block | Ports | Params (default) | Behaviour |
|---|---|---|---|
| `tank` | fluid `w`; in `inflow` (optional); out `level`, `head`, `full`, `chlorine` (with dosing only) | `area`, `depth`, `init` (required), `elev` (0), `decay` (0, 1/h) | `level' = (inflow + flows in - flows out) / area`, kept in `[0, depth]`; `full = level >= depth - 0.01` |
| `reservoir` | fluid `w`; in `head` (optional); out `head` | `head` (required unless the input is wired), `chlorine` (0, mg/L) | fixed head and concentration, never changed by flows |
| `dosing` | fluid `w` (a tank); in `dose` (g/s), `enable` (optional); out `rate` (g/s), `total` (g) | `max_rate` (required, g/s) | `rate = clamp(dose, 0, max_rate)` while `enable` is true or unwired, else 0; see Chlorine below |
| `junction` | fluid `w`; in `demand` (optional, m3/s); out `head`, `pressure` | `elev` (0), `demand` (0, m3/s) | a node of a pipe network; the input replaces the param; a negative demand is an inflow; `pressure = head - elev` (m); see Pipe networks below |
| `pipe` | fluid `a`, `b`; out `flow` | `length`, `diameter` (m), `c` (all required) | Hazen-Williams head loss; `flow` is positive from `a` to `b` |
| `valve` | fluid `a`, `b`; in `cmd` (0-1), `powered` (optional); out `position`, `flow` | `cv` (required), `stroke_s` (60), `init` (0) | `position` follows `clamp(cmd, 0, 1)` at `1/stroke_s` while powered; `flow = cv * position * sq(dh)`; on a junction, see Pipe networks below |
| `pump` | fluid `a` (suction), `b` (discharge); in `speed` (per unit); out `flow`, `p_mw`, `running`, `status` | `shutoff_head`, `rated_head`, `rated_flow` (required, `rated_head < shutoff_head`), `eta` (0.8) | see Pump and motor below |
| `spillway_gate` | fluid `a`, `b`; in `cmd` (0-1), `powered`; out `opening`, `flow` | `width`, `max_open`, `crest` (required), `cd` (0.61), `stroke_s` (300), `init` (0, metres) | `opening` follows `cmd * max_open` at `max_open/stroke_s`; `flow = min(weir, orifice)` with `h = ha - crest`, `x = opening`: `weir` is the weir block law at its default `cw`, `orifice = cd * width * x * sqrt(2g) * sqp(max(h - x / 2, x / 2))`. Low water runs free over the sill; see [water-coefficients](water-coefficients.md) |
| `weir` | fluid `a`, `b`; out `flow`, `overtopping` | `length`, `crest` (required), `cw` (1.6197 = 0.95 * (2/3) * sqrt(2g/3)) | `flow = cw * length * (ha - crest) * sqp(ha - crest)` ([sources](water-coefficients.md)); `overtopping = flow > 0` |
| `turbine` | fluid `a`, `b`; in `gate` (0-1); out `flow`, `p_mw`, `head` | `q_max`, `h_rated` (required), `eta` (0.9) | `flow = q_max * clamp(gate, 0, 1) * sqp(dh) / sqrt(h_rated)`; `head = max(dh, 0)`; `p_mw = 1000 * 9.81 * flow * head * eta / 1e6` |
| `miter_gate` | fluid `a`, `b`; in `cmd` (binary: open), `powered`; out `position`, `open`, `closed`, `blocked`, `flow` | `cv_open` (required), `stroke_s` (90), `max_head` (0.3), `init` (0) | `position` follows `cmd` at `1/stroke_s`, but a closed gate does not start to open while `|dh| > max_head`; `flow = cv_open * position^2 * sq(dh)`; `open = position >= 0.99`, `closed = position <= 0.01`, `blocked = cmd && closed && |dh| > max_head`. Closing is always allowed. |
| `vessel` | in `open1..openN`, `go` (optional, default true); out `x`, `dir` | `n`, `at` (N positions in `[0, length]`), `length`, `speed` (required), `x0` (0), `dir0` (1) | a 1-D `body`: runs at `speed` while `go`, is held at each `at[i]` until `openI` is set, bounces at 0 and `length` |

An unwired `powered` means always powered; a false one freezes the actuator where it stands. The state ports (`level`,
`position`, `opening`, `x`) can be published with an `output` block of the same tag.

**Pipe networks.** `junction` and `pipe` blocks make a pressurized network with `reservoir` and `tank` blocks. Loops
work. A `pump` or `valve` with an end on a junction is part of the network. Between two tanks or reservoirs, a `pump` or
`valve` works as in the table above. The junction heads and link flows are solved together by the global gradient
algorithm (Todini and Pilati). This is the method that EPANET uses.

- The head loss of a pipe is `h = r q |q|^0.852`, with `r = 10.66683 * length / (c^1.852 * diameter^4.871)`. `length` and
  `diameter` are in m, `q` is in m3/s and `c` is the Hazen-Williams coefficient. The constant is the `4.727` (ft, cfs)
  of EPANET 2.2 (`src/hydcoeffs.c`) in SI units: `4.727 * 0.3048^-0.685 = 10.666829488930048`. Where
  `dh/dq` would be below 1e-2 s/m2, the loss is a straight line from zero. This is near zero flow, but for a short, wide
  pipe it includes ordinary flows: up to about 0.3 m3/s at `length` 10, `diameter` 1 and `c` 120.
- A pump in the network follows `h(a) - h(b) = k q |q| - shutoff_head * n^2`, with `n` and `k` as in Pump and motor
  below. Its check valve closes it if it would run from `b` to `a`, and the next solve tries it open again. A stopped
  pump passes nothing, also when `a` is higher than `b`. A pump with no demand behind it stays open, and the head at `b`
  is the head at `a` plus `shutoff_head * n^2`.
- A valve in the network follows `h(a) - h(b) = q |q| / (cv * position)^2`. It is closed when `position` is 1e-6 or
  less. A valve that is almost closed, with a demand behind it, gives very large negative pressures. Just above 1e-6 the
  solve can also find no solution.
- The least `dh/dq` of 1e-2 s/m2 is also the limit for a pump and a valve.
- The network is solved at load, after a write and at the end of each step. The flows then stay the same for the next
  step, so a tank on a pipe moves by explicit Euler. `substeps` does not change this.
- A tank on a pipe, or on a pump or valve in the network, has no stability check. A step that is too long makes the
  level flicker about its end value. The flicker can be large on a short, wide pipe with a small tank. A tank that
  reaches full spills, as before. Make `dt` shorter.
- A tank gives water to the network only if it holds enough for the whole step: the net flow out of it through network
  links is at most `level * area / dt`. If not, its outlet link with the largest flow closes, until this is true. So the
  network does not create water at an empty tank. A tank with a supply that is smaller than the demand fills for some
  steps and then delivers for one step. A tank with no supply can keep less than one step of water. The `inflow` input
  counts only after it is in the tank. A `weir` or other link on the same tank is not part of this limit.
- Mass is not conserved at an empty tank in two cases. A `weir` or other link draws the tank while the network also
  draws it. Or a solve fails on a running model, and the kept network flows go on draining the tank.
- The solve stops when the flow changes are small against the sum of all flows. One very large flow can therefore leave
  small pipes less accurate.
- A junction with no open path to a tank or reservoir is dry: `head = elev`, `pressure` reads 0, the flows of its links
  are 0 and its demand is not met. All other junctions always get their demand, and a negative pressure is published
  as it is.
- If the solve finds no solution after 100 iterations, a model does not load. A running model keeps the last values and
  logs one warning.
- A `weir`, `spillway_gate`, `turbine` or `miter_gate` cannot be wired to a junction. `dosing` does not work in a
  diagram with a pipe or junction.
- There are no minor losses, no time patterns and no water hammer.

**Pump and motor.** A pump lifts water from `a` to `b`. With `n` the `speed` input (a negative speed counts as 0), `H =
hb - ha` the head it lifts against and `k = (shutoff_head - rated_head) / rated_flow^2`, its curve is `H = shutoff_head
* n^2 - k * Q^2`, so `flow = sqp(shutoff_head * n^2 - H) / sqrt(k)`. `rated_head` and `rated_flow` are one point of the
curve at `n = 1`. For a pump on a junction, see Pipe networks above. Between tanks or reservoirs, the check valve passes
nothing from `b` to `a`. A stopped pump still passes a gravity flow from `a` to `b` when `ha > hb`. A dry source tank
gives no flow. The step that empties a tank can take up to one step of flow more than the tank held, as with every link.
`p_mw = 1000 * 9.81 * flow * max(H, 0) / (eta * motor eta) / 1e6`. The motor efficiency counts when a `motor` block is
wired straight into `speed`, else it is 1. Both are constants. The model has no power draw at zero flow, so a real pump
at shutoff draws more than this one. `running` is `n > 0`. `status` is 0 stopped, 1 pumping, 2 running with no flow.
Wire `p_mw` to the `p` input of a `load` to put the pump on the grid. The default `eta` of 0.8 is the assumption of the
`pump-station` template, not a sourced figure.

**Chlorine.** A `dosing` block turns on chlorine in the whole diagram. Without one, no tank has a `chlorine` value
and a model compiles as before. Each tank is well mixed and holds a mass in g (`<tank>.chlorine_mass`).
`<tank>.chlorine` is that mass over the water volume, in mg/L. Each link carries its flow at the concentration of the
node the water leaves. A reservoir keeps its `chlorine` param. A positive `inflow` brings no chlorine. A negative
`inflow` and the spill of a full tank take chlorine out at the concentration of the tank. `decay` removes `decay / 3600`
of the mass each second. For a dose in mg/L of a flow, multiply the set point by the flow with a `product` block: mg/L
times m3/s is g/s.

Limits of the model:

- There is no transport delay, and `dosing` does not work with pipes. Mixing inside a tank is instant.
- There are no by-products, no chlorine demand of the water and no effect of temperature or pH. `decay` is one constant.
- The mixing volume is never less than 1 cm of depth. A tank that is almost dry reads low, and chlorine dosed into a dry
  tank reads as if it were in 1 cm of water.
- In one substep a tank never gives away more chlorine than it holds. If the flow out in one substep is more than the
  tank volume, the water that leaves reads lower than the tank.
- In the step that fills a tank, the chlorine that leaves with the spilled water is only approximate.
- A tank with `decay * h / 3600` of 1 or more is refused, where `h` is the step or substep in seconds. The compiler
  then asks for more substeps.
- The model is for training and testing of controls. Do not use it for health, dosing or compliance decisions.

**Stability check.** Each link has a bounded slope `k` of flow against head (valve `cv / 0.1`, miter gate `cv_open /
0.1`, turbine `q_max / sqrt(h_rated * 0.01)`, pump `1 / (sqrt(k) * 0.1)`, spillway the larger of `cd * width * max_open * sqrt(2g) / 0.1` and its free-flow weir
`1.6197 * width * max(1.5 * sqrt(r), 0.2)` with `r = max_open * max(1, cd * sqrt(2g) / 1.6197)`, weir
`cw * length * max(1.5 * sqrt(max(over, 0.01)), 2 * sqrt(0.01))` with `over = elev + depth - crest` of its upstream tank). A tank needs `dt / substeps * sum(k) / area < 1`
over the links touching it (a weir or spillway only counts on its upstream tank; pipes and reservoirs are never checked). A model
below the bound is refused at load, for example `tank chamber needs substeps >= 4 at dt 0.1 (has 1)`; set `substeps`
in the diagram.

**Example.** The `water-network` [template](templates.md) is a looped pipe network with a pump, a tank and a valve. The
`net1` template is EPANET's Net1, with a demand pattern and tank level controls.

**Example.** `data/models/lock-and-dam.yaml` is the whole plant: a river into an upper pool, a spillway gate, a weir and a
turbine to the lower pool, a lock with two miter gates, two valves and a vessel, and a 3-bus grid where the turbine's
`p_mw` sets a generator on bus 2. Every actuator's `powered` is bus 3's voltage above 0.9, so opening `br23.closed`
freezes the gates and valves. Inputs: `river.inflow`, `fill_valve.cmd`, `empty_valve.cmd`, `upper_gate.cmd`,
`lower_gate.cmd`, `spillway.cmd`, `turbine.gate`, `vessel.go`, `br23.closed`. `make lock-and-dam-bench` runs one hour of
it in a release build and checks the p99 step time stays under 1 ms (a manual gate, not part of `make check`).

## Signal and control blocks

These blocks shape a signal or control a process. Each has the input `in` and the output `out`, unless the table says
otherwise. All parameters are required unless marked optional. `GET /api/blocks` lists every block type.

| Block | Group | Params | What it does |
|---|---|---|---|
| `saturation` | `signal` | `min`, `max` | Clamps its input between a minimum and a maximum |
| `rate_limiter` | `signal` | `rise`, `fall` | Limits how fast its output rises and falls, in units per second |
| `switch` | `signal` | none | Passes `in1` when `cond` is true, otherwise `in2` |
| `unit_delay` | `signal` | `init` (optional, 0) | Delays its input by one step |
| `lag` | `control` | `k`, `t` | A first-order lag with the gain `k` and the time constant `t` in seconds |
| `lead_lag` | `control` | `t1`, `t2` | A lead-lag filter: `t1` is the lead time constant and `t2` the lag time constant |
| `pid` | `control` | `kp`, `ki`, `kd`, `tf`, `min`, `max` | A PID controller. `in` is the error. `tf` filters the derivative, and `min` and `max` limit the output. The integral stops while the output is at a limit and the error pushes it further |
| `agc` | `frequency` | `ki` (optional, 0.1), `bias_mw_per_hz`, `limit_mw` | Automatic generation control. It integrates the frequency deviation `df_hz` into the correction `z` in MW, within plus or minus `limit_mw` |

## Industrial blocks

The `industrial` palette group is the field-device layer between a controller and the process. Its blocks lower onto
the same engine as the signal blocks (`ode` and `follow` states), plus the seeded `gauss(seed, n)` expression function
and the `modes:` list on input tags. A sensor, actuator and belt each have a writable **fault tag** `<id>.fault` (see Faults below).

| Block | Ports | Params (default) | Behaviour |
|---|---|---|---|
| `sensor` | in `in`; out `out`, `ok`, `fault` | `min`, `max` (required, `min < max`), `gain` (1), `offset` (0), `t` (no lag), `step` (no quantising), `noise` (`none`; `jitter` or `gaussian`), `amplitude` (0, only with noise), `seed` (0), `drift_rate` ((max - min) / 100 per s), `init` (`min`, the lag start) | per step, in this order: `c = gain * in + offset`; a first-order lag of time constant `t` from `init`; plus noise; rounded to the nearest `step`; clamped to `[min, max]`; then the fault mode. `ok` is 1 while the mode is `ok` |
| `actuator` | in `cmd`, `powered` (optional); out `position`, `error`, `at_limit`, `ok`, `fault` | `min` (0), `max` (1), `stroke_s` (10, time to travel the full span), `deadband` (0), `init` (`min`) | `position` moves toward `clamp(cmd, min, max)` at `(max - min) / stroke_s` per second, and ignores a command within `deadband` of the position (except one at an end of travel, which is always reached); `powered` low stops it mid-travel (as for `valve`). `error` is the clamped command minus the position, `at_limit` is 1 at either end, `ok` is 1 while the mode is `ok`. Modes `ok stuck fail_min fail_max`: `stuck` stays put, the others drive to an end at the normal rate |
| `belt` | in `run`, `feed` (optional); out `speed`, `travel`, `eye`, `exit`, `count_in`, `count_out`, `on_belt`, `blocked`, `jammed`, `tripped`, `fault` | `length` (m), `max_speed` (m/s) required; `accel_s` (2), `max_items` (64, 1 to 4096), `pitch` (`length / max_items`), `eye_window` (`pitch`), `slip` (0.5, 0 to 1) | `speed` follows `clamp(run, 0, 1) * max_speed` at `max_speed / accel_s` per second; `travel` is its integral. Each rising edge of `feed` through 0.5 puts one item on (a `feed` held high is one item); it leaves when `travel` has moved `length` since then. `eye` is 1 while an item is within `eye_window` of the end, `exit` 1 on a step in which one left, `blocked` 1 on a step in which a put was refused (belt full or items closer than `pitch`). `jammed` is 1 while the mode is `jam` and `run` is above 0, `tripped` 1 while the mode is `overload`. Modes `ok jam slip overload`: `jam` ramps the speed to 0 while `run` stays on; `slip` ramps it to `1 - slip` times the demand (`speed`, `travel` and the items move at that speed); `overload` is a drive trip: the speed ramps to 0 and `tripped` stays 1, whatever `run` does, until the mode is written back to `ok`. With `jam` and `overload`, items stay where they are and resume in order |
| `motor` | in `run`, `speed_set` (optional, 1), `voltage` (optional, per unit), `trip` (optional); out `speed`, `running`, `tripped` | `start_s` (10), `stop_s` (10), `min_speed` (0), `max_speed` (1), `v_min` (0.9), `eta` (1) | a motor or a variable speed drive, see below |

The **motor** is also the variable speed drive: wire `speed_set` for a drive, leave it open for a fixed speed motor.
While `run` is true `speed` ramps toward `clamp(speed_set, min_speed, max_speed)`. Else it ramps to 0. A ramp from 0 to
1 per unit takes `start_s` up and `stop_s` down. While `run` is true, `voltage < v_min` or a true `trip` latches
`tripped` and the speed ramps to 0. A trip or a dead bus is not an instant stop: the speed takes `stop_s` to come down,
and a wired pump keeps turning in that time. For a motor that must stop when it loses its supply, set a small `stop_s`.
The restart rule: the latch holds, also after the voltage comes back, until `run`
is false. Then `run` true starts the motor again. The ramp times, `v_min` and `eta` are assumptions, not sourced
figures. Set them for your machine. A motor has no fault tag: drive its `trip` input instead. There is no conveyor
timer block: the `TON` and `TOF` timers of a `plc` do that job ([ladder](ladder.md)).

The belt moves **discrete items**, not a flow, in a `lines:` transport line (`<id>.q`, see the model format): items
store the distance travelled when they were put on, so a stop holds them and a ramp moves them by the integral of
speed. An item leaves **never early** and at most about 1.5 steps late (one step of sampling plus the half-step `travel` lag below), and `travel` reads at most `max_speed * dt / 2` low
because the follow state's speed is sampled at the start of each step. Start-up closed forms: `travel = max_speed /
(2 accel_s) * t^2` for `t <= accel_s`; a lone item put on at rest leaves at `sqrt(2 length accel_s / max_speed)` if
that is within the ramp, else `accel_s / 2 + length / max_speed`; a stop of `S` seconds at zero speed delays every
exit by `S + accel_s` (ramp down and up). `exit` and `blocked` last one step and `eye` about one `eye_window`
(0.05 s at 2 m/s with the default 64 items), so a `plc` with `scan` above 1 misses them silently: scan every step
(`scan` 1) in the `plc` that counts items, or count with `count_out`. The runnable example is
`docs/examples/industrial-line.yaml`.

`noise: jitter` adds `amplitude * 0.5 * (sin(7.3 c + seed) + sin(11.9 c + 1.7 seed))`, `c` a private clock in seconds,
so it never exceeds `amplitude`. It is **repeatable, not statistical**: the same seed gives the same wobble every run.
`noise: gaussian` adds `amplitude * gauss(seed, k)` at step `k`, a 12-term Irwin-Hall approximation (the sum of 12
uniform numbers minus 6) of a standard normal number, **bounded at 6 sigma** and bit-for-bit reproducible across
platforms; the stream is chosen by `seed`. The sample index `k` counts the file's `dt` ticks (as `zoh` does), so a run
at a different `--dt` still samples at the file's ticks. `amplitude` with `noise: none` is refused, not ignored.

**Faults.** A sensor's tag `sensor1.fault` is an analog input with modes `ok stuck fail_high fail_low drift no_reading`; its value
on the wire is the **index** of the mode (`ok` 0 to `no_reading` 5) and the tag's range `0..5` is enforced by the usual write
check, so a write of 6 is refused. A fractional write acts as the nearest mode (2.4 is `fail_high`) and reads back as
written. `stuck` holds the last reading (a sensor set to `stuck` before its first step has none yet, so it holds `init`, or `min` without one), `fail_high` gives `max`, `fail_low` gives `min`, `drift` moves the reading away
at `drift_rate` up to the span and snaps back to 0 when the mode returns to `ok`. `GET /api/diagrams/{name}/tags` lists
the tag writable, with `min`, `max` and `modes`; the tag exists in every compile mode (`tags`, `check`, `bundle`,
`simulate` and a run). An `input` block with the same tag is refused with both names.

`no_reading` is a sensor that is switched off or taken out for repair. A published value has to be a number, so the
reading is `min` (as a dead 4-20 mA loop reads), `ok` is 0, and the fault tag tells it apart from a real `min`: read
`sensor1.fault` with the reading. Studio's plots leave a gap with the words "no reading" in it. A drift ends with it, so
`drift`, `no_reading`, `ok` is a repair as in a plant: a reading that moves away, no reading, a good reading. A control loop
does not know: it sees `min` and acts on it. In `docs/examples/industrial-line.yaml` the belt then runs at full speed.
Plants put the loop in manual before the sensor comes out; to model that, switch the controller's input or output on `ok`.

In Studio the tag has a mode name, not a number. The inspector of a device block lists its fault tag and the modes in
order ("Fault tag sensor1.fault: 0 ok, 1 stuck, ..."); the live controls show it as a select of mode names that writes
the index; a timed write in Simulate picks the mode from a select; and while a run goes, a node whose mode is not `ok`
shows the mode name as a red badge on its top edge.

**Over the probe, Modbus and DNP3.** A model input with `modes:` (a device's `<id>.fault`) is writable over the bennu REP
(`ferrofire probe write sens.fault=2`, the same write the Modbus and DNP3 front ends send), range checked, without an
`input` block; tested for the probe and, end to end, for Modbus (`tests/it_fd/fd_fault.rs`: a field device maps a holding
register to `sens.fault` and `valve.fault`, a client writes a mode, the provider's sensor and actuator outputs follow).
DNP3 analog outputs are tested in the same file. An input without `modes:` is still refused.

**Reading a fault tag back.** By default the provider does not publish `<id>.fault`, and `QUERY` does not list it. A
field device then reads back its own copy of the last write. To read the provider's mode, publish the tag: wire the
device block's `fault` port to an `output` block with the same tag.

```yaml
  - {id: sf, type: output, params: {tag: sens.fault}}
wires:
  - {from: sens.fault, to: sf.in}
```

If the diagram has a `publish` list, add `sens.fault` to it. A field device must then list `sens.fault` in its
`<input>` (to read it) and in its `<output>` (to write it). Studio writes both into the `config.xml` of a device that has
the point. The Modbus holding register and the DNP3 analog output status then follow a mode that another client wrote.

Write by name where a write is parsed from text: the run writes API takes `"jam"` for `belt1.fault` (a refusal lists
the modes), and `ferrofire check --write belt1.fault=jam@40`. Every Studio write takes the name: run writes, simulate
writes, scenario writes, saved scenarios and their MCP tools. When Studio refuses a write to a tag with modes, the reason
lists the mode names.

## Hardware blocks

The `hardware` palette group lowers onto the model's `hardware:` key (docs/hil.md part 2): each block is one device named
by the block id. All but `sel_ams` are Modbus TCP devices, and each point is the symbol `id.point`. A point read from the device (`dir: in`) is an
**output** port of the block, a point written to it (`dir: out`) an **input** port; every block also has output ports `ok`
(1 while the device answers) and `age_ms` (time since the last answer). An input port nobody drives is optional: its point
is left out of the device, so the device keeps whatever it holds. Nothing opens a socket in `simulate`, `check`, `explain`
or an MCP run: the diagram only drives hardware when `ferrofire run` is started with it (or a studio run armed in Hardware
mode), and until then every `in` port reads its `initial`. Two Modbus blocks on one endpoint and unit id are refused (compared as written, with case and `localhost` folded to 127.0.0.1; a
host name and its IP address are not seen as one device), as are two points with one name in a block.

| Block | Ports | Params (default) |
|---|---|---|
| `modbus_device` | out `ok`, `age_ms`, and one port per point | `endpoint` (required, `host:port`, `tcp://` allowed), `unit_id` (1), `period_ms` (20), `watchdog` (0; 1 rewrites every output at least every 250 ms), `points` (required) |
| `labjack_t4` | out `ok`, `age_ms`, `ain0`..`ain3`; in `dac0`, `dac1`; `fio4`..`fio7` out by default, in when `fioN_dir: out` | `endpoint` (required), `unit_id` (1), `period_ms` (20), `fio4_dir`..`fio7_dir` (`in`) |
| `arduino_modbus` | out `ok`, `age_ms`, `a0`..`a3` (volts), `d2`..`d5`; in `dac0` (volts), `d6`..`d9` | `endpoint` (required), `period_ms` (20); unit id 1, watchdog always on |
| `sel_ams` | out `ok`, `age_ms`; for each listed channel in `ch<N>_mag`, `ch<N>_ang` (degrees), `ch<N>_freq` (Hz) | `endpoint` (required, serial port path), `baud` (9600), `channels` (required) |

A `points` entry is `{name, address, table, type, order, dir, initial, safe, min, max}`: `name` (a lowercase id, not `ok` or `age_ms`) and
`address` are required; `table` is `coil`, `discrete`, `holding` (default) or `input`; `type` is `bit` (default on a coil or
discrete input), `u16` (default otherwise), `i16`, `u32`, `i32` or `f32`; `order` is `big` (default, high word first) or
`little`; `dir` is `in` (default) or `out`; `initial` is what an `in` point reads until the first answer, `safe` what an `out`
point is set to on a clean stop and on Disarm, and only a wired `out` point is ever written, so an `out` point nothing drives keeps
whatever the device holds and gets no `safe`. Both default to 0 and must fit the type (a `u16` takes 0 to 65535, an `f32` must be
finite). `min` and `max` hold an `out` point to a range before it is written. Either one can be left out. A `min` above `max` is refused. The presets hold the T4's DAC0 and DAC1 to 0 to 5 V. They hold the UNO Q's DAC0 to 0 to 3.3 V.
Unit id 0 is accepted, but a device may not answer it. The presets fix the maps: the T4's AIN0..3 are float32 at 0,
2, 4, 6, DAC0 and DAC1 float32 at 1000 and 1002, FIO4..7 uint16 at 2004..2007; the UNO Q's A0..A3 are float32 input registers
at 0, 2, 4, 6, DAC0 a float32 holding register at 1000, D2..D5 discrete inputs at 2002..2005 and D6..D9 coils at 2006..2009.

A `sel_ams` block drives a SEL Adaptive Multichannel Source (AMS). It was tested against a simulated AMS only. For this
block `ok` is 1 when the port is open and the setup is written. It does not show that an AMS listens. `age_ms` is the time
since the last bytes from the AMS (since the start before the first ones). Each entry of
`channels` is `{ch, scale, max}`, and all three are required. `ch` is 1 to 12. `scale` is raw counts per unit of `mag`, and
`mag` is held to `0..max`. Measure the scale with the relay disconnected, because a wrong value puts the wrong voltage on the
relay. An input with no wire reads 0 for magnitude, 0 for angle and 60 for frequency, so every listed channel is sent. Two
`sel_ams` blocks with the same `endpoint` string are refused. The inspector shows `channels` (and the `points` of a device block)
read only. Edit them in the diagram YAML or with the `set_params` op. See [SEL AMS](hil.md#sel-ams).

### Hardware mode

Only a studio page that was walked through the arm steps drives hardware. `POST .../run` with `hardware: true` opens the
diagram's devices and writes their outputs; the default is `false`, and no MCP tool takes the flag or arms (a run
started with `run_start` never opens a socket to a device). A run of a diagram with no hardware block stays `off`
whatever was asked.

The editor shows a **Hardware mode** button for a diagram that has a hardware block, off on every page load and again
whenever a run ends. Turning it on opens four steps: a warning; the devices (block, endpoint, the outputs and their `safe`
values, watchdog); the result of `hardware/check` (what each device answered, or why it did not; a `sel_ams` shows "port
opened, AMS not asked", because the check writes nothing to it, or "port not opened"); a confirm, which stays
disabled until the check has come back. Cancel leaves the mode off. With it on, Run live starts an armed run and a red
**HARDWARE LIVE** banner with a **Disarm** button stays up. Disarm (`POST .../run/disarm`) writes every output its `safe`
value, waits until they are written (30 s at most; a device that is down gets them when it is back) and stops writing, but
the run keeps reading, and the banner becomes a "disarmed" note (`hardware: "disarmed"`). While a device is down the status is
`"disarming"` instead (the banner says so) and turns `disarmed` once every device has them. The first attempt stalls the run's
tick by up to the device timeout x (outputs + 2) per device. Stopping the run also writes the
`safe` values. The page's live connection (`/api/events`) closing, a reload or a closed tab, disarms every armed run, whichever page armed it (a second tab closing disarms the first tab's run too; the banner then shows
the truth). A run armed over the raw API with no event stream open is not protected by this: disarm it with `run/disarm`. SIGINT or SIGTERM to `ferrofire studio` stops every run first, so each device gets its `safe` values
before the process exits; a SIGKILL or a crash cannot, and a device without a watchdog then keeps its last outputs. The
`hardware/check` opens its own connection to each device, even while a run is armed on it; a device that allows one
connection only may refuse the check or drop the run, so check before arming.

**Example.** `data/models/hil-loopback.yaml` wires DAC0 to A2 and D6 to D2 on an `arduino_modbus` block (jumper the pins on the board). On the UNO Q, `arduino_modbus` `a0` and `a1` always read 0: those pins are the DAC outputs and are not sampled.

## Expressions

Model expressions (outputs, `ode`, `drive`, block formulas) are evaluated in `f64` with Rust's rules, and none of them
raises an error at run time. The corners, each pinned by `tests/verify_engine.rs`:

- `max(NaN, 1)` and `min(NaN, 1)` are `1`: a NaN argument loses to a number.
- `clamp(x, lo, hi)` is `min(max(x, lo), hi)`: `clamp(NaN, 0, 1)` is `0`, and with `lo > hi` the upper bound wins, so `clamp(1, 2, 0)` is `0`.
- `%` takes the sign of the left operand: `-7 % 3` is `-1`, `7 % -3` is `1`; `5 % 0` is NaN.
- `^` and `pow` of a negative base with a fractional exponent are NaN: `(-8)^(1/3)` is NaN, as are `sqrt(-1)` and `ln(-1)`; `ln(0)` is `-inf`.
- Overflow and division by zero give infinities, not errors: `exp(1000)` is `inf`, `1 / 0` is `inf`, `0 / 0` is NaN.
- NaN `==` anything is `0` and `!=` is `1`; `sign(NaN)` and `step(NaN)` are `0`; `!NaN` is `0`; `NaN ? a : b` is `a` (any value other than `0` is true).
- A NaN or infinity in a published output does not go to the wire. The last finite value is sent (see `datagram-v1.md`). A Studio run stops with an error that names it.

## Ladder blocks

| Block | Group | Params | Ports |
|---|---|---|---|
| `plc` | `control` | `program` (text, required: a key of the diagram's `programs`), `scan` (whole number of `dt` steps, at least 1, default 1) | one per `%I` variable (input) and `%Q` variable (output), named by the variable. Scan model: [Ladder logic](ladder.md) |

A program is `{vars, rungs}` or `{st: "<text>"}` in [Structured Text](ladder.md#structured-text).

A ladder program is data on the diagram, a top-level `programs:` map that is left out of the file when empty (so every
existing model keeps its bytes). Several plc blocks may share one program. Shape:

```yaml
programs:
  start_stop:
    vars:                       # name, optional address, type BOOL | INT | REAL | TIME, optional init
      - {name: start, address: "%IX0.0", type: BOOL}
      - {name: motor, address: "%QX0.0", type: BOOL}
      - {name: seal, type: BOOL}          # no address, or %MX/%MW: internal, no port
    rungs:                      # top to bottom; a rung is a list of series elements
      - - {parallel: [[{contact: start}], [{contact: seal}]]}
        - {contact: stop, nc: true}
        - {coil: motor}
```

Addresses: `%IX`/`%QX` 0.0 to 127.7 (`BOOL`), `%IW`/`%QW` 0 to 1023 (`INT`), `%ID`/`%QD`/`%MD` 0 to 1023 (`REAL` or
`TIME`); `%ML` and anything else are refused. A timer `preset_ms` is a number or the name of a `TIME` variable. Elements are
`contact`, `coil` (`mode` normal, set or reset), `timer`, `counter`, `compare`, `move`, `math` and `parallel`. Errors
read `block.program.rung N: ...`. Every element runs; see [Ladder logic](ladder.md).

## Devices

A diagram can name the RTUs and FEPs in front of its provider. Studio writes one `config.xml` for each, for
`ferrofire field-device --file` (see [Field device](field-device-config.md)). The list is the optional top-level
`devices` key of the diagram. A diagram without it is written as before.

```yaml
devices:
  - name: rtu1
    kind: rtu
    protocol: modbus
    points:
      - {tag: tank.level, at: 0, min: 0, max: 5}
      - {tag: motor, at: 1}
  - name: fep1
    kind: fep
    protocol: dnp3
    polls: [rtu1]
```

Set the list with the `set_devices` op, which replaces it: `{op: "set_devices", devices: [...]}`. Undo works as for any
edit. The **Devices…** button of the editor does the same.

| Key | Default | Meaning |
|---|---|---|
| `name` | | Letters, digits, `_` and `-`. It is also the file name, so two names cannot differ only in case |
| `kind` | | `rtu` or `fep` |
| `protocol` | | What the device serves: `dnp3` or `modbus` (TCP). Others are refused |
| `listen` | `tcp://0.0.0.0:502`, or `:20000` for DNP3 | Where its server listens. The dialog gives a new device a port no other has |
| `address` | 10 | DNP3 link address |
| `host` | the `listen` address, or `127.0.0.1` for `0.0.0.0` | RTU: the address a FEP uses to reach it |
| `server` | `tcp://127.0.0.1:5555` | RTU: the provider's request port |
| `publish` | `udp://*;239.0.0.1:40000` | RTU: the provider's publish endpoint, the same text as `--publish` |
| `points` | | RTU: its tags. FEP: filled by Studio from the RTUs it polls |
| `polls` | | FEP: the RTUs it polls |

**Which tags.** A device serves published tags, and mode selectors such as `<id>.fault`. The provider takes no write to
an input that no `output` block publishes. To control such an input, add an `output` block with its tag. A published tag
is an input point (binary input, discrete input, input register). A writable one is an output point (binary output,
coil, holding register).

**Point numbers.** `at` is the DNP3 index or the Modbus address. Studio gives a new point the next free number of its
device and stores it in the file. A tag added later renumbers none. The next free number is the one after the highest
the device has, so if you remove the tag with the highest number, the next new tag gets that number. The numbers are unique in the device, not in each
table, so one table can have gaps.

**Ranges.** A Modbus analog register is scaled over `min` and `max`. Without them it uses the write limits of the tag,
and without those -1000 to 2000. A value outside the range is clamped. No file is written for a Modbus range whose `min` is not below its `max`. DNP3 analog points are sent as floating point,
with no range.

**FEP.** The FEP polls its RTUs once a second in `fep` mode (see [Field device clients](field-device-clients.md)) and
serves their points again. Two RTUs of one FEP cannot share a tag. A FEP cannot poll a FEP.

No file is written if a polled RTU has the same `host` and port as another RTU, or if a FEP listens on the port it uses
to reach an RTU on `127.0.0.1` or on its own `listen` address.

**Check.** Every file is loaded as `field-device --strict` loads it before it is returned. A tag that no longer exists
is a warning of `validate` and of the dialog, and no file is written until it is fixed. `bundle` writes each file as
`bundles/<diagram>.<device>.xml` beside the provider, and fails if a device does not generate. It first removes every
`bundles/<diagram>.*.xml`, also a file that you put there.

## Range

The Range view shows a SCEPTRE range: the hosts, the networks and the ferrofire field devices. It checks that the field
device configs and the provider agree. It can also test a field device and show every write that a person makes at a
terminal. For a walk-through, see the [Studio guide](studio-guide.md#range).

Start Studio with `--range DIR`, or send the files to `POST /api/range`. `DIR` holds the scenario file, the topology file
and the field device configs (`injects/override/<host>_config.xml`, or `<host>/config.xml`). An optional `range.yaml` maps
a host to its control port (`control:`) and a host to a forwarded `address:port` (`reach:`). A `reach` key `host` replaces the
provider endpoint, or the control endpoint of a host, when Studio opens a socket. A key `host/protocol`, for example
`rtu-1/modbus`, replaces the port of that protocol. A `reach` address does not add an address to
the range. Studio refuses an interface address that is not an IP address, and a `control` or `reach` value that is not
`<ip>:<port>`: each is an error in the issues list. The Sync tab checks the devices of the first provider. Press the `Range` button in the
header to open the view.

Without `--range` the Range view has a list of the ranges in the folder of `--dir`: each subfolder that holds a scenario and
a topology. Choose one and Studio shows it and connects. With two or more ranges, the list also stands beside the Connect
button, so you can go from one range to another. That ends an arm, and the feed starts empty. Before you choose, the other
range routes answer 404.

A link can name what to show: `/?range` opens the Range view, and `/?diagram=NAME` opens a diagram. With `/#range` and
`/#diagram=NAME`, a page that is open already changes to it and does not load again, so its plots and answers stay. A link
never opens or connects a range: a person does that with the list or the Connect button.

`--range-connect` connects at start, as the Connect button does. Studio still polls only while a browser page listens to
`/api/events`. A host that does not answer does not delay the start. With `--mcp-stdio` there is no page, so Studio polls
nothing and records no events. `range_test` works there.

Check a range without a browser:

```sh
ferrofire studio range check --dir tests/fixtures/range/soap [--server tcp://172.16.1.2:5555] [--warnings]
```

It prints the issues, the drift and the values that a Modbus register cannot carry. It exits 1 when one item is an error. With
`--server` it also asks the provider for its tags. This is the only part of the command that opens a socket.

A Modbus register has 65536 counts over its range (`min-value` to `max-value`). The check finds the values that get lost there.
Each line names the host, the tag, the register and the file:

| Line | What is wrong |
| --- | --- |
| `yes_no_value` | A yes/no input of the model takes only exactly 0 or 1, and the register has no count for one of them. Over 0 to 1000, count 65 is 0.991836 and count 66 is 1.007095. The provider refuses both, and the master sees no error. |
| `outside_register` | The model reaches a value outside the range. A direction of -1 reads as 0 over 0 to 1000. |
| `gateway_scale` | The `scale` in `opc_gateway.json` is not the range in `config.xml`. |
| `zero_value` | 0 reads back as another value. Over -600 to 1800 it reads as -0.027466. Only with `--warnings`. |
| `coarse_step` | The value has fewer than 100 steps between its lowest and its highest value in the model. Only with `--warnings`. |

The first two are errors when a gateway of the range uses the register, or when no other point of the device can carry the
value. If a point can, the line names it. If no gateway uses the register, the line is a warning, and only `--warnings` shows it.
The Sync tab shows the errors too.

The check needs the provider model for all lines but `gateway_scale` and `zero_value`. It reads the file that `model:` in the
scenario names, from `<dir>/injects`. It runs the model for 600 seconds of model time with the `<logic>` of the field devices,
and it works on that for 5 seconds at most. Nobody writes in that run, so a value that comes only after a write of an operator
is not found. A ladder program is not in the run. The check says so when it leaves something out.

phenix writes the `config.xml` files when it starts the experiment, so a topology directory often has none. The check then
names each Modbus host that it could not look at. To check it, copy its file to `<dir>/<host>/config.xml`.

### Tunnels on a phenix range

A phenix range has no host route to the guests. `range tunnel` opens one `mm cc tunnel` for each TCP endpoint of the
range and writes the `reach` map:

```sh
ferrofire studio range tunnel --dir DIR --namespace EXPERIMENT --host-ip 192.0.2.10
```

`--host-ip` is the address of the minimega host, as Studio reaches it. The ports start at `--base-port` (42000) and
count up. The command needs `mm` on the `PATH` and `miniccc` in each guest. A script that runs `minimega -e "$@"` is
enough. Studio itself runs no minimega command.

- It replaces the `reach:` block of `DIR/range.yaml` and keeps the other lines. A tunnel that fails keeps its old entry,
  and the command exits 1. An old entry is removed when a new tunnel now holds its address.
- A tunnel port is open on the minimega host to every machine that reaches that host. The control port and the provider
  have no password. Use a private network.
- When `mm` prints text on stderr, the command looks for the tunnel in `cc tunnel list`. minimega in the phenix container
  logs each command there, and in a cluster the hosts without the VM answer `vm not found`.
- In a cluster a tunnel listens on the host that runs the VM. The command writes the one `--host-ip` for every tunnel. Change the addresses
  in the `reach` map by hand. This is not tested on a real cluster.
- minimega creates a namespace when a command first names it. A mistyped `--namespace` leaves an empty namespace, and
  every tunnel fails. Remove it with `mm clear namespace NAME`.
- BACnet is UDP, so it gets no tunnel.
- With minimega 3.4.0 a connection through a tunnel stays open in the guest after its client closes it normally, also after
  the tunnel is closed. A DNP3 field device serves one master, so such a connection holds that place until the field device
  restarts. The connect check and the protocol polls of `Test` in Studio close with a TCP reset, and minimega passes that on. Another client can still hold the
  place. So can Studio when a port forward is between it and minimega, because the forward turns the reset into a normal close.
  Lima's port forward on a Mac does this. Then do not test a DNP3 device while its real master has to reach it.
- `Test` always finds a tunneled port reachable, because minimega accepts the connection first. The later steps of the
  test show whether the device answers. The control port needs a field device that runs with `--control`.
- `range check --server` does not use the `reach` map. Give it the tunnel address, for example `tcp://192.0.2.10:42000`.
- A tunnel stays open until you close it. A second run with the same ports keeps the tunnels that are open. A port that
  something else uses is a failure. List the tunnels with
  `mm namespace EXPERIMENT cc tunnel list all` and close one with `mm namespace EXPERIMENT cc tunnel close VM ID`.

### What the view shows

- Hosts stand in columns by role: providers, field devices, the SCADA side, then the rest. A large group wraps into more
  columns, in host name order. The view can zoom out to fit a large range. Use the zoom buttons or the mouse wheel to
  read one part of it.
- A host node has its role, its address and its health: `ok`, `slow`, `down`, `unreachable` or `not_polled`. A field device with no control endpoint is `not_polled`: Studio never asks it. The provider is never `not_polled`. A plain host such as an HMI is not drawn at all (see the hidden count). The health is in words, not
  only in colour. Before Connect the node says `not connected`.
- The Node tab lists the tags of the host, its interfaces and its endpoints. The tags that take a value come first, each with
  what it can take, the value now, a new value and `Send` (see "Send a value"). The other tags are under "Read only tags".
- An `fd-server` host has points before any `config.xml` exists. Studio derives them from the scenario: the `infrastructure`, and
  the device list under each protocol key. It uses the same device type table and the same address counters as the SCEPTRE
  app. `modbus` and `modbus-serial` share the Modbus counters. The result is in `points` of the node (`name`, `output`, `protocol`, `regtype`, `addr`). A device that Studio cannot
  derive gives a warning that names the host. The Sync tab does not use these points. It still uses the `config.xml`.
- The Sync tab lists what differs between the configs and the provider: a tag that a field device lists and the provider
  does not serve, a provider tag that no device maps, an endpoint that points at the wrong place. The provider `QUERY`
  lists tag names only. So Sync cannot tell whether an output tag is writable, and it has no `read_only_output` or
  `unowned_output_tag` item.
- The Test tab runs a ladder of read-only steps on one host: connect, query, read every tag, ask the device for its status.
  Then it polls each DNP3 and BACnet port as a master, and IEC 104 ports when you tick the box (see "The master poll").
  It writes nothing.
- The Arm tab arms Studio, tests the path to the provider without changing anything, and shows the audit lines. Armed, Studio
  can send a value (Node tab), test the path and push a config (Sync tab, see "Push a config").
- The write feed lists each write that a field device received and each write that Studio sent, newest first, with the person (`BY=`), the way it came in
  (`tui`, `control`, `modbus`, `dnp3`, `opcua`, or `provider` for a write from Studio), the tag as the provider calls it, the value and the state. A Modbus or DNP3
  write has the address of its sender. A column says where the write came from (see "Where a
  write came from"). It also lists the tags that moved after the write.
  With no write yet, the feed says what makes one, and has a button for the next step: `Connect` or `Send a value`.
  `repeat 3` marks a command that came three times for a value the tag already held. Such a run is one row, with the time of the last one.
- The impact plot shows the last 120 s of the written tag and the 3 tags that moved most, with a dashed marker at each
  write of those tags. A switch in the plot picks the source. "Since page open" draws the changes the page has seen and
  starts empty after a reload. "Server history" reads `GET /api/range/history`: Studio keeps the last 120 s of each tag
  (480 points at most for each tag) while it is connected, so the plot is full at once. The page remembers the choice.
  The default is "Since page open". The plot uses the clock of the server, so a browser with a wrong clock still lines up
  the markers. It moves on by itself while nothing changes. The 3 tags are the ones with the biggest change against their
  span. Studio clears the server history when it connects again.

### Send a value

Select a host, then use "Tags you can write" in the Node tab:

1. Choose or type the new value and press `Send`. The line of the tag says what it can take.
2. If Studio is not armed for this host, the arm dialog opens there. It names the value. Press the red `Arm ... and send`
   button: Studio arms and sends the value at once.
3. Read the result under the tags, for example `Sent start = 1: was 0, reads 1 now.`

The value goes straight to the provider, to the endpoint that the field device writes to. It does not go through the field
device, its protocol or the HMI. So it tests the process and not the way of an operator. To test that way, write on the HMI or
with `ferrofire opc write`.

- A field device lists the tags of its `<output>`. The provider lists the tags that all its devices write. A gateway sends
  nothing: it lists each tag that an operator can write, and the RTU that the write ends in, with a button that opens it.
- The limits come from the model that `model:` names in the scenario (see "Reading a write"). With no model they come from the
  `min-value` and `max-value` of the register or the point in `config.xml`. When more than one field device writes the tag, a
  value has to be inside the limits of all of them. When the files give no limit, the line says so and
  Studio takes any number. The server checks the limits too, and refuses a value outside them.
- Studio reads the tag after the write, for about two seconds, until it shows the new value. On a device with control logic it
  looks longer: the logic can put its own value back. Then the answer says so, for example
  `it read 1, then went back to 0: the logic of rtu-1 sets this tag`. A write from the HMI goes back the same way.
- Each send is in the audit file twice: the attempt with the old and the new value, and the result.

### Decoys

A decoy is a field device that nobody has a reason to talk to. Mark it in the topology file, or with `decoy: true` in the
scenario metadata of the host:

```yaml
nodes:
  - labels: {decoy: "true"}
    general: {hostname: rtu-3}
```

The node then has the word `decoy`. When a host contacts it, the node gets an alert with the address of that host, and the
same alert stands above the write feed: when, from where, by which protocol, how often, and what it wrote. The Node tab of the decoy has
the full list. The alert stays until the decoy starts again.

Studio reads this on the control port of the decoy (`contacts` in `STATUS`), so start the decoy with `--control`. An older
ferrofire on the decoy does not report contacts, and the health text of the host says that.

These are no alert: a host that the range links to the decoy (its provider, and a gateway that polls it), Studio itself, and a
write that Studio sent. If a port forward or a NAT stands between Studio and the decoy, the test of Studio shows as an unknown address.

Studio does not see everything:

- It sees Modbus, DNP3 and IEC 104 connections. It does not see a ping, an ARP scan, or a try on a port that the decoy does not
  serve. A packet capture on the decoy finds those.
- On an OPC UA, IEC 61850, ICCP, SCPI or BACnet server it sees a write, but not a connection that only reads.
- The device keeps the last 64 addresses.

### Running config

The Sync tab has a "Running config" card for each field device that has a `config.xml`. Only an `fd-server` host can be
compared. An `fd-client` host is always `unknown`, because Studio gives it no control endpoint. The card compares the
SHA-256 that the running device reports (`config_sha256` in `STATUS`) with the SHA-256 of `DIR/<host>/config.xml` or the
override file that the range was loaded from. Studio reads the file again at each check. A range that came from a POST
has no directory, so Studio uses the text that it received.

The answer of `GET /api/range/sync` has `configs: {host: {state, why, file_sha256, device_sha256, push, undo}}`.
`push` is `null` or `{path, why}`: the push path and, when a push cannot work, the reason (no regular file there, or its
folder is not writable). `undo` is true when this Studio run can undo a push. `GET /api/range` lists the hosts with a
push path in `push_hosts`. `state` is `same`, `different` or `unknown`. `unknown` has the reason in `why`: Studio is not connected, the host has no control endpoint, the
device did not answer or does not report a hash (an old version), or Studio cannot read the file. The control port has no
password, so the hash is information only. A change of only the ladder file does not show.

A device that `ferrofire watch` runs needs the control port for this. `watch` starts its firmware with no extra flags, so
make the firmware a script. The control port also takes writes to the tags, with no password. Bind it to the management
address or keep it on the management network.

```sh
#!/bin/sh
exec /usr/local/bin/ferrofire "$@" --control tcp://<management-ip>:1340
```

### Push a config

Studio can write the config file of a field device to the file that `ferrofire watch` watches. `watch` then restarts the
device, and Studio shows the new hash. Studio has no other transport. A guest that Studio cannot write to as a file
cannot be pushed.

**Name the path.** Add `push:` to `range.yaml` in the range directory. A relative path starts at the range directory.
Only field devices count, and another name shows as a range issue. A range that came from a POST has no push path, because a request can never name a path.

```yaml
push:
  rtu-1: ../live/rtu-1/config.xml
```

**Run the device under `watch` with its control port.** Studio needs the control port to see the hash, so make the
firmware a script, as shown in "Running config". Then start it, for example
`ferrofire watch --firmware /etc/ferrofire/fw --file /etc/sceptre/config.xml`. An `fd-client` host has no control
endpoint in Studio, so the confirm text warns that Studio cannot check the result, and after the push it says that it cannot see the hash of this host.

**Files and users.** The new file keeps the mode of the old one, but its owner is the Studio user. It keeps the group only
when the Studio user is a member of that group. Run Studio and the device as the same user, or make the file readable by
all, or by a group that Studio and the device are both in. When the device runs in a container or a guest,
mount the folder that holds the config, not the single file: a rename does not reach a single-file mount.

**Push.** Arm the host, then open the Sync tab. `Push config` shows when the state is not `same`. The confirm names the
host, both paths and both hashes. The device restarts, so its protocol sessions, held values and write ledger are lost.
Studio then asks for up to 15 seconds for the new hash. If it does not come, check that `watch` watches the path that
`range.yaml` names.

Before it writes, Studio checks these points. Each refusal leaves the file as it was.

- The file is the one you saw (same SHA-256) and is at most 2 MiB.
- The check that the device makes when it loads a config passes (not `--strict`). A relative ladder file is found beside
  the push path, as the device finds it. A device built with other features can still refuse a file that Studio accepts.
- The target exists, is a regular file and does not hold these bytes already. Studio never creates a new target.
- The audit line can be written.

Studio keeps the old file as `<target>.studio-undo` and renames the new file over the target. A symlink stays a symlink.
`Undo last push` puts the old file back, one level. It works while this Studio process runs, while `range.yaml` names the
same file, and while the file still holds what Studio wrote. A device that does not answer can be armed and undone.

The hash covers the config file only. A change of a ladder file alone does not show.

### The master poll

The Run test button also reads each DNP3 and BACnet port of a field device as a real master. It reads IEC 104 ports
only when you tick `Also poll IEC 104`, which is off at first. The arm check and the MCP tool `range_test` poll nothing.
The route polls only with `?poll=true`, and polls IEC 104 only with `?poll=true&iec104=true`.

A device with room for one master may refuse this session or drop its other master. The ferrofire DNP3 server closes the
new connection.

IEC 104 is worse. The ferrofire server sends its periodic report only to the connection that opened last, and to none
after a connection closes. A STARTDT also stops the other masters. So after a poll the other master stays connected, but
gets no periodic reports until it connects again. It has no error that tells it to do so, and a client that connects only
once (see [field-device-clients.md](field-device-clients.md)) stays without data. For this reason the first step of the
ladder never connects to an IEC 104 port. Do not tick the box while another master matters. Other IEC 104 stations were
not tested.

| Protocol | What Studio sends |
|---|---|
| DNP3 | one READ of class 0, with the analog inputs and outputs as 32-bit floats (g30v5, g40v3). It never reads an event class, never writes the time or clears the restart bit, and never confirms an unsolicited response. It confirms a fragment only when more follow. The master link address is 1 |
| IEC 104 | STARTDT and one station interrogation (common address 1), and the acknowledgements that the link needs. No clock sync, no command. A device with queued events can send them to this session, and Studio drops them |
| BACnet/IP | `ReadProperty` of `present-value` over UDP for each point. No segmentation, BBMD or router support |

The points come from the `<comms>` server element of the device `config.xml` (`binary-input`, `binary-output`,
`analog-input`, `analog-output`). Studio compares each value with the value the device reports on its control port, read
before and after the poll. A point is `bad` when the master value is outside those two, and `missing` when the master did
not get it. A value that changes fast can read as `bad`: run the test again. With no control port, a point that was read
is `ok` and the step says that it had nothing to compare. IEC 104 reads single points, double points and short floats only.

Studio does not poll Modbus, IEC 61850, OPC UA or serial ports. The BACnet codec was tested with frames captured from the
stock bennu server, not with a running BACnet device.

### Reading a write

A write goes through four states: `queued`, `acked`, `rejected` and `no_reply`. `acked` means that the provider took the
write into its queue. It does not mean that the process changed. The feed shows `applied` only when another tag moved
after the write. Studio finds moved tags by comparing the values that it polls, before and after the write.

Studio can also use the model of the provider. It reads the file that `model:` names in the provider metadata of the
scenario, by its file name, from `injects/` of the range directory. Then a tag is listed under a write only when the
model says that the tag depends on the written tag. A tag that depends on two written tags is listed under both writes.

Without that model the list is by time only, and the feed says `(by time only)`. A tag can then be listed under the
wrong write. This is the case when the range has no `model:` file, when the range came from a POST, when the file does
not load (see the issues of the range), when the model has a `helics:` section (other federates can feed values back),
when a field device has control logic (`logic` in the scenario, or `<logic>` or `<ladder>` in its `config.xml`, because
the device then writes tags to the provider by itself),
when the model does not take the written tag, and when the provider serves a tag that the model lacks. Studio cannot
see that a provider runs other logic with the same tag names. A listed tag is still
an observed change, not proof of cause.

Studio keeps the last 10 seconds of provider reads. The values "before" are the newest read that is not newer than the
write time (`t_ms`) of the entry. So a poll that lands between the write and the ack does not hide the move. The `dt_ms`
of a moved tag counts from that write time, not from the moment Studio saw the ack. The device and Studio can have
different clocks. Studio holds the write time inside the last 10 seconds before the ack was seen. A device clock that
runs ahead gives a write time after the ack that Studio saw. Studio does not trust it and compares with the values from 10
seconds before. The move still shows, and `dt_ms` is 10 seconds. A clock that is behind also makes `dt_ms` too large, at most 10 seconds.

### Where a write came from

A write from the HMI is in two ledgers. The OPC UA gateway takes it first and sends it on to the RTU, and then the RTU
has it too. A write that somebody sends straight to the RTU is in the ledger of the RTU only. Studio compares both
ledgers for each RTU point, and the feed shows the result.

Studio reads a ledger through the control port, so start each RTU with `ferrofire field-device --control` and the gateway
with `ferrofire opc --control`. Without a value, `--control` listens on `tcp://127.0.0.1:1340`. If Studio runs on another
host, give the management address, for example `--control tcp://10.1.0.11:1340`. The port has no password. An RTU
without a control port has no rows in the feed. If the gateway has no control port, the source of its writes stays unknown.


| Feed | `source` | Meaning |
|---|---|---|
| sent by Studio | `studio` | A person sent it with the Node tab, or tested the path. It went straight to the provider, so no ledger has it. |
| from the HMI | `hmi` | The gateway has the matching OPC UA write. |
| no source (red) | `no_source` | Studio has the ledger of the gateway, and there is no such write in it. |
| changed on the way (orange) | `changed` | The gateway wrote this point at this place in the order, but the RTU got another value. |
| control port | `control` | The write came in on the control port of the RTU or of the gateway, for example from `ferrofire top`. It did not come through SCADA. |
| source unknown | `unknown` | Studio cannot say, or it cannot say yet. |

Studio knows which gateway node writes which RTU tag from `opc_gateway.json` and the `config.xml` of the RTU. It compares
the values as they are on the wire: a Modbus register has 16 bits, and a DNP3 value is a 32-bit float. It matches by
value and by order. It does not use the times in the ledgers, because the clocks of the hosts can differ by some seconds.

Studio polls each host on its own, so the row of the gateway can come after the row of the RTU. A new row with no match
says "source unknown" for about 3 seconds. Then it turns red, or it changes to "from the HMI". A red or orange row stays.

A write by a protocol that no gateway speaks with that RTU turns red at once. For example, the gateway of the waterway demo speaks
DNP3 with the RTUs, so it did not send a Modbus write. The same goes for an OPC UA write straight to an RTU that has its own
OPC UA server.

A write of the HMI can wait in the gateway while the RTU is off or the link to it is down. It still says "from the HMI" when the
RTU takes it later.

The source stays unknown in these cases:

- The write was in the ledger when Studio connected, or it came less than about 3 seconds after that.
- The gateway does not answer. The source can still come when the gateway answers again.
- The gateway or the RTU started again, or so many writes came to the gateway between two polls that some left its ledger (it holds 256).
- So many writes came to the RTU between two polls that some left its ledger, and the gateway has a write of this value. A lost row can
  be the one from the HMI. A value that the gateway never wrote still turns red. The feed says how many writes were lost.
- More than 256 writes to one point came before their source was known. The newest 256 get their source.
- The row stands for a run of repeats, and Studio cannot say it for one of them. A row shows the worst of its writes.
- The gateway has a write of this value, but the RTU may have had it before. That is so for a write from before Studio connected,
  from just before the RTU or the gateway started again, or one that another row says was "changed on the way". The gateway can also
  still have to send it, so the row is not called "no source".
- No gateway file names the RTU, or the gateway speaks the protocol of the write but its file does not map the point for writing.

Know these limits:

- The feed was tried on the local waterway demo, not on a phēnix range. The start scripts of the waterway range do not set
  `--control` yet.
- "From the HMI" means that the write came through the gateway. Any OPC UA client can send one. The gateway row names it.
- "No source" means that the gateway did not send the write. Another SCADA master that writes to the RTU by itself also gets this label.
- A direct write of the value that the HMI writes at the same moment cannot be told from it. One of the two rows is red, but it can be the wrong one.
  The same goes for a value that waits in the gateway, and for the time in which Studio could not read the gateway.
- The logic of an RTU writes no ledger row, so it is not in the feed.
- A write that another tool sends straight to the provider, for example `ferrofire probe write`, is in no ledger and not in the feed.
- The control port has no password and the name in `BY=` is not checked. So "control port" tells the way in, not who it was.

### Safety rules

1. Studio opens no socket before you press Connect (or start with `--range-connect`). It polls only while a browser page listens to `/api/events`. A test that you or an agent asks for also opens sockets.
2. Studio opens sockets only to addresses of the range and only to ports that the host serves. At most 16 requests run at once, for the poll and for every route together. Each request times out after 1 second. A master poll is longer: it waits 1 second for each reply and stops after about 5 seconds (a DNP3 poll that the device closed runs once more). It holds one of the 16 places for that time.
3. No range route writes to a device or a provider, except the send of a value, the same-value test, the config push and its
   undo. Each of these needs an arm record. Arming lasts at most 15 minutes. It ends at Disarm, at expiry, and when Studio stops. A
   write outside the arm scope gets 403.
4. A send changes the process: arm only on a range where that is safe. Studio sends only to a tag that a field device of the
   range writes, and only a value inside the limits that the files give (see "Send a value"). A config push changes what the device does (see
   "Push a config").
   The same-value test ("Test the path") reads a tag and writes the same value back, so the process should not change. It still
   goes to the real provider. The test proves an ACK: the provider took the write into its queue. It does not prove that the provider applied it,
   because the provider applies its queue at the next tick, after the second read. The answer says `"proves": "ack"`.
   Studio refuses the test (409) when it saw a write to the tag in the last 10 seconds, because the test could put the old value
   back. It refuses a send and a test (409) while another write of the same tag runs. The provider can still refuse a write,
   and Studio shows that refusal.
5. No MCP tool arms or writes. The MCP range tools are read-only.
6. Arming needs the host list and a read-only check that passes. The dialog runs the check by itself, and the red button names the range and the time. The arm route also needs the range name (`ack`). For a host with a push path, a
   failed `reach` or `control` step shows as a warning and does not stop the arm: a bad config takes a device down, and
   the fix needs an arm. A failed query or tag read still stops it. Each step goes into
   `DIR/range-audit.jsonl` (`DIR` is the `--dir` of Studio). Without that file nothing can arm.
7. The field device control port has no password. Use it on a private network. See
   [The control port](field-device-config.md#the-control-port).
8. The ledger and the feed are for display. Nothing allows or blocks a write because of them.

### Range routes

All routes use the same guard as the other routes (token, Origin check, JSON content type).

| Route | Purpose |
|---|---|
| `GET /api/range` | the graph of the providers and field devices, the issues and the last health. `hidden` counts the other hosts of the topology, which are not listed. `writable` has the tags of each host that take a value, with `yes_no`, `min`, `max` and `from` (`model`, `device` or empty). `routes` has the write tags of each gateway and where they end. 404 without a range |
| `POST /api/range` | load `{scenario, topology, configs?: {host: xml}, reach?}` as text. 422 with the issues when there are no hosts |
| `GET /api/range/found` | `{ranges: [{dir, name, hosts, open}], in}`: the ranges Studio can open. `in` is the folder it looked in |
| `POST /api/range/open` | show the range in `{dir}`, one that `found` lists (404 for any other path). It ends the polling and the arm, and drops the old feed |
| `POST /api/range/reload` | read the files of the open range again |
| `POST /api/range/connect`, `POST /api/range/disconnect` | start and stop polling |
| `GET /api/range/sync` | the drift items, grouped by severity. With Connect it asks the provider. Without it, `live` is false and only the endpoints are checked. `configs` compares the running config of each field device (see "Running config") |
| `POST /api/range/{host}/test` | the read-only ladder for one host: `{host, ok, steps}`. With `?poll=true` it adds a `poll` step for each DNP3 and BACnet port, and with `&iec104=true` also for each IEC 104 port (see "The master poll"). `reach` does not connect to IEC 104 or BACnet ports. Every step that has its inputs runs. A step has `status` (`pass`, `fail` or `not_run`), `title`, `endpoint`, `ms`, `summary`, `kind` (why it failed), `items` (`{tag, error}` of the failing tags) and `endpoints` (`{endpoint, status, ms, error}`, for `reach`). `ok` and `detail` stay as before. 409 before Connect |
| `GET /api/range/arm` | `{armed, hosts, expires_ms, now_ms}`: the arm record and the Studio clock (`expires_ms` and `now_ms` are on the same clock, `expires_ms` is `null` when not armed) |
| `POST /api/range/arm`, `DELETE /api/range/arm` | arm `{minutes: 1..15, ack: "<range name>", hosts: [..], range_id}`, and disarm. `range_id` is the `id` in the answer of `GET /api/range`: it is new each time Studio loads a range, and an old one gives 409 |
| `POST /api/range/{host}/write` | armed only: send `{tag, value}` to the provider of the host. Answers `{host, tag, ok, before, sent, after, said, proves}`. `ok` is false when the tag does not read the new value, and `said` says why. 403 not armed for the host, 409 not connected or another write of the tag runs, 422 a tag or a value that is not allowed, 502 the provider refused it or did not answer |
| `POST /api/range/{host}/test/write` | armed only: the same-value test for `{tag}`. The same answer |
| `POST /api/range/{host}/push` | armed only: write the config file of the host to its push path. Body `{sha256}` of the file you saw. Answers `{host, sha256}` (see "Push a config") |
| `POST /api/range/{host}/push/undo` | armed only: put back the file that the last push replaced. Body `{}`. Answers `{host, sha256}` |
| `GET /api/range/events?since=N` | the logged events after `N`, the last values and the last event number. Use it after a page reload |
| `GET /api/range/audit` | the audit lines |

The `range` event of `GET /api/events` has a running number `n`. Its `kind` is `status`, `values`, `write`, `moved`, `missed` or `contact`. A `contact` event is a host that
contacted a decoy: `host`, `from`, `via`, `first_ms`, `t_ms` and `count`. It comes again when the count changes. A `missed` event
has the `count` of writes that left the ledger of `host` before Studio read them. A
`write` event has a `source` (see "Where a write came from"), and `point`, the name of the tag at the provider, when the device has another name for it. It comes again with the same `seq` when its state or its source changes. Studio
logs the `status`, `write`, `moved`, `missed` and `contact` events (the last 500, and one `contact` for each address and protocol). A `status` event comes when the state of a host changes, or when its detail goes to or from `ok`. A new error text alone (`timed out` after `No route to host`) sends nothing. So the reason on screen is the first error text, and it can be out of date until the host answers `ok` again. It does not log `values`, because they come four times a second.

MCP has four range tools, `range_get`, `range_events`, `range_sync` and `range_test`. All read only.
`range_events {since?}` returns the same answer as `GET /api/range/events`. For the next call, pass `last` as `since`.
`range_test {host}` returns the same steps as the test route without `poll`, and needs Connect in the Range view or `--range-connect` first. It opens a TCP connection to the host, as the Test tab does.

## MCP

Tools (each returns its JSON result as text; a failure is a tool error, `isError: true`, with the API's message):

`list_block_types`, `list_diagrams`, `list_tags {name}`, `get_diagram {name}`, `create_diagram {name, diagram?}`,
`edit_diagram {name, ops, base_rev?}`, `arrange_diagram {name, layout, ids?, direction?, coords?, base_rev?}`,
`replace_diagram {name, diagram, base_rev?}`, `delete_diagram {name}`,
`validate {name}`, `simulate {name, seconds, writes?, tags?}`, `explain {name, tag}`,
`import_case {name, format, text}`, `list_templates`, `create_from_template {template, name}`, `bundle {name, arch}`, `device_configs {name}` (see [Devices](#devices)), `run_start {name, publish_ms?}`,
`run_write {name, writes: [{tag, value}]}`, `run_stop {name}`, `run_status {name}`,
`lessons_list`, `lesson_get {name}`, `lesson_start {name}`, `lesson_hint {name, step, level}`,
`lesson_check {name, step}`, `lesson_show {name, step}`, `lesson_reset {name, step}`, `lesson_score {name}`,
`suggest {type?, port?, kind?, diagram?, block?, param?}` (see Suggestions)
(the same shapes as the Lessons API below).
TC6 export is HTTP only (`GET .../programs/{program}/tc6`); there is no MCP tool for it. The JSON program route is HTTP only too: over MCP, `get_diagram` returns the programs. `get_diagram` returns the same `ports` map as the HTTP route. `edit_diagram` and `arrange_diagram` return `{rev}`, plus
`moved` when an arrange ran (see Arrange above); `arrange_diagram` is the `arrange` op alone, for discoverability.

The server's instructions tell an agent the workflow: list the block types, create, edit with ops, validate, simulate,
bundle. Block ids and port names come from `list_block_types`. They also say that published tags come from `output`
blocks (or `set_model` `publish`), that writes (`run_write`, a simulation's `writes`) target `input` blocks' tags, and
that `bundle` works for the host architecture only unless the server was started with `--base-x86-64` or
`--base-aarch64`. A revision conflict is a tool error whose text is `{"error": ..., "current": N}`.

### Claude Code

```sh
claude mcp add --transport http ferrofire http://127.0.0.1:7654/mcp
# with a token:
claude mcp add --transport http ferrofire http://host:7654/mcp --header "Authorization: Bearer $TOKEN"
# stdio: Claude Code starts its own studio process
claude mcp add ferrofire -- ferrofire studio --mcp-stdio --dir /path/to/models
```

**For a live canvas, use the HTTP endpoint** of the running studio: the agent and the person then edit the same
in-memory diagrams and every change is broadcast at once. A stdio server is a separate process; it reaches open canvases
only through the disk poll, about a second late. In stdio mode stdout carries only JSON-RPC; logs go to stderr.

The HTTP endpoint is stateless (one JSON reply per POST, no session id).

## Analyze: Power

The route `POST /api/diagrams/{name}/analyze/power` studies the power case of a live run, as it is now. It needs a run
with a `power` block. The run keeps its writes. The server takes its copy of the case at the top of a step, before the
queued writes apply. A changed load or a tripped breaker therefore shows after the next step.

The body is `{"n1": bool, "budget_s": number}`. Both fields are optional. `n1` is false by default. `budget_s` is the
most time N-1 may take. It is 30 by default, and the server keeps it between 1 and 120.

A balanced reply is the report: `converged`, `error`, `buses`, `branches`, `totals` and `violations`. Each violation names its
element, a `value` and a `limit`, and its `tags`. Every tag is a tag of the run, so a page can plot it. When `n1` is
true, the reply also has `n1`. It holds one row for each outage, the number of outages not run (`not_run`) and the
elements it `skipped`. An outage is a branch or a generator, taken out one at a time.

The analysis always solves with Q limits on. If the run does not enforce them, the Analyze values can differ from the
live tags that the plot button opens. In an N-1 row, `worst_vm` is the energized bus with the least margin to its
voltage limits, min(vm - vmin, vmax - vm). A bus with no limit does not count. If no energized bus has a limit, it is
the bus that is farthest from 1 pu. An N-1 row also has `islands`, the number of energized islands (1 for an intact
grid), and `new_violations`, the violations that the base report does not have or has with a smaller excess. A value
counts as worse only when it is worse by more than the 1e-6 noise band. A thermal violation is new when its flow in
MVA is higher than in the base. The base rates a branch on RATE_A, and an outage rates it on RATE_C when it is set. A
Q-limit violation is new when the generator sits on the other limit than in the base. When `islands` is above 1, an
island without the reference bus runs on a local reference, and this ignores the generator PMAX. The `totals` hold
`shunt_mw` and `shunt_mvar`, the bus shunts at their solved voltage, so generation minus load, loss and shunt is zero.

The report also has `blocks`: for each device, the block that makes it, so a page can show a result on the diagram.

In the page, press Analyze. Power and Scenarios work on a live run, and the panel closes when that run stops. With no run
the panel opens on [Safety](#analyze-safety). Power has the sub-tabs Buses, Branches, Violations, N-1, Stability and OPF (a
feeder: Nodes, Elements, Violations). Each view has the same order: one sentence with the answer, then a picture, then the
tables, folded under "All the numbers". The diagram shows the result too: the blocks have the colour of their value, a key at
the top left tells the scale, and a red ring with a word marks a part that is at or over a limit. Press a row of a picture
to select its block on the diagram. The line above a view has the time of the report. When the run is more than 10 s
further, it asks you to press Analyze again. Each violation has a plot button that opens its tags. In Violations, press Suggest fixes to list actions for the live case. In N-1, press Run N-1 to start the
outages, Fast DC screen for an estimate of them, or Short circuit. A row with violations has a Suggest fixes button, and its
list is titled "Fixes with <element> out". In Branches, press "What moves it?" on a row. Press Analyze again to take a new copy
of the case.

The run thread gives the server a copy of the case between two steps. The analysis then runs on other threads, and one
core stays free for the run. For one request, N-1 does not make the run miss its steps. The server runs one N-1 at a
time. A second request with `n1` true gets 409 until the first ends. A fix search, a PV or QV curve, an OPF and a safety test use the same slot. Closing the page does not stop an N-1, so it holds
the slot until it ends or its budget runs out. The base report is never refused. Up to 4 runs can go at once. On a host
with one core, N-1 uses one thread. In these cases a run can miss steps. A panic in the analysis is a 500. It does not
stop the server or the run.

The reply has a `kind` field. It is `balanced` for a balanced case and `feeder` for a feeder.

A feeder reply is a different report. It has `converged`, `error`, `vmin`, `vmax`, `ratings`, `nodes`, `elements` and
`violations`, and it has no N-1. The page shows it in three views: Nodes, Elements and Violations. Each phase node
is checked line to ground against `power.vmin` and `power.vmax` (Range A, 0.95 to 1.05 pu, when the model sets none).
A node in a dead section is `dead`, and it is not a low voltage violation. Loading is 100 times the largest terminal 1
phase current over `norm_amps`. A value above 100 is a thermal violation. A switch, a regulator and an element with a
`norm_amps` of 0 are not rated, so they have no loading. A feeder file of version 1 has no ratings. The report then
says `ratings: false`, and it checks voltage only. If the feeder has not converged yet, the report says so and lists no
violations. Press Analyze again. A feeder with `n1` true gets 422. If another N-1 is running, the same request gets 409
first, because the server takes the N-1 slot before it asks the run.

Errors:

- 404: the diagram has no live run.
- 422: the diagram has no power model, or it is a feeder and `n1` is true.
- 409: `n1` is true and an N-1, a fix search, a PV or QV curve, an OPF or a safety test is running. The text says to try again when it ends.
- 400: the body is not valid JSON.

## Analyze: Scenarios

The route `POST /api/diagrams/{name}/analyze/scenarios` tests one what-if on a live run. It never changes the live run.
It needs a run, or it answers 404.

The body is `{"edits": [...], "tags": [...], "seconds": number}`. `edits` must hold at least one edit. `tags` and
`seconds` are for the offline preview only. An edit is one of these:

```json
{"kind": "outage", "element": "branch-1_4-5"}
{"kind": "load_scale", "factor": 1.2}
{"kind": "write", "tag": "bus-5.load_mw", "value": 150}
```

An `outage` takes a branch or a generator out. It is the write `<element>.active = false`. A `load_scale` multiplies
every bus load. Each factor must be above 0, and several factors multiply. The product must stay finite and above 0 (no overflow or underflow). A `write` sets a tag to a number, a bool or, for a tag with modes, a mode name.

The edits decide the path:

- Power path: every write names a tag of a balanced power model. The run thread copies the power case. The server solves
  the copy as it is and with the edits, off the run thread. The reply is `{"path": "power", "base", "scenario", "delta"}`. `base` and `scenario` are
  reports as on the Power tab. `delta` is the scenario less the base, row by row. It is `null` when a side did not
  converge.
- Cyber path: one write names a tag outside a balanced power model. Then the saved diagram runs offline twice from its
  initial state, once as it is and once with every write at t = 0. The reply is
  `{"path": "cyber", "seconds", "base", "scenario"}`, two traces. `seconds` is 60 by default. The traced tags are the
  written tags and the `tags` of the request, when the model publishes them. The others are dropped. If none is left,
  the answer is 400.

A snapshot has no logic and no ramp, so a write to a tag that a wire drives holds on the snapshot, and a write takes
its end value at once. Both sides de-energize islands, as N-1 does. Loading is against `RATE_A`. The preview runs the saved
diagram, which can differ from the diagram that the live run started from.

The scenario list of a diagram is a file, `<dir>/scenarios/<name>.yaml`, beside `bundles/`. It lives longer than a page
reload. A later campaign runner can read it. `GET` and `PUT` on the same route read and write it. They need no live run and work on a run-only (version 1) model too.
`PUT` checks every edit as the run route does. If one is not valid, the file does not change. `GET` checks them too. A file with a bad edit answers 422 with the reason. One case is not checked: a mode name for a tag that the diagram
no longer has, or for a diagram that does not load. The list keeps it, and the run refuses it. An empty list removes the
file. Deleting the diagram removes its file. The workspace poll does not read the folder.

```yaml
scenarios:
  - edits:
      - {kind: outage, element: branch-1_4-5}
      - {kind: load_scale, factor: 1.2}
  - edits:
      - {kind: write, tag: trip, value: true}
```

Errors:

- 400: the body is not valid, there is no edit, a factor is not above 0, a value is not a number, a bool or a mode name, or the
  preview has no tag to trace.
- 404: no diagram, or no live run.
- 422: a write to a read-only power tag, an `outage` or `load_scale` on the cyber path, or an offline model that does not
  load.

The Analyze panel has a Scenarios tab for this route. The form builds a list of edits: Outage, Generator out, Load
growth or Tag write. For a tag with modes, Tag write offers the mode names. "Run scenario" sends the list. On the power path, the tab says first what the
scenario breaks or clears. Then two pictures show each bus and branch before and after, with the largest change first. The
tables have the load and loss of the base and the scenario, the changes, and the new and cleared violations. On the
cyber path, it shows one plot for each traced tag with a base line and a scenario line. The list is saved with the `PUT`
route above, so it stays after a page reload. Each row of the N-1 table has a "run as scenario" button for its outage.

## Analyze: Fix suggestions

The route `POST /api/diagrams/{name}/analyze/fixes` lists actions that clear each problem of the live power case. A
problem is a violation, an island or a solve that does not converge. The route never changes the live run. The run
thread gives the server a copy of the power model. Each fix is solved on that copy, with the same code as the Scenarios
route. "Try as scenario" therefore shows the same result. For an N-1 fix, the Scenarios tab compares the result with the
live case without the outage. A violation that only the outage causes is not in "Cleared violations".

The body is `{"edits": [Edit], "budget_s": number}`. Both fields are optional. An edit is an `outage` or a `write`, as in
the Scenarios route. The edits are the base. With no edits, the base is the live case. The fix search always
de-energizes islands. On a model with `islands: fail`, the problems can therefore differ from the Power tab report.

The reply is `{converged, lists, not_run}`. Each item of `lists` has a `problem` (`violation`, `island` or
`not_converged`) and its `fixes`, best first, at most 5. A fix has a `class`, an `action` text, a `size`, its `edits`, the
violations it `removes`, the number of `violations` left, and the `worst_vm` and `worst_loading` after it. The `edits` are
the base edits first, then the fix writes, as absolute values. Post them to the Scenarios route to see the result.

The rules, for each problem:

| Problem | Actions |
| --- | --- |
| Low voltage at a bus | Raise the voltage setpoint of the 3 nearest generators. Move the tap of a transformer at the bus. Switch on a shunt that is off. Add new shunt capacity at the bus, 10 MVAr a step (a new capacitor, not in the model). Cut the load at the bus. |
| High voltage at a bus | The same, in the other direction. Switch on a reactor, or add new reactor capacity. No load is cut. |
| Thermal on a branch | Move generation from the 3 generators with the lowest relief to the 3 with the highest relief, never on the slack generator. When only one generator can move, it moves against the slack. Close an out-of-service branch near the branch. Cut load at the 3 loaded buses with the highest relief. |
| Q limit of a generator | The voltage actions at its bus, and a voltage setpoint move on the generator. |
| Island | Close an out-of-service branch that joins a dead bus to a live bus. |
| No convergence | Close an out-of-service branch. |

The relief of a bus is the flow cut on the overloaded branch for each MW put in at that bus. It comes from the PTDF (see
[Analyze: DC screen and branch sensitivity](#analyze-dc-screen-and-branch-sensitivity)) and the sign of the branch flow.
A move or a load cut is kept only when its relief is more than 0.05. A move of one generator against the slack counts the
slack with relief 0. When the branch has no PTDF (it is outside the reference island, or the factors fail), the thermal
rule uses the nearest generators and loads, as the voltage rules do. Nearest means the fewest branches away.

Each action is a ladder. The search tries step 1, then step 2, and so on, and it keeps the first step that works. A
setpoint moves 0.01 pu a step for 5 steps. A tap moves 0.00625 a step for 8 steps. New shunt capacity is 5 steps of 10
MVAr. A load cut is 10 steps of 10 percent. A redispatch is 5 steps of 10 percent of the branch flow. A switch has one
step. A step outside its range ends the ladder. A fix never writes a tag that a base edit writes. This compares tag names: a
base edit of `load-1_bus-5.mw` does not stop a fix that writes `bus-5.load_mw`, and that fix starts from the base value. A load
or a shunt that is switched off gets no ladder, because a write to it changes nothing.

A fix is kept when the solve converges, it removes the problem, and it adds no new violation. A violation is new when
the base does not have it, or when it is worse than in the base. For an island, the dead bus count must go down. For a
base that does not converge, the fix must converge.

Fixes are ranked by violations removed, then by class (setpoint, switching, redispatch, shed), then by size, then by
text. For a base that does not converge, the fewer violations come first.

The search uses the N-1 slot, so a second request gets 409. No new ladder starts after `budget_s` seconds. A ladder that
runs then still ends. `budget_s` is 30 by default, and the server keeps it between 1 and 120. A ladder that did not start
counts in `not_run`. The reply still lists every problem.

Errors:

- 404: the diagram has no live run.
- 400: an edit is a `load_scale`, or the body is not valid JSON.
- 422: the diagram has no power model, or it is a feeder, or an edit names a tag outside the power model, or a
  read-only power tag.
- 409: an N-1, a fix search, a PV or QV curve, an OPF or a safety test is running.

## Analyze: DC screen and branch sensitivity

A PTDF (power transfer distribution factor) tells how much the flow of one branch changes for 1 MW more injected at a
bus. The slack bus takes that MW out. An LODF (line outage distribution factor) tells how much of the flow of branch k moves onto branch l when k opens.
Both come from the DC model: no losses, all voltages 1 pu.

The route `POST /api/diagrams/{name}/analyze/screen` estimates every branch outage at once. It takes the signed AC flows
of one base solve and adds the LODF share of the outage branch. The MVA of a branch is the estimated MW with the base
MVAr, at its from end only. Loading is against `RATE_C` when it is above 0, else `RATE_A`. A branch with no rating has no loading. The reply is
`{rows}`, one row for each branch in the reference island. A row has `element`, `splits`, `worst` and `overloads`.
`worst` is the other branch with the highest loading, as `[branch, loading percent]`. `overloads` counts the branches above
100 percent. A branch whose outage splits the grid has `splits: true`, no `worst` and 0 `overloads`. Those rows
come last. The other rows come worst first.

The route `POST /api/diagrams/{name}/analyze/sensitivity` takes `{"branch": "<device>"}`. The reply has `branch`,
`flow_mw` (the base AC flow, positive from the from bus), and three lists of at most 10 items: `buses` and `gens` with
their PTDF, and `outages` with the LODF, the estimated flow and the loading of the branch after that outage. Each list
has the largest absolute value first. An outage that splits the grid is not in `outages`.

The factors cover the reference island only: the buses reached from the slack over branches in service. Only branch
outages are in the screen. Generator outages stay in the AC N-1 table. The Power tab button "Check with AC" runs the
same outage in the Scenarios tab.

Errors:

- 404: the diagram has no live run.
- 400: the body of `sensitivity` has no `branch`.
- 422: the diagram has no power model, or it is a feeder, or the base solve does not converge, or the network matrix is
  singular. For `sensitivity`, also when no branch has that name, or the branch is out of service or not connected to the
  reference bus.

## Analyze: Short circuit

The route `POST /api/diagrams/{name}/analyze/short_circuit` finds the largest short circuit current at each bus. It
follows IEC 60909 and checks against pandapower `calc_sc` with `case="max"`. The body is ignored. It covers a 3-phase
fault and a line-to-ground fault, with voltage factor `c = 1.1` and a flat 1.0 pu voltage before the fault. It has no
fault impedance, no minimum case, no peak current and no thermal current.

The grid is the first generator in service on each reference bus. It is a source with a short circuit power. Every other
generator in service is a source too. A branch is a transformer when its tap is not 0 and not 1, or it has a phase
shift, or its two buses have different `BASE_KV`. Every other branch is a line. Loads, shunts and line charging in the
positive sequence are not used.

The reply is `{rows, unreached, zero_seq, assumed}`. A row has `bus`, `kv`, `ik3_pu`, `ik3_ka`, `sk3_mva`, `ik1_pu`,
`ik1_ka`, `z1` and `z0`. `z1` and `z0` are `[re, im]`, the diagonal of the impedance matrices in per unit. The kA
values and `kv` are `null` when `BASE_KV` is 0. `unreached` lists the buses with no path to a grid bus. `zero_seq`
names the buses with no path to ground in the zero sequence network. Their `ik1_pu`, `ik1_ka` and `z0` are `null`. When that
network is singular, `zero_seq` says so and these three are `null` at every bus.
`assumed` lists what still uses a default value: `grid`, and the names of the generators and branches.

A case has no sequence data, so each missing value has a default.

| Item | Key | Default |
|---|---|---|
| Grid | `s_sc_mva`, `rx`, `x0x`, `r0x0` | 10000, 0.1, 1.0, 0.1 |
| Generator | `xdss`, `rdss`, `sn_mva`, `cos_phi` | 0.2 pu, 0.05 `xdss`, `MBASE` (else `baseMVA`), 0.85 |
| Line | `r0`, `x0`, `b0` | 3 `r`, 3 `x`, `b` (system per unit) |
| Transformer | `vector_group`, `sn_mva` | `YNyn`, `baseMVA` |

The key `power.short_circuit` in a model file replaces the defaults. It works for a balanced case in a version 1 model.
A diagram has no such key. Every field is optional. Unknown fields and unknown device names stop the model from loading, and so does a value outside its
range: `rx`, `r0x0`, `rdss`, `r0` and `x0` are 0 or above, `cos_phi` is above 0 and at most 1, `b0` is any number, and the
others are above 0. The grid is not a machine, so a `gens` entry for the generator that stands for it has no effect. Use `grid`.

```yaml
power:
  case: case14.m
  short_circuit:
    grid: {s_sc_mva: 5000, rx: 0.2, x0x: 2.0, r0x0: 0.2}
    gens:
      generator-1_bus-2: {xdss: 0.15, rdss: 0.01, sn_mva: 250, cos_phi: 0.9}
    branches:
      branch-1_1-2: {r0: 0.05, x0: 0.3, b0: 0.1}
      branch-1_4-7: {vector_group: Dyn, sn_mva: 200}
```

A line takes `r0`, `x0` and `b0`. A transformer takes `vector_group` (`YNyn`, `Dyn` or `YNd`) and `sn_mva`. A feeder
refuses the key.

Limits:

- A transformer has ratio 1. Its tap and its phase shift are not used.
- The zero sequence of a `YNyn` transformer is fixed, as pandapower `mag0_percent` 100, `mag0_rx` 0 and `si0_hv_partial` 0.9.
- A transformer rating defaults to `baseMVA`, not `RATE_A`, because `RATE_A` is often a placeholder.
- A second generator on a bus, and a generator on a PQ bus, are sources. pandapower makes them `sgen` elements.
- A branch with different `BASE_KV`, no tap and no shift is a transformer here. pandapower makes it an `impedance`.

Errors:

- 404: the diagram has no live run.
- 422: the diagram has no power model, or it is a feeder, or no reference bus has a generator in service, or the
  positive sequence network is singular.

## Analyze: PV and QV curves

Two routes show how far the voltage is from a collapse. Both take the N-1 slot, because a curve is hundreds of power
flows. A second request while one runs is a 409 with the busy text. Generator limits are not used. The real margin can be
smaller.

`POST /api/diagrams/{name}/analyze/pv` (the body is ignored) grows every load and every generator together until the
voltage collapses. It ports MATPOWER 8.1 `runcpf` with its default options: a fixed step of 0.05 and a stop at the nose
of the curve. The target case has all loads and all generator outputs at twice their base value, and `lam` is the
fraction the load has grown. Every load keeps its power factor. A generator on a reference bus is not scaled, and the
reference bus takes up the rest. `Q` of a generator is not scaled.

The reply has these fields:

- `buses`: each bus as `{name, load_bus}`, in case order. A load bus is a PQ bus with no generator in service.
- `base_load_mw`: the load of the island at the start.
- `lam`, `load_mw`: the growth and the total load at each point. `load_mw = base_load_mw (1 + lam)`.
- `vm`: `vm[point][bus]`, the voltage at each point, in the order of `buses`.
- `max_lam`, `margin_mw`: the growth at the last point, and the load margin in MW (`max_lam base_load_mw`).
- `nose`: true when the curve reached the nose. False when it ended early, and then `stop` gives the reason.
- `weakest`: the load bus with the lowest voltage at the last point.
- `unreached`: buses with no path to a reference bus. They are not in the curve.

`POST /api/diagrams/{name}/analyze/qv` with `{"bus": "bus-5"}` holds the voltage of one load bus at each value from 0.5
to 1.2 pu, in steps of 0.01, and gives the reactive power a source at that bus must inject. The sweep starts at the base
voltage and goes up and then down. A point that does not converge ends its sweep. The reply has `bus`, `v0` (the base
voltage), `v` (ascending), `q_mvar`, `q_min_mvar`, `v_at_q_min`, `min_found` and `stop`. `q_min_mvar` is the lowest reactive power the sweep needed, at the voltage `v_at_q_min`. It is the reactive margin of the bus. `min_found` is false when the
lowest `q_mvar` is at the lowest voltage. The true minimum may be below 0.5 pu, or below the voltage where the down sweep stopped.

Errors:

- 404: the diagram has no live run.
- 400: the body of `qv` has no `bus`.
- 409: an N-1, a fix search, another curve, an OPF or a safety test is running.
- 422: the diagram has no power model, or it is a feeder, or the base case does not converge, or no reference bus has
  a generator in service. For `pv`, also when nothing grows, the island has no load, or the
  curve cannot locate the nose. For `qv`, also when the bus is
  not in the case, is not connected to a reference bus, or is not a load bus.

## Analyze: OPF

`POST /api/diagrams/{name}/analyze/opf` finds the generator dispatch with the lowest cost that meets the load and keeps
every generator and branch inside its limits. The body chooses the model: `{"mode": "dc"}` or `{"mode": "ac"}`. An empty
body and `{}` mean DC. The OPF view has the same choice.

- DC: no losses, no reactive power, no voltage limits. It ports the legacy MATPOWER 8.1 path (`rundcopf`).
- AC: polar voltages and the full power balance, with limits on bus voltage, generator P and Q, branch MVA (`rate`) and
  branch angle. It ports the legacy MATPOWER 8.1 path (`runopf`). The OPF chooses the voltages. It does not use the
  voltage set points of the generators.

Both run on a Rust port of the MATPOWER Interior Point Solver (MIPS). The call takes the N-1 slot, because a large case
can run for seconds. A second request while one runs is a 409 with the busy text.

The solver works on the island of the reference bus. Other buses have no flow in it and go in `unreached`. The island
must have a generator in service on its reference bus.

A generator block takes the parameter `cost`: the coefficients of a polynomial, highest power first, in $/h with the
power in MW. For example `cost: [0.11, 5, 150]` is `0.11 P^2 + 5 P + 150`. The degree must be 2 or less. Every
generator in service needs a cost and a `pmax` that is not infinite. A missing `pmin` is 0. Imported cases get the
`cost` of each generator.
A generator with no `pmax` is an error, because it would stay at 0 MW. For AC, a missing `qmin` or `qmax` is 0, so a
generator with neither makes no reactive power. A bus with no `vmin` or `vmax` gets 0.9 or 1.1. The inline `power:` form
takes `cost` on each entry of `gens`.

The reply has these fields:

- `converged`: true in every reply. A run that does not converge is a 422 with the reason.
- `iterations`, `cost`: the solver iterations and the total cost in $/h.
- `buses`: each bus as `{name, va_deg, lmp}`. `lmp` is the price of power at the bus in $/MWh.
- `gens`: each generator as `{name, bus, pg_mw, pmin_mw, pmax_mw, mu_pmin, mu_pmax}`.
- `branches`: each branch as `{name, pf_mw, rate_a_mw, mu_sf, mu_st, mu_angmin, mu_angmax}`. `rate_a_mw` is `null` for a
  branch with no flow limit (`rate` 0). The `mu` values are the prices of the limits.
- `binding`: the limits that bind, largest `mu` first, as `{name, limit, mu}`. `limit` is `pmin`, `pmax`, `flow_from`,
  `flow_to`, `ang_min` or `ang_max`, and for AC also `qmin`, `qmax`, `vmin` or `vmax`. A limit binds when its `mu` is
  above 0.0001, as in MATPOWER `printpf`. `mu` is in $/MWh, or $/h per degree for an angle limit. For AC, a Q limit is in
  $/MVArh, a flow limit in $/MVAh and a voltage limit in $/h per p.u.
- `unreached`: buses outside the island.
- `now`: what the generators of the run do now, `{cost, gens: [{name, pg_mw}]}`, with the same cost curves. The view compares
  the two. It is `null` when the power flow of now does not solve.

The view starts with the cost, what it saves against now, which limits are in the way, and why the price is not the same at
each bus. DC leaves out the losses, so only the AC result gives a saving. Then it has the cost of now, DC and AC side by side,
a bar for each generator between its limits with a tick at what it does now, the price at each bus and the loading of each
line. The diagram has the price on each bus, the loading on each line and the output on each generator.

An AC reply has these fields too:

- on each bus: `vm_pu`, `vmin_pu`, `vmax_pu`, `lmp_q` (the price of reactive power in $/MVArh), `mu_vmin`, `mu_vmax`.
- on each generator: `qg_mvar`, `qmin_mvar`, `qmax_mvar` (`null` for no limit), `mu_qmin`, `mu_qmax`.
- on each branch: `qf_mvar`, `pt_mw`, `qt_mvar`. The losses of a branch are `pf_mw + pt_mw`. `rate_a_mw` is then a
  limit in MVA, and `mu_sf` and `mu_st` are per MVA.

The AC OPF does not cover PQ capability curves: a generator with a nonzero `PC1` or `PC2` in an imported case is a 422,
also where MATPOWER finds the curve not binding. It has no flow limits on current or on P alone. A dispatchable load
(`pmin` below 0, `pmax` 0) keeps a constant power factor, as in MATPOWER.

Errors:

- 404: the diagram has no live run.
- 409: an N-1, a fix search, a curve, a safety test or another OPF is running.
- 400: the body is not JSON, or `mode` is not `dc` or `ac`.
- 422: the diagram has no power model, or it is a feeder (OPF covers balanced cases), or a generator in service has no
  cost, no `pmax` or an infinite `pmin` or `pmax`, or a cost has a degree above 2, or the generators cannot meet the load
  inside their limits, or the case is too large for the dense solver (512 MB), or the solver does not converge. For DC
  also when every generator in service has `pmin` equal to `pmax` (MATPOWER solves that case). For AC also for a PQ
  capability curve, or a dispatchable load that is not at its power factor.

## Analyze: Safety

Safety is the third tab of the Analyze panel. It needs no run: it tests the saved model by itself, off line, so a live run and
a range do not feel it. It has the two questions of the commands [`prove`](tools.md#prove) and [`margin`](tools.md#margin), and
it runs the same code.

**Can one write break it?** A rule says what must never happen, for example `lock.height > 5.5 && lowergate.open`. The panel
starts with rules that fit the model, when it knows some, and you can add your own. A rule uses the names of the model, or
the name of a block and its port, such as `bus_9.voltage`. Press "Find the weak moments". The test sends one false write at
each moment of the first 60 s (or the time you give) and looks if the rule breaks.

- The first sentence says which rule is the easiest to attack, and at how many moments one write is enough.
- Each rule has a strip with a cell for each moment. A tall red cell is a moment at which one write is enough. The strips are
  under each other on one time axis, so you compare them at a glance.
- Under the strips, a plot shows what the plant does with no write. It tells why a moment is weak.
- Press a strip to see its writes, when each one works and the RTU point it goes through. The blocks that they write to get
  a red ring on the diagram.

**How long is there to act?** You give what goes wrong (`drain.open=0`), what must stay true (`tank.level < 3.5`) and what a
person can do (`pump.run=false`). Press "Find the time left". The first sentence says how many seconds a person has to
notice, decide and act, or that nobody can save it. A bar shows the time from the event to the last moment and to the broken
limit, for a person and for the RTU by itself. A plot shows the value with no action and with the action at the last moment,
with a line at the limit.

The writes go through the RTUs of the model, and the panel says which ones:

1. The `devices` of the diagram that are an RTU.
2. Without them, the field device config files (`*.xml`) beside the model file. A file that does not fit the model is left out, and the panel
   says why.
3. Without both, one RTU that is made up, with a point for every input of the model.

`GET /api/diagrams/{name}/safety` gives `tags`, `blocks` (device name to block) and `rtus` as `{from, names, left}`. `from` is
`devices`, `files` or `made`.

`POST .../safety/prove` takes `{"rules": ["..."], "seconds": 60}`. The reply has one item in `results` for each rule, in that
order: the object of `ferrofire prove --json`, or `{never, error}` when the rule does not parse. `quiet` has the tags of the
rules in the run with no write. A search has at most 60 moments, so a longer time has wider steps. All
the rules together get 30 s of computing. A rule that did not end in that time has an `error`.

`POST .../safety/margin` takes `{"event", "limit", "action", "hmi_poll", "horizon"}`; the last two are optional. The reply is
the object of `ferrofire margin --json`, plus `curve`: the first tag of the limit over time, with no action and with the action at
the last moment.

Limits:

- An OPC script is not judged. Use `ferrofire margin --opc` for that.
- A name with a hyphen, such as `bus-9.voltage`, cannot be in a rule, because `-` is a minus there. The page replaces the name by the
  block. A model file with no blocks has no other name for it.
- What the two commands do not say holds here too: see [Prove](tools.md#prove) and [Margin](tools.md#margin).

Errors:

- 404: no diagram with that name.
- 400: `seconds`, `hmi_poll` or `horizon` is not more than 0 or is above 86400, or the body is not valid JSON.
- 409: an N-1, a fix search, a curve, an OPF or another safety test is running.
- 422: the model does not load, nobody can write a tag of it, or an event, limit or action does not fit it. The text has the reason.

## Security

- Default listen is `127.0.0.1:7654`, no auth. A non-loopback `--listen` refuses to start without `--token`.
- Every request, `/mcp` included, passes the Host check (a loopback name, or the configured listen address), the Origin
  check (when present, it must equal the Host) and, when configured, the token check. This is the DNS-rebinding and
  cross-site protection the MCP spec asks for.
- Writes need `Content-Type: application/json`, which forces a CORS preflight that is never answered.
- Simulation is capped (200,000 steps, 5,000 returned samples) and runs off the request thread.
- The token is compared in constant time (only its length can leak) and `?token=` on `/api/events` is
  percent-decoded. Keep the listener on a trusted network or behind TLS you terminate yourself.
- The range routes follow [the range safety rules](#safety-rules): no socket before Connect, and no write without an arm record.
- The `Content-Type` media type is matched case-insensitively (`Application/JSON; charset=utf-8` is fine).

## Editor tests and screenshots

For people working on the editor. `make web-check` runs the type check, the unit tests and the licence check. `make web-e2e` drives the
editor in Chrome against a studio in a container, one spec per UI path in `studio/web/e2e/` (building a diagram, an edit arriving from an
agent, issues, import, simulate, bundle, palette search, inspector edits, the Arrange layouts, the theme, keyboard and accessibility checks,
live runs and writes, the ladder dialog, hardware mode with a fake LabJack T4, the Range view against a small range in the container). It needs Node and Chrome on the host, so it is outside
`make check`. `make gallery` starts the same studio and writes 2x screenshots (3200x2000) of the six main views, in dark and light, to
`target/gallery/`. It works on scratch copies, so `data/models/` is untouched. Both use the container `ff-e2e` and port 17654, so they cannot run
together. CI runs `make web-e2e` in the `e2e` job on every pull request. It uses the Chromium that Playwright installs, because the runner has no Chrome for arm64.
