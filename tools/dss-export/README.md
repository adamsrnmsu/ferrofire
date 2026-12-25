# tools/dss-export: OpenDSS exporter for the feeder model

Authoring-time only, not shipped. OpenDSS runs in `ff-physics:22.04` (OpenDSSDirect.py 0.7.0); Rust reads the files it writes
(`src/power/feeder/file.rs`). `reference/` is the IEEE 8500 panel's parity prototype this was built from (read-only).

```sh
make feeder-fixtures   # tests/fixtures/feeder/{ieee13,ieee123}.{feeder,events}.json  (committed, about 1.3 MB)
make ieee34-fixture    # tests/fixtures/feeder/ieee34.feeder.json (committed, 0.4 MB; export34.sh fetches its own case, no events file)
make ieee13-export     # target/ieee13/ieee13.{feeder,events}.json, load model 1: the data for the ieee13 template (git-ignored)
make ieee123-export    # target/ieee123/ieee123.{feeder,events}.json, the same for the ieee123 template
make ieee8500-export   # target/ieee8500/ieee8500.{feeder,events}.json from Master-unbal.dss (26 MB + 45 MB, never committed)
```

`export.sh` fetches the data first (`qa/bench/ieee8500/fetch.sh`, pinned commit). By hand:
`python3 export.py MASTER_DSS OUT.feeder.json [--load-model1]` then `python3 events.py MASTER_DSS OUT.feeder.json OUT.events.json [--load-model1]`
(same flag for both). Committed sizes: IEEE 13 110 kB feeder + 17 kB events, IEEE 123 693 kB + 426 kB.

## Base state

Compile, then (`--load-model1` first: `batchedit load..* model=1`) a default `Solve()` so the controls set the regulated taps and
capacitor states, then `set controlmode=off tolerance=1e-8 maxiterations=2000` and solve again. Every number in the file is that
state. `--load-model1` is needed because the native solver implements only OpenDSS load model 1 (constant PQ with the
Vminpu/Vmaxpu/Vlowpu rules): the IEEE 13 and 123 have models 2 and 5, so their fixtures are the model-1 variants, not the stock
cases. The 8500 is all model 1 and needs no flag.

## The feeder file (`"format": "ferrofire-feeder"`, `"version": 2`)

Version 2 adds `norm_amps` and `emerg_amps` to lines and transformers and `reference.report`. The reader still loads version 1 (no ratings).

| field | meaning |
|---|---|
| `name`, `master`, `opendss`, `load_model1` | provenance |
| `nodes` | OpenDSS `YNodeOrder`, upper case, then `floating` nodes (below) |
| `node_kv` | each node's line-neutral base kV |
| `floating` | indices of nodes only a disabled element touches (see below); empty for the 13 and 123 |
| `buses` | `{name, nodes, phases}` in `AllBusNames` order; `nodes` indexes `nodes`, `phases` are the node numbers |
| `elements` | `{class, name, switch, enabled, nodes, phase, yprim, static}`: class is line, transformer, capacitor, reactor or vsource; `nodes` has one index per conductor, terminal-major, -1 for ground; `phase` the OpenDSS node number per conductor; `yprim` is row-major `[re, im]`; `static` the pybennu numeric fields that do not change with the solution (`resistance`, `reactance`, `charging`; `kva_rating_wdgN`, `num_taps_wdgN`, `min/max_tap_wdgN`, `wdgN_resistance`, `num_windings`, `reactance_wdg*_wdg3`; `rated_reactive_power`); a line or transformer also has `norm_amps` and `emerg_amps` (A, OpenDSS `NormalAmps` and `EmergAmps` as it reports them, a default rating included; 0 is no rating; absent in version 1) |
| `loads` | one row per load piece (a wye phase, or a delta pair): `{load, piece, a, b, kw, kvar, kv, vminpu, vmaxpu, vlowpu, model}`; `a`, `b` are node indices or -1; `kw`, `kvar`, `kv` are the piece's share and voltage base (line-neutral for a three-phase wye, line-line for a delta). The stamped `Yeq` is `conj(S) / Vn^2` |
| `source` | `{nodes, inj}`: the Norton current, the base residual `Y V - comp(V)` on the source's terminal-1 nodes. The exporter asserts the residual elsewhere is below 1e-9 of the largest nodal current (the Vlow and Vmin branches of the load model are not exercised by the base state: Task 3 tests them against the events) |
| `regulators` | `{transformer, winding, tap, min, max, step, control}`; `control` is every RegControl property as OpenDSS prints it, for phase 5 |
| `y` | OpenDSS's system Y at base, `[row, col, re, im]` row-major, no stored zeros (the assembly test compares against it) |
| `reference` | `v` (node voltages at base, `[re, im]`, 0 for floating nodes), `tags` (pybennu's numeric fields, unrounded) and `report` (what OpenDSS says about the base state: `{vmin, vmax, nodes: {bus_<bus>.<n>: vm_pu}, loading: {branch_<line> or transformer_<name>: percent of norm_amps}, violations: [[kind, element]]}`, kinds `low_voltage`, `high_voltage`, `thermal`; phase nodes 1 to 3 only; loading is the largest terminal 1 phase current, for lines that are not switches and transformers that are not regulators, and enabled, with `norm_amps` above 0) |

`assemble` (Rust) and the exporter's own check stamp every enabled element's Yprim and every load piece's `Yeq`, drop ground,
sum duplicates and drop exact zeros; the result equals `y` to 1e-16 relative on all three feeders.

### Disabled elements and floating nodes

The 8500 has five disabled switch lines. A disabled element has no nodes or Yprim inside OpenDSS, so the exporter enables it
briefly after the base is captured to read both, and records `enabled: false`; `assemble` skips it. Three of them join a phase
of a bus that nothing else reaches on that phase, so enabling them creates nodes: those are appended to `nodes` and listed in
`floating` (the 8500's `nodes` has 8,531 + 3). They sit in no enabled element, so their rows of Y are empty and their voltage
is 0 until a write closes the line; the solver must treat them as dead (identity row).

### The tags (pybennu's scheme, `reference.tags`)

`<class>_<opendss name>.<field>`, names lower case, classes `bus_ branch_ load_ shunt_ transformer_`, every `_p1 _p2 _p3 _pn`
slot present (0 where absent), the nine string fields left out. Computed with the calls pybennu's provider makes
(`Bus.puVmagAngle`, `CktElement.VoltagesMagAng`, `CurrentsMagAng`, `Powers`, `Transformers.Tap`), unrounded, and with its
quirks kept so the values match what it publishes:

- a bus fills `voltage_mag/ang_p1..p3` by position in `puVmagAngle`, not by node number;
- a branch's neutral source-side `real_power`/`reactive_power` go to attributes that are not published fields, so
  `real_power_src_pn` and `reactive_power_src_pn` stay 0;
- a transformer's `*_wdg2_*` fields read the LAST terminal and are keyed by winding 1's phases (a centre-tap secondary's
  missing keys read 0, as the baseline's shim does); `*_wdg3_*` are never filled; `real_power_pK` is winding 1's;
- a disabled element publishes all zeros except `active` and the static fields.

The 8500 master is `Master-unbal.dss` (as the plan says): 2,354 load pieces, not the balanced `Master.dss`'s 1,177 that the
baseline report ran, so its 367,792 numeric tags are not like-for-like with the baseline's counts.

Departure from pybennu's scheme: the model adds `branch_<line>.active_p1`, `_p2` and `_p3` (binary, writable) to every
switch line, 3 tags each, so the feeder model's tag count is the figure above plus 3 per switch line. They are not in
`reference.tags`. Everything else in pybennu's scheme is read-only except the `active` tags and a regulator's controlled
`tap_setting_wdg<w>`.

## The events file (`"format": "ferrofire-feeder-events"`)

`{format, version, feeder, events: [{name, writes, v, pre?}]}`. `v` is OpenDSS's solution (tolerance 1e-8, controls off) in
node order after applying `writes` from the base state, rounded to 10 significant digits. `pre` (when present) is a list of
writes applied and solved first, so a reclose starts from the open state; the base is restored after every event. Writes use the
tag names of the feeder model: `transformer_<reg>.tap_setting_wdg<w>`, `shunt_<cap>.active`, `branch_<line>.active` and, for
switch lines only, `branch_<line>.active_p<phase>` (the line's lowest phase). Events: every regulator +1 and -1 step (skipped
past `min`/`max`); every capacitor open, then close; every enabled switch line open, then reclose, and the same for its lowest
phase; one island, the two switch lines whose opening deadens the most nodes, opened together. IEEE 13: 14 events, IEEE 123: 55,
IEEE 8500: 196.

Switch lines are asserted to have no coupling between phases in their Yprim (relative 1e-9), so a phase open restamps one
conductor pair.
