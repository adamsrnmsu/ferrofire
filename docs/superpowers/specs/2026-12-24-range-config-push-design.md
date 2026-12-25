# Studio range: config hash compare and push through watch

Date: 2026-12-24. Bead: ferrofire-tf1f. Follows 2026-12-10-studio-range-design.md (risk 8, section 17).

## 1. Goal

1. A running field device tells the hash of the config it runs.
2. The Sync tab compares it with the file of that host: `same`, `different` or `unknown`.
3. An armed person pushes that file to the path that `ferrofire watch` watches, sees the new hash, and can undo once.

## 2. Non-goals

- No new transport and no `mm cc` tunnel. A path that Studio cannot write on its own machine gets no push.
- No verb on the fd control port that takes a config. The port has no authentication.
- No ladder file, firmware or OPC gateway file (hash or push).
- No push from the CLI or MCP. No push of many hosts at once. No editing of a config in Studio.
- No restart button. `watch` restarts the device when the file changes.

## 3. Decisions

| Decision | Reason |
|---|---|
| The hash is SHA-256 of the config file bytes that the device loaded, as `config_sha256` in `STATUS` | `sha2` is in the tree (`src/watch.rs`). An added JSON field; old clients ignore it. |
| A device with no field, no control endpoint or no answer is `unknown` | Old devices and dead hosts must not look `different`. |
| The file is `<range dir>/<config.path>`, read again at each check | An edit shows at once. The held snapshot would say `same` after an edit. Only a posted range, which has no directory, uses the held text. A failed read is `unknown` with the read error, never the held text. |
| The push target comes only from `push:` in `<range dir>/range.yaml`, read at directory load | The request never names a path. A posted range never gets one. |
| Push needs the arm record for the host, the token rule of today and a confirm that names one host | Same gate as the only other write (`src/studio/range_arm.rs`). Every text that says Studio sends one kind of write must name push too: arm dialog, Arm tab, `range_arm.rs` module doc, `docs/studio.md`, `docs/studio-guide.md`. |
| For a host with a push path, a failed `reach` or `control` step does not block Arm | A device that a bad push took down fails those steps, and undo or a fix needs a new arm. The test still runs and the dialog shows the failures. `query` and `read_all` still must pass. Such an arm also allows the same-value test, which keeps its own server checks. Hosts with no push path keep the old rule. |
| The request carries the SHA-256 the person saw | A file that changed after the confirm opened is refused. |
| Validate with `Config::parse_in` and `proto::REGISTRY`, not strict, with the folder of `std::path::absolute(push path)`, symlinks not resolved | The parser and the folder that the device uses (`fd::load`, `watch` `ladder_path`). `watch` starts it without `--strict`. |
| Write a temporary file beside the target, then rename | `watch` never sees half a file. |
| One backup, `<target>.studio-undo`; undo only while the current range names the same target and it still holds the pushed bytes | Undo must not destroy a later edit by someone else. |

## 4. Format and API

`STATUS` reply, one field added:

```
ACK={"name":..,"cycle":..,"provider_ok":..,"queued":..,"tags":..,"uptime_ms":..,"config_sha256":"<64 hex>"}
```

`config_sha256` is `null` for a config that did not come from a file (`ferrofire opc` builds its own).

`range.yaml`, one key added. A relative path is relative to the range directory.

```yaml
push:
  rtu-1: ../live/rtu-1/config.xml
```

`GET /api/range/sync` gains `configs`, one entry for each field device with a config:

```json
{"rtu-1": {"state": "different", "why": null, "file_sha256": "..", "device_sha256": "..",
           "push": {"path": "/abs/config.xml", "why": null}, "undo": false}}
```

Only an `fd-server` or `fd-client` host takes a `push:` entry; another name is dropped with a range issue, as is a `push:` map that does not parse. `push` is null when `range.yaml` names no path. `push.why` is null when the target exists, is a regular file and its folder is writable. Else it says which of these fails. `GET /api/range` gains `push_hosts`, the hosts with a push path, for the arm dialog. The device is asked only
while Studio is connected; before that the state is `unknown`.

| Route | Body | Does |
|---|---|---|
| `POST /api/range/{host}/push` | `{"sha256": "<file_sha256>"}` | back up the target, write the file, reply `{host, sha256}` |
| `POST /api/range/{host}/push/undo` | `{}` | rename the backup over the target, reply `{host, sha256}` |

UI, in the Sync tab of the node:

- A "Running config" card: the state in words and a mark, and the first 12 characters of both hashes.
- `Push config` when the state is not `same` and the path is good. It is disabled with a reason when not armed or not connected.
- The confirm names the host, both paths and both short hashes, and says that the device restarts and its ledger is lost.
- After a push, ask sync each second for 15 s. Show `same` when the new hash arrives, else
  "The device did not report the new hash. Check that watch watches this path."
- No path: "Studio has no push path for this host. Add push: to range.yaml. A guest that Studio cannot write to as a
  file cannot be pushed."
- `Undo last push` while `undo` is true, with the same confirm.
- The confirm, the wait and the timeout text belong to one host. Selecting another host drops them.

How a device gets both `watch` and the control port: the firmware that `watch` runs is a script.

```sh
#!/bin/sh
exec /usr/local/bin/ferrofire "$@" --control tcp://0.0.0.0:1340
```

## 5. Errors

| Case | Answer |
|---|---|
| Not armed, or the host is outside the arm scope | 403 |
| Studio not connected | 409 |
| Unknown host (checked before the arm gate) | 404 |
| No push path, or the target does not exist or is not a regular file | 422. Studio never creates a new target. |
| The file changed (`sha256` differs), or another push of the host runs | 409 |
| The file fails the device check, or is over 2 MiB | 422 with the parser text |
| The target already holds these bytes | 422 "nothing to push" |
| Undo with no push in this Studio run, the range no longer names the target, or the target changed since | 409 |
| The audit line cannot be written | 422, nothing written |
| Backup, write or rename fails | 502, the target is unchanged |

Each push, undo and refusal (the not-connected 409 too) adds a line to `range-audit.jsonl` with the host and, when
`range.yaml` names one, the target path. The line has both hashes once Studio has read both files, so an earlier refusal
has none. The line for a write comes before the write. A second line gives the result.

The compare, backup, temporary file and rename use the target with symlinks resolved. Only validation uses the
unresolved path (section 3). The order is: write the temporary file, forget the undo entry of the host, copy the
backup, rename. The undo entry, the resolved target and the pushed hash, is set only after a good rename. So a failed
second push can never report a good undo that changes nothing.

The new file and the backup keep the mode of the old one, but their owner is the Studio user. The group is kept only
when Studio may set it (best effort). Studio and the device must run as the same user, or the file must be readable by
all, or by a group that both are in. `docs/studio.md` says so. A host with no control endpoint gets no wait for the new
hash: the UI says that Studio cannot see it.

## 6. Tests

- `tests/fd_control.rs` or the unit tests of `control.rs`: `STATUS` carries the SHA-256 of the file that `fd::load` read.
- Studio, with a fake fd: `same`, `different`, `unknown` for a reply with no field, for no answer and before Connect.
  An edit of the file after load changes the state.
- Safety (`tests/studio_range_safety.rs`): push unarmed, out of scope, stale `sha256`, bad config, missing target,
  posted range with `push:`, unknown host (404), not connected (409 with an audit line), unwritable audit. In each case the target bytes are unchanged.
- Push then undo gives the old bytes back. Undo after an outside edit is refused. A symlink target stays a symlink.
  A symlink target with a relative ladder file beside the link is accepted.
- Undo with no device answering works (armed, connected). A deleted range file gives `unknown`.
- One end to end run in Rust: `watch` with a script firmware and a temp config, push, the fd `STATUS` reports the new hash.
- Web: vitest for the card, the confirm, the disabled reasons and the timeout text. A vitest for arming a
  push host that is down, and one for selecting another host while the confirm is open.
- One Playwright step in `e2e/range.spec.ts`. For it, `make e2e-up` runs `e2e-fd` under `watch` with a script
  firmware and `--run-dir` under `/tmp`, on a copy `/tmp/e2e/live/e2e-fd.xml` of the override file with one added
  XML comment. A new `tests/fixtures/range/e2e/range.yaml` names that absolute path under `push:`. The repo is mounted
  in the container, so the push target must not be in it.

## 7. Risks

1. A device built with other features or external modules can refuse a file that Studio accepts. `watch` then
   restarts it with backoff and it is `unknown`. Undo brings the old file back. It needs an arm: section 3 lets a dead device be armed.
2. A rename does not reach a single-file bind mount. Mount the folder that holds the config.
3. The path in `range.yaml` can be a file that no device watches. The 15 s message is the only sign.
4. The hash comes from an unauthenticated port. It is information only. Nothing is written because of it.
5. A restart drops protocol sessions, held values and the write ledger of the device. The confirm says so.
6. A change of only the ladder file does not show: its bytes are not in the hash.
7. Drift and ingest items still use the range as loaded. Reload the range after an edit.
