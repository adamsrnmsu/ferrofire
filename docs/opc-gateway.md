# OPC UA gateway: `ferrofire opc`

Feature `proto-opcua` (default on). `ferrofire opc` polls RTUs over Modbus/TCP or DNP3 and serves each point as an OPC UA node. It replaces the Python `opcua_gateway.py` of the waterway range. It reads the same JSON file.

## Run it

```
ferrofire opc --config /etc/sceptre/opc_gateway.json
```

- `--check` loads the file, prints the field device XML it becomes, and exits. The exit code is 0 when the file loads.
- `--strict` turns every warning (unknown key, rounded DNP3 poll interval) into an error.
- `--control [ENDPOINT]` serves the field device control port. It has no authentication. Bind a non-loopback address on a private network only.

## Configuration

The file is JSON with these keys:

- `opc_endpoint`: the server address. The default is `opc.tcp://0.0.0.0:4840`.
- `poll_interval`: the RTU poll period in seconds. The default is 1.0.
- `scale`: the default is `[0, 1000]`.
- `rtus`: a list. Each RTU has `name`, `host`, `protocol` (Modbus, or `"dnp3"`), `port` and `points`.

Each point has `node`, `read` and an optional `write`. The full schema is in the [specification](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/opc-gateway-spec.md#4-configuration).

## Nodes

- Each node is a `Double` variable under the Objects folder. Its node id is `ns=2;s=<node>`.
- A node with a `write` point accepts writes. A write to any other node returns `BadUserAccessDenied`.
- When an RTU is lost, its nodes keep the last value and show `BadCommunicationError`. Before the first poll, a node shows `BadWaitingForInitialData`.
- Each RTU also has a read-only status node `ns=2;s=<rtu>.status`. It is 1 while the RTU answers the polls and 0 when the RTU is lost or has not answered yet. Its status code is always Good. A client that does not read status codes (FUXA 1.3.1) can show a loss of communication with it. A point must not use the node name `<rtu>.status`.
- The server offers security policy None and anonymous users only. A `security` key other than `["None"]` is a start-up error.

## Client tools

`ferrofire opc ls|read|write [-u opc.tcp://HOST:4840]` is a small OPC UA client. It replaces `uals`, `uaread` and `uawrite`. It exits 1 on an error or a Bad status.

`ferrofire top --opc opc.tcp://HOST:4840/` shows the live nodes in a table, and `--write` sends writes to them. See [Tools](tools.md).

The Studio range view shows the gateway as a host.

## Tests

- `make opc-e2e` drives the gateway with an `asyncua` 2.1.0 client.
- `make opc-parity` compares the gateway with the Python gateway on both range configs. See the [parity report](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/opc-gateway-parity.md).

The gateway is a front-end processor (`fep` mode) plus an OPC UA server. See [Clients and gateways](field-device-clients.md).
