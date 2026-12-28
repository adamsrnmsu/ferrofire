# ferrofire

**The fire phēnix rises from.**

ferrofire is the **F**ield-to-**I**nfrastructure **R**untime **E**ngine: the simulated plant behind a
[phēnix](https://github.com/sandialabs/sceptre-phenix) / SCEPTRE cyber range. One Rust binary simulates a physical process and its power system in real time,
serves the values to field devices, and ships the editor, tools and field device to go with it.

![ferrofire studio: the IEEE 9-bus grid running live, generator 3 tripped and the frequency recovering](img/studio/ieee9-live-power-diagram.png)

## Start here

<div class="grid cards" markdown>

- **[Quick start](quickstart.md)**

    Install, run a model, and read a value over Modbus. About ten minutes.

- **[Install](install.md)**

    Release archives for Linux and Apple Silicon macOS, and which one to pick.

- **[Studio guide](studio-guide.md)**

    The browser editor: live runs, ladder logic, lessons, bundles.

- **[Templates](templates.md)**

    Fifteen starter models: IEEE grids, the Kundur two-area system, a wind farm collector, a lock and dam, a pump station, two water distribution networks (one is EPANET Net1), the quadruple tank.

- **[Model format](model-format.md)**

    What a YAML model holds.

- **[Field device: config.xml](field-device-config.md)**

    Put a Modbus device in front of the provider.

- **[Protocols](protocols.md)**

    Modbus, DNP3, IEC 61850, IEC 104, ICCP, MQTT, SCPI, BACnet, with their limits.

- **[Tools](tools.md)** and **[frontends](frontends.md)**

    `probe`, `top`, `doctor`, `check`, `bench`, `blame`, `margin`, `prove`, `rewind`, `break`, `log`, and the ways to start the engine.

- **[Architecture](architecture.md)**

    How the provider, field devices and control system fit together.

- **[Verification](verification.md)** and **[results at a glance](results.md)**

    What is checked, and the measurements.

- **[Development](development.md)**

    Build, test and release ferrofire itself.

</div>

## A SCEPTRE range has three layers

1. **The process**: a simulator (a *provider*) that computes what the physical plant is doing, such as water levels, valve positions or bus
   voltages, many times a second.
2. **The field devices**: the RTUs (remote terminal units) and PLCs (programmable logic controllers). Each one takes the values it cares
   about from the provider, runs the device's own logic, and serves them to the control system over real industrial protocols. Commands
   from the control system go back through the device to the provider. This documentation says *field device* for both.
3. **The control system**: OPC, SCADA, HMI and historian VMs that red and blue teams attack and defend.

ferrofire covers the first two layers: the provider and the field-device layers of a SCEPTRE range. See the [architecture](architecture.md).

Two words you will meet:

- **bennu** is the SCEPTRE project's own provider and field-device software. ferrofire replaces it, and reads the same configuration files.
- **Stock** means the original bennu software, as opposed to ferrofire. "Stock behaviour" is what bennu does, and ferrofire is tested
  against it where it can be.

## What it is, and is not

- Models are plain YAML files or block diagrams. No MATLAB, Simulink or PowerWorld.
- Built for simple processes (tanks, pipes, valves, pumps, locks) and steady-state AC power flow, checked against PYPOWER 5.1.19.
- Not an electromagnetic-transient or transient-stability simulator, and not a full Simulink replacement.
- No `.mat` case files.

!!! note "Status"
    ferrofire uses calendar versions (`vYYYY.M.D`). The [Releases page](https://github.com/adamsrnmsu/ferrofire/releases) has the latest, and
    the [changelog](https://github.com/adamsrnmsu/ferrofire/blob/main/CHANGELOG.md) says what changed. The provider runs the waterway range
    today with stock field devices. ferrofire's own field device speaks the [protocols](protocols.md). The studio, ladder editor, lessons,
    HELICS federate and hardware-in-the-loop bridge are in the release.

The wire between provider and field devices is [datagram v1](datagram-v1.md). The pages under Verification and benchmarks state every
claim with a measurement.

## The name

- **Ferro** is iron, the metal that rusts. ferrofire is written in Rust.
- **Fire** is the forge, where raw iron becomes something useful.
- **phēnix** is named for the phoenix, which rises from fire. ferrofire is the process a phēnix range rises from.

It was called rustbelt before it was renamed.
