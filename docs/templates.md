# Templates

Fifteen starter models, each with a manifest naming its source, licence and what to try first (`data/templates/<name>/template.yaml` in the repository).
They ship inside the binary; data whose terms are unclear is fetched, never bundled.

| Template | Category | Form | Title | Data |
|---|---|---|---|---|
| `ieee9` | power | diagram | IEEE 9-bus grid (WSCC) | in the binary |
| `ieee14` | power | diagram | IEEE 14-bus grid | in the binary |
| `kundur-two-area` | power | diagram | Kundur two-area system | in the binary |
| `wind-collector` | power | diagram | Wind farm collector network | in the binary |
| `ieee13` | power | run-only | IEEE 13-node feeder | fetched: `make ieee13-export` |
| `ieee123` | power | run-only | IEEE 123-node feeder | fetched: `make ieee123-export` |
| `ieee8500` | power | run-only | IEEE 8500-node feeder | fetched: `make ieee8500-export` |
| `banshee-feeder1` | power | diagram | Banshee feeder 1 (NREL GHOST) | in the binary |
| `banshee-microgrid` | power | diagram | Banshee microgrid (NREL GHOST) | in the binary |
| `waterway` | water | run-only | Waterway lock | in the binary |
| `lock-and-dam` | water | diagram | Lock and dam with a powered grid | in the binary |
| `pump-station` | water | run-only | Pump station on a 3-bus feeder | in the binary |
| `water-network` | water | diagram | Water distribution network | in the binary |
| `net1` | water | diagram | EPANET Net1 water network | in the binary |
| `quadruple-tank` | industrial | diagram | Quadruple-tank process | in the binary |

**Form.** A *diagram* template opens in [Studio](studio.md) as a block diagram you can edit. A *run-only* template is a plain YAML model (see [Model format](model-format.md)): you work with its tags and plots and the command line, and there is no canvas.

## The Banshee microgrid

`banshee-microgrid` comes with two extra files: `<name>-rtu.xml`, a field device that serves its seven sources over
Modbus/TCP, and `<name>-test.yml`, GHOST's 45 minute test procedure as timed writes. To run all three, give each command its
own terminal:

```bash
ferrofire template new banshee-microgrid .
ferrofire run --model banshee-microgrid.yaml --server tcp://127.0.0.1:5555 --publish udp://127.0.0.1:40000
ferrofire field-device --file "$PWD/banshee-microgrid-rtu.xml"
ferrofire probe play banshee-microgrid-test.yml --confirm
```

Each source has its own Modbus server on port 1500 plus its GHOST slave id: diesel 1581, CHP 1583, feeder 4 diesel 1584,
batteries 1585 and 1586, solar plants 1587 and 1588. Input registers 0 to 4 hold the power, the reactive power, the
frequency (the available power for solar), the voltage and the charge of a battery. Holding register 2000 is the power set point, 2001 the reactive
set point of the feeder 4 battery, and coil 0 the source breaker. GHOST gives the addresses but not what they hold, so that
part is ours. Each register is scaled over the `min-value` and `max-value` in the file.

What differs from GHOST is listed at the top of the model file.

## Sources and licences

- `ieee9`: <https://github.com/rwl/PYPOWER/blob/master/pypower/case9.py>. Licence: model: MIT (this repository); power flow data: as in PYPOWER 5.1.19 case9 (BSD-3-Clause, PSERC, see NOTICE); inertia H: Anderson and Fouad, no licence found.
- `ieee14`: <https://github.com/MATPOWER/matpower/blob/master/data/case14.m>. Licence: model: MIT (this repository); case data: as in PYPOWER 5.1.19 case14 (BSD-3-Clause, PSERC); branch, load and shunt values also in PGLib-OPF case14_ieee (CC BY 4.0, Richard D. Christie); see NOTICE.
- `kundur-two-area`: <https://colib.net/testCases/kundur_two_area_system/>. Kundur, Example 12.6. Licence: model: MIT (this repository); case data: CC-BY-4.0 as tabulated on Colib (M. Franke, Fraunhofer IEE).
- `wind-collector`: <https://github.com/adamsrnmsu/ferrofire>. Licence: MIT.
- `ieee13`: <https://github.com/dss-extensions/electricdss-tst>. Licence: repository code BSD-3 (EPRI, DSS-Extensions); no licence found for the IEEE data itself (unverified): fetched, not bundled.
- `ieee123`: <https://github.com/dss-extensions/electricdss-tst>. Licence: repository code BSD-3 (EPRI, DSS-Extensions); no licence found for the IEEE data itself (unverified): fetched, not bundled.
- `ieee8500`: <https://github.com/dss-extensions/electricdss-tst>. Licence: repository code BSD-3 (EPRI, DSS-Extensions); no licence found for the IEEE data itself (unverified): fetched, not bundled.
- `banshee-feeder1`: <https://github.com/PowerSystemsHIL/EPHCC>. Licence: MIT, Copyright (c) 2016 Massachusetts Institute of Technology (EPHCC LICENSE.md; GHOST is MIT, NREL); model: MIT (this repository).
- `banshee-microgrid`: <https://github.com/PowerSystemsHIL/EPHCC>. Licence: MIT, Copyright 2018 Alliance for Sustainable Energy, LLC (GHOST) and Copyright (c) 2016 Massachusetts Institute of Technology (EPHCC); model: MIT (this repository).
- `waterway`: <https://github.com/adamsrnmsu/ferrofire>. Licence: MIT.
- `lock-and-dam`: <https://github.com/adamsrnmsu/ferrofire>. Licence: MIT.
- `pump-station`: <https://github.com/adamsrnmsu/ferrofire>. Licence: MIT.
- `water-network`: <https://github.com/adamsrnmsu/ferrofire>. Licence: MIT.
- `net1`: <https://github.com/OpenWaterAnalytics/EPANET>. Licence: MIT, see NOTICE.
- `quadruple-tank`: <https://doi.org/10.1109/87.845876>. Licence: equations and parameter values from the paper, cited; no code taken.

Load one with any of:

- `ferrofire template list`, then `ferrofire template new <name> <dir>`. The directory must already exist (`mkdir` it first); `--as NAME` names the new model (default: the template name), for example `ferrofire template new waterway . --as mylock` writes `mylock.yaml`.
- Studio, "New from template" (next to Import)
- `POST /api/templates/{template}/new` with `{name}`
- the MCP tool `create_from_template {template, name}`

The three feeder templates need their data fetched before they run: `make ieee13-export ieee123-export ieee8500-export`
(these need Docker and the `ff-physics:22.04` image, which you build from `qa/bench/physics/Dockerfile` in the repository; see `qa/bench/physics/README.md`). Creating the template works without the data: it writes the model and prints the command to run.
Studio refuses to run a model over 50,000 tags (the 8500 has 367,942); use `ferrofire run` or `ferrofire top`.

The `kundur-two-area` template is a load flow only. It has no machine data, so it has no frequency or oscillation dynamics.

The `water-network` template is a small [pipe network](studio.md#water-blocks) of our own. All its numbers are chosen, not measured.

## EPANET Net1

`net1` is EPANET's Example Network 1, converted from `Net1.inp` to SI units (1 ft = 0.3048 m, 1 in = 0.0254 m,
1 gpm = 6.30901964e-5 m3/s). It does the hydraulics only. The chlorine of Net1 is left out.

The block ids carry the EPANET ids: junction 10 is `j10`, pipe 110 is `p110`, pump 9 is `pump`, reservoir 9 is `source`
and tank 2 is `tank`. The demands follow the 2 hour pattern of the file and repeat each day. The pump starts when the
tank level is below 33.528 m (110 ft) and stops above 42.672 m (140 ft).

A clock runs one day in 4 minutes, so 1 hour of the pattern takes 10 s. Demands and pipe flows are the real ones. Only
storage sets the time of a tank: its level moves by flow over area. So the tank has the real area divided by 360, and the
level follows the curve of a real day against the clock. For a real day, multiply the tank area by 360 and divide the
`k` of `clock` by 360. The pipes and junctions store no water, so they need no change.

The results differ from EPANET's, because EPANET steps the tank level 1 hour at a time and the template steps 36 s of the
day at a time. See [verification](verification.md#water).

The template API and the Studio dialog are described in [Studio](studio.md#templates). Guided lessons that use these models are listed under [Lessons](studio.md#lessons).
