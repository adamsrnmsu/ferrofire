# OPC UA gateway: implementation plan

Epic ferrofire-z9mh. Spec: [../opc-gateway-spec.md](../opc-gateway-spec.md). The user answered the open questions on 2026-12-11 (spec section 13).

Each task is sized for one agent and one pull request. Each task has a child bead. A task is done when its bead is closed and its gates pass.

Gates for every task that changes code, run from the task worktree:

```
make fmt-check lint dry deny test crap
make mutate-changed BASE=origin/main TESTS="<tests/ names that reach the changed files>"
```

The `mutate-changed` bar is 0 survivors on the added lines. Before you trust the narrowed `TESTS`, break one mutated line by hand and make sure that the tests fail.

Order (each task blocks the next one, except where noted):

| # | Bead | Task | Blocked by | Tests |
|---|---|---|---|---|
| 1 | ferrofire-z9mh.1 | Add `async-opcua =0.19.0`, default feature `proto-opcua`, `deny.toml` exceptions and ignores. Spike: a module that serves one Double node in `ns=2`. Record the size and build time delta in the spec. | spec approval | in-process client reads the node |
| 2 | ferrofire-z9mh.2 | `src/opc/config.rs`: parse and validate `opc_gateway.json` (spec section 4). Copy the two real range files to `tests/fixtures/opc/`. | 1 | unit: every key, default and error |
| 3 | ferrofire-z9mh.3 | `src/opc/translate.rs`: JSON to FD XML with `fep` clients, status tags, tag split, unit 1, scan rate, cycle 100 ms. | 2 | `insta` golden XML, `Config::parse` of the result |
| 4 | ferrofire-z9mh.4 | `<opcua-server>` module: address space, sampler, quality, write path (`Store::write_via`, `via: opcua`), pre-rounding. Decide the write-blip question (spec section 9). | 3 | unit plus in-process client |
| 5 | ferrofire-z9mh.5 | `ferrofire opc` subcommand: `--config`, `--check`, `--strict`, `--control`, signals, logging. | 4 | `tests/cli.rs` |
| 6 | ferrofire-z9mh.6 | `tests/opc_gateway.rs`: port the Python self-test scenarios (Modbus and DNP3) with fake RTUs in process. | 5 | the new file |
| 7 | ferrofire-z9mh.7 | Dropped: security policy None only (spec section 13, decision 2). | | |
| 8 | ferrofire-z9mh.8 | `make opc-e2e`: `asyncua==2.1.0` client container against the binary, security None only (decision 2). It checks that no `Basic256Sha256` endpoint exists. | 6 | e2e script |
| 9 | ferrofire-z9mh.9 | `make opc-parity`: the pinned Python gateway against `ferrofire opc` on the waterway (DNP3) and pump-station (Modbus) files. | 6 | parity report in `docs/` |
| 10 | ferrofire-z9mh.10 | Docs (`protocols.md`, README row), final `crap` and `dry` fixes, mutation to 0 survivors on all added lines. | 8, 9, 12, 13, 14 | all gates |
| 12 | ferrofire-z9mh.12 | `ferrofire opc read`, `ls` and `write` client tools (crate client feature), replace `uaread`, `uals`, `uawrite`. | 5 | `tests/cli.rs` against an in-process server |
| 13 | ferrofire-z9mh.13 | `ferrofire top --opc <url>`: browse `ns=2`, live values and status, writes, as `top --fd`. | 12 | `tests/top_opc.rs` |
| 14 | ferrofire-z9mh.14 | Studio range: a topology node that injects `/etc/sceptre/opc_gateway.json` is role `opc-gateway`. Read the injected file with the task 3 translation (no second JSON reader) for its tags, control endpoint (`range.yaml` or mgmt `:1340`), `opcua` protocol port and `connected` edges to its RTUs. `ferrofire opc --control <endpoint>`. Web: a node style for the role. Demo video: an OPC UA client write (task 12) shows in the Studio write feed with `via: opcua`, and the RTU value moves. | 3, 5, 12 | `tests/studio_range.rs`, `make web-check web-e2e` |
| 11 | ferrofire-z9mh.11 | Range rollout in `phenix-waterway-range` (spec section 12). Run on "the rig". | 10 and user approval | rig run |

Tasks 8, 9 and 12 can run in parallel after task 6.

Rules for the agents:

- Claim the bead with `bd update <id> --claim` and close it with `bd close <id> --reason "..."`.
- File a follow-up bead for any new work: `bd create ... --deps discovered-from:<id>`.
- Task 1 runs `make deny` against the real `deny.toml`. The spec lists the 8 crate exceptions and 3 advisory ignores that it needs. Write the reason for each ignore next to it.
- Task 4 must test what a subscriber sees after a client write (spec section 9).
- Do not change `src/fd/proto/modbus/client.rs` or `src/fd/proto/dnp3/master.rs`. If a change looks necessary, stop and file a bead.
