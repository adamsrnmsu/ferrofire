# Patches to async-opcua-server 0.19.0

This folder holds `async-opcua-server` 0.19.0 from crates.io. The download had sha256 `8d1738e1141549d976e6f23cf1598e3dc02150c440c390ec7a72da6a2c6e4935`, the same as `Cargo.lock`. The root `Cargo.toml` uses it through `[patch.crates-io]`.

## 1. A monitored item with no filter notifies on a status change

File: `src/subscriptions/monitored_item.rs`, in the `FilterType::None` arm of the filter match.

The crate compared only the value for a monitored item with no filter. OPC UA Part 4 says that no filter means a `DataChangeFilter` with trigger `StatusValue`. When an RTU is lost, the gateway keeps the last value and sets `BadCommunicationError`. So a client that sends no filter did not see the outage.

The patch also compares the status. The test `tests/it_fd/opcua_server.rs` covers it.

## 2. A value held by the sampling interval is sent when no new change comes

Files: `src/subscriptions/subscription.rs` in `notify_data_value`, `release_held_values`, `tick` and `tick_monitored_items`, and `src/subscriptions/monitored_item.rs` (`has_skipped_value`).

The crate holds a change that comes sooner than the sampling interval after the last one. It moves the source timestamp of the held value to the next sample. A publish tick sends the held value only when that time has come. But each tick removed the item from the set of notified items, also when the held value was not due yet. Then only a new change sent the held value. When the held value was the last change, the client kept the old value. FUXA samples at 1000 ms, and the gateway changes a node about once a second. So FUXA showed 14.525 for 51 s while the lock level stood at 15 (bead ferrofire-z9mh.28).

The patch keeps the items that hold a value in their own set, `held_monitored_items`. At each publish tick, `release_held_values` queues every held value whose time has come and marks its item as notified. An item that waits is not in the set of notified items, so the subscription still sends keep-alives (bead ferrofire-z9mh.31). This is also true when the wait has no end, for example with a very long sampling interval.

These tests in `tests/it_fd/opcua_server.rs` cover it: `a_last_change_inside_the_sampling_interval_still_comes` and `a_held_value_does_not_stop_keep_alives`. Two unit tests in `src/subscriptions/subscription.rs` check the exact publish times: `a_held_value_does_not_stop_keep_alives` and `a_new_value_after_a_due_one_is_held_in_its_place`. `make vendored-test` runs the unit tests, and so does CI. `make mutate-changed TESTS="it_fd"` mutates changed lines here against the unit tests of this crate and the named ferrofire integration tests.

## 3. No missing-certificate warning when no endpoint needs one

File: `src/server.rs`, in `Server::new_from_builder`.

The crate warned about a missing application instance certificate at every start. ferrofire serves only `SecurityPolicy` None endpoints, where nothing uses the certificate, so the warning was misleading. The patch warns only when an endpoint has a security policy or a password security policy other than None. The unit test `a_missing_certificate_is_a_warning_only_when_an_endpoint_needs_one` in `src/server.rs` covers it.

These patches are local only. The project does not send patch 1 upstream (user decision, 2026-12-12). Nobody has decided yet whether to send patches 2 and 3 upstream. When you update the crate, apply the patches again, or remove this folder if a release fixes the bugs.
