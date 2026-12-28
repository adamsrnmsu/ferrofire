# Quick start

From a download to a Modbus read in about ten minutes. Everything here runs on one machine and listens on `127.0.0.1` only, so it
needs no network setup and touches no real hardware. Every command below was run, and the output shown is what it printed.

You need a terminal. Step 7 also needs `python3`.

## 1. Install

Download the archive for your platform from the [Releases page](https://github.com/adamsrnmsu/ferrofire/releases), or with the
[GitHub CLI](https://cli.github.com/). This example takes the native Apple Silicon build; [Install](install.md#which-archive) lists the other
archives and how to pick one.

```sh
gh release download --repo adamsrnmsu/ferrofire --pattern '*aarch64-macos.tar.gz' --pattern SHA256SUMS
shasum -a 256 --ignore-missing -c SHA256SUMS      # on Linux: sha256sum --ignore-missing -c SHA256SUMS
tar xzf ferrofire-*-aarch64-macos.tar.gz
cd ferrofire-*-aarch64-macos
./ferrofire --version
```

```text
ferrofire-2026.12.22-aarch64-macos.tar.gz: OK
ferrofire 2026.12.22
```

The archive unpacks into a folder named after the release and platform, and the `ferrofire` binary is inside it. Stay in that folder
for the rest of this page. A browser download on macOS needs one extra command, see [Install](install.md#macos).

## 2. Get a model

A model is a YAML file. The archive has none, so write one of the starter [templates](templates.md) into a new folder:

```sh
mkdir models
./ferrofire template new waterway models
```

```text
wrote models/waterway.yaml
```

`waterway` is a navigation lock: a chamber whose water level moves when you open a valve. The folder must exist first, or the command
fails with `not a directory`.

## 3. Run it offline

`check` runs a model without any network, so it is the quickest way to see that it does something. This opens the upper valve after two
simulated seconds and runs 400 steps (20 s at the model's step of 0.05 s):

```sh
./ferrofire check models/waterway.yaml --steps 400 --write uppervalve.open=1@2
```

```text
t=20.000
lowerwater.height=5.000000
lock.height=14.000000
upperwater.height=15.000000
lowergate.open=0.000000
lowervalve.open=0.000000
uppergate.open=0.000000
uppervalve.open=1.000000
...
```

The lock level has risen from 5 m towards the upper pool at 15 m, at 0.5 m per second.

## 4. Open the studio

```sh
./ferrofire studio --dir models
```

```text
ferrofire studio on http://127.0.0.1:7654
```

Open <http://127.0.0.1:7654> in a browser. `waterway` is listed as a run-only model: you can run it live and move its valves, but there
is no canvas for it. The [Studio guide](studio-guide.md) walks through the rest. Press `Ctrl-C` to stop the studio before the next step.

## 5. Run it as a provider

On a SCEPTRE range the simulation is a *provider*: a process that serves tag values to field devices. `ferrofire run` is that process.
Start it in a second terminal, in the same folder:

```sh
./ferrofire run models/waterway.yaml --server tcp://127.0.0.1:5555 --publish udp://127.0.0.1:40000
```

```text
Info: log control socket /tmp/ferrofire-<uid>/run-<pid>.sock
Info: ferrofire run: models/waterway.yaml dt=0.05s; REP tcp://127.0.0.1:5555; RADIO udp://127.0.0.1:40000 group 9ceaac3fa29ea7c every 0.1s
```

The first line shows where the log control socket is; the path depends on your system. It answers requests on TCP port 5555 and sends every tag's value, ten times a second, as UDP datagrams to `127.0.0.1:40000`.
On a real range the defaults are used instead: see [Default ports and addresses](#default-ports-and-addresses).

## 6. Read and write a tag

In a third terminal, in the same folder, ask the provider for its tags with `probe`:

```sh
./ferrofire probe read lock.height,uppervalve.open
```

```text
lock.height=5
uppervalve.open=0
```

Open the upper valve. The provider checks the write and the lock starts to fill:

```sh
./ferrofire probe write uppervalve.open=1 --confirm
sleep 5
./ferrofire probe read lock.height
```

```text
audit: write t=1796143561058 by=you@pid50254 server=tcp://127.0.0.1:5555 points=uppervalve.open=1 result=ACK
lock.height=7.475000000000028
```

`result=ACK` means the provider accepted the write. Your `t`, name and pid differ, and `lock.height` depends on how long you waited. All
the `probe` commands are in [Tools](tools.md#probe).

## 7. Put a field device in front of it

Real SCADA systems do not talk to the provider. They talk Modbus, DNP3 and the like to a *field device* (an RTU or PLC). The field
device reads its values from the provider and serves them over the protocol. `ferrofire field-device` is that device, and it is
configured by a SCEPTRE `config.xml`.

Save the two example files next to the binary. They are explained line by line in [Field device: config.xml](field-device-config.md):

- [lock-rtu.xml](examples/lock-rtu.xml): serves `lock.height` as Modbus input register 0 and sends the Modbus holding register 0 to `uppervalve.open`.
- [modbus-read.py](examples/modbus-read.py): reads or writes one Modbus register (standard library only).

??? note "lock-rtu.xml"

    ```xml
    --8<-- "examples/lock-rtu.xml"
    ```

Start the device in a fourth terminal:

```sh
./ferrofire field-device --file lock-rtu.xml
```

```text
Info: log control socket /tmp/ferrofire-<uid>/field-device-<pid>.sock
Info: modbus-server: starting
```

Read the lock level over Modbus, as a SCADA system would. The register holds the value scaled over 0 to 20 m, and the script scales it back:

```sh
python3 modbus-read.py input 0 0 20
```

```text
read input register 0: raw 16383, value 5.00
```

Now close the loop. Write 65535 (fully open, on a scale of 0 to 1) to the holding register that drives the upper valve, then read the
level again a few seconds later:

```sh
python3 modbus-read.py holding 0 0 1 65535
sleep 5
python3 modbus-read.py input 0 0 20
./ferrofire probe read uppervalve.open,lock.height
```

```text
wrote holding register 0: raw 65535, value 1.00
read input register 0: raw 24329, value 7.42
uppervalve.open=1
lock.height=7.450000000000035
```

The write went from Modbus to the field device, to the provider (`uppervalve.open=1`), through the model, and back to Modbus as a
rising lock level. The Modbus value trails the provider's by a fraction of a second, because the device scans every 100 ms.

To check that a device serves what the provider holds, which is how a tampered RTU is found, compare them with `probe diff`
([details](field-device-config.md#cross-check-with-probe-diff)). It prints nothing when they agree.

## Default ports and addresses

| What | Default | Set with |
|---|---|---|
| Provider requests (`READ`, `WRITE`, `QUERY`) | TCP `0.0.0.0:5555` | `ferrofire run --server` |
| Provider updates (all tags) | UDP multicast `239.0.0.1:40000`, written `udp://*;239.0.0.1:40000` | `ferrofire run --publish` |
| `probe`, `top`, `doctor`, `pull-bridge` look for the provider at | TCP `127.0.0.1:5555` | `--server` |
| `probe watch`, `doctor` listen for updates on | `udp://*;239.0.0.1:40000` | `--listen` |
| Studio | HTTP `127.0.0.1:7654`; any other address needs `--token` | `ferrofire studio --listen` |
| SCPI instrument server | TCP 5025 (raw socket), TCP 4880 (HiSLIP); VXI-11 clients use portmapper port 111 | `<scpi-server>` in config.xml, `ferrofire scpi --portmapper` |
| MQTT broker | 1883, or 8883 for `ssl://` | the endpoint in config.xml |
| Ground-truth page | off | `ferrofire run --gt-addr HOST:PORT` |
| Modbus, DNP3, IEC 104, ICCP, IEC 61850 | none: the `<endpoint>` in config.xml, which a SCEPTRE range generates as 502, 20000 and 2404 for the first three | config.xml |

!!! warning "The provider listens on every interface by default"
    `ferrofire run` binds its request port to `0.0.0.0` unless you pass `--server`, and anyone who can reach it can write tags. Quick
    start binds it to `127.0.0.1`. On a range, keep it on the management network.

The update datagrams use multicast so that one provider can feed many field devices. Multicast needs a network route: a laptop with no
default route can fail with `UDP send failed (No route to host)`, as macOS did here for `239.0.0.1`. Quick start uses a unicast
address on the loopback instead, which works anywhere. A field device's `<input>` endpoint must be the same string as the
provider's `--publish`.

## Where next

- [Studio guide](studio-guide.md): build and run models, start a lesson, export a bundle.
- [Field device: config.xml](field-device-config.md): the file you just used, and how to extend it.
- [Protocols](protocols.md): what else a field device can serve, with the limits of each.
- [Tools](tools.md): `top`, `doctor`, `bench` and the rest.
