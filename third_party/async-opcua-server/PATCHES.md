# Patches to async-opcua-server 0.19.0

This folder holds `async-opcua-server` 0.19.0 from crates.io. The download had sha256 `8d1738e1141549d976e6f23cf1598e3dc02150c440c390ec7a72da6a2c6e4935`, the same as `Cargo.lock`. The root `Cargo.toml` uses it through `[patch.crates-io]`.

## 1. A monitored item with no filter notifies on a status change

File: `src/subscriptions/monitored_item.rs`, in the `FilterType::None` arm of the filter match.

The crate compared only the value for a monitored item with no filter. OPC UA Part 4 says that no filter means a `DataChangeFilter` with trigger `StatusValue`. When an RTU is lost, the gateway keeps the last value and sets `BadCommunicationError`. So a client that sends no filter did not see the outage.

The patch also compares the status. The test `tests/it_fd/opcua_server.rs` covers it.

## 2. A value held by the sampling interval is sent when no new change comes

Files: `src/subscriptions/subscription.rs` in `tick_monitored_items`, and `src/subscriptions/monitored_item.rs` (`has_skipped_value`).

The crate holds a change that comes sooner than the sampling interval after the last one. It moves the source timestamp of the held value to the next sample. A publish tick sends the held value only when that time has come. But each tick removed the item from the set of notified items, also when the held value was not due yet. Then only a new change sent the held value. When the held value was the last change, the client kept the old value. FUXA samples at 1000 ms, and the gateway changes a node about once a second. So FUXA showed 14.525 for 51 s while the lock level stood at 15 (bead ferrofire-z9mh.28).

The patch keeps the item in the set while it holds a value. While the item waits, the subscription sends no keep-alive. For a normal sampling interval and a steady clock, the wait is one sampling interval at most. The test `a_last_change_inside_the_sampling_interval_still_comes` in `tests/it_fd/opcua_server.rs` covers it.

These patches are local only. The project does not send patch 1 upstream (user decision, 2026-12-12). Nobody has decided yet whether to send patch 2 upstream. When you update the crate, apply the patches again, or remove this folder if a release fixes the bugs.
