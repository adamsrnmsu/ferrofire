# Protocols

`ferrofire field-device --file config.xml` is the software RTU. It reads a SCEPTRE `config.xml`, the same file stock `bennu-field-deviced` reads,
takes its values from a provider, runs the device's logic and serves the values over industrial protocols. It adds protocols stock
does not have. To write a config and read a value through it, start with [Field device: config.xml](field-device-config.md).

| Protocol | Role | Notes |
|---|---|---|
| Modbus/TCP, also serial | server, client | The server is byte-equal to stock on the recorded transcripts ([notes](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/conformance/README.md#modbustcp)). The client runs in `bennu` or `fep` mode: [Clients and gateways](field-device-clients.md). |
| DNP3, also serial and UDP (`udp://ip:port`, which stock does not have) | outstation, master | [Clients and gateways](field-device-clients.md) |
| IEC 61850 | MMS server, GOOSE publisher and subscriber | [IEC 61850](field-device-iec61850.md); no stock device to compare with |
| IEC 60870-5-104 | server, client | Probe transcripts equal to stock's in single- and double-point mode ([notes](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/conformance/README.md#iec-60870-5-104)). |
| MQTT with Sparkplug B | client | [MQTT and Sparkplug B](field-device-mqtt.md); tested against Mosquitto, Paho and an Eclipse Tahu host; no stock device to compare with |
| ICCP / TASE.2 | server, conformance blocks 1 and 2 | [ICCP / TASE.2](field-device-iccp.md); tested against two independent peers and two real captures, not against the standard. The TASE.2 object layouts are not yet verified against IEC 60870-6-503 and -802. Parsers: [ICCP parsers](iccp-parsers.md). |
| SCPI | instrument server on raw TCP 5025, HiSLIP 4880 and VXI-11; `ferrofire scpi` client | [SCPI](field-device-scpi.md); PyVISA and lxi-tools as peers; no stock device to compare with |
| OPC UA | server, in `ferrofire opc` or a field device `<opcua-server>` | [OPC UA gateway](opc-gateway.md); security None only; checked against `asyncua` 2.1.0 and the Python gateway it replaces |
| BACnet/IP | server, client, through an external [module](modules.md) | Stock `<bacnet-server>` and `<bacnet-client>` elements unchanged ([notes](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/conformance/README.md#bacnetip)). |

## Protocol limits

What each protocol does not do, in one place. The page in the last column has the detail.

| Protocol | Limits | Detail |
|---|---|---|
| Modbus/TCP server | Function codes 1, 2, 3, 4, 5, 6, 15 and 16 only. A read fails as a whole if any address in it is unmapped. A request for 0 or more than 125 registers is refused. One server per config. | [Field device: config.xml](field-device-config.md) |
| Modbus client | In `bennu` mode it polls nothing, as stock. In `fep` mode it polls every `<scan-rate>`. | [Clients and gateways](field-device-clients.md) |
| DNP3 | `udp://` links exist only in ferrofire, so there is no stock device to compare them with. | [Clients and gateways](field-device-clients.md) |
| IEC 60870-5-104 | TCP only. At most 5 masters. Select-before-operate is not built: `sbo-enabled` true is refused at load. The common address is not checked. | [Clients and gateways](field-device-clients.md) |
| IEC 61850 | The MMS server rests on one young library. GOOSE needs `CAP_NET_RAW` and a layer 2 interface. | [IEC 61850](field-device-iec61850.md#goose-cap_net_raw-and-layer-2) |
| ICCP / TASE.2 | 16 associations at most. A report larger than the partner's negotiated PDU is not sent (members are capped at 256, about 12 KB). Object layouts are not checked against the standard. | [ICCP: limits](field-device-iccp.md#limits-and-failure-behaviour) |
| MQTT / Sparkplug B | Packets above 1 MiB are refused. MQTT 3.1.1 cannot suppress retained delivery, so a retained message over 1 MiB on a command topic keeps the device off the air until the broker's copy is cleared. | [MQTT: connection behaviour](field-device-mqtt.md#connection-behaviour) |
| SCPI | No SRQ. HiSLIP has no overlapped mode, shared locks or TLS; VXI-11 has no locks and no interrupt channel; numbers in hexadecimal, octal or binary are not accepted. | [SCPI: deviations](field-device-scpi.md#deviations-from-a-real-instrument-that-remain) |
| OPC UA | Security policy None and anonymous users only. No history, events, alarms or methods. | [OPC UA gateway](opc-gateway.md) |
| BACnet/IP | Not in the binary. It needs an external module, and the field device fails to load a `<bacnet-server>` that no installed module serves. | [External modules](modules.md) |

The gaps in the tests themselves are in [Testing](testing.md).

## Also

- A protocol can be a separate program in any language, started and fed by the field device over ffmod/1: see [External modules](modules.md).
- The field device runs behind bennu's own physics providers, OpenDSS and HELICS among them, with the same registers as stock ([physics benchmark](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/bench/physics/README.md)).
- A field device can join a HELICS federation: [HELICS](helics.md#field-device).
- `ferrofire field-device --list-protocols` lists the protocols the binary was built with.
- How each protocol is tested, and what is not checked: [Testing](testing.md).
