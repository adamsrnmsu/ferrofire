<p align="center">
  <img src="docs/img/brand/logo-dark.png" alt="ferrofire: a phoenix of fire rising from an anvil" width="200">
</p>

# ferrofire

**The fire phēnix rises from.**

[![Release](https://img.shields.io/github/v/release/adamsrnmsu/ferrofire)](https://github.com/adamsrnmsu/ferrofire/releases)
[![Licence: MIT](https://img.shields.io/github/license/adamsrnmsu/ferrofire)](#licence)
[![Docs](https://img.shields.io/badge/docs-adamsrnmsu.github.io-orange)](https://adamsrnmsu.github.io/ferrofire/)

ferrofire is the **F**ield-to-**I**nfrastructure **R**untime **E**ngine: the simulated plant behind a
[phēnix](https://github.com/sandialabs/sceptre-phenix) / SCEPTRE cyber range. One Rust binary simulates a physical process and its
power system in real time, serves the values to field devices, and comes with a browser editor, a field device and the tools to run a range.

**Documentation: <https://adamsrnmsu.github.io/ferrofire/>**

![ferrofire studio running the IEEE 9-bus grid live: generator 3 trips and the frequency dips, then the governors recover it](docs/img/studio/ieee9-live-power-diagram.png)

*The IEEE 9-bus grid running live in studio: generator 3 trips at 15 s, the frequency falls to 59.4 Hz and the governors pull it back.*

## What you get

A SCEPTRE range has three layers: the process, the field devices (RTUs and PLCs) and the control system. ferrofire provides the
provider and field-device layers of a SCEPTRE range, in Rust, with models in plain YAML. No MATLAB, Simulink or PowerWorld.

- **Studio**: a block-diagram editor in the browser with live runs, an MCP server for AI agents, and a [ladder-logic editor](docs/ladder.md) for PLC programs.
- **Process and power models**: tanks, valves, pumps, locks, water blocks, and AC/DC power flow checked against PYPOWER 5.1.19. See the [model format](docs/model-format.md).
- **Templates and lessons**: fifteen starter models (IEEE grids and feeders, the Kundur two-area system, a wind farm collector, a lock and dam, a pump station, two water distribution networks, one of them EPANET Net1, the quadruple tank) and six guided lessons.
- **Field devices and protocols**: Modbus, DNP3, IEC 61850, IEC 104, ICCP, MQTT/Sparkplug B, SCPI, BACnet and an OPC UA gateway ([docs](docs/opc-gateway.md)). See [protocols](docs/protocols.md).
- **HELICS**: join a HELICS federation as a provider or a field device ([docs](docs/helics.md)).
- **Hardware in the loop**: exchange values with real Modbus devices ([docs](docs/hil.md)).
- **Tools**: `probe`, `top`, `doctor`, `check`, `bench`, `blame`, `margin`, `prove`, `rewind`, `break`, `log`, `explain`, and a ground-truth page ([docs](docs/tools.md)).
- **Verification**: every claim is tested; see the [verification report](docs/verification.md) and [results at a glance](docs/results.md).

| | |
|---|---|
| <img src="docs/img/studio/ladder-editor-live.png" alt="Ladder editor mid-run" width="440"> | <img src="docs/img/studio/lessons-panel.png" alt="Lessons panel" width="440"> |
| *Ladder logic, live: energized rungs and a running timer.* | *A guided lesson with checks, hints and a tutor.* |
| <img src="docs/img/studio/lock-and-dam-live.png" alt="Lock and dam running live" width="440"> | <img src="docs/img/studio/new-from-template.png" alt="New from template dialog" width="440"> |
| *Water and power in one model, with live controls.* | *Templates, one click each.* |

![ferrofire top on a live range: tag values, age and staleness](docs/img/top.png)

*`ferrofire top` on a live range. When the provider stops, every tag turns `STALE`.*

## Install

Download the archive for your platform from the [Releases page](https://github.com/adamsrnmsu/ferrofire/releases): `x86_64` or `aarch64`
Linux (`-linux-musl`, static, or `-linux-gnu`), or native Apple Silicon macOS (`aarch64-macos`). Check it against `SHA256SUMS`:

```
sha256sum --ignore-missing -c SHA256SUMS      # on a Mac: shasum -a 256 --ignore-missing -c SHA256SUMS
tar xzf ferrofire-<version>-<platform>.tar.gz
cd ferrofire-<version>-<platform>
```

A browser download on macOS is quarantined; clear it with `xattr -d com.apple.quarantine ferrofire`. Which archive to pick, and more:
[install](docs/install.md).

## Quick start

Run these in the extracted directory:

```
mkdir models
./ferrofire template new waterway models                   # writes models/waterway.yaml
./ferrofire studio --dir models                            # then open http://127.0.0.1:7654
./ferrofire check models/waterway.yaml --steps 400 --write uppervalve.open=1@2
./ferrofire run models/waterway.yaml --server tcp://127.0.0.1:5555 --publish udp://127.0.0.1:40000
```

The [Quick start](docs/quickstart.md) explains each step; [field device config](docs/field-device-config.md) adds a Modbus device.

A model is a short YAML file:

```yaml
version: 1
dt: 0.05
inputs:
  uppervalve.open: {type: analog, bool: true, default: 0}
states:
  lock.height:
    toward: {target: "uppervalve.open ? 15 : 5", rate: 0.5}
    init: 5
outputs:
  lock.height: {type: analog}
```

## What it is not

Not an electromagnetic-transient or transient-stability simulator, and not a full Simulink replacement. No `.mat` case files.

## Documentation

[Quick start](docs/quickstart.md) · [Studio guide](docs/studio-guide.md) · [Studio reference](docs/studio.md) · [Model format](docs/model-format.md) · [Tools](docs/tools.md) ·
[Field device config](docs/field-device-config.md) · [Frontends](docs/frontends.md) · [Datagram v1 wire format](docs/datagram-v1.md) · [Testing](docs/testing.md) · [Development](docs/development.md) ·
[Changelog](CHANGELOG.md)

## Licence

- MIT, Copyright (c) 2026 Ryan Adams.
- Ported PYPOWER code (`src/power/pf.rs`, `src/power/case.rs`) keeps PYPOWER's BSD-3 notice (PSERC); see `NOTICE`.
- No MATPOWER case files are shipped: their licence excludes them.
