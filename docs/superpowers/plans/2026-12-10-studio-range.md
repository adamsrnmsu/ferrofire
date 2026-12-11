# Studio Range Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Studio ingests a SCEPTRE config (phenix scenario plus topology), draws the network, connects to the live provider and field devices (fds), sync-checks and tests them, and shows every write that a person sends from an fd TUI, with the tags that moved afterwards.

**Architecture:** Studio gets `src/studio/range.rs` (ingest, `diff`, health) and `range_live.rs` (`RangeHub`, poll thread, `range` SSE event). The fd gets a control port (`src/fd/control.rs`) that wraps `cmdif` with `STATUS`, `LOG=<seq>` and `BY=`, and keeps a write ledger. `ferrofire top` gets `--fd` and `--write`. The web app gets a Range mode with its own reducer. A Docker compose demo proves the loop on a Mac.

**Tech Stack:** Rust (ferrofire, `serde_yaml`, `cmdif` ZMTP REP), TypeScript/React in `studio/web` (React Flow already installed, vitest, Playwright), Docker compose. No new crate. No new npm package.

**Spec:** `docs/superpowers/specs/2026-12-10-studio-range-design.md` (cited as "spec §N"). Epic bead: `ferrofire-88e7`. Branch `feat/studio-range`.

## Global Constraints

- Studio never changes a process value. The only Studio write is the same-value round trip (READ v0, WRITE tag=v0, READ v0), armed only. No MCP tool arms or writes. (spec §8, §13)
- Studio opens no socket before Connect, and only to addresses and ports that the range (or its `reach` map) lists. Timeout 1 s per request, 16 requests in flight at most. (spec §8, §13)
- The fd control port is off by default, binds loopback by default, has no authentication. `BY=` is a label only. (spec §9.1, §13)
- ACK means "queued at the provider". The UI shows "applied" only when a value moves. (spec §6)
- Ingest never panics and never refuses a range for one bad host. Host names match `[A-Za-z0-9._-]+`, files cap at 2 MiB, no request path reaches the disk. (spec §7)
- Existing behaviour stays: `cmdif` stock verbs, `top` read-only modes, the diagram `State` and `store.ts`, bead mjj semantics, beads 7ou.11 and m8y untouched. (spec §5, §16)
- Fixtures live in `tests/fixtures/range/` so tests never read `~/git`.
- Docs are simple English (skill `simple-english`, Plain mode).
- Every task: `make check` green; `make web-check` when `studio/web` changes; `make mutate-changed BASE=main TESTS="<tests/ names>"` with 0 survivors on the changed `src/` lines (hand-break one line first to prove the narrowed command catches it); `.mutate.lock` held while it runs.
- Commits: explicit paths, conventional subject, plain-English body with numbers, `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`, no claude.ai links, never push, never `--no-verify`. Each task closes its bead with a reason.
- File conflicts: tasks 8 to 11 each add routes in their own file `src/studio/range_http.rs` (created in Task 7, mounted by one line in `http.rs`), and use their own module (`range_test.rs`, `range_arm.rs`). This is a small deviation from spec §11 so parallel tasks do not collide. Say so in the commit body.

## Task order and parallel groups

Waves run top to bottom. Tasks in one wave have no edge between them and touch different files, so they run in parallel.

| Wave | Tasks | Needs |
|---|---|---|
| 1 | 1 spike and fixtures, 2 fd ledger, 4 top `--fd` read, 6 range ingest | none |
| 2 | 3 fd control port, 7 Studio wiring | 3 needs 2; 7 needs 6 |
| 3 | 5 top write mode, 8 RangeHub live link, 12 web store, api, layout | 5 needs 3, 4; 8 needs 3, 7; 12 needs 7 |
| 4 | 9 sync diff and test ladder, 10 write events and moved rule, 13 web static view, 17 Docker demo | 9, 10 need 8; 13 needs 12; 17 needs 1, 3, 5, 8 |
| 5 | 11 arm gate and same-value test, 14 web live | 11 needs 9; 14 needs 8, 9, 13 |
| 6 | 15 web write feed, 16 web arm dialog | 15 needs 10, 14; 16 needs 11, 14 |
| 7 | 18 e2e and a11y | 15, 16, 17 |
| 8 | 19 docs and close-out | all |

## Review Focus

1. A write sent on the fd control port reaches the provider as an ordinary `WRITE=` and the ledger state follows ACK, ERR and no reply: `control_write_reaches_provider`, `ledger_states` (Tasks 2, 3).
2. The sync diff catches each drift kind on real SCEPTRE files: `soap_files_diff_against_bennu` (Tasks 6, 9).
3. An unarmed write route returns 403, a host or port outside the range is refused, the MCP list has no write tool: `unarmed_is_403`, `ssrf_refused`, `mcp_has_no_write_tool` (Task 11).
4. A dead host never blocks the others: 100 fake hosts with 10 dead finish inside the bound: `dead_hosts_do_not_block` (Task 8).
5. The Docker loop works on a Mac: TUI write shows in the feed and moved list in about 1 s (Tasks 17, 18).

---

### Task 1: Spike and fixtures (slice 0)

**Wave 1. Depends on: none. Blocks: 6, 17.**

**Files:**
- Create: `tests/fixtures/range/soap/`, `tests/fixtures/range/ffarm64/` (copies from `~/git/sceptre-phenix-topologies/soap` and `~/git/phenix-waterway-range/topologies/ffarm64`, plus `rtu-N_config.xml` files), `tests/fixtures/range/waterway/` (ingest only)
- Create: `docs/superpowers/plans/2026-12-10-studio-range-spike.md` only if the result changes a later task (short note, not a report)

- [ ] **Step 1: Copy fixtures.** Keep file names. Add a `README` line per fixture with the source path and commit.
- [ ] **Step 2: Spike in Docker.** Run `ferrofire run` and the soap `rtu-N_config.xml` fds on one compose network with the fixture IPs. Check three facts: the provider serves the tags those files use; the fd input multicast works or not on Docker Desktop; `READ=` polling returns values.
- [ ] **Step 3: Choose** soap or ffarm64 for the demo and record it in the bead (`bd update`), and in the spike note only if it changes a task.
- [ ] **Step 4: Gates and commit**: fixtures only, so `make check` must stay green (fixtures must not break `dry` or `deny`); commit `test(range): sceptre fixtures and docker spike result`.

**Done when:** fixtures are in the tree, the three spike facts are written in the bead, the demo fixture is chosen. No source change, so no mutation run.

---

### Task 2: fd write ledger and state hooks

**Wave 1. Depends on: none. Blocks: 3.**

**Files:**
- Create: `src/fd/ledger.rs` (`Ledger`, `Entry { seq, t_ms, by, via, tag, value, state, reason }`, `State::{Queued, Acked, Rejected, NoReply}`, ring of 256)
- Modify: `src/fd/store.rs` (`write` takes `via`, hooks in `ack` and `reject`), `src/fd/scan.rs` (no-reply branch), `src/fd/mod.rs` (`mod ledger`), callers of `Store::write` in the Modbus and DNP3 modules (`via: modbus`, `via: dnp3`)
- Test: `tests/fd_ledger.rs` (or unit tests in `ledger.rs` if the API stays crate-private)

**Interfaces:**
- Produces: `Ledger::add(by, via, tag, value) -> seq`, `Ledger::set_state(seq, State, reason)`, `Ledger::since(seq) -> Vec<Entry>`. The store holds one `Arc<Ledger>`.
- Rule: if the hooks grow past about 30 lines, ship `queued` only plus the TUI `via`, and file a bead for the rest (spec §9.1).

- [ ] **Step 1: Write failing tests**: `ring_is_bounded_and_seq_increases` (300 adds keep 256, `seq` strictly up); `since_returns_newer_only`; `ledger_states` (ACK sets `acked`, ERR sets `rejected` with the reason, no reply sets `no_reply`); `modbus_write_gets_an_entry_with_via`.
- [ ] **Step 2: Run** `make test` (or `$IN cargo test --test fd_ledger`). Expected: FAIL (does not compile).
- [ ] **Step 3: Implement** the ledger and the three hooks. `Store::write` keeps its old behaviour when the ledger is absent.
- [ ] **Step 4: Run** the same command plus the existing fd tests. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="fd_ledger"`; commit `feat(fd): write ledger with queued, acked, rejected and no_reply states`.

**Done when:** every `Store::write` caller records a ledger entry, the three terminal states are set by the real ACK, ERR and no-reply paths, 0 mutation survivors.

---

### Task 3: fd control port (`--control`)

**Wave 2. Depends on: 2. Blocks: 5, 8, 10, 17.**

**Files:**
- Create: `src/fd/control.rs` (`StorePoints`, wrapper over `cmdif::serve`, verbs `STATUS`, `LOG=<seq>`, `BY=<name>;` prefix)
- Modify: `src/fd/mod.rs` (`--control <endpoint>`, default off, bare flag binds `tcp://127.0.0.1:1340`, spawn beside the protocol modules with the same cancel token), `docs/field-device-config.md` (control port, verbs, private-network warning)
- Test: `tests/fd_control.rs`

**Interfaces:**
- Consumes: `cmdif::Points { names, read, write }`, `cmdif::reply`, `Store`, the Task 2 ledger.
- Produces: `STATUS` replies `ACK=<json>` `{name, cycle, provider_ok, queued, tags, uptime_ms}`; `LOG=<seq>` replies `ACK=<json array>` of entries above `seq`; every other verb goes to stock `cmdif::reply` unchanged.

- [ ] **Step 1: Write failing tests**: `store_points_write_queues_and_adds_ledger`; `bad_tag_and_wrong_kind_give_err` (expected `ERR=` text); `status_and_log_verbs_parse`; `by_prefix_sets_the_label_and_default_is_control`; `unknown_verb_returns_stock_malformed`; `plain_write_still_works` (stock compatibility, `bennu-probe` style); `control_write_reaches_provider` (loopback, style of `cmdif_net.rs`: an fd with a fake provider REP, a control `WRITE`, the fake provider receives `WRITE=tag:value`).
- [ ] **Step 2: Run** `$IN cargo test --test fd_control`. Expected: FAIL.
- [ ] **Step 3: Implement.** Port 1340 is the convention. No new crate.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Docs**: the control port section in `docs/field-device-config.md`, simple English.
- [ ] **Step 6: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="fd_control fd_ledger"`; commit `feat(fd): control port with status, log and by verbs`.

**Done when:** `ferrofire field-device --control` serves the three verbs next to the stock ones, `control_write_reaches_provider` passes, the flag is off by default, 0 survivors.

---

### Task 4: `top --fd` read source

**Wave 1. Depends on: none. Blocks: 5.**

**Files:**
- Modify: `src/top.rs`, `src/tui.rs` (new source `--fd <endpoint>`: send `QUERY=`, then `READ=a,b,c` every 250 ms with `pull::requests` and `read_chunk`, feed `Msg::Tag` and `Msg::Frame`)
- Test: `tests/top_fd.rs`

**Interfaces:**
- Produces: a source function that takes a `Requester` trait object (so tests use a fake) and stays read-only. The table value stays `f64`. `--write` is not read here (Task 5).

- [ ] **Step 1: Write failing tests**: `read_reply_maps_to_tag_msgs` (a fake `READ=` reply gives `Msg::Tag` per tag); `query_reply_builds_the_kind_map` (binary vs analog, writable flag); `source_polls_in_chunks` (more tags than `read_chunk`); `missing_tag_in_reply_is_skipped_not_fatal`.
- [ ] **Step 2: Run** `$IN cargo test --test top_fd`. Expected: FAIL.
- [ ] **Step 3: Implement** the source and the CLI flag. Existing `--stream`, `--replay` and local source stay unchanged.
- [ ] **Step 4: Run** `$IN cargo test --test top_fd --test top`. Expected: PASS.
- [ ] **Step 5: Docs line** for `top --fd` in `docs/tools.md`.
- [ ] **Step 6: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="top_fd"`; commit `feat(top): --fd source reads a field device control port`.

**Done when:** `ferrofire top --fd tcp://127.0.0.1:1340` shows live values from a control port, 0 survivors.

---

### Task 5: `top --write` prompt state machine and ledger markers

**Wave 3. Depends on: 3, 4. Blocks: 17.**

**Files:**
- Modify: `src/top.rs`, `src/tui.rs` (keys with `--write`: `w` edit, Enter check and confirm, `y` send, `n` or Esc cancel, `u` undo, `e` history pane; row markers `..` `ok` `!!` `??` from `LOG=`; effect lines in the history pane; "read-only source" on stream and replay)
- Test: `tests/top_fd.rs` (extend)

**Interfaces:**
- Produces: a pure `fn key(state: Prompt, key: Key, kinds: &Kinds) -> (Prompt, Option<Action>)` with `Prompt::{Idle, Editing, Confirming}`; an `Action::Send("BY=<user>;WRITE=tag:value")`. The key handler needs no terminal. Without `--write` the source thread sends no `WRITE`.

- [ ] **Step 1: Write failing tests**: `edit_confirm_send`; `cancel_with_n_and_esc`; `undo_writes_the_old_value_with_confirm`; `binary_tag_toggles_on_enter`; `analog_out_of_limits_is_refused_locally`; `kind_mismatch_is_refused_locally`; `w_on_replay_or_stream_says_read_only_source`; `no_write_flag_sends_nothing`; `ledger_markers_follow_log_states`; `effect_line_when_provider_value_moves`.
- [ ] **Step 2: Run** `$IN cargo test --test top_fd`. Expected: new tests FAIL.
- [ ] **Step 3: Implement.** Write mode keeps its own kind map from `QUERY` and does not change the shared table type.
- [ ] **Step 4: Run** `$IN cargo test --test top_fd --test fd_control`. Expected: PASS.
- [ ] **Step 5: Docs**: the `--write` keys in `docs/tools.md`.
- [ ] **Step 6: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="top_fd fd_control"`; commit `feat(top): write mode with confirm, undo and ledger markers`.

**Done when:** a scripted key sequence drives a write through a real control port to a fake provider, markers change with the ledger state, 0 survivors.

---

### Task 6: Studio range ingest (`range.rs`)

**Wave 1. Depends on: none (fixtures from Task 1 are needed for the last test; start with inline YAML and add the fixture test when Task 1 lands). Blocks: 7.**

**Files:**
- Create: `src/studio/range.rs` (`Range`, `RNode`, `REdge`, `issues`, loader, `diff`, `health`)
- Modify: `src/studio/mod.rs` (`mod range`), `src/probe.rs` (make `check_points` and `audit_line` `pub(crate)`)
- Test: `tests/studio_range.rs`

**Interfaces:**
- Consumes: `serde_yaml`, `fd::config::Config::parse`, `pull::tags_from_file`.
- Produces: `pub fn load(dir: &Path) -> Range`, `pub fn load_text(scenario: &str, topology: &str, configs: &BTreeMap<String,String>, reach: &Reach) -> Range`, `pub fn diff(config_tags: &[Tag], provider: &Query) -> Vec<Item>` (kinds `missing_on_provider`, `provider_unmapped`, `output_endpoint`, `input_endpoint`, `read_only_output`, `unowned_output_tag`; each item has `severity`, `host`, `tag`, `expected`, `actual`), `pub fn health(age: Option<Duration>) -> Health` (under 2 s `ok`, 2 to 5 s `slow`, over 5 s `down`, never `unreachable`). Roles from `metadata.type`, `plain` for a topology node with no sceptre entry. Topology found by `metadata.annotations.topology`. Config lookup `<dir>/<host>/config.xml` then `injects/override/<host>_config.xml`. Optional `<dir>/range.yaml` with per-host control override and `reach:` map.

- [ ] **Step 1: Write failing tests** in `tests/studio_range.rs`: `soap_ingest_nodes_roles_ips` (counts, roles, mgmt and protocol IPs, provider REP `tcp://<ip>:5555`, edges); `rtu1_tags_equal_pull_tags_from_file`; `topology_found_by_annotation_when_names_differ`; `host_without_sceptre_entry_is_plain`; `bad_config_xml_is_an_issue_not_an_error`; `unknown_simulator_is_accepted_as_string`; `host_name_charset_and_2mib_cap`; `diff_one_case_per_drift_kind`; `health_table`; `waterway_full_scada_roles_ingest`.
- [ ] **Step 2: Run** `$IN cargo test --test studio_range`. Expected: FAIL.
- [ ] **Step 3: Implement.** Ingest never panics. Problems go to `issues` (unknown simulator, dangling edge, duplicate IP, bad XML, regex host).
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range"`; commit `feat(studio): sceptre range ingest, diff and health`.

**Done when:** soap, ffarm64 and waterway ingest with the expected nodes, `diff` has one passing test per kind, 0 survivors.

---

### Task 7: Studio wiring: `--range`, routes, CLI check, MCP read tools

**Wave 2. Depends on: 6. Blocks: 8, 12.**

**Files:**
- Create: `src/studio/range_http.rs` (route fns for `GET /api/range`, `POST /api/range`, `POST /api/range/reload`)
- Modify: `src/studio/mod.rs` (`--range <dir>`, `--range-connect`, `AppState.range`), `src/studio/http.rs` (one mount line, guard unchanged), `src/studio/mcp.rs` (read-only `range_get`, `range_sync`, `range_events`), `src/main.rs` (`studio range check --dir <dir>`: prints issues and the sync diff, exit 1 on an error-level difference)
- Test: `tests/studio_range.rs` (extend), `tests/studio_http.rs` pattern for route tests

**Interfaces:**
- Produces: `GET /api/range` (graph, issues, last health; 404 without a range), `POST /api/range` (`{scenario, topology, configs?, reach?}`; 422 with issues on bad YAML), `POST /api/range/reload`. The CLI calls the same function as the route.

- [ ] **Step 1: Write failing tests**: `get_range_404_without_range`; `post_range_ingests_text`; `post_range_422_on_bad_yaml`; `reload_reads_files_again`; `routes_need_the_guard` (token and Origin); `cli_check_exit_code_follows_error_diff`; `mcp_range_tools_are_read_only`.
- [ ] **Step 2: Run** `$IN cargo test --test studio_range`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command plus `--test studio_http`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range studio_http"`; commit `feat(studio): range routes, --range flag and range check command`.

**Done when:** `ferrofire studio --range tests/fixtures/range/soap` serves the graph, `studio range check` exits 0 or 1 as specified, 0 survivors.

---

### Task 8: RangeHub live link and `range` SSE event

**Wave 3. Depends on: 3, 7. Blocks: 9, 10, 14, 17.**

**Files:**
- Create: `src/studio/range_live.rs` (`RangeHub`, poll thread, requester trait, `RangeEvent`, broadcast of 256 slots)
- Modify: `src/studio/mod.rs` (`AppState.range` holds the hub, stop on SIGTERM), `src/studio/range_http.rs` (`POST /api/range/connect`, `.../disconnect`, `GET /api/range/events?since=`), `src/studio/http.rs` (merge the `range` event into the SSE stream next to `run`)
- Test: `tests/studio_range_live.rs`

**Interfaces:**
- Consumes: Task 3 `STATUS` and `LOG=` verbs, `pull::read_chunk`, Task 6 `health`.
- Produces: events `status {host,state,detail}`, `values {values}` (changed tags only, 4 Hz at most), `resync` on lag. Polling runs only while an SSE client is connected. No socket opens before Connect and only to range or `reach` addresses and the node's own ports. Timeout 1 s, 16 in flight. `READ=` polling is the default value source; a datagram receiver is optional and only if Task 1 found multicast works.

- [ ] **Step 1: Write failing tests** with fake requesters: `no_socket_before_connect`; `node_states_follow_replies`; `values_event_only_changed_tags_and_rate_capped`; `lag_gives_resync`; `dead_hosts_do_not_block` (100 hosts, 10 dead, finishes within timeout times `ceil(100/16)`, results arrive step by step); `polling_stops_with_last_sse_client`; `address_outside_range_is_refused`.
- [ ] **Step 2: Run** `$IN cargo test --test studio_range_live`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range_live studio_range"`; commit `feat(studio): range live link with status and values events`.

**Done when:** Connect starts polling a fake range, health and values events flow over SSE, the dead-host bound test passes, 0 survivors.

---

### Task 9: Sync diff route and read-only test ladder

**Wave 4. Depends on: 8. Blocks: 11, 14.**

**Files:**
- Create: `src/studio/range_test.rs` (ladder: `reach`, `query`, `read_all`, `control`; each step stops the next on failure)
- Modify: `src/studio/range_http.rs` (`GET /api/range/sync`, `POST /api/range/{host}/test`, run in `blocking()`), `src/studio/mod.rs` (`mod range_test`)
- Test: `tests/studio_range_live.rs` (extend), `tests/studio_range.rs` (integration)

**Interfaces:**
- Consumes: Task 6 `diff`, Task 8 requester trait.
- Produces: ladder result `[{step, ok, detail}]` per node; `GET /api/range/sync` returns the `diff` items for all nodes. Every route is read-only.

- [ ] **Step 1: Write failing tests**: `ladder_stops_at_first_failure`; `reach_fails_on_closed_port`; `read_all_lists_missing_and_non_numeric`; `control_step_needs_provider_ok`; `sync_route_groups_by_severity`; `unknown_host_is_404_and_no_socket`; `soap_files_diff_against_bennu` (ingest the soap fixture, load the four `rtu-N_config.xml`, diff against a tag list served by `bennu` in process; proves the join on real generated files).
- [ ] **Step 2: Run** `$IN cargo test --test studio_range_live --test studio_range`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range_live studio_range"`; commit `feat(studio): range sync diff and read-only test ladder`.

**Done when:** a seeded drift (a config tag the provider lacks) shows as `missing_on_provider` with severity error, the ladder reports each step, 0 survivors.

---

### Task 10: Write events and the moved rule

**Wave 4. Depends on: 8 (and 3 for the real `LOG=` shape). Blocks: 15.**

**Files:**
- Modify: `src/studio/range_live.rs` (poll `LOG=<last seq>` on each fd, emit `write`, then `moved`), `src/studio/range_http.rs` (`GET /api/range/events?since=` returns the last 500 events)
- Test: `tests/studio_range_live.rs` (extend)

**Interfaces:**
- Produces: `{kind:"write", seq, t_ms, host, by, via, tag, value, state, reason?}` and `{kind:"moved", write_seq, tag, before, after, dt_ms}`. Rule: after a write is `acked`, watch provider values for 10 s. A tag is moved if `|after - before| > max(2% of its range, 3 x recent noise)`. List the top 5 by relative change. Add ponytail comment with the ceiling: correlation, two writers can mislabel.

- [ ] **Step 1: Write failing tests**: `write_event_for_each_ledger_entry_once`; `state_change_updates_the_same_seq`; `moved_threshold_edges` (exactly at, just above, just below the threshold; noise larger than 2%); `top_five_by_relative_change`; `window_ends_after_10s_fake_clock`; `two_writes_overlap_both_listed`; `events_since_returns_at_most_500`.
- [ ] **Step 2: Run** `$IN cargo test --test studio_range_live`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range_live"`; commit `feat(studio): write and moved events for range`.

**Done when:** a fake ledger write followed by a value step gives one `write` and a `moved` list, threshold edges pass, 0 survivors.

---

### Task 11: Arm gate, same-value test, audit, safety tests

**Wave 5. Depends on: 9. Blocks: 16.**

**Files:**
- Create: `src/studio/range_arm.rs` (arm record, fake-clock friendly expiry, scope, audit file)
- Modify: `src/studio/range_http.rs` (`POST /api/range/arm`, `DELETE /api/range/arm`, `POST /api/range/{host}/test/write`, `GET /api/range/audit`), `src/studio/mod.rs` (disarm on SIGINT and SIGTERM)
- Test: `tests/studio_range_safety.rs`

**Interfaces:**
- Consumes: `probe::check_points`, `probe::audit_line` (made `pub(crate)` in Task 6).
- Produces: arm `{minutes<=15, ack:"<range name>"}`; write route returns 403 `not_armed` unless an arm record exists. The only write is READ v0, WRITE tag=v0, READ again, expect v0, after `check_points` against `QUERY`. Every arm, disarm, refusal and write adds a line to `<dir>/range-audit.jsonl`. No nudge write exists.

- [ ] **Step 1: Write failing tests** (first class): `unarmed_is_403`; `arm_needs_range_name_ack`; `arm_over_15_minutes_refused`; `arm_expires_fake_clock`; `disarm_on_sigterm_path`; `scope_outside_arm_is_403`; `ssrf_refused` (unknown host, port not served by the node); `refused_write_never_leaves_the_box` (`check_points` fails, fake requester sees no `WRITE`); `same_value_round_trip_changes_nothing`; `round_trip_mismatch_is_reported`; `audit_line_for_arm_disarm_refusal_write`; `mcp_has_no_write_tool`.
- [ ] **Step 2: Run** `$IN cargo test --test studio_range_safety`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make check`; `make mutate-changed BASE=main TESTS="studio_range_safety studio_range_live"`; commit `feat(studio): range arm gate and same-value write test`.

**Done when:** every safety test passes, the audit file has one line per event, 0 survivors.

---

### Task 12: Web store, api and layout

**Wave 3. Depends on: 7. Blocks: 13.**

**Files:**
- Create: `studio/web/src/rangeStore.ts` (own `useReducer` reducer), `rangeApi.ts`, `rangeLayout.ts` (deterministic columns by role, about 20 lines, no layout library), `rangeStore.test.ts`, `rangeApi.test.ts`, `rangeLayout.test.ts`
- Modify: `studio/web/src/api.ts` (shared fetch helper only if needed), `events.ts` (add `range` to `StudioEvent` and one `case`)

**Interfaces:**
- Produces: types for `Range`, `RNode`, `REdge`, `RangeEvent` that match spec §7 and §8. Reducer actions: status, values, write, moved, resync, loaded. The diagram `State` and `store.ts` stay untouched.

- [ ] **Step 1: Write failing tests**: `rangeLayout`: same input gives same positions, one column per role group, no overlap; `rangeStore`: status, values (merge changed tags), write (insert and update by `seq`), moved (attach to write), resync (clears and refetches); `rangeApi`: URL, token header, 404 gives "no range".
- [ ] **Step 2: Run** `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `make web-check`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make web-check`; commit `feat(web): range store, api and layout`.

**Done when:** vitest passes for all three files and `tsc --noEmit` is clean.

---

### Task 13: Web static Range view

**Wave 4. Depends on: 12. Blocks: 14.**

**Files:**
- Create: `studio/web/src/RangeView.tsx` (second `ReactFlow`, node type `HostNode`), `HostNode.tsx` (host, role pill, IP, health dot with a text label, drift count), `RangePanel.tsx` (Node tab: interfaces, endpoints, point table)
- Modify: `studio/web/src/App.tsx` (header toggle `Range` with `aria-pressed`; in Range mode `.center` shows `RangeView` and the aside shows `RangePanel`; Run, Hardware and Tutor controls hide), `theme.css`
- Test: `studio/web/src/RangeView.test.tsx` (or the repo's component test pattern)

- [ ] **Step 1: Write failing tests**: toggle flips `aria-pressed` and swaps views; no range shows one sentence plus the start command; health dot always has a text label; node click selects and the panel shows endpoints and points; static render of the soap fixture JSON shows every host.
- [ ] **Step 2: Run** `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement.** No new npm package.
- [ ] **Step 4: Run** `make web-check`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make web-check`; commit `feat(web): range view with host nodes and node panel`.

**Done when:** with `ferrofire studio --range tests/fixtures/range/soap` the Range toggle draws the graph and the panel lists endpoints and points, vitest passes.

---

### Task 14: Web live status, Sync and Test tabs

**Wave 5. Depends on: 8, 9, 13. Blocks: 15, 16.**

**Files:**
- Modify: `studio/web/src/RangePanel.tsx` (Sync tab grouped by severity, Test tab with a result table and a run button), `RangeView.tsx` (Connect and Disconnect buttons, health colours from `status` events), `HostNode.tsx` (drift count), `rangeApi.ts`
- Test: `studio/web/src/RangePanel.test.tsx`

- [ ] **Step 1: Write failing tests**: Connect posts and the reducer updates health; "unreachable from Studio" text for never-seen nodes; Sync groups by severity with `tag`, `expected`, `actual`; Test shows each ladder step and stops display at the first failure; point table shows live values.
- [ ] **Step 2: Run** `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `make web-check`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make web-check`; commit `feat(web): range live health, sync and test tabs`.

**Done when:** against a running Studio and fake range the nodes turn green and red, a seeded drift shows in the Sync tab, the Test tab runs the ladder.

---

### Task 15: Web write feed, moved list, impact plot and pulse

**Wave 6. Depends on: 10, 14. Blocks: 18.**

**Files:**
- Create: `studio/web/src/WriteFeed.tsx` (newest first: time, host, origin badge, tag, old to new value, state badge, "moved after: pump.flow 12.0 -> 18.4 (+1.2 s)", `aria-live="polite"`), `ImpactPlot.tsx` (reuse `LivePlots` and the 120 s history of `live.ts`; write markers only if cheap, else show times and file a bead)
- Modify: `HostNode.tsx` (5 s "writing" pulse on the node and the edge to the provider, honours `prefers-reduced-motion`), `RangeView.tsx`, `theme.css`
- Test: `studio/web/src/WriteFeed.test.tsx`

- [ ] **Step 1: Write failing tests**: row order and update by `seq`; state badges for queued, acked, rejected, no_reply; "queued" never shows a green tick and "applied" shows only after a `moved` item; tooltip text "observed change, not proof of cause"; a click focuses the tag; pulse class is absent under reduced motion.
- [ ] **Step 2: Run** `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `make web-check`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make web-check`; commit `feat(web): range write feed, moved list and pulse`.

**Done when:** a write from a fake control port shows a feed row and its moved tags within about 1 s of the value change, vitest passes.

---

### Task 16: Web arm dialog and armed bar

**Wave 6. Depends on: 11, 14. Blocks: 18.**

**Files:**
- Create: `studio/web/src/RangeArmDialog.tsx` (modelled on `HardwareDialog.tsx`: warning, scope, check, type the range name; injectable `check` prop), `RangeArmDialog.test.tsx`
- Modify: `RangePanel.tsx` (Arm tab with the dialog and the audit list), `RangeView.tsx` (red "RANGE WRITES ARMED" bar with countdown and Disarm), `rangeApi.ts`, `theme.css`

- [ ] **Step 1: Write failing tests**: arm button stays off until the typed name matches; `check` prop failure blocks arming; bar shows countdown and Disarm; expiry from the server clears the bar; the same-value test button is disabled when not armed; audit list renders lines.
- [ ] **Step 2: Run** `make web-check`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `make web-check`. Expected: PASS.
- [ ] **Step 5: Gates and commit**: `make web-check`; commit `feat(web): range arm dialog and armed bar`.

**Done when:** a user can arm, run the same-value test on one tag, see the audit lines and disarm, vitest passes.

---

### Task 17: Docker demo

**Wave 4. Depends on: 1, 3, 5, 8. Blocks: 18.**

**Files:**
- Create: `deploy/range-demo/docker-compose.yml`, `README.md`, `demo.sh`, `ip-check.sh`
- Modify: `docs/testing.md` (Studio row, one line)

**Interfaces:**
- Compose: two user-defined networks with static IPs and hostnames from the chosen fixture, so the real `config.xml` endpoints (`tcp://172.16.1.2:5555`) work unchanged. Services: `power-provider` (`ferrofire run --server tcp://0.0.0.0:5555`), `rtu-1` and `rtu-2` (`field-device --file ... --control tcp://0.0.0.0:1340`), `studio` (`--range /range --listen 0.0.0.0:7654 --token dev`, port published). `READ=` polling is the default (multicast may not cross the Docker bridge).

- [ ] **Step 1: Write the check first**: `ip-check.sh` exits 1 if a compose IP or hostname differs from the topology. Run it against a deliberately wrong IP and see it fail, then fix.
- [ ] **Step 2: Compose and `demo.sh`.** The script prints three steps: `docker compose up -d`, open the URL, then `docker exec -it rtu-1 ferrofire top --fd tcp://127.0.0.1:1340 --write`.
- [ ] **Step 3: Run the manual loop on the Mac**: Connect, green nodes, Test on rtu-1, in the TUI select a tag, `w`, a value, `y`, watch the feed row and moved tags in Studio inside about 1 s. Record the result and timings in the bead.
- [ ] **Step 4: Gates and commit**: `deploy/range-demo/ip-check.sh`, `make check`; commit `feat(deploy): docker range demo for studio range`.

**Done when:** the demo loop works on the Mac and `ip-check.sh` passes. No source change, so no mutation run.

---

### Task 18: E2E and a11y

**Wave 7. Depends on: 15, 16, 17. Blocks: 19.**

**Files:**
- Create: `studio/web/e2e/range.spec.ts`
- Modify: `studio/web/e2e/views.mjs` (add the Range view for axe in dark and light and for the gallery)

- [ ] **Step 1: Write the spec** (pattern: `fake_t4.pl`, container `ff-e2e`): a real `ferrofire run` provider with a small model, a real `field-device --control`, a second fd that points nowhere (dead). Steps: ingest the ffarm64 fixture, see the nodes and green and red health, see one seeded drift (a config with a tag the provider lacks), arm and run the same-value test, send `BY=ryan;WRITE=` to the control port with a script that stands in for the TUI, assert the feed row and a moved tag.
- [ ] **Step 2: Run** `make e2e-up` then `make web-e2e`. Expected: PASS, axe clean in dark and light. Then `make gallery` and look at the Range image.
- [ ] **Step 3: Gates and commit**: `make web-check`; `make e2e-down`; commit `test(web): range e2e and a11y`.

**Done when:** `range.spec.ts` and the axe pass run green in `ff-e2e`.

---

### Task 19: Docs and close-out

**Wave 8. Depends on: all.**

**Files:**
- Modify: `docs/studio.md` (Range section, routes, `range` event, security), `docs/studio-guide.md` (walk-through), `docs/field-device-config.md` (check Task 3 text), `docs/tools.md` (`top --fd`, `--write`, probe-map note near line 107), `docs/testing.md`

- [ ] **Step 1: Write the docs** in simple English: 20 words per instruction sentence, condition before command, no contractions, no em-dashes. Name the safety rules from spec §13 and the "queued is not applied" rule.
- [ ] **Step 2: Run** `make docs`. Expected: PASS, no new page, `mkdocs.yml` unchanged.
- [ ] **Step 3: File the follow-up beads** from spec §17 and the risk list, each `bd create ... --deps discovered-from:ferrofire-88e7`: derive points from `infrastructures.yaml`; config push, hash compare and restart; `mm cc` tunnel; real DNP3, IEC-104 and BACnet master polling; fd control port authentication and provider write log; per-tag causal model for moved; regex host names and auto-layout; plot write markers if skipped; ledger hooks beyond `queued` if skipped in Task 2.
- [ ] **Step 4: Full gates**: `make check`, `make web-check`, `make docs`. Close the epic with a reason only if the user approves; otherwise leave it open for review.
- [ ] **Step 5: Commit**: `docs(range): studio range guide and reference`.

**Done when:** docs build, every follow-up has a bead, gates are green, the handoff note lists what changed, what was verified and the two open questions from spec §16 (items 11 and 12).
