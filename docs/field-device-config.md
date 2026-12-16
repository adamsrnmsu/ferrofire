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
next scan cycle. Four more verbs exist:

- `STATUS` replies `ACK=` and a JSON object: `name`, `cycle` (scan cycles done), `provider_ok`, `queued` (writes that wait for
  the provider), `tags` and `uptime_ms`. `provider_ok` is false when the last request to the provider got no reply. A device that
  has nothing to send does not test the provider.
- `LOG=<seq>` replies `ACK=` and a JSON array of the writes with a number above `seq`. Use `LOG=0` for all of them. The device keeps
  the last 256 writes and forgets them when it restarts. A write to a device-local tag that already holds the value adds no entry.
- `BY=<name>;` in front of any command sets the label of a write. A write with no label has the label `control`. The label is only a
  name. It does not prove who sent the command.
- `VIA=<client>;` in front of any command sets the `via` of a write. The value `tui` is the only label the port takes. Any other
  text, and no label, gives `control`. Both prefixes can come together, each once, in any order: `VIA=tui;BY=ann;WRITE=sp:80`. The control port has no
  authentication, so `via` is advisory: any peer can send `VIA=tui`.
- `ferrofire top --write` and the field device must be the same version. An older device does not know `VIA=` and `BY=`, and it answers `Unknown command type` to the write.

Each entry of the log has `seq`, `t_ms` (Unix time in milliseconds), `by`, `via`, `tag`, `value`, `state` and `reason`. The `via`
is `tui` or `control` for the control port, `modbus` or `dnp3` for a write from a control system. The `state` is one of these:

| State | Meaning |
|---|---|
| `queued` | The device holds the write. It did not send it yet. |
| `acked` | The provider answered `ACK=`. The provider queued the write. The value may not have moved yet. |
| `rejected` | The provider answered `ERR=`, or a newer write for the same tag replaced this one before the device sent it. `reason` says which. A write that the device already sent keeps its own answer. |
| `no_reply` | The provider did not answer. The device sends the write again in the next cycle. |

```sh
ferrofire field-device --file lock-rtu.xml --control
```

## On a real range

The example uses unicast addresses on `127.0.0.1` so that it runs anywhere. A range uses the provider's defaults instead:

- `<input>`: `udp://*;239.0.0.1:40000`, the provider's multicast group (see [Default ports and addresses](quickstart.md#default-ports-and-addresses)).
- `<output>`: `tcp://<provider address>:5555`.
- `<modbus-server>`: `tcp://0.0.0.0:502`, which needs permission to bind a port below 1024.

Other protocols are other children of `<comms>`: see [Protocols](protocols.md) for each one's elements. A device can serve more than
one protocol at once, but only one server of each kind.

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
