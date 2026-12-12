# Patches to async-opcua-server 0.19.0

This folder holds `async-opcua-server` 0.19.0 from crates.io. The download had sha256 `8d1738e1141549d976e6f23cf1598e3dc02150c440c390ec7a72da6a2c6e4935`, the same as `Cargo.lock`. The root `Cargo.toml` uses it through `[patch.crates-io]`.

## 1. A monitored item with no filter notifies on a status change

File: `src/subscriptions/monitored_item.rs`, in the `FilterType::None` arm of the filter match.

The crate compared only the value for a monitored item with no filter. OPC UA Part 4 says that no filter means a `DataChangeFilter` with trigger `StatusValue`. When an RTU is lost, the gateway keeps the last value and sets `BadCommunicationError`. So a client that sends no filter did not see the outage.

The patch also compares the status. The test `tests/opcua_server.rs` covers it.

This patch is local only. The project does not send it upstream (user decision, 2026-12-12). When you update the crate, apply the patch again, or remove this folder if a release fixes the bug.
