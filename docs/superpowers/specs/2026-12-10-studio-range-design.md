# Studio range: ingest a SCEPTRE config, show the network, test field devices, trace field-device TUI writes

Date: 2026-12-10. Epic bead: ferrofire-88e7. Branch: feat/studio-range. Status: draft for the user to review at the end
of the day. Nothing is merged without the user.

Choices I made where the request left a gap are marked **(orchestrator's call)**. Code references are `file:line` in
the `ferrofire-wt-range` worktree at d155a986. Facts about the SCEPTRE files come from the maps of
`sceptre-phenix-apps` and `sceptre-phenix-topologies`. I did not run the Python app.

## 1. Goal

The request, cleaned up from speech-to-text. Studio must:

1. Read a SCEPTRE config of the network and draw it.
2. Talk to the live provider and the live field devices (fds), sync-check them and test them.
3. Let a person sit on an fd, in the TUI, send commands that go back to the provider, and show all of it in Studio.

The last point is the main goal. A change to the physical process must be easy to see in Studio: who wrote which tag,
and which tags moved after that.

## 2. Assumptions

- "sector" means SCEPTRE. "Farro fire", "Fero fire" and "fair fire" mean ferrofire. "Provider" means `ferrofire run`
  (the bennu REP port plus the datagram stream). It does not mean a Studio in-process run.
- "A config about the network" means two plain YAML files joined by hostname:
  - the scenario (`apiVersion: phenix.sandia.gov/v2`, `kind: Scenario`), app `sceptre`, with `hosts[]` and `metadata`;
  - the topology (`apiVersion: phenix.sandia.gov/v1`, `kind: Topology`), with `spec.nodes[]`.
  The topology is found by `metadata.annotations.topology`, not by file name. The soap fixture names its files
  `scenario.yaml` and `topology.yaml`; the others use `<name>-scenario.yaml`.
- The scenario and topology files do not contain the point list. The ground truth for points is the generated
  `config.xml` of each fd. `src/fd/config.rs` already parses it (`Config::parse`, `:469-479`).
- IP rules are copied exactly from the SCEPTRE app. The provider REP port is `tcp://<interfaces[0].address>:5555`. The
  publish endpoint is `metadata.publish_endpoint` or `udp://*;239.0.0.1:40000`. An fd serves its protocols on its first
  non-serial interface whose vlan is not `mgmt` (case-insensitive). It talks to the provider on its `mgmt` interface.
- "Sync" means: compare the fd `config.xml` with what the live provider serves, and report the differences. It does not
  push config to a running fd.
- "Test" means: read-only checks by default. Any write is behind an arm gate (section 8).
- The user on the fd uses the real TUI on the fd host, for example
  `docker exec -it rtu-1 ferrofire top --fd tcp://127.0.0.1:1340`.
- The rig (the Lima arm64 phenix range) has no host route to guests today. The first target is Docker on the Mac, which
  needs no phenix. Real phenix use needs Studio inside the range or forwarded ports (section 12).
- Studio only connects to endpoints that appear in the ingested range. This is the allow-list against SSRF
  (server-side request forgery).

## 3. Scope

In scope:

1. Ingest of a scenario, a topology and per-fd `config.xml` files.
2. A Range view in Studio: network graph, node health, point tables with live values.
3. A sync check (config vs provider) and a read-only test for each node.
4. An fd control port, so a person on an fd can write through the fd.
5. A TUI write mode in `ferrofire top`.
6. A Studio write feed with a "moved after the write" view.
7. An arm gate and a same-value write test from Studio.
8. A Docker demo on the Mac, tests, docs.

Out of scope (each becomes a bead, section 13):

- Deriving points from `infrastructures.yaml` and the register counter. This is the only way to show points before any
  experiment exists. It needs a golden test against the Python app.
- Pushing config to a running fd, hash compare, restart.
- Real DNP3, IEC-104 or BACnet master polling. Those fds get a TCP connect check plus the provider-side read of their
  mapped tags.
- Tunnelling through `mm cc` to reach guests, regex host names (renewables), editing SCEPTRE files in Studio.
- Authentication or TLS on the fd control port.
- Proof of cause. Studio shows "moved after the write", not "caused by".

## 4. The three candidate designs and the choice

Scores are 1 (weak) to 5 (strong). Fit is fit to the request. Reuse is how much existing code it uses. Risk is where
5 means low risk. Test is testability on Docker on a Mac. Review is whether the user can review it in a day.

| Design | Fit | Reuse | Risk | Test | Review | Notes |
|---|---|---|---|---|---|---|
| mvp | 4 | 5 | 4 | 5 | 5 | Smallest loop that works. Runs on Docker. Sync is only a tag diff. No arm gate. |
| range | 5 | 4 | 3 | 4 | 2 | Best safety, drift and test model. About 12 slices, a new `range/` tree, a derive engine. Too big. |
| ux | 4 | 4 | 3 | 3 | 3 | Best cause-to-effect view. Needs a Unix socket (no use across containers) and a lossy UDP feed. |

**Winner: mvp. (orchestrator's call.)** It is the only one that proves the whole loop on a Mac in a day, and it reuses
`cmdif::serve`, `Store::write`, `pull` and `top`. I grafted these parts onto it:

- From range: the arm gate and the same-value write test, the allow-list with 2 s timeouts and a fan-out limit, the
  drift list kinds that matter (missing, extra, wrong endpoint), the fixtures set, a CLI parity command, and the rule
  that uploaded file names never reach the disk.
- From ux: the write ledger with states (queued, sent, acked, rejected, no reply), the "moved after the write" list,
  the event feed, and the pulse on the node and edge (reduced-motion safe).

I left out of the winner: the Unix socket and the UDP feed of ux (Studio polls the control port instead, so nothing is
lost and nothing new listens), and the derive engine of range.

## 5. Facts the design rests on

- Studio has no provider. A run is an in-process model (`src/studio/run.rs:136-145`). The bennu provider is the CLI
  `ferrofire run` (`src/bennu.rs`). Studio does not know SCEPTRE (`grep` of `src/studio` finds no hit).
- An fd write reaches the provider by one path. A protocol server calls `store.write(tag, value)`, which queues
  (`src/fd/store.rs:160-169`). Each scan cycle sends one `WRITE=...` to the provider REP and handles ACK, ERR and no
  reply (`src/fd/scan.rs:26-100`). ACK means "queued at the provider". The provider applies the queue at its next tick
  (`src/bennu.rs:231-300`), which is why the fd has `ACK_HOLD`.
- `src/fd/cmdif.rs` is a ZMTP REP with `trait Points { names, read, write }` and `serve` (`:12,177`). Only client
  protocol modules start it today. Unknown verbs return a MALFORMED text (`:104`).
- `ferrofire top` is read-only (`src/tui.rs:103-145`) and its table holds `f64` only (`src/top.rs:23-30`). The only
  writers today are `probe write` and `probe play`. They bypass the fd (`src/probe.rs:679-720`).
- `/api/events` is one SSE stream that merges workspace and run events (`src/studio/http.rs:759-808`). The browser has
  one `EventSource` (`studio/web/src/events.ts`). The hardware gate (`HardwareDialog.tsx`, `Disarmer`) is the pattern
  for a gate.
- The provider keeps no write log and REP gives no peer address. So the fd must be the source of "who wrote".
- Bead mjj is open: a write to a tag that no output lists goes out through whichever output runs first
  (`src/fd/store.rs:252-256`). This design does not change it (section 11).

## 6. Architecture and data flow

```
 SCEPTRE files        config.xml per fd
      \                    /
       v                  v
   Studio range.rs ingest (graph, endpoints, points)
       |
       |  connect (user clicks)       poll 500 ms (REP, 1 s timeout)
       v                                   |
   Studio RangeHub ---- READ=a,b,c ----> provider (ferrofire run)  <-- WRITE= ---+
       |                                                                          |
       +---- STATUS / LOG=<seq> ---------------------------------> fd control port (cmdif REP, :1340)
       |                                                              |  store.write()
       | SSE event "range"                                            v
       v                                                           fd store -> scan cycle -> WRITE= to provider
   Browser Range view  <------- TUI on fd: ferrofire top --fd tcp://127.0.0.1:1340 (w = write)
```

Write path, step by step:

1. The user presses `w` in the TUI, types `tag=value`, and confirms with `y`.
2. The TUI sends `BY=<user>;WRITE=tag:value` to the fd control port.
3. The control port calls `Store::write`. The type and kind checks happen there. It adds a ledger entry in state
   `queued` and replies `ACK=`.
4. The scan cycle sends `WRITE=` to the provider. The ledger entry moves to `acked`, `rejected` or `no_reply`.
5. The provider applies the write at its next tick. Its values change in the stream and in `READ=`.
6. Studio polls `LOG=<seq>` on the fd and `READ=` on the provider. It shows the write row, then the tags that moved.

"ACK" in the TUI and in Studio means "the provider accepted it into its queue". The row shows "applied" only when Studio
sees a value move. A green tick never shows on "queued".

## 7. Ingest

New module `src/studio/range.rs`. Uses `serde_yaml` (as the models do) and `fd::config::Config`.

Types, all `Serialize`:

- `Range { name, nodes, edges, issues }`.
- `RNode { host, role, os, ifaces, provider, endpoints { rep, publish, protocols, control }, config }`.
  `role` is `metadata.type`: `provider`, `fd-server`, `fd-client`, `fep`, `opc`, `scada-server`, `hmi`,
  `engineer-workstation`, `historian`, or `plain` for a topology node with no sceptre entry (router, probe).
- `config` holds `{ path, tags, comms }` from a parsed `config.xml`.
- `REdge { from, to, kind }`. Kinds: `provider` (fd-server to `metadata.provider`, or `server_hostname`), `connected`
  (opc, engineer, fd-client, fep to `connected_rtus`; hmi to `connected_scadas`; historian to `primary`).

Rules:

- Join key is scenario `hostname` equal to topology `general.hostname`.
- Provider `rep` is `tcp://<interfaces[0].address>:5555`. `publish` has `*` replaced by the mgmt IP for each fd.
- Control endpoint is `tcp://<mgmt ip>:1340` by convention. An optional `<dir>/range.yaml` overrides it per host and can
  hold a `reach:` map (host to `address:port`) for forwarded ports.
- Config lookup per host: `<dir>/<host>/config.xml`, else `<assetDir>/injects/override/<host>_config.xml` (the soap
  layout).
- Problems become `issues` (unknown simulator, dangling edge, duplicate IP, bad `config.xml`, regex host name). Ingest
  never panics and never refuses a range for one bad host. The `Ferrofire` simulator and `firmware: ferrofire` exist
  only on unmerged commits of `sceptre-phenix-apps`. They are parsed as plain strings, never rejected.
- Host names are checked against `[A-Za-z0-9._-]+`. A path from the request never reaches the disk. Files are capped at
  2 MiB each.

Entry points:

- `ferrofire studio --range <dir>` loads the range at start. `POST /api/range/reload` loads it again. There is no file
  watcher.
- The browser can also post file text (`POST /api/range`), so a user can drop files without server paths.
- CLI parity: `ferrofire studio range check --dir <dir>` prints the issues and the sync diff and exits 1 on an
  error-level difference. It calls the same function as the route. It serves CI and users with no browser.

## 8. Live link, sync check, test, and the arm gate

New `src/studio/range_live.rs`. State `RangeHub` sits in `AppState` (`src/studio/mod.rs:46-96`). It holds the range,
live values, node health and a `broadcast::Sender<RangeEvent>` of 256 slots, as `Runs` does.

Connect:

- The user presses Connect (or starts with `--range-connect`). No socket opens before that. Studio never connects to an
  address that is not in the range or its `reach` map. Ports must be the node's own endpoints.
- One std thread polls while at least one SSE client is connected. It stops when the last client leaves. It does not
  use the hardware `Disarmer`.
- Provider: every 500 ms, `READ=` for all tags that any fd config uses, in the batches of `pull::read_chunk`. If the
  datagram stream is reachable, a receiver (as in `top --stream`, `src/top.rs:264`) feeds values instead, and `READ=`
  is the fallback. Multicast often does not cross Docker bridges, so the fallback is the default in the demo.
- Each fd with a control endpoint: `STATUS` and `LOG=<last seq>`.
- Timeout 1 s on each request. At most 16 requests in flight. A dead host does not block the others.
- Health from the age of the last good reply: under 2 s `ok`, 2 to 5 s `slow`, over 5 s `down`, never seen
  `unreachable`. The UI says "unreachable from Studio", not "down", when a node was never reached.

Events. One new SSE event name `range` on `/api/events`, merged in `http::events()` next to `run`:

- `{kind:"status", host, state, detail}`
- `{kind:"values", values:{tag:f64}}` (only changed tags, at most 4 Hz)
- `{kind:"write", seq, t_ms, host, by, via, tag, value, state, reason?}`
- `{kind:"moved", write_seq, tag, before, after, dt_ms}`
- `{kind:"resync"}` on lag.

Moved rule (from ux, with its limit written down): after a write is `acked`, Studio watches provider values for 10 s.
A tag counts as moved if `|after - before| > max(2% of its range, 3 x recent noise)`. The top 5 by relative change are
listed. The tooltip says "observed change, not proof of cause". It can mislabel when two writers act at once.

Sync check, `POST /api/range/{host}/test` and `GET /api/range/sync`. Pure function `diff(config_tags, provider_query)`:

- `missing_on_provider`: the fd config uses a tag the provider does not serve. Error.
- `provider_unmapped`: the provider serves a tag no fd maps. Info.
- `output_endpoint`: the config `<output>` endpoint is not the provider REP. Warn.
- `input_endpoint`: the config `<input>` endpoint is not the provider publish endpoint with the mgmt IP. Warn.
- `read_only_output`: an fd output tag is read-only on the provider. Error.
- Each item has `severity`, `host`, `tag`, `expected`, `actual`.

Read-only test ladder per node, each step stops the next on failure:

1. `reach`: TCP connect to the provider REP, the fd protocol port and the fd control port.
2. `query`: provider `QUERY` returns the tag list (count and writable count).
3. `read_all`: provider `READ=` of every tag this fd maps. Missing or non-numeric tags are listed.
4. `control`: fd `STATUS` answers, `provider_ok` is true.

Arm gate and write test (from range, cut down to what the request needs):

- Every route is read-only. `POST /api/range/arm` and `POST /api/range/{host}/test/write` return 403 `not_armed` unless
  an arm record exists. Max 15 minutes. Arm needs the dialog walk-through (warning, scope, check, type the range name).
  Auto-disarm on expiry, on SIGINT/SIGTERM, and on explicit Disarm. No MCP tool can arm or write.
- The only write Studio can send is the **same-value round trip**: READ `v0`, WRITE `tag=v0`, READ again, expect `v0`.
  It checks that the whole write path works and changes nothing in the process. Studio also checks the value against
  the `QUERY` metadata first (`probe::check_points`), so a refused write never leaves the box.
- Every arm, disarm, refusal and write adds an audit line in the format of `probe::audit_line` to
  `<dir>/range-audit.jsonl` and to the UI.
- A "nudge" write (change the value) from Studio is not built. The person at the TUI is the one who changes the
  process. The arm gate is on the machine where the person is acting. **(orchestrator's call.)**

## 9. The fd control port and the TUI write path

### 9.1 fd control port

New `src/fd/control.rs`. New flag `ferrofire field-device --control <endpoint>`, default off. With no value it binds
`tcp://127.0.0.1:1340`. The demo sets `tcp://0.0.0.0:1340` on a private Docker network. Docs say: bind to loopback
unless the network is private.

- `StorePoints { store, tags, ledger }` implements `cmdif::Points`.
  - `names()` returns the config tags, sorted.
  - `read(tag)` reads the store value.
  - `write(tag, v)` calls `Store::write(tag, v)`. Kind and unknown-tag errors come back as `ERR=` text. On success it
    adds a ledger entry in state `queued`.
- The wrapper in `serve` handles three extra verbs, then hands everything else to the stock `cmdif::reply`, so
  `bennu-probe` still works against the same port:
  - `STATUS` replies `ACK=<json>`: `{name, cycle, provider_ok, queued, tags, uptime_ms}`.
  - `LOG=<seq>` replies `ACK=<json array>` of ledger entries with `seq` above the argument.
  - `BY=<name>;` is a prefix on a command. It sets the `by` label. No prefix gives `by = "control"`. It is a label, not
    authentication.
  - `VIA=<client>;` is a prefix like `BY=`. `tui` is the only label taken; no prefix or any other text gives `via = "control"`.
- Ledger: a ring of 256 entries `{seq, t_ms, by, via, tag, value, state, reason}`. `via` is `tui` or `control`. States: `queued`,
  `acked`, `rejected`, `no_reply`. Small hooks in `Store::ack`, `Store::reject` and the no-reply branch of `scan.rs`
  set the state. **Writes from Modbus and DNP3 also get ledger entries with `via: modbus` or `via: dnp3`**, so an
  operator write from SCADA shows in the same feed. That is two lines in `Store::write` callers. If the hooks grow
  past about 30 lines, ship `queued` only and file a bead. **(orchestrator's call.)**
- The ledger is in memory and is lost on fd restart. Studio keeps the durable copy in its audit file.
- The provider changes nothing. The write is an ordinary `WRITE=` from the fd `Output`.

### 9.2 TUI write mode

No new TUI. Extend `ferrofire top` (`src/top.rs`, `src/tui.rs`).

- New source `--fd <endpoint>` beside local, `--stream` and `--replay`. It sends `QUERY=`, then `READ=a,b,c` every
  250 ms (reusing `pull::requests` and `read_chunk`) and feeds the existing `Msg::Tag` and `Msg::Frame`.
- The source thread holds the `Requester`. It stays read-only unless started with `--write`.
- Keys with `--write` (existing keys q, /, s, p, l stay):
  - `w`: edit the selected tag. The prompt shows the kind and the limits. A binary tag toggles on Enter. An analog tag
    takes a number.
  - Enter: check the kind and limits locally, then show "write pump.speed 60 -> 80 ? [y/N]".
  - `y` sends. `n` or Esc cancels.
  - `u`: undo the last write (writes the old value back, with the same confirm).
  - `e`: toggle the history pane.
- Feedback: a status line and a marker on each row from the ledger state (`..` queued, `ok` acked, `!!` rejected with
  the reason in the history pane, `??` no reply). The TUI polls `LOG=` for these states. When the provider value moves,
  the history pane adds an effect line such as `pump.flow 12.0 -> 18.4`.
- The table value stays `f64`. Write mode keeps its own kind map from `QUERY` and does not change the shared table
  type.
- `w` on the replay or stream source shows "read-only source".
- The key handler is a pure state machine (idle, editing, confirming), so tests need no terminal.

## 10. Studio UI

There is no router (`App.tsx`). Add a mode switch, not a route. Keep the diagram `State` and `store.ts` untouched.

- `App.tsx`: header toggle `Range` (a button with `aria-pressed`). In Range mode `.center` shows `RangeView` and the
  right aside shows `RangePanel`. Run, Hardware and Tutor controls hide.
- `RangeView.tsx`: a second `ReactFlow` (already installed) with node type `HostNode`. The layout is deterministic
  columns by role (provider, fd and fep, opc/scada/hmi/historian, other) from a 20-line function in `rangeLayout.ts`. No
  layout library.
- `HostNode`: host, role pill, IP, health dot with a text label (never colour only), a count of drift items, and a
  "writing" pulse for 5 s after a write seen. The pulse also runs on the edge to the provider. It honours
  `prefers-reduced-motion`.
- `RangePanel.tsx` tabs for the selected node: Node (interfaces, endpoints, point table with live values), Sync (diff
  grouped by severity), Test (run the read-only ladder; a result table), Arm (the dialog, the audit list).
- `WriteFeed.tsx` along the bottom, newest first: time, host, origin badge (`tui`, `modbus`, `dnp3`, `studio`), tag,
  old to new value, state badge, and "moved after: pump.flow 12.0 -> 18.4 (+1.2 s)". A click focuses the tag.
  The list has `aria-live="polite"`.
- `ImpactPlot`: reuses `LivePlots` and the 120 s history of `live.ts`, if its props take a tag map. The plot of the
  focused tag and the top 3 moved tags gets a vertical marker at each write. If `LivePlots` cannot draw markers cheaply,
  the feed shows the times and markers are a follow-up bead.
- `RangeArmDialog.tsx`: modelled on `HardwareDialog.tsx`, with an injectable `check` prop for tests. While armed, a red
  "RANGE WRITES ARMED" bar shows a countdown and a Disarm button.
- `rangeStore.ts` is its own reducer (`useReducer`). `events.ts` gains `range` in `StudioEvent` and one `case`.
  Without `--range`, the view shows one sentence and the command to start it.
- A11y: `aria-label` on regions and dialogs, `aria-pressed` on toggles, tables with headers. The view goes in
  `e2e/views.mjs`, so axe (dark and light) and the gallery cover it.

## 11. File-by-file changes

Rust:

| File | Change |
|---|---|
| `src/fd/control.rs` (new) | `StorePoints`, wrapper verbs `STATUS`, `LOG=`, `BY=`, ledger ring, `serve` |
| `src/fd/mod.rs` | `--control` flag, `mod control`, spawn beside the protocol modules with the same cancel token |
| `src/fd/store.rs`, `src/fd/scan.rs` | ledger state hooks in `ack`, `reject`, no-reply; `via` on `write` |
| `src/top.rs`, `src/tui.rs` | `--fd`, `--write`, prompt state machine, ledger markers, history pane |
| `src/probe.rs` | make `check_points` and `audit_line` `pub(crate)` |
| `src/studio/range.rs` (new) | ingest types, loader, `diff`, health function |
| `src/studio/range_live.rs` (new) | `RangeHub`, poll thread, arm record, moved rule, audit file |
| `src/studio/mod.rs` | `--range`, `--range-connect`, `AppState.range`, `mod range`, stop on SIGTERM |
| `src/studio/http.rs` | routes (section 12), `range` event in the SSE merge |
| `src/studio/mcp.rs` | read-only tools `range_get`, `range_sync`, `range_events` |
| `src/main.rs` | `studio range check` sub-command |

Web (`studio/web/src/`): `RangeView.tsx`, `HostNode.tsx`, `RangePanel.tsx`, `WriteFeed.tsx`, `RangeArmDialog.tsx`,
`rangeStore.ts`, `rangeApi.ts`, `rangeLayout.ts` (new); `App.tsx`, `events.ts`, `api.ts`, `theme.css` (edit).

Deploy: `deploy/range-demo/{docker-compose.yml,README.md,demo.sh,ip-check.sh}`.

Fixtures: `tests/fixtures/range/{soap,ffarm64}/` copied from `~/git/sceptre-phenix-topologies/soap` and
`~/git/phenix-waterway-range/topologies/ffarm64`, so tests do not depend on `~/git`. The `waterway` fixture is
ingest-only (Modbus, full SCADA stack, no generated `config.xml`). Helloworld and renewables are not SCEPTRE-app
scenarios and are not used.

Docs (simple English): `docs/studio.md` (Range section, routes, `range` event, security), `docs/studio-guide.md`
(walk-through), `docs/field-device-config.md` (control port, verbs), `docs/tools.md` (`top --fd`, and the probe-map note
at `:107`), `docs/testing.md` (Studio row). `mkdocs.yml` changes only if a page is added; the plan adds none.

No new Rust crates and no new npm packages.

## 12. API routes

All routes sit behind the existing guard (token, Origin check, JSON content type).

| Route | Purpose |
|---|---|
| `GET /api/range` | the graph, issues and last health; 404 without a range |
| `POST /api/range` | ingest `{scenario, topology, configs?:{host:xml}, reach?}` as text; 422 with issues on bad YAML |
| `POST /api/range/reload` | read the files again |
| `POST /api/range/connect`, `.../disconnect` | start and stop polling |
| `GET /api/range/sync` | the sync diff for all nodes |
| `POST /api/range/{host}/test` | the read-only ladder for one node, in `blocking()` |
| `POST /api/range/arm`, `DELETE /api/range/arm` | arm `{minutes<=15, ack:"<range name>"}`; disarm |
| `POST /api/range/{host}/test/write` | armed only: the same-value round trip for `{tag}` |
| `GET /api/range/events?since=<seq>` | last 500 events, for reload |
| `GET /api/range/audit` | tail of the audit file |

MCP has read-only tools only. Studio has no route that changes the process value.

Reaching the range: on a real phenix range there is no host route to guests. Use Studio inside the range, or the `reach`
map with forwarded ports. A `mm cc` tunnel is a follow-up bead.

## 13. Safety

1. Studio opens no socket before Connect. It opens sockets only to addresses in the range (or `reach`) and only to ports
   that the node serves.
2. All Studio routes are read-only except the same-value test, which needs an arm record. Arm lasts at most 15 minutes
   and ends on SIGINT, SIGTERM or Disarm. Writes outside the arm scope return 403.
3. Studio never changes a process value. Only a person at the TUI does, and the TUI needs `--write` and a `y` confirm.
4. No MCP tool arms or writes.
5. The fd control port is a new listener with no authentication. It is off by default, binds loopback by default, and
   the docs say to use a private network. `BY=` is a label only.
6. Non-loopback Studio needs `--token` (unchanged).
7. Uploaded files: 2 MiB each, validated host names, no request path used on disk.
8. The fd ledger and the Studio feed are for display. Nothing gates a write on them.

## 14. Test plan

Pure unit tests come first. They need no sockets, as `transport` traits allow.

Rust (`tests/`):

- `studio_range.rs`: ingest of soap and ffarm64. Node count, roles, mgmt and protocol IPs, provider REP, edges. The tags
  of rtu-1 equal `pull::tags_from_file`. The topology is found by annotation when file names differ. A host with no
  sceptre entry stays a plain node. A bad `config.xml` gives an issue, not an error. `diff` has one case for each drift
  kind. The health function has a table test. A waterway run proves the full SCADA roles ingest.
- `fd_control.rs`: `StorePoints` over a real `Store` (write queues; bad tag and wrong kind give the expected `ERR=`; the
  ring is bounded and `seq` increases). Wrapper verbs parse. An unknown verb still returns the stock MALFORMED text, and
  a plain `WRITE=` works (stock compatibility). Ledger states for ACK, ERR and no reply. A loopback test in the style of
  `cmdif_net.rs`: an fd with a fake provider REP, a control `WRITE`, and the fake provider receives `WRITE=tag:value`.
- `top_fd.rs`: the prompt state machine (edit, confirm, cancel, undo, kind check, read-only source) and the `READ=`
  reply mapping.
- `studio_range_live.rs`: with fake requesters, node states, `write` and `moved` events, the threshold edge cases, lag
  resync, 100 fake hosts with 10 dead finish within the timeout times `ceil(100/16)`, results arrive step by step.
- Safety tests (first class): the write route returns 403 when unarmed; arm expiry (fake clock); scope; disarm on
  SIGTERM path; an unknown host and an out-of-range port are refused (SSRF); the MCP tool list has no write tool.
- Integration with real SCEPTRE fixtures: a test that ingests the soap fixture, loads the four
  `rtu-N_config.xml` files, and diffs them against a provider tag list served by `bennu` in process. This proves the
  join and the sync check on real generated files.
- Mutation bar (user rule): `mutator --lines <n,...> --no-coverage --test-command "cargo test --test fd_control --test studio_range"`
  on the changed lines of each file, 0 survivors. First hand-break one line to prove the narrowed command catches it.
- Gates: `make check`, `make web-check`, `make docs`, clippy.

Web:

- vitest beside sources: `rangeLayout.test.ts` (deterministic positions), `rangeStore.test.ts` (status, values, write,
  moved, resync), `rangeApi.test.ts`, `RangeArmDialog.test.ts` (injectable `check`).
- Playwright `e2e/range.spec.ts` in the `ff-e2e` container, using the `fake_t4.pl` pattern: start a real
  `ferrofire run` provider with a small model and a real `field-device --control`, plus a second fd that points
  nowhere (dead). The spec ingests the ffarm64 fixture, sees the nodes and the green and red health, sees one seeded
  drift (a config with a tag the provider lacks), arms and runs the same-value test, then sends a `BY=ryan;WRITE=` to
  the control port with a script that stands in for the TUI. It asserts that the feed row appears and that a moved tag
  is listed. It runs `axe` through the new `views.mjs` entry, in dark and light.

Docker demo (acceptance on the Mac):

- `deploy/range-demo/docker-compose.yml`: two user-defined networks (mgmt `172.16.1.0/24`, ICS or EXP per the fixture),
  static IPs and hostnames from the fixture, so the real `config.xml` endpoints (`tcp://172.16.1.2:5555`) work
  unchanged and Studio needs no address map. Services: `power-provider` (`ferrofire run --server tcp://0.0.0.0:5555`),
  `rtu-1` and `rtu-2` (`field-device --file ... --control tcp://0.0.0.0:1340`), `studio` (`--range /range --listen
  0.0.0.0:7654 --token dev`, port published).
- `demo.sh` prints three steps: `docker compose up -d`, open the URL, then
  `docker exec -it rtu-1 ferrofire top --fd tcp://127.0.0.1:1340 --write`. `ip-check.sh` fails if the compose IPs
  differ from the topology (a guard against fixture drift).
- Demo script for the review: open Range, press Connect, see green nodes, press Test on rtu-1, in the TUI select a
  tag, `w`, type a value, `y`, then watch the feed row and the moved tags in Studio inside about 1 s.
- Docker Desktop on a Mac may not carry UDP multicast between containers. Studio uses `READ=` polling in the demo. The
  fd input stream is checked in slice 0.

## 15. Slices

Each slice is a bead under ferrofire-88e7 with `blocks` edges, in this order. A slice finishes with its tests, docs
lines and a mutation run on its changed lines.

0. Spike (no merge). In Docker, run `ferrofire run` and the soap `rtu-N_config.xml` fds on one compose network with the
   fixture IPs. Check that the provider serves the tags those files use and whether the fd input multicast works. Choose
   soap or ffarm64 for the demo. Copy fixtures into `tests/fixtures/range/`.
1. fd control port and ledger (`control.rs`, flag, hooks), `tests/fd_control.rs`.
2. TUI write mode (`top --fd --write`), `tests/top_fd.rs`.
3. Studio ingest (static): `range.rs`, `--range`, `GET /api/range`, reload, CLI check, `tests/studio_range.rs`.
4. Live link: `RangeHub`, poll thread, `range` event, connect and disconnect, sync diff, read-only test ladder.
5. Web Range view: toggle, layout, `HostNode`, `RangePanel`, `rangeStore`, vitest. Static first, then live colours.
6. Write feed and moved view: `write` and `moved` events, `WriteFeed`, plot markers, pulse.
7. Arm gate and same-value test: routes, `RangeArmDialog`, audit, safety tests.
8. Docker demo: compose, README, scripts, the manual loop on the Mac.
9. E2E and a11y: `range.spec.ts`, `views.mjs`, gallery.
10. Docs and close-out: studio.md, studio-guide.md, field-device-config.md, tools.md, testing.md, `make docs`, and the
    follow-up beads.

Slices 1 and 3 are independent and can run in parallel. Slice 4 needs 1 and 3. Slice 6 needs 1, 2 and 4.

## 16. Risks and open questions

1. Multicast over Docker Desktop. The fd stream may not reach the fd. The demo uses `READ=` polling. Slice 0 decides if
   an fd flag is needed. It is not built unless the spike fails.
2. `ferrofire run` may not serve the soap PyPower tags exactly. Slice 0 checks. The fallback is the ffarm64 fixture with
   the `config.xml` from `ferrofire-rtu-test/injects`.
3. ACK means queued. A write that the provider refuses later shows only if the ledger hooks land. The UI must say
   "queued", not "applied", until a value moves.
4. Bead mjj (unowned points). A TUI write to a tag that no output lists goes out through whichever output runs first.
   The demo fixtures have one output for each fd. The sync diff gets a `unowned_output_tag` warning. I do not decide the
   semantics here.
5. The fd control port is a new, unauthenticated listener. Mitigation in section 13. Authentication is a follow-up.
6. The moved view is a correlation. It can mislabel when two writers act at once. The UI says so. The upgrade path is
   per-tag dependencies from the diagram.
7. The ledger is in memory and is lost on fd restart. The Studio audit file is the durable record.
8. Sync reads `config.xml` from files, not from the running fd. The file can differ from what the fd runs. A hash compare
   is a follow-up bead.
9. Beads 7ou.11 (range proof, lease expired 2026-11-30) and m8y (diagram to `config.xml`, the opposite direction)
   overlap. I do not touch them. Check with the user before reusing the 7ou.11 rig scripts.
10. The `Ferrofire` simulator and `firmware: ferrofire` are on unmerged `sceptre-phenix-apps` commits. The ingest accepts
    unknown values.
11. Open question for the user: is the same-value write test from Studio enough, or does the user also want Studio to
    nudge a value? The design says no, for safety.
12. Open question for the user: Docker on the Mac first, then the rig? The design says yes. A phenix run needs `reach`
    or Studio inside the range.

## 17. Follow-up beads (discovered-from ferrofire-88e7)

- Derive points from `infrastructures.yaml` and the register counter, with a golden test against the Python app.
- Config push, hash compare and restart through `watch`.
- `mm cc` tunnel, so Studio can reach guests on the rig.
- Real DNP3, IEC-104 and BACnet master polling.
- Authentication on the fd control port, and a provider-side write log (`--stamp-writes` correlation).
- Per-tag causal model for the moved view.
- Regex host names and an auto-layout for large ranges.
