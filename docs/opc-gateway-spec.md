# OPC UA gateway: `ferrofire opc`

Bead ferrofire-z9mh. Status: design spec, written before the build. The user must approve it before any code. Plan: [plans/opc-gateway-plan.md](plans/opc-gateway-plan.md).

Evidence labels: "measured" means that we ran it on 2026-12-10 in the `ff-rust:22.04` container (arm64, Rust 1.99.1). "Estimate" means a guess with no run. "UNVERIFIED" means that we did not test it and name the source.

## 1. Purpose

The waterway range runs an OPC UA gateway in Python (`scada/opcua_gateway.py` in `phenix-waterway-range`, 392 lines, `asyncua`, `pymodbus`, `dnp3py`). It replaces Kepware TopServer. It polls the RTUs over Modbus/TCP or DNP3 and serves their values as OPC UA nodes.

The new subcommand `ferrofire opc` does the same job inside the ferrofire binary. The range image then needs one binary and no Python virtual environment. The range swaps the binary and keeps its configuration file.

## 2. Scope

In scope:

- Read the same `/etc/sceptre/opc_gateway.json` that `scada/gen_configs.py` writes.
- Poll Modbus/TCP RTUs and DNP3 RTUs. Serve each point as an OPC UA `Double` node `ns=2;s=<rtu>.<device>.<field>`.
- Forward OPC UA writes to the RTU (Modbus holding register or coil, DNP3 analog output as g41v3).
- Mark a node Bad when its RTU is lost.
- Serve anonymous clients with security policy None only (section 13, decision 2).
- Feature flag `proto-opcua`, on by default.
- Show the gateway as a host in the Studio range view (section 13, decision 7).

Not in scope:

- OPC UA user names, passwords and user certificates.
- Historical access, events, alarms and methods.
- A generic OPC UA server for any ferrofire tag. The server module can serve any field device tag, but this spec only fixes the gateway use.
- OPC DA.
- Binary DNP3 points. The Python gateway has none, so the config schema has none.

## 3. Design in one paragraph

ferrofire already has a field device (FD) runtime. It has a Modbus client and a DNP3 master with a front-end processor mode (`fep`, see [field-device-clients.md](field-device-clients.md)). In `fep` mode a client polls remote devices into tags and writes local tag changes down. So the gateway is a FEP plus an OPC UA server that shows the tags. `ferrofire opc` reads the JSON file, builds an FD configuration in memory (the same XML the FD loads), and runs it with `fd::run`. A new `<opcua-server>` module, in `src/fd/proto/opcua/`, serves the tags. No client code changes. The module also works in a hand-written FD `config.xml`.

```
opc_gateway.json --> translate --> FD config (XML, in memory)
                                    |-- <modbus-client mode=fep>  --> RTU (Modbus/TCP)
                                    |-- <dnp3-client mode=fep>    --> RTU (DNP3)
                                    '-- <opcua-server>  <-- OPC UA clients (FUXA, Telegraf, UaExpert, Ignition)
                       store: one tag per read point, one per write point, one status tag per RTU
```

## 4. Configuration

`ferrofire opc --config FILE` (default `/etc/sceptre/opc_gateway.json`). The schema is the Python schema. The defaults below come from the `.get()` calls in the Python code, not from its docstring.

Top level:

| Key | Default | Meaning |
|---|---|---|
| `opc_endpoint` | `opc.tcp://0.0.0.0:4840` | Listen address. Only host and port are used. A host name is resolved to an IPv4 address at load. A name that does not resolve is a load error that names the endpoint. |
| `poll_interval` | 1.0 | Seconds between polls of each RTU. |
| `scale` | `[0, 1000]` | `[lo, hi]` engineering range of a 16-bit Modbus register. |
| `rtus` | required | List of RTUs. |

Each RTU:

| Key | Default | Meaning |
|---|---|---|
| `name` | required | RTU name, first part of a node name. |
| `host` | required | RTU address: an IP or a hostname. A hostname is resolved at each connect, so a name that resolves later works. A name that does not resolve is a connect failure that retries. |
| `protocol` | Modbus | `"dnp3"` selects DNP3. Any other value is an error (Python treats any other value as Modbus). |
| `port` | 502 (Modbus), 20000 (DNP3) | TCP port. |
| `unit` | 1 | Modbus unit id. Modbus only. |
| `scale` | top-level `scale` | `[lo, hi]` for this RTU. Modbus only. Example: power-transmission `[-600, 1800]`. |
| `master` | 1 | DNP3 master link address. |
| `outstation` | 10 | DNP3 outstation link address. |
| `points` | required | List of points. |

Each point:

| Key | Meaning |
|---|---|
| `node` | Node name. The OPC UA node id is `ns=2;s=<node>`. Must be unique. |
| `read.type` | Modbus: `input-register`, `holding-register`, `discrete-input`, `coil`. DNP3: `analog-input`. |
| `read.address` | Register address (Modbus) or point index (DNP3). |
| `write` | `null` (node is read-only) or an object. |
| `write.type` | Modbus: `holding-register` or `coil`. DNP3: `analog-output`. |
| `write.address` | Same meaning as `read.address`. |

Differences from Python, all stricter or additive:

- A wrong `type` for the protocol is a start-up error that names the key. Python accepts any write type that is not `coil` as a holding register.
- New optional keys, ignored by the Python gateway: `namespace_uri` (default `urn:waterway:opc`) and `security`, which accepts only `["None"]`. See section 8.
- Unknown keys are a WARN. They are an error under `--strict`.
- `ferrofire opc --check` parses the file, prints the generated FD XML and exits.
- Usage (task 5): `ferrofire opc [--config FILE] [--check] [--strict] [--control [ENDPOINT]]`. `--check` prints the FD XML on stdout and the warnings on stderr, and exits 0 when the FD loads, else 1. `--strict` makes every warning an error, exit 1. `--control` serves the FD control port, as `ferrofire field-device --control`. A server that cannot bind (the port is taken) stops the gateway with exit 1, so that `Restart=always` restarts it. SIGINT and SIGTERM stop the gateway with exit 0. The log goes to stderr, and `ferrofire log --name opc` controls it.
- Client tools (task 12): `ferrofire opc ls|read|write [-u|--url opc.tcp://HOST:4840]` (default `opc.tcp://127.0.0.1:4840`). They connect anonymously with security None, as the application `ferrofire-opc` (the `by` of a ledger entry), and give up after 5 s without an answer. `ls` prints `node id`, `value` and `status`, tab separated, for each variable of `ns=2` under Objects, sorted by node id. `read NODE...` prints the same for the nodes given. A bare name is `ns=2;s=NAME`. A name with `=` is a full node id. `write NODE VALUE` writes a `Double` and prints the status code. The exit code is 1 for an error, or a Bad status in the output (a write that the server refuses, or a node with no good value), else 0.

## 5. Node model

- Every node is a `Double` variable directly under the Objects folder. The node id is `ns=2;s=<node>`. The browse name and display name are the node string. This is the layout of the Python gateway, and FUXA and Telegraf use the node ids directly.
- The namespace `urn:waterway:opc` must be index 2. The server registers it after the standard namespaces. The e2e test (plan task 8) reads the namespace array and fails if the index is not 2. The probe in section 10 measured index 2.
- A node is writable (`CurrentWrite`) only if it has a `write` point.
- Binary points (`discrete-input`, `coil`) read as `1.0` and `0.0`. A write of any non-zero value to a coil is `true`.
- Values are rounded to 3 decimal places, as in Python.
- Each RTU has a status node `ns=2;s=<rtu>.status` (bead ferrofire-z9mh.17). The Python gateway does not have it. The node shows the status tag of the RTU as `1.0` (answered) or `0.0` (lost, or no answer yet). Its status code is always Good, so that a client that ignores status codes still sees the loss. The node is read-only. The translator adds it after the point nodes. A point with the node name `<rtu>.status` is a configuration error.

The FD element (task 4), which `translate` writes after the clients, because the clients declare the tags:

```xml
<opcua-server>
  <endpoint>tcp://0.0.0.0:4840</endpoint>              <!-- default; tcp://ip:port only -->
  <namespace-uri>urn:waterway:opc</namespace-uri>       <!-- default; must not be urn:ferrofire:opc, the server URI -->
  <node>
    <name>pump1.speed</name>                            <!-- optional: the node id is ns=2;s=<name>; the default is the tag -->
    <tag>pump1.speed</tag>                              <!-- the read tag -->
    <write-tag>pump1.speed/write</write-tag>            <!-- optional: no write tag, a read-only node -->
    <max-value>1000</max-value><min-value>0</min-value> <!-- optional, both or none: pre-round writes to this register range -->
    <status-tag>pump1/status</status-tag>               <!-- optional binary tag: the quality of the node -->
  </node>
</opcua-server>
```

An unknown tag is a warning and the node (or its write tag or status tag) is left out. Under `--strict` it is an error.

## 6. Poll, write and quality behavior

Poll:

- Modbus: the `fep` client polls each RTU every `poll_interval`. It merges contiguous addresses into one request (up to 125 registers). If an RTU refuses a merged read with exception 2, the client reads address by address from the next poll. Python fails the whole poll in that case. This is a deliberate improvement.
- A register value is `lo + raw / 65535 * (hi - lo)` with the RTU scale. This is the Python formula and the `fep` client formula.
- DNP3: the `fep` client runs the all-classes scan (classes 1, 2, 3, 0) at the `<scan-rate>` of the connection. Python runs a class 0 integrity poll. The values are the same for the ferrofire outstation. `<scan-rate>` is whole seconds in the DNP3 master, so `poll_interval` is rounded up to a whole second. A fractional value is a WARN. DNP3 values are engineering units and are not scaled.
- One task per RTU. A slow RTU does not stall another.
- The FD config sets `<unit-id>` from `unit` (default 1). ferrofire alone defaults to 0, so the translator always writes it.
- The FD `<cycle-time>` is 100 ms. A write waits for the end of the current cycle, then goes down on the next, so a write reaches the RTU within about 200 ms. The Python gateway forwards at once. Section 13, decision 5 accepts this.

Write:

- A client write to a writable node goes to the tag of the write point. The `fep` client sends it: FC6 (holding register), FC5 (coil) or a DNP3 direct operate with g41v3 (float32, the only variation the ferrofire outstation applies). The echo rule in `fep` mode stops a polled value from going back to the RTU.
- Before the value goes to the tag, the gateway rounds it to the nearest 16-bit count of the RTU scale. The `fep` client truncates, and Python rounds. A tie (for example 700.0 on 0..1000, which is count 45874.5) goes to the even count, as Python `round()` does (45874). With the pre-rounding, both give the same register.
- A read point and a write point that name the same type and address share one tag. Two different addresses are two tags. The node value always shows the read point, as in Python.
- The OPC UA write call returns Good when the tag accepted the value. It does not wait for the RTU. If the RTU write fails, the next poll shows the real state, as in Python. The node value comes from the read tag only. When the read point and the write point have two tags, a client cannot read back an unconfirmed value. When they share one tag, the node shows the written value after the next FD cycle, before the RTU confirms it (section 9).
- A write to a read-only node returns `BadUserAccessDenied` (measured).
- If a FUXA 1.3.1 project sets the tag `type` to `number`, FUXA cannot write a node before the gateway sends the first value of that node (measured on 2026-12-16, bead ferrofire-z9mh.18). FUXA takes the data type of the write from the last value that it read. A node with status `BadWaitingForInitialData` has no value, so FUXA sends a write with no value, and the gateway answers `BadTypeMismatch`. The FUXA write callback does not read the status codes, so the operator sees no error. This also occurs after a restart of the gateway while FUXA runs. A write to a node with status `BadCommunicationError` works, because that node keeps its last value.
- If a FUXA project sets the tag `type` to `Double`, FUXA sends the write as a `Double` and the gateway answers Good. A tag `type` of `number` gives no data type to FUXA. The gateway does not change. A client that sends no value has no value to write.

Quality:

- Each RTU has a status tag. It is true while the session is up and the last poll was answered.
- If the status tag is false, every node of that RTU keeps its last value and has status `BadCommunicationError`. This is the Python behavior, and it is what the probe served (measured).
- Before the first poll, a node has no value (a null variant) and status `BadWaitingForInitialData`. Python serves 0.0 as Good there. This is the one deliberate change in quality: the user asked for bad quality, not a stale 0. Section 13, decision 3 keeps this. The module knows the first poll by the status tag: until the tag was true once, a false tag means no data yet. After that, a false tag means that the RTU is lost. An RTU that never answers keeps `BadWaitingForInitialData`.
- The module copies tag values to the address space every 100 ms and only when value or status changed. This is the rate limit for a subscription. The publishing interval of a client can be slower, never faster.
- Status goes back to Good at the first answered poll.
- The status node of the RTU (section 5) is 0 with status Good while the point nodes show `BadWaitingForInitialData` or `BadCommunicationError`. It is 1 when they are Good.

## 7. Reuse of ferrofire code

Every item below was read in the source. "As is" means that no change to the file is needed.

| Need | Code | Verdict |
|---|---|---|
| Modbus polling, contiguous runs, scale, writes | `src/fd/proto/modbus/client.rs` (`plan_reads`, `polled`, `key`, `wire`, `Session`) | As is, through generated XML. `Client::parse` takes an XML node, so the translator builds XML text and `Config::parse` reads it. |
| DNP3 poll and g41v3 float write | `src/fd/proto/dnp3/master.rs` (`ao_f32`, FEP session) | As is. Scan rate is whole seconds. |
| Echo rule, status tag, redial with backoff | `src/fd/proto/client.rs` (`Echo`, `Out`, `set_status`, `Redial`) | As is. |
| Tag store, cycle that applies queued writes | `src/fd/store.rs`, `fd::run` | As is. `Store::write` only queues. The FD cycle applies it. |
| Config loading | `fd::Config::parse` | As is. |
| OPC UA server | none | New: `src/fd/proto/opcua/`. |
| JSON schema and translator | none | New: `src/opc/`. |

Known differences that the tests must cover:

- Unit id: 0 in ferrofire, 1 in the gateway. Translator writes it.
- Rounding: truncation in ferrofire, rounding in Python. Pre-rounding in the OPC layer, half to even as in Python (section 6).
- DNP3 output status: the `fep` master feeds output tags from a g40 status read, and the gateway reads the analog input. The node shows the read tag, so the gateway is not affected.
- Partial poll: Python marks the whole RTU Bad if one point is missing. The `fep` client is tolerant (exception 2 split). Outage tests still give the same result.

## 8. Security

Clients on the range today (measured, from the range repo): Telegraf `security_policy = "None"`, `security_mode = "None"`, `auth_method = "Anonymous"`, FUXA (node-opcua) and the `uaread` tools. All use None. We found no Ignition connection to the gateway in the range repo.

What other clients need (UNVERIFIED on the range, from vendor documentation and forum threads):

- Ignition: the OPC UA client can use None. A secured policy needs the gateway certificate to move from the Ignition quarantine list to the trusted list (Gateway, Security, Certificates, Client tab). Forum reports show that a self-signed certificate with a short chain can still fail. See [Ignition OPC UA security](https://docs.inductiveautomation.com/docs/8.1/ignition-modules/opc-ua/opc-ua-security).
- UaExpert: connects with None. For `Basic256Sha256` it shows a certificate dialog to trust the server certificate. Not tested by us.

What we tested: the crate served None and `Basic256Sha256` with `SignAndEncrypt` to an `asyncua` 2.2.0 client (latest from pip on 2026-12-10, the range pins 2.1.0). Browse, subscribe, write and read-only denial worked on both (section 10). The gateway does not use the secure mode, because of decision 2 in section 13.

Decision (section 13, decision 2):

- The server offers one endpoint: security None, anonymous. This is parity with Python.
- The `security` key accepts only `["None"]`. Any other value is a start-up error.
- The server makes no certificate and no private key, and has no `pki_dir` or `trust_client_certs` key.
- Measured in task 4: the crate always creates a PKI directory, also with None only. The module sets it to `$TMPDIR/ferrofire-opcua-pki` (`/tmp/ferrofire-opcua-pki`), so that the crate does not write `./pki` in the working directory. The directory holds no key. The crate logs its missing certificate as errors on each connection, so the log turns off the targets `opcua_crypto`, `opcua_core::comms::secure_channel` and `opcua_client`.
- A range that needs a secured endpoint must reverse decision 2 first.

## 9. Crate choice

Measured results for `async-opcua` 0.19.0 (the lead was 0.18. The latest release on crates.io is 0.19.0, so we use it):

| Item | Result |
|---|---|
| Crates | `async-opcua` with features `server` and `client` (`async-opcua-server`, `-core`, `-crypto`, `-types`, `-nodes`, `-macros`, `-core-namespace`) |
| Licence | MPL-2.0 on all 8 crates |
| Cryptography | RustCrypto (`rsa`, `aes`, `sha1`, `sha2`, `hmac`, `x509-cert`). No `openssl`. No crate feature removes `async-opcua-crypto`, so the code is always compiled in and the three advisory ignores stay, even with SecurityPolicy None only. |
| MSRV | No `rust-version` in the manifests. README policy: latest stable only. Builds on 1.99.1 (the ferrofire toolchain). |
| Dependency count | `cargo tree` of ferrofire: 214 crates before, 298 after (+84). The probe project alone has 206. |
| `cargo deny` (ferrofire `deny.toml`) | Fails as is. Passes (advisories, bans, licenses, sources all ok) with 9 MPL-2.0 exceptions (one per crate, as for `serialport`: the 8 server crates and `async-opcua-client`) and 3 advisory ignores, below. |
| Build and size in ferrofire | Task 1 spike, `make linux` (release, 4 jobs, `strip = true`, opt-level 2, aarch64). Without `proto-opcua`: 18,684,552 bytes, 71 s cold. With it (now the default): 19,843,664 bytes, 87 s on top of that build. Delta: +1.16 MB (+6.2%) and +16 s. The spike is one server, one node and no client, so the linker drops most of the crate. The earlier figure (+15.5 MB, +82%) was for a larger probe server, so the cause is not known. Measure again when tasks 3 to 5 land. Task 12 (the `client` feature, `ferrofire opc read\|ls\|write`), `make linux`, 4 jobs, same container: 34,774,528 bytes at task 5 (server only), 36,717,136 bytes with the client. Delta: +1,942,608 bytes (+5.6%). The base is larger than the spike figure because the binary now holds all of tasks 1 to 5 and the other modules of the branch |
| Probe project | clean release build 35 s at 4 jobs, 16.5 MB stripped (opt-level 2) |

New advisories, all from the crate's dependency tree (none are in `Cargo.lock` today):

- RUSTSEC-2026-0543: `chrono` unmaintained. Used for OPC UA date types.
- RUSTSEC-2023-0071: `rsa` 0.9.10 timing side channel, no fix in 0.9. Section 8.
- RUSTSEC-2024-0449: `unsafe-libyaml` unmaintained, through `serde_yaml` in `async-opcua-core` (server config files). We do not load YAML.

Feature `base-server` (no core namespace) did not compile with the probe code. We did not investigate it. Many clients, including Ignition, browse the standard namespace, so we keep the full `server` feature.

Pin: use `=0.19.0`, as for `iec61850-rs`. The crate is pre-1.0 and its minors change the API.

Works with the pieces we need (measured in the probe): `simple_node_manager`, `set_values` with a `DataValue` that carries a status code, a `Double` node in `ns=2`, a writable flag, a read-only write refused.

Write path (task 4, measured): the module uses its own node manager (`InMemoryNodeManagerImpl`), not `SimpleNodeManager`. The reason is the ledger: the `SimpleNodeManager` write callback gets no request context, so it cannot tell which client wrote. The `write` method of the node manager gets the session. It checks the write with the crate (`validate_node_write`: a read-only node gives `BadUserAccessDenied`, a value that is not a `Double` gives `BadTypeMismatch`), refuses NaN and infinity with `BadOutOfRange`, pre-rounds the value and calls `Store::write_via` with `via: opcua`. The `by` of the ledger entry is the application name of the client as a control port label (letters, digits and `._-`, at most 32), or `opcua` when the client sends none. The method takes one short store lock for each node and does not wait.

Write blip (task 4, measured in `tests/it_fd/opcua_server.rs`): none. The `write` method never sets a node value and never notifies subscribers, so a subscriber sees only what the sampler copies from the read tag. The test subscribes to a node with a write tag of its own, writes 500, and sees no notification in 500 ms. A later change of the read tag arrives. The crate source shows that `SimpleNodeManager` does not blip either. With a callback, it notifies the node value, which did not change, and the data change filter drops the notification. When the read and write points share one tag, the FD cycle puts the written value into that tag, so the node shows it before the RTU confirms it. The value is the pre-rounded one, so it is the value that the next poll reads back when the RTU accepts the write. This is expected and is not a blip.

Status-only changes (task 4, measured in `tests/it_fd/opcua_server.rs`): an outage changes the status of a node, not its value. A subscriber with a `DataChangeFilter` of trigger `StatusValue` gets the change. Stock async-opcua 0.19 compares only the value for an item with no filter (`FilterType::None` in `subscriptions/monitored_item.rs`). OPC UA Part 4 says that no filter means `StatusValue`. ferrofire uses a patched copy of the crate in `third_party/async-opcua-server` that also compares the status (see its `PATCHES.md`). So a subscriber with no filter also gets the outage. The patch is local only (user decision, 2026-12-12).

A held last change (bead ferrofire-z9mh.28, measured in `tests/it_fd/opcua_server.rs`): the crate holds a change that comes sooner than the sampling interval of the item after the last change. Stock async-opcua 0.19 then sent it only with the next change. FUXA samples at 1000 ms, so it kept an old lock level while the level stood still. The second patch in `PATCHES.md` sends the held value at the first publish one sampling interval after the last value sent.

Alternatives (estimates, not measured):

- A hand-rolled OPC UA binary server, SecurityPolicy None only. Needs: Hello and Acknowledge, OpenSecureChannel, CreateSession, ActivateSession, GetEndpoints, Browse, BrowseNext, Read, Write, CreateSubscription, CreateMonitoredItems, Publish, and the standard namespace nodes that clients read (ServerStatus, NamespaceArray). About 3,000 lines and two to four weeks including interop fixes against `asyncua`, node-opcua, UaExpert and Ignition. No new dependency and no MPL. No encryption, so Ignition secured mode never works. We reject it: the crate costs 84 crates but saves weeks and is tested against real clients.
- `open62541` through FFI. A C library (MPL-2.0) with a CMake build. It adds a C toolchain to the arm64 and amd64 builds and breaks the "no vendored C libraries" rule of the field device spec. About one week for bindings. We reject it.

Feature flag: `proto-opcua = ["dep:async-opcua", "dep:async-trait"]`, with the crate's `server` and `client` features. It is a default feature (section 13, decision 1). The quality gates `crap` and `mutate` build default features only, so an opt-in feature would leave the code outside both gates.

## 10. Probe results (measured)

The throwaway project was at `/private/tmp/claude-501/s/292028650345/scratchpad/opcprobe` (not in the repo). It served two `Double` nodes in `ns=2` and one writable node. A Python `asyncua` client in a second container did this on endpoint None and on `Basic256Sha256` `SignAndEncrypt`:

- `get_endpoints` listed both policies.
- Browse of Objects returned the two nodes with `NamespaceIndex=2` and string identifiers.
- A subscription received `Good` and `BadCommunicationError` values as the server set them.
- A write to the writable node worked and read back.
- A write to the read-only node returned `BadUserAccessDenied`.

## 11. Tests

- Unit: JSON parser (every key, every default, every error), translator (golden XML with `insta`), address space builder, quality mapping, pre-rounding.
- Integration (`tests/it_fd/opc_gateway.rs`): the self-test scenarios of the Python gateway, with the ferrofire Modbus server and DNP3 outstation as fake RTUs in the same process. Scenarios: read-through (250 and 500 over `[0, 1000]`), write-through (1000.0 gives register 65535), no echo (a register that a test wrote stays), outage gives Bad, recovery gives Good, `runs` contiguity (`[30000, 30001, 30002, 30005, 30006]` gives two reads), DNP3 unscaled values, DNP3 g41v3 bytes (qualifier `0x28`, count `1` and index as 2-byte little-endian values, then f32 LE and status `0`; this is the stock form that `master.rs` sends, where the Python gateway used 1-byte count and index), namespace index 2.
- Client in tests: `async-opcua` with feature `client`, as a dev-dependency only.
- e2e (`make opc-e2e`): `python:3.12-slim` with `asyncua==2.1.0` (the range pin) as client against `ferrofire opc` in a container. Security None only. Checks that `GetEndpoints` lists no `Basic256Sha256`, then the section 10 list for None: connect, namespace index 2, browse (the points and one status node for each RTU), subscribe, write that reaches the RTU, read-only denial, Bad quality when the RTU stops, and a status node of 0 with status Good when the RTU stops.
- Parity (`make opc-parity`): the pinned Python gateway and `ferrofire opc` on the same fake RTUs, using the real range files `topologies/waterway-arm64/injects/opc_gateway.json` (DNP3) and `topologies/pump-station-arm64/injects/opc_gateway.json` (Modbus, per-RTU scale). Compare every node for 60 seconds. Values must agree within 0.002 and quality must match, except the section 6 initial state. Then write each writable node in both and compare registers: they must be equal.
- Gates: `make fmt-check lint dry deny test crap`, then `make mutate-changed BASE=origin/main TESTS="..."` with 0 survivors.
- Not tested by us: Ignition and UaExpert (no licence or GUI in the loop). A manual checklist goes into the rollout task.

## 12. Rollout in the range (repo `phenix-waterway-range`)

Today:

- `images/scripts/opc.sh` builds a venv with `asyncua`, `pymodbus`, `dnp3py` and writes `opcua-gateway.service`.
- The overlay `images/overlays/opc-arm64/opt/opcua-gateway/opcua_gateway.py` holds a copy of the script. `scada/gen_configs.py --self-test` fails if the copy is stale (`OVERLAY_GW`).
- `topologies/pump-station-arm64/gen.py` injects a newer `opcua_gateway.py` over the image copy, together with `opc_gateway.json`.
- `uaread`, `uals` and `uawrite` come from the venv.

After:

1. The overlay `images/overlays/opc-arm64` carries `/usr/local/bin/ferrofire` (the `ferrofire` overlay already does this for the RTUs).
2. `opc.sh` drops the venv and the `pip install`. The unit runs `ExecStart=/usr/local/bin/ferrofire opc --config /etc/sceptre/opc_gateway.json` with `Restart=always`, `RestartSec=3`.
3. `gen_configs.py` loses the `OVERLAY_GW` check. The two `opcua_gateway.py` files and the pump-station inject are deleted.
4. The tools `uaread`, `uals`, `uawrite` are replaced by `ferrofire opc read|ls|write`.
5. Verify on "the rig": FUXA shows live values, Telegraf writes to InfluxDB, a gate command from FUXA reaches the RTU.

Rollback: put the old overlay and `opc.sh` back. The JSON file is the same.

## 13. Decisions (user, 2026-12-11)

1. `proto-opcua` is a default feature, so every normal ferrofire build has `ferrofire opc`. The code stays inside the `crap` and `mutate` gates.
2. Security policy None only. Task 7 is dropped. The server offers no `Basic256Sha256` endpoint.
3. Before the first poll, a node has no value and status `BadWaitingForInitialData`.
4. `ferrofire opc read`, `ferrofire opc ls` and `ferrofire opc write` replace `uaread`, `uals` and `uawrite` (task 12). They use the client feature of the crate.
5. A write latency of up to 200 ms is accepted. The cause is the 100 ms FD cycle: a write waits for the end of the current cycle, then goes down on the next. A shorter `<cycle-time>` for the gateway, or a store write that wakes the cycle, can lower it later.
6. New: `ferrofire top --opc opc.tcp://<host>:<port>` shows the nodes of an OPC UA server, with value, status and writes, as `ferrofire top --fd` does for a field device (task 13).
7. New: the Studio range view shows the gateway as a host (task 14). A topology node that injects `/etc/sceptre/opc_gateway.json` is a gateway. Studio reads that file with the task 3 translation, shows its tags and syncs it over its control port (`ferrofire opc --control`). An OPC UA client write has a ledger entry with `via: opcua`, so it shows in the Studio write feed.
