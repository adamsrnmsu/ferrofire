# OPC UA gateway: parity with the Python gateway

Bead ferrofire-z9mh.9. Spec: [opc-gateway-spec.md](opc-gateway-spec.md). Run date: 2026-12-14, `ferrofire opc` at main b1a01aaa.

## Result

`ferrofire opc` and the pinned Python gateway agree on both real range configs. All checks pass. One small difference exists in the write path (see "Findings").

| | waterway (DNP3, 2 RTUs) | pump-station (Modbus, 2 RTUs) |
|---|---|---|
| Nodes compared | 18 | 46 |
| Samples for each gateway (1 per second) | 60 | 60 |
| Largest value difference between the gateways | 0.0000 | 0.0000 |
| Largest difference to the RTU value | 0.0000 | 0.0350 (below one register count of the 2400-wide range) |
| Quality mismatches | 0 | 0 |
| Writable nodes written | 4 | 13 |
| Largest register difference, Python to ferrofire | 0 | 0 (1 count before ferrofire-ftd8) |
| Lost RTU: nodes Bad after (Python, ferrofire) | 1.0 s, 0.3 s | 0.3 s, 0.9 s |
| Lost RTU: Good again after (Python, ferrofire) | 1.1 s, 0.9 s | 0.8 s, 1.3 s |

The limits are: value within 0.002, equal quality, register within 1 count. The "difference to the RTU value" row is for information only. It is the Modbus rounding of one register count.

## What the test does

Run `make opc-parity RANGE=<phenix-waterway-range checkout>` or `PY_GATEWAY=<opcua_gateway.py>`. The run takes about 2.5 minutes.

1. The Python gateway is not in this repository. The script reads it from commit `7d63f66^` of the range (sha256 `b40f5333b26601f4020d0eb2717af6a03d0c9478660b5362d995aa9023eef992`). It needs `asyncua==2.1.0`, `pymodbus==3.16.2` and `dnp3py==0.6.0`.
2. The two configs are `tests/fixtures/opc/waterway-dnp3.json` and `tests/fixtures/opc/pump-station-modbus.json`. They are byte-for-byte copies of the range files. They run unchanged.
3. `qa/conformance/opc/parity.py rtu` writes the fake RTUs from the config. Each RTU is a ferrofire `field-device`. It serves every point that the config reads or writes. A read point and a write point of one node share one tag, as on the real RTU. The tag values are fixed and are different for each node.
4. Two containers start, one for each gateway. Each has its own copy of the fake RTUs on 10.1.1.101 and 10.1.1.102 (loopback aliases). The DNP3 outstation accepts one master at a time, so the two gateways cannot share one RTU. Two copies with the same fixed values give the same test and let both gateways run at the same time. The script creates no Docker network. A network on 10.1.1.0/24 can clash with other 10.1.x networks on the host. It removes both containers on exit.
5. An `asyncua` client in each container runs the same steps:
   - Browse `ns=2`. Compare the node list, the data type and the write flag. ferrofire also serves one status node `<rtu>.status` for each RTU (ferrofire-z9mh.17). The Python gateway does not have it, so the check expects it on ferrofire only.
   - Wait until every node is Good with the RTU value.
   - Read every node once each second for 60 seconds.
   - Write every writable node. Read the RTU register (Modbus), or the RTU tag over its control port (DNP3). A write must stay right for 1 second. If an RTU value is wrong, the client writes that node again (4 times at most) and counts each resend. Read the nodes again after a poll.
   - Stop `rtu-1`. Nodes of `rtu-1` must turn Bad. Nodes of `rtu-2` must stay Good. Start `rtu-1`. The nodes must turn Good again.
6. The host compares the two result files and prints one PASS or FAIL line for each check.

Run the target twice: both runs passed on both configs.

## Findings

1. Tie rounding (fixed). A write of 700.0 on the range 0 to 1000 is count 45874.5. Python `round()` rounds half to even and writes 45874. ferrofire rounded half away from zero and wrote 45875, for 3 of the 13 pump-station writes. ferrofire now uses `round_ties_even` in `src/fd/proto/opcua/mod.rs` (ferrofire-ftd8), and both gateways write the same register.
2. Python gateway bug: stale poll echo (open, ferrofire-wu4f). In 1 of 3 runs, 3 of 13 Python writes left the RTU at the initial value of the node (counts 51772, 55049 and 44563) instead of 45874. The gateway compares each datachange value with a cache when the notification is delivered, not when the value is set. If a poll read the RTU before the client write and sets the node after it, the delivered stale poll value looks like a client write. The gateway then writes it to the RTU. A local run of the pinned gateway with a poll interval of 0.05 s reproduced it: the wrong RTU values were the initial values of the nodes. ferrofire does not do this, and the check fails if a ferrofire write needs a resend. The harness sends a Python write again and prints a `NOTE python gateway bug` line. The final RTU value must still be within 1 count.
3. Bad status code. Both gateways use `BadCommunicationError` (0x80050000) for a lost RTU.

## Limits of this test

- The RTU values are fixed. A gateway that returns a stale value would pass the read check. The write and read-back step and the RTU loss step do show that values follow the RTU.
- Only `rtu-1` is lost, and only after the writes. A DNP3 read after a connection reset is covered, but a hung RTU (no reset) is not.
- The fake RTUs are ferrofire devices, not the bennu RTUs of the range. A rig run checks that case (bead ferrofire-z9mh.11).
