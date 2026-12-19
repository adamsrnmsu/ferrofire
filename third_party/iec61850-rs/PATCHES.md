# ferrofire patches to iec61850-rs 0.4.0

Upstream: https://github.com/hupe1980/iec61850-rs, `MIT OR Apache-2.0` (LICENSE-MIT, LICENSE-APACHE unchanged). This is the crates.io 0.4.0
source tree plus the changes below; the workspace uses it through `[patch.crates-io]`. Drop the directory and the patch section once
upstream releases the fix (bead ww-otj.68).

1. `src/proto/mms/association.rs`, `answer_associate`: the Initiate response negotiated `dataStructureNestingLevel` 5 whatever the client
   proposed. ISO 9506 negotiates down, so it is `min(proposed, 5)` now (and absent when not proposed), and `version` is `min(proposed, 1)`.
   `parameterCBB` is the bitwise AND of the proposal and this server's. (`servicesSupportedCalling` in the request and
   `servicesSupportedCalled` in the response are independent lists in ISO 9506, not negotiated.)
   Test: `the_negotiated_nesting_level_does_not_exceed_the_proposed_one`; the same through ferrofire's whole ICCP server:
   `tests/iccp_net.rs`. (`localDetail` and the outstanding-call limits were already
   negotiated down by 0.4.0.)

2. `src/proto/mms/association.rs`, `deliver_mms`: a Conclude request was answered and the association closed on the spot, so the ACSE release
   (RLRQ) that follows it (igs-iec-tase2) met a closed socket. The server now answers the Conclude, enters `Releasing` with the handshake budget
   as deadline (`on_timeout` closes a peer that never releases) and the RLRQ gets its RLRE through `on_peer_finish` as before. Tests:
   `a_conclude_is_answered_and_the_release_after_it_gets_its_response`, `a_conclude_the_peer_never_follows_with_a_release_times_out`.
   The client side still closes on a Conclude response.

Not patched here, corrected in ferrofire (`src/fd/mms.rs`, `encode`): `Answer::NOT_FOUND` carries DataAccessError 10 in the ServiceError
`access` class, where object-non-existent is 2.

The `fuzz/` crate is its own workspace, so it carries the same `[patch.crates-io]` entry in `fuzz/Cargo.toml`.

Removed from the upstream tree (ferrofire dead-code sweep): `examples/` and `tests/`, except `tests/fixtures/relay.icd`, plus their
`[[example]]` and `[[test]]` entries in `Cargo.toml`. ferrofire builds only the library, so cargo never compiles them. The unit tests in
`src/server/log.rs` read `relay.icd`, so it stays. `Cargo.toml.orig` is the unchanged upstream file. On a rebase onto upstream, remove
these files again.
