# Field device: config.xml

A field device is the software RTU or PLC between the provider and the control system. It takes values from the provider, serves them over
a protocol such as Modbus, and passes writes from the control system back. `ferrofire field-device --file config.xml` is that device,
and `config.xml` says which values it takes, which it sends back, and what protocol it serves them on.

The file is the SCEPTRE `config.xml` that stock `bennu-field-deviced` reads. A SCEPTRE range generates it for every RTU; this page
shows how to write one by hand, from a minimal example that was run against a real provider. For the protocols themselves, see
[Protocols](protocols.md).

## A minimal config

This device serves the waterway lock's water level as a Modbus input register and takes the upper valve's command from a Modbus
holding register. Save it as `lock-rtu.xml` ([download](examples/lock-rtu.xml)).

```xml
--8<-- "examples/lock-rtu.xml"
```

What each part does:

| Element | Meaning |
|---|---|
| `<name>` | The device's name. Required. |
| `<cycle-time>` | The scan period in milliseconds, default 1000. Each scan sends pending writes to the provider. |
| `<input>` | A subscription to the provider's updates. `<endpoint>` is where the provider publishes; it must be the exact string given to `ferrofire run --publish`. Each `<analog>` or `<binary>` names a *point* (a provider tag, such as `lock.height`) and gives it an `<id>`. |
| `<output>` | A connection to the provider's request port, for writes. `<endpoint>` is the provider's `--server` address. Its points are the ones the device may write. |
| `<tags>` | Local names for points. An `<external-tag>` gives the point whose `<id>` is `<io>` the name `<name>`; `<type>` must match the point's `analog` or `binary`. An `<internal-tag>` is a value that lives only in the device. |
| `<comms>` | The protocol servers and clients, one child element each. Here one `<modbus-server>`. |

A protocol maps a register address to a *tag*, not to a provider point. In the example the input register at address 0 serves
the tag `height`, which is the point `lock.height`, and the holding register at address 0 is the tag `fill`, which is written to the
point `uppervalve.open`.

## Register scaling

A Modbus register holds 16 bits, but a tag is a number such as 14.0. The device scales linearly over `<min-value>` and
`<max-value>`: the minimum is register value 0 and the maximum is 65535. With a range of 0 to 20 m, a level of 5 m reads as
5 / 20 x 65535 = 16383. A write goes the other way. A value outside the range reads as 0 or 65535.

Give both `<min-value>` and `<max-value>`. If only one is given, or neither, the device uses stock's range of -1000 to 2000, which is
rarely what you want. Coils and discrete inputs are bits and have no range.

## Run it

You need the provider from [Quick start](quickstart.md) running first. In one terminal:

```sh
ferrofire run models/waterway.yaml --server tcp://127.0.0.1:5555 --publish udp://127.0.0.1:40000
```

```text
Info: ferrofire run: models/waterway.yaml dt=0.05s; REP tcp://127.0.0.1:5555; RADIO udp://127.0.0.1:40000 group 9ceaac3fa29ea7c every 0.1s
```

In another, start the device:

```sh
ferrofire field-device --file lock-rtu.xml
```

```text
Info: modbus-server: starting
```

A relative `--file` is looked for in `.`, `..`, `/etc/sceptre/`, `/usr/share` and `/usr/local/share`, in that order. An absolute path
is used as it is.

## Read a register

Any Modbus/TCP client works. [modbus-read.py](examples/modbus-read.py) is a short one that needs only Python 3. It takes the
register type, the address, and the minimum and maximum from the config:

```sh
python3 modbus-read.py input 0 0 20
```

```text
read input register 0: raw 16383, value 5.00
```

The provider says the same:

```sh
ferrofire probe read lock.height
```

```text
lock.height=5
```

Now write the holding register. 65535 is the top of its 0 to 1 range, so this opens the upper valve:

```sh
python3 modbus-read.py holding 0 0 1 65535
sleep 5
ferrofire probe read uppervalve.open,lock.height
python3 modbus-read.py input 0 0 20
```

```text
wrote holding register 0: raw 65535, value 1.00
uppervalve.open=1
lock.height=7.450000000000035
read input register 0: raw 24329, value 7.42
```

A read of an address that no register maps fails with Modbus exception 2 (illegal data address), and so does a read span that
reaches one.

## Cross-check with probe diff

`ferrofire probe diff` reads each register from the device over Modbus, reads the same tag from the provider, and prints any that
differ by more than 1 % of the register's range. Describe the device in a small YAML map ([rtus.yaml](examples/rtus.yaml)):

```yaml
--8<-- "examples/rtus.yaml"
```

```sh
ferrofire probe diff --map rtus.yaml
echo $?
```

```text
0
```

It prints nothing and exits 0 when the two agree. If the map is wrong, or a device or a man in the middle changes the values, each
difference is printed and the exit status is 1. Here the map says the range is 0 to 40 instead of 0 to 20:

```text
t=1796143603.569 rtu=lock-rtu tag=lock.height reg=input-register:0 modbus=19.349660486762797 provider=9.675000000000066 delta=9.67466048676273
ferrofire probe: 1 mismatch(es) between the RTUs and the provider
```

The map keys are described in [Tools](tools.md#probe).

## Add a rule

A `<logic>` element holds lines of the form `tag = expression`, evaluated every scan. This makes the device fill the lock by itself, and
stop at 8 m. Put it after `</tags>`:

```xml
<logic>fill = height &lt; 8</logic>
```

An expression has at most 64 levels of brackets and signs, and at most 4096 names, numbers and signs.

Write `&lt;` for `<` inside XML. With this in place and the provider running, `uppervalve.open` went to 1 at the first scan, and the
lock level rose until it passed 8 m, when the device wrote 0:

```text
uppervalve.open=1 lock.height=5.475000000000007
uppervalve.open=1 lock.height=6.475000000000021
uppervalve.open=1 lock.height=7.475000000000035
uppervalve.open=0 lock.height=8.100000000000044
```

## The control port

Add `--control` to serve a control port next to the protocol servers. The port is off by default. A bare `--control` binds
`tcp://127.0.0.1:1340`. Give an endpoint to bind another address: `--control tcp://0.0.0.0:1340`.

The control port has no password. Anyone who can reach it can write to your tags. Bind a loopback address, or bind another
address only on a private network.

The port speaks the same request and reply format as the `<command-interface>` of a stock client. It takes one tag in each
`WRITE=`, with or without a comma after the value. `ferrofire probe write` works against this port with one `tag=value`.
A second tag in the same `WRITE=` is not written. Send one `probe write` for each tag.
It lists every tag of the device. A `WRITE=` goes into the write queue like a write from Modbus. It reaches the provider in the
next scan cycle. Seven more verbs exist:

- `STATUS` replies `ACK=` and a JSON object: `name`, `cycle` (scan cycles done), `provider_ok`, `queued` (writes that wait for the
  provider), `tags`, `uptime_ms`, `rewind`, `contacts` and `config_sha256`. `config_sha256` is the SHA-256 (64 hex digits) of the bytes of the config
  file that the device read at start. A later edit of the file does not change it. It is `null` for a config that did not come
  from a file, as in `ferrofire opc`. The ladder file is not part of it. `provider_ok` is false when the last request to the
  provider got no reply. A device that has nothing to send does not test the provider.
  `contacts` lists the hosts that connected to a Modbus, DNP3 or IEC 104 server of the device: `from` (address), `via`, `first_ms`,
  `t_ms` (the last time) and `count`. It keeps the last 64, and forgets them when the device restarts.
- `LOG=<seq>` replies `ACK=` and a JSON array of the writes with a number above `seq`. Use `LOG=0` for all of them. The device keeps
  the last 256 writes and forgets them when it restarts.
  A write to a device-local tag that already holds the value is a repeat. Repeats of the same tag, value, `by` and `via` in a
  row share one entry, with the time of the last one. That entry also has `count` (how many) and `first` (the number the
  first one had). Each repeat gives the entry a new `seq`. Repeats fill at most 64 of the 256 places.
- `BY=<name>;` in front of any command sets the label of a write. A write with no label has the label `control`. The label is only a
  name. It does not prove who sent the command.
- `VIA=<client>;` in front of any command sets the `via` of a write. The value `tui` is the only label the port takes. Any other
  text, and no label, gives `control`. Both prefixes can come together, each once, in any order: `VIA=tui;BY=ann;WRITE=sp:80`. The control port has no
  authentication, so `via` is advisory: any peer can send `VIA=tui`.
- `REOPEN=<name>;<key>=<value>;...` moves a Modbus client connection to new settings. See
  [Reopen a connection](#reopen-a-connection).
- `POINTS` replies `ACK=` and a JSON object with the provider tag behind each tag of the device: `{"var_O0": "uppervalve.open"}`. A tag
  that no `<input>` or `<output>` maps is not in it. [`ferrofire break`](tools.md#break-step-and-continue) uses it.
- `REWIND=<plant time>` puts the device back to an earlier moment. See [Go back in plant time](#go-back-in-plant-time).
- `ferrofire top --write` and the field device must be the same version. An older device does not know `VIA=` and `BY=`, and it answers `Unknown command type` to the write.

Each entry of the log has `seq`, `t_ms` (Unix time in milliseconds), `by`, `via`, `tag`, `value`, `state` and `reason`. The `via`
is `tui` or `control` for the control port, `modbus`, `dnp3` or `opcua` for a write from a control system. A Modbus or DNP3 write over
the network has no name, so `by` is the address of its sender. The `state` is one of these:

| State | Meaning |
|---|---|
| `queued` | The device holds the write. It did not send it yet. |
| `acked` | The provider answered `ACK=`. The provider queued the write. The value may not have moved yet. |
| `rejected` | The provider answered `ERR=`, or a newer write for the same tag replaced this one before the device sent it. `reason` says which. A write that the device already sent keeps its own answer. |
| `no_reply` | The provider did not answer. The device sends the write again in the next cycle. |

```sh
ferrofire field-device --file lock-rtu.xml --control
```

### Reopen a connection

`REOPEN=` changes the line settings of one `<modbus-connection>` while the device runs. It closes that connection and connects
again. It is off unless the config turns it on, because the control port has no password. Anyone who can reach the port can
then point the client at another device.

```xml
<field-device>
  <control reopen="true"/>
  <comms>
    <modbus-client>
      <modbus-connection>
        <name>plc</name>
        <endpoint>/dev/ttyUSB0</endpoint>
        ...
```

The request is one line. The connection name comes first, then each setting as `key=value`, separated by `;`:

```
REOPEN=plc;endpoint=/dev/ttyUSB1;baud=19200;parity=even;stop-bits=1;framing=rtu
```

- The keys are `endpoint`, `baud`, `parity`, `stop-bits` and `framing`. No other key is taken, and each comes at most once.
  A key that you leave out keeps its value. `REOPEN=plc` alone closes and opens the connection.
- The values are checked like the config keys of the same names. `framing=rtu` needs a serial endpoint and a `<unit-id>` from
  1 to 247 in the config.
- A new `endpoint` is `tcp://host:port`, or a serial device under `/dev`: `/dev/tty*`, `/dev/cu.*`, `/dev/pts/*` or
  `/dev/serial/*`, with no `.` or `..` in the path. If the path exists, it must be a character device. The config itself takes
  other paths, such as a link in `/tmp`. Such a path can stay, but `REOPEN=` cannot set it.
  The allowed names include consoles and terminals, such as `/dev/tty1` or another session at `/dev/pts/3`. A peer can
  make the device open one and write Modbus requests to it.
- `BY=<name>;` can go in front.

The reply is one of these:

| Reply | Meaning |
|---|---|
| `ACK=Reopened plc: connected` | The new settings are in use and the connection is open. A serial port that opens does not show that a device answers. |
| `ACK=Reopened plc: not connected` | The new settings are in use and the connection did not open. The client tries again as it does for any lost connection. |
| `ERR=<reason>` | Nothing changed. |

In `fep` mode, a connection that was down can wait up to 30 s before its next poll, after either `ACK` reply. Its
`<status-tag>` changes only at that poll.

The device logs one warning line for each `REOPEN=`, refused ones too, with the request and the label. A request over 1024 bytes is
refused and not logged. The new settings last
until the device stops. The config file does not change. Server endpoints and DNP3 and IEC 104 clients cannot be reopened.

### Go back in plant time

[`ferrofire rewind`](tools.md#rewind) puts a plant back a number of seconds. A device that works with that plant must go back too, or it
sends its newer commands again. The verb for that is `REWIND=<plant time in seconds>`. It is off unless the config turns it on:

```xml
<field-device>
  <control rewind="true"/>
```

**The control port has no password.** With this setting, anyone who can reach the port can put the device back, and the device then
does not scan until the plant goes back too, or for 60 s. Bind the port to a private network.

- The provider must run with `--rewind`, and its stream must be an `<input>` of the device. The device reads the plant time from the
  datagrams. It works with one such provider, and not over HELICS or behind a [pull-bridge](pull-bridge.md).
- At its first scan in each plant second the device keeps what it knows, for the last 10 minutes: the value of each tag, the ACKed
  values that the stream did not show yet, the `delay:` timers of `<logic>`, and the variables, timers and counters of `<ladder>`.
  That takes about 16 bytes for each tag and 8 for each ladder value, 610 times: about 1 MB for 100 tags.
- `REWIND=` puts all of that back and drops the writes in the queue. In `LOG=` they end as `rejected`, `dropped by a rewind`.
- Until the plant is back too, the device does not scan and takes no values from the stream. The plant says so with its next publish.
- A command that was on its way to the plant at that moment can be missing there. The device sends it again within about 2 s, when it sees that
  the plant does not have it.
- A ladder program that is reloaded, or a provider that restarts, empties the memory. So does a plant that goes back without the device.

The reply is `ACK=<plant time>`, the time of the scan it landed on, or `ERR=<reason>` when nothing changed. `STATUS` shows the times it can go to
as `"rewind": {"from": 12.0, "to": 611.4, "waits": false}`, or `null` when the setting is off. `waits` is `true` while the
device is back and the plant is not. The device logs one warning line for each `REWIND=`, refused ones too, with the label of
`BY=`.

## On a real range

The example uses unicast addresses on `127.0.0.1` so that it runs anywhere. A range uses the provider's defaults instead:

- `<input>`: `udp://*;239.0.0.1:40000`, the provider's multicast group (see [Default ports and addresses](quickstart.md#default-ports-and-addresses)).
- `<output>`: `tcp://<provider address>:5555`.
- `<modbus-server>`: `tcp://0.0.0.0:502`, which needs permission to bind a port below 1024.

Other protocols are other children of `<comms>`: see [Protocols](protocols.md) for each one's elements. A device can serve more than
one protocol at once, but only one server of each kind.

## A device that loses power

`ferrofire watch` runs the device and can also stop it when the simulated grid no longer feeds it. In this example, `rtu-2` of a
pump station is fed from bus 3 and has a battery for 60 seconds:

```sh
ferrofire watch --firmware /home/sceptre/ferrofire.firmware --file /home/sceptre/config.xml \
  --power 'bus-3.voltage >= 0.9' --battery 60 --listen 'udp://*;239.0.0.1:40000'
```

- `--power` is a tag of the provider, a comparison (`>=`, `<=`, `==`, `!=`, `>` or `<`) and a number, `true` or
  `false`. The device has power while it is true. Quote it, because the shell uses `>` and `<`.
- `--battery` is the time in seconds that the device runs on after the condition fails. The default is 0.
- `--listen` is the endpoint of the provider's datagrams. Use the same text as the `<input>` of the config. The default is
  `udp://*;239.0.0.1:40000`.

The watcher runs a private copy of the firmware. `--run-dir` names the folder for that copy. The default is `/run/ferrofire`.

Without `--power` the watcher works as before. With it, the log of the watcher tells what happened:

```text
watch: power lost (bus-3.voltage=0.31): on battery 60 s
watch: stopped: no power
watch: power back: starting
```

When power is back, the device starts cold: timers, counters, internal tags and the write ledger are empty. A dip that is
shorter than the battery stops nothing, and the log says `watch: power back before the battery was empty`. A firmware or config
that changes while the device has no power is used at the next start. It does not start the device.

The watcher needs word from the provider to change the power state:

- Before the first value of the tag, the device has power.
- When no datagram comes for 5 seconds, the state stays as it is, and the log has one warning. A device that runs is not
  stopped, also when it is on battery. A device that is stopped stays stopped. When the datagrams come back and the condition
  still fails, the time of the silence counts for the battery.
- The same warning comes when the provider does not send the tag. Look for a typing error in the name.

Limits of this first version:

- The battery is full again as soon as power is back. There is no charge time.
- The device gets a normal stop, with up to 5 seconds to end. Its clients see closed connections. The host itself stays up and
  still answers a ping.
- The watcher looks at the power state once in each `--poll-ms` (500 by default).
- A unicast port has one listener, so the watcher and the device cannot share it. Use a multicast group, as on a range, or
  publish the tag to a second port for the watcher with `ferrofire run --publish-tags`.
- The datagrams have no password. Anyone who can send to the group can stop the device.

## A write that nothing uses

A SCADA client can write a tag that the device does nothing with. A tag is in use when at least one of these is true:

- An `<output>` or a HELICS `<command>` lists its point.
- A `<logic>` line reads or assigns it, or a `<ladder>` variable is wired to it.
- A client module (`<modbus-client>`, `<dnp3-client>`, `<iec60870-5-104-client>`, `<bacnet-client>`, `<scpi-client>`) or
  `<iec61850-rtu>` names it. With `<ied-name>`, the RTU names its tags in the `intAddr` of the file's `ExtRef`s.

Serving a tag does not count as use. An IEC 61850 server reports every point that it maps, and publishes it with GOOSE when
`<goose>` is set. MQTT publishes the tags that it maps. A peer can act on a tag that the device calls unused.

For any other tag the device accepts the write as usual. This is what the stock device does. What becomes of the value
depends on the tag:

| Tag | What happens to a write |
|---|---|
| `<internal-tag>` | The value stays in the device. It is a memory point: a later read gives the written value. |
| `<external-tag>` whose point no `<output>` lists, on a device with an `<output>` | The first `<output>` that the provider answers sends it, with `ACK=` or `ERR=`. The other outputs do not. |
| `<external-tag>` whose point no `<output>` lists, on a device with no `<output>` | The write stays in the queue. It is never sent, and a read does not give the written value. |

The device tells you about these tags in two places:

- At start it logs one warning for each row of the table that has writable tags, so two at most. The warning names
  the writable tags of that row. A writable tag is one that a `<comms>` element maps for writes, such as a `<coil>`, a `<binary-output>` or a `<point>` with `<writable>true</writable>`.
  The warning is not an error under `--strict`.
- At the first write to each such tag it logs one line, for example
  ``Warn: first write to `setpoint`: no <output>, <command>, <logic>, <ladder> or client uses it; the write stays in the field device``.
  This also covers a write from the control port and from an external module.

No protocol gets a new error for such a write. Modbus, DNP3, IEC 60870-5-104, BACnet, OPC UA, IEC 61850, ICCP, MQTT, SCPI and
the control port all answer as they do for any other tag. A write to a point that the protocol does not make writable is still
refused, as before.

On a device with no `<output>`, a write to an `<external-tag>` that only `<logic>` or `<ladder>` reads is never sent. They do
not see the written value, and the device gives no warning for it.

The device does not read the `<config>` of an `<external-module>` that has its own point format. So the start warning and the
first-write line can name tags that such a module uses. After a ladder program reload, the list of tags in use stays the one
from the start.

## When it does not start

The device reads the whole file at start, and exits with status 1 on a problem. A file that is not found:

```text
Error: bennu-field-device failed when loading the field device configuration file!
nonexist.xml: not found
```

A mapping for a tag that does not exist is skipped with a warning (for example ``Warn: mapping for unknown tag `nope` skipped``), as stock does. Add
`--strict` and it is an error instead; it also refuses other stock quirks. `ferrofire field-device --list-protocols` lists the
protocol modules in this binary.

If the provider is not running, the device starts anyway and logs `Warn: E: OutputModule: provider not responding` until it is.
